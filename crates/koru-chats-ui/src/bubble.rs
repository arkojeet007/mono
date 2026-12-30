// SPDX-License-Identifier: MPL-2.0
//! A single measured control. Its two painted outlines are also supplied
//! to the native window, including the part of the count above the icon.

use koru_draw::{
    el::{self, ElState, FrameCx, Leaf},
    geometry::Rect,
    icons, scene,
    text::TextEngine,
    theme::{self, Metric},
};
use vello::{Scene, kurbo::Affine};

pub const SIZE: f32 = 64.;
const BODY: Metric = Metric::new("Floating chat body", 48.);
const BADGE: Metric = Metric::new("Floating chat count", 18.);
// The 41px face has 28% corners. Keep the surrounding curves concentric.
pub const RADIUS: f32 = 15.;
const FACE_INSET: f32 = 3.5;

fn inset(r: Rect, by: f32) -> Rect {
    Rect::new(r.x + by, r.y + by, r.w - 2. * by, r.h - 2. * by)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub body: Rect,
    pub badge: Option<Rect>,
    pub radius: f32,
}

impl Shape {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let inside = |r: Rect, radius: f32| {
            let xx = x.clamp(r.x + radius, (r.x + r.w - radius).max(r.x + radius));
            let yy = y.clamp(r.y + radius, (r.y + r.h - radius).max(r.y + radius));
            (x - xx).hypot(y - yy) <= radius
        };
        inside(self.body, self.radius) || self.badge.is_some_and(|r| inside(r, r.h * 0.5))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Bubble {
    pub count: Option<String>,
    /// One personal or chosen Bot, or the workspace's four most recent Bots.
    /// The window clones this leaf for animation without copying the names.
    pub faces: std::sync::Arc<[(u8, String)]>,
    pub room: Option<(Option<crate::inbox::RoomAvatar>, String)>,
    pub pose: koru_draw::face::FacePose,
    pub unread: bool,
    pub stale: bool,
    pub open: bool,
    pub hover: bool,
    pub rtl: bool,
}

impl Bubble {
    // Only the inside edge of the accent moves. The native mask, avatar
    // and hit target stay fixed when the pointer enters or Chats opens.
    fn ring_width(&self, body: Rect) -> f32 {
        let width = if self.hover || self.open { 2.5 } else { 2. };
        width * body.w / BODY.value
    }

    fn face_bounds(&self, body: Rect) -> Rect {
        // Some avatar styles have no animated features. A small inward
        // pulse keeps work visible for every style without moving the ring.
        let pulse = self.pose.elapsed_ms.map_or(0., |ms| {
            let phase = (ms % 1600) as f32 * std::f32::consts::TAU / 1600.;
            0.6 * (1. - phase.cos())
        });
        inset(body, (FACE_INSET + pulse) * body.w / BODY.value)
    }

    // Split each column only when it has two faces. Three Bots get a
    // full-height lead face and two smaller tiles on the trailing side.
    fn face_tile(&self, at: Rect, index: usize) -> Rect {
        let count = self.faces.len();
        if count <= 1 {
            return at;
        }
        let step = at.w * 21. / 41.;
        let side = at.w - step;
        let trailing = if count == 3 {
            index != 0
        } else {
            index % 2 == 1
        };
        let split = count == 4 || count == 3 && trailing;
        Rect::new(
            at.x + if trailing != self.rtl { step } else { 0. },
            at.y + if index >= 2 { step } else { 0. },
            side,
            if split { side } else { at.h },
        )
    }

    fn draw_faces(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
    ) {
        use koru_draw::face::{Face, FacePose};
        use vello::peniko::Fill;
        if let [(id, name)] = self.faces.as_ref() {
            Face::new(*id, name)
                .posed(self.pose)
                .draw_in(scene, root, engine, at, cx.palette());
            return;
        }
        let bounds = scene::rrect(at.x, at.y, at.w, at.h, at.w * 0.28);
        scene.push_clip_layer(Fill::NonZero, root, &bounds);
        for (index, (id, name)) in self.faces.iter().take(4).enumerate() {
            let tile = self.face_tile(at, index);
            let clip = scene::rect(tile.x, tile.y, tile.w, tile.h);
            scene.push_clip_layer(Fill::NonZero, root, &clip);
            let _tile = koru_draw::inspect::clip(root, clip);
            // Keep the artwork square, centering the crop in a tall tile.
            let side = tile.h.max(tile.w * 1.12);
            let (x, y) = tile.centre();
            let pose = self
                .pose
                .elapsed_ms
                .map_or(FacePose::STILL, |ms| FacePose::at(ms, *id));
            Face::new(*id, name).posed(pose).draw_in(
                scene,
                root,
                engine,
                Rect::new(x - side * 0.5, y - side * 0.5, side, side),
                cx.palette(),
            );
            scene.pop_layer();
        }
        scene.pop_layer();
    }

    pub fn shape(&self, viewport: (f32, f32)) -> Shape {
        let (w, h) = viewport;
        let scale = w.min(h) / SIZE;
        let side = BODY.value * scale;
        let body = Rect::new((w - side) * 0.5, (h - side) * 0.5, side, side);
        let d = BADGE.value * scale;
        let radius = RADIUS * scale;
        let badge = if let Some(n) = &self.count {
            let width = ((n.chars().count() as f32 * 8. + 10.) * scale).clamp(d, w);
            Some(Rect::new(
                if self.rtl { 0. } else { w - width },
                0.,
                width,
                width.min(d),
            ))
        } else if self.unread {
            // Center the unread dot on the 45° point of the accent curve.
            let dot = 10. * scale;
            let offset = radius * (1. - std::f32::consts::FRAC_1_SQRT_2);
            let cx = if self.rtl {
                body.x + offset
            } else {
                body.x + body.w - offset
            };
            Some(Rect::new(
                cx - dot / 2.,
                body.y + offset - dot / 2.,
                dot,
                dot,
            ))
        } else {
            None
        };
        Shape {
            body,
            badge,
            radius,
        }
    }

    pub fn element(self, label: String) -> el::El {
        el::row("Floating chat")
            .id(el::Key::surface("floating-chat", "icon"))
            .semantics(el::Role::Button)
            .name_text(label)
            .action(el::Action::Click)
            .hit()
            .focusable()
            .child(
                el::leaf("Floating icon and count", self)
                    .decorative()
                    .fill(),
            )
    }
}

impl Leaf for Bubble {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (SIZE, SIZE)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let root = root * Affine::translate((at.x as f64, at.y as f64));
        let Shape {
            body,
            badge,
            radius,
        } = self.shape((at.w, at.h));
        let p = cx.palette();
        // A centered outline gets cut in half by the native window region.
        // Use an opaque accent base and leave a contrasting gap to the face.
        let mut panel = scene::Panel::popover(radius).borderless().fill(p.accent);
        panel.elevation = scene::Elevation::Flat;
        let _bubble =
            scene::floating_panel_scope(scene, root, body.x, body.y, body.w, body.h, &panel);
        let ring = self.ring_width(body);
        let inner = inset(body, ring);
        scene::fill(
            scene,
            root,
            if self.open && self.faces.is_empty() && self.room.is_none() {
                p.text
            } else {
                p.panel_bg
            },
            &scene::rrect(inner.x, inner.y, inner.w, inner.h, radius - ring),
        );
        if let Some((Some(avatar), _)) = &self.room {
            avatar.draw(scene, root, engine, self.face_bounds(body), cx);
        } else if !self.faces.is_empty() {
            self.draw_faces(scene, root, engine, self.face_bounds(body), cx);
        } else {
            let glyph = engine.icon_layout(
                if self.room.is_some() {
                    icons::CHATS_CIRCLE
                } else if self.open {
                    icons::WINDOW_CLOSE
                } else {
                    icons::ROBOT
                },
                body.w * 0.46,
            );
            let (x, y) = body.centre();
            scene::draw_layout(
                scene,
                root,
                &glyph,
                x - glyph.width() / 2.,
                y - glyph.height() / 2.,
                Some(if self.open && self.room.is_none() {
                    p.panel_bg
                } else if self.stale {
                    p.text_dim
                } else {
                    p.text
                }),
            );
        }
        drop(_bubble);
        if let Some(badge) = badge {
            // Keep the centered 1px outline inside the badge's outer bounds so
            // a count capsule at y = 0 or x = w never clips its white border
            // against the window edge, and keep the elevation flat so no shadow
            // clips squarely at the edge of the transparent layered window.
            let half = theme::BORDER_W as f32 * 0.5;
            let paint = if badge.w > 2. * half && badge.h > 2. * half {
                inset(badge, half)
            } else {
                badge
            };
            let mut panel = scene::Panel::popover(paint.h / 2.);
            panel.elevation = scene::Elevation::Flat;
            panel.fill = if self.stale { p.text_dim } else { p.accent };
            panel.border = Some(p.panel_bg);
            scene::floating_panel(scene, root, paint.x, paint.y, paint.w, paint.h, &panel);
            if let Some(count) = &self.count {
                let text = engine.simple_layout(count, theme::role::hint());
                let (cx, cy) = badge.centre();
                let scale = ((badge.w - 4.) / text.width().max(1.))
                    .min((badge.h - 2.) / text.height().max(1.))
                    .clamp(0.1, 1.);
                let transform =
                    root * Affine::translate((cx as f64, cy as f64)) * Affine::scale(scale as f64);
                scene::draw_layout(
                    scene,
                    transform,
                    &text,
                    -text.width() / 2.,
                    -text.height() / 2.,
                    Some(p.on_accent),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
