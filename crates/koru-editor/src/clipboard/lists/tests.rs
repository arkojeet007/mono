// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::Editor;
use crate::clipboard::{Payload, capture, cf_html, paste_rows, render};
use crate::editor::Editing;
use koru_core::node::{Attr, AttrValue, Kind, ListStyle, Node};
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::{Mark, NodeId, WorkspaceId};

fn doc_with_editor(title: &str) -> (WorkspaceDoc, NodeId, Editor) {
    let mut ws = WorkspaceDoc::create(WorkspaceId::new(), title).unwrap();
    let doc = ws
        .insert(Parent::Root, Node::document(title).unwrap())
        .unwrap();
    ws.enable_undo();
    let mut e = Editor::rooted_at(&ws, doc, true);
    e.set_viewport(900.0, 560.0);
    (ws, doc, e)
}

fn visible_list_shape(e: &Editor) -> Vec<(String, Option<ListStyle>, u16)> {
    e.body
        .rows
        .iter()
        .filter(|r| !r.is_title)
        .map(|r| (r.text.clone(), r.list_style, r.depth))
        .collect()
}

fn select_all_body_rows(e: &mut Editor) {
    e.body.clear_selection();
    let mut selected = Vec::new();
    for row in e.body.rows.iter_mut().filter(|r| !r.is_title) {
        row.selected = true;
        selected.push(row.id);
    }
    if let Some(&first) = selected.first() {
        e.body.focus_on(first);
    }
}

fn select_texts(e: &mut Editor, texts: &[&str]) {
    e.body.clear_selection();
    let mut first = None;
    for row in &mut e.body.rows {
        if !row.is_title && texts.contains(&row.text.as_str()) {
            row.selected = true;
            if first.is_none() {
                first = Some(row.id);
            }
        }
    }
    if let Some(id) = first {
        e.body.focus_on(id);
    }
}

/// Copying a nested bullet list built the way a user actually builds one (via
/// `Tab` / `WorkspaceDoc::indent`, which nests items directly inside one
/// `ListBlock`) must preserve its hierarchy on Koru→Koru paste, plain-text
/// Markdown export, and CF_HTML export — and rebuild the same single-ListBlock
/// tree rather than flattening every item to depth 0.
#[test]
fn copy_paste_preserves_tab_indented_nested_bullet_list() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("My signals");
    let db = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Databases, is the foundation for many things").unwrap(),
        )
        .unwrap();
    let apps = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("So we can also offer apps on top of those databases. Hosted or local")
                .unwrap(),
        )
        .unwrap();
    let notion = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Rakazo Notion doing it").unwrap(),
        )
        .unwrap();
    let cal = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Calendar, Email").unwrap(),
        )
        .unwrap();
    let must = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("I think is a must long term").unwrap(),
        )
        .unwrap();
    let collab = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Collaboration, we are almost done").unwrap(),
        )
        .unwrap();
    let chat = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Then chat, how cool is that!").unwrap(),
        )
        .unwrap();
    src.wrap_in_list_block_many(
        &[db, apps, notion, cal, must, collab, chat],
        ListStyle::Bullet,
    )
    .unwrap();
    // Tab-indent children inside the single ListBlock (ADR-45 canonical shape).
    src.indent(apps).unwrap();
    src.indent(notion).unwrap();
    src.indent(must).unwrap();
    src.indent(chat).unwrap();

    e_src.body.rebuild(&src);
    select_all_body_rows(&mut e_src);

    let payload = capture(&e_src, &src).expect("copy the nested bullet list");
    let Payload::Rows(ref copied, source) = payload else {
        panic!("expected whole rows");
    };
    assert_eq!(
        copied.iter().map(|r| r.list).collect::<Vec<_>>(),
        vec![
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 0
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 1
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 1
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 0
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 1
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 0
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 1
            }),
        ],
        "captured list depths must reflect Tab-indented hierarchy"
    );

    // Plain-text Markdown export keeps nested indentation.
    let plain = render(&src, &payload);
    assert_eq!(
        plain,
        concat!(
            "- Databases, is the foundation for many things\n",
            "  - So we can also offer apps on top of those databases. Hosted or local\n",
            "  - Rakazo Notion doing it\n",
            "- Calendar, Email\n",
            "  - I think is a must long term\n",
            "- Collaboration, we are almost done\n",
            "  - Then chat, how cool is that!",
        )
    );

    // CF_HTML export nests child <ul> tags inside their parent <li>.
    let html = cf_html(&src, &payload).expect("cf_html");
    assert!(
        html.contains(concat!(
            "<ul><li>Databases, is the foundation for many things<ul>",
            "<li>So we can also offer apps on top of those databases. Hosted or local</li>",
            "<li>Rakazo Notion doing it</li>",
            "</ul></li><li>Calendar, Email<ul>",
            "<li>I think is a must long term</li>",
            "</ul></li><li>Collaboration, we are almost done<ul>",
            "<li>Then chat, how cool is that!</li>",
            "</ul></li></ul>",
        )),
        "nested list HTML must stay nested: {html}"
    );

    // Paste into another document and verify exact visual nesting AND canonical
    // single-ListBlock tree shape.
    let (mut dst, doc_b, mut e_dst) = doc_with_editor("My signals copy");
    let landing = dst
        .insert(Parent::Node(doc_b), Node::paragraph("").unwrap())
        .unwrap();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(landing);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, copied, source));

    let expected = vec![
        (String::new(), None, 0),
        (
            "Databases, is the foundation for many things".into(),
            Some(ListStyle::Bullet),
            1,
        ),
        (
            "So we can also offer apps on top of those databases. Hosted or local".into(),
            Some(ListStyle::Bullet),
            2,
        ),
        ("Rakazo Notion doing it".into(), Some(ListStyle::Bullet), 2),
        ("Calendar, Email".into(), Some(ListStyle::Bullet), 1),
        (
            "I think is a must long term".into(),
            Some(ListStyle::Bullet),
            2,
        ),
        (
            "Collaboration, we are almost done".into(),
            Some(ListStyle::Bullet),
            1,
        ),
        (
            "Then chat, how cool is that!".into(),
            Some(ListStyle::Bullet),
            2,
        ),
    ];
    assert_eq!(visible_list_shape(&e_dst), expected);

    // Canonical ADR-45 tree: ONE ListBlock container (no redundant inner ListBlocks).
    let list_blocks = dst
        .walk_under(doc_b)
        .unwrap()
        .into_iter()
        .filter(|(id, _)| dst.kind_of(*id) == Some(Kind::ListBlock))
        .count();
    assert_eq!(
        list_blocks, 1,
        "same-style nested bullets must live under one ListBlock"
    );

    // Copying the pasted list a second time round-trips identically.
    select_texts(
        &mut e_dst,
        &[
            "Databases, is the foundation for many things",
            "Calendar, Email",
            "Collaboration, we are almost done",
        ],
    );
    let Payload::Rows(again, _) = capture(&e_dst, &dst).expect("second copy") else {
        panic!("expected rows");
    };
    assert_eq!(
        again.iter().map(|r| r.list).collect::<Vec<_>>(),
        copied.iter().map(|r| r.list).collect::<Vec<_>>(),
    );
}

/// A partial selection inside a larger 3-level list (including bold marks and
/// an inline pill on a trailing level-1 item) keeps every level and attribute.
#[test]
fn copy_paste_preserves_three_level_partial_selection_with_marks_and_pill() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("To speed my own coding");
    let before = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Migrate bots to new instance.").unwrap(),
        )
        .unwrap();
    let root_item = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("We need feature bots").unwrap(),
        )
        .unwrap();
    src.set_mark(root_item, 0.."We need feature bots".len(), Mark::Bold, true)
        .unwrap();
    let child_a = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Connect bots with specs").unwrap(),
        )
        .unwrap();
    let child_b = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("CTO owns feature bots").unwrap(),
        )
        .unwrap();
    let grandchild = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("They are isolated rooms").unwrap(),
        )
        .unwrap();
    let child_c = src
        .insert(Parent::Node(doc_a), Node::paragraph("").unwrap())
        .unwrap();
    let link = Attr::labelled(
        "link",
        AttrValue::Url("https://example.com/visualize".into()),
        "New ways to visualize work?",
    );
    src.insert_pill(child_c, 0, &link).unwrap();
    let after = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Bot chat better, floating").unwrap(),
        )
        .unwrap();

    src.wrap_in_list_block_many(
        &[
            before, root_item, child_a, child_b, grandchild, child_c, after,
        ],
        ListStyle::Bullet,
    )
    .unwrap();
    src.indent(child_a).unwrap();
    src.indent(child_b).unwrap();
    // Indent grandchild twice: under root_item, then under child_b.
    src.indent(grandchild).unwrap();
    src.indent(grandchild).unwrap();
    src.indent(child_c).unwrap();

    e_src.body.rebuild(&src);
    // Select only the middle parent and its entire subtree.
    for row in &mut e_src.body.rows {
        if matches!(
            row.id,
            id if id == root_item
                || id == child_a
                || id == child_b
                || id == grandchild
                || id == child_c
        ) {
            row.selected = true;
        }
    }
    e_src.body.focus_on(root_item);

    let Payload::Rows(copied, source) = capture(&e_src, &src).expect("copy subtree") else {
        panic!("expected rows");
    };
    assert_eq!(
        copied
            .iter()
            .map(|r| r.list.map(|l| l.depth))
            .collect::<Vec<_>>(),
        vec![Some(0), Some(1), Some(1), Some(2), Some(1)]
    );

    let (mut dst, doc_b, mut e_dst) = doc_with_editor("Target");
    let landing = dst
        .insert(Parent::Node(doc_b), Node::paragraph("Start").unwrap())
        .unwrap();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(landing);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, &copied, source));

    let pasted_rows: Vec<_> = e_dst
        .body
        .rows
        .iter()
        .filter(|r| !r.is_title && r.id != landing)
        .collect();
    assert_eq!(
        pasted_rows
            .iter()
            .map(|r| (r.list_style, r.depth))
            .collect::<Vec<_>>(),
        vec![
            (Some(ListStyle::Bullet), 1),
            (Some(ListStyle::Bullet), 2),
            (Some(ListStyle::Bullet), 2),
            (Some(ListStyle::Bullet), 3),
            (Some(ListStyle::Bullet), 2),
        ]
    );
    // Bold mark on level-0 item survived.
    let root_runs = dst.runs(pasted_rows[0].id).unwrap();
    assert!(
        root_runs
            .iter()
            .any(|run| run.text == "We need feature bots" && run.bold)
    );
    // Pill on trailing level-1 item survived.
    let pill_node = dst.read(pasted_rows[4].id).unwrap();
    assert!(
        pill_node
            .content
            .attrs()
            .iter()
            .any(|a| matches!(&a.value, AttrValue::Url(u) if u == "https://example.com/visualize")),
        "pill on trailing nested bullet must survive copy/paste"
    );
}

/// Copying only nested sub-bullets (without their parent) rebases their depth
/// to 0 so sibling sub-bullets stay siblings on paste, plain text, and CF_HTML
/// instead of the second sibling nesting under the first.
#[test]
fn copy_paste_partial_nested_sublist_rebases_depth_so_siblings_stay_siblings() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("Partial");
    let parent = src
        .insert(Parent::Node(doc_a), Node::paragraph("Parent").unwrap())
        .unwrap();
    let child_a = src
        .insert(Parent::Node(doc_a), Node::paragraph("Child A").unwrap())
        .unwrap();
    let grand = src
        .insert(
            Parent::Node(doc_a),
            Node::paragraph("Grandchild A1").unwrap(),
        )
        .unwrap();
    let child_b = src
        .insert(Parent::Node(doc_a), Node::paragraph("Child B").unwrap())
        .unwrap();
    src.wrap_in_list_block_many(&[parent, child_a, grand, child_b], ListStyle::Bullet)
        .unwrap();
    src.indent(child_a).unwrap();
    src.indent(grand).unwrap();
    src.indent(grand).unwrap();
    src.indent(child_b).unwrap();

    e_src.body.rebuild(&src);
    select_texts(&mut e_src, &["Child A", "Grandchild A1", "Child B"]);

    let payload = capture(&e_src, &src).expect("copy nested sub-list");
    let Payload::Rows(ref copied, source) = payload else {
        panic!("expected rows");
    };
    assert_eq!(
        copied
            .iter()
            .map(|r| r.list.map(|l| l.depth))
            .collect::<Vec<_>>(),
        vec![Some(0), Some(1), Some(0)],
        "shallowest selected list item must rebase to depth 0"
    );
    assert_eq!(
        render(&src, &payload),
        "- Child A\n  - Grandchild A1\n- Child B"
    );
    let html = cf_html(&src, &payload).expect("html");
    assert!(
        html.contains("<ul><li>Child A<ul><li>Grandchild A1</li></ul></li><li>Child B</li></ul>"),
        "rebased HTML must keep siblings as siblings: {html}"
    );

    let (mut dst, doc_b, mut e_dst) = doc_with_editor("Target");
    let landing = dst
        .insert(Parent::Node(doc_b), Node::paragraph("Intro").unwrap())
        .unwrap();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(landing);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, copied, source));

    assert_eq!(
        visible_list_shape(&e_dst),
        vec![
            ("Intro".into(), None, 0),
            ("Child A".into(), Some(ListStyle::Bullet), 1),
            ("Grandchild A1".into(), Some(ListStyle::Bullet), 2),
            ("Child B".into(), Some(ListStyle::Bullet), 1),
        ]
    );
}

/// Mixing nested `ListBlock` containers (style change: Numbered → Bullet) with
/// Tab-indented direct children inside the inner list preserves all three
/// levels and marker styles.
#[test]
fn copy_paste_preserves_mixed_list_block_and_direct_child_nesting() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("Mixed");
    let outer = src
        .insert(Parent::Node(doc_a), Node::list_block().unwrap())
        .unwrap();
    src.set_list_style(outer, Some(ListStyle::Numbered))
        .unwrap();
    let one = src
        .insert(Parent::Node(outer), Node::paragraph("one").unwrap())
        .unwrap();
    let inner = src
        .insert(Parent::Node(one), Node::list_block().unwrap())
        .unwrap();
    src.set_list_style(inner, Some(ListStyle::Bullet)).unwrap();
    let alpha = src
        .insert(Parent::Node(inner), Node::paragraph("alpha").unwrap())
        .unwrap();
    let sub_alpha = src
        .insert(Parent::Node(alpha), Node::paragraph("sub alpha").unwrap())
        .unwrap();
    let two = src
        .insert(Parent::Node(outer), Node::paragraph("two").unwrap())
        .unwrap();
    let _ = (sub_alpha, two);

    e_src.body.rebuild(&src);
    select_all_body_rows(&mut e_src);

    let Payload::Rows(copied, source) = capture(&e_src, &src).expect("copy mixed list") else {
        panic!("expected rows");
    };
    assert_eq!(
        copied.iter().map(|r| r.list).collect::<Vec<_>>(),
        vec![
            Some(CopiedListSpec {
                style: ListStyle::Numbered,
                depth: 0
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 1
            }),
            Some(CopiedListSpec {
                style: ListStyle::Bullet,
                depth: 2
            }),
            Some(CopiedListSpec {
                style: ListStyle::Numbered,
                depth: 0
            }),
        ]
    );

    let (mut dst, doc_b, mut e_dst) = doc_with_editor("Target");
    let landing = dst
        .insert(Parent::Node(doc_b), Node::paragraph("").unwrap())
        .unwrap();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(landing);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, &copied, source));

    assert_eq!(
        visible_list_shape(&e_dst),
        vec![
            (String::new(), None, 0),
            ("one".into(), Some(ListStyle::Numbered), 1),
            ("alpha".into(), Some(ListStyle::Bullet), 2),
            ("sub alpha".into(), Some(ListStyle::Bullet), 3),
            ("two".into(), Some(ListStyle::Numbered), 1),
        ]
    );

    // Exactly two ListBlocks: outer Numbered + inner Bullet (no third ListBlock
    // for same-style "sub alpha").
    let list_blocks = dst
        .walk_under(doc_b)
        .unwrap()
        .into_iter()
        .filter(|(id, _)| dst.kind_of(*id) == Some(Kind::ListBlock))
        .count();
    assert_eq!(list_blocks, 2);
}

/// Pasting a nested bullet list while the caret sits inside an existing bullet
/// list splices the items into that list at the caret's level instead of
/// nesting a redundant `ListBlock` inside a `ListBlock`.
#[test]
fn pasting_nested_bullet_list_into_existing_bullet_list_splices_cleanly() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("Source");
    let a = src
        .insert(Parent::Node(doc_a), Node::paragraph("A").unwrap())
        .unwrap();
    let a1 = src
        .insert(Parent::Node(doc_a), Node::paragraph("A1").unwrap())
        .unwrap();
    let b = src
        .insert(Parent::Node(doc_a), Node::paragraph("B").unwrap())
        .unwrap();
    src.wrap_in_list_block_many(&[a, a1, b], ListStyle::Bullet)
        .unwrap();
    src.indent(a1).unwrap();
    e_src.body.rebuild(&src);
    select_all_body_rows(&mut e_src);
    let Payload::Rows(copied, source) = capture(&e_src, &src).expect("copy") else {
        panic!("expected rows");
    };

    // Case 1: paste after a top-level bullet in an existing bullet list.
    let (mut dst, doc_b, mut e_dst) = doc_with_editor("Dest");
    let first = dst
        .insert(Parent::Node(doc_b), Node::paragraph("First").unwrap())
        .unwrap();
    let last = dst
        .insert(Parent::Node(doc_b), Node::paragraph("Last").unwrap())
        .unwrap();
    dst.wrap_in_list_block_many(&[first, last], ListStyle::Bullet)
        .unwrap();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(first);
    e_dst.place_caret(5);
    assert!(paste_rows(&mut e_dst, &mut dst, &copied, source));

    assert_eq!(
        visible_list_shape(&e_dst),
        vec![
            ("First".into(), Some(ListStyle::Bullet), 1),
            ("A".into(), Some(ListStyle::Bullet), 1),
            ("A1".into(), Some(ListStyle::Bullet), 2),
            ("B".into(), Some(ListStyle::Bullet), 1),
            ("Last".into(), Some(ListStyle::Bullet), 1),
        ]
    );
    let list_blocks = dst
        .walk_under(doc_b)
        .unwrap()
        .into_iter()
        .filter(|(id, _)| dst.kind_of(*id) == Some(Kind::ListBlock))
        .count();
    assert_eq!(
        list_blocks, 1,
        "splicing into a matching ListBlock must not nest a second ListBlock"
    );

    // Case 2: paste after a nested bullet item splices at that nested level.
    let (mut dst2, doc_c, mut e_dst2) = doc_with_editor("NestedDest");
    let top = dst2
        .insert(Parent::Node(doc_c), Node::paragraph("Top").unwrap())
        .unwrap();
    let sub1 = dst2
        .insert(Parent::Node(doc_c), Node::paragraph("Sub1").unwrap())
        .unwrap();
    let sub2 = dst2
        .insert(Parent::Node(doc_c), Node::paragraph("Sub2").unwrap())
        .unwrap();
    dst2.wrap_in_list_block_many(&[top, sub1, sub2], ListStyle::Bullet)
        .unwrap();
    dst2.indent(sub1).unwrap();
    dst2.indent(sub2).unwrap();
    e_dst2.body.rebuild(&dst2);
    e_dst2.body.focus_on(sub1);
    e_dst2.place_caret(4);
    assert!(paste_rows(&mut e_dst2, &mut dst2, &copied, source));

    assert_eq!(
        visible_list_shape(&e_dst2),
        vec![
            ("Top".into(), Some(ListStyle::Bullet), 1),
            ("Sub1".into(), Some(ListStyle::Bullet), 2),
            ("A".into(), Some(ListStyle::Bullet), 2),
            ("A1".into(), Some(ListStyle::Bullet), 3),
            ("B".into(), Some(ListStyle::Bullet), 2),
            ("Sub2".into(), Some(ListStyle::Bullet), 2),
        ]
    );
    let list_blocks = dst2
        .walk_under(doc_c)
        .unwrap()
        .into_iter()
        .filter(|(id, _)| dst2.kind_of(*id) == Some(Kind::ListBlock))
        .count();
    assert_eq!(list_blocks, 1);
}

/// Pasting a nested bullet list onto a blank bullet item (`• |`) reuses that
/// blank bullet so no stray empty bullet stays above the pasted list, and one
/// undo restores the empty bullet cleanly.
#[test]
fn pasting_nested_bullet_list_into_blank_bullet_reuses_it_and_undoes_in_one_step() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("Source");
    let a = src
        .insert(Parent::Node(doc_a), Node::paragraph("A").unwrap())
        .unwrap();
    let a1 = src
        .insert(Parent::Node(doc_a), Node::paragraph("A1").unwrap())
        .unwrap();
    let b = src
        .insert(Parent::Node(doc_a), Node::paragraph("B").unwrap())
        .unwrap();
    src.wrap_in_list_block_many(&[a, a1, b], ListStyle::Bullet)
        .unwrap();
    src.indent(a1).unwrap();
    e_src.body.rebuild(&src);
    select_all_body_rows(&mut e_src);
    let Payload::Rows(copied, source) = capture(&e_src, &src).expect("copy") else {
        panic!("expected rows");
    };

    let (mut dst, doc_b, mut e_dst) = doc_with_editor("Dest");
    let blank = dst
        .insert(Parent::Node(doc_b), Node::paragraph("").unwrap())
        .unwrap();
    dst.wrap_in_list_block(blank, ListStyle::Bullet).unwrap();
    dst.checkpoint();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(blank);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, &copied, source));

    assert_eq!(
        visible_list_shape(&e_dst),
        vec![
            ("A".into(), Some(ListStyle::Bullet), 1),
            ("A1".into(), Some(ListStyle::Bullet), 2),
            ("B".into(), Some(ListStyle::Bullet), 1),
        ]
    );

    // One undo removes the pasted list and returns the single blank bullet.
    assert!(dst.undo().unwrap());
    e_dst.body.rebuild(&dst);
    assert_eq!(
        visible_list_shape(&e_dst),
        vec![(String::new(), Some(ListStyle::Bullet), 1)]
    );
}

/// Hidden completed children carried along by a parent copy still read their
/// list style and nesting depth from the document tree rather than `Body::rows`.
#[test]
fn copy_paste_preserves_hidden_completed_child_inside_checklist() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("Checklist");
    let parent = src
        .insert(Parent::Node(doc_a), Node::paragraph("Parent").unwrap())
        .unwrap();
    let done_child = src
        .insert(Parent::Node(doc_a), Node::paragraph("Done child").unwrap())
        .unwrap();
    src.wrap_in_list_block_many(&[parent, done_child], ListStyle::Checkbox)
        .unwrap();
    src.indent(done_child).unwrap();
    koru_core::tasks::faithful_import::restore_done(&mut src, done_child, true).unwrap();

    e_src.body.hide_completed = true;
    e_src.body.rebuild(&src);
    assert!(
        e_src.body.row(done_child).is_none(),
        "completed child is hidden from visible rows"
    );
    e_src.body.focus_on(parent);
    e_src.place_caret(0);

    let Payload::Rows(copied, source) =
        capture(&e_src, &src).expect("copy parent with hidden child")
    else {
        panic!("expected rows");
    };
    assert_eq!(
        copied.iter().map(|r| r.list).collect::<Vec<_>>(),
        vec![
            Some(CopiedListSpec {
                style: ListStyle::Checkbox,
                depth: 0
            }),
            Some(CopiedListSpec {
                style: ListStyle::Checkbox,
                depth: 1
            }),
        ]
    );

    let (mut dst, doc_b, mut e_dst) = doc_with_editor("Target");
    let landing = dst
        .insert(Parent::Node(doc_b), Node::paragraph("").unwrap())
        .unwrap();
    e_dst.body.rebuild(&dst);
    e_dst.body.focus_on(landing);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, &copied, source));

    assert_eq!(
        visible_list_shape(&e_dst),
        vec![
            (String::new(), None, 0),
            ("Parent".into(), Some(ListStyle::Checkbox), 1),
            ("Done child".into(), Some(ListStyle::Checkbox), 2),
        ]
    );
}

/// Invisible `ListBlock` containers must not inflate `CopiedRow::depth` when a
/// nested list is pasted into a non-flat outline: a sibling after a deeper
/// nested `ListBlock` must remain a sibling, not sink under the deeper item.
#[test]
fn copy_paste_nested_list_blocks_into_non_flat_outline_keeps_sibling_depth() {
    let (mut src, doc_a, mut e_src) = doc_with_editor("Blocks");
    let outer = src
        .insert(Parent::Node(doc_a), Node::list_block().unwrap())
        .unwrap();
    src.set_list_style(outer, Some(ListStyle::Numbered))
        .unwrap();
    let one = src
        .insert(Parent::Node(outer), Node::paragraph("one").unwrap())
        .unwrap();
    let mid_list = src
        .insert(Parent::Node(one), Node::list_block().unwrap())
        .unwrap();
    src.set_list_style(mid_list, Some(ListStyle::Bullet))
        .unwrap();
    let a = src
        .insert(Parent::Node(mid_list), Node::paragraph("a").unwrap())
        .unwrap();
    let deep_list = src
        .insert(Parent::Node(a), Node::list_block().unwrap())
        .unwrap();
    src.set_list_style(deep_list, Some(ListStyle::Bullet))
        .unwrap();
    let deep = src
        .insert(Parent::Node(deep_list), Node::paragraph("deep").unwrap())
        .unwrap();
    let b = src
        .insert(Parent::Node(mid_list), Node::paragraph("b").unwrap())
        .unwrap();
    let _ = (deep, b);

    e_src.body.rebuild(&src);
    select_all_body_rows(&mut e_src);
    let Payload::Rows(copied, source) = capture(&e_src, &src).expect("copy") else {
        panic!("expected rows");
    };
    assert_eq!(
        copied.iter().map(|r| r.depth).collect::<Vec<_>>(),
        vec![0, 1, 2, 1],
        "invisible ListBlock containers must not inflate outline depth"
    );

    let mut dst = WorkspaceDoc::create(WorkspaceId::new(), "outline").unwrap();
    let top = dst
        .insert(Parent::Root, Node::task("top").unwrap())
        .unwrap();
    dst.enable_undo();
    let mut e_dst = Editor::over(&dst);
    e_dst.set_viewport(900.0, 560.0);
    e_dst.body.focus_on(top);
    e_dst.place_caret(0);
    assert!(paste_rows(&mut e_dst, &mut dst, &copied, source));

    let outline: Vec<_> = e_dst
        .body
        .rows
        .iter()
        .map(|r| (r.text.as_str(), r.depth))
        .collect();
    assert_eq!(
        outline,
        vec![("top", 0), ("one", 0), ("a", 1), ("deep", 2), ("b", 1),]
    );
}
