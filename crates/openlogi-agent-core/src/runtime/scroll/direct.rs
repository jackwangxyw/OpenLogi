//! Direct scrolling of a diverted main wheel: the page follows the wheel with
//! no easing.
//!
//! A free-spinning wheel scrolls every high-resolution report as it arrives.
//! A ratcheting wheel scrolls whole notches only: a push that stays short of
//! the detent falls back into the notch it came from, and its reports cancel
//! out without scrolling anything.

use std::time::{Duration, Instant};

use openlogi_core::config::WheelMode;

/// Travel from the last notch that scrolls the next one. Halfway is the top of
/// the detent, where the wheel falls either way; past it the wheel snaps
/// forward by itself. The margin over one half keeps a wheel trembling at the
/// top from scrolling back and forth.
const STEP_AT: f64 = 0.6;
/// A ratcheting wheel left alone this long is resting in a notch, so whatever
/// travel is still counted is error, such as the unknown position the ratchet
/// engaged at.
const REST: Duration = Duration::from_secs(1);

/// One directly scrolled main wheel.
#[derive(Debug, Default)]
pub struct DirectWheel {
    /// Signed travel from the last notch, in notches; zero in free spin.
    travel: f64,
    last_report: Option<Instant>,
}

impl DirectWheel {
    /// The signed notches to scroll now for a report of `notches` at `at`.
    pub fn report(&mut self, at: Instant, notches: f64, mode: WheelMode) -> f64 {
        let rested = self
            .last_report
            .is_some_and(|last| at.saturating_duration_since(last) >= REST);
        self.last_report = Some(at);
        if mode == WheelMode::Free {
            self.travel = 0.0;
            return notches;
        }
        if rested {
            self.travel = 0.0;
        }
        self.travel += notches;
        let whole = (self.travel.abs() + 1.0 - STEP_AT).floor();
        if whole == 0.0 {
            return 0.0;
        }
        let step = whole.copysign(self.travel);
        self.travel -= step;
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report of 1/8 notch, the resolution of a multiplier-8 wheel.
    const EIGHTH: f64 = 0.125;

    /// Feed `reports` 8 ms apart from `start`, returning what each scrolls.
    fn feed(wheel: &mut DirectWheel, start: Instant, mode: WheelMode, reports: &[f64]) -> Vec<f64> {
        (0u32..)
            .zip(reports)
            .map(|(i, &notches)| wheel.report(start + Duration::from_millis(8) * i, notches, mode))
            .collect()
    }

    fn scrolled(steps: &[f64]) -> Vec<f64> {
        steps.iter().copied().filter(|&step| step != 0.0).collect()
    }

    #[test]
    fn free_spin_scrolls_every_report_as_it_arrives() {
        let reports = [EIGHTH, 0.5, 2.25, -EIGHTH];
        let steps = feed(
            &mut DirectWheel::default(),
            Instant::now(),
            WheelMode::Free,
            &reports,
        );
        assert_eq!(steps, reports);
    }

    #[test]
    fn a_ratchet_click_scrolls_one_whole_notch_once_past_the_detent() {
        for direction in [1.0, -1.0] {
            let steps = feed(
                &mut DirectWheel::default(),
                Instant::now(),
                WheelMode::Ratchet,
                &[EIGHTH * direction; 8],
            );
            assert_eq!(steps[..4], [0.0; 4], "nothing before the detent");
            assert_eq!(steps[4], direction, "the notch at the detent");
            assert_eq!(steps[5..], [0.0; 3], "nothing while it settles");
        }
    }

    #[test]
    fn a_partial_push_that_falls_back_scrolls_nothing() {
        let mut wheel = DirectWheel::default();
        let start = Instant::now();
        for push in 0..5 {
            let steps = feed(
                &mut wheel,
                start + Duration::from_millis(100) * push,
                WheelMode::Ratchet,
                &[EIGHTH, EIGHTH, EIGHTH, EIGHTH, -0.25, -0.25],
            );
            assert_eq!(scrolled(&steps), [0.0; 0], "push {push}");
        }
    }

    #[test]
    fn a_hard_flick_scrolls_every_notch_it_crosses() {
        let steps = feed(
            &mut DirectWheel::default(),
            Instant::now(),
            WheelMode::Ratchet,
            &[2.5, 3.25, 1.25],
        );
        assert_eq!(steps, [2.0, 4.0, 1.0]);
    }

    #[test]
    fn reversing_in_ratchet_scrolls_the_same_notches_back() {
        let mut reports = vec![EIGHTH; 24];
        reports.extend([-EIGHTH; 24]);
        let steps = feed(
            &mut DirectWheel::default(),
            Instant::now(),
            WheelMode::Ratchet,
            &reports,
        );
        assert_eq!(scrolled(&steps), [1.0, 1.0, 1.0, -1.0, -1.0, -1.0]);
    }

    #[test]
    fn trembling_at_the_top_of_the_detent_does_not_scroll_back_and_forth() {
        let mut reports = vec![EIGHTH; 5];
        reports.extend([-EIGHTH, EIGHTH, -EIGHTH, EIGHTH, EIGHTH, EIGHTH, EIGHTH]);
        let steps = feed(
            &mut DirectWheel::default(),
            Instant::now(),
            WheelMode::Ratchet,
            &reports,
        );
        assert_eq!(scrolled(&steps), [1.0]);
    }

    /// Units that are not a power of two leave rounding error behind; it must
    /// not grow into a lost or an extra notch.
    #[test]
    fn a_multiplier_that_does_not_divide_evenly_keeps_every_notch() {
        let steps = feed(
            &mut DirectWheel::default(),
            Instant::now(),
            WheelMode::Ratchet,
            &vec![1.0 / 15.0; 15 * 200],
        );
        assert_eq!(scrolled(&steps), [1.0; 200]);
    }

    #[test]
    fn a_low_resolution_ratchet_report_scrolls_at_once() {
        let steps = feed(
            &mut DirectWheel::default(),
            Instant::now(),
            WheelMode::Ratchet,
            &[1.0, 1.0, -1.0],
        );
        assert_eq!(steps, [1.0, 1.0, -1.0]);
    }

    #[test]
    fn a_release_into_free_spin_scrolls_fine_steps_and_back_whole_ones() {
        let mut wheel = DirectWheel::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(wheel.report(at(0), 0.5, WheelMode::Ratchet), 0.0);
        assert_eq!(wheel.report(at(8), EIGHTH, WheelMode::Free), EIGHTH);
        assert_eq!(
            wheel.report(at(16), 0.5, WheelMode::Ratchet),
            0.0,
            "travel from before the free spin no longer counts"
        );
    }

    #[test]
    fn a_rested_wheel_counts_from_the_notch_it_rests_in() {
        let mut wheel = DirectWheel::default();
        let start = Instant::now();
        assert_eq!(wheel.report(start, 0.5, WheelMode::Ratchet), 0.0);
        assert_eq!(wheel.report(start + REST, 0.25, WheelMode::Ratchet), 0.0);
    }

    /// A slow deliberate click pauses between reports without coming to rest.
    #[test]
    fn a_very_slow_click_still_scrolls_its_notch() {
        let mut wheel = DirectWheel::default();
        let start = Instant::now();
        let steps: Vec<f64> = (0..8)
            .map(|i| {
                wheel.report(
                    start + Duration::from_millis(400) * i,
                    EIGHTH,
                    WheelMode::Ratchet,
                )
            })
            .collect();
        assert_eq!(scrolled(&steps), [1.0]);
    }
}
