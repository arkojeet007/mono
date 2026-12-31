// SPDX-License-Identifier: MPL-2.0

//! Per-pixel alpha presentation for small shaped floating windows on Windows.
//!
//! `wgpu 28` DX12 HWND swapchains only expose `CompositeAlphaMode::Opaque`, so
//! clipping a bubble with a 1-bit GDI `SetWindowRgn` over an opaque accent fill
//! leaves stair-stepped outer corners with no anti-aliasing. Rendering the
//! bubble's `vello::Scene` into a tiny transparent `Rgba8Unorm` texture and
//! presenting premultiplied BGRA via `UpdateLayeredWindow(ULW_ALPHA)` gives
//! DWM true 8-bit anti-aliased edges on every GPU backend (DX12, Vulkan, GL)
//! and native per-pixel click-through where `alpha == 0`.

use vello::util::DeviceHandle;
use vello::{RenderParams, Renderer, Scene};
use winit::window::Window;

/// Rounded integer premultiplication guaranteeing `result <= alpha` for every
/// `(channel, alpha)` pair — required by Windows `AC_SRC_ALPHA`.
#[inline]
fn premul(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

/// Convert Vello's straight-alpha `Rgba8Unorm` rows (padded to `stride` bytes)
/// into tightly packed premultiplied BGRA8 pixels for a top-down 32-bit DIB.
pub(crate) fn write_premultiplied_bgra(
    src: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    dst: &mut [[u8; 4]],
) {
    debug_assert_eq!(dst.len(), width * height);
    for y in 0..height {
        let row = &src[y * stride..y * stride + width * 4];
        let out = &mut dst[y * width..(y + 1) * width];
        for (px, out_px) in row.chunks_exact(4).zip(out.iter_mut()) {
            let a = px[3];
            *out_px = if a == 0 {
                [0, 0, 0, 0]
            } else if a == 255 {
                [px[2], px[1], px[0], 255]
            } else {
                [premul(px[2], a), premul(px[1], a), premul(px[0], a), a]
            };
        }
    }
}

/// Row stride required by `wgpu::CommandEncoder::copy_texture_to_buffer`.
fn padded_stride(width: u32) -> u32 {
    (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}

/// Cached GPU texture + readback buffer and premultiplied BGRA DIB for one
/// floating bubble window on Windows.
#[derive(Default)]
pub struct LayeredSurface {
    #[cfg(windows)]
    gpu: Option<GpuTarget>,
    #[cfg(windows)]
    dib: Option<Dib>,
    #[cfg(windows)]
    presented: bool,
}

#[cfg(windows)]
struct GpuTarget {
    width: u32,
    height: u32,
    stride: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
}

#[cfg(windows)]
impl GpuTarget {
    fn ensure<'a>(
        slot: &'a mut Option<Self>,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> &'a Self {
        let reuse = slot
            .as_ref()
            .is_some_and(|t| t.width == width && t.height == height);
        if !reuse {
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("koru-layered-bubble"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let stride = padded_stride(width);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("koru-layered-bubble-readback"),
                size: u64::from(stride) * u64::from(height),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            *slot = Some(Self {
                width,
                height,
                stride,
                texture,
                view,
                buffer,
            });
        }
        slot.as_ref().expect("layered GPU target populated")
    }
}

#[cfg(windows)]
struct Dib {
    width: i32,
    height: i32,
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    old: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
    bits: *mut [u8; 4],
}

#[cfg(windows)]
impl Drop for Dib {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, SelectObject};
        // SAFETY: `dc`, `bitmap`, and `old` were created together in `Dib::new`
        // and owned exclusively by this struct.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(windows)]
impl Dib {
    fn new(width: i32, height: i32) -> Option<Self> {
        use std::mem::{size_of, zeroed};
        use std::ptr::null_mut;
        use windows_sys::Win32::Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
            DeleteDC, SelectObject,
        };

        if width <= 0 || height <= 0 {
            return None;
        }
        // SAFETY: all GDI handles are checked and cleaned up on any failure.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height; // top-down, no row padding for 32 bpp
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            Some(Self {
                width,
                height,
                dc,
                bitmap,
                old,
                bits: bits.cast::<[u8; 4]>(),
            })
        }
    }

    fn pixels_mut(&mut self) -> &mut [[u8; 4]] {
        let len = (self.width as usize) * (self.height as usize);
        // SAFETY: `CreateDIBSection` allocated `width * height * 4` writable
        // bytes for the lifetime of `self.bitmap`, which `self` owns exclusively.
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> Option<*mut core::ffi::c_void> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut core::ffi::c_void),
        _ => None,
    }
}

impl LayeredSurface {
    pub fn new() -> Self {
        Self::default()
    }

    /// True once at least one frame has been rasterized into the DIB and is
    /// ready to reveal without flashing an unpainted window.
    #[cfg(windows)]
    pub fn has_frame(&self) -> bool {
        self.presented && self.dib.is_some()
    }

    #[cfg(not(windows))]
    pub fn has_frame(&self) -> bool {
        false
    }

    /// Drop GPU resources before device recovery; keeps the last CPU DIB intact
    /// until the next frame renders on the replacement device.
    pub fn invalidate_gpu(&mut self) {
        #[cfg(windows)]
        {
            self.gpu = None;
        }
    }

    /// Render `scene` over a transparent background into the reusable DIB and,
    /// when `window` is already visible, commit it through `UpdateLayeredWindow`.
    #[cfg(windows)]
    pub fn present(
        &mut self,
        window: &Window,
        renderer: &mut Renderer,
        handle: &DeviceHandle,
        scene: &Scene,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        let limit = handle.device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(format!(
                "layered bubble {width}x{height} exceeds max texture size {limit}"
            ));
        }

        let target = GpuTarget::ensure(&mut self.gpu, &handle.device, width, height);
        renderer
            .render_to_texture(
                &handle.device,
                &handle.queue,
                scene,
                &target.view,
                &RenderParams {
                    base_color: vello::peniko::Color::TRANSPARENT,
                    width,
                    height,
                    antialiasing_method: crate::renderer::window_antialiasing(),
                },
            )
            .map_err(|e| format!("vello layered render failed: {e:?}"))?;

        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let mut encoder = handle
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("koru-layered-bubble-copy"),
            });
        encoder.copy_texture_to_buffer(
            target.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &target.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(target.stride),
                    rows_per_image: None,
                },
            },
            size,
        );
        let submission = handle.queue.submit([encoder.finish()]);

        let slice = target.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        handle
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: None,
            })
            .map_err(|e| format!("layered readback poll failed: {e}"))?;
        match rx.try_recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(format!("layered readback map failed: {e}")),
            Err(_) => return Err("layered readback buffer was not mapped after poll".to_owned()),
        }

        let w = i32::try_from(width).map_err(|_| "layered width overflow".to_owned())?;
        let h = i32::try_from(height).map_err(|_| "layered height overflow".to_owned())?;
        let reuse_dib = self
            .dib
            .as_ref()
            .is_some_and(|d| d.width == w && d.height == h);
        if !reuse_dib {
            self.dib = Dib::new(w, h);
        }
        let Some(dib) = self.dib.as_mut() else {
            target.buffer.unmap();
            return Err("failed to allocate layered bubble DIB".to_owned());
        };
        {
            let data = slice.get_mapped_range();
            write_premultiplied_bgra(
                &data,
                target.stride as usize,
                width as usize,
                height as usize,
                dib.pixels_mut(),
            );
        }
        target.buffer.unmap();
        self.presented = true;

        // While the window is still hidden (pre-reveal draw inside
        // `reveal_pane`), keep the rendered pixels in `self.dib` and let
        // `reveal` commit them atomically right after winit's `set_visible`.
        if window.is_visible() == Some(true) {
            if !crate::non_activating::apply_layered(window) {
                return Err("could not maintain layered passive style".to_owned());
            }
            if !self.commit_dib(window) {
                return Err("UpdateLayeredWindow failed".to_owned());
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn present(
        &mut self,
        _window: &Window,
        _renderer: &mut Renderer,
        _handle: &DeviceHandle,
        _scene: &Scene,
        _width: u32,
        _height: u32,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Reveal a hidden layered bubble without flashing an opaque rectangle.
    ///
    /// `winit`'s `set_visible(true)` runs `ShowWindow` and then rewrites the
    /// full `GWL_EXSTYLE` word (stripping `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`,
    /// and `WS_EX_LAYERED`). Installing a 0×0 clip region across `set_visible`
    /// keeps zero pixels on screen until `WS_EX_LAYERED` is restored, the empty
    /// clip is removed, and `UpdateLayeredWindow` commits the premultiplied DIB.
    #[cfg(windows)]
    pub fn reveal(&self, window: &Window) -> bool {
        use std::ptr::null_mut;
        use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};

        if !self.has_frame() {
            return false;
        }
        if window.is_visible() == Some(true) && crate::non_activating::is_layered(window) {
            if !self.commit_dib(window) {
                return false;
            }
            let _ = crate::non_activating::ensure_topmost(window);
            return true;
        }
        let Some(hwnd) = hwnd_of(window) else {
            return false;
        };
        // SAFETY: runs on the HWND's creator thread; `SetWindowRgn` owns the
        // region on success and we delete it on failure.
        unsafe {
            let empty = CreateRectRgn(0, 0, 0, 0);
            if !empty.is_null() && SetWindowRgn(hwnd, empty, 0) == 0 {
                DeleteObject(empty);
            }
        }
        window.set_visible(true);
        if !crate::non_activating::apply_layered(window) {
            window.set_visible(false);
            return false;
        }
        // SAFETY: clearing the temporary 0×0 region while `WS_EX_LAYERED` has
        // no committed bitmap keeps the window 0% visible until
        // `UpdateLayeredWindow` commits immediately below.
        unsafe {
            SetWindowRgn(hwnd, null_mut(), 0);
        }
        if !self.commit_dib(window) {
            window.set_visible(false);
            return false;
        }
        let _ = crate::non_activating::raise_topmost(window);
        true
    }

    #[cfg(not(windows))]
    pub fn reveal(&self, window: &Window) -> bool {
        window.set_visible(true);
        true
    }

    #[cfg(windows)]
    fn commit_dib(&self, window: &Window) -> bool {
        use std::ptr::null_mut;
        use windows_sys::Win32::Foundation::{POINT, SIZE};
        use windows_sys::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
        use windows_sys::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};

        let Some(dib) = self.dib.as_ref() else {
            return false;
        };
        let Some(hwnd) = hwnd_of(window) else {
            return false;
        };
        let size = SIZE {
            cx: dib.width,
            cy: dib.height,
        };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: `hwnd` is a live top-level layered window on this thread, and
        // `dib.dc` holds a valid 32-bit premultiplied BGRA bitmap of `size`.
        // Passing `pptDst = null_mut()` preserves the window's current screen
        // position so drags and `follow_companion` are never overridden.
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                null_mut(),
                &size,
                dib.dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplication_is_exact_at_extremes_and_never_exceeds_alpha() {
        for a in 0u8..=255 {
            assert_eq!(premul(0, a), 0);
            assert_eq!(premul(255, a), a);
            for c in [1u8, 64, 127, 128, 200, 254] {
                assert!(premul(c, a) <= a, "c={c}, a={a}");
            }
        }
        assert_eq!(premul(128, 128), 64);
        assert_eq!(premul(255, 0), 0);
        assert_eq!(premul(42, 255), 42);
    }

    #[test]
    fn write_premultiplied_bgra_strips_row_padding_and_swaps_rb() {
        // 2x2 image padded to 256 bytes per row (wgpu COPY_BYTES_PER_ROW_ALIGNMENT).
        let stride = 256;
        let mut src = vec![0xAAu8; stride * 2];
        // Row 0: opaque red, 50%-alpha pure green
        src[0..4].copy_from_slice(&[255, 0, 0, 255]);
        src[4..8].copy_from_slice(&[0, 255, 0, 128]);
        // Row 1: transparent garbage RGB (must become zero), semi-transparent blue
        src[stride..stride + 4].copy_from_slice(&[200, 150, 100, 0]);
        src[stride + 4..stride + 8].copy_from_slice(&[10, 20, 200, 64]);

        let mut dst = [[0u8; 4]; 4];
        write_premultiplied_bgra(&src, stride, 2, 2, &mut dst);

        assert_eq!(dst[0], [0, 0, 255, 255]);
        assert_eq!(dst[1], [0, 128, 0, 128]);
        assert_eq!(dst[2], [0, 0, 0, 0]);
        assert_eq!(
            dst[3],
            [premul(200, 64), premul(20, 64), premul(10, 64), 64]
        );
    }

    #[test]
    fn transparent_bubble_raster_produces_antialiased_premultiplied_outer_edge() {
        let mut context = crate::renderer::context();
        let mut scene = Scene::new();
        let accent = vello::peniko::Color::from_rgb8(0x4A, 0x04, 0x4E);
        let body = vello::kurbo::RoundedRect::new(8.0, 8.0, 56.0, 56.0, 15.0);
        scene.fill(
            vello::peniko::Fill::NonZero,
            vello::kurbo::Affine::IDENTITY,
            accent,
            None,
            &body,
        );
        let rgba = crate::offscreen::raster(
            &mut context,
            &scene,
            64,
            64,
            vello::peniko::Color::TRANSPARENT,
        )
        .expect("offscreen bubble raster");
        let mut bgra = vec![[0u8; 4]; 64 * 64];
        write_premultiplied_bgra(&rgba.bytes, 64 * 4, 64, 64, &mut bgra);

        // Transparent corner outside the bubble must have alpha 0 for click-through.
        assert_eq!(bgra[0], [0, 0, 0, 0]);
        // Center of the bubble must be fully opaque accent in BGRA order.
        assert_eq!(bgra[32 * 64 + 32], [0x4E, 0x04, 0x4A, 255]);
        // Every pixel must satisfy premultiplied alpha invariant (channel <= alpha),
        // and the curved corners must contain true intermediate anti-aliased alpha.
        let mut antialiased_edge_pixels = 0usize;
        for &[b, g, r, a] in &bgra {
            assert!(
                b <= a && g <= a && r <= a,
                "unpremultiplied pixel [{b},{g},{r},{a}]"
            );
            if a > 0 && a < 255 {
                antialiased_edge_pixels += 1;
            }
        }
        assert!(
            antialiased_edge_pixels >= 24,
            "expected smooth antialiased outer curve pixels, got {antialiased_edge_pixels}"
        );
    }
}
