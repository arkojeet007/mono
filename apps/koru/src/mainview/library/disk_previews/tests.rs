// SPDX-License-Identifier: MPL-2.0

use super::*;

/// A block as a test reads it: its depth, its text, its heading level, its
/// list marker, and whether it is ticked.
type Shape<'a> = (usize, &'a str, Option<u8>, Option<&'a str>, bool);

fn shape(nodes: &[PreviewNode]) -> Vec<Shape<'_>> {
    nodes
        .iter()
        .map(|node| {
            (
                node.depth,
                node.text.as_str(),
                node.heading,
                node.list_style.as_deref(),
                node.done,
            )
        })
        .collect()
}

/// **A Markdown file's card reads as the page it opens as**: a heading is a
/// heading, a list a list with its markers, a ticked task ticked — under a
/// root with no title, since the card says the file's name below.
#[test]
fn markdown_becomes_the_blocks_a_miniature_draws() {
    let nodes = text_nodes(
        "# Plan\n\nWhat we do first.\n\n- one\n- two\n\n- [x] shipped\n- [ ] owed\n",
        true,
    );
    assert_eq!(
        shape(&nodes),
        [
            (0, "", None, None, false),
            (1, "Plan", Some(1), None, false),
            (1, "What we do first.", None, None, false),
            (1, "one", None, Some("bullet"), false),
            (1, "two", None, Some("bullet"), false),
            (1, "shipped", None, Some("checkbox"), true),
            (1, "owed", None, Some("checkbox"), false),
        ]
    );
    assert_eq!(nodes[0].kind, "document");
}

/// A rule and a table are the marks a page's card shows for them.
#[test]
fn markdown_rules_and_tables_keep_their_kind() {
    let nodes = text_nodes("above\n\n---\n\n| a | b |\n|---|---|\n| 1 | 2 |\n", true);
    let kinds: Vec<&str> = nodes.iter().map(|node| node.kind.as_str()).collect();
    assert_eq!(kinds, ["document", "paragraph", "divider", "table"]);
}

/// **Any other text is its paragraphs**, each line kept a line: a log or a
/// source file is not read as Markdown, so a `#` in it is not a heading.
#[test]
fn plain_text_is_paragraphs_with_their_lines() {
    let nodes = text_nodes("# not a heading\nsecond line\n\n\nnext block  \n", false);
    assert_eq!(
        shape(&nodes),
        [
            (0, "", None, None, false),
            (1, "# not a heading\nsecond line", None, None, false),
            (1, "next block", None, None, false),
        ]
    );
}

/// A file with nothing to read gives only the root: its card keeps its icon.
#[test]
fn an_empty_text_has_nothing_to_draw() {
    assert_eq!(text_nodes("\n\n  \n", false).len(), 1);
    assert_eq!(text_nodes("", true).len(), 1);
}

/// **A long file is cut at a whole line, and never inside a character**: the
/// card reads a first screen, not the file.
#[test]
fn the_first_screen_ends_on_a_line() {
    let line = "é".repeat(60);
    let text = format!("{line}\n").repeat(200);
    let cut = first_screen(&text);
    assert!(cut.len() <= TEXT_BYTES);
    assert!(cut.ends_with(&line), "whole lines only");
    assert!(text.starts_with(cut));
    // One line longer than the screen is cut at a character.
    let endless = "é".repeat(TEXT_BYTES);
    let cut = first_screen(&endless);
    assert!(cut.len() <= TEXT_BYTES && !cut.is_empty());
    assert!(cut.chars().all(|c| c == 'é'));
    assert_eq!(first_screen("short"), "short");
}

/// A long file gives no more blocks than a card can show.
#[test]
fn a_card_lays_out_a_bounded_number_of_blocks() {
    let text = "line\n\n".repeat(500);
    assert!(text_nodes(&text, false).len() <= TEXT_NODES + 1);
    assert!(text_nodes(&text, true).len() <= TEXT_NODES + 1);
}

/// **An answer for a file that did not change draws nothing new**: the
/// revision it was read at is what a card is keyed by.
#[test]
fn the_same_revision_again_is_no_change() {
    let mut previews = DiskPreviews::default();
    let item = DocumentId::new();
    let text = |revision: &str| {
        Made::Text(DocumentPreview {
            document: koru_store_core::ids::DocumentId::from_uuid(item.as_uuid()),
            revision: revision.to_owned(),
            modified_at: 0,
            nodes: text_nodes("hello", false),
        })
    };
    assert!(previews.take(item, text("r1")));
    assert!(!previews.take(item, text("r1")));
    assert!(previews.take(item, text("r2")));
    assert_eq!(previews.text(item).unwrap().revision, "r2");

    let picture = |revision: &str| Made::Picture {
        revision: revision.to_owned(),
        width: 1,
        height: 1,
        rgba: vec![0, 0, 0, 255],
    };
    assert!(previews.thumbnail(item).is_none());
    assert!(previews.take(item, picture("12:a")));
    assert!(!previews.take(item, picture("12:a")));
    assert!(previews.take(item, picture("13:b")));
    assert_eq!(previews.thumbnail(item).unwrap().0, "13:b");
    assert!(!previews.take(item, Made::Nothing));
}

/// **A picture becomes a thumbnail no larger than a card needs**, whatever
/// its size on disk; bytes that are no picture become nothing, and the card
/// keeps its icon.
#[test]
fn a_picture_is_scaled_down_to_a_thumbnail() {
    let wide = image::RgbaImage::from_pixel(2_000, 500, image::Rgba([10, 20, 30, 255]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(wide)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode");
    let small = thumbnail(&png).expect("a thumbnail");
    assert_eq!(small.dimensions(), (THUMBNAIL_PX, THUMBNAIL_PX / 4));
    assert_eq!(small.get_pixel(0, 0).0, [10, 20, 30, 255]);
    assert!(thumbnail(b"not a picture").is_none());
    assert!(thumbnail(&[]).is_none());
}
