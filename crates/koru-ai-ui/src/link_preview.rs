// SPDX-License-Identifier: MPL-2.0

//! **A web link shows the page it leads to** (Steven, 2026-11-27: "show
//! the links in chats similar to what chatgpt and grok do … the og title or
//! the html title … and on hover, they show the og card").
//!
//! In a finished reply, a bare address reads as its page's title, with the
//! site's icon before it; a link the reply wrote in its own words keeps
//! them and gains the icon. Resting on either shows the link's card with
//! the page's picture, title, description and site above its address.
//!
//! **Fetched from this computer, once.** Each page is read on a worker
//! thread the first time a reply shows it — its `<head>` only, at most
//! [`MAX_PAGE_BYTES`] — and kept for the rest of the session in one cache
//! every chat shares. The linked site sees this computer ask, which is why
//! the host can turn previews off ([`crate::ChatSurface::set_link_previews`]);
//! off, nothing is fetched and links read as written.
//!
//! **Never inside the network.** `localhost`, a private, loopback or
//! link-local address — written, resolved to, or redirected to — is never
//! asked: a reply cannot make this computer probe its own network.
//!
//! The rewrite happens in the reply's Markdown before it is laid out, as
//! [`crate::file_citations`] does: what is laid out, hit, selected and
//! copied is ordinary link text, and the layout cache lays a block out
//! again when its title arrives because its Markdown changed.

use std::borrow::Cow;
use std::collections::HashMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Nonbreaking spaces that hold a link's icon's room in its text: the icon
/// at its start, then a gap before the title (Steven, 2026-12-01: "Add
/// spacing between the icon and the title").
pub(crate) const LEAD: &str = "\u{00a0}\u{00a0}\u{00a0}\u{00a0}\u{00a0}";

/// The most of a page read for its preview: its head is near the top.
const MAX_PAGE_BYTES: u64 = 512 * 1024;
/// The longest title kept, in characters.
const MAX_TITLE: usize = 200;
/// The longest description kept, in characters.
const MAX_DESCRIPTION: usize = 400;
/// The most pages kept before the oldest answers are let go.
const MAX_ENTRIES: usize = 2_048;

/// What a page says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Preview {
    /// `og:title`, else `twitter:title`, else `<title>`.
    pub title: Option<String>,
    /// `og:description`, else `twitter:description`, else `description`.
    pub description: Option<String>,
    /// `og:site_name`, else the host without `www.`.
    pub site: String,
    /// `og:image`, else `twitter:image`, as an absolute address.
    pub image: Option<String>,
    /// The page's icon, else the site's `/favicon.ico`.
    pub icon: Option<String>,
}

/// Result of looking up a web address in the preview cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    /// Page `<head>` fetch is in flight: reserve the icon slot with a
    /// placeholder so the link does not jump when metadata arrives.
    Pending,
    /// Page metadata arrived.
    Ready(Preview),
    /// Public page fetch failed. Keep the original link without an icon.
    Failed,
    /// Not fetched (non-web, local/private address, or uncached under test):
    /// leave the link as written.
    Skipped,
}

impl Lookup {
    fn reserves_icon(&self) -> bool {
        matches!(
            self,
            Self::Pending | Self::Ready(Preview { icon: Some(_), .. })
        )
    }
}

enum Entry {
    Pending,
    Ready(Preview),
    Failed,
    Skipped,
}

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// How many answers have arrived: a chat that laid its replies out with an
/// older count lays them out again.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// **The page's preview status**, starting the background fetch on first sight
/// of a public web address.
pub(crate) fn lookup_status(url: &str) -> Lookup {
    let Ok(mut entries) = cache().lock() else {
        return Lookup::Skipped;
    };
    match entries.get(url) {
        Some(Entry::Ready(preview)) => return Lookup::Ready(preview.clone()),
        Some(Entry::Pending) => return Lookup::Pending,
        Some(Entry::Failed) => return Lookup::Failed,
        Some(Entry::Skipped) => return Lookup::Skipped,
        None => {}
    }
    // Under test nothing goes on the network: what a test wants is put in
    // the cache ([`insert_for_test`], [`insert_pending_for_test`],
    // [`insert_failed_for_test`]).
    if cfg!(test) || !is_web(url) {
        return Lookup::Skipped;
    }
    // Private, local and malformed addresses are never probed and never get a
    // placeholder icon slot.
    if !reqwest::Url::parse(url).is_ok_and(|parsed| allowed(&parsed)) {
        if entries.len() >= MAX_ENTRIES {
            entries.retain(|_, entry| matches!(entry, Entry::Pending));
        }
        entries.insert(url.to_owned(), Entry::Skipped);
        return Lookup::Skipped;
    }
    if entries.len() >= MAX_ENTRIES {
        entries.retain(|_, entry| matches!(entry, Entry::Pending));
    }
    entries.insert(url.to_owned(), Entry::Pending);
    drop(entries);
    let owned = url.to_owned();
    let spawned = std::thread::Builder::new()
        .name("koru-link-preview".into())
        .spawn(move || {
            let entry = match fetch(&owned) {
                Ok(preview) => Entry::Ready(preview),
                Err(error) => {
                    tracing::debug!(target: "koru_ai::ui", %error, "link preview not read");
                    Entry::Failed
                }
            };
            if let Ok(mut cache) = cache().lock() {
                cache.insert(owned, entry);
            }
            GENERATION.fetch_add(1, Ordering::AcqRel);
        });
    if spawned.is_err() {
        if let Ok(mut cache) = cache().lock() {
            cache.insert(url.to_owned(), Entry::Failed);
        }
        return Lookup::Failed;
    }
    Lookup::Pending
}

/// **The page's preview, once it has arrived** — and the first time it is
/// asked for, the fetch starts. `None` while it is on its way, and for a
/// page that has none or could not be read.
pub(crate) fn lookup(url: &str) -> Option<Preview> {
    match lookup_status(url) {
        Lookup::Ready(preview) => Some(preview),
        Lookup::Pending | Lookup::Failed | Lookup::Skipped => None,
    }
}

/// Whether a page is on its way.
pub(crate) fn pending() -> bool {
    cache().lock().is_ok_and(|entries| {
        entries
            .values()
            .any(|entry| matches!(entry, Entry::Pending))
    })
}

#[cfg(test)]
pub(crate) fn insert_for_test(url: &str, preview: Preview) {
    cache()
        .lock()
        .unwrap()
        .insert(url.to_owned(), Entry::Ready(preview));
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

#[cfg(test)]
pub(crate) fn insert_pending_for_test(url: &str) {
    cache()
        .lock()
        .unwrap()
        .insert(url.to_owned(), Entry::Pending);
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

#[cfg(test)]
pub(crate) fn insert_failed_for_test(url: &str) {
    cache()
        .lock()
        .unwrap()
        .insert(url.to_owned(), Entry::Failed);
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

fn is_web(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

// ------------------------------------------------------------ the fetch

/// Read `url`'s head and what it says about the page.
fn fetch(url: &str) -> Result<Preview, String> {
    use std::io::Read;
    let parsed = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
    if !allowed(&parsed) {
        return Err("not a public web address".into());
    }
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .user_agent("Mozilla/5.0 (compatible; Koru link preview)")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("too many redirects")
            } else if allowed(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(parsed)
        .header(
            reqwest::header::ACCEPT,
            "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5",
        )
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let page = response.url().clone();
    let html = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|kind| kind.contains("html"));
    if !html {
        // A file, a picture: no head to read, only the site it is on.
        return Ok(Preview {
            site: site_of(&page),
            icon: favicon(&page),
            ..Preview::default()
        });
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_PAGE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(read_head(&String::from_utf8_lossy(&bytes), &page))
}

/// Whether `url` may be asked: the web, never this computer or its
/// network — by name, by address, or by what its name resolves to.
fn allowed(url: &reqwest::Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return public(ip);
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if !name.contains('.')
        || [".localhost", ".local", ".internal", ".lan", ".home.arpa"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
    {
        return false;
    }
    // Under test the name is not looked up.
    if cfg!(test) {
        return true;
    }
    let port = url.port_or_known_default().unwrap_or(443);
    match (name.as_str(), port).to_socket_addrs() {
        Ok(addresses) => {
            let addresses: Vec<_> = addresses.collect();
            !addresses.is_empty() && addresses.iter().all(|a| public(a.ip()))
        }
        Err(_) => false,
    }
}

/// Whether `ip` is on the public internet.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                // Shared address space (carrier-grade NAT), 100.64/10.
                || (a == 100 && (64..128).contains(&b))
                || a == 0)
        }
        IpAddr::V6(ip) => {
            if let Some(v4) = ip.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            let first = ip.segments()[0];
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                // Unique local, fc00::/7.
                || (first & 0xfe00) == 0xfc00
                // Link-local, fe80::/10.
                || (first & 0xffc0) == 0xfe80)
        }
    }
}

fn site_of(page: &reqwest::Url) -> String {
    let host = page.host_str().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

fn favicon(page: &reqwest::Url) -> Option<String> {
    page.join("/favicon.ico").ok().map(String::from)
}

// ------------------------------------------------------------ the head

/// **What a page's head says about it**: its title, description, site,
/// picture and icon, relative addresses read against `page`.
pub(crate) fn read_head(html: &str, page: &reqwest::Url) -> Preview {
    let lower = html.to_ascii_lowercase();
    let head = &html[..lower.find("</head").unwrap_or(html.len())];
    let mut meta: HashMap<String, String> = HashMap::new();
    let mut icons: Vec<(String, String, String)> = Vec::new();
    let mut title = None;
    let mut at = 0;
    while let Some(open) = head[at..].find('<') {
        let start = at + open + 1;
        let Some(close) = head[start..].find('>') else {
            break;
        };
        let tag = &head[start..start + close];
        at = start + close + 1;
        let name_end = tag
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(tag.len());
        let name = tag[..name_end].to_ascii_lowercase();
        match name.as_str() {
            "meta" => {
                let attrs = attributes(&tag[name_end..]);
                let key = attrs
                    .get("property")
                    .or_else(|| attrs.get("name"))
                    .map(|key| key.to_ascii_lowercase());
                if let (Some(key), Some(content)) = (key, attrs.get("content")) {
                    meta.entry(key).or_insert_with(|| content.clone());
                }
            }
            "link" => {
                let attrs = attributes(&tag[name_end..]);
                if let (Some(rel), Some(href)) = (attrs.get("rel"), attrs.get("href")) {
                    icons.push((
                        rel.to_ascii_lowercase(),
                        href.clone(),
                        attrs.get("type").cloned().unwrap_or_default(),
                    ));
                }
            }
            "title" if title.is_none() => {
                let rest = &head[at..];
                let end = rest
                    .to_ascii_lowercase()
                    .find("</title")
                    .unwrap_or(rest.len());
                title = Some(rest[..end].to_owned());
            }
            "script" | "style" => {
                // Their insides are not tags.
                let end = format!("</{name}");
                at += head[at..].to_ascii_lowercase().find(&end).unwrap_or(0);
            }
            _ => {}
        }
    }
    let text = |keys: &[&str], limit: usize| {
        keys.iter()
            .find_map(|key| meta.get(*key))
            .map(|value| clean(value, limit))
            .filter(|value| !value.is_empty())
    };
    let address = |value: &str| {
        page.join(&decode(value.trim()))
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .map(String::from)
    };
    let icon = icons
        .iter()
        .filter(|(rel, href, kind)| {
            rel.split_ascii_whitespace().any(|word| word == "icon")
                && !href.to_ascii_lowercase().ends_with(".svg")
                && !kind.contains("svg")
        })
        .chain(
            icons
                .iter()
                .filter(|(rel, ..)| rel.contains("apple-touch-icon")),
        )
        .find_map(|(_, href, _)| address(href))
        .or_else(|| favicon(page));
    Preview {
        title: text(&["og:title", "twitter:title"], MAX_TITLE).or_else(|| {
            title
                .map(|title| clean(&title, MAX_TITLE))
                .filter(|title| !title.is_empty())
        }),
        description: text(
            &["og:description", "twitter:description", "description"],
            MAX_DESCRIPTION,
        ),
        site: text(&["og:site_name"], 60).unwrap_or_else(|| site_of(page)),
        image: [
            "og:image",
            "og:image:url",
            "og:image:secure_url",
            "twitter:image",
        ]
        .iter()
        .find_map(|key| meta.get(*key))
        .and_then(|value| address(value)),
        icon,
    }
}

/// A tag's attributes, names lower-cased, values decoded.
fn attributes(tag: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !b"=/>".contains(&bytes[i]) {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = tag[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            out.entry(name).or_insert_with(String::new);
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let quote = bytes[i];
            let start = i + 1;
            let end = tag[start..]
                .bytes()
                .position(|byte| byte == quote)
                .map_or(tag.len(), |end| start + end);
            i = end + 1;
            &tag[start..end]
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &tag[start..i]
        };
        out.entry(name).or_insert_with(|| decode(value));
    }
    out
}

/// Character references decoded: the named few a head uses, and numbers.
fn decode(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find(';').filter(|end| *end <= 10);
        let decoded = end.and_then(|end| {
            let name = &after[..end];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "hellip" => Some('…'),
                "rsquo" => Some('’'),
                "lsquo" => Some('‘'),
                "rdquo" => Some('”'),
                "ldquo" => Some('“'),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|n| n.parse().ok()))
                    .and_then(char::from_u32),
            }?;
            Some((ch, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Decoded, on one line, its runs of space one space, at most `limit`
/// characters.
fn clean(text: &str, limit: usize) -> String {
    let decoded = decode(text);
    let one_line = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= limit {
        return one_line;
    }
    let mut cut: String = one_line.chars().take(limit.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

// ------------------------------------------------------------ the rewrite

/// Only reserve space where an icon can be painted. Tables draw cell text
/// separately from chat's inline decorations. A failed download belongs
/// to this chat's image cache, while page titles are shared across chats.
pub(super) fn for_display<'a>(
    markdown: &'a str,
    images: &HashMap<String, super::ImageLoad>,
) -> Cow<'a, str> {
    let mut table = None;
    project(markdown, &mut |url| {
        let status = lookup_status(url);
        if !status.reserves_icon() {
            return status;
        }
        let table = *table.get_or_insert_with(|| {
            markdown.contains('|')
                && matches!(
                    koru_import_markdown::parse(markdown).first(),
                    Some(koru_import_markdown::Block::Table(_))
                )
        });
        match status {
            Lookup::Pending if table => Lookup::Skipped,
            Lookup::Ready(mut preview) => {
                preview.icon = preview.icon.filter(|icon| {
                    !table && is_web(icon) && !images.get(icon).is_some_and(|image| image.failed)
                });
                Lookup::Ready(preview)
            }
            other => other,
        }
    })
}

/// A finished reply's Markdown with its web links titled. Code and skipped
/// addresses are left alone. Only loading and available icons need a lead.
fn project<'a>(markdown: &'a str, lookup: &mut dyn FnMut(&str) -> Lookup) -> Cow<'a, str> {
    if !markdown.contains("http://") && !markdown.contains("https://") {
        return Cow::Borrowed(markdown);
    }
    let mut out = String::with_capacity(markdown.len() + 64);
    let mut fenced = false;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            out.push_str(line);
        } else if fenced
            || line.starts_with("    ")
            || line.starts_with('\t')
            || reference_definition(trimmed)
        {
            out.push_str(line);
        } else {
            project_line(line, lookup, &mut out);
        }
    }
    if out == markdown {
        Cow::Borrowed(markdown)
    } else {
        Cow::Owned(out)
    }
}

/// `[label]: https://…`, a link's address kept apart.
fn reference_definition(line: &str) -> bool {
    line.starts_with('[') && line.find("]:").is_some()
}

/// A line outside code blocks: its code spans copied, its prose titled.
fn project_line(line: &str, lookup: &mut dyn FnMut(&str) -> Lookup, out: &mut String) {
    let mut rest = line;
    while let Some(tick) = rest.find('`') {
        project_prose(&rest[..tick], lookup, out);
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
                return;
            }
        }
    }
    project_prose(rest, lookup, out);
}

/// Prose: written links gain their icon's room, bare addresses their title.
fn project_prose(text: &str, lookup: &mut dyn FnMut(&str) -> Lookup, out: &mut String) {
    let mut at = 0;
    let mut copied = 0;
    while at < text.len() {
        let rest = &text[at..];
        // `[words](https://…)`, not a picture's `![…](…)`.
        // A picture's `![…](…)` is passed over whole.
        if rest.starts_with('[')
            && let Some((words, url, len)) = written_link(rest)
        {
            if !text[..at].ends_with('!')
                && is_web(url)
                && !words.trim_start().starts_with("![")
                && !words.starts_with(LEAD)
                && lookup(url).reserves_icon()
            {
                out.push_str(&text[copied..at]);
                out.push('[');
                out.push_str(LEAD);
                out.push_str(&rest[1..len]);
                copied = at + len;
            }
            at += len;
            continue;
        }
        // `<https://…>`.
        if rest.starts_with('<')
            && let Some(end) = rest.find('>')
            && is_web(&rest[1..end])
            && !rest[1..end].contains(char::is_whitespace)
        {
            let url = &rest[1..end];
            let status = lookup(url);
            if matches!(status, Lookup::Ready(_) | Lookup::Pending) {
                out.push_str(&text[copied..at]);
                push_link(out, &status, url);
                copied = at + end + 1;
            }
            at += end + 1;
            continue;
        }
        // A bare address, at a word's start.
        let starts_word = text[..at]
            .chars()
            .next_back()
            .is_none_or(|before| before.is_whitespace() || "(*_\"'".contains(before));
        if starts_word
            && (rest.starts_with("https://") || rest.starts_with("http://"))
            && let Some(found) = koru_markdown::bare_links(rest, &[]).into_iter().next()
            && found.range.start == 0
        {
            let len = found.range.end;
            let status = lookup(&found.url);
            if matches!(status, Lookup::Ready(_) | Lookup::Pending) {
                out.push_str(&text[copied..at]);
                push_link(out, &status, &found.url);
                copied = at + len;
            }
            at += len;
            continue;
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
    out.push_str(&text[copied..]);
}

/// `[words](url …)` at the start of `text`: its words, its address and its
/// length.
fn written_link(text: &str) -> Option<(&str, &str, usize)> {
    let mut depth = 0usize;
    let mut close = None;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let after = &text[close + 1..];
    let destination = after.strip_prefix('(')?;
    let mut depth = 1usize;
    let mut end = None;
    for (index, ch) in destination.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let url = destination[..end]
        .split_whitespace()
        .next()?
        .trim_start_matches('<')
        .trim_end_matches('>');
    Some((&text[1..close], url, close + 1 + 1 + end + 1))
}

/// A titled link, escaping Markdown in the page title.
fn push_link(out: &mut String, status: &Lookup, url: &str) {
    let title = match status {
        Lookup::Ready(preview) => preview.title.as_deref().unwrap_or(url),
        _ => url,
    };
    out.push('[');
    if status.reserves_icon() {
        out.push_str(LEAD);
    }
    for ch in title.chars() {
        if "\\`*_[]<>#|~".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push_str("](");
    // An address with a space or a parenthesis it does not close is held
    // in angle brackets.
    if url.contains(' ') || url.matches('(').count() != url.matches(')').count() {
        out.push('<');
        out.push_str(url);
        out.push('>');
    } else {
        out.push_str(url);
    }
    out.push(')');
}

#[cfg(test)]
mod tests;
