// SPDX-License-Identifier: MPL-2.0

//! **A Bot's face on a surface** (QUESTIONS O155, the first-bot experience):
//! the shared face primitive (`koru_draw::face`) as an element leaf, the
//! sizes the Bots surfaces draw it at, and the word for whether a Bot is
//! working, which is what moves its face.
//!
//! **Which face** a Bot wears is decided in one place
//! (`koru_ai_core::bots::Bot::avatar`: the stored choice, else the default
//! one). **Whether it moves** is decided by the window's one
//! [`FaceClock`](koru_draw::face::FaceClock) (`MainView::sync_bot_faces`):
//! a face is still unless its Bot is working or it is the face picked in
//! the standing *New bot* dialog, and no face asks for a frame while
//! neither is on screen. A leaf here only draws the pose it is handed.
//!
//! The face has no accessible name of its own: it stands beside its Bot's
//! name, so it is decorative there, and the *New bot* dialog names its
//! tiles and its preview on the element that hosts them.

use std::cell::RefCell;
use std::rc::Rc;

use koru_ai_core::bots::BotId;
use koru_draw::el::{ElState, FrameCx, Leaf};
use koru_draw::face::{Face, FaceClock, FacePose};
use koru_draw::geometry::Rect;
use koru_draw::scene;
use koru_draw::text::TextEngine;
use koru_draw::theme::Metric;
use vello::Scene;
use vello::kurbo::Affine;

/// Shared window face clock + working Bot list read by cached roster face
/// leaves at paint time so ambient ticks do not invalidate element layouts.
#[derive(Clone, Default)]
pub(crate) struct FaceClockState {
    pub(crate) clock: FaceClock,
    pub(crate) working: Vec<BotId>,
    pub(crate) moves: Vec<(BotId, koru_ai_ui::bot_move::Badge, std::time::Instant)>,
    pub(crate) reduced: bool,
}

/// Live pose lookup attached to a cached face leaf.
#[derive(Clone)]
pub(crate) struct LiveFacePose {
    pub(crate) bot: BotId,
    pub(crate) state: Rc<RefCell<FaceClockState>>,
}

impl LiveFacePose {
    pub(crate) fn pose(&self, face: u8) -> FacePose {
        let state = self.state.borrow();
        state.clock.pose(
            face,
            state.working.contains(&self.bot),
            std::time::Instant::now(),
        )
    }
}

/// A face in a row of controls: the setup's greeting, Settings' face
/// choices.
pub(crate) const ROW_FACE: Metric = Metric::new("BOT_FACE_ROW", 28.0);
/// A Bot in the Chats list uses the same tile size as Rooms and Inbox.
pub(crate) const LIST_FACE: Metric = Metric::new("BOT_FACE_LIST", 36.0);
/// Larger standalone faces in the avatar rail and identity picker.
pub(crate) const RAIL_FACE: Metric = Metric::new("BOT_FACE_RAIL", 40.0);
/// A Bot's row in the Bots panel: the least it is high, the face and its
/// breathing room.
pub(crate) const ROW_MIN: Metric = Metric::new("BOT_ROW_MIN", 52.0);
/// A Bot's square tile in compact Bots avatar-rail mode (`40px` face + `6px`
/// inset on each side).
pub(crate) const RAIL_TILE: Metric = Metric::new("BOT_RAIL_TILE", 52.0);
/// A Bot tab's header: the face beside the name.
pub(crate) const HEADER_FACE: Metric = Metric::new("BOT_FACE_HEADER", 28.0);
/// A face in the *New bot* dialog's grid.
pub(crate) const TILE_FACE: Metric = Metric::new("BOT_FACE_TILE", 46.0);
/// A grid tile: the face and the room its selection ring is drawn in.
pub(crate) const TILE: Metric = Metric::new("BOT_FACE_TILE_BOX", 54.0);
/// The *New bot* dialog's preview.
pub(crate) const PREVIEW_FACE: Metric = Metric::new("BOT_FACE_PREVIEW", 96.0);

/// **One face, drawn at `size`** in the middle of whatever it is given, in
/// the pose its host read from the window's clock ([`FacePose::STILL`] for a
/// face that never moves, such as a create tab's).
pub(crate) struct FaceLeaf {
    /// An index into `koru_draw::face::ROWS`.
    pub(crate) face: u8,
    /// The name whose initial the face wears; empty draws no initial.
    pub(crate) name: String,
    pub(crate) pose: FacePose,
    pub(crate) live: Option<LiveFacePose>,
    pub(crate) badge: Option<koru_ai_ui::bot_move::Badge>,
    pub(crate) size: Metric,
}

impl FaceLeaf {
    /// A face at rest.
    pub(crate) fn still(face: u8, name: &str, size: Metric) -> Self {
        Self {
            face,
            name: name.to_owned(),
            pose: FacePose::STILL,
            live: None,
            badge: None,
            size,
        }
    }
}

/// The square of side `size` in the middle of `at`.
pub(crate) fn centred(at: Rect, size: f32) -> Rect {
    let side = size.min(at.w).min(at.h).max(0.0);
    Rect::new(
        at.x + (at.w - side) * 0.5,
        at.y + (at.h - side) * 0.5,
        side,
        side,
    )
}

impl Leaf for FaceLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.size.value, self.size.value)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let pose = self
            .live
            .as_ref()
            .map_or(self.pose, |live| live.pose(self.face));
        let rect = centred(at, self.size.value);
        Face::new(self.face, &self.name).posed(pose).draw_in(
            scene,
            root,
            engine,
            rect,
            cx.palette(),
        );
        if let Some(live) = &self.live {
            let state = live.state.borrow();
            if let Some((_, badge, start)) = state.moves.iter().find(|(bot, _, _)| *bot == live.bot)
            {
                badge.draw(scene, root, engine, rect, *start, state.reduced);
                return;
            }
        }
        if let Some(badge) = self.badge {
            badge.draw(scene, root, engine, rect, std::time::Instant::now(), true);
        }
    }
}

/// **A Bot face for the compact avatar rail**: draws the face at `size` and,
/// when `badge` is set (unread, pending routine, or waiting on the user),
/// stamps a crisp accent dot with a background ring on its bottom-right corner.
pub(crate) struct RailFaceLeaf {
    pub(crate) face: u8,
    pub(crate) name: String,
    pub(crate) pose: FacePose,
    pub(crate) live: Option<LiveFacePose>,
    pub(crate) size: Metric,
    pub(crate) badge: bool,
}

impl Leaf for RailFaceLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.size.value, self.size.value)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let palette = cx.palette();
        let rect = centred(at, self.size.value);
        let pose = self
            .live
            .as_ref()
            .map_or(self.pose, |live| live.pose(self.face));
        Face::new(self.face, &self.name)
            .posed(pose)
            .draw_in(scene, root, engine, rect, palette);
        if self.badge {
            let cx_dot = rect.x + rect.w - 3.0;
            let cy_dot = rect.y + rect.h - 3.0;
            scene::fill(scene, root, palette.bg, &scene::circle(cx_dot, cy_dot, 6.5));
            scene::fill(
                scene,
                root,
                palette.accent,
                &scene::circle(cx_dot, cy_dot, 4.5),
            );
        }
    }
}

#[cfg(test)]
mod tests;
