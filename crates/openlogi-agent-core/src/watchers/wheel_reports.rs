//! Where a diverted main wheel's reports can go: to the agent while Windows
//! delivers the scrolling it posts, to the OS while Windows drops it.

use std::{thread, time::Duration};

use openlogi_hid::session::gesture::MainWheelReports;
use openlogi_inject::PostedInput;
use tokio::sync::watch;
use tracing::{debug, warn};

/// The pointer watcher's cadence: a turn of the wheel follows the pointer into
/// a window no sooner than that.
const PERIOD: Duration = Duration::from_millis(50);

const fn reports_for(posted: PostedInput) -> MainWheelReports {
    match posted {
        PostedInput::Arrives => MainWheelReports::Diverted,
        PostedInput::Dropped => MainWheelReports::Native,
    }
}

/// Watch where the main wheel's reports should go. Only Windows ever drops
/// posted input, so elsewhere the value never changes.
#[must_use]
pub fn spawn() -> watch::Receiver<MainWheelReports> {
    let (tx, rx) = watch::channel(MainWheelReports::default());
    if !cfg!(target_os = "windows") {
        return rx;
    }
    let spawned = thread::Builder::new()
        .name("openlogi-wheel-reports".into())
        .spawn(move || {
            while !tx.is_closed() {
                let current = reports_for(openlogi_inject::posted_scroll());
                tx.send_if_modified(|published| {
                    let changed = *published != current;
                    if changed {
                        debug!(?current, "main wheel reports should move");
                        *published = current;
                    }
                    changed
                });
                thread::sleep(PERIOD);
            }
        });
    if let Err(error) = spawned {
        warn!(%error, "could not start the wheel report watcher — a smooth wheel will not scroll elevated windows");
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_is_native_only_where_posted_input_is_dropped() {
        assert_eq!(
            reports_for(PostedInput::Arrives),
            MainWheelReports::Diverted
        );
        assert_eq!(reports_for(PostedInput::Dropped), MainWheelReports::Native);
    }
}
