// SPDX-License-Identifier: MPL-2.0

//! A tile that shows what a choice looks like above its name — a theme, a
//! layout — for the few settings where a picture says more than a word.
//!
//! The preview is the caller's to paint (the tile hands it the rect and a
//! clip), so one component serves a theme swatch today and a page-width
//! diagram tomorrow without learning about either. The tile owns the frame,
//! the name, and the chosen ring.
//!
//! **A card, too** (Library PLAN.final §5.3): a taller preview
//! ([`with_preview_height`](PreviewTile::with_preview_height)), a kind glyph
//! before the name ([`with_glyph`](PreviewTile::with_glyph)), a second line
//! under it ([`with_meta`](PreviewTile::with_meta)) and the keyboard's ring
//! ([`focused`](PreviewTile::focused)). Every one is off by default, so a
//! settings tile draws exactly as it did.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{inspect, scene, theme};
use vello::Scene;
use vello::kurbo::Affine;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PreviewTile<'a> {
    pub label: &'a str,
    pub selected: bool,
    preview_h: f32,
    glyph: Option<char>,
    meta: Option<&'a str>,
    focused: bool,
    footer_h: f32,
}

impl<'a> PreviewTile<'a> {
    pub const PREVIEW_H: f32 = 64.0;
    pub const LABEL_H: f32 = 34.0;
    pub const H: f32 = Self::PREVIEW_H + Self::LABEL_H;
    pub const GAP: f32 = 10.0;
    const RADIUS: f32 = 10.0;
    const LABEL_PAD_X: f32 = 11.0;

    /// The height a card's meta line adds under the name.
    pub const META_H: f32 = 16.0;
    const GLYPH_W: f32 = 18.0;

    pub const fn new(label: &'a str, selected: bool) -> Self {
        Self {
            label,
            selected,
            preview_h: Self::PREVIEW_H,
            glyph: None,
            meta: None,
            focused: false,
            footer_h: 0.0,
        }
    }

    /// A row under the name for the caller's own controls — a hover card's
    /// buttons ([`footer_rect`](Self::footer_rect) says where). Empty by
    /// default, so a tile without one draws as it always has.
    pub const fn with_footer(mut self, footer_h: f32) -> Self {
        self.footer_h = footer_h;
        self
    }

    /// Where the caller's footer row is, under the name and any meta line.
    pub fn footer_rect(&self, rect: Rect) -> Rect {
        Rect::new(
            rect.x,
            rect.y + self.height() - self.footer_h,
            rect.w,
            self.footer_h,
        )
    }

    /// A taller (or shorter) preview area — a card's thumbnail.
    pub const fn with_preview_height(mut self, preview_h: f32) -> Self {
        self.preview_h = preview_h;
        self
    }

    /// A glyph drawn before the name: what kind of thing the card is.
    pub const fn with_glyph(mut self, glyph: char) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// A second, dimmer line under the name — when it changed, how big it is.
    pub const fn with_meta(mut self, meta: &'a str) -> Self {
        self.meta = Some(meta);
        self
    }

    /// The keyboard is on this tile: the focus ring, distinct from chosen.
    pub const fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// This tile's whole height: preview, name, and the meta line if any.
    pub fn height(&self) -> f32 {
        self.preview_h
            + Self::LABEL_H
            + if self.meta.is_some() {
                Self::META_H
            } else {
                0.0
            }
            + self.footer_h
    }

    /// Where this tile's preview is painted.
    pub fn preview_area(&self, rect: Rect) -> Rect {
        Rect::new(rect.x, rect.y, rect.w, self.preview_h)
    }

    /// Where this tile's name is painted, after its glyph: the place a host
    /// puts a rename field so it sits over the name it replaces.
    pub fn label_rect(&self, rect: Rect) -> Rect {
        let mut x = rect.x + Self::LABEL_PAD_X;
        if self.glyph.is_some() {
            x += Self::GLYPH_W + 4.0;
        }
        let w = (rect.x + rect.w - Self::LABEL_PAD_X - x).max(0.0);
        Rect::new(x, rect.y + self.preview_h, w, Self::LABEL_H)
    }

    /// `count` equal tiles across `w`, starting at (`x`, `y`).
    pub fn row(x: f32, y: f32, w: f32, count: usize) -> Vec<Rect> {
        if count == 0 {
            return Vec::new();
        }
        let tile_w = (w - Self::GAP * (count - 1) as f32) / count as f32;
        (0..count)
            .map(|i| Rect::new(x + i as f32 * (tile_w + Self::GAP), y, tile_w, Self::H))
            .collect()
    }

    /// The area the caller's preview is painted into.
    pub fn preview_rect(rect: Rect) -> Rect {
        Rect::new(rect.x, rect.y, rect.w, Self::PREVIEW_H)
    }

    #[allow(clippy::too_many_arguments)]
    #[track_caller]
    pub fn draw(
        self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        hovered: bool,
        alpha: f32,
        preview: impl FnOnce(&mut Scene, Affine, Rect),
    ) {
        let _component = inspect::scope(
            "KoruPreviewTile",
            "component",
            root,
            scene::rect(rect.x, rect.y, rect.w, rect.h),
            |r| {
                r.property(
                    "implementation",
                    "koru_ui::preview_tile::PreviewTile",
                    "shared implementation",
                );
                r.property("label", self.label, "caller label");
                r.property(
                    "selected / hovered",
                    format!("{} / {}", self.selected, hovered),
                    "instance state",
                );
                r.property("docs", "docs/features/koruui/COMPONENTS.md", "catalog");
            },
        );
        let p = theme::p();
        let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, Self::RADIUS);
        scene::fill(canvas, root, p.panel_bg.multiply_alpha(alpha), &shape);
        {
            let area = self.preview_area(rect);
            let _preview = inspect::scope(
                "Tile preview",
                "part",
                root,
                scene::rect(area.x, area.y, area.w, area.h),
                |_| {},
            );
            canvas.push_clip_layer(vello::peniko::Fill::NonZero, root, &shape);
            preview(canvas, root, area);
            canvas.pop_layer();
        }
        scene::fill(
            canvas,
            root,
            p.panel_border.multiply_alpha(alpha),
            &scene::rect(rect.x, rect.y + self.preview_h, rect.w, 1.0),
        );
        let label_y = rect.y + self.preview_h;
        let mut label_x = rect.x + Self::LABEL_PAD_X;
        if let Some(glyph) = self.glyph {
            let icon = engine.icon_layout(glyph, theme::CAPTION_ICON);
            scene::draw_layout(
                canvas,
                root,
                &icon,
                label_x + (Self::GLYPH_W - icon.width()) * 0.5,
                label_y + (Self::LABEL_H - icon.height()) * 0.5,
                Some(p.text_dim.multiply_alpha(alpha)),
            );
            label_x += Self::GLYPH_W + 4.0;
        }
        let label = engine.simple_layout(self.label, theme::role::ui());
        let label_w = (rect.x + rect.w - Self::LABEL_PAD_X - label_x).max(0.0);
        canvas.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rect(label_x, label_y, label_w, Self::LABEL_H),
        );
        crate::typography::line(
            "Tile label",
            canvas,
            root,
            &label,
            label_x,
            label_y + (Self::LABEL_H - scene::first_line_height(&label)) * 0.5,
            theme::role::ui(),
            "theme::role::ui()",
            p.text.multiply_alpha(alpha),
        );
        canvas.pop_layer();
        if let Some(meta) = self.meta {
            let meta_layout = engine.simple_layout(meta, theme::role::meta());
            let meta_y = label_y + Self::LABEL_H - 6.0;
            canvas.push_clip_layer(
                vello::peniko::Fill::NonZero,
                root,
                &scene::rect(label_x, meta_y, label_w, Self::META_H),
            );
            crate::typography::line(
                "Tile meta",
                canvas,
                root,
                &meta_layout,
                label_x,
                meta_y + (Self::META_H - scene::first_line_height(&meta_layout)) * 0.5,
                theme::role::meta(),
                "theme::role::meta()",
                p.text_dim.multiply_alpha(alpha),
            );
            canvas.pop_layer();
        }
        let (ring, width) = if self.selected {
            (p.accent, 2.0)
        } else if self.focused {
            (p.focus_ring, 2.0)
        } else if hovered {
            (p.focus_ring, theme::BORDER_W)
        } else {
            (p.panel_border, theme::BORDER_W)
        };
        scene::stroke(canvas, root, ring.multiply_alpha(alpha), width, &shape);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_share_the_row_evenly() {
        let tiles = PreviewTile::row(0.0, 0.0, 320.0, 3);
        assert_eq!(tiles.len(), 3);
        let last = tiles[2];
        assert!((last.x + last.w - 320.0).abs() < 0.01);
        assert!((tiles[0].w - tiles[1].w).abs() < 0.01);
        assert_eq!(tiles[1].x - (tiles[0].x + tiles[0].w), PreviewTile::GAP);
    }
}
