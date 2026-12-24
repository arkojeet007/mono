// SPDX-License-Identifier: MPL-2.0

//! **The text of a [`BlockTextArea`](super::BlockTextArea), cut into blocks
//! of whole lines, each laid out on its own.**
//!
//! One layout for a whole file is re-shaped from the first byte to the last on
//! every keystroke: measured on 2026-12-06, 164 ms per key in a 1 MB file. Cut
//! into blocks, an edit re-lays out the block it lands in and nothing else, so
//! a keystroke costs the same in a 1 MB file as in a 1 KB one.
//!
//! A block ends after a line separator (`\n`, `\r\n` or `\r`), which belongs
//! to it but is **not** in its layout: a layout of `"abc\n"` would draw an
//! empty line after `abc`, and the next block already starts there. The last
//! block has no separator, and is empty when the text ends with one — that
//! empty last line is a real place a caret can stand. A line longer than
//! [`LONG_LINE`] is also cut inside itself (a *soft* cut, no separator), so
//! one very long line is never one slow layout; the cut draws as a wrap.

use koru_draw::text::TextEngine;
use koru_draw::theme::{Brush, TextStyle};
use parley::Layout;
use std::ops::Range;

/// A block is closed at the first line end at or past this many bytes.
pub(super) const TARGET: usize = 8 * 1024;
/// A line longer than this is cut inside itself.
pub(super) const LONG_LINE: usize = 2 * TARGET;

pub(super) struct Block {
    pub start: usize,
    /// Its bytes, its trailing separator included.
    pub len: usize,
    /// The trailing separator's bytes: 1 or 2, or 0 for the last block and a
    /// soft cut.
    pub sep: usize,
    /// New whenever its layout is, so a cache keyed by it never serves runs
    /// laid out for other text or another width.
    pub id: u64,
    pub layout: Option<Layout<Brush>>,
    /// Whether `layout` is for the current text, width and style. A stale
    /// layout is kept only for its height, the best estimate until the block
    /// is laid out again.
    pub fresh: bool,
    /// Measured from `layout`, or estimated from its hard lines until then.
    pub height: f32,
}

impl Block {
    pub fn end(&self) -> usize {
        self.start + self.len
    }

    /// Where the text it lays out ends: before its separator.
    pub fn text_end(&self) -> usize {
        self.start + self.len - self.sep
    }
}

/// A cut of the text: start, bytes, separator bytes, hard lines.
type Cut = (usize, usize, usize, usize);

pub(super) struct Blocks {
    pub text: String,
    pub list: Vec<Block>,
    next_id: u64,
    line_height: f32,
}

impl Blocks {
    pub fn new(text: &str, line_height: f32) -> Self {
        let mut blocks = Self {
            text: String::new(),
            list: Vec::new(),
            next_id: 1,
            line_height,
        };
        blocks.set_text(text);
        blocks
    }

    /// Replace everything; every block is new and laid out when first needed.
    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        let mut cuts = Vec::new();
        cut(&self.text, 0, self.text.len(), &mut cuts);
        self.list = cuts.into_iter().map(|c| self.block(c)).collect();
    }

    fn block(&mut self, (start, len, sep, lines): Cut) -> Block {
        self.next_id += 1;
        Block {
            start,
            len,
            sep,
            id: self.next_id,
            layout: None,
            fresh: false,
            height: lines.max(1) as f32 * self.line_height,
        }
    }

    /// A new line height for estimates; every block is laid out again.
    pub fn restyle(&mut self, line_height: f32) {
        self.line_height = line_height;
        self.invalidate();
    }

    /// The width or the style changed: every layout is stale, its height kept
    /// as the estimate.
    pub fn invalidate(&mut self) {
        for block in &mut self.list {
            block.fresh = false;
        }
    }

    /// The block holding byte `at`: the last one starting at or before it.
    /// `at` equal to a block's end is the next block's start.
    pub fn index_at(&self, at: usize) -> usize {
        self.list
            .partition_point(|block| block.start <= at)
            .saturating_sub(1)
    }

    /// **Splice `with` over `range`**, re-cutting only the blocks around it.
    ///
    /// The blocks either side of the edit are re-cut too: an edit at a
    /// boundary can join a `\r` and a `\n` into one separator, or delete one.
    /// A re-cut block whose bytes did not change keeps its layout, so
    /// neighbours cost nothing.
    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        let first = self.index_at(range.start).saturating_sub(1);
        let last = (self.index_at(range.end) + 1).min(self.list.len() - 1);
        let from = self.list[first].start;
        let old_to = self.list[last].end();
        self.text.replace_range(range.clone(), with);
        let grown = with.len() as isize - range.len() as isize;
        let to = old_to.saturating_add_signed(grown);
        let mut cuts = Vec::new();
        cut(&self.text, from, to, &mut cuts);
        let mut old: Vec<Block> = self.list.drain(first..=last).collect();
        let mut fresh = Vec::with_capacity(cuts.len());
        for c @ (start, len, sep, _) in cuts {
            let kept = old.iter_mut().position(|b| {
                b.len == len
                    && b.sep == sep
                    && ((b.end() <= range.start && b.start == start)
                        || (b.start >= range.end && b.start.saturating_add_signed(grown) == start))
            });
            fresh.push(match kept {
                Some(i) => {
                    let mut block = old.swap_remove(i);
                    block.start = start;
                    block
                }
                None => self.block(c),
            });
        }
        let count = fresh.len();
        self.list.splice(first..first, fresh);
        for block in &mut self.list[first + count..] {
            block.start = block.start.saturating_add_signed(grown);
        }
    }

    /// Lay block `i` out for `width` if it is not already. Its height change.
    pub fn lay_out(
        &mut self,
        i: usize,
        engine: &mut TextEngine,
        style: TextStyle,
        face: Option<(&'static str, f32)>,
        width: f32,
    ) -> f32 {
        let Self {
            text,
            list,
            next_id,
            line_height,
            ..
        } = self;
        let block = &mut list[i];
        if block.fresh && block.layout.is_some() {
            return 0.0;
        }
        let shown = &text[block.start..block.text_end()];
        let layout = match face {
            Some((stack, weight)) => {
                engine.wrapped_layout_at_weight(shown, style.metrics, stack, weight, width)
            }
            None => engine.simple_layout_wrapped(shown, style, width),
        };
        let height = layout.height().max(*line_height);
        let grown = height - block.height;
        *next_id += 1;
        block.id = *next_id;
        block.height = height;
        block.layout = Some(layout);
        block.fresh = true;
        grown
    }

    /// The fresh layout of block `i`, if it has one.
    pub fn layout(&self, i: usize) -> Option<&Layout<Brush>> {
        let block = &self.list[i];
        block.layout.as_ref().filter(|_| block.fresh)
    }

    /// The top of every block, and the bottom of the last.
    pub fn tops(&self) -> Vec<f32> {
        let mut tops = Vec::with_capacity(self.list.len() + 1);
        let mut y = 0.0;
        tops.push(y);
        for block in &self.list {
            y += block.height;
            tops.push(y);
        }
        tops
    }

    pub fn height(&self) -> f32 {
        self.list.iter().map(|block| block.height).sum()
    }

    /// Whether any block still waits to be laid out.
    pub fn pending(&self) -> bool {
        self.list.iter().any(|block| !block.fresh)
    }
}

/// **Cut `text[from..to]` into blocks.** `from` starts a block and `to` ends
/// one (or is the end of the text), so neither splits a `\r\n`.
fn cut(text: &str, from: usize, to: usize, out: &mut Vec<Cut>) {
    let bytes = text.as_bytes();
    let mut start = from;
    let mut lines = 0;
    let mut sep = 0;
    let mut i = from;
    while i < to {
        let line_start = i;
        let (line_end, this_sep) = match bytes[i..to].iter().position(|&b| b == b'\n' || b == b'\r')
        {
            Some(off) => {
                let at = i + off;
                let two = bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n');
                (at + 1 + usize::from(two), 1 + usize::from(two))
            }
            None => (to, 0),
        };
        if line_end - line_start > LONG_LINE {
            // Close what came before, then cut the line itself.
            if start < line_start {
                out.push((start, line_start - start, sep, lines));
            }
            let text_end = line_end - this_sep;
            let mut piece = line_start;
            while text_end - piece > LONG_LINE {
                let at = soft_cut(text, piece + TARGET);
                out.push((piece, at - piece, 0, 1));
                piece = at;
            }
            start = piece;
            lines = 1;
        } else {
            lines += 1;
        }
        sep = this_sep;
        i = line_end;
        if this_sep > 0 && i - start >= TARGET {
            out.push((start, i - start, sep, lines));
            start = i;
            lines = 0;
        }
    }
    if start < to {
        out.push((start, to - start, sep, lines.max(1)));
    }
    if to == text.len() && (start == to || sep > 0) {
        // Text that ends with a separator, or is empty: its empty last line.
        out.push((to, 0, 0, 1));
    }
}

/// A place near `at` to cut a long line: after a space within the 256 bytes
/// before it, or the nearest character boundary.
fn soft_cut(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let floor = at.saturating_sub(256);
    if let Some(space) = bytes[floor..at]
        .iter()
        .rposition(|&b| b == b' ' || b == b'\t')
    {
        return floor + space + 1;
    }
    let mut at = at;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}
