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

/// Apply and verify the passive style on a host-created native window.
#[cfg(windows)]
pub fn apply(window: &winit::window::Window) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW,
    };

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
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, passive_style(styles));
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
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW,
    };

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
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, passive_layered_style(styles));
        is_passive_layered_style(GetWindowLongPtrW(hwnd, GWL_EXSTYLE))
    }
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
}
