// SPDX-License-Identifier: MPL-2.0

//! **A card's miniature** (Library PLAN.final §5.4): a page drawn as its first
//! screen and a canvas as its layout, from a store preview — never from the
//! document itself.
//!
//! A miniature is laid out once, at a fixed virtual sheet [`SHEET_W`] wide,
//! into its own `Scene`; a card scales that scene to its preview area and
//! appends it. So scrolling, hovering and resizing re-lay out nothing: the
//! page's cache keeps the scene until the document's revision moves.

use std::sync::Arc;

use koru_draw::geometry::Rect;
use koru_draw::scene;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_store_wire::previews::{DocumentPreview, PreviewNode};
use vello::Scene;
use vello::kurbo::Affine;

/// The virtual sheet a miniature is laid out on: a page's text column.
pub const SHEET_W: f32 = 380.0;
const PAD: f32 = 26.0;
const INDENT: f32 = 22.0;
const BLOCK_GAP: f32 = 8.0;
/// A canvas card left to size itself has no height; this stands in for it.
const CANVAS_CARD_H: f32 = 80.0;

/// What a card scales and appends.
pub struct Miniature {
    pub scene: Arc<Scene>,
    /// The sheet height it was laid out for.
    pub sheet_h: f32,
    /// The pictures it shows: each image's content hash and where on the
    /// sheet it sits. The scene holds a placeholder there; the picture is
    /// drawn over it once its bytes are decoded ([`pictures`]).
    pub images: Vec<(String, Rect)>,
}

/// A picture ready to draw: where on the sheet, and its decoded pixels.
pub type Picture = (Rect, Arc<vello::peniko::ImageBrush>);

/// The pictures of `miniature` the cache has decoded, each at about the size
/// a card `card_w` wide shows it.
pub fn pictures(miniature: &Miniature, card_w: f32, cache: &koru_draw::ImageCache) -> Vec<Picture> {
    let k = card_w / SHEET_W;
    miniature
        .images
        .iter()
        .filter_map(|(hash, at)| {
            // Twice the drawn size, for a high-density screen.
            let wanted = (at.w.max(at.h) * k * 2.0).ceil().max(1.0) as u32;
            Some((*at, cache.scaled(hash, wanted)?))
        })
        .collect()
}

/// Paint `miniature` into `area`: scaled from the sheet to the area's width,
/// clipped to it, with its `pictures` over their placeholders.
pub fn paint(
    miniature: &Miniature,
    scene_out: &mut Scene,
    root: Affine,
    area: Rect,
    pictures: &[Picture],
) {
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    let k = area.w / SHEET_W;
    scene_out.push_clip_layer(
        vello::peniko::Fill::NonZero,
        root,
        &scene::rect(area.x, area.y, area.w, area.h),
    );
    scene_out.append(
        &miniature.scene,
        Some(root * Affine::translate((area.x as f64, area.y as f64)) * Affine::scale(k as f64)),
    );
    for (at, brush) in pictures {
        let to = Rect::new(area.x + at.x * k, area.y + at.y * k, at.w * k, at.h * k);
        let (iw, ih) = (brush.image.width as f32, brush.image.height as f32);
        if to.w <= 0.0 || to.h <= 0.0 || iw <= 0.0 || ih <= 0.0 {
            continue;
        }
        // Cover the placeholder, cropped to it, as a thumbnail does.
        let s = (to.w / iw).max(to.h / ih);
        let (x, y) = (to.x + (to.w - iw * s) * 0.5, to.y + (to.h - ih * s) * 0.5);
        scene_out.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rrect(to.x, to.y, to.w, to.h, 6.0 * k),
        );
        scene::draw_image(
            scene_out,
            root * Affine::translate((x as f64, y as f64)) * Affine::scale(s as f64),
            brush,
        );
        scene_out.pop_layer();
    }
    scene_out.pop_layer();
}

/// Paint a picture over `area`, covering it and cropped to it, as a
/// thumbnail does: an external picture's card.
pub fn paint_cover(
    scene_out: &mut Scene,
    root: Affine,
    area: Rect,
    brush: &vello::peniko::ImageBrush,
) {
    let (iw, ih) = (brush.image.width as f32, brush.image.height as f32);
    if area.w <= 0.0 || area.h <= 0.0 || iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let s = (area.w / iw).max(area.h / ih);
    let (x, y) = (
        area.x + (area.w - iw * s) * 0.5,
        area.y + (area.h - ih * s) * 0.5,
    );
    scene_out.push_clip_layer(
        vello::peniko::Fill::NonZero,
        root,
        &scene::rect(area.x, area.y, area.w, area.h),
    );
    scene::draw_image(
        scene_out,
        root * Affine::translate((x as f64, y as f64)) * Affine::scale(s as f64),
        brush,
    );
    scene_out.pop_layer();
}

/// The content hash of `node`'s picture, if it is one.
pub(super) fn picture_of(node: &PreviewNode) -> Option<&String> {
    let image = node.kind == "image"
        || node
            .mime
            .as_deref()
            .is_some_and(|mime| mime.starts_with("image/"));
    node.blob.as_ref().filter(|_| image)
}

/// The sheet height that keeps `area`'s proportions.
pub fn sheet_h_for(area_w: f32, area_h: f32) -> f32 {
    if area_w <= 0.0 {
        return SHEET_W;
    }
    SHEET_W * area_h / area_w
}

/// A page's first screen: its title, then its blocks — headings larger, list
/// items marked, a checked task checked, a picture or a table as a block.
pub fn page(engine: &mut TextEngine, preview: &DocumentPreview, sheet_h: f32) -> Miniature {
    let mut out = Scene::new();
    let p = theme::p();
    let root = Affine::IDENTITY;
    let width = SHEET_W - 2.0 * PAD;
    let mut y = PAD;
    let mut numbered = 0usize;
    // **A list's style is its container's** (a block that holds blocks is a
    // container): the items under a `listblock` are its rows and carry no
    // style of their own, so each takes the style of the list it sits in.
    let mut lists: Vec<(usize, Option<String>)> = Vec::new();
    let mut images = Vec::new();
    for node in &preview.nodes {
        while lists.last().is_some_and(|(depth, _)| *depth >= node.depth) {
            lists.pop();
        }
        if node.kind == "listblock" {
            lists.push((node.depth, node.list_style.clone()));
            numbered = 0;
            continue;
        }
        let in_list = lists
            .last()
            .filter(|(depth, _)| *depth + 1 == node.depth)
            .and_then(|(_, style)| style.clone());
        if y > sheet_h {
            break;
        }
        if node.depth == 0 {
            // The document's root: its title.
            if !node.text.is_empty() {
                let title = engine.simple_layout_wrapped(&node.text, theme::role::title(), width);
                scene::draw_layout(&mut out, root, &title, PAD, y, Some(p.text));
                y += title.height() + BLOCK_GAP * 2.0;
            }
            continue;
        }
        let x = PAD + INDENT * node.depth.saturating_sub(1) as f32;
        let line_w = (SHEET_W - PAD - x).max(INDENT);
        let style = node.list_style.clone().or(in_list);
        let gap = if style.is_some() {
            BLOCK_GAP * 0.5
        } else {
            BLOCK_GAP
        };
        y += block(
            engine,
            &mut out,
            node,
            style.as_deref(),
            x,
            y,
            line_w,
            &mut numbered,
            &mut images,
        ) + gap;
    }
    Miniature {
        scene: Arc::new(out),
        sheet_h,
        images,
    }
}

/// One block of a page at (`x`, `y`); answers the height it took.
#[allow(clippy::too_many_arguments)]
fn block(
    engine: &mut TextEngine,
    out: &mut Scene,
    node: &PreviewNode,
    list_style: Option<&str>,
    x: f32,
    y: f32,
    width: f32,
    numbered: &mut usize,
    images: &mut Vec<(String, Rect)>,
) -> f32 {
    let p = theme::p();
    let root = Affine::IDENTITY;
    match node.kind.as_str() {
        "image" | "file" => {
            let h = 110.0;
            scene::fill(
                out,
                root,
                p.panel_border,
                &scene::rrect(x, y, width, h, 6.0),
            );
            if let Some(hash) = picture_of(node) {
                images.push((hash.clone(), Rect::new(x, y, width, h)));
            }
            return h;
        }
        "table" => {
            let h = 72.0;
            for row in 0..4 {
                let ry = y + row as f32 * 18.0;
                scene::fill(out, root, p.panel_border, &scene::rect(x, ry, width, 1.0));
            }
            for col in 0..4 {
                let cx = x + col as f32 * width / 3.0;
                scene::fill(
                    out,
                    root,
                    p.panel_border,
                    &scene::rect(cx.min(x + width - 1.0), y, 1.0, 54.0),
                );
            }
            return h;
        }
        "divider" => {
            scene::fill(
                out,
                root,
                p.panel_border,
                &scene::rect(x, y + 6.0, width, 1.0),
            );
            return 12.0;
        }
        _ => {}
    }
    if node.text.is_empty() {
        return if node.kind == "paragraph" { 10.0 } else { 0.0 };
    }
    let style = match node.heading {
        Some(1) => theme::role::title(),
        Some(2) => theme::role::subtitle(),
        Some(3) => theme::role::section_heading(),
        Some(_) => theme::role::ui().with_weight(theme::FontWeight::SemiBold),
        None => theme::role::body(),
    };
    let mut text_x = x;
    let marker = 16.0;
    match list_style {
        Some("checkbox") => {
            let s = 10.0;
            let box_y = y + 4.0;
            let shape = scene::rrect(x, box_y, s, s, 2.0);
            if node.done {
                scene::fill(out, root, p.accent, &shape);
            } else {
                scene::stroke(out, root, p.text_dim, 1.2, &shape);
            }
            text_x += marker;
            *numbered = 0;
        }
        Some("bullet") => {
            scene::fill(
                out,
                root,
                p.text_dim,
                &scene::rrect(x + 3.0, y + 7.0, 4.0, 4.0, 2.0),
            );
            text_x += marker;
            *numbered = 0;
        }
        Some("number") | Some("letter") => {
            *numbered += 1;
            let n = engine.simple_layout(&format!("{numbered}."), theme::role::body());
            scene::draw_layout(out, root, &n, x, y, Some(p.text_dim));
            text_x += marker + 4.0;
        }
        _ => *numbered = 0,
    }
    let text = engine.simple_layout_wrapped(&node.text, style, (x + width - text_x).max(INDENT));
    let colour = if node.done { p.text_dim } else { p.text };
    scene::draw_layout(out, root, &text, text_x, y, Some(colour));
    text.height()
}

/// A canvas's layout: each card where it sits, scaled to the sheet, with the
/// start of its text. `None` when nothing on it has a place yet.
pub fn canvas(
    engine: &mut TextEngine,
    preview: &DocumentPreview,
    sheet_h: f32,
) -> Option<Miniature> {
    let placed: Vec<(&PreviewNode, f32, f32, f32, f32)> = preview
        .nodes
        .iter()
        .filter_map(|node| {
            let place = node.place?;
            let w = if place.w > 0 { place.w as f32 } else { 160.0 };
            let h = place.h.map_or(CANVAS_CARD_H, |h| h as f32);
            Some((node, place.x as f32, place.y as f32, w, h))
        })
        .collect();
    if placed.is_empty() {
        return None;
    }
    let min_x = placed.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
    let min_y = placed.iter().map(|c| c.2).fold(f32::INFINITY, f32::min);
    let max_x = placed
        .iter()
        .map(|c| c.1 + c.3)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = placed
        .iter()
        .map(|c| c.2 + c.4)
        .fold(f32::NEG_INFINITY, f32::max);
    let (span_w, span_h) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
    let inner_w = SHEET_W - 2.0 * PAD;
    let inner_h = (sheet_h - 2.0 * PAD).max(1.0);
    let k = (inner_w / span_w).min(inner_h / span_h).min(1.0);
    let off_x = PAD + (inner_w - span_w * k) * 0.5;
    let off_y = PAD + (inner_h - span_h * k) * 0.5;
    let mut out = Scene::new();
    let p = theme::p();
    let root = Affine::IDENTITY;
    let mut images = Vec::new();
    for (node, x, y, w, h) in placed {
        let rect = Rect::new(
            off_x + (x - min_x) * k,
            off_y + (y - min_y) * k,
            w * k,
            h * k,
        );
        if let Some(hash) = picture_of(node) {
            images.push((hash.clone(), rect));
        }
        let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, 6.0 * k.max(0.3));
        scene::fill(&mut out, root, p.panel_bg, &shape);
        scene::stroke(&mut out, root, p.panel_border, 1.0, &shape);
        if !node.text.is_empty() && rect.w > 24.0 && rect.h > 16.0 {
            let text = engine.simple_layout_wrapped(&node.text, theme::role::ui(), rect.w - 12.0);
            out.push_clip_layer(
                vello::peniko::Fill::NonZero,
                root,
                &scene::rect(rect.x, rect.y, rect.w, rect.h),
            );
            scene::draw_layout(
                &mut out,
                root,
                &text,
                rect.x + 6.0,
                rect.y + 4.0,
                Some(p.text),
            );
            out.pop_layer();
        }
    }
    Some(Miniature {
        scene: Arc::new(out),
        sheet_h,
        images,
    })
}

#[cfg(test)]
mod tests;
