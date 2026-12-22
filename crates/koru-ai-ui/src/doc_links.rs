// SPDX-License-Identifier: MPL-2.0

//! A document chip, once it is a message: `[[koru://doc/<id>]]` drawn as a
//! document icon and title link.
//!
//! The composer sends a chip in the Markdown exporter's own spelling
//! (`koru_export_markdown::message_text`), so the agent, the importer and this
//! renderer read one token. What a person reads in the conversation is the
//! icon and title, in the link color, and a click opens the document — never
//! the raw token.
//!
//! **Titles are looked up, never fetched here.** They come from what the
//! surface already knows: the chip's own caption when this window sent it, the
//! chat's pinned documents, and answers the reader thread brings back for any
//! id still unknown (`Command::DocumentTitles`). Until one arrives the link
//! reads as the fallback word, and the layout is rebuilt when the title lands,
//! because the displayed text is part of what the layout cache compares.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use koru_ai_core::DocumentId;
use koru_markdown::LinkSpan;

/// **`markdown` with every mentioned Bot read as `@` and its name**, the
/// rest untouched: the first pass over a message of the person's, before
/// its document chips are titled.
///
/// The name is the one the host knows the Bot by now (`names`, by id), so a
/// rename shows; for a Bot the host no longer names (archived, in another
/// workspace, on another computer) it is the name the link carried; and for
/// a link that carried none it is `unnamed`. **Never the id.** A mention is
/// words, not a link: there is nothing to open.
pub(crate) fn mentions_named(
    markdown: &str,
    names: &HashMap<uuid::Uuid, String>,
    unnamed: &str,
) -> String {
    let found = koru_link::wrapped(markdown);
    if !found
        .iter()
        .any(|token| matches!(token.link, koru_link::KoruLink::Bot { .. }))
    {
        return markdown.to_owned();
    }
    let mut text = String::with_capacity(markdown.len());
    let mut at = 0;
    for token in found {
        let koru_link::KoruLink::Bot { bot, name } = token.link else {
            continue;
        };
        text.push_str(&markdown[at..token.range.start]);
        let name = names
            .get(&bot)
            .map(String::as_str)
            .map(str::trim)
            .filter(|known| !known.is_empty())
            .or(Some(name.trim()).filter(|carried| !carried.is_empty()))
            .unwrap_or(unnamed);
        text.push('@');
        text.push_str(name);
        at = token.range.end;
    }
    text.push_str(&markdown[at..]);
    text
}

/// Nonbreaking space reserves an icon's width in a sent message's text.
pub(crate) const CHIP_LEAD: &str = "\u{00a0}\u{00a0}\u{00a0}\u{00a0}";

/// Keep the Bot target while refreshing its displayed name.
pub(crate) fn mentions_linked(
    markdown: &str,
    names: &HashMap<uuid::Uuid, String>,
    unnamed: &str,
) -> String {
    let mut text = String::with_capacity(markdown.len());
    let mut at = 0;
    for token in koru_link::wrapped(markdown) {
        let koru_link::KoruLink::Bot { bot, name } = token.link else {
            continue;
        };
        text.push_str(&markdown[at..token.range.start]);
        let name = names
            .get(&bot)
            .map(String::as_str)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(if name.trim().is_empty() {
                unnamed
            } else {
                &name
            });
        text.push_str(&format!("[[{}]]", koru_link::bot_link(bot, name)));
        at = token.range.end;
    }
    text.push_str(&markdown[at..]);
    text
}

/// Every document a message's chips name, in order, each once.
pub(crate) fn documents(markdown: &str) -> Vec<DocumentId> {
    let mut out: Vec<DocumentId> = Vec::new();
    for found in koru_link::wrapped(markdown) {
        if let koru_link::KoruLink::Document { document, .. } = found.link {
            let id = DocumentId::from_uuid(document);
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// One Koru document referenced in an assistant or Bot reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssistantDocRef {
    pub document: DocumentId,
    /// Optional human label carried by a Markdown link `[label](koru://doc/…)`.
    /// Used only as a fallback before the Store returns the live title.
    pub label: Option<String>,
}

/// Every Koru document referenced in an assistant or Bot reply, in reading
/// order, each once. Recognizes `[[koru://doc/…]]`, `[label](koru://doc/…)`,
/// `<koru://doc/…>`, and bare `koru://doc/…`, while leaving fenced and inline
/// code untouched.
pub(crate) fn assistant_documents(markdown: &str) -> Vec<AssistantDocRef> {
    if !markdown.contains("koru://doc/") {
        return Vec::new();
    }
    let mut out: Vec<AssistantDocRef> = Vec::new();
    for_each_prose_line(markdown, |line| {
        for_each_prose_span(line, |prose| {
            for token in scan_assistant_doc_tokens(prose) {
                let label = token.label.filter(|label| !looks_like_raw_doc_link(label));
                if let Some(existing) = out.iter_mut().find(|item| item.document == token.document)
                {
                    if existing.label.is_none() && label.is_some() {
                        existing.label = label;
                    }
                } else {
                    out.push(AssistantDocRef {
                        document: token.document,
                        label,
                    });
                }
            }
        });
    });
    out
}

/// Rewrite Koru document links in an assistant or Bot Markdown block into
/// clickable Markdown links titled from `titles` (or `fallback`), leaving code
/// blocks and inline code untouched. Bot references become inert @names.
///
/// When `strip_standalone` is true and the entire block consists solely of one
/// or more Koru document links and whitespace, returns an empty string so the
/// visual artifact preview tile below the message replaces the raw link line.
pub(crate) fn rewrite_assistant_doc_links<'a>(
    markdown: &'a str,
    titles: &HashMap<DocumentId, String>,
    fallback: &str,
    strip_standalone: bool,
) -> Cow<'a, str> {
    if !markdown.contains("koru://doc/") && !markdown.contains("[[koru://bot/") {
        return Cow::Borrowed(markdown);
    }
    if strip_standalone && is_standalone_doc_link_block(markdown) {
        return Cow::Owned(String::new());
    }
    let mut out = String::with_capacity(markdown.len() + 32);
    let mut changed = false;
    let mut fenced = false;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            out.push_str(line);
        } else if fenced || line.starts_with("    ") || line.starts_with('\t') {
            out.push_str(line);
        } else {
            changed |= rewrite_assistant_line(line, titles, fallback, &mut out);
        }
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(markdown)
    }
}

#[derive(Debug)]
struct AssistantDocToken {
    range: Range<usize>,
    document: DocumentId,
    url: String,
    label: Option<String>,
    markdown_link: bool,
}

fn looks_like_raw_doc_link(label: &str) -> bool {
    let trimmed = label.trim();
    trimmed.is_empty() || trimmed.starts_with("koru://") || trimmed.starts_with("[[koru://")
}

fn is_standalone_doc_link_block(markdown: &str) -> bool {
    let mut saw_token = false;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```")
            || trimmed.starts_with("~~~")
            || line.starts_with("    ")
            || line.starts_with('\t')
            || line.contains('`')
        {
            return false;
        }
        let tokens = scan_assistant_doc_tokens(line);
        if tokens.is_empty() {
            if !line.trim().is_empty() {
                return false;
            }
            continue;
        }
        let mut cursor = 0;
        for token in tokens {
            if !line[cursor..token.range.start].trim().is_empty() {
                return false;
            }
            saw_token = true;
            cursor = token.range.end;
        }
        if !line[cursor..].trim().is_empty() {
            return false;
        }
    }
    saw_token
}

fn for_each_prose_line(markdown: &str, mut f: impl FnMut(&str)) {
    let mut fenced = false;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && !line.starts_with("    ") && !line.starts_with('\t') {
            f(line);
        }
    }
}

fn for_each_prose_span(line: &str, mut f: impl FnMut(&str)) {
    let mut rest = line;
    while let Some(tick) = rest.find('`') {
        f(&rest[..tick]);
        let after = &rest[tick..];
        let ticks = after.bytes().take_while(|byte| *byte == b'`').count();
        let fence = &after[..ticks];
        let inside = &after[ticks..];
        match inside.find(fence) {
            Some(close) => rest = &inside[close + ticks..],
            None => return,
        }
    }
    f(rest);
}

fn rewrite_assistant_line(
    line: &str,
    titles: &HashMap<DocumentId, String>,
    fallback: &str,
    out: &mut String,
) -> bool {
    let mut changed = false;
    let mut rest = line;
    while let Some(tick) = rest.find('`') {
        changed |= rewrite_assistant_prose(&rest[..tick], titles, fallback, out);
        let after = &rest[tick..];
        let ticks = after.bytes().take_while(|byte| *byte == b'`').count();
        let fence = &after[..ticks];
        let inside = &after[ticks..];
        match inside.find(fence) {
            Some(close) => {
                out.push_str(&after[..ticks + close + ticks]);
                rest = &inside[close + ticks..];
            }
            None => {
                out.push_str(after);
                return changed;
            }
        }
    }
    changed |= rewrite_assistant_prose(rest, titles, fallback, out);
    changed
}

/// Only prose reaches here. Escape Markdown in untrusted labels so a
/// displayed name cannot create a link, image or formatting of its own.
fn reply_mentions(prose: &str) -> Cow<'_, str> {
    if !prose.contains("[[koru://bot/") {
        return Cow::Borrowed(prose);
    }
    let mut out = String::new();
    let mut at = 0;
    for token in koru_link::wrapped(prose) {
        let koru_link::KoruLink::Bot { name, .. } = token.link else {
            continue;
        };
        out.push_str(&prose[at..token.range.start]);
        out.push('@');
        let name = koru_link::bot_name(&name);
        let label = if name.is_empty() { "Bot" } else { &name };
        for ch in label.chars() {
            if matches!(
                ch,
                '\\' | '[' | ']' | '*' | '_' | '`' | '<' | '>' | '~' | '|'
            ) {
                out.push('\\');
            }
            out.push(ch);
        }
        at = token.range.end;
    }
    if at == 0 {
        return Cow::Borrowed(prose);
    }
    out.push_str(&prose[at..]);
    Cow::Owned(out)
}

fn rewrite_assistant_prose(
    prose: &str,
    titles: &HashMap<DocumentId, String>,
    fallback: &str,
    out: &mut String,
) -> bool {
    let named = reply_mentions(prose);
    let mut changed = matches!(named, Cow::Owned(_));
    let prose = named.as_ref();
    let tokens = scan_assistant_doc_tokens(prose);
    if tokens.is_empty() {
        out.push_str(prose);
        return changed;
    }
    let mut cursor = 0;
    for token in tokens {
        out.push_str(&prose[cursor..token.range.start]);
        if token.markdown_link
            && let Some(label) = token.label.as_deref()
            && !looks_like_raw_doc_link(label)
        {
            out.push_str(&prose[token.range.clone()]);
        } else {
            let title = titles
                .get(&token.document)
                .map(String::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(fallback);
            push_markdown_link(out, title, &token.url);
            changed = true;
        }
        cursor = token.range.end;
    }
    out.push_str(&prose[cursor..]);
    changed
}

fn push_markdown_link(out: &mut String, title: &str, url: &str) {
    out.push('[');
    for ch in title.chars() {
        if matches!(ch, '\\' | '[' | ']') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push_str("](");
    out.push_str(url);
    out.push(')');
}

fn scan_assistant_doc_tokens(prose: &str) -> Vec<AssistantDocToken> {
    if !prose.contains("koru://doc/") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < prose.len() {
        let rest = &prose[at..];
        // 1. Wrapped token `[[koru://doc/…]]` (respecting odd leading backslashes).
        if rest.starts_with("[[") {
            let slashes = prose.as_bytes()[..at]
                .iter()
                .rev()
                .take_while(|byte| **byte == b'\\')
                .count();
            if slashes % 2 == 0
                && let Some(close) = rest[2..].find("]]")
                && let Ok(koru_link::KoruLink::Document { document, node }) =
                    koru_link::parse(&rest[2..2 + close])
            {
                let end = at + 2 + close + 2;
                out.push(AssistantDocToken {
                    range: at..end,
                    document: DocumentId::from_uuid(document),
                    url: koru_link::document_link(document, node),
                    label: None,
                    markdown_link: false,
                });
                at = end;
                continue;
            }
        }
        // 2. Markdown link `[label](koru://doc/…)`, excluding images `![…](…)`.
        if rest.starts_with('[')
            && !prose[..at].ends_with('!')
            && let Some((label, url, len)) = parse_markdown_link(rest)
            && let Ok(koru_link::KoruLink::Document { document, node }) = koru_link::parse(url)
        {
            out.push(AssistantDocToken {
                range: at..at + len,
                document: DocumentId::from_uuid(document),
                url: koru_link::document_link(document, node),
                label: Some(label.to_owned()),
                markdown_link: true,
            });
            at += len;
            continue;
        }
        // 3. Angle-bracketed `<koru://doc/…>`.
        if rest.starts_with("<koru://doc/")
            && let Some(close) = rest.find('>')
            && let Ok(koru_link::KoruLink::Document { document, node }) =
                koru_link::parse(&rest[1..close])
        {
            let end = at + close + 1;
            out.push(AssistantDocToken {
                range: at..end,
                document: DocumentId::from_uuid(document),
                url: koru_link::document_link(document, node),
                label: None,
                markdown_link: false,
            });
            at = end;
            continue;
        }
        // 4. Bare `koru://doc/…` at a word boundary.
        let starts_word = prose[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric());
        if starts_word && rest.starts_with("koru://doc/") {
            let mut end = rest
                .find(|ch: char| {
                    ch.is_whitespace() || matches!(ch, ')' | ']' | '>' | '"' | '\'' | '`')
                })
                .unwrap_or(rest.len());
            while end > 0 {
                let candidate = &rest[..end];
                let Some(last) = candidate.chars().next_back() else {
                    break;
                };
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' | '~') {
                    end -= last.len_utf8();
                } else {
                    break;
                }
            }
            if let Ok(koru_link::KoruLink::Document { document, node }) =
                koru_link::parse(&rest[..end])
            {
                out.push(AssistantDocToken {
                    range: at..at + end,
                    document: DocumentId::from_uuid(document),
                    url: koru_link::document_link(document, node),
                    label: None,
                    markdown_link: false,
                });
                at += end;
                continue;
            }
        }
        let step = rest.chars().next().map_or(1, char::len_utf8);
        at += step;
    }
    out
}

fn parse_markdown_link(text: &str) -> Option<(&str, &str, usize)> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' if depth == 0 => {
                let label = &text[1..i];
                if bytes.get(i + 1) != Some(&b'(') {
                    return None;
                }
                let mut j = i + 2;
                while j < bytes.len() && bytes[j] != b')' {
                    if bytes[j].is_ascii_whitespace() || bytes[j] == b'\n' {
                        return None;
                    }
                    j += 1;
                }
                if j >= bytes.len() {
                    return None;
                }
                let url = &text[i + 2..j];
                return Some((label, url, j + 1));
            }
            b']' => {
                depth -= 1;
                i += 1;
            }
            b'\n' => return None,
            _ => i += 1,
        }
    }
    None
}

/// `markdown` with every inline chip token replaced by its display text, and
/// where each token now sits. Document links keep their `koru://doc/…` URL so
/// a heading chip opens at its heading; skills and commands read as `$name`
/// and `/name` in plain-text surfaces (queued strip, auto-title, reply bar),
/// and escaped literal `\[[koru://…]]` tokens unescape back to ordinary text.
pub(crate) fn titled(
    markdown: &str,
    titles: &HashMap<DocumentId, String>,
    fallback: &str,
) -> (String, Vec<LinkSpan>) {
    titled_with_lead(markdown, titles, None, fallback, "")
}

/// A sent message keeps an icon beside every document, skill, and command chip
/// (and an avatar beside every Bot mention). The lead occupies real layout
/// width so wrapping and hit testing agree with drawing.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn titled_for_message(
    markdown: &str,
    titles: &HashMap<DocumentId, String>,
    fallback: &str,
) -> (String, Vec<LinkSpan>) {
    titled_with_lead(markdown, titles, None, fallback, CHIP_LEAD)
}

/// Like [`titled_for_message`], preferring the agent catalog's display name
/// for skill and command chips when known so sent messages match the composer.
pub(crate) fn titled_for_message_with_commands(
    markdown: &str,
    titles: &HashMap<DocumentId, String>,
    command_titles: &HashMap<String, String>,
    fallback: &str,
) -> (String, Vec<LinkSpan>) {
    titled_with_lead(markdown, titles, Some(command_titles), fallback, CHIP_LEAD)
}

/// Whether `link` is a navigable link (document, Bot, or web address) rather
/// than a non-interactive inline chip such as an agent skill or command.
pub(crate) fn is_interactive(link: &LinkSpan) -> bool {
    !matches!(
        koru_link::parse(&link.url),
        Ok(koru_link::KoruLink::Skill { .. } | koru_link::KoruLink::Command { .. })
    )
}

/// **A web address the person wrote is a link too** (Steven, 2026-11-25:
/// "My message should also support links"): every `http://` or `https://`
/// address written out in `display`, beside the chips' links already in
/// `links`, in reading order. Opened, copied and hovered as a reply's.
pub(crate) fn with_web_links(display: &str, mut links: Vec<LinkSpan>) -> Vec<LinkSpan> {
    let taken: Vec<_> = links.iter().map(|link| link.range.clone()).collect();
    links.extend(koru_markdown::bare_links(display, &taken));
    links.sort_by_key(|link| link.range.start);
    links
}

/// Whether `link` is a web address, not one of Koru's own chips.
pub(crate) fn is_web(link: &LinkSpan) -> bool {
    let lower = link.url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Reserve the avatar and its gap to the name. The surrounding sentence
/// supplies word spacing on both sides of the mention.
pub(crate) const BOT_CHIP_LEAD: &str = "\u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0}";

/// The picker leaves one space after a chip for the next word. Suppress it
/// before punctuation or a possessive in the display only.
fn joins_mention(rest: &str) -> bool {
    let Some(next) = rest.strip_prefix(' ') else {
        return false;
    };
    next.starts_with([',', '.', '!', '?', ':', ';', ')'])
        || next
            .strip_prefix(['\'', '’'])
            .and_then(|suffix| suffix.strip_prefix('s'))
            .is_some_and(|tail| !tail.starts_with(char::is_alphanumeric))
}

fn titled_with_lead(
    markdown: &str,
    titles: &HashMap<DocumentId, String>,
    command_titles: Option<&HashMap<String, String>>,
    fallback: &str,
    lead: &str,
) -> (String, Vec<LinkSpan>) {
    let found = koru_link::wrapped(markdown);
    if found.is_empty() {
        let plain = if markdown.contains("\\[[") {
            koru_link::unescape_literal_links(markdown)
        } else {
            markdown.to_owned()
        };
        return (plain, Vec::new());
    }
    let mut text = String::with_capacity(markdown.len());
    let mut links = Vec::new();
    let mut at = 0;
    let push_plain = |out: &mut String, slice: &str| {
        if slice.contains("\\[[") {
            out.push_str(&koru_link::unescape_literal_links(slice));
        } else {
            out.push_str(slice);
        }
    };
    for token in found {
        let bot_chip = !lead.is_empty() && matches!(&token.link, koru_link::KoruLink::Bot { .. });
        let (title, url) = match token.link {
            koru_link::KoruLink::Document { document, node } => (
                titles
                    .get(&DocumentId::from_uuid(document))
                    .map(String::as_str)
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or(fallback)
                    .to_owned(),
                Some(koru_link::document_link(document, node)),
            ),
            koru_link::KoruLink::Bot { bot, name } => {
                (name.clone(), Some(koru_link::bot_link(bot, &name)))
            }
            koru_link::KoruLink::Skill { name } => {
                if lead.is_empty() {
                    (format!("${name}"), None)
                } else {
                    let display = command_titles
                        .and_then(|map| map.get(&name))
                        .map(String::as_str)
                        .filter(|label| !label.trim().is_empty())
                        .unwrap_or(&name)
                        .to_owned();
                    let url = koru_link::skill_link(&name).ok();
                    (display, url)
                }
            }
            koru_link::KoruLink::Command { name } => {
                if lead.is_empty() {
                    (format!("/{name}"), None)
                } else {
                    let display = command_titles
                        .and_then(|map| map.get(&name))
                        .map(String::as_str)
                        .filter(|label| !label.trim().is_empty())
                        .unwrap_or(&name)
                        .to_owned();
                    let url = koru_link::command_link(&name).ok();
                    (display, url)
                }
            }
            _ => continue,
        };
        push_plain(&mut text, &markdown[at..token.range.start]);
        let start = text.len();
        text.push_str(if bot_chip { BOT_CHIP_LEAD } else { lead });
        text.push_str(&title);
        if let Some(url) = url {
            links.push(LinkSpan {
                range: start..text.len(),
                url,
            });
        }
        at = token.range.end;
        if bot_chip && joins_mention(&markdown[at..]) {
            at += 1;
        }
    }
    push_plain(&mut text, &markdown[at..]);
    (text, links)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A web address the person wrote is a link** (2026-11-25: "My
    /// message should also support links"), its sentence's comma left out,
    /// beside a page chip, in reading order.
    #[test]
    fn a_web_address_in_the_persons_message_is_a_link_beside_its_chips() {
        let document = uuid::Uuid::new_v4();
        let markdown = format!(
            "Run the scout from [[{}]], it should use https://docs.google.com/spreadsheets/d/1kt/edit?gid=11#gid=11, right?",
            koru_link::document_link(document, None)
        );
        let (display, links) = titled_for_message(&markdown, &HashMap::new(), "Document");
        let links = with_web_links(&display, links);
        assert_eq!(links.len(), 2);
        assert!(!is_web(&links[0]), "the chip first");
        assert!(is_web(&links[1]));
        assert_eq!(
            links[1].url,
            "https://docs.google.com/spreadsheets/d/1kt/edit?gid=11#gid=11"
        );
        assert_eq!(&display[links[1].range.clone()], links[1].url);
    }

    #[test]
    fn bot_mentions_retain_their_target_and_refresh_the_visible_name() {
        let bot = uuid::Uuid::new_v4();
        let source = format!("Ask [[{}]]", koru_link::bot_link(bot, "Old name"));
        let named = mentions_linked(&source, &HashMap::from([(bot, "Scout".into())]), "Bot");
        let (text, links) = titled_for_message(&named, &HashMap::new(), "Document");
        assert_eq!(text, format!("Ask {BOT_CHIP_LEAD}Scout"));
        assert_eq!(links.len(), 1);
        assert_eq!(
            koru_link::parse(&links[0].url).unwrap(),
            koru_link::KoruLink::Bot {
                bot,
                name: "Scout".into()
            }
        );
    }

    #[test]
    fn bot_mentions_follow_sentence_spacing_and_leave_suffixes_outside_links() {
        let lead = koru_link::bot_link(uuid::Uuid::new_v4(), "CTO");
        let engineer = koru_link::bot_link(uuid::Uuid::new_v4(), "Engineer");
        for (typed, shown) in [
            (" 's findings", "'s findings"),
            (" ’s findings", "’s findings"),
            ("'s findings", "'s findings"),
            (" , please", ", please"),
            (" 'said'", " 'said'"),
            (" findings", " findings"),
        ] {
            let markdown = format!("[[{lead}]] what about [[{engineer}]]{typed}?");
            let (text, links) = titled_for_message(&markdown, &HashMap::new(), "Document");
            assert_eq!(
                text,
                format!("{BOT_CHIP_LEAD}CTO what about {BOT_CHIP_LEAD}Engineer{shown}?")
            );
            assert_eq!(links.len(), 2);
            assert_eq!(links[1].url, engineer);
            assert_eq!(&text[links[1].range.end..], format!("{shown}?"));
        }
    }

    #[test]
    fn a_chip_reads_as_its_title_and_links_to_its_document() {
        let document = DocumentId::new();
        let markdown = format!("Summarise [[koru://doc/{document}]] please");
        let titles = HashMap::from([(document, "Budget 2026".to_owned())]);

        let (text, links) = titled(&markdown, &titles, "Document");

        assert_eq!(text, "Summarise Budget 2026 please");
        assert_eq!(&text[links[0].range.clone()], "Budget 2026");
        assert_eq!(links[0].url, format!("koru://doc/{document}"));
        assert_eq!(documents(&markdown), vec![document]);
    }

    #[test]
    fn an_unknown_title_reads_as_the_fallback_until_it_arrives() {
        let document = DocumentId::new();
        let markdown = format!("[[koru://doc/{document}]]");
        let (text, links) = titled(&markdown, &HashMap::new(), "Document");
        assert_eq!(text, "Document");
        assert_eq!(links[0].range, 0..8);
    }

    #[test]
    fn plain_text_and_other_brackets_are_left_alone() {
        let (text, links) = titled("a [[b]] c", &HashMap::new(), "Document");
        assert_eq!(text, "a [[b]] c");
        assert!(links.is_empty());
    }

    /// A mentioned Bot reads as its current name; one the host no longer
    /// names reads as the name its link carried; one with no name reads as
    /// the fallback word. Never the id, and never a link.
    #[test]
    fn bot_mention_in_a_sent_message_reads_as_a_name_never_an_id() {
        let known: uuid::Uuid = "0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11".parse().unwrap();
        let gone: uuid::Uuid = "7c1d2e3f-4a5b-4c6d-8e7f-901a2b3c4d5e".parse().unwrap();
        let bare: uuid::Uuid = "5d6e7f80-1a2b-4c3d-9e4f-a1b2c3d4e5f6".parse().unwrap();
        let document = DocumentId::new();
        let markdown = format!(
            "Ask [[{}]] and [[{}]] and [[koru://bot/{bare}]] about [[koru://doc/{document}]]",
            koru_link::bot_link(known, "CFO"),
            koru_link::bot_link(gone, "Old Legal"),
        );
        // The host renamed the first since it was sent.
        let names = HashMap::from([(known, "Finance".to_owned())]);

        let read = mentions_named(&markdown, &names, "Bot");
        assert_eq!(
            read,
            format!("Ask @Finance and @Old Legal and @Bot about [[koru://doc/{document}]]")
        );
        for id in [known, gone, bare] {
            assert!(!read.contains(&id.to_string()));
        }
        assert!(!read.contains("koru://bot"));

        // Then the documents are titled as they always were, and the
        // mention is words: the only link is the document's.
        let titles = HashMap::from([(document, "Budget".to_owned())]);
        let (text, links) = titled(&read, &titles, "Document");
        assert_eq!(text, "Ask @Finance and @Old Legal and @Bot about Budget");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, format!("koru://doc/{document}"));

        // A message that mentions nobody is returned as it was.
        let plain = format!("see [[koru://doc/{document}]] and [[not a link]]");
        assert_eq!(mentions_named(&plain, &names, "Bot"), plain);
    }

    #[test]
    fn a_sent_chip_reserves_an_icon_and_keeps_the_document_link() {
        let document = DocumentId::new();
        let markdown = format!("[[koru://doc/{document}]] review");
        let titles = HashMap::from([(document, "Top Priorities".to_owned())]);
        let (text, links) = titled_for_message(&markdown, &titles, "Document");
        assert_eq!(text, format!("{CHIP_LEAD}Top Priorities review"));
        assert_eq!(
            &text[links[0].range.clone()],
            format!("{CHIP_LEAD}Top Priorities")
        );
        assert_eq!(links[0].url, format!("koru://doc/{document}"));
    }

    #[test]
    fn assistant_documents_collects_wrapped_markdown_angle_and_bare_links_once() {
        let a = DocumentId::new();
        let b = DocumentId::new();
        let c = DocumentId::new();
        let d = DocumentId::new();
        let code_doc = DocumentId::new();
        let markdown = format!(
            "Your briefing is ready: [[koru://doc/{a}]]\n\
             Also see [Budget Q4](koru://doc/{b}), <koru://doc/{c}>, and koru://doc/{d}.\n\
             Repeat: [[koru://doc/{a}]].\n\
             Inline code `[[koru://doc/{code_doc}]]` stays ignored.\n\
             ```\n[[koru://doc/{code_doc}]]\n```"
        );
        assert_eq!(
            assistant_documents(&markdown),
            vec![
                AssistantDocRef {
                    document: a,
                    label: None
                },
                AssistantDocRef {
                    document: b,
                    label: Some("Budget Q4".to_owned())
                },
                AssistantDocRef {
                    document: c,
                    label: None
                },
                AssistantDocRef {
                    document: d,
                    label: None
                },
            ]
        );
    }

    #[test]
    fn reply_mentions_are_names_in_prose_and_literal_in_code() {
        let id = uuid::Uuid::new_v4();
        let a = format!("[[{}]]", koru_link::bot_link(id, "Tres"));
        let b = format!("[[{}]]", koru_link::bot_link(uuid::Uuid::new_v4(), "Koru"));
        let reply = format!("{a} please ask {b}. `{a}`\n```\n{b}\n```");
        assert_eq!(
            rewrite_assistant_doc_links(&reply, &HashMap::new(), "Document", true),
            format!("@Tres please ask @Koru. `{a}`\n```\n{b}\n```")
        );
        let tricky = format!("[[{}]]", koru_link::bot_link(id, "[test](url)"));
        assert_eq!(reply_mentions(&tricky), r"@\[test\](url)");
    }

    #[test]
    fn assistant_doc_links_rewrite_inline_and_strip_standalone_blocks() {
        let doc = DocumentId::new();
        let titles = HashMap::from([(doc, "Launch-Day [Brief]".to_owned())]);

        let inline = format!("Your briefing is ready: [[koru://doc/{doc}]]");
        assert_eq!(
            rewrite_assistant_doc_links(&inline, &titles, "Document", true),
            format!("Your briefing is ready: [Launch-Day \\[Brief\\]](koru://doc/{doc})")
        );

        let bare = format!("See koru://doc/{doc}.");
        assert_eq!(
            rewrite_assistant_doc_links(&bare, &titles, "Document", true),
            format!("See [Launch-Day \\[Brief\\]](koru://doc/{doc}).")
        );

        let custom = format!("Open [the briefing](koru://doc/{doc}) first.");
        assert_eq!(
            rewrite_assistant_doc_links(&custom, &titles, "Document", true),
            custom
        );

        let raw_label = format!("Open [koru://doc/{doc}](koru://doc/{doc}) first.");
        assert_eq!(
            rewrite_assistant_doc_links(&raw_label, &titles, "Document", true),
            format!("Open [Launch-Day \\[Brief\\]](koru://doc/{doc}) first.")
        );

        let standalone = format!("  [[koru://doc/{doc}]]  ");
        assert_eq!(
            rewrite_assistant_doc_links(&standalone, &titles, "Document", true),
            ""
        );
        assert_eq!(
            rewrite_assistant_doc_links(&standalone, &titles, "Document", false),
            format!("  [Launch-Day \\[Brief\\]](koru://doc/{doc})  ")
        );

        let in_code = format!("`[[koru://doc/{doc}]]`");
        assert_eq!(
            rewrite_assistant_doc_links(&in_code, &titles, "Document", true),
            in_code
        );
    }

    #[test]
    fn command_and_skill_chips_render_with_lead_in_messages_and_readable_text_elsewhere() {
        let markdown = r"Ok, [[koru://command/draft-technical]] and [[koru://skill/review-pr]] (literal \[[koru://command/draft-technical]])";
        let command_titles = HashMap::from([("review-pr".to_owned(), "Review PR".to_owned())]);

        let (display, links) = titled_for_message_with_commands(
            markdown,
            &HashMap::new(),
            &command_titles,
            "Document",
        );
        assert_eq!(
            display,
            format!(
                "Ok, {CHIP_LEAD}draft-technical and {CHIP_LEAD}Review PR (literal [[koru://command/draft-technical]])"
            )
        );
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].url, "koru://command/draft-technical");
        assert_eq!(
            &display[links[0].range.clone()],
            format!("{CHIP_LEAD}draft-technical")
        );
        assert!(!is_interactive(&links[0]));
        assert_eq!(links[1].url, "koru://skill/review-pr");
        assert_eq!(
            &display[links[1].range.clone()],
            format!("{CHIP_LEAD}Review PR")
        );
        assert!(!is_interactive(&links[1]));

        let (plain, plain_links) = titled(markdown, &HashMap::new(), "Document");
        assert_eq!(
            plain,
            "Ok, /draft-technical and $review-pr (literal [[koru://command/draft-technical]])"
        );
        assert!(plain_links.is_empty());

        let (unescaped_only, no_links) = titled_for_message(
            r"Literal \[[koru://command/foo]]",
            &HashMap::new(),
            "Document",
        );
        assert_eq!(unescaped_only, "Literal [[koru://command/foo]]");
        assert!(no_links.is_empty());
    }
}
