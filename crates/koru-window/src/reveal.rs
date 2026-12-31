// SPDX-License-Identifier: MPL-2.0

//! Showing a window that has already painted, without an animation.
//!
//! The caller creates the window hidden and paints its first frame into the
//! hidden surface; this puts it on screen. That ordering is the point — it is
//! what stops a panel appearing as a blank rectangle and filling in afterwards
//! — and it is all that is left of what this module used to do.
//!
//! ## The expand-from-centre animation is gone
//!
//! It was `AnimateWindow(hwnd, 90, AW_ACTIVATE | AW_CENTER)`, chosen because
//! Windows otherwise picks its own effect for a newly shown top-level window
//! and that one can read as motion from a screen edge. Both are wrong for a
//! panel summoned by a keystroke: the whole promise of a global shortcut is
//! that the box is *already there* when your hands arrive, and 90 ms of
//! expansion in front of it is 90 ms of waiting for something you asked for
//! instantly.
//!
//! So the animation is not replaced by the OS default — that would be the same
//! complaint with different motion. `DWMWA_TRANSITIONS_FORCEDISABLED` turns the
//! compositor's own transitions off for this window first, and only then is it
//! shown. What that buys is a panel that is simply present on the frame after
//! the hotkey.

use winit::window::Window;

#[cfg(windows)]
pub fn when_painted(window: &Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window
        .window_handle()
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut core::ffi::c_void),
            _ => None,
        });
    if let Some(hwnd) = handle {
        use windows_sys::Win32::Foundation::TRUE;
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute,
        };
        let disable: i32 = TRUE;
        // SAFETY: this runs on the event-loop thread that created `window`, and
        // the handle came from winit moments ago. The value outlives the call.
        // A failure is ignored deliberately: on a desktop with the compositor
        // off there is no transition to disable and nothing to report.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                std::ptr::addr_of!(disable).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
    // **Always through winit.** Showing the window behind its back leaves
    // winit's visibility flag stale, and a later path that trusts it leaves
    // Search open but invisible — a hotkey that "does nothing".
    window.set_visible(true);
}

#[cfg(not(windows))]
pub fn when_painted(window: &Window) {
    window.set_visible(true);
}

// ---------------------------------------------------------------------------
// Detecting windows Windows cannot tell winit are hidden
// ---------------------------------------------------------------------------
//
// `winit`'s Windows backend never emits `WindowEvent::Occluded`. Without an
// explicit check, a Koru window buried behind a maximized browser or sitting
// on a locked / powered-off display still looks visible to the event loop and
// keeps running full-window GPU frames for ambient animations indefinitely.
//
// The two functions below answer read-only visibility questions using Win32
// APIs already linked into `koru-window` — no `WndProc` subclassing, no extra
// crate dependencies:
//
// 1. `is_session_away`: `SHQueryUserNotificationState` reports
//    `QUNS_NOT_PRESENT` when the workstation is locked, a screensaver is
//    active, or the display is off.
// 2. `is_window_occluded`: checks `IsWindowVisible`, `IsIconic`,
//    `DWMWA_CLOAKED` (e.g. another Windows virtual desktop), and walks higher
//    z-order opaque top-level windows above our `HWND` to see whether their
//    combined bounds completely cover our visible frame. Layered or
//    transparent windows are ignored so translucent overlays never cause a
//    false positive.
//
// On non-Windows platforms both functions return `false`; macOS and Wayland
// deliver native `WindowEvent::Occluded` through winit.

/// Axis-aligned screen rectangle in physical desktop coordinates.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Bounds {
    fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    fn intersects(self, other: Self) -> bool {
        self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    /// Subtract `cover` from `self`, appending up to 4 non-overlapping
    /// remaining strips to `out`.
    fn subtract(self, cover: Self, out: &mut Vec<Self>) {
        if !self.intersects(cover) {
            out.push(self);
            return;
        }
        let ix0 = self.left.max(cover.left);
        let iy0 = self.top.max(cover.top);
        let ix1 = self.right.min(cover.right);
        let iy1 = self.bottom.min(cover.bottom);
        // Top strip
        if self.top < iy0 {
            out.push(Self {
                left: self.left,
                top: self.top,
                right: self.right,
                bottom: iy0,
            });
        }
        // Bottom strip
        if iy1 < self.bottom {
            out.push(Self {
                left: self.left,
                top: iy1,
                right: self.right,
                bottom: self.bottom,
            });
        }
        // Left strip between iy0..iy1
        if self.left < ix0 {
            out.push(Self {
                left: self.left,
                top: iy0,
                right: ix0,
                bottom: iy1,
            });
        }
        // Right strip between iy0..iy1
        if ix1 < self.right {
            out.push(Self {
                left: ix1,
                top: iy0,
                right: self.right,
                bottom: iy1,
            });
        }
    }
}

/// Cap on the uncovered-strip working set so pathological tiled stacks fail
/// safe (returning `false` = visible) in bounded O(1) work.
const MAX_UNCOVERED_RECTS: usize = 16;

/// Whether `target` is completely covered by the union of `occluders`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn is_rect_covered(target: Bounds, occluders: &[Bounds]) -> bool {
    if target.is_empty() {
        return true;
    }
    let mut uncovered = vec![target];
    let mut next = Vec::new();
    for &cover in occluders {
        if cover.is_empty() {
            continue;
        }
        next.clear();
        for piece in &uncovered {
            piece.subtract(cover, &mut next);
            if next.len() > MAX_UNCOVERED_RECTS {
                return false;
            }
        }
        std::mem::swap(&mut uncovered, &mut next);
        if uncovered.is_empty() {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn query_notification_state() -> Option<i32> {
    use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
    let mut state = 0i32;
    // SAFETY: `state` is a valid out-pointer for `SHQueryUserNotificationState`.
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    (hr >= 0).then_some(state)
}

#[cfg(any(windows, test))]
fn notification_state_blocks_topmost(state: i32) -> bool {
    // QUNS_NOT_PRESENT (1), QUNS_BUSY (2), QUNS_RUNNING_D3D_FULL_SCREEN (3),
    // QUNS_PRESENTATION_MODE (4) mean the desktop is locked/away or another
    // app holds fullscreen/presentation mode; QUNS_ACCEPTS_NOTIFICATIONS (5),
    // QUNS_APP (6), and QUNS_QUIET_TIME (7) are normal desktop states.
    matches!(state, 1..=4)
}

/// True when Windows reports that no user is present at the desktop (locked
/// workstation, screensaver, display off, or fast user switching).
#[cfg(windows)]
pub fn is_session_away() -> bool {
    use windows_sys::Win32::UI::Shell::QUNS_NOT_PRESENT;
    query_notification_state() == Some(QUNS_NOT_PRESENT)
}

#[cfg(not(windows))]
pub fn is_session_away() -> bool {
    false
}

/// True when the desktop is away/locked or another application owns a
/// fullscreen or presentation surface, so passive topmost overlays should not
/// reassert themselves over it.
#[cfg(windows)]
pub fn is_fullscreen_or_away() -> bool {
    query_notification_state().is_some_and(notification_state_blocks_topmost)
}

#[cfg(not(windows))]
pub fn is_fullscreen_or_away() -> bool {
    false
}

#[cfg(windows)]
pub(crate) fn is_cloaked(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut cloaked: u32 = 0;
    // SAFETY: `hwnd` is a top-level window handle queried synchronously;
    // DWM writes a 4-byte `u32` mask when supported.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            std::ptr::addr_of_mut!(cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr >= 0 && cloaked != 0
}

/// True when `window` is hidden, minimized, cloaked (e.g. on another virtual
/// desktop), or completely covered by opaque top-level windows above it.
///
/// Designed to be polled on a coarse (~1 s) timer while unfocused; never
/// reports a translucent or layered window as an occluder.
#[cfg(windows)]
pub fn is_window_occluded(window: &Window) -> bool {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowRect, IsIconic,
        IsWindowVisible, WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    if is_session_away() {
        return true;
    }

    let Some(hwnd) = window
        .window_handle()
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        })
    else {
        return false;
    };

    fn visible_bounds(hwnd: HWND) -> Option<Bounds> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // Prefer DWM's extended frame bounds so invisible resize shadows do not
        // exaggerate another window's opaque footprint.
        // SAFETY: `rect` is a valid out-pointer to a `RECT`.
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                std::ptr::addr_of_mut!(rect).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        };
        let ok = if hr >= 0 {
            true
        } else {
            // SAFETY: fallback to `GetWindowRect` for non-DWM windows.
            unsafe { GetWindowRect(hwnd, &mut rect) != 0 }
        };
        if !ok {
            return None;
        }
        let bounds = Bounds {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        (!bounds.is_empty()).then_some(bounds)
    }

    // SAFETY: `hwnd` belongs to the live `winit::window::Window`.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return true;
        }
    }
    if is_cloaked(hwnd) {
        return true;
    }
    let Some(target) = visible_bounds(hwnd) else {
        return true;
    };

    const MAX_Z_WALK: usize = 64;
    let mut occluders = Vec::new();
    // SAFETY: walking top-level z-order links with `GetWindow` is read-only;
    // null terminates the list and `MAX_Z_WALK` bounds the traversal.
    let mut cur = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    let mut steps = 0;
    while !cur.is_null() && steps < MAX_Z_WALK {
        steps += 1;
        let visible_opaque = unsafe {
            if IsWindowVisible(cur) == 0 || IsIconic(cur) != 0 {
                false
            } else {
                let ex = GetWindowLongW(cur, GWL_EXSTYLE) as u32;
                (ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == 0 && !is_cloaked(cur)
            }
        };
        if visible_opaque
            && let Some(bounds) = visible_bounds(cur)
            && bounds.intersects(target)
        {
            occluders.push(bounds);
            if is_rect_covered(target, &occluders) {
                return true;
            }
        }
        cur = unsafe { GetWindow(cur, GW_HWNDPREV) };
    }
    false
}

#[cfg(not(windows))]
pub fn is_window_occluded(_window: &Window) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(left: i32, top: i32, right: i32, bottom: i32) -> Bounds {
        Bounds {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn single_equal_or_larger_window_fully_occludes() {
        let target = b(0, 0, 3440, 1400);
        assert!(is_rect_covered(target, &[b(0, 0, 3440, 1400)]));
        assert!(is_rect_covered(target, &[b(-10, -10, 3500, 1440)]));
    }

    #[test]
    fn partial_cover_stays_visible() {
        let target = b(0, 0, 1000, 800);
        assert!(!is_rect_covered(target, &[b(0, 0, 999, 800)]));
        assert!(!is_rect_covered(target, &[b(100, 100, 900, 700)]));
        assert!(!is_rect_covered(target, &[]));
    }

    #[test]
    fn tiled_windows_together_occlude_target() {
        let target = b(0, 0, 1000, 800);
        assert!(is_rect_covered(
            target,
            &[b(0, 0, 500, 800), b(500, 0, 1000, 800)]
        ));
        assert!(is_rect_covered(
            target,
            &[
                b(0, 0, 500, 400),
                b(500, 0, 1000, 400),
                b(0, 400, 1000, 800),
            ]
        ));
        assert!(!is_rect_covered(
            target,
            &[b(0, 0, 499, 800), b(500, 0, 1000, 800)]
        ));
    }

    #[test]
    fn empty_target_counts_as_covered() {
        assert!(is_rect_covered(b(0, 0, 0, 0), &[]));
    }

    #[test]
    fn fullscreen_or_away_states_stand_down_while_normal_desktop_allows_topmost() {
        // Away / busy / fullscreen D3D / presentation mode stand down.
        for state in [1, 2, 3, 4] {
            assert!(notification_state_blocks_topmost(state), "state={state}");
        }
        // Normal desktop (accepts notifications, app, quiet time) allows topmost.
        for state in [5, 6, 7] {
            assert!(!notification_state_blocks_topmost(state), "state={state}");
        }
    }
}
