// SPDX-License-Identifier: MPL-2.0

//! **The reader's web entry** (D29): Markdown from a web page, built into a
//! document with no way to this computer's disk.
//!
//! The file entries understand a picture's address as embedded data or as a
//! file beside the Markdown file, and read the second from the disk. Web
//! Markdown must never reach that: an address such as `../../something` in a
//! page would be read from the person's own disk into the clip. So this entry
//! takes no path and no media, and builds through the reader's text-only path
//! (`insert_blocks` with no media), which reads nothing but the text. Nothing
//! here calls the disk-reading helpers; the tests count them to prove it.
//!
//! **Every picture address is rewritten before the build.** The browser writes
//! each picture as `koru-clip:<index>` and lists its original address apart.
//! An index listed with an `http` or `https` address becomes a link to that
//! address. Every other address — a relative path, a file path, `file:`,
//! `data:`, an index nobody listed, an index listed with any other kind of
//! address, a web address written straight into the Markdown — becomes
//! neither a picture nor a link and is kept nowhere in the page, not even as
//! text. Slice 1 keeps no picture, so every one is counted missing; the bytes
//! arrive with slice 2.

use std::collections::BTreeMap;
use std::ops::Range;

use koru_core::node::Node;
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_import::{ImportError, NoProgress};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use crate::{Block, import_failed, insert_blocks, markdown_options, parse_body_with};

/// How the browser writes a picture's address in the Markdown it sends:
/// `koru-clip:` and the picture's index in the picture list.
pub const PICTURE_ADDRESS: &str = "koru-clip:";

/// What became of the pictures the Markdown named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PictureCounts {
    /// Every picture the Markdown wrote, whatever its address.
    pub total: usize,
    /// Those that became a link to their listed address.
    pub linked: usize,
    /// Those not kept as a picture: in slice 1, every one.
    pub missing: usize,
}

/// A page built by [`build_web_document`].
#[derive(Debug)]
pub struct WebDocument {
    /// The page's title, as it was given.
    pub title: String,
    /// The complete document snapshot, as [`crate::build_document_from_text`]
    /// returns it.
    pub snapshot: Vec<u8>,
    pub pictures: PictureCounts,
}

/// Build a page from a web page's Markdown, **reading nothing but the
/// arguments**.
///
/// `pictures` is the picture list as the browser sent it: index to original
/// address. An index may be absent; that picture is unlisted. No warnings are
/// returned because nothing here can warn: with no media, no picture is
/// stored and none can fail to be.
pub fn build_web_document(
    workspace: koru_core::WorkspaceId,
    title: &str,
    markdown: &str,
    pictures: &BTreeMap<u32, String>,
) -> Result<WebDocument, ImportError> {
    let mut counts = PictureCounts::default();
    let mut blocks = parse_body_with(markdown, true);
    blocks.retain_mut(|block| match block {
        Block::Image(image) => {
            counts.total += 1;
            match listed(&image.destination, pictures) {
                Some(address) => {
                    // With no media, `insert_blocks` writes a picture as a link
                    // to its address — now the listed one.
                    image.destination = address.to_owned();
                    counts.linked += 1;
                    true
                }
                None => false,
            }
        }
        Block::Table(source) => {
            *source = rewrite_table(source, pictures, &mut counts);
            true
        }
        _ => true,
    });
    drop_empty_boxes(&mut blocks);
    // No picture is stored on this path, so none is kept.
    counts.missing = counts.total;

    let mut doc = WorkspaceDoc::create(workspace, title).map_err(import_failed)?;
    let root = doc
        .insert(Parent::Root, Node::document(title).map_err(import_failed)?)
        .map_err(import_failed)?;
    insert_blocks(&mut doc, root, blocks, None, &NoProgress)?;
    let snapshot = doc.export_snapshot().map_err(import_failed)?;
    Ok(WebDocument {
        title: title.to_owned(),
        snapshot,
        pictures: counts,
    })
}

/// The listed web address a picture's address stands for, or `None` when it
/// stands for nothing this entry may keep.
fn listed<'a>(address: &str, pictures: &'a BTreeMap<u32, String>) -> Option<&'a str> {
    let index = address.strip_prefix(PICTURE_ADDRESS)?;
    // The index exactly as the browser writes it: digits, no sign, no
    // leading zero.
    if index.is_empty()
        || !index.bytes().all(|byte| byte.is_ascii_digit())
        || (index.len() > 1 && index.starts_with('0'))
    {
        return None;
    }
    let index: u32 = index.parse().ok()?;
    pictures
        .get(&index)
        .map(String::as_str)
        .filter(|address| is_web_address(address))
}

/// An `http` or `https` address with something after the scheme, and no
/// space or control character anywhere in it.
pub(crate) fn is_web_address(address: &str) -> bool {
    let rest = ["https://", "http://"].into_iter().find_map(|scheme| {
        address
            .get(..scheme.len())
            .filter(|head| head.eq_ignore_ascii_case(scheme))
            .map(|_| &address[scheme.len()..])
    });
    rest.is_some_and(|rest| {
        !rest.is_empty()
            && !rest.starts_with('/')
            && !address.chars().any(|c| c.is_whitespace() || c.is_control())
    })
}

/// A table keeps its Markdown source, so its pictures are rewritten in the
/// source: a listed one becomes a Markdown link to its address, any other is
/// cut out, and a reference definition a picture used goes with it.
fn rewrite_table(
    source: &str,
    pictures: &BTreeMap<u32, String>,
    counts: &mut PictureCounts,
) -> String {
    struct Open {
        range: Range<usize>,
        address: String,
        alt: String,
        nested: usize,
        in_link: bool,
    }
    let parser = Parser::new_ext(source, markdown_options());
    let definitions: Vec<(String, String, Range<usize>)> = parser
        .reference_definitions()
        .iter()
        .map(|(label, definition)| {
            (
                label.to_lowercase(),
                definition.dest.to_string(),
                definition.span.clone(),
            )
        })
        .collect();
    let mut used: Vec<(String, String)> = Vec::new();
    let mut cuts: Vec<(Range<usize>, String)> = Vec::new();
    let mut links = 0usize;
    let mut open: Option<Open> = None;
    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(Tag::Image { dest_url, id, .. }) => {
                if let Some(open) = open.as_mut() {
                    // A picture inside a picture's description goes with it.
                    open.nested += 1;
                    continue;
                }
                used.push((dest_url.to_string(), id.to_lowercase()));
                open = Some(Open {
                    range,
                    address: dest_url.to_string(),
                    alt: String::new(),
                    nested: 0,
                    in_link: links > 0,
                });
            }
            Event::End(TagEnd::Image) => {
                if let Some(inner) = open.as_mut().filter(|open| open.nested > 0) {
                    inner.nested -= 1;
                    continue;
                }
                let Some(picture) = open.take() else {
                    continue;
                };
                counts.total += 1;
                let replacement = match listed(&picture.address, pictures) {
                    // Inside a link a link cannot open, so the description
                    // stays as the outer link's words.
                    Some(_) if picture.in_link => escaped(&picture.alt),
                    Some(address) => {
                        counts.linked += 1;
                        let label = if picture.alt.trim().is_empty() {
                            address
                        } else {
                            picture.alt.as_str()
                        };
                        format!("[{}](<{}>)", escaped(label), encoded(address))
                    }
                    None => String::new(),
                };
                cuts.push((picture.range, replacement));
            }
            Event::Start(Tag::Link { .. }) => links += 1,
            Event::End(TagEnd::Link) => links = links.saturating_sub(1),
            Event::Text(text) | Event::Code(text) => {
                if let Some(open) = open.as_mut() {
                    open.alt.push_str(&text);
                }
            }
            _ => {}
        }
    }
    for (label, address, span) in definitions {
        if used
            .iter()
            .any(|(used_address, used_label)| *used_address == address || *used_label == label)
        {
            cuts.push((span, String::new()));
        }
    }
    if cuts.is_empty() {
        return source.to_owned();
    }
    cuts.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(source.len());
    let mut at = 0usize;
    for (range, replacement) in cuts {
        if range.start < at || range.end > source.len() {
            continue;
        }
        out.push_str(&source[at..range.start]);
        out.push_str(&replacement);
        at = range.end;
    }
    out.push_str(&source[at..]);
    out
}

/// `text` as Markdown that reads as exactly that text: every ASCII
/// punctuation mark escaped, and a line break a space, since a table cell is
/// one line.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
            out.push(c);
        } else if c.is_control() {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// A web address as a `<…>` link destination inside a table cell: the
/// characters that would end the destination or the cell are percent-encoded.
fn encoded(address: &str) -> String {
    let mut out = String::with_capacity(address.len());
    for c in address.chars() {
        if matches!(c, '<' | '>' | '|' | '\\') {
            out.push_str(&format!("%{:02X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// A callout box whose only content was a picture that was dropped would be a
/// node no row shows: it goes too.
fn drop_empty_boxes(blocks: &mut Vec<Block>) {
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    for block in blocks.drain(..) {
        if matches!(block, Block::CalloutEnd)
            && matches!(out.last(), Some(Block::CalloutStart { .. }))
        {
            out.pop();
            continue;
        }
        out.push(block);
    }
    *blocks = out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_reads;
    use koru_core::Kind;
    use koru_core::node::AttrValue;

    /// Every node of a built page, in order: its kind, its text and the
    /// addresses of its links.
    struct Page {
        rows: Vec<(Kind, String, Vec<String>)>,
    }

    impl Page {
        fn of(document: &WebDocument) -> Self {
            let doc = WorkspaceDoc::from_snapshot(&document.snapshot).unwrap();
            let rows = doc
                .walk()
                .unwrap()
                .into_iter()
                .map(|(id, _)| {
                    let node = doc.read(id).unwrap();
                    let links = node
                        .content
                        .attrs()
                        .iter()
                        .filter_map(|attr| match &attr.value {
                            AttrValue::Url(url) => Some(url.clone()),
                            _ => None,
                        })
                        .collect();
                    let mut text = node.content.as_text().unwrap_or_default().to_owned();
                    for attr in node.content.attrs() {
                        if let Some(label) = &attr.label {
                            text.push(' ');
                            text.push_str(label);
                        }
                    }
                    (node.kind, text, links)
                })
                .collect();
            Page { rows }
        }

        fn kinds(&self) -> Vec<Kind> {
            self.rows.iter().map(|(kind, _, _)| *kind).collect()
        }

        fn links(&self) -> Vec<&str> {
            self.rows
                .iter()
                .flat_map(|(_, _, links)| links.iter().map(String::as_str))
                .collect()
        }

        /// Whether `needle` is anywhere in the page: a text, a label or a link.
        fn mentions(&self, needle: &str) -> bool {
            self.rows.iter().any(|(_, text, links)| {
                text.contains(needle) || links.iter().any(|link| link.contains(needle))
            })
        }
    }

    fn build(markdown: &str, pictures: &[(u32, &str)]) -> WebDocument {
        let pictures = pictures
            .iter()
            .map(|(index, address)| (*index, (*address).to_owned()))
            .collect();
        build_web_document(
            koru_core::WorkspaceId::new(),
            "Clipped",
            markdown,
            &pictures,
        )
        .unwrap()
    }

    #[test]
    fn markdown_becomes_the_expected_blocks() {
        disk_reads::take();
        let document = build(
            "# Heading\n\nA paragraph with [a link](https://example.com/a).\n\n\
             - one\n- two\n\n1. first\n2. second\n\n> A quote.\n\n\
             | A | B |\n| - | - |\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n",
            &[],
        );
        assert_eq!(document.title, "Clipped");
        let page = Page::of(&document);
        assert_eq!(
            page.kinds(),
            [
                Kind::Document,
                Kind::Paragraph,
                Kind::Paragraph,
                Kind::ListBlock,
                Kind::Paragraph,
                Kind::Paragraph,
                Kind::ListBlock,
                Kind::Paragraph,
                Kind::Paragraph,
                Kind::Quote,
                Kind::Table,
                Kind::Code,
            ]
        );
        let doc = WorkspaceDoc::from_snapshot(&document.snapshot).unwrap();
        let walked = doc.walk().unwrap();
        let heading = doc.read(walked[1].0).unwrap();
        assert_eq!(heading.meta.heading, Some(koru_core::Heading::H1));
        assert_eq!(heading.content.as_text(), Some("Heading"));
        assert_eq!(page.links(), ["https://example.com/a"]);
        assert!(page.rows[10].1.contains("| 1 | 2 |"));
        assert_eq!(page.rows[11].1, "fn main() {}");
        assert_eq!(document.pictures, PictureCounts::default());
        assert_eq!(disk_reads::take(), 0);
    }

    /// A listed `https` picture is a link to its listed address, and missing.
    #[test]
    fn a_listed_web_picture_becomes_a_link_to_its_address() {
        disk_reads::take();
        let document = build(
            "Before\n\n![A chart](koru-clip:0)\n\nAfter\n",
            &[(0, "https://example.com/chart.png")],
        );
        let page = Page::of(&document);
        assert_eq!(page.links(), ["https://example.com/chart.png"]);
        assert!(page.mentions("A chart"));
        assert!(!page.mentions("koru-clip"));
        assert!(!page.kinds().contains(&Kind::Image));
        assert_eq!(
            document.pictures,
            PictureCounts {
                total: 1,
                linked: 1,
                missing: 1
            }
        );
        assert_eq!(disk_reads::take(), 0);

        // `http` too, and with no description the address is the words.
        let document = build("![](koru-clip:3)", &[(3, "http://example.com/a.png")]);
        let page = Page::of(&document);
        assert_eq!(page.links(), ["http://example.com/a.png"]);
        assert_eq!(document.pictures.linked, 1);
    }

    /// **No address in the Markdown is resolved, and none survives.** Each
    /// is a picture nobody may keep: it leaves no picture, no link and no
    /// text, and is counted missing — and the reader's disk was never read,
    /// though the file the path names is right there.
    #[test]
    fn no_other_picture_address_is_resolved_or_kept() {
        let temp = tempfile::tempdir().unwrap();
        let secret = temp.path().join("secret.png");
        std::fs::write(&secret, b"not for the clip").unwrap();
        let secret = secret.to_string_lossy().replace('\\', "/");
        disk_reads::take();
        let markdown = format!(
            "Words.\n\n\
             ![relative](../../secret.png)\n\n\
             ![path]({secret})\n\n\
             ![file](file://{secret})\n\n\
             ![data](data:image/png;base64,aGVsbG8=)\n\n\
             ![unlisted](koru-clip:7)\n\n\
             ![listed as a file](koru-clip:1)\n\n\
             ![listed as data](koru-clip:2)\n\n\
             ![zero padded](koru-clip:00)\n\n\
             ![written in](https://tracker.example/pixel.png)\n\n\
             ![by reference][pic]\n\n\
             | A | B |\n| - | - |\n| ![in a table](../../secret.png) | ![listed](koru-clip:0) |\n\n\
             [pic]: ../../secret.png\n"
        );
        let document = build(
            &markdown,
            &[
                (0, "https://example.com/kept.png"),
                (1, &format!("file://{secret}")),
                (2, "data:image/png;base64,aGVsbG8="),
            ],
        );
        let page = Page::of(&document);
        assert_eq!(disk_reads::take(), 0, "the web entry read the disk");
        assert!(!page.kinds().contains(&Kind::Image));
        assert_eq!(page.links(), Vec::<&str>::new());
        for needle in [
            "secret",
            "file:",
            "data:",
            "koru-clip",
            "tracker.example",
            "relative",
            "unlisted",
            "by reference",
            "in a table",
            "[pic]",
        ] {
            assert!(!page.mentions(needle), "{needle:?} is in the page");
        }
        // The table's listed picture is a link in its source.
        let table = page
            .rows
            .iter()
            .find(|(kind, _, _)| *kind == Kind::Table)
            .unwrap();
        assert!(
            table.1.contains("[listed](<https://example.com/kept.png>)"),
            "{}",
            table.1
        );
        assert_eq!(
            document.pictures,
            PictureCounts {
                total: 12,
                linked: 1,
                missing: 12
            }
        );
        assert!(page.mentions("Words."));
    }

    /// The counter is a real one: the file entry, handed the same kind of
    /// path, reads the disk through it.
    #[test]
    fn the_disk_counter_counts_the_file_entry() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("pic.png"), b"bytes").unwrap();
        let source = temp.path().join("note.md");
        let context = koru_import::ImportContext {
            target_profile: None,
            target_workspace: Some(koru_store_core::ids::WorkspaceId::new()),
            occupied_titles: &std::collections::BTreeSet::new(),
            blobs: &koru_import::NoBlobSink,
            tags: &koru_import::NoTagSink,
        };
        disk_reads::take();
        crate::build_document_from_text(
            koru_core::WorkspaceId::new(),
            "Note",
            &source.to_string_lossy(),
            "![pic](pic.png)",
            &context,
            &NoProgress,
        )
        .unwrap();
        assert_eq!(disk_reads::take(), 1);

        // The same Markdown through the web entry reads nothing.
        build("![pic](pic.png)", &[]);
        assert_eq!(disk_reads::take(), 0);
    }

    /// A box that held only a dropped picture leaves no empty box behind.
    #[test]
    fn a_box_left_empty_by_a_dropped_picture_goes_too() {
        let document = build("<aside>\n💡\n\n![x](../a.png)\n\n</aside>\n\nAfter", &[]);
        let page = Page::of(&document);
        assert!(!page.kinds().contains(&Kind::Callout), "{:?}", page.kinds());
        assert!(page.mentions("After"));
        assert_eq!(document.pictures.total, 1);
    }

    #[test]
    fn only_a_web_address_is_one() {
        assert!(is_web_address("https://example.com/a.png"));
        assert!(is_web_address("HTTP://example.com"));
        for address in [
            "",
            "https://",
            "http:///etc/passwd",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:image/png;base64,AA==",
            "../a.png",
            "/a.png",
            "https://example.com/a b.png",
            "https://example.com/\n.png",
            "koru-clip:0",
        ] {
            assert!(!is_web_address(address), "{address:?}");
        }
    }

    #[test]
    fn a_picture_index_is_read_exactly() {
        let pictures: BTreeMap<u32, String> = [
            (0, "https://example.com/0".to_owned()),
            (12, "https://example.com/12".to_owned()),
            (5, "javascript:alert(1)".to_owned()),
        ]
        .into();
        assert_eq!(
            listed("koru-clip:0", &pictures),
            Some("https://example.com/0")
        );
        assert_eq!(
            listed("koru-clip:12", &pictures),
            Some("https://example.com/12")
        );
        for address in [
            "koru-clip:",
            "koru-clip:+12",
            "koru-clip:012",
            "koru-clip:12 ",
            "koru-clip:-0",
            "koru-clip:5",
            "koru-clip:99999999999",
            "KORU-CLIP:0",
            "https://example.com/0",
        ] {
            assert_eq!(listed(address, &pictures), None, "{address:?}");
        }
    }
}
