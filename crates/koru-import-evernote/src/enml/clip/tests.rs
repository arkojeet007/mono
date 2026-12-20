// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::enml::parse_enml;

fn written(enml: &str) -> String {
    let root = parse_enml(enml).expect("readable markup");
    let bytes = page("A page", None, &root, &mut |_| Held::Elsewhere(None));
    String::from_utf8(bytes).expect("the page is text")
}

/// The clip is the element that carries the marker, whatever the marker's
/// value, and nothing else is.
#[test]
fn a_clip_is_the_element_that_carries_the_marker() {
    let root = parse_enml(
        "<en-note><div style=\"--en-clipped-content:fullPage; --en-clipped-source-url:https://example.com/a?b=1;c=2; --en-clipped-source-title:A\">x</div><div style=\"color: red\">y</div></en-note>",
    )
    .unwrap();
    let EnmlNode::Element(clip) = &root.children[0] else {
        panic!("an element");
    };
    let EnmlNode::Element(plain) = &root.children[1] else {
        panic!("an element");
    };
    assert!(is_clip(clip));
    assert!(!is_clip(plain));
    assert!(!is_clip(&root));
    // The address is kept whole, its own colons and semicolons included.
    assert_eq!(
        clipped_from(clip).as_deref(),
        Some("https://example.com/a?b=1;c=2")
    );
    assert_eq!(clipped_from(plain), None);
}

/// Only a web address is offered as where the page came from.
#[test]
fn an_address_that_is_not_a_web_address_is_not_a_source() {
    for style in [
        "--en-clipped-content:article; --en-clipped-source-url:javascript:alert(1)",
        "--en-clipped-content:article; --en-clipped-source-url:file:///etc/passwd",
        "--en-clipped-content:article",
    ] {
        let root = parse_enml(&format!("<en-note style=\"{style}\">x</en-note>")).unwrap();
        assert!(is_clip(&root));
        assert_eq!(clipped_from(&root), None, "{style}");
    }
}

/// The page keeps the markup and its styles: that is the whole point.
#[test]
fn the_page_keeps_structure_styles_and_text() {
    let html = written(
        "<en-note><div style=\"--en-clipped-content:fullPage\"><div style=\"font-size: 24px; font-weight: bold\">Background</div><span class=\"x\">a &lt; b &amp; c</span><br/><a href=\"https://example.com/?a=1&amp;b=2\">link</a></div></en-note>",
    );
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<meta charset=\"utf-8\">"));
    assert!(html.contains("<title>A page</title>"));
    assert!(html.contains("<div style=\"font-size: 24px; font-weight: bold\">Background</div>"));
    assert!(html.contains("<span class=\"x\">a &lt; b &amp; c</span><br>"));
    assert!(html.contains("<a href=\"https://example.com/?a=1&amp;b=2\">link</a>"));
    // The note's root is a box in a page, and it is closed.
    assert!(!html.contains("en-note"));
}

/// Nothing in the page can run code or fetch: what could is not written, and
/// the page's own policy line refuses the rest.
#[test]
fn nothing_that_runs_or_fetches_is_written() {
    let html = written(
        "<en-note><script>alert(1)</script><iframe src=\"https://example.com\">in</iframe><div onclick=\"alert(2)\" ONLOAD=\"x\">kept</div><a href=\"javascript:alert(3)\">bad</a><a href=\"#top\">top</a><a href=\"mailto:a@example.com\">mail</a><img src=\"https://example.com/p.png\" srcset=\"https://example.com/q.png 2x\" alt=\"pic\"/><img src=\"data:text/html,x\"/><form action=\"https://example.com\"><input formaction=\"https://example.com\"/></form><style>@import url(https://example.com/a.css);</style><link rel=\"stylesheet\" href=\"https://example.com/b.css\"/><base href=\"https://example.com\"/><x:y xmlns:x=\"u\">z</x:y></en-note>",
    );
    for gone in [
        "alert(",
        "<script",
        "<iframe",
        "onclick",
        "onload",
        "javascript:",
        "srcset",
        "data:text/html",
        "action=",
        "@import",
        "<link",
        "<base",
        "<style",
    ] {
        assert!(
            !html.to_ascii_lowercase().contains(gone),
            "{gone} in {html}"
        );
    }
    assert!(html.contains("<div>kept</div>"));
    assert!(html.contains("<a>bad</a>"));
    assert!(html.contains("<a href=\"#top\">top</a>"));
    assert!(html.contains("<a href=\"mailto:a@example.com\">mail</a>"));
    assert!(html.contains("<img src=\"https://example.com/p.png\" alt=\"pic\">"));
    assert!(html.contains(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">"
    ));
}

/// A value cannot close its attribute or its element.
#[test]
fn a_value_cannot_break_out_of_where_it_is_written() {
    let root = parse_enml(
        "<en-note><div title=\"&quot;&gt;&lt;script&gt;x\">&lt;script&gt;y&lt;/script&gt;</div></en-note>",
    )
    .unwrap();
    let bytes = page(
        "</title><script>t",
        Some("https://example.com/\"><script>"),
        &root,
        &mut |_| Held::Elsewhere(None),
    );
    let html = String::from_utf8(bytes).unwrap();
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("title=\"&quot;&gt;&lt;script&gt;x\""));
}

/// A picture of the note is placed in the page; anything else is named.
#[test]
fn a_picture_is_placed_in_the_page_and_anything_else_is_named() {
    let root = parse_enml(
        "<en-note><en-media hash=\"AA\" type=\"image/png\" width=\"10\" style=\"float: left\" onerror=\"x\"/><en-media hash=\"bb\"/><en-media/><en-todo checked=\"true\"/></en-note>",
    )
    .unwrap();
    let mut asked = Vec::new();
    let bytes = page("t", None, &root, &mut |hash| {
        asked.push(hash.to_owned());
        match hash {
            "aa" => Held::Picture(Picture {
                mime: "image/png".into(),
                bytes: b"abc".to_vec(),
            }),
            _ => Held::Elsewhere(Some("report.pdf".into())),
        }
    });
    let html = String::from_utf8(bytes).unwrap();
    assert_eq!(asked, ["aa", "bb"]);
    assert!(
        html.contains(
            "<img src=\"data:image/png;base64,YWJj\" width=\"10\" style=\"float: left\">"
        )
    );
    assert!(html.contains("[report.pdf]"));
    assert!(html.contains("[Attachment missing from Evernote export"));
    assert!(html.contains("<input type=\"checkbox\" disabled checked>"));
    assert!(!html.contains("onerror"));
}

/// The file is named for its note, in a form every file system takes.
#[test]
fn the_file_is_named_for_its_note() {
    assert_eq!(filename("Sara  at\tUPenn", 0, 0), "Sara at UPenn.html");
    assert_eq!(filename("a/b\\c:d*e?f\"g<h>i|j", 0, 0), "abcdefghij.html");
    assert_eq!(filename("  ...  ", 2, 0), "web-clip-3-1.html");
    assert_eq!(filename("", 0, 1), "web-clip-1-2.html");
    assert_eq!(filename("Same", 0, 1), "Same (2).html");
    let long = filename(&"é".repeat(300), 0, 0);
    assert_eq!(long.chars().count(), MAX_STEM + ".html".len());
}
