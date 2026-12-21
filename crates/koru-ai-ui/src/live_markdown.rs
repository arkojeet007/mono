// SPDX-License-Identifier: MPL-2.0

//! **A streaming answer drawn as Markdown while it arrives.**
//!
//! Each block of the answer — a paragraph, a heading, a list item, a quote,
//! a table, a fenced block — is rendered as Markdown once it is closed:
//! once what follows it means nothing still to come can change it
//! (`koru_ai_core::cut_markdown`, the cut a finished reply is stored by).
//! The open block at the end is rendered optimistically as Markdown
//! ([`tail_block`]), closing in-flight fences and inline emphasis/code spans
//! and hiding incomplete link/UUID tails so formatting appears immediately
//! without raw `**`, `` ` ``, or ` ``` ` markers flashing and snapping.
//!
//! This runs on every text delta, so it never starts over: the closed
//! blocks are kept, each under an id of its own that the layout cache
//! reuses its layout by, and a delta cuts only the text after the last of
//! them. The ids are this surface's, in memory; the finished reply is
//! drawn from its stored blocks, cut again from the whole text, exactly as
//! a reply that never streamed.

use std::borrow::Cow;

use koru_ai_core::{MessageBlockId, MessageId};
use koru_draw::text::TextEngine;

use crate::layout_cache::BlockLayout;

/// One running answer's closed blocks, kept between deltas.
pub(crate) struct LiveAnswer {
    /// The reply, and where its answer starts in its draft: the answer
    /// starts over when either moves.
    key: Option<(MessageId, usize)>,
    /// The answer's text through its last closed block.
    closed_text: String,
    closed: Vec<(MessageBlockId, String)>,
    /// The open block's id: the same while it grows.
    tail: MessageBlockId,
}

impl Default for LiveAnswer {
    fn default() -> Self {
        Self {
            key: None,
            closed_text: String::new(),
            closed: Vec::new(),
            tail: MessageBlockId::new(),
        }
    }
}

impl LiveAnswer {
    /// The blocks of `answer` — the text of `message`'s draft from byte
    /// `start` — the closed ones as Markdown and then, under
    /// [`Self::tail_id`], the open one as it stands.
    pub fn blocks(
        &mut self,
        message: MessageId,
        start: usize,
        answer: &str,
    ) -> Vec<(MessageBlockId, String)> {
        if self.key != Some((message, start)) || !answer.starts_with(self.closed_text.as_str()) {
            *self = Self {
                key: Some((message, start)),
                ..Self::default()
            };
        }
        let rest = &answer[self.closed_text.len()..];
        let mut cut_through = 0;
        for block in koru_ai_core::cut_markdown(rest) {
            if !block.closed {
                break;
            }
            self.closed.push((MessageBlockId::new(), block.markdown));
            cut_through = block.end;
        }
        self.closed_text.push_str(&rest[..cut_through]);
        let open = answer[self.closed_text.len()..].trim();
        let mut blocks = self.closed.clone();
        if !open.is_empty() {
            blocks.push((self.tail, open.to_owned()));
        }
        blocks
    }

    pub fn tail_id(&self) -> MessageBlockId {
        self.tail
    }
}

/// The open block, rendered optimistically as Markdown while it streams.
pub(crate) fn tail_block(
    engine: &mut TextEngine,
    id: MessageBlockId,
    text: &str,
    width: f32,
) -> BlockLayout {
    if is_incomplete_table(text) {
        return plain_block(engine, id, text, width);
    }
    let closed = close_open_markdown(text);
    let mut block = crate::render_chat_block_live(engine, id, &closed, width);
    // Keep the real unclosed tail markdown so layout_cache compares against
    // the exact input that produced this layout.
    block.markdown = text.to_owned();
    block
}

/// Plain-text fallback for incomplete structures (e.g. a table header before
/// its separator row arrives).
pub(crate) fn plain_block(
    engine: &mut TextEngine,
    id: MessageBlockId,
    text: &str,
    width: f32,
) -> BlockLayout {
    let shown = crate::file_citations::project(text, true);
    let layout = crate::chat_text_layout(engine, &shown, width);
    BlockLayout {
        id,
        markdown: text.to_owned(),
        working_folder: None,
        wrap_width: width,
        text: shown.into_owned(),
        layout,
        links: Vec::new(),
        table: None,
        image: None,
        diagram: None,
        quote: false,
        heading: false,
        code: false,
        rule: false,
    }
}

/// True when `text` starts like a pipe table but does not yet have a separator
/// row (`| --- |`), so rendering it as a table would jitter or fail.
fn is_incomplete_table(text: &str) -> bool {
    let trimmed = text.trim_start();
    if !trimmed.starts_with('|') {
        return false;
    }
    let mut lines = trimmed.lines();
    let _header = lines.next();
    let Some(second) = lines.next() else {
        return true;
    };
    !second.contains("---")
}

/// Optimistically close an open streaming Markdown tail so bold, italic,
/// inline code, headings, lists, and fenced code blocks style smoothly while
/// streaming instead of flashing raw markers.
pub(crate) fn close_open_markdown(text: &str) -> Cow<'_, str> {
    if text.is_empty() {
        return Cow::Borrowed(text);
    }

    // 1. Open fenced code block (` ``` ` or `~~~`).
    if let Some((fence_char, fence_len)) = opening_fence(text) {
        if let Some(nl) = text.find('\n') {
            // If an open mermaid fence is still streaming, suppress the
            // `mermaid` language tag so it renders steadily as a code block
            // until the closing fence promotes it to a diagram.
            let header = &text[..nl];
            let body = &text[nl..];
            let mut out = String::with_capacity(text.len() + fence_len + 2);
            let info = header.trim_start().trim_start_matches(fence_char).trim();
            if info == koru_editor::diagram::LANGUAGE {
                for _ in 0..fence_len {
                    out.push(fence_char);
                }
            } else {
                out.push_str(header);
            }
            out.push_str(body);
            if !out.ends_with('\n') {
                out.push('\n');
            }
            for _ in 0..fence_len {
                out.push(fence_char);
            }
            return Cow::Owned(out);
        }
        // Only the opening fence line (` ```rust `) has arrived so far: keep
        // it quiet until the first body newline arrives so we don't flash an
        // empty code box or raw backticks.
        return Cow::Borrowed("");
    }

    // 2. Strip incomplete trailing doc-link (`[[koru://...`) or image/link
    //    destination (`[label](https://...`) so raw URLs/UUIDs don't flash.
    let mut work = strip_incomplete_trailing_link(text);

    // 3. Scan inline delimiters (backticks, `**`, `~~`, `*`, `_`) outside code
    //    spans, trimming dangling trailing openers and closing open spans.
    let closed = close_inline_delimiters(&work);
    if closed != work {
        work = closed;
    }

    if work == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(work)
    }
}

/// If `text` begins with an unclosed code fence (` ``` ` or `~~~`), return its
/// fence character and run length.
fn opening_fence(text: &str) -> Option<(char, usize)> {
    let trimmed = text.trim_start_matches(' ');
    let first_line = trimmed.lines().next()?;
    let fence_char = first_line.chars().next()?;
    if fence_char != '`' && fence_char != '~' {
        return None;
    }
    let fence_len = first_line.chars().take_while(|&c| c == fence_char).count();
    if fence_len < 3 {
        return None;
    }
    // A single-line triple-backtick inline code span (e.g. ```foo```) is not
    // an open fenced block.
    let rest_of_first = &first_line[fence_len..];
    if fence_char == '`' && rest_of_first.contains('`') {
        return None;
    }
    // Check whether a matching closing fence line already exists.
    for line in trimmed.lines().skip(1) {
        let t = line.trim();
        if t.len() >= fence_len && t.chars().all(|c| c == fence_char) {
            return None;
        }
    }
    Some((fence_char, fence_len))
}

fn strip_incomplete_trailing_link(text: &str) -> String {
    // Incomplete Koru doc link `[[koru://...` (no closing `]]` yet).
    if let Some(open) = text.rfind("[[koru://")
        && !text[open..].contains("]]")
    {
        return text[..open].to_owned();
    }
    // Incomplete Markdown link `[label](url-in-progress` or image `![alt](...`
    // at the end of the tail.
    if let Some(mid) = text.rfind("](")
        && !text[mid + 2..].contains(')')
        && !text[mid + 2..].contains('\n')
        && let Some(open) = text[..mid].rfind('[')
        && !text[open + 1..mid].contains(['[', ']', '\n'])
    {
        let is_image = open > 0 && text.as_bytes()[open - 1] == b'!';
        let mut out = String::with_capacity(text.len());
        if is_image {
            out.push_str(&text[..open - 1]);
        } else {
            out.push_str(&text[..open]);
            out.push_str(&text[open + 1..mid]);
        }
        return out;
    }
    text.to_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delim {
    BoldStar,
    BoldUnder,
    Strike,
    ItalicStar,
    ItalicUnder,
}

impl Delim {
    fn as_str(self) -> &'static str {
        match self {
            Self::BoldStar => "**",
            Self::BoldUnder => "__",
            Self::Strike => "~~",
            Self::ItalicStar => "*",
            Self::ItalicUnder => "_",
        }
    }
}

fn close_inline_delimiters(text: &str) -> String {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut in_code: Option<(usize, usize)> = None; // (opener_start, backtick_count)
    let mut stack: Vec<(Delim, usize)> = Vec::new();
    let mut line_start = true;

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if b == b'\\' && in_code.is_none() {
            line_start = false;
            i = (i + 2).min(len);
            continue;
        }
        if b == b'`' {
            let start = i;
            while i < len && bytes[i] == b'`' {
                i += 1;
            }
            let count = i - start;
            if let Some((_, open_count)) = in_code {
                if count == open_count {
                    in_code = None;
                }
            } else {
                in_code = Some((start, count));
            }
            line_start = false;
            continue;
        }
        if in_code.is_some() {
            i += 1;
            continue;
        }
        if line_start && (b == b' ' || b == b'\t') {
            i += 1;
            continue;
        }
        // Skip unordered list bullet `* ` at line start.
        if line_start && b == b'*' && i + 1 < len && bytes[i + 1] == b' ' {
            line_start = false;
            i += 2;
            continue;
        }
        line_start = false;

        let delim = if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            Some((Delim::BoldStar, 2))
        } else if i + 1 < len && bytes[i] == b'_' && bytes[i + 1] == b'_' {
            Some((Delim::BoldUnder, 2))
        } else if i + 1 < len && bytes[i] == b'~' && bytes[i + 1] == b'~' {
            Some((Delim::Strike, 2))
        } else if bytes[i] == b'*' {
            Some((Delim::ItalicStar, 1))
        } else if bytes[i] == b'_' {
            // Only treat single `_` as emphasis when not surrounded by
            // word characters on both sides (preserves `snake_case_name`).
            let prev_word = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            let next_word = i + 1 < len && bytes[i + 1].is_ascii_alphanumeric();
            if prev_word && next_word {
                None
            } else {
                Some((Delim::ItalicUnder, 1))
            }
        } else {
            None
        };

        if let Some((kind, width)) = delim {
            if let Some(pos) = stack.iter().rposition(|(d, _)| *d == kind) {
                stack.truncate(pos);
            } else {
                stack.push((kind, i));
            }
            i += width;
        } else {
            i += 1;
        }
    }

    let mut out = text.to_owned();

    // Handle an unclosed inline code span.
    if let Some((open_start, count)) = in_code {
        let after = open_start + count;
        if out[after..].trim().is_empty() {
            // Dangling opener right at the end (e.g. "Run `"): strip it so a
            // stray backtick doesn't flash.
            out.truncate(open_start);
        } else {
            for _ in 0..count {
                out.push('`');
            }
        }
    }

    // Close open inline emphasis spans in LIFO order, stripping any dangling
    // opener right at the end with no content after it yet.
    while let Some((delim, open_start)) = stack.pop() {
        let marker = delim.as_str();
        let after = open_start + marker.len();
        if after <= out.len() && out[after..].trim().is_empty() {
            out.truncate(open_start);
        } else {
            out.push_str(marker);
        }
    }

    out
}

#[cfg(test)]
mod tests;
