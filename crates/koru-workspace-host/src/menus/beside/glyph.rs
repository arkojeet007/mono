// SPDX-License-Identifier: MPL-2.0

//! The native menu paints into an HDC. Sample the same 24-unit vector
//! outlines as the rest of Koru once per popup, then tint on hover.
use super::*;
use vello::kurbo::{BezPath, Cap, Join, Shape, Stroke, stroke};

pub(super) struct Mask {
    pub side: i32,
    pub(super) alpha: Vec<u8>,
}

impl Mask {
    pub(super) fn new(icon: char, side: i32) -> Option<Self> {
        let def = icons::vector_def(icon)?;
        let stroke_path = BezPath::from_svg(def.stroke_d).ok()?;
        let fill = BezPath::from_svg(def.fill_d).ok()?;
        let style = Stroke::new(icons::DEFAULT_STROKE_WIDTH)
            .with_caps(Cap::Round)
            .with_join(Join::Round);
        let outline = stroke(&stroke_path, &style, &Default::default(), 0.08);
        let mut alpha = Vec::with_capacity((side * side) as usize);
        let step = 24. / f64::from(side * 2);
        for y in 0..side {
            for x in 0..side {
                let mut samples = 0;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = (
                        (f64::from(2 * x + dx) + 0.5) * step,
                        (f64::from(2 * y + dy) + 0.5) * step,
                    )
                        .into();
                    if outline.contains(p) || fill.contains(p) {
                        samples += 1;
                    }
                }
                alpha.push(samples);
            }
        }
        Some(Self { side, alpha })
    }

    pub(super) fn draw(&self, dc: HDC, x: i32, y: i32, ink: Color, bg: Color) {
        let ink = ink.to_rgba8().to_u8_array();
        let bg = bg.to_rgba8().to_u8_array();
        let pixels: Vec<[u8; 4]> = self
            .alpha
            .iter()
            .map(|&a| {
                let a = u16::from(a);
                let channel =
                    |i: usize| ((u16::from(ink[i]) * a + u16::from(bg[i]) * (4 - a)) / 4) as u8;
                [channel(2), channel(1), channel(0), 0]
            })
            .collect();
        let size = self.side;
        // SAFETY: a top-down RGB DIB with four bytes per pixel and no
        // extra stride. GDI consumes the borrowed pixels before returning.
        unsafe {
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size;
            info.bmiHeader.biHeight = -size;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biPlanes = 1;
            StretchDIBits(
                dc,
                x,
                y,
                size,
                size,
                0,
                0,
                size,
                size,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
}
