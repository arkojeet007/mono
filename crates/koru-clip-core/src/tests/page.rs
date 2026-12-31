// SPDX-License-Identifier: MPL-2.0

use koru_core::Kind as NodeKind;
use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};
use koru_core::schema::{Parent, WorkspaceDoc};

use super::capture;
use crate::contract::Kind;
use crate::page;

const ARTICLE: &str = "\
# Section

A paragraph with a [link](https://example.org/l).

- one
- two

> A quote.

| a | b |
| - | - |
| 1 | 2 |

```rust
fn main() {}
```

![a picture](koru-clip:0)
";

fn kinds(snapshot: &[u8]) -> (String, Vec<NodeKind>) {
    let doc = WorkspaceDoc::from_snapshot(snapshot).unwrap();
    let root = doc.children(Parent::Root).unwrap()[0];
    let title = doc
        .read(root)
        .unwrap()
        .content
        .as_text()
        .unwrap_or_default()
        .to_owned();
    let body = doc
        .walk_under(root)
        .unwrap()
        .into_iter()
        .filter(|(id, _)| *id != root)
        .filter_map(|(id, _)| doc.kind_of(id))
        .collect();
    (title, body)
}

/// Markdown strings become the blocks S1 names: headings, paragraphs,
/// lists, links, quotes, tables and code blocks (PLAN Increment 1, step 4).
#[test]
fn an_article_becomes_its_blocks_and_its_picture_a_counted_link() {
    let workspace = WorkspaceId::new();
    let capture = capture(ARTICLE, &[(0, "https://example.org/p.png")], 1);
    let clip = page::build_clip(workspace, &capture).unwrap();
    assert_eq!(clip.page.id, DocumentId::from_uuid(capture.begin.clip_id));
    assert_eq!(clip.page.title, "A headline");
    let (title, kinds) = kinds(&clip.page.snapshot);
    assert_eq!(title, "A headline");
    for kind in [
        NodeKind::Paragraph,
        NodeKind::ListBlock,
        NodeKind::Quote,
        NodeKind::Table,
        NodeKind::Code,
    ] {
        assert!(kinds.contains(&kind), "no {kind:?} in {kinds:?}");
    }
    assert!(
        !kinds.contains(&NodeKind::Image),
        "slice 1 keeps no picture (D29)"
    );
    assert_eq!((clip.pictures_total, clip.pictures_missing), (1, 1));
}

/// A picture the page counted but could not list (its address was over
/// 8 KiB, D40) is counted too, though nothing in the page names it.
#[test]
fn an_unlisted_picture_is_counted_missing() {
    let capture = capture("Some words.\n\n![x](koru-clip:1)\n", &[], 3);
    let clip = page::build_clip(WorkspaceId::new(), &capture).unwrap();
    assert_eq!((clip.pictures_total, clip.pictures_missing), (3, 3));
}

#[test]
fn a_link_is_a_page_holding_its_address() {
    let mut capture = capture("", &[], 0);
    capture.begin.kind = Kind::Link;
    capture.begin.title = "Not *markup*".into();
    let clip = page::build_clip(WorkspaceId::new(), &capture).unwrap();
    let doc = WorkspaceDoc::from_snapshot(&clip.page.snapshot).unwrap();
    let root = doc.children(Parent::Root).unwrap()[0];
    let body = doc.children(Parent::Node(root)).unwrap();
    // The reader writes a line that is only a link as a link pill, which
    // carries the address.
    let line = format!("{:?}", doc.read(body[0]).unwrap());
    assert!(line.contains("https://example.org/a"), "{line}");
    assert_eq!(
        clip.page.title, "Not *markup*",
        "the headline is the title, not markup"
    );
}

/// Web clips' genesis is the shared one; its title is an edit on top, and
/// the page reads as titled.
#[test]
fn web_clips_is_the_shared_genesis_titled_by_an_edit() {
    let workspace = WorkspaceId::new();
    let page = page::web_clips(workspace, 0, "Web clips").unwrap();
    assert_eq!(page.id, web_clips_document_id(workspace, 0));
    let (title, body) = kinds(&page.snapshot);
    assert_eq!(title, "Web clips");
    assert_eq!(
        body,
        vec![NodeKind::Paragraph],
        "the genesis seed line, nothing else"
    );

    // Two devices' pages share the genesis's operations, so importing one
    // into the other merges into one page with one root.
    let other = page::web_clips(workspace, 0, "Recortes web").unwrap();
    let mut doc = WorkspaceDoc::from_snapshot(&page.snapshot).unwrap();
    doc.import(&other.snapshot).unwrap();
    assert_eq!(doc.children(Parent::Root).unwrap().len(), 1);
}
