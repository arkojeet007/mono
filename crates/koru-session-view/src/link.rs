// SPDX-License-Identifier: MPL-2.0

//! Terminal link detection and validation.
//!
//! Resolves both explicit OSC 8 hyperlinks carried on [`TerminalRow::hyperlinks`]
//! and plain-text URLs (`http://`, `https://`, `koru://`), including links that
//! wrap across consecutive rows with `wrapped_to_next`.
//!
//! Untrusted PTY output is validated against a strict scheme allow-list so
//! hostile output can never present `file:`, `javascript:`, or arbitrary OS
//! protocol handlers as clickable links.

use koru_session_protocol::{CellWidth, RowIndex, TerminalHyperlink, TerminalRow};

use crate::CellPoint;

/// Maximum rows walked in each direction when reconstructing a wrapped link.
const MAX_LINK_WRAP_ROWS: u64 = 16;

/// Maximum URL length accepted from plain text or OSC 8 hyperlinks.
const MAX_URL_BYTES: usize = 4_096;

/// Maximum length of a `koru://` link, matching `koru-link`.
const MAX_KORU_URL_BYTES: usize = 512;

/// Characters forbidden in any `koru://` URL, matching `koru-link`.
const FORBIDDEN_KORU_CHARS: &[char] = &['"', '<', '>', '|', '&', '^', '\\', '\''];

/// One contiguous column span of a terminal link on a single row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLinkSpan {
    pub row: RowIndex,
    pub first_column: u16,
    pub columns: u16,
}

impl TerminalLinkSpan {
    pub fn contains_column(&self, column: u16) -> bool {
        column >= self.first_column && column < self.first_column.saturating_add(self.columns)
    }
}

/// A resolved clickable link in a terminal grid, spanning one or more rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLink {
    pub url: String,
    pub spans: Vec<TerminalLinkSpan>,
    /// `true` when sourced from an explicit OSC 8 hyperlink; `false` when
    /// detected from plain terminal text.
    pub explicit: bool,
}

impl TerminalLink {
    pub fn contains(&self, point: CellPoint) -> bool {
        self.spans
            .iter()
            .any(|span| span.row == point.row && span.contains_column(point.column.0))
    }

    pub fn span_for_row(&self, row: RowIndex) -> Option<&TerminalLinkSpan> {
        self.spans.iter().find(|span| span.row == row)
    }
}

/// Resolve the clickable link under `point`, if any.
///
/// Explicit OSC 8 hyperlinks take precedence over plain-text URL scanning on
/// the same cell: an explicit OSC 8 span whose URI is not allow-listed is
/// refused rather than falling back to plain text underneath it.
pub(crate) fn link_at<'a>(
    point: CellPoint,
    columns: u16,
    mut row_at: impl FnMut(RowIndex) -> Option<&'a TerminalRow>,
) -> Option<TerminalLink> {
    let row = row_at(point.row)?;
    let column = normalize_column(row, point.column.0);

    if let Some(hyperlink) = row_hyperlink_at(row, column) {
        if !is_supported_link_url(&hyperlink.uri) {
            return None;
        }
        return Some(expand_osc8_link(point.row, hyperlink, columns, row_at));
    }

    plain_link_at(
        CellPoint {
            row: point.row,
            column: koru_session_protocol::ColumnIndex(column),
        },
        row_at,
    )
}

/// Whether `url` is a supported, safe terminal link target (`http://`,
/// `https://`, or an openable `koru://` reference).
pub fn is_supported_link_url(url: &str) -> bool {
    if url.is_empty()
        || url.len() > MAX_URL_BYTES
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    if let Some(rest) = strip_scheme_ignore_case(url, "https://")
        .or_else(|| strip_scheme_ignore_case(url, "http://"))
    {
        return valid_http_rest(rest);
    }
    if strip_scheme_ignore_case(url, "koru://").is_some() {
        return valid_openable_koru_url(url);
    }
    false
}

fn normalize_column(row: &TerminalRow, column: u16) -> u16 {
    let continuation = row
        .cells
        .iter()
        .find(|cell| cell.column.0 == column)
        .is_some_and(|cell| cell.width == CellWidth::Zero);
    if continuation {
        column.saturating_sub(1)
    } else {
        column
    }
}

fn row_hyperlink_at(row: &TerminalRow, column: u16) -> Option<&TerminalHyperlink> {
    row.hyperlinks.iter().find(|link| {
        column >= link.first_column.0 && column < link.first_column.0.saturating_add(link.columns)
    })
}

fn expand_osc8_link<'a>(
    origin_row: RowIndex,
    origin: &'a TerminalHyperlink,
    columns: u16,
    mut row_at: impl FnMut(RowIndex) -> Option<&'a TerminalRow>,
) -> TerminalLink {
    let mut spans = Vec::new();

    if let Some(id) = origin.id.as_deref() {
        // An explicit OSC 8 id binds spans across adjacent rows even across
        // hard wraps or multi-column layouts.
        let mut first = origin_row.0;
        for step in 1..=MAX_LINK_WRAP_ROWS {
            let Some(prev_index) = origin_row.0.checked_sub(step) else {
                break;
            };
            let Some(prev) = row_at(RowIndex(prev_index)) else {
                break;
            };
            if row_has_matching_id(prev, &origin.uri, id) {
                first = prev_index;
            } else {
                break;
            }
        }
        let mut last = origin_row.0;
        for step in 1..=MAX_LINK_WRAP_ROWS {
            let Some(next_index) = origin_row.0.checked_add(step) else {
                break;
            };
            let Some(next) = row_at(RowIndex(next_index)) else {
                break;
            };
            if row_has_matching_id(next, &origin.uri, id) {
                last = next_index;
            } else {
                break;
            }
        }
        for index in first..=last {
            if let Some(row) = row_at(RowIndex(index)) {
                for link in &row.hyperlinks {
                    if link.uri == origin.uri && link.id.as_deref() == Some(id) {
                        spans.push(TerminalLinkSpan {
                            row: row.index,
                            first_column: link.first_column.0,
                            columns: link.columns,
                        });
                    }
                }
            }
        }
    } else {
        // Without an explicit id, join contiguous spans across `wrapped_to_next`
        // boundaries sharing the exact same URI.
        let mut before = Vec::new();
        let mut cur_row_index = origin_row.0;
        let mut cur_starts_at_zero = origin.first_column.0 == 0;
        for _ in 0..MAX_LINK_WRAP_ROWS {
            if !cur_starts_at_zero {
                break;
            }
            let Some(prev_index) = cur_row_index.checked_sub(1) else {
                break;
            };
            let Some(prev) = row_at(RowIndex(prev_index)) else {
                break;
            };
            if !prev.wrapped_to_next {
                break;
            }
            let Some(prev_link) = prev.hyperlinks.iter().rev().find(|link| {
                link.uri == origin.uri && link.id.is_none() && touches_wrap_end(prev, link, columns)
            }) else {
                break;
            };
            before.push(TerminalLinkSpan {
                row: prev.index,
                first_column: prev_link.first_column.0,
                columns: prev_link.columns,
            });
            cur_row_index = prev_index;
            cur_starts_at_zero = prev_link.first_column.0 == 0;
        }
        before.reverse();
        spans.extend(before);
        spans.push(TerminalLinkSpan {
            row: origin_row,
            first_column: origin.first_column.0,
            columns: origin.columns,
        });

        let mut cur_row = row_at(origin_row);
        let mut cur_link = origin;
        for _ in 0..MAX_LINK_WRAP_ROWS {
            let Some(row) = cur_row else {
                break;
            };
            if !row.wrapped_to_next || !touches_wrap_end(row, cur_link, columns) {
                break;
            }
            let Some(next_index) = row.index.0.checked_add(1) else {
                break;
            };
            let Some(next) = row_at(RowIndex(next_index)) else {
                break;
            };
            let Some(next_link) = next.hyperlinks.iter().find(|link| {
                link.uri == origin.uri && link.id.is_none() && link.first_column.0 == 0
            }) else {
                break;
            };
            spans.push(TerminalLinkSpan {
                row: next.index,
                first_column: next_link.first_column.0,
                columns: next_link.columns,
            });
            cur_row = Some(next);
            cur_link = next_link;
        }
    }

    TerminalLink {
        url: origin.uri.clone(),
        spans,
        explicit: true,
    }
}

fn row_has_matching_id(row: &TerminalRow, uri: &str, id: &str) -> bool {
    row.hyperlinks
        .iter()
        .any(|link| link.uri == uri && link.id.as_deref() == Some(id))
}

fn touches_wrap_end(row: &TerminalRow, link: &TerminalHyperlink, grid_columns: u16) -> bool {
    let link_end = link.first_column.0.saturating_add(link.columns);
    if link_end >= grid_columns {
        return true;
    }
    row.cells.last().is_some_and(|last| {
        link_end
            >= last
                .column
                .0
                .saturating_add(u16::from(last.width.columns()))
    })
}

#[derive(Clone, Copy)]
struct CellEntry {
    row: RowIndex,
    column: u16,
    width: u16,
    byte_start: usize,
    byte_end: usize,
}

fn plain_link_at<'a>(
    point: CellPoint,
    mut row_at: impl FnMut(RowIndex) -> Option<&'a TerminalRow>,
) -> Option<TerminalLink> {
    let mut rows = Vec::new();
    let mut first = point.row.0;
    for _ in 0..MAX_LINK_WRAP_ROWS {
        let Some(prev_index) = first.checked_sub(1) else {
            break;
        };
        let Some(prev) = row_at(RowIndex(prev_index)) else {
            break;
        };
        if !prev.wrapped_to_next {
            break;
        }
        first = prev_index;
    }

    let mut cur = first;
    while let Some(row) = row_at(RowIndex(cur)) {
        let wrapped = row.wrapped_to_next;
        rows.push(row);
        if !wrapped || cur >= point.row.0.saturating_add(MAX_LINK_WRAP_ROWS) {
            break;
        }
        let Some(next) = cur.checked_add(1) else {
            break;
        };
        cur = next;
    }

    let mut line = String::new();
    let mut entries: Vec<CellEntry> = Vec::new();
    let mut target_range: Option<std::ops::Range<usize>> = None;

    for row in rows {
        let mut expected_col: u16 = 0;
        for cell in &row.cells {
            if cell.width == CellWidth::Zero {
                continue;
            }
            if cell.column.0 > expected_col {
                for _ in expected_col..cell.column.0 {
                    line.push(' ');
                }
            }
            let width = u16::from(cell.width.columns());
            let byte_start = line.len();
            if cell.text.is_empty() {
                line.push(' ');
            } else {
                line.push_str(&cell.text);
            }
            let byte_end = line.len();
            if row.index == point.row && cell.column.0 == point.column.0 {
                target_range = Some(byte_start..byte_end);
            }
            entries.push(CellEntry {
                row: row.index,
                column: cell.column.0,
                width,
                byte_start,
                byte_end,
            });
            expected_col = cell.column.0.saturating_add(width);
        }
    }

    let target = target_range?;
    let (url_start, url_end) = find_plain_url_covering(&line, target)?;
    let url = line[url_start..url_end].to_owned();
    let spans = spans_for_byte_range(&entries, url_start, url_end);
    if spans.is_empty() {
        return None;
    }
    Some(TerminalLink {
        url,
        spans,
        explicit: false,
    })
}

fn find_plain_url_covering(line: &str, target: std::ops::Range<usize>) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut offset = 0;
    while offset < bytes.len() {
        let Some(scheme_len) = scheme_prefix_len_at(line, offset) else {
            let ch = line[offset..].chars().next()?;
            offset += ch.len_utf8();
            continue;
        };

        // Do not start a URL in the middle of an ASCII identifier such as
        // `foohttps://example.com`.
        if offset > 0
            && let Some(prev) = line[..offset].chars().next_back()
            && prev.is_ascii_alphanumeric()
        {
            offset += scheme_len;
            continue;
        }

        let mut end = offset + scheme_len;
        while end < bytes.len() {
            let Some(ch) = line[end..].chars().next() else {
                break;
            };
            if is_url_stop(ch) {
                break;
            }
            end += ch.len_utf8();
        }

        let trimmed_end = trim_trailing_punctuation(&line[offset..end]) + offset;
        if trimmed_end > offset + scheme_len
            && target.start >= offset
            && target.end <= trimmed_end
            && is_supported_link_url(&line[offset..trimmed_end])
        {
            return Some((offset, trimmed_end));
        }

        offset = end.max(offset + scheme_len);
    }
    None
}

fn scheme_prefix_len_at(line: &str, offset: usize) -> Option<usize> {
    let tail = line.get(offset..)?;
    for prefix in ["https://", "http://", "koru://"] {
        if let Some(head) = tail.get(..prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            return Some(prefix.len());
        }
    }
    None
}

fn is_url_stop(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(
            ch,
            '<' | '>'
                | '"'
                | '`'
                | '{'
                | '}'
                | '|'
                | '\\'
                | '^'
                | '\u{2500}'..='\u{259f}'
                | '\u{2018}'..='\u{201f}'
                | '\u{3000}'..='\u{303f}'
                | '\u{ff08}'
                | '\u{ff09}'
        )
}

fn trim_trailing_punctuation(candidate: &str) -> usize {
    let mut end = candidate.len();
    while end > 0 {
        let Some(ch) = candidate[..end].chars().next_back() else {
            break;
        };
        let strip = match ch {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' => true,
            ')' => unmatched_closing(&candidate[..end], '(', ')'),
            ']' => unmatched_closing(&candidate[..end], '[', ']'),
            _ => false,
        };
        if strip {
            end -= ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn unmatched_closing(text: &str, open: char, close: char) -> bool {
    let opens = text.chars().filter(|&c| c == open).count();
    let closes = text.chars().filter(|&c| c == close).count();
    closes > opens
}

fn spans_for_byte_range(entries: &[CellEntry], start: usize, end: usize) -> Vec<TerminalLinkSpan> {
    let mut spans: Vec<TerminalLinkSpan> = Vec::new();
    for entry in entries {
        if entry.byte_end <= start || entry.byte_start >= end {
            continue;
        }
        if let Some(last) = spans.last_mut()
            && last.row == entry.row
            && last.first_column.saturating_add(last.columns) == entry.column
        {
            last.columns = last.columns.saturating_add(entry.width);
        } else {
            spans.push(TerminalLinkSpan {
                row: entry.row,
                first_column: entry.column,
                columns: entry.width,
            });
        }
    }
    spans
}

fn strip_scheme_ignore_case<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let head = url.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme)
        .then(|| &url[scheme.len()..])
}

fn valid_http_rest(rest: &str) -> bool {
    if rest.is_empty() {
        return false;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return false;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host_port.is_empty() {
        return false;
    }
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return false;
        };
        if ipv6.is_empty()
            || !ipv6
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        {
            return false;
        }
        if let Some(port) = tail.strip_prefix(':') {
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
        } else if !tail.is_empty() {
            return false;
        }
        return true;
    } else if let Some((h, port)) = host_port.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        h
    } else {
        host_port
    };

    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    let mut has_alnum = false;
    for ch in host.chars() {
        if ch.is_alphanumeric() {
            has_alnum = true;
        } else if !matches!(ch, '-' | '.') {
            return false;
        }
    }
    has_alnum
}

fn valid_openable_koru_url(url: &str) -> bool {
    if url.len() > MAX_KORU_URL_BYTES || url.contains(FORBIDDEN_KORU_CHARS) {
        return false;
    }
    let Some(rest) = strip_scheme_ignore_case(url, "koru://") else {
        return false;
    };
    if rest.contains('%') && !rest.starts_with("bot/") {
        return false;
    }
    let (path, fragment) = match rest.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (rest, None),
    };
    let mut segments = path.split('/');
    let Some(first) = segments.next() else {
        return false;
    };
    let second = segments.next();
    if segments.next().is_some() {
        return false;
    }
    match (first, second) {
        ("doc" | "chat", Some(id)) => is_uuid(id) && fragment.is_none_or(is_uuid),
        ("bot", Some(id)) => is_uuid(id) && fragment.is_none_or(valid_encoded_fragment),
        (node, None) if fragment.is_none() => is_uuid(node),
        _ => false,
    }
}

fn is_uuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(i, &b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    })
}

fn valid_encoded_fragment(fragment: &str) -> bool {
    let bytes = fragment.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len()
                    || !bytes[i + 1].is_ascii_hexdigit()
                    || !bytes[i + 2].is_ascii_hexdigit()
                {
                    return false;
                }
                i += 3;
            }
            b if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') => {
                i += 1;
            }
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use koru_session_protocol::{CellStyle, ColumnIndex, TerminalCell};

    use super::*;

    fn plain_row(index: u64, text: &str, wrapped_to_next: bool) -> TerminalRow {
        let cells = text
            .chars()
            .enumerate()
            .map(|(col, ch)| TerminalCell {
                column: ColumnIndex(col as u16),
                text: ch.to_string(),
                width: CellWidth::One,
                style: CellStyle::default(),
            })
            .collect();
        TerminalRow {
            index: RowIndex(index),
            cells,
            wrapped_to_next,
            hyperlinks: Vec::new(),
        }
    }

    #[test]
    fn detects_url_in_ci_status_line_and_strips_surrounding_punctuation() {
        let rows = [plain_row(
            0,
            "Watching CI run 50962780850 https://github.com/koruworks/mono/actions/runs/50962780850 on main.",
            false,
        )];
        let link = link_at(
            CellPoint {
                row: RowIndex(0),
                column: ColumnIndex(35),
            },
            100,
            |r| rows.iter().find(|row| row.index == r),
        )
        .expect("url detected");
        assert_eq!(
            link.url,
            "https://github.com/koruworks/mono/actions/runs/50962780850"
        );
        assert!(!link.explicit);
        assert_eq!(
            link.spans,
            vec![TerminalLinkSpan {
                row: RowIndex(0),
                first_column: 28,
                columns: 58,
            }]
        );
        // Space before and text after are not links.
        assert!(
            link_at(
                CellPoint {
                    row: RowIndex(0),
                    column: ColumnIndex(27),
                },
                100,
                |r| rows.iter().find(|row| row.index == r),
            )
            .is_none()
        );
        assert!(
            link_at(
                CellPoint {
                    row: RowIndex(0),
                    column: ColumnIndex(86),
                },
                100,
                |r| rows.iter().find(|row| row.index == r),
            )
            .is_none()
        );
    }

    #[test]
    fn preserves_balanced_parentheses_and_strips_outer_punctuation() {
        let rows = [
            plain_row(
                0,
                "(see https://en.wikipedia.org/wiki/Rust_(programming_language)).",
                false,
            ),
            plain_row(1, "[docs](https://example.com/a?x=1&y=2#top),", false),
            plain_row(2, "│ http://localhost:8080/health │", false),
        ];
        let lookup = |r: RowIndex| rows.iter().find(|row| row.index == r);

        let wiki = link_at(
            CellPoint {
                row: RowIndex(0),
                column: ColumnIndex(10),
            },
            80,
            lookup,
        )
        .unwrap();
        assert_eq!(
            wiki.url,
            "https://en.wikipedia.org/wiki/Rust_(programming_language)"
        );

        let md = link_at(
            CellPoint {
                row: RowIndex(1),
                column: ColumnIndex(12),
            },
            80,
            lookup,
        )
        .unwrap();
        assert_eq!(md.url, "https://example.com/a?x=1&y=2#top");

        let boxed = link_at(
            CellPoint {
                row: RowIndex(2),
                column: ColumnIndex(10),
            },
            80,
            lookup,
        )
        .unwrap();
        assert_eq!(boxed.url, "http://localhost:8080/health");
    }

    #[test]
    fn joins_plain_urls_wrapped_across_rows() {
        let rows = [
            plain_row(0, "Visit https://example.com/very/long/", true),
            plain_row(1, "path/to/resource?ok=1 today.", false),
        ];
        let lookup = |r: RowIndex| rows.iter().find(|row| row.index == r);

        let from_first = link_at(
            CellPoint {
                row: RowIndex(0),
                column: ColumnIndex(12),
            },
            36,
            lookup,
        )
        .unwrap();
        let from_second = link_at(
            CellPoint {
                row: RowIndex(1),
                column: ColumnIndex(4),
            },
            36,
            lookup,
        )
        .unwrap();

        assert_eq!(from_first, from_second);
        assert_eq!(
            from_first.url,
            "https://example.com/very/long/path/to/resource?ok=1"
        );
        assert_eq!(
            from_first.spans,
            vec![
                TerminalLinkSpan {
                    row: RowIndex(0),
                    first_column: 6,
                    columns: 30,
                },
                TerminalLinkSpan {
                    row: RowIndex(1),
                    first_column: 0,
                    columns: 21,
                },
            ]
        );
    }

    #[test]
    fn resolves_osc8_hyperlinks_including_wrapped_and_id_grouped() {
        let mut r0 = plain_row(0, "click CI run", true);
        r0.hyperlinks.push(TerminalHyperlink {
            first_column: ColumnIndex(6),
            columns: 6,
            uri: "https://github.com/koruworks/mono/actions/runs/1".into(),
            id: None,
        });
        let mut r1 = plain_row(1, "details here", false);
        r1.hyperlinks.push(TerminalHyperlink {
            first_column: ColumnIndex(0),
            columns: 7,
            uri: "https://github.com/koruworks/mono/actions/runs/1".into(),
            id: None,
        });
        let rows = [r0, r1];
        let lookup = |r: RowIndex| rows.iter().find(|row| row.index == r);

        let link = link_at(
            CellPoint {
                row: RowIndex(0),
                column: ColumnIndex(7),
            },
            12,
            lookup,
        )
        .unwrap();
        assert!(link.explicit);
        assert_eq!(link.url, "https://github.com/koruworks/mono/actions/runs/1");
        assert_eq!(link.spans.len(), 2);
    }

    #[test]
    fn accepts_openable_koru_links_and_refuses_unsafe_schemes() {
        let doc = "koru://doc/550e8400-e29b-41d4-a716-446655440000";
        let chat =
            "koru://chat/550e8400-e29b-41d4-a716-446655440000#550e8400-e29b-41d4-a716-446655440001";
        let bot = "koru://bot/550e8400-e29b-41d4-a716-446655440000#Helper";
        assert!(is_supported_link_url(doc));
        assert!(is_supported_link_url(chat));
        assert!(is_supported_link_url(bot));
        assert!(is_supported_link_url("http://[::1]:3000/test"));

        for rejected in [
            "file:///C:/Windows/System32/cmd.exe",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "onenote:Notebook.one",
            "mailto:user@example.com",
            "https://",
            "https://...",
            "koru://skill/commit",
            "koru://command/review",
            "koru://unknown/550e8400-e29b-41d4-a716-446655440000",
        ] {
            assert!(
                !is_supported_link_url(rejected),
                "{rejected} must be refused"
            );
        }

        // An unsafe OSC 8 URI hiding over a safe-looking URL is refused.
        let mut spoofed = plain_row(0, "https://example.com", false);
        spoofed.hyperlinks.push(TerminalHyperlink {
            first_column: ColumnIndex(0),
            columns: 19,
            uri: "javascript:alert(1)".into(),
            id: None,
        });
        assert!(
            link_at(
                CellPoint {
                    row: RowIndex(0),
                    column: ColumnIndex(3),
                },
                40,
                |r| (r == RowIndex(0)).then_some(&spoofed),
            )
            .is_none()
        );
    }
}
