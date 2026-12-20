// SPDX-License-Identifier: MPL-2.0
//! **Find in the chat** (Steven, 2026-11-26: "Let's add support for inline
//! search ctrl + f, same ux as documents today just on the chat"): the
//! document's find bar, for a conversation. `Ctrl+F` (`⌘F`) opens it at the
//! transcript's top right, or selects its words again; what is typed is
//! found in every message as it reads on screen, case aside; each match is
//! marked, the current one more strongly and scrolled into view; `Enter`
//! and `↓` go to the next, `Shift+Enter` and `↑` to the previous, wrapping;
//! `Esc` closes it.
//!
//! What is searched is each reply block's and each message card's own text
//! as laid out, so a mark sits exactly on its words. A table's cells, a
//! picture and a diagram are not searched.

use super::*;
use koru_i18n::t;
use koru_ui::icon_button::{self, Metrics};
use std::ops::Range;

const PANEL_W: f32 = 380.0;
const ROW_H: f32 = 40.0;
const MARGIN: f32 = 12.0;
const PAD_X: f32 = 10.0;
const GAP: f32 = 2.0;
const METRICS: Metrics = Metrics::COMPACT;

/// A control of the find bar.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FindHit {
    Query,
    Previous,
    Next,
    Close,
}

/// One match: the message, its block (`None` for a message's own card) and
/// the bytes of that text it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FindMatch {
    pub message: usize,
    pub block: Option<usize>,
    pub range: Range<usize>,
}

/// The find bar's state.
pub(crate) struct ChatFind {
    pub(crate) open: bool,
    /// The query field holds the keyboard.
    pub(crate) focused: bool,
    pub(crate) query: TextInput,
    pub(crate) matches: Vec<FindMatch>,
    pub(crate) current: Option<usize>,
    pub(super) hover: Option<FindHit>,
}

impl ChatFind {
    pub(crate) fn new(engine: &mut TextEngine) -> Self {
        Self {
            open: false,
            focused: false,
            query: TextInput::new(engine, theme::role::row()),
            matches: Vec::new(),
            current: None,
            hover: None,
        }
    }
}

/// `needle`'s places in `hay`, case aside, as byte ranges of `hay`.
pub(crate) fn find_all(hay: &str, needle: &str) -> Vec<Range<usize>> {
    let needle: String = needle.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    // The folded text, and for each of its bytes the original byte it came
    // from, so a folded match maps back to the words as written.
    let mut folded = String::with_capacity(hay.len());
    let mut origin = Vec::with_capacity(hay.len() + 1);
    for (at, ch) in hay.char_indices() {
        for lower in ch.to_lowercase() {
            let before = folded.len();
            folded.push(lower);
            origin.extend(std::iter::repeat_n(at, folded.len() - before));
        }
    }
    origin.push(hay.len());
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(offset) = folded[from..].find(&needle) {
        let start = from + offset;
        let end = start + needle.len();
        let original_start = origin[start];
        // The end of the last folded character, in the original.
        let original_end = if end >= folded.len() {
            hay.len()
        } else {
            origin[end]
        };
        if original_end > original_start {
            found.push(original_start..original_end);
        }
        from = end;
    }
    found
}

impl ChatSurface {
    /// The text a message's part reads as on screen, when it is searched.
    fn find_text(&self, message: usize, block: Option<usize>) -> Option<&str> {
        let layout = self.message_layouts.get(message)?;
        match block {
            Some(index) => layout.blocks.get(index).and_then(|block| {
                (block.table.is_none() && block.image.is_none() && !block.diagram_drawn())
                    .then_some(block.text.as_str())
            }),
            None => layout.blocks.is_empty().then_some(layout.display.as_str()),
        }
    }

    /// Find the query again in the whole transcript, keeping the current
    /// match where it still is.
    pub(crate) fn refresh_find(&mut self) {
        let query = self.find.query.raw_text().to_owned();
        let kept = self
            .find
            .current
            .and_then(|index| self.find.matches.get(index))
            .cloned();
        let mut matches = Vec::new();
        for message in 0..self.message_layouts.len() {
            let blocks = self.message_layouts[message].blocks.len();
            let parts: Vec<Option<usize>> = if blocks == 0 {
                vec![None]
            } else {
                (0..blocks).map(Some).collect()
            };
            for block in parts {
                if let Some(text) = self.find_text(message, block) {
                    matches.extend(find_all(text, &query).into_iter().map(|range| FindMatch {
                        message,
                        block,
                        range,
                    }));
                }
            }
        }
        self.find.current = if matches.is_empty() {
            None
        } else {
            Some(
                kept.and_then(|kept| matches.iter().position(|m| *m == kept))
                    .unwrap_or(0),
            )
        };
        self.find.matches = matches;
    }

    /// Open the find bar, or select its words again when it is open.
    pub fn open_find(&mut self) -> bool {
        self.find.open = true;
        self.find.focused = true;
        self.find.query.select_all(&mut self.engine);
        self.refresh_find();
        self.reveal_find();
        true
    }

    pub(crate) fn close_find(&mut self) -> bool {
        if !self.find.open {
            return false;
        }
        self.find.open = false;
        self.find.focused = false;
        self.find.matches.clear();
        self.find.current = None;
        self.find.hover = None;
        self.focus = Focus::Composer;
        true
    }

    /// Go `step` matches on, wrapping, and bring it into view.
    pub(crate) fn step_find(&mut self, step: isize) -> bool {
        let count = self.find.matches.len();
        if count == 0 {
            return false;
        }
        let at = self.find.current.unwrap_or(0) as isize;
        self.find.current = Some((at + step).rem_euclid(count as isize) as usize);
        self.reveal_find();
        true
    }

    /// Scroll just enough that the current match is in view, with room.
    fn reveal_find(&mut self) -> bool {
        let Some(found) = self
            .find
            .current
            .and_then(|index| self.find.matches.get(index))
            .cloned()
        else {
            return false;
        };
        let Some((layout, origin)) = self.response_layout(found.message, found.block) else {
            return false;
        };
        let caret = Selection::from_byte_index(layout, found.range.start, Affinity::Downstream)
            .focus()
            .geometry(layout, 1.0);
        let top = origin.1 + caret.y0 as f32;
        let bottom = origin.1 + caret.y1 as f32;
        let area = self.conversation_hit_rect;
        // Below the bar, which covers the transcript's top.
        let upper = area.y + MARGIN * 2.0 + ROW_H;
        let lower = area.y + area.h - MARGIN;
        let delta = if top < upper {
            top - upper
        } else if bottom > lower {
            bottom - lower + (area.h / 3.0).min(160.0)
        } else {
            return false;
        };
        self.scroll_conversation_to(self.conversation_scroll + delta)
    }

    /// **A key, while the bar may take it.** `Some` when it was the bar's.
    pub(crate) fn find_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        let letter = koru_ui::ctrl_letter(key, text);
        let primary = koru_keys::has_primary(mods) && !koru_keys::has_foreign_primary(mods);
        if primary && !mods.shift_key() && !mods.alt_key() && letter == Some('f') {
            return Some(self.open_find());
        }
        if !self.find.open || !self.find.focused {
            return None;
        }
        match key {
            Key::Named(NamedKey::Escape) => return Some(self.close_find()),
            Key::Named(NamedKey::Enter) => {
                return Some(self.step_find(if mods.shift_key() { -1 } else { 1 }));
            }
            Key::Named(NamedKey::ArrowDown) => return Some(self.step_find(1)),
            Key::Named(NamedKey::ArrowUp) => return Some(self.step_find(-1)),
            _ => {}
        }
        let before = self.find.query.raw_text().to_owned();
        let handled = self.find.query.key(&mut self.engine, key, text, mods);
        if before != self.find.query.raw_text() {
            self.find.current = None;
            self.refresh_find();
            self.reveal_find();
        }
        Some(handled == koru_ui::Typed::Handled || before != self.find.query.raw_text())
    }

    /// The bar and its controls, when it is open.
    fn find_layout(&mut self) -> Option<FindLayout> {
        if !self.find.open {
            return None;
        }
        let area = self.conversation_hit_rect;
        let w = PANEL_W.min(area.w - MARGIN * 2.0).max(160.0);
        let panel = Rect::new(area.x + area.w - w - MARGIN, area.y + MARGIN, w, ROW_H);
        let (cw, ch) = (METRICS.control_width(), METRICS.control_height());
        let cy = panel.y + (ROW_H - ch) * 0.5;
        let close = Rect::new(panel.x + panel.w - 6.0 - cw, cy, cw, ch);
        let next = Rect::new(close.x - GAP - cw - 8.0, cy, cw, ch);
        let previous = Rect::new(next.x - GAP - cw, cy, cw, ch);
        let count = self.find_count_words();
        let count_w = if count.is_empty() {
            0.0
        } else {
            self.engine
                .simple_layout(&count, theme::role::hint())
                .width()
                + 8.0
        };
        let query_w = (previous.x - 6.0 - count_w - (panel.x + PAD_X)).max(40.0);
        let query = Rect::new(panel.x + PAD_X, panel.y + 4.0, query_w, ROW_H - 8.0);
        Some(FindLayout {
            panel,
            query,
            count: (count, query.x + query.w + 4.0),
            previous,
            next,
            close,
        })
    }

    /// *3 of 12*, *No results*, or nothing before anything is typed.
    fn find_count_words(&self) -> String {
        if self.find.query.is_empty() {
            String::new()
        } else if self.find.matches.is_empty() {
            t(self.lang, koru_i18n::Key::AiFindNone).to_owned()
        } else {
            koru_i18n::fill(
                t(self.lang, koru_i18n::Key::AiFindCount),
                &[
                    &(self.find.current.unwrap_or(0) + 1).to_string(),
                    &self.find.matches.len().to_string(),
                ],
            )
        }
    }

    fn find_hit(&mut self, x: f32, y: f32) -> Option<FindHit> {
        let layout = self.find_layout()?;
        [
            (FindHit::Previous, layout.previous),
            (FindHit::Next, layout.next),
            (FindHit::Close, layout.close),
            (FindHit::Query, layout.query),
        ]
        .into_iter()
        .find(|(_, rect)| rect.contains(x, y))
        .map(|(hit, _)| hit)
        .or_else(|| layout.panel.contains(x, y).then_some(FindHit::Query))
    }

    /// A press: the bar's own when it lands on it; elsewhere the bar lets
    /// the keyboard go and the press goes on (`None`).
    pub(crate) fn find_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        if !self.find.open {
            return None;
        }
        match self.find_hit(x, y) {
            Some(FindHit::Query) => {
                let query = self.find_layout()?.query;
                self.find.focused = true;
                self.find.query.click(&mut self.engine, query, x, y);
                Some(true)
            }
            Some(FindHit::Previous) => Some(self.step_find(-1)),
            Some(FindHit::Next) => Some(self.step_find(1)),
            Some(FindHit::Close) => Some(self.close_find()),
            None => {
                self.find.focused = false;
                self.find.query.blur(&mut self.engine);
                None
            }
        }
    }

    /// The pointer moved: the control under it. `Some` when over the bar.
    pub(crate) fn find_mouse_move(&mut self, x: f32, y: f32) -> Option<bool> {
        if !self.find.open {
            return None;
        }
        let hit = self.find_hit(x, y);
        let changed = hit != self.find.hover;
        self.find.hover = hit;
        hit.map(|_| changed)
    }

    /// The marks on one message part, drawn under its words' ink.
    pub(crate) fn draw_find_matches(
        &self,
        canvas: &mut Scene,
        root: Affine,
        message: usize,
        block: Option<usize>,
        ox: f32,
        oy: f32,
    ) {
        if !self.find.open || self.find.matches.is_empty() {
            return;
        }
        let Some(layout) = self.message_layouts.get(message).and_then(|m| match block {
            Some(index) => m.blocks.get(index).map(|block| &block.layout),
            None => Some(&m.layout),
        }) else {
            return;
        };
        let p = theme::p();
        for (index, found) in self.find.matches.iter().enumerate() {
            if found.message != message || found.block != block {
                continue;
            }
            let current = self.find.current == Some(index);
            let ink = if current {
                p.accent.with_alpha(0.45)
            } else {
                theme::selection_color().with_alpha(0.55)
            };
            Selection::new(
                Cursor::from_byte_index(layout, found.range.start, Affinity::Downstream),
                Cursor::from_byte_index(layout, found.range.end, Affinity::Upstream),
            )
            .geometry_with(layout, |bb, _| {
                scene::fill(
                    canvas,
                    root,
                    ink,
                    &scene::rrect(
                        ox + bb.x0 as f32 - 1.0,
                        oy + bb.y0 as f32,
                        (bb.x1 - bb.x0) as f32 + 2.0,
                        (bb.y1 - bb.y0) as f32,
                        2.0,
                    ),
                );
            });
        }
    }

    /// The bar, over the transcript's top right.
    pub(crate) fn draw_find(&mut self, canvas: &mut Scene, root: Affine) {
        if self.find.open {
            // The transcript may have changed under it: find again.
            self.refresh_find();
        }
        let Some(layout) = self.find_layout() else {
            return;
        };
        let p = theme::p();
        scene::floating_panel(
            canvas,
            root,
            layout.panel.x,
            layout.panel.y,
            layout.panel.w,
            layout.panel.h,
            &scene::Panel::popover(10.0),
        );
        let placeholder = t(self.lang, koru_i18n::Key::AiFindPlaceholder);
        let focused = self.find.focused;
        self.find.query.draw(
            canvas,
            root,
            &mut self.engine,
            layout.query,
            InputStyle::bare(theme::role::row()),
            Some(placeholder),
            focused,
        );
        let (count, x) = layout.count;
        if !count.is_empty() {
            let text = self.engine.simple_layout(&count, theme::role::hint());
            scene::draw_layout_first_line(
                canvas,
                root,
                &text,
                x,
                koru_ui::text_field::baseline_centred_y(&text, layout.panel.y, ROW_H),
                Some(p.text_dim),
            );
        }
        for (hit, rect, glyph) in [
            (FindHit::Previous, layout.previous, icons::CARET_UP),
            (FindHit::Next, layout.next, icons::CARET_DOWN),
            (FindHit::Close, layout.close, icons::WINDOW_CLOSE),
        ] {
            icon_button::draw_with(
                canvas,
                root,
                &mut self.engine,
                rect,
                glyph,
                icon_button::State {
                    hovered: self.find.hover == Some(hit),
                    active: false,
                    disabled: self.find.matches.is_empty()
                        && matches!(hit, FindHit::Previous | FindHit::Next),
                },
                METRICS,
            );
        }
    }
}

/// Where the bar's parts sit.
struct FindLayout {
    panel: Rect,
    query: Rect,
    count: (String, f32),
    previous: Rect,
    next: Rect,
    close: Rect,
}

#[cfg(test)]
mod tests;
