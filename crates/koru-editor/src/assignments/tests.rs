// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{Editing, Editor, OpenWhere, rowlayout};
use koru_core::{Parent, WorkspaceDoc, WorkspaceId, attributes::bot_assignment};

fn doc() -> WorkspaceDoc {
    WorkspaceDoc::create(WorkspaceId::new(), "Assignments").unwrap()
}

fn paragraph(ws: &mut WorkspaceDoc, text: &str) -> NodeId {
    ws.insert(Parent::Root, Node::paragraph(text).unwrap())
        .unwrap()
}

fn work() -> (usize, usize) {
    rowlayout::WORK.with(|counter| counter.replace((0, 0)))
}

#[test]
fn assignment_copy_reuses_live_projection_and_keeps_its_own_offline_label() {
    let mut ws = doc();
    let node = paragraph(&mut ws, "");
    let copy = paragraph(&mut ws, "");
    let thread = Uuid::new_v4();
    let original = bot_assignment(thread, "CFO");
    ws.insert_pill(node, 0, &original).unwrap();
    let mut editor = Editor::over(&ws);
    let captions = HashMap::from([(
        thread,
        Caption {
            avatar: 2.into(),
            mark: AssignmentMark::Glyph(koru_draw::icons::DOCUMENT),
            origin: Some(node),
            label: "CFO | Investors".into(),
            linked: "CFO · Plan | Investors".into(),
        },
    )]);
    assert!(editor.set_assignment_captions(&captions, true));
    let other = bot_assignment(thread, "CFO · Plan");
    ws.insert_pill(copy, 0, &other).unwrap();
    editor.body.refresh(&ws, copy);
    assert_eq!(editor.body.assignment_threads().count(), 2);
    assert_eq!(
        editor.body.row(copy).unwrap().pills[&other.id].label,
        "CFO · Plan | Investors"
    );
    assert!(editor.set_assignment_captions(&HashMap::new(), true));
    assert_eq!(
        editor.body.row(copy).unwrap().pills[&other.id].label,
        "CFO · Plan"
    );
    assert_eq!(
        editor.body.row(node).unwrap().pills[&original.id].label,
        "CFO"
    );
    ws.delete_text(copy, 0..koru_core::text::ANCHOR_LEN)
        .unwrap();
    editor.body.refresh(&ws, copy);
    assert_eq!(
        editor.body.assignment_threads().collect::<Vec<_>>(),
        [thread]
    );
}

fn pill_bounds(editor: &Editor, row: usize) -> (f32, f32, f32, f32) {
    let row = &editor.body.rows[row];
    let cache = &editor.view.engine.pills;
    let mut bounds = None;
    rowlayout::visit_pills(row, cache, |id, _, visual, x, y, w, h| {
        assert!(w > 0.0 && h > 0.0 && visual.inline_ascent > 0.0);
        assert!(y + h <= row.height + 0.01);
        assert_eq!(
            rowlayout::pill_at(row, cache, x + w / 2.0, y + h / 2.0),
            Some(id)
        );
        assert!(
            row.layout
                .lines()
                .any(|line| (line.metrics().baseline - y - visual.inline_ascent).abs() < 0.01)
        );
        bounds = Some((x, y, w, h));
    });
    bounds.expect("a painted assignment")
}

#[test]
fn assignment_inline_geometry_and_click_and_keyboard_activation() {
    let mut ws = doc();
    let thread = Uuid::new_v4();
    for text in [
        "",
        "Plain",
        "",
        "before and after",
        "A longer line with a number of words before the pill ",
    ] {
        paragraph(&mut ws, text);
    }
    let mut editor = Editor::over(&ws);
    for (i, offset) in [(2, 0), (3, 7), (4, editor.body.rows[4].text.len())] {
        ws.insert_pill(
            editor.body.rows[i].id,
            offset,
            &bot_assignment(thread, "CFO"),
        )
        .unwrap();
    }
    editor.body.rebuild(&ws);
    editor.set_viewport(300.0, 500.0);
    let plain = editor.body.rows[1]
        .layout
        .get(0)
        .unwrap()
        .metrics()
        .baseline;
    for (i, row) in editor.body.rows.iter().enumerate() {
        let line = row.layout.get(0).unwrap();
        assert!(
            row.height > 0.0 && line.metrics().baseline > 0.0 && line.metrics().line_height > 0.0
        );
        let caret = rowlayout::caret_geometry_at(row, &editor.view.engine.pills, 0, 1.0);
        assert!(caret.x1 > caret.x0 && caret.y1 > caret.y0);
        if i >= 2 {
            let (x, y, w, h) = pill_bounds(&editor, i);
            if i == 2 {
                assert!((x - caret.x0 as f32).abs() < 1.0);
                assert!(caret.y0 as f32 <= y + h && caret.y1 as f32 >= y);
            }
            assert!(w > 0.0);
            assert!((line.metrics().baseline - plain).abs() < 0.01);
        }
    }
    assert!(editor.body.rows[4].layout.len() > 1);
    let (x, y, w, h) = pill_bounds(&editor, 2);
    let row = &editor.body.rows[2];
    let attr = *row.pills.keys().next().unwrap();
    assert!(editor.mouse_down(
        &mut ws,
        row.text_x() + x + w / 2.0,
        row.y + y + h / 2.0,
        false
    ));
    assert_eq!(
        editor.take_wants_assignment_open(),
        Some((thread, OpenWhere::SameTab))
    );
    editor.view.selected_pill = Some((2, attr));
    assert_eq!(
        editor.pill_key(
            &mut ws,
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
            None,
            winit::keyboard::ModifiersState::empty()
        ),
        Some(true)
    );
    assert_eq!(
        editor.take_wants_assignment_open(),
        Some((thread, OpenWhere::SameTab))
    );
    let title = "ملف | Seed +2";
    let mut captions = HashMap::from([(
        thread,
        Caption {
            mark: AssignmentMark::Artifact {
                glyph: koru_draw::icons::FILE,
                title_bytes: title.len(),
            },
            avatar: 1.into(),
            origin: None,
            label: format!("CFO | {title}"),
            linked: format!("CFO | {title}"),
        },
    )]);
    // With enough room, adding two faces moves only the divider.
    editor.set_viewport(600., 500.);
    assert!(editor.set_assignment_captions(&captions, true));
    let single = editor.assignment_splits()[0];
    captions.get_mut(&thread).unwrap().avatar =
        [(1, 'C'), (2, 'E'), (3, 'D')].into_iter().collect();
    assert!(editor.set_assignment_captions(&captions, true));
    let parts = editor.assignment_splits();
    assert_eq!(parts.len(), 3);
    assert!(parts[0].bot.w > single.bot.w);
    assert!((parts[0].artifact.w - single.artifact.w).abs() < 0.02);
    let full_width = parts[0].bot.w + parts[0].artifact.w;
    // Even the narrowest column must keep a leading assignment on the
    // first line. The strut cannot occupy a line by itself.
    for width in [188., 300.] {
        editor.set_viewport(width, 500.);
        let row = &editor.body.rows[2];
        let available = rowlayout::text_available_width(row, width);
        let (_, _, w, _) = pill_bounds(&editor, 2);
        assert!(
            w <= available + 0.01 && w < full_width,
            "{w} in {available} of {full_width}"
        );
        assert_eq!(row.layout.len(), 1, "no empty first line");
        assert!((row.layout.get(0).unwrap().metrics().baseline - plain).abs() < 0.01);
        assert_eq!(row.pills[&attr].label, format!("CFO | {title}"));
        let split = editor.assignment_splits()[0];
        assert!(split.bot.w > 0. && split.artifact.w > 0.);
        assert!((split.bot.w + split.artifact.w - w).abs() < 0.02);
        assert!(editor.body.rows[4].layout.len() > 1);
    }
    let parts = editor.assignment_splits();
    let row = &editor.body.rows[2];
    let caret = rowlayout::caret_geometry_at(row, &editor.view.engine.pills, 0, 1.);
    let (x, y, _, h) = pill_bounds(&editor, 2);
    assert!((x - caret.x0 as f32).abs() < 1.);
    assert!(caret.y0 as f32 <= y + h && caret.y1 as f32 >= y);
    assert!((row.layout.get(0).unwrap().metrics().baseline - plain).abs() < 0.01);
    for (i, split) in parts.iter().enumerate() {
        let (_, _, w, h) = pill_bounds(&editor, i + 2);
        assert!(split.bot.w > 0. && split.artifact.w > 0.);
        assert!((split.bot.w + split.artifact.w - w).abs() < 0.02);
        assert_eq!(split.bot.h, h);
        assert!((split.bot.x + split.bot.w - split.artifact.x).abs() < 0.02);
        let (x, y) = split.artifact.centre();
        assert!(editor.mouse_down(&mut ws, x, y, false));
        assert_eq!(
            editor.take_wants_artifact_open().unwrap().artifact,
            split.artifact
        );
        let (x, y) = split.bot.centre();
        assert!(editor.mouse_down(&mut ws, x, y, false));
        assert_eq!(
            editor.take_wants_assignment_open(),
            Some((thread, OpenWhere::SameTab))
        );
    }
    editor.view.selected_pill = Some((2, attr));
    for key in [
        winit::keyboard::NamedKey::ArrowRight,
        winit::keyboard::NamedKey::Enter,
    ] {
        assert_eq!(
            editor.pill_key(
                &mut ws,
                &winit::keyboard::Key::Named(key),
                None,
                winit::keyboard::ModifiersState::empty()
            ),
            Some(true)
        );
    }
    assert_eq!(editor.take_wants_artifact_open().unwrap().thread, thread);
}

#[test]
fn assignment_updates_only_one_of_500_rows_and_preserves_scroll_anchor() {
    let mut ws = doc();
    let thread = Uuid::new_v4();
    let mut ids = Vec::new();
    for _ in 0..500 {
        ids.push(paragraph(&mut ws, "Investors brief "));
    }
    let node = ids[4];
    let attr = bot_assignment(thread, "CFO");
    ws.insert_pill(node, "Investors brief ".len(), &attr)
        .unwrap();
    let mut editor = Editor::over(&ws);
    editor.set_viewport(320.0, 300.0);
    let inset = editor.top_inset();
    rowlayout::reflow_all(&mut editor.view.engine, &mut editor.body, 320.0, inset);
    let i = editor
        .body
        .rows
        .iter()
        .position(|row| row.id == node)
        .unwrap();
    assert_eq!(editor.body.rows.len(), 500);
    let anchor = i + 1;
    editor.body.focus = anchor;
    editor.view.scroll = editor.body.rows[anchor].y;
    let old_scroll = editor.view.scroll;
    let old_height = editor.body.rows[i].height;
    let caret = editor.caret_screen_rect().unwrap();
    let old_y = editor.body.rows[499].y;
    let version = ws.version();
    let labels = |label: &str, avatar| {
        HashMap::from([(
            thread,
            Caption {
                mark: AssignmentMark::Working,
                avatar,
                label: label.into(),
                linked: label.into(),
                origin: Some(node),
            },
        )])
    };
    work();
    assert!(editor.set_assignment_captions(&labels("CFO", 1.into()), true));
    assert_eq!(work(), (0, 0), "avatar-only repaint");
    assert_eq!(
        editor.body.rows[i].pills[&attr.id].kind,
        PillKind::Assignment(1.into(), AssignmentMark::Working)
    );
    let wider = labels("CFO | Seed Investors Brief +2", 1.into());
    assert!(!editor.set_assignment_captions(&wider, false));
    assert_eq!(work(), (0, 0), "hidden");
    assert!(editor.set_assignment_captions(&wider, true));
    let (shaped, positioned) = work();
    assert_eq!(shaped, 1);
    assert!(positioned > 0);
    let delta = editor.body.rows[i].height - old_height;
    assert!(delta > 0.0, "a real wrap");
    assert_eq!(editor.view.scroll, old_scroll + delta);
    assert_eq!(editor.body.rows[499].y, old_y + delta);
    let after = editor.caret_screen_rect().unwrap();
    assert_eq!(
        (after.x, after.y, after.w, after.h),
        (caret.x, caret.y, caret.w, caret.h)
    );
    assert_eq!(editor.body.rows[anchor].y, editor.view.scroll);
    let (x, y) = after.centre();
    assert!(editor.mouse_down(&mut ws, x, y, false));
    assert_eq!(editor.body.focus, anchor);
    pill_bounds(&editor, i);
    assert_eq!(ws.version(), version, "updates never rewrite the CRDT");
    assert!(editor.set_assignment_captions(&HashMap::new(), true));
    assert_eq!(&editor.body.rows[i].pills[&attr.id].label, "CFO");
    assert_eq!(editor.view.scroll, old_scroll);
    work();
    let room = labels(
        "3 bots · Working",
        [(1, 'C'), (2, 'E'), (3, 'D')].into_iter().collect(),
    );
    assert!(editor.set_assignment_captions(&room, true));
    assert_eq!(work().0, 1, "one room in 500 rows");
    let changed = labels(
        "3 bots · Working",
        [(1, 'C'), (4, 'S'), (3, 'D')].into_iter().collect(),
    );
    assert!(editor.set_assignment_captions(&changed, true));
    assert_eq!(
        work(),
        (0, 0),
        "a same-width face replacement only repaints"
    );
    assert!(!editor.set_assignment_captions(&changed, true));
    assert_eq!(work(), (0, 0), "unchanged summary");
    assert_eq!(ws.version(), version);
}
