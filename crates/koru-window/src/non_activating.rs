// SPDX-License-Identifier: MPL-2.0

//! Passive window behavior shared by status surfaces.

/// Whether a native window is an input destination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowActivation {
    #[default]
    Focused,
    Passive,
}

/// Whether a window can be shown here that never takes the keyboard from the
/// program somebody is typing in. Where it cannot, nothing is floated over it.
pub const fn is_supported() -> bool {
    cfg!(windows)
}

impl WindowActivation {
    pub(crate) fn allows_focus(self) -> bool {
        self == Self::Focused
    }
}

#[cfg(windows)]
fn passive_style(styles: isize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    // winit creates an ownerless top-level window with WS_EX_APPWINDOW, then
    // implements `skip_taskbar` through ITaskbarList::DeleteTab. That removes
    // the current button but leaves Windows free to add it again when the
    // initially hidden HUD is revealed. A passive utility surface is a native
    // tool window instead: it has no application/taskbar identity at all.
    (styles | WS_EX_NOACTIVATE as isize | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize)
}

#[cfg(windows)]
fn is_passive_style(styles: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    styles & WS_EX_NOACTIVATE as isize != 0
        && styles & WS_EX_TOOLWINDOW as isize != 0
        && styles & WS_EX_APPWINDOW as isize == 0
}

#[cfg(windows)]
fn passive_layered_style(styles: isize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED;
    passive_style(styles) | WS_EX_LAYERED as isize
}

#[cfg(windows)]
fn is_passive_layered_style(styles: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED;
    is_passive_style(styles) && styles & WS_EX_LAYERED as isize != 0
}

#[cfg(windows)]
fn hwnd_of(window: &winit::window::Window) -> Option<*mut core::ffi::c_void> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut core::ffi::c_void),
        _ => None,
    }
}

/// Apply an updated extended style word and flush it through `SetWindowPos`.
///
/// Mutating `GWL_EXSTYLE` with `SetWindowLongPtrW` alone leaves cached window
/// manager state stale and never places a window into the topmost Z-order band.
/// When `WS_EX_TOPMOST` is set, reassert `HWND_TOPMOST` without activating.
#[cfg(windows)]
unsafe fn commit_ex_style(hwnd: *mut core::ffi::c_void, next_styles: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_TOPMOST,
    };

    // SAFETY: caller guarantees `hwnd` is a live window on its creator thread.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_styles);
        let base_flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        if next_styles & WS_EX_TOPMOST as isize != 0 {
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, base_flags);
        } else {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                base_flags | SWP_NOZORDER,
            );
        }
    }
}

/// Apply and verify the passive style on a host-created native window.
#[cfg(windows)]
pub fn apply(window: &winit::window::Window) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW};

    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    // SAFETY: this runs on the HWND's creator thread and preserves every
    // existing extended style.
    unsafe {
        let styles = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if is_passive_style(styles) {
            return true;
        }
        commit_ex_style(hwnd, passive_style(styles));
        is_passive_style(GetWindowLongPtrW(hwnd, GWL_EXSTYLE))
    }
}

/// Whether the window already carries the passive + layered extended styles.
#[cfg(windows)]
pub fn is_layered(window: &winit::window::Window) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW};

    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    // SAFETY: read-only query on the HWND's creator thread.
    unsafe { is_passive_layered_style(GetWindowLongPtrW(hwnd, GWL_EXSTYLE)) }
}

/// Apply and verify passive + layered (`WS_EX_LAYERED`) styles for a bubble
/// window presented through `UpdateLayeredWindow` with per-pixel alpha.
#[cfg(windows)]
pub fn apply_layered(window: &winit::window::Window) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW};

    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    // SAFETY: this runs on the HWND's creator thread and preserves every
    // existing extended style.
    unsafe {
        let styles = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if is_passive_layered_style(styles) {
            return true;
        }
        commit_ex_style(hwnd, passive_layered_style(styles));
        is_passive_layered_style(GetWindowLongPtrW(hwnd, GWL_EXSTYLE))
    }
}

/// Pure decision shared by the topmost self-heal check and its unit tests.
#[cfg(any(windows, test))]
fn needs_topmost_reassert(has_topmost_style: bool, non_topmost_above: bool) -> bool {
    !has_topmost_style || non_topmost_above
}

/// Bound on the `GW_HWNDPREV` walk when verifying a topmost window has not
/// drifted below a normal window. Desktops with many background helper windows
/// can place a demoted topmost HWND 100+ links below the foreground app.
#[cfg(windows)]
const MAX_TOPMOST_Z_WALK: usize = 256;

#[cfg(windows)]
unsafe fn is_below_non_topmost_hwnd(hwnd: *mut core::ffi::c_void) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic,
        IsWindowVisible, WS_EX_TOPMOST,
    };

    // SAFETY: read-only Win32 queries on a live top-level HWND.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let has_topmost = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0;
        let mut non_topmost_above = false;
        if has_topmost {
            let mut cur = GetWindow(hwnd, GW_HWNDPREV);
            let mut steps = 0;
            while !cur.is_null() && steps < MAX_TOPMOST_Z_WALK {
                steps += 1;
                if IsWindowVisible(cur) != 0 && IsIconic(cur) == 0 {
                    let ex = GetWindowLongPtrW(cur, GWL_EXSTYLE);
                    if ex & WS_EX_TOPMOST as isize == 0 && !crate::reveal::is_cloaked(cur) {
                        let mut rect = RECT {
                            left: 0,
                            top: 0,
                            right: 0,
                            bottom: 0,
                        };
                        if GetWindowRect(cur, &mut rect) != 0
                            && rect.right > rect.left
                            && rect.bottom > rect.top
                        {
                            non_topmost_above = true;
                            break;
                        }
                    }
                }
                cur = GetWindow(cur, GW_HWNDPREV);
            }
        }
        needs_topmost_reassert(has_topmost, non_topmost_above)
    }
}

/// True when a visible topmost window either lost `WS_EX_TOPMOST` or has been
/// demoted in Windows' Z-order below a visible non-topmost window.
///
/// Read-only and zero-mutation when the window is already properly topmost.
#[cfg(windows)]
pub fn is_below_non_topmost(window: &winit::window::Window) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    // SAFETY: `hwnd` belongs to the live `window` on its creator thread.
    unsafe { is_below_non_topmost_hwnd(hwnd) }
}

/// Place a passive window at the top of the topmost Z-order band without
/// activating or moving it.
///
/// On Windows 11 a passive `WS_EX_TOPMOST | WS_EX_NOACTIVATE` window can be
/// demoted below normal windows while keeping its `WS_EX_TOPMOST` style bit
/// set. When a direct `HWND_TOPMOST` call leaves a non-topmost window above it,
/// bounce through `HWND_NOTOPMOST` (with `SWP_NOREDRAW`) and back to
/// `HWND_TOPMOST` so the window manager re-inserts it into the topmost band.
#[cfg(windows)]
pub fn raise_topmost(window: &winit::window::Window) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSIZE,
        SetWindowPos,
    };

    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: `hwnd` belongs to this live window on its creator thread.
    unsafe {
        if SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) == 0 {
            return false;
        }
        if is_below_non_topmost_hwnd(hwnd) {
            let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags | SWP_NOREDRAW);
            return SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) != 0;
        }
        true
    }
}

/// Keep a visible passive topmost window above all normal windows without
/// stealing focus, standing down while another app owns fullscreen/presentation
/// mode or the desktop is locked.
///
/// Returns `true` only when Z-order actually had to be restored.
#[cfg(windows)]
pub fn ensure_topmost(window: &winit::window::Window) -> bool {
    if crate::reveal::is_fullscreen_or_away() || !is_below_non_topmost(window) {
        return false;
    }
    raise_topmost(window)
}

#[cfg(not(windows))]
pub fn apply(_window: &winit::window::Window) -> bool {
    true
}

#[cfg(not(windows))]
pub fn is_layered(_window: &winit::window::Window) -> bool {
    false
}

#[cfg(not(windows))]
pub fn apply_layered(_window: &winit::window::Window) -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_below_non_topmost(_window: &winit::window::Window) -> bool {
    false
}

#[cfg(not(windows))]
pub fn raise_topmost(_window: &winit::window::Window) -> bool {
    false
}

#[cfg(not(windows))]
pub fn ensure_topmost(_window: &winit::window::Window) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn passive_style_preserves_every_existing_extended_style() {
        let existing = 0x0010_0000_isize;
        let passive = passive_style(existing);
        assert_eq!(passive & existing, existing);
        assert!(is_passive_style(passive));
    }

    #[test]
    fn passive_style_can_be_restored_after_a_full_winit_style_rewrite() {
        use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_APPWINDOW;

        let rewritten_without_noactivate = WS_EX_APPWINDOW as isize;
        assert!(!is_passive_style(rewritten_without_noactivate));
        let restored = passive_style(rewritten_without_noactivate);
        assert!(is_passive_style(restored));
        assert_eq!(restored & WS_EX_APPWINDOW as isize, 0);
    }

    #[test]
    fn passive_layered_adds_layered_bit_and_clears_appwindow() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WS_EX_APPWINDOW, WS_EX_LAYERED};

        let layered = passive_layered_style(WS_EX_APPWINDOW as isize);
        assert!(is_passive_layered_style(layered));
        assert_ne!(layered & WS_EX_LAYERED as isize, 0);
        assert_eq!(layered & WS_EX_APPWINDOW as isize, 0);
    }

    #[test]
    fn passive_never_allows_a_later_focus_request() {
        assert!(WindowActivation::Focused.allows_focus());
        assert!(!WindowActivation::Passive.allows_focus());
    }

    #[test]
    fn topmost_reassert_fires_when_bit_is_missing_or_demoted_below_normal_window() {
        assert!(!needs_topmost_reassert(true, false));
        assert!(needs_topmost_reassert(false, false));
        assert!(needs_topmost_reassert(true, true));
        assert!(needs_topmost_reassert(false, true));
    }
}
