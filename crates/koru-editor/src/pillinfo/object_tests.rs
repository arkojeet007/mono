// SPDX-License-Identifier: MPL-2.0

//! **An inline object in a live editor**: where it sits in a line, how it is
//! opened, and what the window's pushed names and states do to it
//! (ADR-000-objectlinks). The stored record is held still by
//! `koru-core/tests/object_links.rs`; the reading of one record into a pill
//! by the tests in `pillinfo.rs`.

use std::collections::HashMap;

use koru_core::attributes::{ObjectKind, bot_object, chat_object, project_object, session_object};
use koru_core::{AttrId, Node, NodeId, Parent, WorkspaceDoc, WorkspaceId};
use koru_draw::pill::{ObjectGlyph, PillKind};
use uuid::Uuid;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::{ObjectPresentation, object_entity_key};
use crate::view_state::{ObjectRef, Reference};
use crate::{Editing, Editor, OpenWhere, rowlayout};

fn doc() -> WorkspaceDoc {
    WorkspaceDoc::create(WorkspaceId::new(), "Objects").unwrap()
}

fn paragraph(ws: &mut WorkspaceDoc, text: &str) -> NodeId {
    ws.insert(Parent::Root, Node::paragraph(text).unwrap())
        .unwrap()
}

/// The one pill of a row: where it is painted, having checked that it is
/// inside the row, that a press in its middle finds it, and that it sits on
/// a line's baseline like a word.
fn pill_bounds(editor: &Editor, row: usize) -> (AttrId, f32, f32, f32, f32) {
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
        bounds = Some((id, x, y, w, h));
    });
    bounds.expect("a painted object")
}

fn press_middle(editor: &mut Editor, ws: &mut WorkspaceDoc, row: usize, ctrl: bool) -> bool {
    let (_, x, y, w, h) = pill_bounds(editor, row);
    let at = &editor.body.rows[row];
    let (px, py) = (at.text_x() + x + w / 2.0, at.y + y + h / 2.0);
    editor.mouse_down(ws, px, py, ctrl)
}

/// **A chat object is a word in its line.** Leading an empty paragraph,
/// between words, and at the end of a line that wraps: the text keeps the
/// baseline a plain paragraph has, the object stays inside its row, the caret
/// before a leading one stands at its left edge, and no row gains an empty
/// line for it.
#[test]
fn a_chat_object_sits_in_the_line_like_a_word() {
    let mut ws = doc();
    let chat = Uuid::new_v4();
    for text in [
        "",
        "Plain",
        "",
        "before and after",
        "A longer line with a number of words before the object ",
    ] {
        paragraph(&mut ws, text);
    }
    let mut editor = Editor::over(&ws);
    for (i, offset) in [(2, 0), (3, 7), (4, editor.body.rows[4].text.len())] {
        ws.insert_pill(
            editor.body.rows[i].id,
            offset,
            &chat_object(chat, "Compare the vendor quotes", "Chat"),
        )
        .unwrap();
    }
    editor.body.rebuild(&ws);
    for width in [300.0, 188.0, 600.0] {
        editor.set_viewport(width, 500.0);
        let plain = editor.body.rows[1]
            .layout
            .get(0)
            .unwrap()
            .metrics()
            .baseline;
        for i in 2..=4 {
            let row = &editor.body.rows[i];
            let line = row.layout.get(0).unwrap();
            assert!(
                (line.metrics().baseline - plain).abs() < 0.01,
                "row {i} at {width}: the object moved the baseline"
            );
            let (_, x, y, w, h) = pill_bounds(&editor, i);
            let available = rowlayout::text_available_width(row, width);
            assert!(
                w <= available + 0.01,
                "row {i} at {width}: {w} in {available}"
            );
            if i == 2 {
                assert_eq!(row.layout.len(), 1, "no empty first line at {width}");
                let caret = rowlayout::caret_geometry_at(row, &editor.view.engine.pills, 0, 1.0);
                assert!((x - caret.x0 as f32).abs() < 1.0);
                assert!(caret.y0 as f32 <= y + h && caret.y1 as f32 >= y);
            }
        }
        if width < 400.0 {
            assert!(editor.body.rows[4].layout.len() > 1, "the long row wraps");
        }
    }
}

/// **One click rule, the one every reference has**: a click opens it here,
/// Ctrl in a background tab, Enter on a selected one opens it too, and Alt
/// asks where. A chat object goes out as an *object*, never as a chat link,
/// because the two open by different rules.
#[test]
fn a_chat_object_opens_by_click_by_enter_and_asks_where_on_alt() {
    let mut ws = doc();
    let chat = Uuid::new_v4();
    let node = paragraph(&mut ws, "Ask about ");
    ws.insert_pill(
        node,
        "Ask about ".len(),
        &chat_object(chat, "Quotes", "Chat"),
    )
    .unwrap();
    let mut editor = Editor::over(&ws);
    editor.set_viewport(600.0, 400.0);

    assert!(press_middle(&mut editor, &mut ws, 0, false));
    assert_eq!(
        editor.take_wants_object_open(),
        Some((ObjectRef::Chat(chat), OpenWhere::SameTab))
    );
    assert!(editor.take_wants_object_open().is_none(), "asked once");
    assert!(
        editor.take_wants_chat_open().is_none(),
        "a chat object is not a chat link"
    );

    assert!(press_middle(&mut editor, &mut ws, 0, true));
    assert_eq!(
        editor.take_wants_object_open(),
        Some((ObjectRef::Chat(chat), OpenWhere::BackgroundTab))
    );

    let (attr, ..) = pill_bounds(&editor, 0);
    editor.view.selected_pill = Some((0, attr));
    assert_eq!(
        editor.pill_key(
            &mut ws,
            &Key::Named(NamedKey::Enter),
            None,
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert_eq!(
        editor.take_wants_object_open(),
        Some((ObjectRef::Chat(chat), OpenWhere::SameTab))
    );

    editor.view.mods = ModifiersState::ALT;
    assert!(press_middle(&mut editor, &mut ws, 0, false));
    assert_eq!(
        editor.take_wants_place_chooser(),
        Some(Reference::ChatObject(chat))
    );
    assert!(editor.take_wants_object_open().is_none());
}

/// **Every kind of object asks the window for what it names**, by its own
/// id. Only a chat has a place to choose, so Alt on the others is a click.
#[test]
fn each_kind_of_object_asks_for_its_own_thing() {
    let mut ws = doc();
    let (bot, project, session) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    for (attr, _) in [
        (bot_object(bot, "CFO", "Bot"), 0),
        (project_object(&project.to_string(), "Site", "Project"), 1),
        (session_object(&session.to_string(), "build", "Terminal"), 2),
    ] {
        let node = paragraph(&mut ws, "See ");
        ws.insert_pill(node, "See ".len(), &attr).unwrap();
    }
    let mut editor = Editor::over(&ws);
    editor.set_viewport(600.0, 400.0);
    for (row, expected) in [
        ObjectRef::Bot(bot),
        ObjectRef::Project(project),
        ObjectRef::Session(session),
    ]
    .into_iter()
    .enumerate()
    {
        editor.view.mods = ModifiersState::empty();
        assert!(press_middle(&mut editor, &mut ws, row, false));
        assert_eq!(
            editor.take_wants_object_open(),
            Some((expected, OpenWhere::SameTab))
        );
        editor.view.mods = ModifiersState::ALT;
        assert!(press_middle(&mut editor, &mut ws, row, false));
        assert!(editor.take_wants_place_chooser().is_none());
        assert_eq!(
            editor.take_wants_object_open(),
            Some((expected, OpenWhere::SameTab))
        );
    }
}

fn presentation(name: Option<&str>, unavailable: bool) -> ObjectPresentation {
    ObjectPresentation {
        name: name.map(str::to_owned),
        unavailable,
        face: None,
    }
}

/// **The window's answer is drawn, and the document is not touched.** A
/// current name replaces the stored label on screen; a definite "not here"
/// dims the object; an object the window has not heard about keeps what it
/// draws; and all of it survives the row being re-read, which every remote
/// edit does.
#[test]
fn pushed_names_and_states_are_drawn_and_survive_a_refresh() {
    let mut ws = doc();
    let (known, gone, unheard) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let node = paragraph(&mut ws, "abc");
    let attrs = [
        chat_object(known, "First words of the message", "Chat"),
        chat_object(gone, "Old plan", "Chat"),
        chat_object(unheard, "Somewhere else", "Chat"),
    ];
    for (offset, attr) in attrs.iter().enumerate().rev() {
        ws.insert_pill(node, offset, attr).unwrap();
    }
    let mut editor = Editor::over(&ws);
    editor.set_viewport(900.0, 400.0);
    let key = |chat: Uuid| object_entity_key(ObjectKind::Chat, &chat.to_string());
    let pushed = HashMap::from([
        (key(known), presentation(Some("Pricing review"), false)),
        (key(gone), presentation(None, true)),
    ]);
    assert!(editor.set_object_pills(&pushed));
    assert!(!editor.set_object_pills(&pushed), "the same answer again");
    let read = |editor: &Editor, attr: AttrId| {
        let info = &editor.body.row(node).unwrap().pills[&attr];
        (info.label.clone(), info.dangling, info.kind)
    };
    let chat = PillKind::Object(ObjectGlyph::Chat);
    let expected = [
        ("Pricing review".to_owned(), false, chat),
        ("Old plan".to_owned(), true, chat),
        ("Somewhere else".to_owned(), false, chat),
    ];
    for (attr, expected) in attrs.iter().zip(&expected) {
        assert_eq!(&read(&editor, attr.id), expected);
    }

    // A remote edit re-reads the row from the document, where the label is
    // still the stored one.
    ws.insert_text(node, 0, "x").unwrap();
    editor.body.refresh(&ws, node);
    for (attr, expected) in attrs.iter().zip(&expected) {
        assert_eq!(&read(&editor, attr.id), expected, "lost on a refresh");
    }

    // It comes back: no longer dimmed, and named.
    let back = HashMap::from([(key(gone), presentation(Some("Old plan, renamed"), false))]);
    assert!(editor.set_object_pills(&back));
    assert_eq!(
        read(&editor, attrs[1].id),
        ("Old plan, renamed".to_owned(), false, chat)
    );
    assert_eq!(
        read(&editor, attrs[0].id).0,
        "Pricing review",
        "an object the push does not mention is left alone"
    );

    // Nothing above wrote to the document but the one typed letter.
    ws.delete_text(node, 0..1).unwrap();
    let stored = ws.read(node).unwrap();
    let mut labels: Vec<String> = stored
        .content
        .attrs()
        .iter()
        .map(|attr| attr.label.clone().unwrap())
        .collect();
    labels.sort();
    assert_eq!(
        labels,
        ["First words of the message", "Old plan", "Somewhere else"]
    );
}

/// **A Bot object takes its current name and face**, under the Bot's own id
/// — the key a Bot chip in a chat composer already uses — and keeps its `@`.
#[test]
fn a_bot_object_takes_its_current_name_and_face() {
    let mut ws = doc();
    let bot = Uuid::new_v4();
    let node = paragraph(&mut ws, "");
    let attr = bot_object(bot, "CFO", "Bot");
    ws.insert_pill(node, 0, &attr).unwrap();
    let mut editor = Editor::over(&ws);
    editor.set_viewport(600.0, 400.0);
    let info = &editor.body.row(node).unwrap().pills[&attr.id];
    assert_eq!(info.label, "@CFO");
    assert!(matches!(info.kind, PillKind::Bot(_)));
    assert_eq!(info.entity.as_deref(), Some(bot.to_string().as_str()));
    assert_eq!(
        object_entity_key(ObjectKind::Bot, &bot.to_string()),
        bot.to_string()
    );

    let pushed = HashMap::from([(
        bot.to_string(),
        ObjectPresentation {
            name: Some("Finance".into()),
            unavailable: false,
            face: Some(5),
        },
    )]);
    assert!(editor.set_object_pills(&pushed));
    ws.insert_text(node, koru_core::text::ANCHOR_LEN, " x")
        .unwrap();
    editor.body.refresh(&ws, node);
    let info = &editor.body.row(node).unwrap().pills[&attr.id];
    assert_eq!(info.label, "@Finance");
    assert_eq!(info.kind, PillKind::Bot(5));
    assert!(!info.dangling);

    let retired = HashMap::from([(bot.to_string(), presentation(None, true))]);
    assert!(editor.set_object_pills(&retired));
    let info = &editor.body.row(node).unwrap().pills[&attr.id];
    assert!(info.dangling, "a Bot this device does not have is dimmed");
    assert_eq!(info.label, "@Finance", "and keeps the name it last had");
}
