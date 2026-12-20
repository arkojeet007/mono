// SPDX-License-Identifier: MPL-2.0

//! Koru's controls as leaves of an element tree ([`koru_draw::el`]).
//!
//! Each draws the control that already exists in the rect the tree gives it, so
//! a surface built of elements has the same field, switch, chip and calendar as
//! one that places them by hand. The host owns the state and answers keys and
//! presses; a leaf only measures and paints.

use std::cell::RefCell;
use std::rc::Rc;

use koru_draw::el::{ElState, FrameCx, Leaf};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use vello::Scene;
use vello::kurbo::Affine;

use crate::date_grid::{self, DateGrid};
use crate::key_chip::KeyChip;
use crate::text_input::{InputStyle, TextInput};
use crate::toggle::Toggle;

/// A one-line field: as wide as the tree makes it, `height` tall.
pub struct TextInputLeaf {
    pub input: Rc<RefCell<TextInput>>,
    pub style: InputStyle,
    pub placeholder: String,
    /// Whether it has the caret. Focus is the host's, not the tree's: a field
    /// keeps the caret while the pointer lights something else.
    pub focused: bool,
    pub height: f32,
}

impl Leaf for TextInputLeaf {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), self.height)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        _state: ElState,
    ) {
        self.input.borrow_mut().draw(
            scene,
            root,
            engine,
            at,
            self.style,
            Some(&self.placeholder),
            self.focused,
        );
    }
}

/// A switch, at its own size.
pub struct ToggleLeaf {
    pub toggle: Toggle,
    pub rtl: bool,
}

impl Leaf for ToggleLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.toggle.width(), Toggle::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        state: ElState,
    ) {
        self.toggle.draw(
            scene,
            root,
            engine,
            at,
            self.rtl,
            state.hovered,
            state.focused,
        );
    }
}

/// A shortcut in its chip. The text comes from the shortcut registry.
pub struct KeyChipLeaf {
    text: String,
    width: f32,
}

impl KeyChipLeaf {
    pub fn new(engine: &mut TextEngine, text: impl Into<String>) -> Self {
        let text = text.into();
        let width = KeyChip::width(engine, &text);
        Self { text, width }
    }

    pub fn width(&self) -> f32 {
        self.width
    }
}

impl Leaf for KeyChipLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.width, KeyChip::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        _state: ElState,
    ) {
        KeyChip::draw(scene, root, engine, at, &self.text);
    }
}

/// A workspace's tile, `side` on a side, in the theme of the tree it is in.
pub struct WorkspaceTileLeaf {
    pub icon: Option<String>,
    pub color: Option<String>,
    pub name: String,
    pub side: f32,
}

impl Leaf for WorkspaceTileLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.side, self.side)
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
        koru_draw::tile::Tile {
            icon: self.icon.as_deref(),
            color: self.color.as_deref(),
            name: &self.name,
        }
        .draw_in(scene, root, engine, at, cx.palette());
    }
}

/// The month grid, with its phrase box and its *Clear* row when it has them. A
/// press goes to [`DateGrid::click`] in the leaf's own coordinates.
pub struct DateGridLeaf {
    pub grid: Rc<RefCell<DateGrid>>,
    pub clear_hovered: bool,
}

impl Leaf for DateGridLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        self.grid.borrow().size()
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        _state: ElState,
    ) {
        date_grid::draw(
            scene,
            root,
            engine,
            &mut self.grid.borrow_mut(),
            at.x,
            at.y,
            at.w,
            self.clear_hovered,
        );
    }
}

#[cfg(test)]
mod tests;
