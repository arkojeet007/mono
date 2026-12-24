// SPDX-License-Identifier: MPL-2.0

//! **Only what was edited is rewritten.** Each case reads a file the way
//! Koru does, edits the export the way a page edit would change it, and
//! checks the save: the edited block in the exporter's spelling, and every
//! other byte of the file as it was.

use super::*;

/// A file in a spelling Koru writes differently: `*` bullets, a setext
/// heading, a wrapped paragraph, two blank lines, an emphasis in `_`.
const HAND_WRITTEN: &str = "\
Notes
=====

* first
* second


A paragraph that was
wrapped by hand, with _emphasis_.

Last line.
";

/// The export of `text`'s document: what the page would save untouched.
fn export(text: &str) -> String {
    MarkdownDocument::of(text)
        .expect("a document")
        .markdown()
        .to_owned()
}

/// `export(text)` with `from` replaced by `to` — an edit made on the page.
fn edited(text: &str, from: &str, to: &str) -> String {
    let export = export(text);
    assert!(export.contains(from), "{from:?} not in {export:?}");
    export.replacen(from, to, 1)
}

#[test]
fn an_untouched_file_saves_as_exactly_its_bytes() {
    assert_ne!(
        export(HAND_WRITTEN),
        HAND_WRITTEN,
        "the fixture is not Koru's spelling"
    );
    assert_eq!(splice(HAND_WRITTEN, &export(HAND_WRITTEN)), HAND_WRITTEN);
}

#[test]
fn an_edited_block_is_rewritten_and_no_other() {
    let saved = splice(
        HAND_WRITTEN,
        &edited(HAND_WRITTEN, "Last line.", "Last line, edited."),
    );
    assert_eq!(
        saved,
        HAND_WRITTEN.replace("Last line.", "Last line, edited."),
        "everything else byte for byte"
    );
}

#[test]
fn an_edited_wrapped_paragraph_is_written_the_exporters_way() {
    let export = export(HAND_WRITTEN);
    let paragraph = export
        .split("\n\n")
        .find(|block| block.contains("emphasis"))
        .expect("the paragraph");
    let saved = splice(
        HAND_WRITTEN,
        &export.replacen(paragraph, &format!("{paragraph} More."), 1),
    );
    assert!(
        saved.starts_with("Notes\n=====\n\n* first\n* second\n\n\n"),
        "{saved}"
    );
    assert!(saved.contains(&format!("{paragraph} More.")), "{saved}");
    assert!(saved.ends_with("\n\nLast line.\n"), "{saved}");
}

#[test]
fn a_new_block_is_added_between_untouched_ones() {
    let saved = splice(
        HAND_WRITTEN,
        &edited(HAND_WRITTEN, "Last line.", "A new paragraph.\n\nLast line."),
    );
    assert!(
        saved.ends_with("with _emphasis_.\n\nA new paragraph.\n\nLast line.\n"),
        "{saved}"
    );
    assert!(
        saved.starts_with("Notes\n=====\n\n* first\n* second\n\n\n"),
        "{saved}"
    );
}

#[test]
fn a_deleted_block_goes_and_its_neighbours_stay() {
    let saved = splice(HAND_WRITTEN, &edited(HAND_WRITTEN, "\n\nLast line.", ""));
    assert_eq!(saved, HAND_WRITTEN.replace("\n\nLast line.", ""));
}

#[test]
fn a_crlf_file_keeps_its_line_breaks_in_new_text_too() {
    let original = HAND_WRITTEN.replace('\n', "\r\n");
    let saved = splice(&original, &edited(&original, "Last line.", "One.\n\nTwo."));
    assert_eq!(saved, original.replace("Last line.", "One.\r\n\r\nTwo."),);
    assert!(
        !saved.replace("\r\n", "").contains('\n'),
        "no bare line feed"
    );
}

#[test]
fn reference_definitions_survive_any_edit() {
    let original = "See [the site][1].\n\nOther text.\n\n[1]: https://example.test\n";
    let untouched = splice(original, &export(original));
    assert_eq!(untouched, original);
    // Editing a paragraph that does not use the reference.
    let saved = splice(
        original,
        &edited(original, "Other text.", "Other text, edited."),
    );
    assert_eq!(
        saved,
        original.replace("Other text.", "Other text, edited.")
    );
    // Editing the one that does: it is written as the page shows it, and the
    // definition another block may use is still there.
    let export = export(original);
    let saved = splice(original, &export.replacen("See ", "Now see ", 1));
    assert!(saved.contains("Now see "), "{saved}");
    assert!(saved.contains("[1]: https://example.test"), "{saved}");
    assert!(saved.contains("Other text."), "{saved}");
}

#[test]
fn frontmatter_is_kept_when_the_body_is_edited() {
    let original = "---\ntitle: Notes\ntags: [a, b]\n---\n\n# Heading\n\nBody.\n";
    let saved = splice(original, &edited(original, "Body.", "Body, edited."));
    assert_eq!(saved, original.replace("Body.", "Body, edited."));
}

#[test]
fn a_file_without_a_final_line_break_keeps_that_too() {
    let original = "* one\n* two\n\nend";
    let saved = splice(original, &edited(original, "end", "the end"));
    assert_eq!(saved, "* one\n* two\n\nthe end");
}

#[test]
fn an_empty_file_takes_the_new_text() {
    assert_eq!(splice("", "# New\n"), "# New\n");
    assert_eq!(splice("\n\n", &export("\n\n")), "\n\n");
}

#[test]
fn the_canonical_document_round_trips_through_an_edit() {
    let saved = splice(
        CANONICAL,
        &edited(CANONICAL, "A closing paragraph.", "Closing."),
    );
    assert_eq!(saved, CANONICAL.replace("A closing paragraph.", "Closing."));
}

#[test]
fn moving_a_block_keeps_both_ends_untouched() {
    let original = "First.\n\nSecond.\n\nThird.\n";
    let saved = splice(original, "Second.\n\nFirst.\n\nThird.\n");
    assert_eq!(saved, "Second.\n\nFirst.\n\nThird.\n");
}

use crate::tests::CANONICAL;
