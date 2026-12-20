// SPDX-License-Identifier: MPL-2.0
//! Windows clips the entire menu to its frame, including any shadow.
//! A hit-transparent layer owned by that menu carries just the soft edge.

use super::*;
use windows_sys::Win32::Foundation::POINT;

pub(super) struct Shadow {
    layer: HWND,
    popup: HWND,
}

impl Drop for Shadow {
    fn drop(&mut self) {
        // SAFETY: Windows normally destroys owned windows with the menu.
        // If it kept the popup alive, retire only our own layer.
        unsafe {
            if GetWindow(self.layer, GW_OWNER) == self.popup {
                DestroyWindow(self.layer);
            }
        }
    }
}

impl Shadow {
    pub(super) fn show(popup: HWND, scale: f64) -> Option<Self> {
        // SAFETY: the owner is the live popup on this thread. No input,
        // focus or taskbar entry belongs to the transparent shadow.
        unsafe {
            let mut rect = zeroed();
            let mut at: POINT = zeroed();
            let mut enabled = 0i32;
            if SystemParametersInfoW(SPI_GETDROPSHADOW, 0, (&raw mut enabled).cast(), 0) == 0
                || enabled == 0
                || GetClientRect(popup, &mut rect) == 0
                || ClientToScreen(popup, &mut at) == 0
            {
                return None;
            }
            let pad = (-scene::panel_bounds(0., 0., 1., 1., scene::Elevation::Raised).x
                * scale as f32)
                .ceil() as i32;
            let size = SIZE {
                cx: rect.right + 2 * pad,
                cy: rect.bottom + 2 * pad,
            };
            at.x -= pad;
            at.y -= pad;
            let layer = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                at.x,
                at.y,
                size.cx,
                size.cy,
                popup,
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if layer.is_null() {
                return None;
            }
            let shadow = Self { layer, popup };
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size.cx;
            info.bmiHeader.biHeight = -size.cy;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            // A top-down DIB has exactly four bytes per pixel, with no padding.
            let pixels = std::slice::from_raw_parts_mut(
                bits.cast::<[u8; 4]>(),
                size.cx as usize * size.cy as usize,
            );
            paint(pixels, size, pad, scale as f32);
            let old = SelectObject(dc, bitmap);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                layer,
                null_mut(),
                &at,
                &size,
                dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            if ok == 0 {
                return None;
            }
            ShowWindow(layer, SW_SHOWNOACTIVATE);
            hide_stock_shadow(popup);
            Some(shadow)
        }
    }
}

// Some Windows versions add a second, hard-edged shadow immediately
// behind the menu. Touch only the matching auxiliary on our own thread,
// once our replacement is visible. Leave system settings unchanged.
fn hide_stock_shadow(popup: HWND) {
    // SAFETY: these are synchronous window queries. The thread, class
    // and bounds guard against hiding an unrelated window in the z-order.
    unsafe {
        let stock = GetWindow(popup, GW_HWNDNEXT);
        let mut class = [0u16; 16];
        let mut frame: RECT = zeroed();
        let mut shadow: RECT = zeroed();
        if !stock.is_null()
            && GetWindowThreadProcessId(stock, null_mut())
                == GetWindowThreadProcessId(popup, null_mut())
            && GetClassNameW(stock, class.as_mut_ptr(), class.len() as i32) == 9
            && class[..9].iter().copied().eq("SysShadow".encode_utf16())
            && GetWindowRect(popup, &mut frame) != 0
            && GetWindowRect(stock, &mut shadow) != 0
            && (frame.left, frame.top) == (shadow.left, shadow.top)
            && shadow.right >= frame.right
            && shadow.bottom >= frame.bottom
        {
            ShowWindow(stock, SW_HIDE);
        }
    }
}

pub(super) fn paint(pixels: &mut [[u8; 4]], size: SIZE, pad: i32, scale: f32) {
    let palette = theme::p();
    let [r, g, b, alpha] = palette.panel_shadow.to_rgba8().to_u8_array();
    let border = palette.panel_border.to_rgba8().to_u8_array();
    let fill = palette.panel_bg.to_rgba8().to_u8_array();
    let (cx, cy) = (size.cx as f32 / 2., size.cy as f32 / 2.);
    let radius = theme::NAV_PAD * scale;
    let edge = pad as f32 + radius;
    let distance = |x: f32, y: f32| {
        let dx = (x.abs() - cx + edge).max(0.);
        let dy = (y.abs() - cy + edge).max(0.);
        (dx * dx + dy * dy).sqrt() - radius
    };
    // Approximate the panel's overlapping quadratic shadow rings with
    // a cubic falloff. Leave the entire client interior transparent.
    let dy = 3. * scale;
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let x = (i % size.cx as usize) as f32 + 0.5 - cx;
        let y = (i / size.cx as usize) as f32 + 0.5 - cy;
        let d = distance(x, y);
        if d < -1.5 {
            *pixel = [0; 4];
            continue;
        }
        let t = (1. - distance(x, y - dy) / (pad as f32 - dy)).clamp(0., 1.);
        // Antialias the hairline over the binary native clip. The DIB
        // uses premultiplied BGRA, so all three weights include coverage.
        let cover = (0.5 - d).clamp(0., 1.);
        let inside = (-0.5 - d).clamp(0., 1.);
        let shade = f32::from(alpha) / 255. * 0.48 * t * t * t * (1. - cover);
        let channel = |i: usize, color: u8| {
            (f32::from(color) * shade
                + f32::from(border[i]) * (cover - inside)
                + f32::from(fill[i]) * inside)
                .round() as u8
        };
        *pixel = [
            channel(2, b),
            channel(1, g),
            channel(0, r),
            ((cover + shade) * 255.).round() as u8,
        ];
    }
}
