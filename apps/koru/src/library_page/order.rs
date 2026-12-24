// SPDX-License-Identifier: MPL-2.0

//! **The order a folder page shows its items in.** Folders always come
//! first; the sort orders the folders among themselves and everything else
//! among itself (Library PLAN.final §5.5). Pure: it reads the items the
//! container handed the page and nothing else.

use std::cmp::Ordering;

use koru_core::explore::KIND_FOLDER;
use koru_workspace_host::library_view::LibrarySort;

use super::Item;

/// `items` in display order, as indices into it, and how many of them —
/// the first ones — are folders. What the container handed over is never
/// reordered: its order is the *Manual* sort, and every other sort's last
/// tie-break.
pub(super) fn display_order(items: &[Item], sort: LibrarySort) -> (Vec<usize>, usize) {
    // Folded once, not once per comparison.
    let names: Vec<String> = match sort {
        LibrarySort::Name | LibrarySort::Size => {
            items.iter().map(|item| item.title.to_lowercase()).collect()
        }
        _ => Vec::new(),
    };
    let is_file = |i: usize| items[i].kind != KIND_FOLDER;
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (&items[a], &items[b]);
        is_file(a)
            .cmp(&is_file(b))
            .then_with(|| match sort {
                LibrarySort::Manual => Ordering::Equal,
                LibrarySort::Name => names[a].cmp(&names[b]),
                LibrarySort::Modified => newest_first(x.changed_ms, y.changed_ms),
                // What was never opened here follows what was, most
                // recently changed first.
                LibrarySort::Opened => newest_first(x.opened_ms, y.opened_ms)
                    .then_with(|| newest_first(x.changed_ms, y.changed_ms)),
                LibrarySort::Size => y
                    .bytes()
                    .cmp(&x.bytes())
                    .then_with(|| names[a].cmp(&names[b])),
            })
            .then(a.cmp(&b))
    });
    let folders = order.iter().take_while(|&&i| !is_file(i)).count();
    (order, folders)
}

/// The later time first; an item with no time after every item with one.
fn newest_first(a: Option<i64>, b: Option<i64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// **Where an arrow key takes the keyboard** in the grid: `from` is a
/// position in display order, the first `folders` of `count` positions are
/// the shelf's tiles and the rest the cards, both laid `columns` across.
///
/// Left and right walk the whole sequence. Down from the shelf's last row
/// lands on the first row of cards in the same column, and up from the first
/// row of cards on the shelf's last row — the two grids read as one.
pub(super) fn step(from: usize, by: Step, folders: usize, count: usize, columns: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let last = count - 1;
    let from = from.min(last);
    let cards = count - folders;
    match by {
        Step::Next => (from + 1).min(last),
        Step::Previous => from.saturating_sub(1),
        Step::Down if from < folders => {
            if from / columns < (folders - 1) / columns {
                // A short last row may have no tile under this column: its
                // last tile then.
                (from + columns).min(folders - 1)
            } else if cards == 0 {
                from
            } else {
                folders + (from % columns).min(cards - 1)
            }
        }
        Step::Down => {
            let card = from - folders;
            if card / columns < (cards - 1) / columns {
                (from + columns).min(last)
            } else {
                from
            }
        }
        Step::Up if from < folders => from.checked_sub(columns).unwrap_or(from),
        Step::Up => {
            let card = from - folders;
            if card >= columns {
                from - columns
            } else if folders == 0 {
                from
            } else {
                let last_row = (folders - 1) / columns * columns;
                (last_row + card % columns).min(folders - 1)
            }
        }
    }
}

/// One arrow key's worth of movement.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Next,
    Previous,
    Down,
    Up,
}
