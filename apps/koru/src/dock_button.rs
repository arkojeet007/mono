// SPDX-License-Identifier: MPL-2.0

//! **Dock in Koru**, the one button a window of its own has in its caption:
//! what the window holds goes into the main window, and the window closes.
//!
//! The same button in all three kinds of window — a tab of its own, a
//! document, a task — so it is measured, placed and drawn here. Each window
//! says where its caption has room and asks whether it was pressed.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{el, icons, theme};
use koru_i18n::{Key, t};
use koru_ui::button::{ActionButton, ActionStyle, Lead};
use vello::Scene;
use vello::kurbo::Affine;

/// Between the button and whatever it stands beside.
pub(crate) const GAP: f32 = 8.0;

#[derive(Default)]
pub(crate) struct DockButton {
    /// There is a main window to dock into.
    offered: bool,
    /// The label's width in the face and language it was last measured in.
    /// `None` until measured.
    width: Option<(koru_i18n::Lang, f32)>,
    pub(crate) hovered: bool,
    wanted: bool,
}

impl DockButton {
    fn button() -> ActionButton<'static> {
        ActionButton::new(
            t(crate::format::lang(), Key::DockInKoru),
            ActionStyle::Secondary,
            None,
        )
    }

    fn lead() -> Lead {
        Lead {
            glyph: icons::PANEL_LEFT,
            ink: theme::Ink::Secondary,
            label: None,
        }
    }

    /// Take the host's answer, told on every pass. `true` when it changed.
    pub(crate) fn offer(&mut self, offered: bool, engine: &mut TextEngine) -> bool {
        let lang = crate::format::lang();
        let stale = offered && self.width.is_none_or(|(measured, _)| measured != lang);
        if stale {
            let width = Self::button().width_led(engine, Some(Self::lead()));
            self.width = Some((lang, width.ceil()));
        }
        std::mem::replace(&mut self.offered, offered) != offered || stale
    }

    pub(crate) fn offered(&self) -> bool {
        self.offered
    }

    /// Its width while it is offered, for a window that lays it out itself.
    pub(crate) fn width(&self) -> Option<f32> {
        self.width.filter(|_| self.offered).map(|(_, width)| width)
    }

    /// The face or the size changed: the label is measured again.
    pub(crate) fn remeasure(&mut self) {
        self.width = None;
    }

    /// Where the button stands, its right edge at `right` in the caption
    /// `cap`. `None` while there is nothing to dock into, and in a window too
    /// narrow to give up the room.
    pub(crate) fn rect(&self, cap: Rect, right: f32) -> Option<Rect> {
        let (_, width) = self.width.filter(|_| self.offered)?;
        let x = right - width;
        (x > cap.x + theme::CAPTION_PAD_X).then(|| {
            Rect::new(
                x,
                cap.y + ((cap.h - ActionButton::H) * 0.5).round(),
                width,
                ActionButton::H,
            )
        })
    }

    pub(crate) fn press(&mut self) {
        self.wanted = true;
    }

    pub(crate) fn take_pressed(&mut self) -> bool {
        std::mem::take(&mut self.wanted)
    }

    pub(crate) fn draw(&self, scene: &mut Scene, root: Affine, engine: &mut TextEngine, at: Rect) {
        paint(scene, root, engine, at, self.hovered);
    }
}

fn paint(scene: &mut Scene, root: Affine, engine: &mut TextEngine, at: Rect, hovered: bool) {
    DockButton::button().draw_led(
        scene,
        root,
        engine,
        at,
        hovered,
        false,
        Some(DockButton::lead()),
    );
}

/// The same button as an element of a header that is laid out as one.
pub(crate) struct DockLeaf {
    pub width: f32,
}

impl el::Leaf for DockLeaf {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.width, ActionButton::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        paint(scene, root, engine, at, state.hovered);
    }
}
