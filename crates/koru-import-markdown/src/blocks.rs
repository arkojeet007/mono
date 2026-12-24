// SPDX-License-Identifier: MPL-2.0

//! **Where each block of a Markdown file sits**, in bytes.
//!
//! A surface that edits a file as a document and writes it back wants to
//! leave the blocks nobody touched exactly as they were typed, so it needs to
//! know where they are in the text. This is the same parser, with the same
//! options, that [`crate::parse`] reads blocks with, asked a different
//! question: not what a block means, but which bytes it is.

use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser};

/// The top-level blocks of `text`, in order, as byte ranges.
///
/// YAML frontmatter is one block, as the importer reads it. A list or a
/// quotation is one block with everything inside it. Each range starts at
/// the beginning of its first line — indentation included — and ends at the
/// end of its last, without the line break. What lies between two ranges is
/// whitespace, or Markdown the parser reads as no block at all: a link
/// reference definition.
pub fn top_level_blocks(text: &str) -> Vec<Range<usize>> {
    let (frontmatter, body) = super::split_frontmatter(text);
    // `body` is a slice of `text`; where it starts is how far the parser's
    // offsets are from the file's.
    let offset = body.as_ptr() as usize - text.as_ptr() as usize;
    let mut ranges = Vec::new();
    if frontmatter.is_some() {
        let start = text.len() - text.trim_start_matches('\u{feff}').len();
        ranges.push(start..line_end(text, offset));
    }
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_TABLES);
    let mut depth = 0usize;
    let mut start = 0usize;
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        let range = range.start + offset..range.end + offset;
        match event {
            Event::Start(_) => {
                if depth == 0 {
                    start = range.start;
                }
                depth += 1;
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    push(text, &mut ranges, start..range.end);
                }
            }
            // A rule, and anything else the parser leaves at the top level
            // without a container around it.
            _ if depth == 0 => push(text, &mut ranges, range),
            _ => {}
        }
    }
    ranges
}

/// Add one block, widened to whole lines and kept in order: a block that
/// begins inside the previous one (it cannot, but a range is cheap to check)
/// joins it rather than overlapping it.
fn push(text: &str, ranges: &mut Vec<Range<usize>>, range: Range<usize>) {
    let start = line_start(text, range.start);
    let end = trim_break(text, range.end.min(text.len())).max(start);
    match ranges.last_mut() {
        Some(last) if start < last.end => last.end = last.end.max(end),
        _ if start < end => ranges.push(start..end),
        _ => {}
    }
}

/// `at`, moved back over the spaces and tabs that begin its line.
fn line_start(text: &str, at: usize) -> usize {
    let before = &text[..at];
    let indent = before.len() - before.trim_end_matches([' ', '\t']).len();
    let candidate = at - indent;
    if candidate == 0 || text.as_bytes()[candidate - 1] == b'\n' {
        candidate
    } else {
        at
    }
}

/// `end`, moved back over the line breaks it closes with.
fn trim_break(text: &str, end: usize) -> usize {
    text[..end].trim_end_matches(['\r', '\n']).len()
}

/// The end of the line before `at`: where frontmatter's closing `---` stops.
fn line_end(text: &str, at: usize) -> usize {
    trim_break(text, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(text: &str) -> Vec<&str> {
        top_level_blocks(text)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn each_top_level_block_is_its_own_lines() {
        let text = "# Title\n\nA paragraph\nover two lines.\n\n- one\n- two\n\n> quoted\n\n---\n\n```rust\nfn x() {}\n```\n";
        assert_eq!(
            blocks(text),
            [
                "# Title",
                "A paragraph\nover two lines.",
                "- one\n- two",
                "> quoted",
                "---",
                "```rust\nfn x() {}\n```",
            ]
        );
    }

    #[test]
    fn frontmatter_is_one_block_and_indentation_belongs_to_its_block() {
        let text = "---\ntitle: x\n---\n\n    indented code\n\n  - indented list\n";
        assert_eq!(
            blocks(text),
            [
                "---\ntitle: x\n---",
                "    indented code",
                "  - indented list"
            ]
        );
    }

    #[test]
    fn a_reference_definition_is_between_blocks_not_in_one() {
        let text = "See [it][1].\n\n[1]: https://example.test\n\nAfter.\r\n";
        assert_eq!(blocks(text), ["See [it][1].", "After."]);
    }

    #[test]
    fn a_table_is_one_block() {
        let text = "| a | b |\n| - | - |\n| 1 | 2 |\n";
        assert_eq!(blocks(text), ["| a | b |\n| - | - |\n| 1 | 2 |"]);
    }
}
