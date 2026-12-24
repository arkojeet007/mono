// SPDX-License-Identifier: MPL-2.0

//! **A responsive grid of equal cards that builds only the rows in view.**
//!
//! Pure geometry, host-fed: the host says how wide the grid is, how many items
//! it has, how tall a card is and which band of the grid is on screen; the
//! grid answers how many columns fit, how wide each card is, which rows to
//! build, and how tall the space above and below them is. It draws nothing and
//! owns nothing, so a host builds the visible rows from its own items — an
//! element tree, a list of rects, anything — between two spacers that keep the
//! scrollable height honest.
//!
//! That is the whole point of it: a grid of 2,500 cards builds a screenful
//! and an overscan, never 2,500 (Library PLAN.final §5.3). The layout is a
//! handful of multiplications, so asking it every frame costs nothing.

use std::ops::Range;

/// The grid's fixed rules: how narrow a card may get, the gaps, a card's
/// height, and how many rows beyond the screen to keep built.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CardGrid {
    pub min_card_w: f32,
    pub gap: f32,
    pub card_h: f32,
    /// Rows built above and below the visible band, so a scroll shows cards
    /// already laid out rather than a frame of empty space.
    pub overscan_rows: usize,
}

/// One answer: what to build and the space around it.
#[derive(Clone, Debug, PartialEq)]
pub struct GridLayout {
    pub columns: usize,
    pub card_w: f32,
    /// A card's height plus the gap under it — the step from row to row.
    pub row_step: f32,
    pub rows_total: usize,
    /// The rows to build: their items are `rows.start * columns ..`.
    pub rows: Range<usize>,
    /// The height of the rows above `rows` that are not built.
    pub space_above: f32,
    /// The height of the rows below `rows` that are not built.
    pub space_below: f32,
    /// The whole grid's height, built or not.
    pub content_h: f32,
}

impl GridLayout {
    /// The items the built rows hold, clamped to `items`.
    pub fn items(&self, items: usize) -> Range<usize> {
        let start = (self.rows.start * self.columns).min(items);
        let end = (self.rows.end * self.columns).min(items);
        start..end
    }

    /// The row an item sits on.
    pub fn row_of(&self, index: usize) -> usize {
        index / self.columns.max(1)
    }
}

impl CardGrid {
    /// Lay out `items` cards across `width`, with the grid's visible band
    /// running from `visible_top` (the grid's own coordinates, so `0` is its
    /// first row and a negative value means the grid starts below the top of
    /// the screen) for `visible_h`.
    pub fn layout(&self, width: f32, items: usize, visible_top: f32, visible_h: f32) -> GridLayout {
        let gap = self.gap.max(0.0);
        let min_w = self.min_card_w.max(1.0);
        let columns = (((width.max(0.0) + gap) / (min_w + gap)).floor() as usize).max(1);
        let card_w = ((width.max(0.0) - gap * (columns - 1) as f32) / columns as f32).max(0.0);
        let row_step = self.card_h.max(0.0) + gap;
        let rows_total = items.div_ceil(columns);
        let content_h = if rows_total == 0 {
            0.0
        } else {
            rows_total as f32 * row_step - gap
        };
        if rows_total == 0 || row_step <= 0.0 {
            return GridLayout {
                columns,
                card_w,
                row_step,
                rows_total,
                rows: 0..0,
                space_above: 0.0,
                space_below: 0.0,
                content_h,
            };
        }
        let first_seen = (visible_top / row_step).floor().max(0.0) as usize;
        let last_seen = ((visible_top + visible_h.max(0.0)) / row_step)
            .ceil()
            .max(0.0) as usize;
        let start = first_seen
            .saturating_sub(self.overscan_rows)
            .min(rows_total);
        let end = (last_seen + self.overscan_rows).clamp(start, rows_total);
        let space_above = start as f32 * row_step;
        let below_rows = rows_total - end;
        let space_below = if below_rows == 0 {
            0.0
        } else {
            below_rows as f32 * row_step
        };
        GridLayout {
            columns,
            card_w,
            row_step,
            rows_total,
            rows: start..end,
            space_above,
            space_below,
            content_h,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: CardGrid = CardGrid {
        min_card_w: 160.0,
        gap: 12.0,
        card_h: 188.0,
        overscan_rows: 1,
    };

    #[test]
    fn columns_follow_the_width_and_cards_share_it() {
        let l = GRID.layout(800.0, 10, 0.0, 600.0);
        assert_eq!(l.columns, 4);
        let used = l.card_w * 4.0 + 12.0 * 3.0;
        assert!((used - 800.0).abs() < 0.01);
        assert_eq!(GRID.layout(10.0, 3, 0.0, 600.0).columns, 1, "never zero");
    }

    /// **Thousands of cards build a screenful**: the rows in view and the
    /// overscan, with spacers that keep the scrollable height whole.
    #[test]
    fn only_the_rows_in_view_are_built() {
        let items = 2_500;
        let l = GRID.layout(800.0, items, 20_000.0, 600.0);
        assert_eq!(l.rows_total, 625);
        assert!(l.rows.len() <= 6, "{:?}", l.rows);
        let built = l.items(items);
        assert!(built.len() <= 24);
        let rebuilt = l.space_above + l.rows.len() as f32 * l.row_step + l.space_below;
        assert!(
            (rebuilt - (l.content_h + 12.0)).abs() < 0.01,
            "the height is whole"
        );
    }

    #[test]
    fn the_top_and_the_end_clamp() {
        let top = GRID.layout(800.0, 9, -300.0, 600.0);
        assert_eq!(top.rows, 0..3);
        assert_eq!(top.space_above, 0.0);
        let end = GRID.layout(800.0, 9, 10_000.0, 600.0);
        assert_eq!(end.rows.end, 3);
        assert_eq!(end.space_below, 0.0);
        assert_eq!(GRID.layout(800.0, 0, 0.0, 600.0).rows, 0..0);
    }
}
