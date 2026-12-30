// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::bots::roster::threads as lane;
use crate::bots::{BotView, view::conversations::tests::page};
use koru_ai_core::{
    ChatId,
    bots::{
        BotChatPage, BotChatPurpose,
        queue::Stamp,
        references::ReferenceOrigin,
        threads::{self as ranked, State},
    },
};
use uuid::Uuid;
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

fn access(r: &mut BotsRoster, rev: u64, progress: u64) -> Stamp {
    let snapshot = std::sync::Arc::get_mut(r.snapshot.as_mut().unwrap()).unwrap();
    let rows = snapshot.waiting.as_mut().unwrap();
    rows.stamp.assign_summary_rev = rev;
    let stamp = rows.stamp;
    snapshot.progress = Some(ranked::Page {
        stamp,
        total: progress,
        in_progress: progress,
        selection: Uuid::nil(),
        items: vec![],
        next: None,
    });
    stamp
}

fn controls(r: &BotsRoster, name: &str) -> Vec<Key> {
    r.thread_keys()
        .into_iter()
        .filter(|k| k.part == name)
        .collect()
}
fn control(r: &BotsRoster, name: &str) -> Key {
    assert_eq!(controls(r, name).len(), 1, "{name}");
    controls(r, name)[0]
}
fn activate(r: &mut BotsRoster, name: &str) {
    let key = control(r, name);
    assert!(r.press_key(key), "{name}");
}

fn command(r: &mut BotsRoster, part: &str) -> Key {
    r.take_thread_menu()
        .unwrap()
        .items
        .into_iter()
        .find(|(key, _)| key.part == part)
        .unwrap()
        .0
}

fn ranked_page(b: &Bot, stamp: Stamp, ids: &[ChatId], assigned: ChatId) -> BotChatPage {
    let mut result = page(
        b.id,
        &ids.iter()
            .map(|&id| {
                (
                    id,
                    if id == b.main_chat {
                        BotChatPurpose::Main
                    } else {
                        BotChatPurpose::Additional
                    },
                )
            })
            .collect::<Vec<_>>(),
        false,
    );
    result.view = Some(ranked::RankedPage {
        stamp,
        selection: Uuid::from_u128(20),
        total: ids.len() as u64,
        next: None,
    });
    for (n, c) in result.chats.iter_mut().enumerate() {
        let id = c.chat.id;
        let linked = id == assigned;
        if linked {
            c.chat.title = "Weekly research".into();
        }
        c.activity = Some(ranked::Row {
            thread: id.as_uuid(),
            bot: Some(b.id.as_uuid()),
            room: false,
            kind: if id == b.main_chat { "main" } else { "chat" }.into(),
            state: if id != b.main_chat && stamp.assign_summary_rev == 1 {
                State::NeedsYou
            } else {
                State::Quiet
            },
            activity_ms: 10000 - n as i64,
            result_count: 0,
            title: c.chat.title.clone(),
            newest_reply: None,
            origin: linked.then(|| ReferenceOrigin {
                entity_kind: "document".into(),
                workspace_id: b.home_workspace.as_uuid(),
                document_id: Some(Uuid::from_u128(42)),
                node_id: Some(Uuid::from_u128(43)),
                title_snapshot: "Older title".into(),
            }),
            page_name: linked.then(|| "Current page title".into()),
        });
    }
    result
}

impl BotsRoster {
    pub(crate) fn compact_threads_fixture(
        &mut self,
        view: &mut BotView,
        b: &Bot,
        ids: &[ChatId],
        position: u64,
    ) {
        self.set_shown(true);
        view.know_bot_for_test(b.clone());
        let stamp = access(self, position, 0);
        self.sync_threads(view);
        let assigned = *ids.last().unwrap();
        let mut supplied = ranked_page(b, stamp, ids, assigned);
        for chat in &mut supplied.chats {
            if let Some(row) = &mut chat.activity {
                row.room = self.listed_room(chat.chat.id).is_some();
            }
        }
        supplied
            .chats
            .last_mut()
            .unwrap()
            .activity
            .as_mut()
            .unwrap()
            .newest_reply = Some(ranked::ReplyPosition {
            id: Uuid::new_v4(),
            position,
        });
        view.listed_for_test(supplied);
        self.sync_threads(view);
    }

    pub(crate) fn thread_fixture(&mut self, view: &mut BotView, b: &Bot, assigned: ChatId) {
        self.set_lang(Lang::En);
        self.set_shown(true);
        self.set_current_conversation(Some((b.id, b.main_chat)));
        view.know_bot_for_test(b.clone());
        let stamp = access(self, 1, 2);
        self.sync_threads(view);
        view.listed_for_test(ranked_page(b, stamp, &[b.main_chat, assigned], assigned));
        self.sync_threads(view);
    }
}

fn host(b: &Bot, other: &Bot) -> (BotsRoster, BotView) {
    let mut r = BotsRoster::default();
    r.inbox_fixture(
        b.home_workspace,
        vec![],
        vec![],
        vec![b.clone(), other.clone()],
        0,
    );
    r.set_lang(Lang::En);
    r.set_shown(true);
    r.set_current_conversation(Some((b.id, b.main_chat)));
    let mut view = BotView::opened(r.row(b.id).unwrap());
    view.know_bot_for_test(b.clone());
    (r, view)
}

#[test]
fn the_active_bot_stays_highlighted_until_its_selected_thread_is_visible() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let bot_a = bot(BotId::mint(), home, "Agy", false);
    let bot_b = bot(BotId::mint(), home, "Deep", false);
    let (mut roster, mut view) = host(&bot_a, &bot_b);
    let thread = ChatId::new();
    roster.thread_fixture(&mut view, &bot_a, thread);
    let highlighted = |roster: &BotsRoster, bot: BotId| {
        frame_of(roster).node(row_key(bot)).unwrap().state.selected
    };
    assert!(highlighted(&roster, bot_a.id));
    assert!(!highlighted(&roster, bot_b.id));
    roster.set_current_conversation(Some((bot_a.id, thread)));
    activate(&mut roster, "thread-toggle");
    assert!(!highlighted(&roster, bot_a.id));
    assert!(
        frame_of(&roster)
            .nodes
            .iter()
            .any(|n| n.name == "Recent thread" && n.state.selected)
    );
    activate(&mut roster, "thread-toggle");
    assert!(highlighted(&roster, bot_a.id));
}

#[test]
fn ranked_activity_uses_the_sidebar_directory_and_routes_rooms_separately() {
    use crate::bots::view::{
        context_library::{Action, Surface},
        list::conversation_key,
    };
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut r, mut v) = host(&b, &other);
    let stamp = access(&mut r, 1, 2);
    r.sync_threads(&mut v);
    let chat = ChatId::new();
    let room = ChatId::new();
    let mut page = ranked_page(&b, stamp, &[b.main_chat, chat, room], chat);
    let activity = page.chats[2].activity.as_mut().unwrap();
    activity.room = true;
    activity.activity_ms = 99999;
    v.listed_for_test(page);
    r.sync_threads(&mut v);
    let data = v.context_activity(1).unwrap();
    assert_eq!(
        data.threads.iter().map(|r| r.chat).collect::<Vec<_>>(),
        [room, chat]
    );
    assert!(data.pages.is_empty());
    let mut panel = Surface::default();
    panel.update(Some(data), Rect::new(0., 0., 360., 540.), false);
    assert_eq!(
        panel.action(conversation_key(room)),
        Some(Action::Thread(room))
    );
    assert!(v.activity_room(room));
    assert!(!v.perform_context_library(Action::Thread(room)));
    assert!(v.perform_context_library(Action::Thread(chat)));
}

#[test]
fn advancing_the_queue_keeps_the_chat_title_until_the_new_list_arrives() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut r, _) = host(&b, &other);
    let chat = ChatId::new();
    let mut v = BotView::opened_on(r.row(b.id).unwrap(), chat, None);
    v.know_bot_for_test(b.clone());
    r.set_current_conversation(Some((b.id, chat)));
    let stamp = access(&mut r, 1, 1);
    r.sync_threads(&mut v);
    v.listed_for_test(ranked_page(&b, stamp, &[b.main_chat, chat], chat));
    let stamp = access(&mut r, 2, 0);
    r.sync_threads(&mut v);
    let list = v.thread_list();
    assert!(list.listed().is_empty());
    assert_eq!(list.chip_title(chat).as_deref(), Some("Weekly research"));
    assert_eq!(list.chip_title(b.main_chat), None);
    let mut next = ranked_page(&b, stamp, &[b.main_chat, chat], chat);
    next.chats[1].chat.title = "Renamed".into();
    v.listed_for_test(next);
    assert_eq!(v.thread_list().chip_title(chat).as_deref(), Some("Renamed"));
}

#[test]
fn find_an_assignment_outside_the_three_run_its_menu_and_follow_a_second_window() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let assignment = ChatId::new();
    let ids = [
        b.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        assignment,
    ];
    let mut pair = [host(&b, &other), host(&b, &other)];
    for (r, v) in &mut pair {
        let stamp = access(r, 1, 3);
        r.sync_threads(v);
        v.listed_for_test(ranked_page(&b, stamp, &ids, assignment));
        r.sync_threads(v);
        assert!(controls(r, lane::ROW).is_empty());
        assert!(controls(r, "thread-all").is_empty());
        let picks = r.thread_picker(b.id, b.main_chat);
        assert_eq!(picks[0].key.part, lane::NEW);
        assert_eq!(picks[1].label(), "Main chat");
        assert_eq!(picks[1].selected, Some(true));
        assert_eq!(picks.last().unwrap().label(), "Browse all 4 threads");
        let pick = picks[2];
        assert!(r.choose_thread(pick));
        assert_eq!(r.sync_threads(v).1, Some(lane::Request::Open(ids[1])));
        assert!(controls(r, lane::ROW).is_empty());
        activate(r, "thread-toggle");
        let old = controls(r, lane::ROW);
        assert_eq!(old.len(), 3);
        activate(r, "thread-toggle");
        assert!(controls(r, lane::ROW).is_empty());
        activate(r, "thread-toggle");
        assert_eq!(controls(r, lane::ROW), old);
        assert_eq!(r.queue_activity(), "3 running");
        let frame = frame_of(r);
        assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
        assert!(
            matches!(frame.node(control(r,"thread-all")).unwrap().label.as_ref(),Some(Name::Text(label)) if label=="All threads 4")
        );
        activate(r, "thread-all");
        assert_eq!(r.focus(), Some(control(r, lane::SEARCH)));
        let frame = frame_of(r);
        let search = frame.node(control(r, lane::SEARCH)).unwrap().rect;
        let list = frame.rect_of("Bot threads").unwrap();
        assert!(search.y - list.y >= 1., "focus stroke clipped at the top");
        let mut engine = TextEngine::new();
        assert!(r.search_key(
            &mut engine,
            &Input::Character("research".into()),
            Some("research"),
            ModifiersState::empty()
        ));
        assert!(!r.press_key(old[0]));
        r.sync_threads(v);
        let Some(Command::ListChats {
            seq,
            view: Some(ask),
            ..
        }) = v.thread_list().read()
        else {
            panic!("missing ranked read")
        };
        assert_eq!(ask.search, "research");
        activate(r, "thread-assigned");
        r.sync_threads(v);
        assert!(v.thread_list().read().is_none(), "only one in-flight read");
        v.thread_list()
            .answer(seq, b.id, Ok(ranked_page(&b, stamp, &ids, assignment)));
        let Some(Command::ListChats {
            seq,
            view: Some(ask),
            ..
        }) = v.thread_list().read()
        else {
            panic!("missing filter")
        };
        assert_eq!(ask.filter, ranked::Filter::Assigned);
        assert_eq!(ask.search, "research");
        v.thread_list().answer(
            seq,
            b.id,
            Ok(ranked_page(&b, stamp, &[assignment], assignment)),
        );
        assert!(
            !v.thread_list().main_missing(),
            "filtered absence isn't Trash"
        );
        r.sync_threads(v);
        let row = control(r, lane::ROW);
        let frame = frame_of(r);
        assert!(
            matches!(frame.node(row).unwrap().label.as_ref(),Some(Name::Text(label)) if label.contains("Current page title") && label.contains(t(Lang::En,Words::AssignmentNeedsYou)))
        );
        assert!(r.thread_menu(row, None));
        assert!(r.focus().is_some_and(|k| k.part == "thread-menu"));
        assert!(frame_of(r).rect_of("Thread actions").is_none());
        let target = command(r, "thread-origin");
        assert!(r.choose_thread_command(target));
        let (_, target) = r.sync_threads(v);
        assert!(
            matches!(target,Some(lane::Request::Origin(target)) if target.document.as_uuid()==Uuid::from_u128(42) && target.node.unwrap().as_uuid()==Uuid::from_u128(43))
        );
        assert_eq!(r.focus(), Some(row));
        assert!(r.thread_menu(row, None));
        let key = command(r, "thread-tab");
        assert!(r.choose_thread_command(key));
        assert_eq!(r.sync_threads(v).1, Some(lane::Request::Tab(assignment)));
        assert!(r.thread_menu(row, None));
        let key = command(r, "thread-rename");
        assert!(r.choose_thread_command(key));
        assert!(
            r.thread_value(control(r, lane::RENAME))
                .is_some_and(|s| s == "Weekly research")
        );
        assert!(r.key(Press::Escape));
        assert_eq!(r.focus(), Some(row));
        assert!(r.thread_menu(row, None));
    }
    for (r, v) in &mut pair {
        let stale = command(r, "thread-trash");
        let next = access(r, 2, 0);
        r.sync_threads(v);
        assert!(!r.choose_thread_command(stale));
        assert!(r.progress_label().is_none());
        v.listed_for_test(ranked_page(&b, next, &[assignment], assignment));
        r.sync_threads(v);
        let row = control(r, lane::ROW);
        let frame = frame_of(r);
        assert!(
            matches!(frame.node(row).unwrap().label.as_ref(),Some(Name::Text(label)) if !label.contains(t(Lang::En,Words::AssignmentNeedsYou)))
        );
        assert!(r.press_key(row));
        assert_eq!(r.sync_threads(v).1, Some(lane::Request::Open(assignment)));
        assert!(r.key(Press::Escape));
        assert_eq!(r.focus(), Some(row_key(b.id)));
        r.set_current_conversation(Some((other.id, other.main_chat)));
        assert!(r.thread_keys().is_empty());
        assert!(!r.press_key(row));
    }
}

#[test]
fn queue_activity_keeps_a_second_line_in_all_four_states() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut r, _) = host(&b, &other);
    for (waiting, running, label) in [
        (0, 0, "All done"),
        (6, 0, "6 needs you"),
        (0, 3, "3 running"),
        (6, 3, "6 needs you · 3 running"),
    ] {
        access(&mut r, 1, running);
        std::sync::Arc::get_mut(r.snapshot.as_mut().unwrap())
            .unwrap()
            .waiting
            .as_mut()
            .unwrap()
            .total
            .to_answer = waiting;
        assert_eq!(r.queue_activity(), label);
        let frame = frame_of(&r);
        let Some(Name::Text(accessible)) = &frame.node(ALL_THREADS).unwrap().label else {
            panic!("missing Inbox label");
        };
        assert!(accessible.contains(label), "{accessible}");
        assert_eq!(frame.rect_of("Inbox count").is_some(), waiting > 0);
        assert!(frame.rect_of("Waiting cards").is_none());
    }
}

#[test]
fn nested_rooms_keep_the_bot_directory_and_its_rows() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let member = bot(BotId::mint(), home, "Scout", false);
    let lead = bot(BotId::mint(), home, "Growth", false);
    for expand in [false, true] {
        let room = ChatId::new();
        let (mut roster, mut reader) = host(&member, &lead);
        let stamp = access(&mut roster, 1, 2);
        roster.sync_threads(&mut reader);
        let mut page = ranked_page(&member, stamp, &[member.main_chat, room], room);
        page.chats[1].activity.as_mut().unwrap().room = true;
        reader.listed_for_test(page);
        roster.sync_threads(&mut reader);
        activate(&mut roster, "thread-toggle");
        if expand {
            activate(&mut roster, "thread-all");
        }
        let rows = controls(&roster, lane::ROW);
        assert_eq!(rows.len(), 1);
        assert!(roster.press_key(rows[0]));
        assert_eq!(
            roster.sync_threads(&mut reader).1,
            Some(lane::Request::Room(room))
        );
        roster.set_current_conversation(Some((lead.id, room)));
        assert_eq!(roster.current_thread(member.id), Some(room));
        assert_eq!(
            roster.room_directory(room),
            Some((member.id, member.main_chat))
        );
        roster.sync_threads(&mut reader);
        assert_eq!(controls(&roster, lane::ROW), rows);
        assert_eq!(roster.lane_expanded(), expand);
        roster.set_current_conversation(Some((lead.id, lead.main_chat)));
        assert!(roster.room_directory(room).is_none());
    }
}

#[test]
fn view_all_opens_the_chosen_bot_directory_even_without_expanding_recents() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut r, mut view) = host(&b, &other);
    r.thread_fixture(&mut view, &b, ChatId::new());
    assert!(r.view_all_threads(b.id));
    assert!(r.lane_expanded());
    assert!(r.take_wants_open().is_none());
    activate(&mut r, "thread-back");
    assert!(!r.lane_expanded());
    assert!(r.view_all_threads(other.id));
    let target = r.take_wants_open().unwrap();
    assert_eq!(target.id, other.id);
    let mut next = BotView::opened(&target);
    r.thread_fixture(&mut next, &other, ChatId::new());
    assert!(r.lane_expanded());
    assert!(r.thread_options(other.id).is_some());
    assert!(r.thread_options(b.id).is_none());
}

#[test]
fn thread_context_menu_preserves_pointer_in_inline_and_expanded_lists() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let bot_a = bot(BotId::mint(), home, "Scout", false);
    let bot_b = bot(BotId::mint(), home, "Growth", false);
    let (mut roster, mut view) = host(&bot_a, &bot_b);
    roster.thread_fixture(&mut view, &bot_a, ChatId::new());
    for opener in ["thread-toggle", "thread-all"] {
        activate(&mut roster, opener);
        let row = control(&roster, lane::ROW);
        let button = control(&roster, "thread-menu");
        let (x, y) = frame_of(&roster).node(row).unwrap().rect.centre();
        assert!(roster.context_menu(area(), top(), x, y));
        let menu = roster.take_thread_menu().unwrap();
        assert_eq!(menu.pointer, Some((x, y)));
        assert_eq!(menu.button, button);
        assert!(roster.keyboard_menu(area(), top()));
        let keyboard = roster.take_thread_menu().unwrap();
        assert_eq!((keyboard.pointer, keyboard.button), (None, button));
        assert!(roster.press_key(button));
        let pressed = roster.take_thread_menu().unwrap();
        assert_eq!((pressed.pointer, pressed.button), (None, button));
    }
}

#[test]
fn row_controls_follow_hover_and_double_click_toggles_inline_threads() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut r, mut view) = host(&b, &other);
    r.thread_fixture(&mut view, &b, ChatId::new());
    let toggle = control(&r, "thread-toggle");
    assert!(controls(&r, "thread-new").is_empty());
    let initial = frame_of(&r);
    assert!(!initial.contains(toggle));
    let (x, y) = initial.node(row_key(b.id)).unwrap().rect.centre();
    r.mouse_move(area(), top(), x, y);
    for key in [toggle, more_key(b.id)] {
        let (cx, cy) = frame_of(&r).node(key).unwrap().rect.centre();
        r.mouse_move(area(), top(), cx, cy);
        assert_eq!(frame_of(&r).hit_at(cx, cy), Some(key));
    }
    r.clear_hover();
    assert!(!frame_of(&r).contains(toggle));
    for expected in [1, 0] {
        r.mouse_move(area(), top(), x, y);
        assert!(r.mouse_down(area(), top(), x, y));
        assert!(r.double_click_bot(area(), top(), x, y));
        r.mouse_up();
        assert!(r.take_wants_open().is_none());
        assert_eq!(controls(&r, lane::ROW).len(), expected);
    }

    // The chevron on a different Bot must survive the switch to its tab.
    let (x, y) = frame_of(&r).node(row_key(other.id)).unwrap().rect.centre();
    r.mouse_move(area(), top(), x, y);
    let key = Key::model(other.id.as_uuid().as_u128(), "bot-expand-threads");
    let (x, y) = frame_of(&r).node(key).unwrap().rect.centre();
    r.mouse_move(area(), top(), x, y);
    assert!(r.mouse_down(area(), top(), x, y));
    let target = r.take_wants_open().unwrap();
    assert_eq!(target.id, other.id);
    let mut next = BotView::opened(&target);
    r.thread_fixture(&mut next, &other, ChatId::new());
    assert_eq!(controls(&r, lane::ROW).len(), 1);
    assert!(
        frame_of(&r)
            .nodes
            .iter()
            .any(|n| n.name == "Recent thread kind")
    );
}

#[test]
fn picker_icons_distinguish_same_named_threads_and_routines_without_reordering() {
    use crate::mainview::context_menu::MenuAction;
    use koru_draw::icons;
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut roster, mut view) = host(&b, &other);
    let stamp = access(&mut roster, 1, 0);
    roster.sync_threads(&mut view);
    let ids = [
        b.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
    ];
    let mut page = ranked_page(&b, stamp, &ids, ChatId::new());
    for (i, item) in page.chats.iter_mut().enumerate().skip(1) {
        item.chat.title = "Morning brief".into();
        let row = item.activity.as_mut().unwrap();
        row.title = item.chat.title.clone();
        if i == 2 || i == 4 {
            row.kind = "routine".into();
        }
    }
    view.listed_for_test(page);
    roster.sync_threads(&mut view);
    let picks = roster.thread_picker(b.id, ids[4]);
    let icons: Vec<_> = picks
        .iter()
        .map(|p| MenuAction::ThreadPick(*p).icon().unwrap())
        .collect();
    assert_eq!(
        icons,
        [
            icons::PLUS,
            icons::CHAT_CIRCLE,
            icons::CHAT_CIRCLE,
            icons::ARROWS_CLOCKWISE,
            icons::ARROWS_CLOCKWISE,
            icons::CHATS_CIRCLE,
        ]
    );
    assert_eq!(picks[4].selected, Some(true));
    assert_eq!(picks[2].label(), picks[3].label());
    assert_ne!(
        MenuAction::ThreadPick(picks[2]).label(),
        MenuAction::ThreadPick(picks[3]).label()
    );
    assert!(roster.choose_thread(picks[3]));
    assert_eq!(
        roster.sync_threads(&mut view).1,
        Some(lane::Request::Open(ids[2]))
    );
}

#[test]
fn picker_keeps_an_older_active_thread_and_can_return_to_main() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut roster, mut view) = host(&b, &other);
    let stamp = access(&mut roster, 1, 0);
    roster.sync_threads(&mut view);
    let ids: Vec<_> = std::iter::once(b.main_chat)
        .chain((0..18).map(|_| ChatId::new()))
        .collect();
    view.listed_for_test(ranked_page(&b, stamp, &ids, ids[18]));
    roster.sync_threads(&mut view);
    let picks = roster.thread_picker(b.id, ids[18]);
    let chats: Vec<_> = picks.iter().filter(|p| p.selected.is_some()).collect();
    assert_eq!(chats.len(), 4);
    assert_eq!(chats[0].label(), "Main chat");
    assert_eq!(chats[3].label(), "Weekly research");
    assert_eq!(chats[3].selected, Some(true));
    assert_eq!(picks.last().unwrap().label(), "Browse all 18 threads");
    assert!(roster.choose_thread(*chats[0]));
    assert_eq!(
        roster.sync_threads(&mut view).1,
        Some(lane::Request::Open(b.main_chat))
    );
}

#[test]
fn main_conversation_stays_on_the_bot_row_even_with_a_custom_title() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut roster, mut view) = host(&b, &other);
    let stamp = access(&mut roster, 1, 0);
    roster.sync_threads(&mut view);
    let mut page = ranked_page(&b, stamp, &[b.main_chat], ChatId::new());
    page.chats[0].chat.title = "A custom main chat".to_owned();
    view.listed_for_test(page);
    roster.sync_threads(&mut view);
    activate(&mut roster, "thread-toggle");
    assert!(controls(&roster, lane::ROW).is_empty());
    let picks = roster.thread_picker(b.id, b.main_chat);
    assert_eq!(picks.iter().filter(|p| p.selected.is_some()).count(), 1);
    assert_eq!(picks.last().unwrap().label(), "Main chat");
    assert_eq!(picks.last().unwrap().selected, Some(true));
    assert!(!picks.iter().any(|p| p.key.part == lane::ALL));
    activate(&mut roster, "thread-all");
    assert!(controls(&roster, lane::ROW).is_empty());
}

#[test]
fn old_service_gets_legacy_order_without_the_search_filters_or_state() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let b = bot(BotId::mint(), home, "Scout", false);
    let other = bot(BotId::mint(), home, "Growth", false);
    let (mut r, mut v) = host(&b, &other);
    r.sync_threads(&mut v);
    let Some(Command::ListChats {
        seq,
        view: None,
        cursor: None,
        ..
    }) = v.thread_list().read()
    else {
        panic!("legacy shape")
    };
    let additional = ChatId::new();
    let data = page(
        b.id,
        &[
            (b.main_chat, BotChatPurpose::Main),
            (additional, BotChatPurpose::Additional),
        ],
        true,
    );
    v.thread_list().answer(seq, b.id, Ok(data));
    r.sync_threads(&mut v);
    activate(&mut r, "thread-toggle");
    activate(&mut r, "thread-all");
    let frame = frame_of(&r);
    assert!(controls(&r, lane::SEARCH).is_empty() && controls(&r, "thread-assigned").is_empty());
    assert_eq!(controls(&r, lane::ROW).len(), 1);
    let first = controls(&r, lane::ROW)[0];
    assert!(
        matches!(frame.node(first).unwrap().label.as_ref(),Some(Name::Text(label)) if label.contains("Conversation 1"))
    );
    assert!(r.press_key(first));
    assert_eq!(
        r.sync_threads(&mut v).1,
        Some(lane::Request::Open(additional))
    );
    assert!(frame.node(control(&r, "thread-more")).is_some());
    assert!(r.search_key(
        &mut TextEngine::new(),
        &Input::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
}
