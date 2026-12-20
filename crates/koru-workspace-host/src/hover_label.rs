// SPDX-License-Identifier: MPL-2.0

//! The label for a passive icon must extend beyond its clipped window.
//! A native tooltip follows system fonts, placement and dwell time.

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::UI::{Controls::*, WindowsAndMessaging::*};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub struct HoverLabel {
        tooltip: windows_sys::Win32::Foundation::HWND,
        // TTM_ADDTOOLW can borrow this buffer for the lifetime of the tool.
        _words: Vec<u16>,
    }

    impl HoverLabel {
        pub fn new(window: &winit::window::Window, text: &str) -> Option<Self> {
            let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            let owner = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            let mut words: Vec<u16> = text.encode_utf16().filter(|c| *c != 0).chain([0]).collect();
            // SAFETY: On the window thread. Both windows live until Drop,
            // and the text buffer stays pinned in the owning Vec.
            unsafe {
                let tooltip = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    TOOLTIPS_CLASSW,
                    std::ptr::null(),
                    WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                    0,
                    0,
                    0,
                    0,
                    owner,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                if tooltip.is_null() {
                    return None;
                }
                let mut tool: TTTOOLINFOW = std::mem::zeroed();
                tool.cbSize = std::mem::size_of_val(&tool) as u32;
                tool.hwnd = owner;
                tool.uId = owner as usize;
                tool.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
                tool.lpszText = words.as_mut_ptr();
                SendMessageW(tooltip, TTM_SETMAXTIPWIDTH, 0, 440);
                if SendMessageW(tooltip, TTM_ADDTOOLW, 0, std::ptr::addr_of!(tool) as isize) == 0 {
                    DestroyWindow(tooltip);
                    return None;
                }
                Some(Self {
                    tooltip,
                    _words: words,
                })
            }
        }
    }

    impl Drop for HoverLabel {
        fn drop(&mut self) {
            // SAFETY: the tooltip belongs to this object and this UI thread.
            unsafe {
                DestroyWindow(self.tooltip);
            }
        }
    }
}

#[cfg(windows)]
pub use platform::HoverLabel;

#[cfg(not(windows))]
pub struct HoverLabel;
#[cfg(not(windows))]
impl HoverLabel {
    pub fn new(_: &winit::window::Window, _: &str) -> Option<Self> {
        None
    }
}
