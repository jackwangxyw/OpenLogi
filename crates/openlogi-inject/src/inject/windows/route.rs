//! How scrolling reaches the window under the pointer.
//!
//! Windows silently drops everything an ordinary process hands `SendInput`
//! while the focused window runs at a higher integrity level, as Task Manager
//! and anything run as administrator do, even for another window under the
//! pointer. A message posted straight to that other window still arrives.

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetWindowThreadProcessId, PostMessageW, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WindowFromPoint,
};

use super::integrity::outranks_this_process;
use crate::PostedInput;

/// The window Chromium puts over a page's content, in browsers and in every
/// application built on it.
const CHROMIUM_PAGE: &str = "Chrome_RenderWidgetHostHWND";

/// What stands between this process and the window under the pointer.
#[derive(Clone, Copy, Debug, Default)]
struct Surroundings {
    focused_outranks: bool,
    hovered_outranks: bool,
    /// The hovered window is known to scroll by a posted message. Others may
    /// ignore one, or expect it at another window of theirs.
    hovered_takes_messages: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// `SendInput` arrives.
    Input,
    /// Only a message posted to the hovered window arrives.
    Message,
    /// Nothing this process posts arrives.
    Dropped,
}

impl Surroundings {
    const fn route(self) -> Route {
        if self.hovered_outranks {
            Route::Dropped
        } else if !self.focused_outranks {
            Route::Input
        } else if self.hovered_takes_messages {
            Route::Message
        } else {
            Route::Dropped
        }
    }
}

/// What becomes of scrolling this process posts now.
pub(in crate::inject) fn posted_scroll() -> PostedInput {
    let hovered = pointer().and_then(window_at);
    match surroundings(hovered).route() {
        Route::Input | Route::Message => PostedInput::Arrives,
        Route::Dropped => PostedInput::Dropped,
    }
}

/// Post `x` and `y` wheel units to the hovered window where only a message
/// reaches it. `false` leaves them to `SendInput`.
pub(super) fn post_message(x: i32, y: i32) -> bool {
    let Some(point) = pointer() else {
        return false;
    };
    let Some(hovered) = window_at(point) else {
        return false;
    };
    if surroundings(Some(hovered)).route() != Route::Message {
        return false;
    }
    // The page window passes a wheel message on to the top-level window after
    // handling it, which would scroll twice.
    // SAFETY: `hovered` is a native window handle; a stale one yields null.
    let window = unsafe { GetAncestor(hovered, GA_ROOT) };
    for (message, delta) in [(WM_MOUSEWHEEL, y), (WM_MOUSEHWHEEL, x)] {
        if delta == 0 {
            continue;
        }
        let (wparam, lparam) = wheel_message(delta, point);
        // SAFETY: the parameters are plain values, and a stale window handle
        // makes the call fail.
        if unsafe { PostMessageW(window, message, wparam, lparam) } == 0 {
            tracing::warn!(delta, "the hovered window took no wheel message");
        }
    }
    true
}

fn surroundings(hovered: Option<HWND>) -> Surroundings {
    // SAFETY: GetForegroundWindow has no preconditions and may return null.
    let focused = unsafe { GetForegroundWindow() };
    Surroundings {
        focused_outranks: outranks(focused),
        hovered_outranks: hovered.is_some_and(outranks),
        hovered_takes_messages: hovered.is_some_and(is_chromium_page),
    }
}

fn pointer() -> Option<POINT> {
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is a live writable out-pointer.
    (unsafe { GetCursorPos(&raw mut point) } != 0).then_some(point)
}

fn window_at(point: POINT) -> Option<HWND> {
    // SAFETY: `point` is passed by value in screen coordinates.
    let window = unsafe { WindowFromPoint(point) };
    (!window.is_null()).then_some(window)
}

/// Whether the process that owns `window` runs above this one. A window that
/// is gone, or none at all, does not.
fn outranks(window: HWND) -> bool {
    let mut pid = 0;
    // SAFETY: a null or stale handle makes the call return 0; `pid` is a live
    // writable out-pointer.
    let thread = unsafe { GetWindowThreadProcessId(window, &raw mut pid) };
    thread != 0 && outranks_this_process(pid)
}

fn is_chromium_page(window: HWND) -> bool {
    let mut class = [0_u16; 64];
    // SAFETY: `class` is a live buffer of 64 code units.
    let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), 64) };
    usize::try_from(length).is_ok_and(|length| {
        class[..length]
            .iter()
            .copied()
            .eq(CHROMIUM_PAGE.encode_utf16())
    })
}

/// The `WM_MOUSEWHEEL` parameters for `delta` at the screen `point`.
fn wheel_message(delta: i32, point: POINT) -> (WPARAM, LPARAM) {
    // Both parameters carry signed 16-bit halves.
    let halves = |high: i32, low: i32| (high << 16) | (low & 0xffff);
    let wparam = halves(delta, 0).cast_unsigned() as WPARAM;
    let lparam = halves(point.y, point.x) as LPARAM;
    (wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_goes_through_send_input_between_ordinary_windows() {
        for hovered_takes_messages in [false, true] {
            let around = Surroundings {
                hovered_takes_messages,
                ..Surroundings::default()
            };
            assert_eq!(around.route(), Route::Input);
        }
    }

    #[test]
    fn a_page_hovered_past_an_elevated_window_gets_a_message() {
        let around = Surroundings {
            focused_outranks: true,
            hovered_takes_messages: true,
            ..Surroundings::default()
        };
        assert_eq!(around.route(), Route::Message);
    }

    #[test]
    fn an_unknown_window_hovered_past_an_elevated_one_gets_nothing() {
        let around = Surroundings {
            focused_outranks: true,
            ..Surroundings::default()
        };
        assert_eq!(around.route(), Route::Dropped);
    }

    /// Windows keeps messages from an elevated window too, whatever it is.
    #[test]
    fn an_elevated_window_under_the_pointer_gets_nothing() {
        for focused_outranks in [false, true] {
            let around = Surroundings {
                focused_outranks,
                hovered_outranks: true,
                hovered_takes_messages: true,
            };
            assert_eq!(around.route(), Route::Dropped);
        }
    }

    #[test]
    fn a_wheel_message_carries_the_signed_delta_and_the_screen_point() {
        let (delta, point) = wheel_message(-8, POINT { x: -5, y: 700 });
        assert_eq!(delta, 0xfff8_0000);
        assert_eq!(point, 0x02bc_fffb);
    }
}
