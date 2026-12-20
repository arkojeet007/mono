// SPDX-License-Identifier: MPL-2.0

//! The Koru mark as a component: one draw path for every surface, with size
//! and colour as declared properties.
//!
//! The bitmap, its mip chain and the channel tint stay in
//! [`koru_draw::brand`]; this component is the boundary that owns them in a
//! hierarchy — a pick names **KoruLogo** with its actual size and colour
//! treatment rather than an anonymous raster rect.

use koru_draw::geometry::Rect;
use koru_draw::{brand, inspect, scene, theme};
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Color;

#[derive(Copy, Clone, Debug, PartialEq)]
enum Tone {
    /// Follow the active theme's Appearance logo tone (colorful by default).
    Theme,
    /// Always draw the untinted colorful mark (e.g. the Colorful swatch).
    Colorful,
    /// Monochrome recolor of the brand alpha to an explicit caller color.
    Tint(Color),
}

/// The product mark, square.
///
/// ```ignore
/// KoruLogo::new(34.0).draw(canvas, root, area.x + 44.0, 40.0);
/// KoruLogo::new(20.0).tint(theme::p().text).draw(canvas, root, x, y);
/// ```
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct KoruLogo {
    size: f32,
    tone: Tone,
}

impl KoruLogo {
    pub const fn new(size: f32) -> Self {
        Self {
            size,
            tone: Tone::Theme,
        }
    }

    /// Always draw the untinted colorful mark, ignoring the Appearance logo
    /// tone preference.
    pub const fn colorful(mut self) -> Self {
        self.tone = Tone::Colorful;
        self
    }

    /// Recolor the mark to one color — the brand alpha is the shape, the
    /// color the fill. Without it the mark follows the Appearance logo tone
    /// (colorful by default).
    pub const fn tint(mut self, color: Color) -> Self {
        self.tone = Tone::Tint(color);
        self
    }

    pub const fn size(&self) -> f32 {
        self.size
    }

    #[track_caller]
    pub fn draw(&self, canvas: &mut Scene, root: Affine, x: f32, y: f32) {
        let _logo = inspect::scope(
            "KoruLogo",
            "component",
            root,
            scene::rect(x, y, self.size, self.size),
            |r| {
                r.property("implementation", "koru_ui::logo", "shared implementation");
                r.property("size", self.size, "caller property; logical units, square");
                match self.tone {
                    Tone::Tint(color) => r.property(
                        "colour",
                        inspect::color(color),
                        "caller tint; monochrome recolor of the brand alpha",
                    ),
                    Tone::Colorful => r.property(
                        "colour",
                        "brand bitmap",
                        "koru_draw::brand colorful master; ignores logo tone preference",
                    ),
                    Tone::Theme => match theme::logo_color(theme::is_dark()) {
                        Some(rgb) => r.property(
                            "colour",
                            inspect::color(theme::rgb_hex(rgb)),
                            "Appearance logo tone for the active theme",
                        ),
                        None => {
                            r.property("colour", "brand bitmap", "koru_draw::brand colorful master")
                        }
                    },
                }
                r.property("docs", "docs/features/koruui/COMPONENTS.md", "catalog");
            },
        );
        let area = Rect::new(x, y, self.size, self.size);
        match self.tone {
            Tone::Tint(color) => {
                let [r, g, b, a] = color.components;
                brand::draw_logo_tinted(
                    canvas,
                    root,
                    area,
                    [
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8,
                        (a * 255.0).round() as u8,
                    ],
                );
            }
            Tone::Colorful => brand::draw_logo_colorful(canvas, root, area),
            Tone::Theme => brand::draw_logo(canvas, root, area),
        }
    }
}

#[cfg(test)]
mod tests;
