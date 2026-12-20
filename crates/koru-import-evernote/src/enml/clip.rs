// SPDX-License-Identifier: MPL-2.0

//! **A clipped web page is kept as a page, not turned into a note.**
//!
//! The export has no file for a clipped page. The page is markup inside the
//! note: nested `div`s and `span`s, each with its own inline style, under one
//! element marked `--en-clipped-content`. Read as a note it loses what made it
//! a page. Its headings are styled `div`s, so they become plain words; its
//! columns are folded into one run of text; its navigation and footer links
//! arrive as if they were content.
//!
//! So that element is written out again as one HTML file that needs nothing
//! else: the markup with its styles, and each picture the note holds placed
//! inside the file. The note gets the file as an attachment where the clip
//! stood. Opening it shows the page as it was clipped.
//!
//! **The file is written, not copied.** Only what was parsed is written back,
//! and it is written under these rules:
//!
//! - An element that can run code or load something is left out with
//!   everything in it ([`LEFT_OUT`]).
//! - An attribute that names a handler (`on…`) is left out. An address is kept
//!   only when it is a web address, a mail address or a place in the page.
//! - The page's own policy line allows styles written in the page and
//!   pictures held in the page, and nothing else. A browser that opens the
//!   file runs no script and fetches nothing, whatever the markup says.

use base64::Engine as _;

use super::{EnmlElement, EnmlNode, is_web_address};

/// The style property that marks an element as a clipped page.
const CLIPPED: &str = "--en-clipped-content";
/// The style property that holds the address the page was clipped from.
const CLIPPED_FROM: &str = "--en-clipped-source-url";

/// The most picture data, before encoding, that one page's file may hold. A
/// picture that does not fit stays out of the file and is listed in the note
/// as an attachment, where every picture of the clip used to be.
pub(super) const PICTURE_BUDGET: u64 = 32 * 1024 * 1024;

/// What a browser is told about the file before anything else in it.
const POLICY: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'";

/// Elements that run code, load something or change how addresses are read.
/// None is valid in a note; one that is there anyway is left out whole.
const LEFT_OUT: &[&str] = &[
    "script", "iframe", "frame", "frameset", "object", "embed", "applet", "link", "meta", "base",
    "style", "title", "head", "noscript", "template",
];

/// Elements that have no end tag in HTML.
const VOID: &[&str] = &[
    "area", "br", "col", "hr", "img", "input", "source", "track", "wbr",
];

/// The longest file name stem made from a note's title.
const MAX_STEM: usize = 80;

/// Whether `element` is a clipped page.
pub(super) fn is_clip(element: &EnmlElement) -> bool {
    element.style_value(CLIPPED).is_some()
}

/// The address a clipped page was taken from, when the clip names one that
/// is a web address.
pub(super) fn clipped_from(element: &EnmlElement) -> Option<String> {
    // The value is an address, so it holds colons and may hold semicolons.
    // Everything after the property's name up to the next `--en-` property
    // is the address.
    let style = element.attribute("style")?;
    let at = style.find(CLIPPED_FROM)?;
    let rest = style[at + CLIPPED_FROM.len()..]
        .trim_start()
        .strip_prefix(':')?;
    let end = rest.find("; --en-").or_else(|| rest.find(";--en-"));
    let address = rest[..end.unwrap_or(rest.len())]
        .trim()
        .trim_end_matches(';')
        .trim();
    (is_web_address(address) && !address.contains(char::is_whitespace)).then(|| address.to_owned())
}

/// A picture of the note, by the hash the markup names it with.
pub(super) struct Picture {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// What stands in the page where the note names a resource.
pub(super) enum Held {
    /// A picture, placed inside the file.
    Picture(Picture),
    /// Something the file does not hold: another kind of file, a picture too
    /// large for the page, or a resource the export does not have. The name
    /// is shown in its place when there is one.
    Elsewhere(Option<String>),
}

/// One clipped page as a whole HTML file.
///
/// `resource` is asked for each `en-media` the page names, with its hash in
/// lower case.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn page(
    title: &str,
    from: Option<&str>,
    clip: &EnmlElement,
    resource: &mut dyn FnMut(&str) -> Held,
) -> Vec<u8> {
    let mut missing = Vec::new();
    page_with_missing(title, from, clip, &mut missing, resource)
}

/// One clipped page as a whole HTML file, recording details for each
/// `en-media` reference whose resource was absent from the Evernote export.
pub(super) fn page_with_missing(
    title: &str,
    from: Option<&str>,
    clip: &EnmlElement,
    missing: &mut Vec<Option<String>>,
    resource: &mut dyn FnMut(&str) -> Held,
) -> Vec<u8> {
    let mut html = String::with_capacity(64 * 1024);
    html.push_str("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str("<meta http-equiv=\"Content-Security-Policy\" content=\"");
    html.push_str(POLICY);
    html.push_str(
        "\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n",
    );
    html.push_str("<title>");
    push_text(&mut html, title);
    html.push_str("</title>\n</head>\n<body>\n");
    if let Some(from) = from {
        html.push_str(
            "<p style=\"font: 13px sans-serif; color: #555; margin: 0 0 16px; \
             padding: 0 0 8px; border-bottom: 1px solid #ddd;\">Clipped from <a href=\"",
        );
        push_attribute(&mut html, from);
        html.push_str("\">");
        push_text(&mut html, from);
        html.push_str("</a></p>\n");
    }
    // The clip's own element is written too: its style is the page's.
    write_element(&mut html, clip, missing, resource);
    html.push_str("\n</body>\n</html>\n");
    html.into_bytes()
}

/// The name of the file a clip is kept as, from the note's title.
pub(super) fn filename(title: &str, note_ordinal: usize, clip_ordinal: usize) -> String {
    let mut stem = String::new();
    let mut gap = false;
    for character in title.chars() {
        if character.is_whitespace() {
            gap = !stem.is_empty();
            continue;
        }
        if character.is_control() || r#"\/:*?"<>|"#.contains(character) {
            continue;
        }
        if stem.chars().count() >= MAX_STEM {
            break;
        }
        if gap {
            stem.push(' ');
            gap = false;
        }
        stem.push(character);
    }
    let stem = stem.trim_matches(|character: char| character == '.' || character == ' ');
    if stem.is_empty() {
        return format!("web-clip-{}-{}.html", note_ordinal + 1, clip_ordinal + 1);
    }
    match clip_ordinal {
        0 => format!("{stem}.html"),
        nth => format!("{stem} ({}).html", nth + 1),
    }
}

fn write_nodes(
    html: &mut String,
    nodes: &[EnmlNode],
    missing: &mut Vec<Option<String>>,
    resource: &mut dyn FnMut(&str) -> Held,
) {
    for node in nodes {
        match node {
            EnmlNode::Text(text) => push_text(html, text),
            EnmlNode::Element(element) => write_element(html, element, missing, resource),
        }
    }
}

fn write_element(
    html: &mut String,
    element: &EnmlElement,
    missing: &mut Vec<Option<String>>,
    resource: &mut dyn FnMut(&str) -> Held,
) {
    let name = element.name.as_str();
    if LEFT_OUT.contains(&name) || !is_name(name) {
        return;
    }
    match name {
        "en-media" => return write_media(html, element, missing, resource),
        "en-todo" => {
            html.push_str("<input type=\"checkbox\" disabled");
            if super::todo_checked(element) {
                html.push_str(" checked");
            }
            html.push('>');
            return;
        }
        "en-crypt" => {
            html.push_str("<span>");
            push_text(html, super::ENCRYPTED_PLACEHOLDER);
            html.push_str("</span>");
            return;
        }
        _ => {}
    }
    // The note's root is not an HTML element; as part of a page it is a box.
    let name = if name == "en-note" { "div" } else { name };
    html.push('<');
    html.push_str(name);
    for (key, value) in &element.attributes {
        if kept_attribute(name, key, value) {
            push_pair(html, key, value);
        }
    }
    html.push('>');
    if VOID.contains(&name) {
        return;
    }
    write_nodes(html, &element.children, missing, resource);
    html.push_str("</");
    html.push_str(name);
    html.push('>');
}

fn write_media(
    html: &mut String,
    element: &EnmlElement,
    missing: &mut Vec<Option<String>>,
    resource: &mut dyn FnMut(&str) -> Held,
) {
    let held = match element.attribute("hash") {
        Some(hash) => resource(&hash.trim().to_ascii_lowercase()),
        None => Held::Elsewhere(None),
    };
    match held {
        Held::Picture(picture) => {
            html.push_str("<img src=\"data:");
            push_attribute(html, &picture.mime);
            html.push_str(";base64,");
            base64::engine::general_purpose::STANDARD.encode_string(&picture.bytes, html);
            html.push('"');
            for (key, value) in &element.attributes {
                if matches!(
                    key.as_str(),
                    "style" | "width" | "height" | "alt" | "title" | "class" | "align"
                ) {
                    push_pair(html, key, value);
                }
            }
            html.push('>');
        }
        Held::Elsewhere(Some(name)) => {
            html.push_str("<span style=\"color: #777;\">[");
            push_text(html, &name);
            html.push_str("]</span>");
        }
        Held::Elsewhere(None) => {
            let detail = super::media_detail(element);
            let label = super::missing_placeholder(detail.as_deref());
            missing.push(detail);
            html.push_str("<span style=\"color: #777;\">[");
            push_text(html, &label);
            html.push_str("]</span>");
        }
    }
}

/// Whether an element or attribute name is one that can be written as it is.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.starts_with(|first: char| first.is_ascii_alphabetic())
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
}

fn kept_attribute(element: &str, key: &str, value: &str) -> bool {
    if !is_name(key) || key.starts_with("on") {
        return false;
    }
    match key {
        // A list of addresses to fetch, and ways to send something somewhere.
        "srcset" | "action" | "formaction" | "ping" | "background" | "poster" | "data"
        | "manifest" | "integrity" | "nonce" => false,
        "href" => {
            let value = value.trim();
            value.starts_with('#')
                || is_web_address(value)
                || value
                    .get(..7)
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
        }
        // A picture that is in the markup is kept. One that is only an
        // address is kept as that address, which the policy line stops a
        // browser from fetching; its `alt` is what a reader sees.
        "src" => {
            let value = value.trim();
            is_web_address(value)
                || (element == "img"
                    && value
                        .get(..11)
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:image/")))
        }
        _ => true,
    }
}

fn push_pair(html: &mut String, key: &str, value: &str) {
    html.push(' ');
    html.push_str(key);
    html.push_str("=\"");
    push_attribute(html, value);
    html.push('"');
}

fn push_text(html: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            other => html.push(other),
        }
    }
}

fn push_attribute(html: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            other => html.push(other),
        }
    }
}

#[cfg(test)]
mod tests;
