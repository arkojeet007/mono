// SPDX-License-Identifier: MPL-2.0
use super::super::tests::{launch, render, text as draft, type_words};
use super::*;
use koru_ai_core::bots::{
    references::{ReferenceParticipant, RoomInfo, RoomThread},
    threads,
};
use koru_workspace::Workspace;
use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};

fn open(view: &mut Chats, w: &mut Workspace) {
    let mods = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    assert!(view.key(&mut w.ws, &Key::Character("k".into()), Some("k"), mods));
    assert!(view.search.is_some());
    render(view, w);
}

fn press(view: &mut Chats, w: &mut Workspace, k: NamedKey) {
    assert!(view.key(&mut w.ws, &Key::Named(k), None, ModifiersState::empty()));
}

#[test]
fn shortcut_owns_typing_and_escape_restores_the_composer() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, bot) = launch();
    let slot = ViewSlot::from_raw(3);
    view.seat_accessibility(WindowSlot::from_raw(6), slot);
    view.set_viewport(900., 620.);
    assert!(view.open(bot.clone(), bot.main_chat));
    type_words(&mut view, &mut w, "Keep this draft");
    open(&mut view, &mut w);
    let s = view.search.as_ref().unwrap();
    assert_eq!(s.selected, Some(Target::Bot(bot.id).key()));
    let frame = s.frame.as_ref().unwrap();
    let r = frame.node(s.selected.unwrap()).unwrap().rect;
    assert_eq!(r.h, ROW.value);
    assert!(r.y >= frame.node(FIELD).unwrap().rect.y + 32.);
    assert!(view.ime_target().is_some());
    assert!(view.nodes(slot)[0].children.len() >= 3);
    let dialog_rect = frame.node(ROOT).unwrap().rect;
    type_words(&mut view, &mut w, "not a bot");
    render(&mut view, &w);
    let search = view.search.as_ref().unwrap();
    assert!(search.hits.is_empty());
    assert_eq!(
        search.frame.as_ref().unwrap().node(ROOT).unwrap().rect.h,
        dialog_rect.h
    );
    press(&mut view, &mut w, NamedKey::Enter);
    assert!(view.search.is_some());
    press(&mut view, &mut w, NamedKey::Escape);
    assert!(view.search.is_none());
    assert_eq!(draft(&mut view), "Keep this draft");
    type_words(&mut view, &mut w, "!");
    assert_eq!(draft(&mut view), "Keep this draft!");
}

#[test]
fn keyboard_navigation_scrolls_the_selected_bot_into_view_in_a_short_window() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, bot) = launch();
    let bots = (0..18)
        .map(|i| crate::bots::tests::bot(BotId::mint(), bot.home, &format!("Bot {i}"), false))
        .collect();
    view.roster.inbox_fixture(bot.home, vec![], vec![], bots, 0);
    view.set_viewport(480., 350.);
    open(&mut view, &mut w);
    for _ in 0..13 {
        press(&mut view, &mut w, NamedKey::ArrowDown);
    }
    render(&mut view, &w);
    let s = view.search.as_ref().unwrap();
    assert!(s.scroll > 0.);
    let frame = s.frame.as_ref().unwrap();
    let area = frame.node(BODY).unwrap().rect;
    let selected = frame.node(s.selected.unwrap()).unwrap().rect;
    assert!(selected.y >= area.y && selected.y + selected.h <= area.y + area.h + 0.01);
    let Target::Bot(id) = s.hits[13].target else {
        panic!()
    };
    let expected = view.roster.row(id).unwrap().main_chat;
    assert!(view.mouse_down(&mut w.ws, selected.x + 20., selected.y + 20., false));
    assert_eq!(view.active, Some(expected));
    assert!(view.search.is_none());
}

#[test]
fn member_name_finds_the_room_and_keyboard_opens_it_here() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, bot) = launch();
    let chat = ChatId::new();
    let room = RoomThread {
        thread: chat.as_uuid(),
        bot: Some(bot.id.as_uuid()),
        settings_revision: Some(1),
        title: "Gossip".into(),
        revision: 1,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 1,
        room: RoomInfo {
            workspace_id: bot.home.as_uuid(),
            lead_bot: Some(bot.id.as_uuid()),
            last_active_bot: None,
            hop_count: 0,
            hop_limit: 4,
            paused_reason: None,
            pause_target: None,
            queue_target: None,
            participants: vec![ReferenceParticipant {
                bot_id: bot.id.as_uuid(),
                name: bot.name.clone(),
                avatar: Some(2),
                active: true,
                deleted: false,
            }],
        },
    };
    view.roster.inbox_fixture(
        bot.home,
        vec![room],
        vec![],
        vec![crate::bots::tests::bot(bot.id, bot.home, &bot.name, false)],
        0,
    );
    view.set_viewport(780., 540.);
    open(&mut view, &mut w);
    type_words(&mut view, &mut w, "aTL");
    render(&mut view, &w);
    let s = view.search.as_ref().unwrap();
    assert_eq!(s.hits.len(), 2);
    assert!(s.hits[1].source.contains("Atlas"));
    press(&mut view, &mut w, NamedKey::ArrowDown);
    press(&mut view, &mut w, NamedKey::Enter);
    assert_eq!(view.active, Some(chat));
    assert!(view.search.is_none());
    assert!(view.take_container_request().is_none());
}

#[test]
fn routine_result_is_clickable_and_a_scope_change_retires_the_modal() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, bot) = launch();
    view.set_viewport(480., 390.);
    assert!(view.list_menu(roster::inbox::OPTIONS));
    assert!(view.choose(Some(0)));
    let chat = ChatId::new();
    let s = view.search.as_mut().unwrap();
    s.reader.page = Some(threads::Page {
        stamp: view.roster.search_stamp().unwrap(),
        selection: Uuid::new_v4(),
        total: 1,
        in_progress: 0,
        next: None,
        items: vec![threads::Row {
            thread: chat.as_uuid(),
            bot: Some(bot.id.as_uuid()),
            room: false,
            kind: "routine".into(),
            title: "Fetch news".into(),
            state: threads::State::Quiet,
            activity_ms: 2,
            result_count: 0,
            origin: None,
            page_name: None,
            newest_reply: None,
        }],
    });
    s.refresh(&view.roster, true);
    render(&mut view, &w);
    let s = view.search.as_ref().unwrap();
    let key = Target::Thread(bot.id, chat).key();
    let f = s.frame.as_ref().unwrap();
    let r = f.node(key).unwrap().rect;
    assert_eq!(f.hit_at(r.x + 10., r.y + 10.), Some(key));
    assert!(view.mouse_down(&mut w.ws, r.x + 10., r.y + 10., false));
    assert_eq!(view.active, Some(chat));
    open(&mut view, &mut w);
    assert!(view.mouse_down(&mut w.ws, 1., 1., false));
    assert!(view.search.is_none());
    open(&mut view, &mut w);
    view.bind(None);
    assert!(view.search.is_none());
}
