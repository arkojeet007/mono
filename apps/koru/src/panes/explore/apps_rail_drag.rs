// SPDX-License-Identifier: MPL-2.0

//! Moving the rail's views: drag a square up or down, or `Ctrl+Shift+↑`/`↓`
//! on one the keyboard is on (`mainview::chrome_focus`).
//!
//! **The tab strip's gesture, on the other axis — and its code, not a copy of
//! it.** A press on a view's square shows that view, as a press on a tab
//! selects it, and the square then follows the pointer from the first pixel,
//! clamped to the views' run. It changes places once its own centre stands in
//! a neighbour's square — half of it over — and the neighbour slides into the
//! slot it left. Release drops it into its slot with the same easing; Esc
//! puts it back where the press found it and everything slides home. The
//! half-way rule and the clamp are `koru_shell_chrome::reorder`, which
//! `tabs::drop_index` and `tabs::carry_x` now read too, and the slide is the
//! strip's own `TabSlides`: one duration, one easing, one rule.
//!
//! **Only the views move.** The Koru mark is the lane's, and Help, Settings
//! and the profile square are the foot's; none of them is a view and none of
//! them is carried.
//!
//! **The digits stay in their slots.** `Alt+1` is the first view down the
//! rail, whatever it is ([`ExploreView::rail_shortcut`]): a view carried
//! from the fourth slot to the first is `Alt+1` the moment it lands there,
//! and each view it passed moves one digit down with its square.
//!
//! **Order and frames.** The order changes the moment a square crosses half
//! way, exactly as a tab's does, so hit-testing and the accessibility tree
//! always read the order that is drawn; it reaches the session file at the
//! next capture (`rail_order=`, `sidebar::rail_order`). Frames are asked for
//! only while a neighbour is sliding or the dropped square is settling —
//! [`ExploreView::animating`] — and a carried square draws on the pointer's
//! own moves, so a rail at rest costs nothing.

use std::time::Instant;

use koru_draw::geometry::Rect;
use koru_shell_chrome::reorder;

use super::{ExploreView, NavigatorMode};
use crate::panes::sidebar::apps_rail;
use crate::panes::sidebar::rail_order::RailOrder;
pub(super) mod workspaces;

/// A view's square on the move.
pub(super) struct RailDrag {
    mode: NavigatorMode,
    /// The order when the press began: what Escape restores.
    original: RailOrder,
    /// The press's offset into the square, so the square travels from the
    /// point it was grabbed rather than snapping its top under the pointer.
    grab: f32,
    /// The pointer, down the rail.
    y: f32,
}
pub(super) struct PinDrag {
    id: koru_settings::pins::PinId,
    original: Vec<koru_settings::pins::Pin>,
    grab: f32,
    y: f32,
}

impl ExploreView {
    /// The views the rail draws, in the person's order.
    pub fn rail_modes(&self) -> Vec<NavigatorMode> {
        let mut modes = self.rail_order.visible();
        if self.standalone_chats {
            modes.retain(|m| *m != NavigatorMode::Bots);
        }
        modes
    }

    pub(crate) fn set_standalone_chats(&mut self, open: bool, rail: Rect) -> bool {
        if self.standalone_chats == open {
            return false;
        }
        self.cancel_rail_drag(rail);
        self.standalone_chats = open;
        true
    }

    fn commit_rail_modes(&mut self, mut modes: Vec<NavigatorMode>) -> bool {
        // RailOrder validates a full permutation, including the temporarily
        // detached square. Preserve its slot when other apps are moved.
        if self.standalone_chats
            && let Some(index) = self
                .rail_order
                .visible()
                .iter()
                .position(|m| *m == NavigatorMode::Bots)
        {
            modes.insert(index, NavigatorMode::Bots);
        }
        self.rail_order.set_visible(&modes)
    }

    /// The view in rail slot `slot`, counted from zero down the views drawn
    /// — what `Alt+(slot+1)` shows. `None` for a slot with no view in it.
    pub fn rail_mode_at(&self, slot: usize) -> Option<NavigatorMode> {
        self.rail_modes().get(slot).copied()
    }

    /// The chord that shows `mode` **where it sits now**: its slot's digit,
    /// never a digit of its own (`koru_keys::rail_slot`). Moving a view
    /// moves its chord. `None` for a view this build hides, which takes no
    /// slot, and for one past the last digit.
    pub fn rail_shortcut(&self, mode: NavigatorMode) -> Option<koru_keys::ShortcutId> {
        let slot = self.rail_modes().iter().position(|m| *m == mode)?;
        koru_keys::rail_slot(slot)
    }

    /// The `rail_order=` line to save, empty for the default order.
    pub fn rail_order_storage(&self) -> String {
        self.rail_order.to_storage()
    }

    /// Put the rail back in the order a session saved.
    pub fn restore_rail_order(&mut self, line: &str) {
        self.rail_order = RailOrder::parse(line);
        self.rail_slides.clear();
    }

    /// Whether a view's square is held — what sends the pointer's moves, its
    /// release and Esc here wherever the pointer has gone.
    pub fn rail_dragging(&self) -> bool {
        self.rail_drag.is_some() || self.workspace_drag.is_some() || self.pin_drag.is_some()
    }

    /// A press on `mode`'s square, `square` being where it is: it is now
    /// held.
    pub(super) fn begin_rail_drag(&mut self, mode: NavigatorMode, square: Rect, y: f32) {
        if !self.rail_modes().contains(&mode) {
            return;
        }
        self.rail_drag = Some(RailDrag {
            mode,
            original: self.rail_order.clone(),
            grab: y - square.y,
            y,
        });
    }

    /// Where the held square is, and where it is drawn: on the pointer,
    /// clamped to the run of views. `None` with nothing held.
    pub(super) fn rail_carried(&self, rects: &apps_rail::Rects) -> Option<(usize, Rect)> {
        let drag = self.rail_drag.as_ref()?;
        let index = rects.apps.iter().position(|(m, _)| *m == drag.mode)?;
        let square = rects.apps[index].1;
        let projection = self.view_projection(rects.band.h);
        let last = rects
            .apps
            .iter()
            .rev()
            .find(|(mode, _)| Some(*mode) != projection.promoted)?
            .1;
        let first = rects.apps.first()?.1;
        let top = reorder::carry(drag.y - drag.grab, first.y, last.y + last.h, square.h);
        Some((index, Rect::new(square.x, top, square.w, square.h)))
    }

    /// The pointer moved while a square is held: it follows, and changes
    /// places once half of it is over a neighbour. Always a repaint — the
    /// square moved.
    pub fn rail_drag_move(&mut self, rail: Rect, y: f32) -> bool {
        if let Some(drag) = &mut self.pin_drag {
            drag.y = y;
            let rects = self.apps_rail_rects(rail);
            if let Some((from, carried)) = self.pin_carried(&rects) {
                let slots: Vec<_> = rects.pins.iter().map(|(_, r)| (r.y, r.h)).collect();
                let to = reorder::drop_index(&slots, from, carried.y + carried.h * 0.5);
                if to != from {
                    self.move_pin(rail, rects.pins[from].0, to);
                }
            }
            return true;
        }
        if self.workspace_drag.is_some() {
            return self.workspace_drag_move(rail, y);
        }
        let Some(drag) = self.rail_drag.as_mut() else {
            return false;
        };
        drag.y = y;
        let rects = self.apps_rail_rects(rail);
        if let Some((index, carried)) = self.rail_carried(&rects) {
            let slots: Vec<(f32, f32)> = rects.apps.iter().map(|(_, r)| (r.y, r.h)).collect();
            let to = reorder::drop_index(&slots, index, carried.y + carried.h * 0.5);
            if to != index {
                self.move_rail_view(rail, index, to);
            }
        }
        true
    }

    /// The release: the square drops into its slot from wherever the pointer
    /// left it. The order is already the one drawn.
    pub fn rail_drag_release(&mut self, rail: Rect) -> bool {
        if let Some(drag) = self.pin_drag.take() {
            self.pin_move = self
                .pin_placement(drag.id)
                .map(|placement| (drag.id, placement));
            self.pin_slides.clear();
            return true;
        }
        if self.workspace_drag.take().is_some() {
            self.workspace_slides.clear();
            return true;
        }
        let rects = self.apps_rail_rects(rail);
        let landing = self.rail_carried(&rects);
        if self.rail_drag.take().is_none() {
            return false;
        }
        if let Some((index, carried)) = landing {
            let slot = rects.apps[index].1.y;
            self.rail_slides
                .settle(rects.apps.len(), index, carried.y - slot, Instant::now());
        }
        true
    }

    /// Esc while a square is held: it goes back where the press found it, and
    /// the views it passed slide back too.
    pub fn cancel_rail_drag(&mut self, rail: Rect) -> bool {
        if let Some(drag) = self.pin_drag.take() {
            self.mini_app_pins = drag.original;
            self.pin_slides.clear();
            return true;
        }
        if self.workspace_drag.take().is_some() {
            self.workspace_slides.clear();
            return true;
        }
        if self.rail_drag.is_none() {
            return false;
        }
        let rects = self.apps_rail_rects(rail);
        let before: Vec<_> = rects.apps.iter().map(|(_, rect)| rect.y).collect();
        let landing = self.rail_carried(&rects);
        let Some(drag) = self.rail_drag.take() else {
            return false;
        };
        self.rail_order = drag.original;
        self.rail_slides.clear();
        let Some((from, carried)) = landing else {
            return true;
        };
        let rects = self.apps_rail_rects(rail);
        if let Some((index, (_, home))) = rects
            .apps
            .iter()
            .enumerate()
            .find(|(_, (mode, _))| *mode == drag.mode)
        {
            let after: Vec<_> = rects.apps.iter().map(|(_, rect)| rect.y).collect();
            self.rail_slides
                .moved(&before, &after, from, index, Instant::now());
            self.rail_slides
                .settle(rects.apps.len(), index, carried.y - home.y, Instant::now());
        }
        true
    }

    /// `Ctrl+Shift+↑`/`↓` on the view at `index`: one place up or down, the
    /// view easing into its new slot as the one it passed eases into the old.
    /// Where the view now is, or `None` at the end of the run.
    pub fn nudge_rail_view(&mut self, rail: Rect, index: usize, up: bool) -> Option<usize> {
        let mut modes = self.rail_modes();
        let mode = *modes.get(index)?;
        let projection = self.view_projection(rail.h);
        let to = if up && projection.promoted == Some(mode) {
            projection.visible.len().saturating_sub(1)
        } else if up {
            index.checked_sub(1)?
        } else {
            index + 1
        };
        if to >= modes.len() || to == index {
            return None;
        }
        let before = self.apps_rail_rects(rail);
        let was = before.apps.iter().find(|(m, _)| *m == mode)?.1.y;
        modes.remove(index);
        modes.insert(to, mode);
        if !self.commit_rail_modes(modes) {
            return None;
        }
        let after = self.apps_rail_rects(rail);
        if let Some((slot, (_, now))) = after.apps.iter().enumerate().find(|(_, (m, _))| *m == mode)
        {
            let from = before.apps.iter().position(|(m, _)| *m == mode).unwrap();
            self.rail_slides.moved(
                &before.apps.iter().map(|(_, r)| r.y).collect::<Vec<_>>(),
                &after.apps.iter().map(|(_, r)| r.y).collect::<Vec<_>>(),
                from,
                slot,
                Instant::now(),
            );
            self.rail_slides
                .settle(after.apps.len(), slot, was - now.y, Instant::now());
        }
        Some(to)
    }

    /// Move the view at `from` to `to` among the shown ones, and start the
    /// views between sliding — the one place the order changes, so it and
    /// the slide cannot disagree. `false` when there is no such move.
    fn move_rail_view(&mut self, rail: Rect, from: usize, to: usize) -> bool {
        let mut modes = self.rail_modes();
        let projection = self.view_projection(rail.h);
        let mut movable: Vec<_> = projection
            .visible
            .iter()
            .copied()
            .filter(|mode| Some(*mode) != projection.promoted)
            .collect();
        if from == to || from >= movable.len() || to >= movable.len() {
            return false;
        }
        let tops = |view: &Self| -> Vec<f32> {
            view.apps_rail_rects(rail)
                .apps
                .iter()
                .map(|(_, r)| r.y)
                .collect()
        };
        let before = tops(self);
        let slots: Vec<_> = modes
            .iter()
            .enumerate()
            .filter_map(|(i, mode)| movable.contains(mode).then_some(i))
            .collect();
        let mode = movable.remove(from);
        movable.insert(to, mode);
        for (slot, mode) in slots.into_iter().zip(movable) {
            modes[slot] = mode;
        }
        if !self.commit_rail_modes(modes) {
            return false;
        }
        let after = tops(self);
        self.rail_slides
            .moved(&before, &after, from, to, Instant::now());
        true
    }

    pub(super) fn begin_pin_drag(&mut self, id: koru_settings::pins::PinId, square: Rect, y: f32) {
        if self.pins_busy {
            return;
        }
        self.pin_drag = Some(PinDrag {
            id,
            original: self.mini_app_pins.clone(),
            grab: y - square.y,
            y,
        });
    }
    pub(super) fn pin_carried(&self, rects: &apps_rail::Rects) -> Option<(usize, Rect)> {
        let drag = self.pin_drag.as_ref()?;
        let index = rects.pins.iter().position(|(id, _)| *id == drag.id)?;
        let square = rects.pins[index].1;
        let first = rects.pins.first()?.1;
        let last = rects.pins.last()?.1;
        let y = reorder::carry(drag.y - drag.grab, first.y, last.y + last.h, square.h);
        Some((index, Rect::new(square.x, y, square.w, square.h)))
    }
    fn move_pin(&mut self, rail: Rect, id: koru_settings::pins::PinId, to: usize) -> bool {
        let Some(from) = self.mini_app_pins.iter().position(|p| p.id == id) else {
            return false;
        };
        if to >= self.mini_app_pins.len() || to == from {
            return false;
        }
        let before = self
            .apps_rail_rects(rail)
            .pins
            .iter()
            .map(|(_, r)| r.y)
            .collect::<Vec<_>>();
        let pin = self.mini_app_pins.remove(from);
        self.mini_app_pins.insert(to, pin);
        let after = self
            .apps_rail_rects(rail)
            .pins
            .iter()
            .map(|(_, r)| r.y)
            .collect::<Vec<_>>();
        if from < before.len() && to < after.len() {
            self.pin_slides
                .moved(&before, &after, from, to, Instant::now());
        }
        true
    }
    fn pin_placement(
        &self,
        id: koru_settings::pins::PinId,
    ) -> Option<koru_settings::pins::Placement> {
        let index = self.mini_app_pins.iter().position(|p| p.id == id)?;
        Some(
            self.mini_app_pins
                .get(index + 1)
                .map_or(koru_settings::pins::Placement::Last, |p| {
                    koru_settings::pins::Placement::Before { neighbor: p.id }
                }),
        )
    }
    pub(crate) fn nudge_pin(
        &mut self,
        rail: Rect,
        id: koru_settings::pins::PinId,
        up: bool,
    ) -> bool {
        if self.pins_busy {
            return false;
        }
        let Some(index) = self.mini_app_pins.iter().position(|p| p.id == id) else {
            return false;
        };
        let Some(to) = (if up {
            index.checked_sub(1)
        } else {
            (index + 1 < self.mini_app_pins.len()).then_some(index + 1)
        }) else {
            return false;
        };
        if !self.move_pin(rail, id, to) {
            return false;
        }
        self.pin_move = self.pin_placement(id).map(|placement| (id, placement));
        true
    }
    pub(crate) fn take_pin_move(
        &mut self,
    ) -> Option<(koru_settings::pins::PinId, koru_settings::pins::Placement)> {
        self.pin_move.take()
    }
    pub(crate) fn replace_mini_app_pins(&mut self, pins: Vec<koru_settings::pins::Pin>) {
        self.pin_drag = None;
        self.pin_move = None;
        self.pin_slides.clear();
        self.mini_app_pins = pins;
    }
}

#[cfg(test)]
mod tests;
