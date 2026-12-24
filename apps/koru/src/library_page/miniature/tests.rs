// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_store_wire::previews::NodePlace;

fn node(depth: usize, kind: &str, text: &str) -> PreviewNode {
    PreviewNode {
        depth,
        kind: kind.into(),
        text: text.into(),
        heading: None,
        list_style: None,
        done: false,
        blob: None,
        mime: None,
        place: None,
    }
}

fn preview(nodes: Vec<PreviewNode>) -> DocumentPreview {
    DocumentPreview {
        document: koru_store_core::ids::DocumentId::new(),
        revision: "r".into(),
        modified_at: 0,
        nodes,
    }
}

/// **A page lays out its first screen** — title, a heading, a checked task,
/// a picture — into a scene, without the document.
#[test]
fn a_page_miniature_is_laid_out_from_its_preview() {
    let mut engine = TextEngine::new();
    let mut heading = node(1, "paragraph", "Packing");
    heading.heading = Some(1);
    let mut task = node(1, "paragraph", "Passport");
    task.list_style = Some("checkbox".into());
    task.done = true;
    let made = page(
        &mut engine,
        &preview(vec![
            node(0, "document", "Trip"),
            heading,
            task,
            node(1, "image", ""),
        ]),
        sheet_h_for(180.0, 132.0),
    );
    assert!(made.sheet_h > 0.0);
    assert!(!made.scene.encoding().is_empty());
}

/// **A canvas lays out where its cards sit**, and one with nothing placed
/// has no miniature (its card keeps the glyph).
#[test]
fn a_canvas_miniature_needs_placed_cards() {
    let mut engine = TextEngine::new();
    assert!(
        canvas(
            &mut engine,
            &preview(vec![node(0, "document", "Board")]),
            300.0
        )
        .is_none()
    );
    let mut card = node(1, "paragraph", "Idea");
    card.place = Some(NodePlace {
        x: -100,
        y: 40,
        w: 220,
        h: None,
    });
    assert!(canvas(&mut engine, &preview(vec![card]), 300.0).is_some());
}

/// **A list's items take its container's style**: the rows under a bulleted
/// `listblock` draw bullets though they carry no style of their own — the
/// shape a page's list is stored in.
#[test]
fn list_items_take_their_containers_style() {
    let mut engine = TextEngine::new();
    let mut list = node(1, "listblock", "");
    list.list_style = Some("bullet".into());
    let plain = page(
        &mut engine,
        &preview(vec![node(1, "paragraph", "Passport")]),
        300.0,
    );
    let listed = page(
        &mut engine,
        &preview(vec![list, node(2, "paragraph", "Passport")]),
        300.0,
    );
    assert!(
        listed.scene.encoding().n_paths > plain.scene.encoding().n_paths,
        "the bullet is drawn"
    );
}

/// **A picture is a slot the card fills** once its bytes are decoded: a page's
/// image and a canvas's, each where it is laid out, by content hash — and a
/// file that is not a picture is none.
#[test]
fn pictures_are_kept_where_they_are_laid_out() {
    let mut engine = TextEngine::new();
    let mut image = node(1, "image", "");
    image.blob = Some("b3-picture".into());
    let mut pdf = node(1, "file", "");
    pdf.blob = Some("b3-pdf".into());
    pdf.mime = Some("application/pdf".into());
    let made = page(
        &mut engine,
        &preview(vec![node(0, "doc", "Trip"), image, pdf]),
        500.0,
    );
    assert_eq!(made.images.len(), 1);
    assert_eq!(made.images[0].0, "b3-picture");
    assert!(made.images[0].1.w > 0.0 && made.images[0].1.h > 0.0);

    let mut placed = node(1, "image", "");
    placed.blob = Some("b3-board".into());
    placed.place = Some(NodePlace {
        x: 10,
        y: 20,
        w: 200,
        h: Some(100),
    });
    let board = canvas(&mut engine, &preview(vec![placed]), 300.0).unwrap();
    assert_eq!(board.images.len(), 1);
    assert_eq!(board.images[0].0, "b3-board");
    // Nothing decoded yet: no picture to draw, and painting is the scene alone.
    assert!(pictures(&board, 200.0, &koru_draw::ImageCache::new()).is_empty());
}
