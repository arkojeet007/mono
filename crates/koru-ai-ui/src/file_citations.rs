// SPDX-License-Identifier: MPL-2.0

//! Display Codex file citations without changing the answer stored in chat.
//! The path is only opened after a person clicks its projected link.
//!
//! **A file's path written out is a link too** (Steven, 2026-11-25: "the
//! path URL should be clickable and similar to a URL show the URL and offer
//! me the option to open and copy"): a finished reply's absolute path — the
//! whole of an inline code span, or a bare one in a sentence — is projected
//! into the same link a citation is, so its card shows the path with *Open*
//! and *Copy*. When the chat works in a folder, existing project-relative
//! paths (inline code spans, bare paths, relative Markdown link targets, and
//! relative Codex citations) resolve against that folder as well. A Windows
//! drive or share path, `~/…`, `file://…`, and a Unix path under a root a
//! file lives in (`/home`, `/Users`, `/tmp`, …) count; `/api/v1` in a
//! sentence does not. Code blocks are left alone, and nothing is linked while
//! a reply is still arriving.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

const MARKER: &str = ":codex-file-citation{";
const LINK_PREFIX: &str = "koru-file-citation:";

#[cfg(test)]
thread_local! {
    static TEST_EXISTING_PATHS: std::cell::RefCell<Option<std::collections::HashSet<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_test_existing_paths(paths: Option<Vec<PathBuf>>) {
    TEST_EXISTING_PATHS.with(|slot| {
        *slot.borrow_mut() = paths.map(|items| items.into_iter().collect());
    });
}

fn path_exists(path: &Path) -> bool {
    #[cfg(test)]
    {
        TEST_EXISTING_PATHS.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|known| known.contains(path))
        })
    }
    #[cfg(not(test))]
    {
        path.exists()
    }
}

pub(crate) fn project(markdown: &str, streaming: bool) -> Cow<'_, str> {
    project_in(markdown, streaming, None)
}

pub(crate) fn project_in<'a>(
    markdown: &'a str,
    streaming: bool,
    working_folder: Option<&Path>,
) -> Cow<'a, str> {
    project_in_with(markdown, streaming, working_folder, path_exists)
}

pub(crate) fn project_in_with<'a>(
    markdown: &'a str,
    streaming: bool,
    working_folder: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Cow<'a, str> {
    let citations = markdown.contains(":codex-") || (streaming && markdown.contains(":cod"));
    let paths = !streaming
        && (markdown.contains('/')
            || markdown.contains('\\')
            || (working_folder.is_some() && (markdown.contains('`') || markdown.contains("]("))));
    if !citations && !paths {
        return Cow::Borrowed(markdown);
    }
    let mut result = String::with_capacity(markdown.len());
    let mut rest = markdown;
    let mut fenced = false;
    while !rest.is_empty() {
        let (line, next) = match rest.find('\n') {
            Some(end) => (&rest[..=end], &rest[end + 1..]),
            None => (rest, ""),
        };
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            result.push_str(line);
        } else if fenced {
            result.push_str(line);
        } else {
            project_line(line, streaming, working_folder, &exists, &mut result);
        }
        rest = next;
    }
    Cow::Owned(result)
}

fn project_line(
    line: &str,
    streaming: bool,
    working_folder: Option<&Path>,
    exists: &impl Fn(&Path) -> bool,
    result: &mut String,
) {
    let mut rest = line;
    while let Some(tick) = rest.find('`') {
        let (before, after) = rest.split_at(tick);
        project_prose(before, streaming, working_folder, exists, result);
        let ticks = after.bytes().take_while(|byte| *byte == b'`').count();
        let fence = &after[..ticks];
        let inside = &after[ticks..];
        // The span closes at the next run of exactly as many backticks.
        let Some(close) = closing_ticks(inside, ticks) else {
            result.push_str(after);
            return;
        };
        let content = &inside[..close];
        let after_span = &inside[close + ticks..];
        let in_link_label = inside_link_label(result, after_span);
        let resolved = (!streaming && !in_link_label)
            .then(|| resolve_code_span_path(content.trim(), working_folder, exists))
            .flatten();
        match resolved {
            // A span that is a path, and only a path: the same code, now a
            // link to the file.
            Some(path) => {
                result.push('[');
                result.push_str(fence);
                result.push_str(content);
                result.push_str(fence);
                result.push_str("](");
                result.push_str(&encode_path(&path));
                result.push(')');
            }
            None => {
                result.push_str(fence);
                result.push_str(content);
                result.push_str(fence);
            }
        }
        rest = after_span;
    }
    project_prose(rest, streaming, working_folder, exists, result);
}

/// Whether the current position in the output line is inside a Markdown link
/// label `[...](...)`, so an inline code span there is not wrapped in a nested
/// link.
fn inside_link_label(emitted: &str, upcoming: &str) -> bool {
    let current_line = emitted.rsplit('\n').next().unwrap_or(emitted);
    let has_open_bracket = find_unclosed_open_bracket(current_line).is_some();
    if !has_open_bracket {
        return false;
    }
    // Look ahead on the same line for `](` before another `[`.
    let bytes = upcoming.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' | b'[' => return false,
            b'\\' => at = (at + 2).min(bytes.len()),
            b']' if bytes.get(at + 1) == Some(&b'(') => return true,
            _ => at += 1,
        }
    }
    false
}

/// Position of the latest unclosed, unescaped `[` on `line`, if any.
fn find_unclosed_open_bracket(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut depth = 0usize;
    let mut last_open = None;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at = (at + 2).min(bytes.len()),
            b'[' => {
                depth += 1;
                last_open = Some(at);
                at += 1;
            }
            b']' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        last_open = None;
                    }
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
    (depth > 0).then_some(last_open).flatten()
}

/// Whether the latest unclosed `[` on the current line of `emitted` starts an
/// image (`![alt](...)`) rather than a link.
fn unclosed_bracket_is_image(emitted: &str) -> bool {
    let current_line = emitted.rsplit('\n').next().unwrap_or(emitted);
    let Some(open) = find_unclosed_open_bracket(current_line) else {
        return false;
    };
    let bytes = current_line.as_bytes();
    open > 0 && bytes[open - 1] == b'!' && (open < 2 || bytes[open - 2] != b'\\')
}

/// Where a run of exactly `ticks` backticks starts in `text`.
fn closing_ticks(text: &str, ticks: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'`' {
            let run = bytes[at..].iter().take_while(|byte| **byte == b'`').count();
            if run == ticks {
                return Some(at);
            }
            at += run;
        } else {
            at += 1;
        }
    }
    None
}

/// Prose with every bare local path and relative Markdown link target made a
/// local file link.
fn link_paths(
    text: &str,
    streaming: bool,
    working_folder: Option<&Path>,
    exists: &impl Fn(&Path) -> bool,
    result: &mut String,
) {
    if streaming {
        result.push_str(text);
        return;
    }
    let mut copied = 0;
    let mut at = 0;
    while at < text.len() {
        // Rewrite `[label](relative/path)` destinations when they resolve to an
        // existing file under `working_folder` (leaving images `![...](...)`,
        // URLs, and absolute paths untouched).
        if let Some(root) = working_folder
            && text[at..].starts_with("](")
            && let Some((dest_len, raw_dest)) = markdown_link_destination(&text[at + 2..])
        {
            result.push_str(&text[copied..at]);
            let is_image = unclosed_bracket_is_image(result);
            let resolved = (!is_image)
                .then(|| resolve_markdown_link_target(raw_dest, root, exists))
                .flatten();
            if let Some(path) = resolved {
                result.push_str("](");
                result.push_str(&encode_path(&path));
                result.push(')');
                at += 2 + dest_len;
                copied = at;
                continue;
            }
            // Leave the link untouched and skip past its destination so the
            // bare-path scanner does not re-link inside `](...)`.
            result.push_str(&text[at..at + 2 + dest_len]);
            at += 2 + dest_len;
            copied = at;
            continue;
        }
        let starts = text.is_char_boundary(at) && path_may_start(text, at);
        if starts && let Some((len, path)) = bare_path(&text[at..], working_folder, exists) {
            result.push_str(&text[copied..at]);
            result.push('[');
            result.push_str(&escape_path_label(&text[at..at + len]));
            result.push_str("](");
            result.push_str(&encode_path(&path));
            result.push(')');
            at += len;
            copied = at;
            continue;
        }
        at += text[at..].chars().next().map_or(1, char::len_utf8);
    }
    result.push_str(&text[copied..]);
}

/// Extract the raw destination inside `(...)` starting right after `](`,
/// returning `(consumed_len_including_closing_paren, destination_slice)`.
fn markdown_link_destination(after_open: &str) -> Option<(usize, &str)> {
    let bytes = after_open.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if bytes[0] == b'<' {
        let mut at = 1;
        while at < bytes.len() {
            match bytes[at] {
                b'\n' => return None,
                b'\\' => at = (at + 2).min(bytes.len()),
                b'>' => {
                    let close = after_open[at + 1..].find(')')?;
                    if after_open[at + 1..at + 1 + close]
                        .bytes()
                        .all(|b| b.is_ascii_whitespace())
                    {
                        return Some((at + 1 + close + 1, &after_open[1..at]));
                    }
                    return None;
                }
                _ => at += 1,
            }
        }
        return None;
    }
    let mut depth = 0usize;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' | b' ' | b'\t' => return None,
            b'\\' => at = (at + 2).min(bytes.len()),
            b'(' => {
                depth += 1;
                at += 1;
            }
            b')' => {
                if depth == 0 {
                    return Some((at + 1, &after_open[..at]));
                }
                depth -= 1;
                at += 1;
            }
            _ => at += 1,
        }
    }
    None
}

fn resolve_markdown_link_target(
    raw_dest: &str,
    working_folder: &Path,
    exists: &impl Fn(&Path) -> bool,
) -> Option<String> {
    let trimmed = raw_dest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let decoded = if trimmed.contains('%') {
        Cow::Owned(percent_decoded(trimmed)?)
    } else {
        Cow::Borrowed(trimmed)
    };
    resolve_relative_path(decoded.as_ref(), working_folder, exists, true)
}

/// A path starts at the start of the text, after a space, or after an
/// opening bracket that is not a Markdown link's destination.
fn path_may_start(text: &str, at: usize) -> bool {
    let before = &text[..at];
    match before.chars().next_back() {
        None => true,
        Some(c) if c.is_whitespace() => true,
        Some('(') => !before.ends_with("]("),
        Some(_) => false,
    }
}

/// The bare path at the start of `text`: its length as written, and the
/// path it names.
fn bare_path(
    text: &str,
    working_folder: Option<&Path>,
    exists: &impl Fn(&Path) -> bool,
) -> Option<(usize, String)> {
    let end = text
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '|' | '`' | ')' | ']' | '*')
        })
        .unwrap_or(text.len());
    let token = text[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let path = local_path(token).or_else(|| {
        working_folder.and_then(|root| resolve_relative_path(token, root, exists, false))
    })?;
    Some((token.len(), path))
}

fn resolve_code_span_path(
    text: &str,
    working_folder: Option<&Path>,
    exists: &impl Fn(&Path) -> bool,
) -> Option<String> {
    local_path(text)
        .or_else(|| working_folder.and_then(|root| resolve_relative_path(text, root, exists, true)))
}

/// Strip an optional trailing line/column locator (`#L10`, `#L10-L20`, `:10`,
/// `:10:4`, `:10-20`) so the underlying file path can be resolved on disk while
/// the visible link keeps the exact text the assistant wrote.
fn strip_line_locator(text: &str) -> &str {
    if let Some((head, fragment)) = text.rsplit_once('#')
        && !head.is_empty()
        && is_line_fragment(fragment)
    {
        return head;
    }
    if let Some((head, suffix)) = text.rsplit_once(':')
        && !head.is_empty()
        && is_line_suffix(suffix)
    {
        if let Some((head2, line)) = head.rsplit_once(':')
            && !head2.is_empty()
            && line.bytes().all(|b| b.is_ascii_digit())
            && !line.is_empty()
        {
            return head2;
        }
        return head;
    }
    text
}

fn is_line_fragment(fragment: &str) -> bool {
    let rest = match fragment
        .strip_prefix('L')
        .or_else(|| fragment.strip_prefix('l'))
    {
        Some(rest) if !rest.is_empty() => rest,
        _ => return false,
    };
    let mut parts = rest.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if !is_line_col_digits(first) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(second) if parts.next().is_none() => {
            let second = second
                .strip_prefix('L')
                .or_else(|| second.strip_prefix('l'))
                .unwrap_or(second);
            is_line_col_digits(second)
        }
        _ => false,
    }
}

fn is_line_col_digits(part: &str) -> bool {
    if part.is_empty() {
        return false;
    }
    if let Some((line, col)) = part.split_once(['C', 'c']) {
        !line.is_empty()
            && !col.is_empty()
            && line.bytes().all(|b| b.is_ascii_digit())
            && col.bytes().all(|b| b.is_ascii_digit())
    } else {
        part.bytes().all(|b| b.is_ascii_digit())
    }
}

fn is_line_suffix(suffix: &str) -> bool {
    if suffix.is_empty() {
        return false;
    }
    if let Some((start, end)) = suffix.split_once('-') {
        !start.is_empty()
            && !end.is_empty()
            && start.bytes().all(|b| b.is_ascii_digit())
            && end.bytes().all(|b| b.is_ascii_digit())
    } else {
        suffix.bytes().all(|b| b.is_ascii_digit())
    }
}

/// Resolve a project-relative path under `working_folder` if it exists there.
///
/// Rejects URLs, absolute paths, and `..` traversal. Single-segment names
/// (without `/` or `\`) are accepted only when `allow_single_segment` is true
/// (inline code spans and explicit Markdown links) and the name contains a `.`
/// (e.g. `README.md`, `Cargo.toml`) so plain identifiers like `target` or
/// `docs` do not turn into spurious links.
fn resolve_relative_path(
    text: &str,
    working_folder: &Path,
    exists: &impl Fn(&Path) -> bool,
    allow_single_segment: bool,
) -> Option<String> {
    if text.is_empty()
        || text.contains(char::is_control)
        || text.contains('\n')
        || text.contains("://")
        || text.starts_with('#')
        || text.starts_with('/')
        || text.starts_with('\\')
        || text.starts_with("~/")
        || text.starts_with("mailto:")
        || text.starts_with("koru:")
        || text.starts_with(LINK_PREFIX)
        || is_absolute_path(text)
    {
        return None;
    }
    let clean = strip_line_locator(text);
    if clean.is_empty() || clean.contains(['*', '?', '<', '>', '|', '"']) || clean.contains(':') {
        return None;
    }
    let has_separator = clean.contains('/') || clean.contains('\\');
    if !has_separator {
        if !allow_single_segment || !clean.contains('.') || clean.chars().all(|c| c == '.') {
            return None;
        }
    }
    let mut candidate = working_folder.to_path_buf();
    let mut segments = 0usize;
    for part in clean.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        candidate.push(part);
        segments += 1;
    }
    if segments == 0 {
        return None;
    }
    exists(&candidate).then(|| candidate.to_string_lossy().into_owned())
}

/// The roots a Unix file lives under, so a route such as `/api/v1` in a
/// sentence is not taken for one.
const UNIX_ROOTS: [&str; 13] = [
    "home", "Users", "tmp", "var", "etc", "opt", "mnt", "Volumes", "usr", "srv", "root", "private",
    "Library",
];

/// The absolute path `text` names, if it is one and nothing else.
fn local_path(text: &str) -> Option<String> {
    if text.is_empty() || text.contains(char::is_control) || text.contains('\n') {
        return None;
    }
    if let Some(path) = file_uri_to_local_path(text) {
        return Some(path);
    }
    let text = strip_line_locator(text);
    let bytes = text.as_bytes();
    // A drive: `C:\…` or `C:/…`, with something after the root.
    if bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
    {
        return Some(text.to_owned());
    }
    // A share: `\\server\share…`.
    if let Some(share) = text.strip_prefix("\\\\")
        && share.contains('\\')
        && !share.starts_with('\\')
    {
        return Some(text.to_owned());
    }
    if let Some(rest) = text.strip_prefix("~/").filter(|rest| !rest.is_empty()) {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        return Some(
            PathBuf::from(home)
                .join(rest)
                .to_string_lossy()
                .into_owned(),
        );
    }
    if let Some(rest) = text.strip_prefix('/') {
        let mut segments = rest.split('/');
        let first = segments.next()?;
        return (UNIX_ROOTS.contains(&first) && segments.next().is_some_and(|s| !s.is_empty()))
            .then(|| text.to_owned());
    }
    None
}

fn file_uri_to_local_path(text: &str) -> Option<String> {
    let rest = text.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or(rest);
    let decoded = percent_decoded(rest)?;
    if decoded.contains(char::is_control) || decoded.contains('\n') {
        return None;
    }
    // `file:///C:/…` names a drive.
    let path = match decoded.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => decoded[1..].to_owned(),
        _ => decoded,
    };
    (is_absolute_path(&path) && path.len() > 1).then_some(path)
}

fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// A path as a link's words: every Markdown mark in it escaped, so a
/// backslash or an underscore reads as itself.
fn escape_path_label(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    for c in path.chars() {
        if c.is_ascii_punctuation() && !matches!(c, '/' | ':' | '.' | '-') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn project_prose(
    line: &str,
    streaming: bool,
    working_folder: Option<&Path>,
    exists: &impl Fn(&Path) -> bool,
    result: &mut String,
) {
    let mut rest = line;
    while let Some(start) = rest.find(MARKER) {
        link_paths(&rest[..start], streaming, working_folder, exists, result);
        let directive = &rest[start + MARKER.len()..];
        let Some(end) = directive_end(directive) else {
            if !streaming {
                result.push_str("[file citation]");
            }
            return;
        };
        let attributes = &directive[..end];
        let path = attribute(attributes, "path");
        let purpose = attribute(attributes, "purpose");
        let label = path
            .as_deref()
            .and_then(|path| path.rsplit(['/', '\\']).next())
            .filter(|name| !name.is_empty())
            .unwrap_or("file");
        let kind = if purpose.as_deref() == Some("output") {
            "File"
        } else {
            "Source"
        };
        let locator = attribute(attributes, "page_number")
            .map(|page| format!(", p. {page}"))
            .or_else(|| attribute(attributes, "sheet").map(|sheet| format!(", {sheet}")))
            .unwrap_or_default();
        let title = format!("{kind}: {label}{locator}");
        if streaming {
            result.push_str(&title);
        } else if let Some(path) = path.as_deref().and_then(|path| {
            if is_absolute_path(path) {
                Some(path.to_owned())
            } else {
                working_folder.and_then(|root| resolve_relative_path(path, root, exists, true))
            }
        }) {
            result.push('[');
            result.push_str(&escape_label(&title));
            result.push_str("](");
            result.push_str(&encode_path(&path));
            result.push(')');
        } else if let Some(url) = path
            .as_deref()
            .filter(|path| path.starts_with("https://") || path.starts_with("http://"))
        {
            result.push('[');
            result.push_str(&escape_label(&title));
            result.push_str("](");
            result.push_str(&url);
            result.push(')');
        } else {
            result.push_str(&title);
        }
        rest = &directive[end + 1..];
    }
    if streaming
        && let Some(start) = rest.rfind(":cod")
        && MARKER.starts_with(&rest[start..].trim_end_matches('\n'))
    {
        result.push_str(&rest[..start]);
        return;
    }
    link_paths(rest, streaming, working_folder, exists, result);
}

fn attribute(input: &str, name: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        if start == at || bytes.get(at) != Some(&b'=') || bytes.get(at + 1) != Some(&b'"') {
            break;
        }
        let key = &input[start..at];
        at += 2;
        let mut value = String::new();
        while at < bytes.len() {
            match bytes[at] {
                b'"' => {
                    at += 1;
                    break;
                }
                b'\\' if bytes.get(at + 1) == Some(&b'"') => {
                    value.push('"');
                    at += 2;
                }
                b'\\' if bytes.get(at + 1) == Some(&b'\\') => {
                    value.push('\\');
                    at += 2;
                }
                _ => {
                    let character = input[at..].chars().next()?;
                    value.push(character);
                    at += character.len_utf8();
                }
            }
        }
        if key == name {
            return Some(value);
        }
    }
    None
}

fn directive_end(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut quoted = false;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if quoted && matches!(bytes.get(at + 1), Some(b'"' | b'\\')) => at += 2,
            b'"' => {
                quoted = !quoted;
                at += 1;
            }
            b'}' if !quoted => return Some(at),
            _ => at += 1,
        }
    }
    None
}

fn escape_label(label: &str) -> String {
    label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

fn encode_path(path: &str) -> String {
    let mut url = String::from(LINK_PREFIX);
    for byte in path.bytes() {
        use std::fmt::Write;
        let _ = write!(url, "{byte:02x}");
    }
    url
}

pub(crate) fn path_from_link(url: &str) -> Option<PathBuf> {
    if let Some(hex) = url.strip_prefix(LINK_PREFIX) {
        if hex.len() % 2 != 0 || hex.len() > 32_768 {
            return None;
        }
        let bytes = hex
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
            .collect::<Option<Vec<_>>>()?;
        let path = String::from_utf8(bytes).ok()?;
        return is_absolute_path(&path).then(|| PathBuf::from(path));
    }
    // Named Markdown links keep their original destination. Recognize
    // local drives and known Unix roots here so both a click and the
    // hover card use the same path, even without a working folder.
    if url.starts_with("file://") {
        return file_uri_to_local_path(url).map(PathBuf::from);
    }
    if !is_absolute_path(url) || url.starts_with('\\') || url.contains("://") {
        return None;
    }
    if url.contains('%') {
        local_path(&percent_decoded(url)?)
    } else {
        local_path(url)
    }
    .map(PathBuf::from)
}

fn is_absolute_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    Path::new(path).is_absolute()
        || path.starts_with('/')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
        || path.starts_with("\\\\")
}

pub(crate) fn address_for_card(url: &str) -> String {
    path_from_link(url)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_an_inline_windows_source_with_a_clickable_path() {
        let source = "See :codex-file-citation{path=\"C:/Users/Ada/Staff Letter.pdf\" purpose=\"source\"} for details.";
        let shown = project(source, false);
        assert!(shown.starts_with("See [Source: Staff Letter.pdf](koru-file-citation:"));
        let url = shown.split("](").nth(1).unwrap().split(')').next().unwrap();
        assert_eq!(
            path_from_link(url),
            Some(PathBuf::from("C:/Users/Ada/Staff Letter.pdf"))
        );
    }

    #[test]
    fn streaming_hides_incomplete_marker_and_preserves_fenced_examples() {
        assert_eq!(
            project("Answer :codex-file-citation{path=\"C:/partial", true),
            "Answer "
        );
        let example = "```text\n:codex-file-citation{path=\"C:/file\" purpose=\"source\"}\n```";
        assert_eq!(project(example, false), example);
        assert_eq!(project("Answer :codex-file-citati", true), "Answer ");
        let inline = "Here is `:codex-file-citation{path=\"C:/file\"}`.";
        assert_eq!(project(inline, false), inline);
    }

    #[test]
    fn names_output_and_locator_without_opening_a_web_address_as_a_file() {
        let source = ":codex-file-citation{path=\"https://docs.example/x\" purpose=\"output\" page_number=\"4\"}";
        assert_eq!(
            project(source, false),
            "[File: x, p. 4](https://docs.example/x)"
        );
    }

    #[test]
    fn a_brace_and_backslashes_in_a_quoted_path_do_not_end_the_citation() {
        let source =
            r#":codex-file-citation{path="C:\\Files\\{draft}\\letter.txt" purpose="source"}"#;
        let shown = project(source, false);
        assert!(shown.starts_with("[Source: letter.txt](koru-file-citation:"));
        let url = shown.split("](").nth(1).unwrap().split(')').next().unwrap();
        assert_eq!(
            path_from_link(url),
            Some(PathBuf::from(r"C:\Files\{draft}\letter.txt"))
        );
    }

    fn link_of(shown: &str) -> Option<PathBuf> {
        let url = shown.split("](").nth(1)?.split(')').next()?;
        path_from_link(url)
    }

    /// **A path written out is a link** (2026-11-25): the whole of a code
    /// span keeps its code look and links to the file.
    #[test]
    fn a_code_span_that_is_a_path_links_to_the_file() {
        let source = r"Saved to `D:\work\koru-agents\scout\linkedin\2026-11-25-desktop-apps.png`";
        let shown = project(source, false);
        assert!(
            shown.starts_with(r"Saved to [`D:\work\koru-agents"),
            "{shown}"
        );
        assert_eq!(
            link_of(&shown),
            Some(PathBuf::from(
                r"D:\work\koru-agents\scout\linkedin\2026-11-25-desktop-apps.png"
            ))
        );
        // Parsed, it is one link whose words are the path in code.
        let blocks = koru_import_markdown::parse(&shown);
        let koru_import_markdown::Block::Text(block) = &blocks[0] else {
            panic!()
        };
        assert_eq!(
            block.text,
            r"Saved to D:\work\koru-agents\scout\linkedin\2026-11-25-desktop-apps.png"
        );
        assert_eq!(block.links.len(), 1);
        assert!(block.runs.iter().any(|run| run.marks.code));
    }

    #[test]
    fn a_bare_path_in_a_sentence_links_and_its_full_stop_does_not() {
        let shown = project(r"It is at C:\Users\Ada\my_draft.png. Look.", false);
        assert_eq!(
            link_of(&shown),
            Some(PathBuf::from(r"C:\Users\Ada\my_draft.png"))
        );
        let blocks = koru_import_markdown::parse(&shown);
        let koru_import_markdown::Block::Text(block) = &blocks[0] else {
            panic!()
        };
        assert_eq!(block.text, r"It is at C:\Users\Ada\my_draft.png. Look.");
        let unix = project("Logs go to /home/ada/logs/run.txt", false);
        assert_eq!(
            link_of(&unix),
            Some(PathBuf::from("/home/ada/logs/run.txt"))
        );
        let share = project(r"On \\nas\photos\a.jpg", false);
        assert_eq!(link_of(&share), Some(PathBuf::from(r"\\nas\photos\a.jpg")));
        let file = project("Open file:///C:/My%20Files/a.png", false);
        assert_eq!(link_of(&file), Some(PathBuf::from("C:/My Files/a.png")));
    }

    #[test]
    fn what_is_not_a_file_path_stays_as_written() {
        for source in [
            "Call /api/v1/items and/or `/api/v1`",
            "A [named link](https://example.com/a/b) and https://example.com/c",
            "A [doc](/home/ada/a.txt) keeps its own words",
            "```text\nC:\\Users\\Ada\\a.png\n```",
            "Ratio 3/4 and C: drive",
            "`C:\\` alone",
        ] {
            assert_eq!(project(source, false), source, "{source}");
        }
        assert_eq!(
            project(r"Saved to `D:\a\b.png`", true),
            r"Saved to `D:\a\b.png`",
            "nothing while it arrives"
        );
    }

    #[test]
    fn a_posix_path_is_preserved_when_the_chat_moves_between_desktops() {
        let shown = project(
            ":codex-file-citation{path=\"/home/ada/report.txt\" purpose=\"source\"}",
            false,
        );
        let url = shown.split("](").nth(1).unwrap().split(')').next().unwrap();
        assert_eq!(
            path_from_link(url),
            Some(PathBuf::from("/home/ada/report.txt"))
        );
    }

    #[test]
    fn project_relative_code_spans_bare_paths_and_links_resolve_under_working_folder() {
        let root = if cfg!(windows) {
            Path::new(r"C:\work\koru-mono")
        } else {
            Path::new("/work/koru-mono")
        };
        let draft = root
            .join("docs")
            .join("features")
            .join("object-links")
            .join("TECHNICAL.rev1.md");
        let readme = root.join("README.md");
        let lib_rs = root
            .join("crates")
            .join("koru-ai-ui")
            .join("src")
            .join("lib.rs");
        let known = [draft.clone(), readme.clone(), lib_rs.clone()];
        let exists = |path: &Path| known.iter().any(|candidate| candidate == path);

        // Inline code path (with trailing period outside backticks).
        let source = "The technical draft is ready for your review: `docs/features/object-links/TECHNICAL.rev1.md`.";
        let shown = project_in_with(source, false, Some(root), exists);
        assert_eq!(link_of(&shown), Some(draft.clone()));
        let blocks = koru_import_markdown::parse(&shown);
        let koru_import_markdown::Block::Text(block) = &blocks[0] else {
            panic!()
        };
        assert_eq!(
            block.text,
            "The technical draft is ready for your review: docs/features/object-links/TECHNICAL.rev1.md."
        );
        assert_eq!(block.links.len(), 1);

        // Inline code with line/column locator keeps the displayed text and links the file.
        let ranged = project_in_with(
            "See `crates/koru-ai-ui/src/lib.rs:3849:12` and `README.md#L10-L20`.",
            false,
            Some(root),
            exists,
        );
        let blocks = koru_import_markdown::parse(&ranged);
        let koru_import_markdown::Block::Text(block) = &blocks[0] else {
            panic!()
        };
        assert_eq!(block.links.len(), 2);
        assert_eq!(path_from_link(&block.links[0].url), Some(lib_rs.clone()));
        assert_eq!(path_from_link(&block.links[1].url), Some(readme.clone()));

        // Bare relative path in prose strips trailing punctuation.
        let bare = project_in_with(
            "Review docs/features/object-links/TECHNICAL.rev1.md. Thanks!",
            false,
            Some(root),
            exists,
        );
        assert_eq!(link_of(&bare), Some(draft.clone()));

        // Markdown link with relative destination (both plain and inline-code labels).
        let md_link = project_in_with(
            "Open [TECHNICAL.rev1.md](docs/features/object-links/TECHNICAL.rev1.md) or [`lib.rs`](crates/koru-ai-ui/src/lib.rs#L10).",
            false,
            Some(root),
            exists,
        );
        let blocks = koru_import_markdown::parse(&md_link);
        let koru_import_markdown::Block::Text(block) = &blocks[0] else {
            panic!()
        };
        assert_eq!(block.links.len(), 2);
        assert_eq!(path_from_link(&block.links[0].url), Some(draft.clone()));
        assert_eq!(path_from_link(&block.links[1].url), Some(lib_rs.clone()));
        assert!(
            !md_link.contains("[["),
            "code span inside a link label must not double-wrap: {md_link}"
        );

        // Traversal, missing files, images, fenced code, and streaming stay untouched.
        for untouched in [
            "Missing `docs/does-not-exist.md` and `../outside.md`",
            "Image ![draft](docs/features/object-links/TECHNICAL.rev1.md)",
            "```md\ndocs/features/object-links/TECHNICAL.rev1.md\n```",
            "Identifier `docs` without extension",
        ] {
            assert_eq!(
                project_in_with(untouched, false, Some(root), exists),
                untouched,
                "{untouched}"
            );
        }
        assert_eq!(
            project_in_with(source, true, Some(root), exists),
            source,
            "streaming never links relative paths"
        );
    }

    #[test]
    fn absolute_markdown_destinations_use_local_paths_without_a_working_folder() {
        for (url, path) in [
            ("D:/review/my%20shot.png", "D:/review/my shot.png"),
            (r"C:\work\shot.png", r"C:\work\shot.png"),
            ("/Users/ada/My%20Files/a.png", "/Users/ada/My Files/a.png"),
        ] {
            assert_eq!(path_from_link(url), Some(PathBuf::from(path)));
            assert_eq!(address_for_card(url), path);
        }
        for url in [
            "https://example.com/a.png",
            "x://example.com/a.png",
            "//example.com/a.png",
            r"\\server\share\a.png",
            "/api/v1/a.png",
            "D:relative.png",
            "D:/review/bad%00name.png",
        ] {
            assert_eq!(path_from_link(url), None, "{url}");
        }
    }

    #[test]
    fn file_uris_resolve_in_path_from_link_and_reject_remote_hosts() {
        assert_eq!(
            path_from_link("file:///C:/work/koru/TECHNICAL.rev1.md#L10-L20"),
            Some(PathBuf::from("C:/work/koru/TECHNICAL.rev1.md"))
        );
        assert_eq!(
            path_from_link("file:///home/ada/My%20Doc.md"),
            Some(PathBuf::from("/home/ada/My Doc.md"))
        );
        assert_eq!(
            address_for_card("file:///C:/work/koru/TECHNICAL.rev1.md#L10"),
            "C:/work/koru/TECHNICAL.rev1.md"
        );
        assert_eq!(path_from_link("file://server/share/doc.md"), None);
    }
}
