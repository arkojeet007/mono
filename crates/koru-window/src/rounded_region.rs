// SPDX-License-Identifier: MPL-2.0

//! Native clipping for softly rounded utility windows.
//!
//! DX12 surfaces created from an HWND advertise only opaque composition through
//! wgpu 28. A zero-alpha Vello clear therefore becomes black on Windows. A
//! window region is the reliable boundary there: pixels outside the surface do
//! not belong to the window and cannot be composited as an opaque rectangle.

use koru_draw::geometry::Rect;

mod layered;
pub use layered::LayeredSurface;

/// A bubble and its optional count capsule, in the logical coordinates in
/// which they were painted. Their union is also the native hit target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatingShape {
    pub body: Rect,
    pub radius: f32,
    pub badge: Option<Rect>,
}

impl FloatingShape {
    /// Refuse a platform without native clipping. A transparent rectangle
    /// would still intercept clicks outside the shape.
    #[cfg(not(windows))]
    pub fn apply(self, _window: &winit::window::Window, _scale: f64) -> bool {
        false
    }

    #[cfg(windows)]
    pub fn apply(self, window: &winit::window::Window, scale: f64) -> bool {
        let size = window.inner_size();
        let Some((body, badge)) = self.regions(size.width, size.height, scale) else {
            return false;
        };
        install(window, || native_region(body, badge))
    }

    #[cfg(any(windows, test))]
    fn regions(
        self,
        width: u32,
        height: u32,
        scale: f64,
    ) -> Option<(RegionGeometry, Option<RegionGeometry>)> {
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let region = |rect: Rect, radius: f32| {
            let edge = |v: f32, limit: u32| {
                let px = (f64::from(v) * scale).round();
                (0.0..=f64::from(limit.min(i32::MAX as u32)))
                    .contains(&px)
                    .then_some(px as i32)
            };
            let left = edge(rect.x, width)?;
            let top = edge(rect.y, height)?;
            let right = edge(rect.x + rect.w, width)?;
            let bottom = edge(rect.y + rect.h, height)?;
            if right <= left || bottom <= top || !radius.is_finite() || radius <= 0.0 {
                return None;
            }
            let diameter = (2.0 * f64::from(radius) * scale)
                .clamp(1.0, f64::from((right - left).min(bottom - top)));
            Some(RegionGeometry {
                left,
                top,
                right,
                bottom,
                diameter,
            })
        };
        let body = region(self.body, self.radius)?;
        let badge = match self.badge {
            Some(rect) => Some(region(rect, rect.h.min(rect.w) / 2.0)?),
            None => None,
        };
        Some((body, badge))
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq)]
struct RegionGeometry {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    diameter: f64,
}

#[cfg(any(windows, test))]
fn geometry(width: u32, height: u32, scale_factor: f64) -> Option<RegionGeometry> {
    let width = i32::try_from(width).ok()?;
    let height = i32::try_from(height).ok()?;
    if width <= 0 || height <= 0 {
        return None;
    }
    let diameter = (f64::from(koru_draw::theme::PAGE_RADIUS) * 2.0 * scale_factor)
        .round()
        .clamp(1.0, f64::from(width.min(height)));
    Some(RegionGeometry {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
        diameter,
    })
}

#[cfg(windows)]
pub(crate) fn apply(window: &winit::window::Window) -> bool {
    let size = window.inner_size();
    let Some(g) = geometry(size.width, size.height, window.scale_factor()) else {
        return false;
    };
    install(window, || {
        use windows_sys::Win32::Graphics::Gdi::CreateRoundRectRgn;
        let d = g.diameter as i32;
        // SAFETY: the utility window bounds and diameter were checked above.
        let region = unsafe { CreateRoundRectRgn(g.left, g.top, g.right, g.bottom, d, d) };
        (!region.is_null()).then_some(region)
    })
}

#[cfg(windows)]
fn install(
    window: &winit::window::Window,
    make_region: impl FnOnce() -> Option<windows_sys::Win32::Graphics::Gdi::HRGN>,
) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, SetWindowRgn};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let hwnd = handle.hwnd.get() as *mut core::ffi::c_void;

    let Some(region) = make_region() else {
        return false;
    };
    // SAFETY: this runs on the HWND's creator thread. SetWindowRgn takes
    // ownership of a successfully installed region. On failure it remains ours.
    unsafe {
        if SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
            return false;
        }
    }
    true
}

/// Keep every pixel touched by the bubble's antialiased curves. GDI's
/// CreateRoundRectRgn cuts away the partially covered pixels. For each
/// corner row use the arc at its innermost edge, mirrored on all four
/// corners. The overlapping rectangles are built only on a shape change.
/// The caller gives the returned region to the OS or deletes it.
#[cfg(windows)]
fn native_region(
    g: RegionGeometry,
    badge: Option<RegionGeometry>,
) -> Option<windows_sys::Win32::Graphics::Gdi::HRGN> {
    use windows_sys::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetRectRgn,
    };

    // SAFETY: every region handle is checked before use. CombineRgn can
    // write back to its first input. It never owns the second input.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return None;
        }
        let strip = CreateRectRgn(0, 0, 0, 0);
        if strip.is_null() {
            DeleteObject(region);
            return None;
        }
        for shape in std::iter::once(g).chain(badge) {
            let r = shape.diameter / 2.;
            let mut previous = None;
            for y in 0..r.ceil() as i32 {
                let dy = (r - f64::from(y + 1)).max(0.);
                let x = (r - (r * r - dy * dy).sqrt()).floor() as i32;
                if previous == Some(x) {
                    continue;
                }
                if SetRectRgn(
                    strip,
                    shape.left + x,
                    shape.top + y,
                    shape.right - x,
                    shape.bottom - y,
                ) == 0
                    || CombineRgn(region, region, strip, RGN_OR) == 0
                {
                    DeleteObject(strip);
                    DeleteObject(region);
                    return None;
                }
                if x == 0 {
                    break;
                }
                previous = Some(x);
            }
        }
        DeleteObject(strip);
        Some(region)
    }
}

#[cfg(not(windows))]
pub(crate) fn apply(_window: &winit::window::Window) -> bool {
    true
}

#[cfg(test)]
mod tests;
