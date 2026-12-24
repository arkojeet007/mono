// SPDX-License-Identifier: MPL-2.0

//! **A plain-text editor for whole files**: [`TextArea`](super::TextArea)'s
//! editing, with the text laid out in blocks so a keystroke costs the same
//! in a 1 MB file as in a 1 KB one.
//!
//! [`TextArea`](super::TextArea) is one parley layout, re-shaped whole on
//! every edit — right for a composer, and 164 ms a keystroke in a 1 MB file
//! (measured 2026-12-06). Here the text is cut into blocks of whole lines
//! ([`blocks`]); an edit re-lays out the block it lands in, drawing lays out
//! what is on screen, and the rest is laid out a few blocks a frame
//! ([`layout_pending`](BlockTextArea::layout_pending) asks for those frames),
//! so neither opening nor resizing a large file stalls a frame.
//!
//! The caret and selection are byte offsets into the whole text, moved with
//! parley's own cursor rules inside a block and carried over at its edges.
//! Undo keeps the changes rather than copies of the text ([`history`]).
//! Everything else follows `TextArea`: CRLF is one character to the caret,
//! Enter inserts the file's own separator, an edit validator can refuse an
//! edit before it lands, and a dictation is provisional until committed.

mod blocks;
mod history;
#[cfg(test)]
mod tests;

use super::{EditValidator, FieldCaret, PAD, Typed, draw_composition};
use blocks::Blocks;
use history::{Change, Edit, History};
use koru_draw::text::TextEngine;
use koru_draw::theme::{self, Brush, TextStyle};
use parley::{Affinity, Cursor, Layout, Selection};
use std::ops::Range;
use std::time::{Duration, Instant};
use vello::Scene;
use vello::kurbo::{Affine, Rect};
use vello::peniko::Fill;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// Laying out off-screen blocks may take this long per frame.
const PENDING_BUDGET: Duration = Duration::from_millis(3);
/// The width blocks are laid out at before the first draw gives the real one.
const UNDRAWN_WIDTH: f32 = 10_000.0;

/// A laid-out block, for a host that reads the layout (accessibility).
pub struct LaidBlock<'a> {
    /// New whenever the block's layout is: a cache keyed by it stays true.
    pub id: u64,
    /// Where its text starts in [`BlockTextArea::visible_text`].
    pub start: usize,
    /// The text it lays out (its separator excluded).
    pub text: &'a str,
    /// The line separator after it, which no layout holds: a reader of the
    /// text still needs it between this block and the next.
    pub separator: &'a str,
    pub layout: &'a Layout<Brush>,
    /// Its top, in the text's own coordinates (add
    /// [`layout_origin`](BlockTextArea::layout_origin)).
    pub top: f32,
}

/// An open dictation. The provisional text is in the blocks, so it lays out
/// and scrolls like the rest; every authored read answers from `before`.
struct Composition {
    before: String,
    selection: (usize, usize),
    /// The authored range it replaces.
    start: usize,
    end: usize,
    /// The provisional text, and the bytes now standing in the slot.
    text: String,
    shown: usize,
    updated: bool,
}

pub struct BlockTextArea {
    blocks: Blocks,
    style: TextStyle,
    /// The font stack and raw weight the text is set in, when it is not the
    /// app's own. See [`set_face`](Self::set_face).
    face: Option<(&'static str, f32)>,
    /// Where the text runs inside the rect it is drawn in. See
    /// [`set_text_column`](Self::set_text_column).
    column: Option<(f32, f32)>,
    anchor: usize,
    focus: usize,
    affinity: Affinity,
    /// Where vertical moves aim, kept across a run of them.
    h_pos: Option<f32>,
    history: History,
    composition: Option<Composition>,
    validator: Option<EditValidator>,
    rejected: bool,
    newline: &'static str,
    width: Option<f32>,
    scroll_y: f32,
    last_view_h: Option<f32>,
    content_h: f32,
    follow_caret: bool,
    dragging: bool,
    thumb_grab: Option<f32>,
}

impl BlockTextArea {
    pub fn new(_engine: &mut TextEngine, style: TextStyle) -> Self {
        Self {
            blocks: Blocks::new("", style.metrics.line_height),
            style,
            face: None,
            column: None,
            anchor: 0,
            focus: 0,
            affinity: Affinity::Downstream,
            h_pos: None,
            history: History::default(),
            composition: None,
            validator: None,
            rejected: false,
            newline: "\n",
            width: None,
            scroll_y: 0.0,
            last_view_h: None,
            content_h: 0.0,
            follow_caret: true,
            dragging: false,
            thumb_grab: None,
        }
    }

    // ---------------------------------------------------------- the text

    /// The **authored** text: never a dictation's provisional words.
    pub fn raw_text(&self) -> &str {
        match &self.composition {
            Some(c) => &c.before,
            None => &self.blocks.text,
        }
    }

    /// The text **as drawn**, provisional words included.
    pub fn visible_text(&self) -> &str {
        &self.blocks.text
    }

    pub fn is_empty(&self) -> bool {
        self.raw_text().is_empty()
    }

    /// Replace everything, caret at the start, history cleared: text a file
    /// opened with is not something Ctrl+Z should erase.
    pub fn set_text(&mut self, _engine: &mut TextEngine, text: &str) {
        self.composition = None;
        self.blocks.set_text(text);
        self.history = History::default();
        self.anchor = 0;
        self.focus = 0;
        self.affinity = Affinity::Downstream;
        self.h_pos = None;
        self.scroll_y = 0.0;
        self.follow_caret = true;
    }

    /// Refresh typography; text, selection and history stay.
    pub fn set_style(&mut self, style: TextStyle) {
        self.style = style;
        self.blocks.restyle(style.metrics.line_height);
    }

    /// **Set the text in a font of the host's choosing** — a stack and a raw
    /// weight — rather than the app's own; `None` goes back to it. For an
    /// editor that shows what a document would: the host passes the
    /// document's font, and this component asks no setting for it. Nothing
    /// is laid out again unless the answer changed.
    pub fn set_face(&mut self, face: Option<(&'static str, f32)>) {
        if self.face != face {
            self.face = face;
            self.blocks.invalidate();
        }
    }

    /// **Keep the text in a column of the rect** it is drawn in: `start` in
    /// from the rect's left edge and `width` wide. The rect stays what
    /// scrolls, clips and carries the scrollbar, so a page-width column of
    /// text can sit in a pane with the bar at the pane's edge. `None` fills
    /// the rect, as before.
    pub fn set_text_column(&mut self, column: Option<(f32, f32)>) {
        let column = column.map(|(start, width)| (start.max(0.0), width.max(1.0)));
        if self.column != column {
            self.column = column;
            self.blocks.invalidate();
            self.width = None;
        }
    }

    /// The width the text was last wrapped at; `None` before it is drawn.
    pub fn wrap_width(&self) -> Option<f32> {
        self.width
    }

    /// The text's left edge in from the rect's, and how wide it runs.
    fn column_in(&self, rect: koru_draw::geometry::Rect) -> (f32, f32) {
        self.column.unwrap_or((PAD, (rect.w - PAD * 2.0).max(1.0)))
    }

    /// The separator Enter inserts. Existing ones are kept as they are.
    pub fn set_newline(&mut self, newline: &'static str) {
        assert!(matches!(newline, "\n" | "\r\n" | "\r"));
        self.newline = newline;
    }

    /// A check every insertion and replacement passes before it lands.
    pub fn set_edit_validator(&mut self, validator: Option<EditValidator>) {
        self.validator = validator;
        self.rejected = false;
    }

    /// Whether an edit was refused since this was last asked.
    pub fn take_edit_rejected(&mut self) -> bool {
        std::mem::take(&mut self.rejected)
    }

    /// Whether blocks are still waiting to be laid out: a host keeps drawing
    /// frames until they are, and it returns to `false` once they all are.
    pub fn layout_pending(&self) -> bool {
        self.blocks.pending()
    }

    // ------------------------------------------------------ the selection

    pub fn caret(&self) -> usize {
        self.focus
    }

    /// The selection as drawn (anchor, focus).
    pub fn selection(&self) -> (usize, usize) {
        (self.anchor, self.focus)
    }

    /// The selected range, or a dictation's authored range while one is open.
    pub fn selection_range(&self) -> Range<usize> {
        if let Some(c) = &self.composition {
            return c.start..c.end;
        }
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    /// Select a byte range. `false`, and nothing changed, off a character
    /// boundary.
    pub fn select_byte_range(
        &mut self,
        engine: &mut TextEngine,
        anchor: usize,
        focus: usize,
    ) -> bool {
        self.settle(engine);
        let text = &self.blocks.text;
        if !text.is_char_boundary(anchor) || !text.is_char_boundary(focus) {
            return false;
        }
        self.history.checkpoint();
        self.select(anchor, (focus, Affinity::Downstream));
        self.follow_caret = true;
        true
    }

    fn select(&mut self, anchor: usize, (focus, affinity): (usize, Affinity)) {
        self.anchor = self.snap(anchor);
        self.focus = self.snap(focus);
        self.affinity = affinity;
    }

    fn collapse(&mut self, at: (usize, Affinity)) {
        self.select(at.0, at);
    }

    /// A caret is never between the two bytes of a `\r\n`.
    fn snap(&self, at: usize) -> usize {
        let at = at.min(self.blocks.text.len());
        if at > 0 && self.blocks.text.as_bytes().get(at - 1..at + 1) == Some(b"\r\n") {
            at - 1
        } else {
            at
        }
    }

    fn ordered(&self) -> (usize, usize) {
        (self.anchor.min(self.focus), self.anchor.max(self.focus))
    }

    // ------------------------------------------------------------ blocks

    fn lay(&mut self, engine: &mut TextEngine, i: usize) -> f32 {
        let width = self.width.unwrap_or(UNDRAWN_WIDTH);
        self.blocks.lay_out(i, engine, self.style, self.face, width)
    }

    fn layout(&self, i: usize) -> &Layout<Brush> {
        self.blocks.list[i]
            .layout
            .as_ref()
            .expect("laid out before it is read")
    }

    /// The block a caret is in. At a soft cut, upstream is the end of the
    /// block before.
    fn block_of(&self, at: usize, affinity: Affinity) -> usize {
        let i = self.blocks.index_at(at);
        let list = &self.blocks.list;
        if affinity == Affinity::Upstream && i > 0 && list[i].start == at && list[i - 1].sep == 0 {
            i - 1
        } else {
            i
        }
    }

    /// A caret as a cursor in its block's layout, laying the block out.
    fn locate(
        &mut self,
        engine: &mut TextEngine,
        at: usize,
        affinity: Affinity,
    ) -> (usize, Cursor) {
        let i = self.block_of(at, affinity);
        self.lay(engine, i);
        (i, self.cursor_in(i, at, affinity))
    }

    /// The same, for a block already laid out.
    fn located(&self, at: usize, affinity: Affinity) -> Option<(usize, Cursor)> {
        let i = self.block_of(at, affinity);
        self.blocks.layout(i)?;
        Some((i, self.cursor_in(i, at, affinity)))
    }

    fn cursor_in(&self, i: usize, at: usize, affinity: Affinity) -> Cursor {
        let block = &self.blocks.list[i];
        let local = at.clamp(block.start, block.text_end()) - block.start;
        Cursor::from_byte_index(self.layout(i), local, affinity)
    }

    fn global(&self, i: usize, cursor: Cursor) -> (usize, Affinity) {
        (
            self.blocks.list[i].start + cursor.index(),
            cursor.affinity(),
        )
    }

    // ------------------------------------------------------------ motion

    /// One step left or right, by character or by word.
    fn step(&mut self, engine: &mut TextEngine, forward: bool, word: bool) -> (usize, Affinity) {
        let at = self.focus;
        if !word {
            let bytes = self.blocks.text.as_bytes();
            if forward && bytes.get(at..at + 2) == Some(b"\r\n") {
                return (at + 2, Affinity::Downstream);
            }
            if !forward && at >= 2 && bytes.get(at - 2..at) == Some(b"\r\n") {
                return (at - 2, Affinity::Downstream);
            }
        }
        let (i, cursor) = self.locate(engine, at, self.affinity);
        if let Some(moved) = self.move_in(i, cursor, forward, word) {
            return moved;
        }
        // At the block's edge: over its separator, or on into the neighbour
        // when a soft cut joins them.
        let last = self.blocks.list.len() - 1;
        if forward {
            if i == last {
                return (at, self.affinity);
            }
            let next = self.blocks.list[i + 1].start;
            if self.blocks.list[i].sep > 0 {
                return (next, Affinity::Downstream);
            }
            self.lay(engine, i + 1);
            let start = Cursor::from_byte_index(self.layout(i + 1), 0, Affinity::Downstream);
            self.move_in(i + 1, start, true, word)
                .unwrap_or((next, Affinity::Downstream))
        } else {
            if i == 0 {
                return (at, self.affinity);
            }
            let previous = &self.blocks.list[i - 1];
            let (end, len) = (previous.text_end(), previous.len);
            if previous.sep > 0 {
                return (end, Affinity::Downstream);
            }
            self.lay(engine, i - 1);
            let end_cursor = Cursor::from_byte_index(self.layout(i - 1), len, Affinity::Upstream);
            self.move_in(i - 1, end_cursor, false, word)
                .unwrap_or((end, Affinity::Upstream))
        }
    }

    /// Parley's step inside block `i`; `None` at its edge.
    fn move_in(
        &self,
        i: usize,
        cursor: Cursor,
        forward: bool,
        word: bool,
    ) -> Option<(usize, Affinity)> {
        let layout = self.layout(i);
        let block = &self.blocks.list[i];
        let at_edge = if forward {
            cursor.index() >= block.text_end() - block.start
        } else {
            cursor.index() == 0
        };
        let moved = match (forward, word) {
            (true, false) => cursor.next_visual(layout),
            (false, false) => cursor.previous_visual(layout),
            (true, true) => cursor.next_visual_word(layout),
            (false, true) => cursor.previous_visual_word(layout),
        };
        if at_edge && moved.index() == cursor.index() {
            return None;
        }
        Some(self.global(i, moved))
    }

    /// `delta` visual lines up (negative) or down, aiming at the column the
    /// run of vertical moves started in.
    fn move_lines(&mut self, engine: &mut TextEngine, delta: isize) -> (usize, Affinity) {
        let (mut i, cursor) = self.locate(engine, self.focus, self.affinity);
        let geometry = cursor.geometry(self.layout(i), 0.0);
        let h_pos = *self.h_pos.get_or_insert(geometry.x0 as f32);
        let mid = ((geometry.y0 + geometry.y1) * 0.5) as f32;
        let line = self
            .layout(i)
            .lines()
            .position(|line| line.metrics().block_max_coord >= mid)
            .unwrap_or(self.layout(i).len().saturating_sub(1));
        let mut target = line as isize + delta;
        let last = self.blocks.list.len() - 1;
        loop {
            let count = self.layout(i).len().max(1) as isize;
            if target < 0 {
                if i == 0 {
                    return (0, Affinity::Downstream);
                }
                i -= 1;
                self.lay(engine, i);
                target += self.layout(i).len().max(1) as isize;
            } else if target >= count {
                if i == last {
                    return (self.blocks.text.len(), Affinity::Downstream);
                }
                target -= count;
                i += 1;
                self.lay(engine, i);
            } else {
                let layout = self.layout(i);
                let y = layout.get(target as usize).map_or(0.0, |line| {
                    let metrics = line.metrics();
                    metrics.block_max_coord - metrics.ascent * 0.5
                });
                let cursor = Cursor::from_point(layout, h_pos, y);
                return self.global(i, cursor);
            }
        }
    }

    /// The start or end of the caret's visual line.
    fn line_edge(&mut self, engine: &mut TextEngine, end: bool) -> (usize, Affinity) {
        let (i, cursor) = self.locate(engine, self.focus, self.affinity);
        let layout = self.layout(i);
        let selection = Selection::from(cursor);
        let moved = if end {
            selection.line_end(layout, false)
        } else {
            selection.line_start(layout, false)
        };
        self.global(i, moved.focus())
    }

    /// Lines in a page of the view, for Page Up and Page Down.
    fn page_lines(&self) -> isize {
        let view = self.last_view_h.unwrap_or(600.0) - PAD * 2.0;
        (view / self.style.metrics.line_height).floor().max(1.0) as isize
    }

    fn arrive(&mut self, to: (usize, Affinity), extend: bool) {
        if extend {
            self.select(self.anchor, to);
        } else {
            self.collapse(to);
        }
    }

    // ------------------------------------------------------------- edits

    fn accepts(&mut self, range: Range<usize>, text: &str) -> bool {
        let current = self.raw_text();
        let accepted = self
            .validator
            .as_ref()
            .is_none_or(|validate| validate(current, range, text));
        self.rejected |= !accepted;
        accepted
    }

    /// Splice `text` over `range` as an edit of `kind`: validated, recorded,
    /// caret after it. `false` when refused, and nothing changed.
    fn replace(&mut self, range: Range<usize>, text: &str, kind: Edit) -> bool {
        if range.is_empty() && text.is_empty() {
            return true;
        }
        if !self.accepts(range.clone(), text) {
            return false;
        }
        let before = (self.anchor, self.focus);
        let removed = self.blocks.text[range.clone()].to_owned();
        self.blocks.replace(range.clone(), text);
        let at = range.start + text.len();
        self.collapse((at, Affinity::Downstream));
        self.h_pos = None;
        self.history.record(
            kind,
            Change {
                at: range.start,
                removed,
                inserted: text.to_owned(),
                before,
                after: (at, at),
            },
        );
        self.follow_caret = true;
        true
    }

    fn insert(&mut self, text: &str, kind: Edit) -> bool {
        if text.is_empty() {
            return true;
        }
        let (start, end) = self.ordered();
        self.replace(start..end, text, kind)
    }

    /// Insert plain text as one undo step; a refusal does not truncate it.
    pub fn insert_text(&mut self, engine: &mut TextEngine, text: &str) -> bool {
        self.settle(engine);
        self.follow_caret = true;
        let inserted = self.insert(text, Edit::Other);
        self.history.checkpoint();
        inserted
    }

    pub fn insert_newline(&mut self, engine: &mut TextEngine) {
        self.insert_text(engine, self.newline);
    }

    fn delete_back(&mut self, engine: &mut TextEngine, word: bool) {
        let (start, end) = self.ordered();
        if start != end {
            self.replace(start..end, "", Edit::Deleting);
            return;
        }
        let at = self.focus;
        if at == 0 {
            return;
        }
        let from = if at >= 2 && self.blocks.text.as_bytes().get(at - 2..at) == Some(b"\r\n") {
            at - 2
        } else {
            // Upstream: at a soft cut, the end of the block before.
            let (i, cursor) = self.locate(engine, at, Affinity::Upstream);
            let block_start = self.blocks.list[i].start;
            let layout = self.layout(i);
            if cursor.index() == 0 {
                // The start of a block after a separator: the separator.
                at - self.blocks.list[i - 1].sep
            } else if word {
                block_start + cursor.previous_logical_word(layout).index()
            } else {
                match &cursor.logical_clusters(layout)[0] {
                    Some(cluster) if cluster.is_hard_line_break() || cluster.is_emoji() => {
                        block_start + cluster.text_range().start
                    }
                    _ => previous_char(&self.blocks.text, at),
                }
            }
        };
        self.replace(from..at, "", Edit::Deleting);
    }

    fn delete_forward(&mut self, engine: &mut TextEngine, word: bool) {
        let (start, end) = self.ordered();
        if start != end {
            self.replace(start..end, "", Edit::Deleting);
            return;
        }
        let at = self.focus;
        let text_len = self.blocks.text.len();
        if at >= text_len {
            return;
        }
        let to = if self.blocks.text.as_bytes().get(at..at + 2) == Some(b"\r\n") {
            at + 2
        } else {
            let (i, cursor) = self.locate(engine, at, Affinity::Downstream);
            let block = &self.blocks.list[i];
            let (block_start, text_end, sep) = (block.start, block.text_end(), block.sep);
            let layout = self.layout(i);
            if at >= text_end {
                // The end of a block: its separator, or across a soft cut
                // the next character.
                if sep > 0 {
                    at + sep
                } else {
                    next_char(&self.blocks.text, at)
                }
            } else if word {
                block_start + cursor.next_logical_word(layout).index()
            } else {
                cursor.logical_clusters(layout)[1]
                    .as_ref()
                    .map(|cluster| block_start + cluster.text_range().end)
                    .filter(|end| *end > at)
                    .unwrap_or_else(|| next_char(&self.blocks.text, at))
            }
        };
        self.replace(at..to, "", Edit::Deleting);
    }

    fn undo(&mut self, redo: bool) {
        let next = if redo {
            self.history.peek_redo()
        } else {
            self.history.peek_undo()
        };
        let Some(change) = next else {
            return;
        };
        let (range, with, selection) = if redo {
            (
                change.at..change.at + change.removed.len(),
                change.inserted.clone(),
                change.after,
            )
        } else {
            (
                change.at..change.at + change.inserted.len(),
                change.removed.clone(),
                change.before,
            )
        };
        if !self.accepts(range.clone(), &with) {
            return;
        }
        self.blocks.replace(range, &with);
        if redo {
            self.history.redo();
        } else {
            self.history.undo();
        }
        self.select(selection.0, (selection.1, Affinity::Downstream));
        self.h_pos = None;
        self.follow_caret = true;
    }

    /// The selection, or everything when nothing is selected — the field's
    /// rule for copy and cut.
    fn taken(&self) -> Range<usize> {
        let (start, end) = self.ordered();
        if start == end {
            0..self.blocks.text.len()
        } else {
            start..end
        }
    }

    fn copy(&self) {
        let range = self.taken();
        if !range.is_empty() {
            crate::clipboard::put_plain(&self.blocks.text[range]);
        }
    }

    fn cut(&mut self) {
        let range = self.taken();
        if range.is_empty() {
            return;
        }
        crate::clipboard::put_plain(&self.blocks.text[range.clone()]);
        self.replace(range, "", Edit::Other);
        self.history.checkpoint();
    }

    // -------------------------------------------------------------- keys

    pub fn key(
        &mut self,
        engine: &mut TextEngine,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Typed {
        self.follow_caret = true;
        self.settle(engine);
        let chord = koru_keys::is_chord(mods);
        let shift = mods.shift_key();
        let bare = !mods.control_key() && !mods.super_key() && !mods.alt_key();
        let named = match key {
            Key::Named(named) => Some(*named),
            _ => None,
        };
        match named {
            Some(NamedKey::Enter) if !chord => {
                self.insert(self.newline, Edit::Other);
                self.history.checkpoint();
            }
            Some(NamedKey::Tab) if bare && !shift => {
                self.insert("\t", Edit::Other);
                self.history.checkpoint();
            }
            Some(NamedKey::Enter | NamedKey::Tab | NamedKey::Escape) => return Typed::Passed,
            Some(
                direction @ (NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::PageUp
                | NamedKey::PageDown),
            ) => {
                self.history.checkpoint();
                let lines = match direction {
                    NamedKey::ArrowUp => -1,
                    NamedKey::ArrowDown => 1,
                    NamedKey::PageUp => -self.page_lines(),
                    _ => self.page_lines(),
                };
                let to = self.move_lines(engine, lines);
                self.arrive(to, shift);
                // The column is kept for the next vertical move.
                return Typed::Handled;
            }
            Some(direction @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
                self.history.checkpoint();
                let forward = direction == NamedKey::ArrowRight;
                let (start, end) = self.ordered();
                let to = if !shift && !chord && start != end {
                    (if forward { end } else { start }, Affinity::Downstream)
                } else {
                    self.step(engine, forward, chord)
                };
                self.arrive(to, shift);
            }
            Some(edge @ (NamedKey::Home | NamedKey::End)) => {
                self.history.checkpoint();
                let end = edge == NamedKey::End;
                let to = if chord {
                    (
                        if end { self.blocks.text.len() } else { 0 },
                        Affinity::Downstream,
                    )
                } else {
                    self.line_edge(engine, end)
                };
                self.arrive(to, shift);
            }
            Some(NamedKey::Backspace) => self.delete_back(engine, chord),
            Some(NamedKey::Delete) => self.delete_forward(engine, chord),
            Some(NamedKey::Space) if !chord => {
                self.insert(" ", Edit::Typing);
                self.history.checkpoint();
            }
            _ if chord => self.chord(key, text, shift),
            _ => {
                if let Some(typed) = text
                    && !typed.chars().any(char::is_control)
                    && self.insert(typed, Edit::Typing)
                    && typed.chars().any(char::is_whitespace)
                {
                    self.history.checkpoint();
                }
            }
        }
        self.h_pos = None;
        Typed::Handled
    }

    fn chord(&mut self, key: &Key, text: Option<&str>, shift: bool) {
        match crate::keys::ctrl_letter(key, text) {
            Some('a') => {
                self.history.checkpoint();
                self.select(0, (self.blocks.text.len(), Affinity::Downstream));
            }
            Some('v') => {
                if let Some(pasted) = crate::clipboard::plain() {
                    self.insert(&pasted, Edit::Other);
                    self.history.checkpoint();
                }
            }
            Some('c') => self.copy(),
            Some('x') => self.cut(),
            Some('z') => self.undo(shift),
            _ => {}
        }
    }

    // ------------------------------------------------------------- mouse

    /// The text-local point under a window point in `rect`.
    fn local(&self, rect: koru_draw::geometry::Rect, x: f32, y: f32) -> (f32, f32) {
        (
            x - rect.x - self.column_in(rect).0,
            y - rect.y - PAD + self.scroll_y,
        )
    }

    /// The caret position under a text-local point.
    fn hit(&mut self, engine: &mut TextEngine, x: f32, y: f32) -> (usize, Affinity) {
        let (i, local_y) = self.block_at_y(engine, y);
        let cursor = Cursor::from_point(self.layout(i), x, local_y);
        self.global(i, cursor)
    }

    /// The block at a text-local `y`, laid out, and `y` inside it.
    fn block_at_y(&mut self, engine: &mut TextEngine, y: f32) -> (usize, f32) {
        let tops = self.blocks.tops();
        let last = self.blocks.list.len() - 1;
        let i = tops
            .partition_point(|top| *top <= y)
            .saturating_sub(1)
            .min(last);
        self.lay(engine, i);
        (i, (y - tops[i]).max(0.0))
    }

    pub fn click(
        &mut self,
        engine: &mut TextEngine,
        rect: koru_draw::geometry::Rect,
        x: f32,
        y: f32,
    ) -> bool {
        if !rect.contains(x, y) {
            return false;
        }
        self.settle(engine);
        self.ensure_width(rect);
        self.history.checkpoint();
        let (lx, ly) = self.local(rect, x, y);
        let at = self.hit(engine, lx, ly);
        self.collapse(at);
        self.h_pos = None;
        self.dragging = true;
        self.follow_caret = true;
        true
    }

    pub fn drag(
        &mut self,
        engine: &mut TextEngine,
        rect: koru_draw::geometry::Rect,
        x: f32,
        y: f32,
    ) -> bool {
        if !self.dragging {
            return false;
        }
        self.ensure_width(rect);
        let (lx, ly) = self.local(rect, x, y);
        let at = self.hit(engine, lx, ly);
        self.select(self.anchor, at);
        self.follow_caret = true;
        true
    }

    pub fn double_click(
        &mut self,
        engine: &mut TextEngine,
        rect: koru_draw::geometry::Rect,
        x: f32,
        y: f32,
    ) -> bool {
        if !rect.contains(x, y) {
            return false;
        }
        self.settle(engine);
        self.ensure_width(rect);
        self.history.checkpoint();
        let (lx, ly) = self.local(rect, x, y);
        let (i, local_y) = self.block_at_y(engine, ly);
        let word = Selection::word_from_point(self.layout(i), lx, local_y);
        let start = self.blocks.list[i].start;
        self.select(
            start + word.anchor().index(),
            (start + word.focus().index(), word.focus().affinity()),
        );
        self.dragging = false;
        self.follow_caret = true;
        true
    }

    pub fn release(&mut self) {
        self.dragging = false;
        self.thumb_grab = None;
    }

    /// Scroll by `dy`, as far as the content goes; the view then stays put
    /// rather than following the caret. `true` when it moved.
    pub fn scroll_by(&mut self, dy: f32) -> bool {
        let before = self.scroll_y;
        self.scroll_y = (self.scroll_y + dy).max(0.0);
        if self.content_h > 0.0 {
            let max = self
                .last_view_h
                .map_or(f32::MAX, |view| (self.content_h - view).max(0.0));
            self.scroll_y = self.scroll_y.min(max);
        }
        self.follow_caret = false;
        (self.scroll_y - before).abs() > f32::EPSILON
    }

    pub fn overflows(&self, rect: koru_draw::geometry::Rect) -> bool {
        self.content_h > rect.h + 0.5
    }

    pub fn scrollbar_press(&mut self, rect: koru_draw::geometry::Rect, x: f32, y: f32) -> bool {
        let Some(geom) =
            crate::scrollbar::ScrollbarGeom::for_content(rect, self.content_h, self.scroll_y)
        else {
            return false;
        };
        if !geom.in_gutter(x, y) {
            return false;
        }
        let grab = geom.grab_at(x, y);
        self.thumb_grab = Some(grab);
        self.scroll_y = geom.scroll_for_pointer(y, grab);
        self.follow_caret = false;
        true
    }

    pub fn scrollbar_drag(&mut self, rect: koru_draw::geometry::Rect, y: f32) -> bool {
        let Some(grab) = self.thumb_grab else {
            return false;
        };
        if let Some(geom) =
            crate::scrollbar::ScrollbarGeom::for_content(rect, self.content_h, self.scroll_y)
        {
            self.scroll_y = geom.scroll_for_pointer(y, grab);
        }
        true
    }

    // --------------------------------------------------------- dictation

    pub fn is_composing(&self) -> bool {
        self.composition.is_some()
    }

    /// Open a composition over the selection, or at the caret.
    pub fn begin_composition(&mut self, _engine: &mut TextEngine) -> bool {
        if self.composition.is_some() {
            return false;
        }
        self.history.checkpoint();
        let (start, end) = self.ordered();
        self.composition = Some(Composition {
            before: self.blocks.text.clone(),
            selection: (self.anchor, self.focus),
            start,
            end,
            text: String::new(),
            shown: end - start,
            updated: false,
        });
        true
    }

    fn accepts_composition(&mut self, text: &str) -> bool {
        let Some(c) = &self.composition else {
            return true;
        };
        let accepted = self
            .validator
            .as_ref()
            .is_none_or(|validate| validate(&c.before, c.start..c.end, text));
        self.rejected |= !accepted;
        accepted
    }

    /// Put `text` in the composition's slot. Touches no history.
    fn show(&mut self, text: &str) {
        let Some(c) = &mut self.composition else {
            return;
        };
        let slot = c.start..c.start + c.shown;
        c.shown = text.len();
        let at = c.start + text.len();
        if self.blocks.text[slot.clone()] != *text {
            self.blocks.replace(slot, text);
        }
        self.collapse((at, Affinity::Downstream));
    }

    /// Replace the provisional text. Touches no history.
    pub fn update_composition(&mut self, _engine: &mut TextEngine, text: &str) {
        self.follow_caret = true;
        if !self.accepts_composition(text) {
            return;
        }
        let Some(c) = &mut self.composition else {
            return;
        };
        if c.updated && c.text == text {
            return;
        }
        c.text.clear();
        c.text.push_str(text);
        c.updated = true;
        self.show(text);
    }

    /// Make `text` real: one edit, one undo step, composition closed.
    pub fn commit_composition(&mut self, engine: &mut TextEngine, text: &str) {
        self.follow_caret = true;
        if !self.accepts_composition(text) {
            self.cancel_composition(engine);
            return;
        }
        self.show(text);
        let Some(c) = self.composition.take() else {
            return;
        };
        let removed = &c.before[c.start..c.end];
        if removed == text {
            return;
        }
        let at = c.start + text.len();
        self.history.record(
            Edit::Other,
            Change {
                at: c.start,
                removed: removed.to_owned(),
                inserted: text.to_owned(),
                before: c.selection,
                after: (at, at),
            },
        );
        self.history.checkpoint();
    }

    /// Throw the composition away: the authored text and selection return.
    pub fn cancel_composition(&mut self, _engine: &mut TextEngine) {
        let Some(c) = &self.composition else {
            return;
        };
        let original = c.before[c.start..c.end].to_owned();
        let selection = c.selection;
        self.show(&original);
        self.composition = None;
        self.select(selection.0, (selection.1, Affinity::Downstream));
    }

    /// Any ordinary input ends an open dictation by committing what it holds;
    /// one that never heard a word just closes.
    fn settle(&mut self, engine: &mut TextEngine) {
        match self
            .composition
            .as_ref()
            .map(|c| (c.updated, c.text.clone()))
        {
            Some((true, text)) => self.commit_composition(engine, &text),
            Some((false, _)) => self.cancel_composition(engine),
            None => {}
        }
    }

    fn composition_span(&self) -> Option<Range<usize>> {
        let c = self.composition.as_ref().filter(|c| c.updated)?;
        Some(c.start..c.start + c.shown)
    }

    /// The provisional run in `rect`'s coordinates, clipped to it; a
    /// zero-width rectangle at the insertion point while it is empty.
    pub fn composition_rect_in(
        &self,
        rect: koru_draw::geometry::Rect,
    ) -> Option<koru_draw::geometry::Rect> {
        let (x0, y0, x1, y1) = self.composition_bounds()?;
        let (x, y) = self.layout_origin(rect);
        let left = (x0 as f32 + x).clamp(rect.x, rect.x + rect.w);
        let top = (y0 as f32 + y).clamp(rect.y, rect.y + rect.h);
        let right = (x1 as f32 + x).clamp(left, rect.x + rect.w);
        let bottom = (y1 as f32 + y).clamp(top, rect.y + rect.h);
        Some(koru_draw::geometry::Rect::new(
            left,
            top,
            right - left,
            bottom - top,
        ))
    }

    /// The provisional run's bounds in the text's own coordinates.
    fn composition_bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let c = self.composition.as_ref()?;
        let span = c.start..c.start + if c.updated { c.shown } else { 0 };
        let tops = self.blocks.tops();
        let mut bounds: Option<(f64, f64, f64, f64)> = None;
        let mut add = |x0: f64, y0: f64, x1: f64, y1: f64| {
            bounds = Some(match bounds {
                None => (x0, y0, x1, y1),
                Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            });
        };
        if span.is_empty() {
            let (i, cursor) = self.located(span.start, Affinity::Downstream)?;
            let bb = cursor.geometry(self.layout(i), 0.0);
            let top = f64::from(tops[i]);
            add(bb.x0, bb.y0 + top, bb.x0, bb.y1 + top);
        } else {
            for i in self.blocks_over(&span) {
                let layout = self.blocks.layout(i)?;
                let Some(local) = self.local_span(i, &span) else {
                    continue;
                };
                let top = f64::from(tops[i]);
                local_selection(layout, local).geometry_with(layout, |bb, _| {
                    add(bb.x0, bb.y0 + top, bb.x1, bb.y1 + top);
                });
            }
        }
        bounds
    }

    /// The caret's box in `rect`'s coordinates, clipped to it: where an input
    /// method puts its candidates.
    pub fn caret_rect_in(
        &self,
        rect: koru_draw::geometry::Rect,
    ) -> Option<koru_draw::geometry::Rect> {
        let (i, cursor) = self.located(self.focus, self.affinity)?;
        let caret = cursor.geometry(self.layout(i), theme::caret_w());
        let (x, y) = self.layout_origin(rect);
        let y = y + self.blocks.tops()[i];
        let left = (caret.x0 as f32 + x).clamp(rect.x, rect.x + rect.w);
        let top = (caret.y0 as f32 + y).clamp(rect.y, rect.y + rect.h);
        Some(koru_draw::geometry::Rect::new(
            left,
            top,
            (caret.x1 - caret.x0) as f32,
            (caret.y1 as f32 + y).clamp(top, rect.y + rect.h) - top,
        ))
    }

    /// The blocks a byte range touches.
    fn blocks_over(&self, span: &Range<usize>) -> Range<usize> {
        let first = self.blocks.index_at(span.start);
        let last = self
            .blocks
            .index_at(span.end.saturating_sub(1).max(span.start));
        first..last + 1
    }

    /// `span` inside block `i`'s layout, if any of it is there.
    fn local_span(&self, i: usize, span: &Range<usize>) -> Option<Range<usize>> {
        let block = &self.blocks.list[i];
        let start = span.start.clamp(block.start, block.text_end()) - block.start;
        let end = span.end.clamp(block.start, block.text_end()) - block.start;
        (start < end).then_some(start..end)
    }

    // ----------------------------------------------------- accessibility

    /// The blocks laid out for the current width, in order. A block not yet
    /// laid out is missing until it is ([`layout_pending`](Self::layout_pending)).
    pub fn laid_blocks(&self) -> Vec<LaidBlock<'_>> {
        let tops = self.blocks.tops();
        self.blocks
            .list
            .iter()
            .enumerate()
            .filter_map(|(i, block)| {
                Some(LaidBlock {
                    id: block.id,
                    start: block.start,
                    text: &self.blocks.text[block.start..block.text_end()],
                    separator: &self.blocks.text[block.text_end()..block.end()],
                    layout: self.blocks.layout(i)?,
                    top: tops[i],
                })
            })
            .collect()
    }

    /// How many blocks are laid out for the current width.
    pub fn laid_out(&self) -> usize {
        self.blocks.list.iter().filter(|block| block.fresh).count()
    }

    /// A caret as (its block's id, its cursor there), if that block is laid out.
    pub fn block_cursor(&self, at: usize, upstream: bool) -> Option<(u64, Cursor)> {
        let affinity = if upstream {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
        let (i, cursor) = self.located(at, affinity)?;
        Some((self.blocks.list[i].id, cursor))
    }

    // ----------------------------------------------------------- drawing

    /// Where the text's own coordinates start in `rect`, scroll included.
    pub fn layout_origin(&self, rect: koru_draw::geometry::Rect) -> (f32, f32) {
        (
            rect.x + self.column_in(rect).0,
            rect.y + PAD - self.scroll_y,
        )
    }

    fn ensure_width(&mut self, rect: koru_draw::geometry::Rect) {
        let width = self.column_in(rect).1;
        if self.width != Some(width) {
            self.width = Some(width);
            self.blocks.invalidate();
        }
    }

    /// The height its whole text takes at `width`, in lines between
    /// `min_lines` and `max_lines`, padding included. Lays everything out.
    pub fn desired_height(
        &mut self,
        engine: &mut TextEngine,
        width: f32,
        line_height: f32,
        min_lines: usize,
        max_lines: usize,
    ) -> f32 {
        self.ensure_width(koru_draw::geometry::Rect::new(
            0.0,
            0.0,
            width + PAD * 2.0,
            0.0,
        ));
        for i in 0..self.blocks.list.len() {
            self.lay(engine, i);
        }
        let lines = (self.blocks.height() / line_height)
            .ceil()
            .max(min_lines as f32);
        lines.min(max_lines as f32) * line_height + PAD * 2.0
    }

    pub fn draw(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: koru_draw::geometry::Rect,
        placeholder: Option<&str>,
        focused: bool,
    ) {
        let bare = crate::text_input::InputStyle::bare(self.style);
        self.draw_in(scene, root, engine, rect, placeholder, focused, bare);
    }

    /// The editor in `input`'s box, as [`TextArea::draw_in`](super::TextArea::draw_in).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_in(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: koru_draw::geometry::Rect,
        placeholder: Option<&str>,
        focused: bool,
        input: crate::text_input::InputStyle,
    ) {
        if let Some(fill) = input.fill {
            koru_draw::scene::fill(
                scene,
                root,
                fill,
                &koru_draw::scene::rrect(rect.x, rect.y, rect.w, rect.h, input.radius),
            );
        }
        if let Some(border) = input.border {
            let width = theme::BORDER_W as f32;
            let half = width * 0.5;
            koru_draw::scene::stroke(
                scene,
                root,
                border,
                theme::BORDER_W,
                &koru_draw::scene::rrect(
                    rect.x + half,
                    rect.y + half,
                    rect.w - width,
                    rect.h - width,
                    input.radius,
                ),
            );
        }
        self.ensure_width(rect);
        let view_h = (rect.h - PAD * 2.0).max(1.0);
        if focused && self.follow_caret {
            let (i, cursor) = self.locate(engine, self.focus, self.affinity);
            let caret = cursor.geometry(self.layout(i), theme::caret_w());
            let top = self.blocks.tops()[i];
            self.scroll_y = self
                .scroll_y
                .min(top + caret.y0 as f32)
                .max(top + caret.y1 as f32 - view_h);
        }
        // Lay out what will show. A block straddling the top keeps the
        // scroll offset into it; only blocks wholly above move the view.
        let mut top = 0.0;
        for i in 0..self.blocks.list.len() {
            if top > self.scroll_y + view_h {
                break;
            }
            let height = self.blocks.list[i].height;
            let grown = if top + height >= self.scroll_y {
                self.lay(engine, i)
            } else {
                0.0
            };
            top += height + grown;
        }
        self.scroll_y = self
            .scroll_y
            .clamp(0.0, (self.blocks.height() - view_h).max(0.0));

        let (x, y) = self.layout_origin(rect);
        let clip = Rect::new(
            rect.x as f64 + 1.0,
            rect.y as f64 + 1.0,
            (rect.x + rect.w) as f64 - 1.0,
            (rect.y + rect.h) as f64 - 1.0,
        );
        scene.push_clip_layer(Fill::NonZero, root, &clip);
        let tops = self.blocks.tops();
        let (start, end) = self.ordered();
        let selected = start..end;
        let composition = self.composition_span();
        for i in 0..self.blocks.list.len() {
            if tops[i + 1] < self.scroll_y {
                continue;
            }
            if tops[i] > self.scroll_y + view_h {
                break;
            }
            let Some(layout) = self.blocks.layout(i) else {
                continue;
            };
            let oy = y + tops[i];
            if let Some(local) = self.local_span(i, &selected) {
                local_selection(layout, local).geometry_with(layout, |bb, _| {
                    let shown = Rect::new(
                        bb.x0 + x as f64,
                        bb.y0 + oy as f64,
                        bb.x1 + x as f64,
                        bb.y1 + oy as f64,
                    );
                    scene.fill(Fill::NonZero, root, theme::selection_color(), None, &shown);
                });
            }
            koru_draw::scene::draw_layout_visible(
                scene,
                root,
                layout,
                x,
                oy,
                Some(theme::p().text),
                rect.y..rect.y + rect.h,
            );
            if let Some(local) = composition
                .as_ref()
                .and_then(|span| self.local_span(i, span))
            {
                draw_composition(scene, root, layout, local, x, oy, clip);
            }
        }
        if self.is_empty()
            && self.composition.is_none()
            && let Some(placeholder) = placeholder
        {
            let width = self.column_in(rect).1;
            let ghost = engine.simple_layout_wrapped(placeholder, self.style, width);
            koru_draw::scene::draw_layout(scene, root, &ghost, x, y, Some(theme::p().placeholder));
        }
        if focused
            && input.caret != FieldCaret::Hidden
            && let Some((i, cursor)) = self.located(self.focus, self.affinity)
        {
            let layout = self.layout(i);
            let caret = cursor.geometry(layout, theme::caret_w());
            let (baseline, ascent, descent) = TextEngine::line_ink(layout, caret);
            let quad = theme::caret_quad(caret, baseline, ascent, descent, x, y + tops[i], 0.0);
            koru_draw::scene::fill_caret_quad(scene, root, theme::caret_color().color(), quad);
        }
        scene.pop_layer();
        self.lay_out_pending(engine);
        self.content_h = self.blocks.height() + PAD * 2.0;
        self.last_view_h = Some(rect.h);
        if let Some(geom) =
            crate::scrollbar::ScrollbarGeom::for_content(rect, self.content_h, self.scroll_y)
        {
            crate::scrollbar::draw(scene, root, geom, false);
        }
    }

    /// Lay out blocks still waiting, within the frame's budget. A block wholly
    /// above the view moves the view by its change, so what shows stays put.
    fn lay_out_pending(&mut self, engine: &mut TextEngine) {
        if !self.blocks.pending() {
            return;
        }
        let began = Instant::now();
        let mut top = 0.0;
        for i in 0..self.blocks.list.len() {
            let height = self.blocks.list[i].height;
            if !self.blocks.list[i].fresh {
                let grown = self.lay(engine, i);
                if top + height <= self.scroll_y {
                    self.scroll_y += grown;
                }
                if began.elapsed() >= PENDING_BUDGET {
                    break;
                }
            }
            top += self.blocks.list[i].height;
        }
    }
}

impl crate::dictation::DictationTarget for BlockTextArea {
    type Cx<'a> = &'a mut TextEngine;

    fn begin_composition(&mut self, cx: Self::Cx<'_>) -> bool {
        BlockTextArea::begin_composition(self, cx)
    }

    fn update_composition(&mut self, cx: Self::Cx<'_>, text: &str) {
        BlockTextArea::update_composition(self, cx, text);
    }

    fn commit_composition(&mut self, cx: Self::Cx<'_>, text: &str) {
        BlockTextArea::commit_composition(self, cx, text);
    }

    fn cancel_composition(&mut self, cx: Self::Cx<'_>) {
        BlockTextArea::cancel_composition(self, cx);
    }

    /// In the text's own coordinates, as `TextArea`'s.
    fn composition_rect(&self) -> Option<koru_draw::geometry::Rect> {
        let (x0, y0, x1, y1) = self.composition_bounds()?;
        Some(koru_draw::geometry::Rect::new(
            x0 as f32,
            y0 as f32,
            (x1 - x0) as f32,
            (y1 - y0) as f32,
        ))
    }
}

/// A selection of `local` bytes in one layout.
fn local_selection(layout: &Layout<Brush>, local: Range<usize>) -> Selection {
    Selection::new(
        Cursor::from_byte_index(layout, local.start, Affinity::Downstream),
        Cursor::from_byte_index(layout, local.end, Affinity::Upstream),
    )
}

fn previous_char(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next_char(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
}
