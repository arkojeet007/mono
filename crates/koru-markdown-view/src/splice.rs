// SPDX-License-Identifier: MPL-2.0

//! **A save that rewrites only what was edited.**
//!
//! Saving a Markdown file through the exporter writes the whole file in
//! Koru's spelling: `*` bullets become `-`, a setext heading becomes `#`, a
//! wrapped paragraph is joined — lines nobody touched change, and a diff of
//! the file shows edits that were never made. A file on disk is somebody's
//! file, so a save here keeps **every block that was not edited byte for
//! byte**, and writes the exporter's Markdown only for the blocks that were.
//!
//! It needs nothing from the editor, only two texts: the file as it was
//! read, and the edited document's export.
//!
//! ```text
//!   original ──split──▶ source blocks ──┐ align by each block's own export
//!   export(import(original)) ──split────┘        │
//!                                                ▼
//!   export(edited) ──split──▶ edited blocks ◀── diff ──▶ kept: source bytes
//!                                                        new:  edited text
//! ```
//!
//! **Two alignments.** The first finds which exported block each source
//! block became: a block is exported alone and compared. A block whose
//! export depends on the rest of the file — a reference-style link, whose
//! definition is elsewhere — does not compare, and is grouped with its
//! neighbours between two blocks that did. The second is an ordinary diff
//! between the unedited export and the edited one. A group whose exported
//! blocks all survive the diff, in order, is written as its source bytes.
//!
//! **What is never dropped**: source the page never showed — a link
//! reference definition, a block the importer made nothing of. Nobody could
//! have deleted it, so it stays.

use std::ops::Range;

use koru_import_markdown::top_level_blocks;

use crate::MarkdownDocument;

/// `original` with the edits that turned its document's export into
/// `edited` — and every block those edits did not reach as it was.
///
/// `edited` is the exporter's Markdown for the edited document
/// ([`MarkdownDocument::of_document`]). Line breaks in what is written
/// follow `original`'s. Proportional to the file, and more: each source
/// block is imported once on its own. Call it off the window thread.
pub fn splice(original: &str, edited: &str) -> String {
    let unedited = match MarkdownDocument::of(original) {
        Ok(document) => document.markdown().to_owned(),
        // A file Koru could not read as a document was never shown as one.
        Err(_) => return original.to_owned(),
    };
    if unedited == edited {
        return original.to_owned();
    }
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let source = Units::of(original, true);
    if source.ranges.is_empty() {
        return with_newline(edited, newline);
    }
    let before = Units::of(&unedited, false);
    let after = Units::of(edited, false);

    // Which exported block each source block became, where it can be told.
    let keys: Vec<Option<String>> = (0..source.ranges.len())
        .map(|i| {
            if source.verbatim[i] {
                return None;
            }
            let document = MarkdownDocument::of(source.text(i)).ok()?;
            let export = document.markdown().trim_end_matches('\n');
            (!export.is_empty()).then(|| export.to_owned())
        })
        .collect();
    let groups = groups(&keys, &before.texts());

    // What survived the edit.
    let kept = diff(&before.texts(), &after.texts());
    let mut survivor = vec![false; after.ranges.len()];
    for &j in kept.iter().flatten() {
        survivor[j] = true;
    }

    let mut pieces = Vec::new();
    let mut emitted_after = 0usize;
    for group in &groups {
        // Inserted blocks that sit before this group's first exported one.
        if let Some(first) = group.exported.clone().next()
            && let Some(position) = (first..before.ranges.len()).find_map(|k| kept[k])
        {
            while emitted_after < position {
                if !survivor[emitted_after] {
                    pieces.push(Piece::Edited(emitted_after));
                }
                emitted_after += 1;
            }
        }
        let intact = !group.exported.is_empty()
            && group.exported.clone().all(|k| kept[k].is_some())
            && group
                .exported
                .clone()
                .zip(group.exported.clone().skip(1))
                .all(|(k, next)| kept[k].map(|j| j + 1) == kept[next]);
        if group.exported.is_empty() || intact {
            pieces.extend(group.source.clone().map(Piece::Source));
            if let Some(last) = group.exported.clone().last().and_then(|k| kept[k]) {
                emitted_after = emitted_after.max(last + 1);
            }
            continue;
        }
        // Rewritten: what survived, then what was added between it, in the
        // edited order; and whatever the page could not show, kept.
        for k in group.exported.clone() {
            if let Some(j) = kept[k] {
                while emitted_after < j {
                    if !survivor[emitted_after] {
                        pieces.push(Piece::Edited(emitted_after));
                    }
                    emitted_after += 1;
                }
                pieces.push(Piece::Edited(j));
                emitted_after = j + 1;
            }
        }
        pieces.extend(
            group
                .source
                .clone()
                .filter(|&i| source.verbatim[i])
                .map(Piece::Source),
        );
    }
    while emitted_after < after.ranges.len() {
        if !survivor[emitted_after] {
            pieces.push(Piece::Edited(emitted_after));
        }
        emitted_after += 1;
    }

    let mut out = String::with_capacity(original.len() + edited.len() / 4);
    out.push_str(&original[..source.ranges[0].start]);
    let mut previous: Option<Piece> = None;
    for piece in pieces {
        match (previous, piece) {
            (None, _) => {}
            (Some(Piece::Source(i)), Piece::Source(next)) if next == i + 1 => {
                out.push_str(&original[source.ranges[i].end..source.ranges[next].start]);
            }
            (Some(Piece::Edited(j)), Piece::Edited(next)) if next == j + 1 => {
                out.push_str(&with_newline(
                    &edited[after.ranges[j].end..after.ranges[next].start],
                    newline,
                ));
            }
            // Where an edit meets an untouched block, the spacing the file
            // had there — when it is a blank line or more, so that a new
            // paragraph is never run into its neighbour.
            (Some(before), next) => {
                let gap = match (before, next) {
                    (Piece::Source(i), _) => source.gap_after(i),
                    (_, Piece::Source(i)) => source.gap_before(i),
                    _ => None,
                };
                match gap.filter(|gap| gap.matches('\n').count() >= 2) {
                    Some(gap) => out.push_str(gap),
                    None => {
                        out.push_str(newline);
                        out.push_str(newline);
                    }
                }
            }
        }
        match piece {
            Piece::Source(i) => out.push_str(source.text(i)),
            Piece::Edited(j) => out.push_str(&with_newline(after.text(j), newline)),
        }
        previous = Some(piece);
    }
    let last = source.ranges.last().expect("not empty").end;
    out.push_str(&original[last..]);
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Piece {
    /// A source block, by index, as its bytes.
    Source(usize),
    /// An edited block, by index, as the exporter wrote it.
    Edited(usize),
}

/// A text's blocks.
struct Units<'a> {
    text: &'a str,
    ranges: Vec<Range<usize>>,
    /// Source between blocks that is not whitespace — a link reference
    /// definition — held as a block of its own, so it is never lost.
    verbatim: Vec<bool>,
}

impl<'a> Units<'a> {
    fn of(text: &'a str, keep_between: bool) -> Self {
        let blocks = top_level_blocks(text);
        let mut ranges = Vec::with_capacity(blocks.len());
        let mut verbatim = Vec::with_capacity(blocks.len());
        let mut at = 0usize;
        for block in blocks
            .into_iter()
            .chain(std::iter::once(text.len()..text.len()))
        {
            if keep_between {
                let between = &text[at..block.start];
                let trimmed = between.trim();
                if !trimmed.is_empty() && trimmed != "\u{feff}" {
                    let lead = between.len() - between.trim_start().len();
                    let tail = between.trim_end().len();
                    ranges.push(at + lead..at + tail);
                    verbatim.push(true);
                }
            }
            if !block.is_empty() {
                at = block.end;
                ranges.push(block);
                verbatim.push(false);
            }
        }
        Self {
            text,
            ranges,
            verbatim,
        }
    }

    fn text(&self, i: usize) -> &'a str {
        &self.text[self.ranges[i].clone()]
    }

    /// The whitespace between block `i` and the next, if there is a next.
    fn gap_after(&self, i: usize) -> Option<&'a str> {
        let next = self.ranges.get(i + 1)?;
        Some(&self.text[self.ranges[i].end..next.start])
    }

    /// The whitespace between block `i` and the one before, if any.
    fn gap_before(&self, i: usize) -> Option<&'a str> {
        let previous = self.ranges.get(i.checked_sub(1)?)?;
        Some(&self.text[previous.end..self.ranges[i].start])
    }

    fn texts(&self) -> Vec<&'a str> {
        (0..self.ranges.len()).map(|i| self.text(i)).collect()
    }
}

/// Source blocks and the exported blocks they became.
#[derive(Debug, PartialEq, Eq)]
struct Group {
    source: Range<usize>,
    exported: Range<usize>,
}

/// Pair source blocks with exported ones: one to one where a block's own
/// export is the exported block, and between two such pairs, the rest of
/// each side as one group.
fn groups(keys: &[Option<String>], exported: &[&str]) -> Vec<Group> {
    let pairs = lcs(keys.len(), exported.len(), |i, k| {
        keys[i].as_deref() == Some(exported[k])
    });
    let mut groups = Vec::new();
    let (mut i, mut k) = (0usize, 0usize);
    for (pi, pk) in pairs
        .into_iter()
        .chain(std::iter::once((keys.len(), exported.len())))
    {
        if i < pi || k < pk {
            groups.push(Group {
                source: i..pi,
                exported: k..pk,
            });
        }
        if pi < keys.len() {
            groups.push(Group {
                source: pi..pi + 1,
                exported: pk..pk + 1,
            });
        }
        (i, k) = (pi + 1, pk + 1);
    }
    groups
}

/// For each block of `before`, the block of `after` it survives as.
fn diff(before: &[&str], after: &[&str]) -> Vec<Option<usize>> {
    let mut kept = vec![None; before.len()];
    for (k, j) in lcs(before.len(), after.len(), |k, j| before[k] == after[j]) {
        kept[k] = Some(j);
    }
    kept
}

/// The longest common subsequence of two sequences, as index pairs in order.
fn lcs(n: usize, m: usize, same: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    // Common leading and trailing runs are matched without the table, which
    // is what keeps a one-block edit of a long file cheap.
    let mut head = 0;
    while head < n.min(m) && same(head, head) {
        head += 1;
    }
    let mut tail = 0;
    while tail < (n - head).min(m - head) && same(n - 1 - tail, m - 1 - tail) {
        tail += 1;
    }
    let (rows, cols) = (n - head - tail, m - head - tail);
    let mut table = vec![0u32; (rows + 1) * (cols + 1)];
    let at = |r: usize, c: usize| r * (cols + 1) + c;
    for r in (0..rows).rev() {
        for c in (0..cols).rev() {
            table[at(r, c)] = if same(head + r, head + c) {
                table[at(r + 1, c + 1)] + 1
            } else {
                table[at(r + 1, c)].max(table[at(r, c + 1)])
            };
        }
    }
    let mut pairs: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    let (mut r, mut c) = (0, 0);
    while r < rows && c < cols {
        if same(head + r, head + c) {
            pairs.push((head + r, head + c));
            r += 1;
            c += 1;
        } else if table[at(r + 1, c)] >= table[at(r, c + 1)] {
            r += 1;
        } else {
            c += 1;
        }
    }
    pairs.extend((0..tail).map(|t| (n - tail + t, m - tail + t)));
    pairs
}

fn with_newline(text: &str, newline: &str) -> String {
    if newline == "\n" {
        text.to_owned()
    } else {
        text.replace("\r\n", "\n").replace('\n', newline)
    }
}

#[cfg(test)]
#[path = "tests/splice.rs"]
mod tests;
