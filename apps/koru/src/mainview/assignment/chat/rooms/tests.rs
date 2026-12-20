// SPDX-License-Identifier: MPL-2.0
use super::super::tests::{fixture, mount};
use super::*;
use crate::mainview::{accessibility::Shell, harness::container};
use koru_draw::geometry::Rect;
use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

fn channel<T>(v: T) -> Pending<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(tx.send(Ok(v)).is_ok());
    Some(rx)
}
fn room(summary: &ReferenceSummary) -> RoomInfo {
    RoomInfo {
        workspace_id: summary.origin.as_ref().unwrap().workspace_id,
        lead_bot: None,
        last_active_bot: None,
        hop_count: 0,
        hop_limit: 4,
        paused_reason: None,
        pause_target: None,
        queue_target: None,
        participants: summary.participants.clone(),
    }
}
fn retained(v: &mut MainView, trash: bool) {
    let (_, mut summary) = fixture();
    let thread = summary.target.thread();
    let mut speaker = summary.participants[0].clone();
    speaker.active = false;
    speaker.deleted = true;
    summary.participants = vec![speaker.clone()];
    summary.artifact_count = 1;
    let info = room(&summary);
    let held = RoomThread {
        thread: thread.as_uuid(),
        bot: None,
        settings_revision: None,
        title: summary.title.clone(),
        revision: 4,
        lifecycle: if trash { "trashed" } else { "active" }.into(),
        held_by: trash.then(Uuid::new_v4),
        updated_at_ms: 1,
        room: info.clone(),
    };
    assert!(v.open_assignment_chat(thread));
    v.assignment_slot.current.as_mut().unwrap().job = channel(Resolved {
        bot: None,
        summary,
        accounts: vec![],
        names: Default::default(),
        room: Some(info),
        held: Some(held),
        revision: 4,
    });
    assert!(v.maintain_assignment_chat());
    let message = Message {
        workspace: None,
        sender_info: Some(speaker.clone()),
        published_reply: false,
        id: Uuid::new_v4(),
        sequence: 2,
        sender: speaker.bot_id.to_string(),
        kind: "words".into(),
        created_at_ms: 1,
        content: koru_api_client::bot_threads::Content {
            body: "Synthetic transcript".into(),
            attachments: vec![],
            references: vec![],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: "thread".into(),
        },
    };
    v.assignment_slot.current.as_mut().unwrap().rooms.history = channel(Transcript {
        rows: vec![message],
        before: None,
    });
    assert!(v.maintain_assignment_chat());
    assert!(v.assignment_slot.covers_chat() && !v.assignment_slot.mounted());
}
fn measure(v: &mut MainView, lang: Lang) -> Vec<(Control, Rect)> {
    let p = v.assignment_slot.current.as_mut().unwrap();
    let area = Rect::new(5., 20., 320., 600.);
    p.measure(&mut v.engine, lang, area, true, true);
    let controls = p.header.controls().collect::<Vec<_>>();
    for (c, bounds) in &controls {
        assert!(
            bounds.w > 0.
                && bounds.h > 0.
                && bounds.x >= area.x - 0.5
                && bounds.x + bounds.w <= area.x + area.w + 0.5,
            "{lang:?} {c:?} {bounds:?}"
        );
    }
    controls
}

#[test]
fn read_only_history_retains_speakers_and_uses_real_keyboard_and_accessible_controls() {
    use accesskit::Action;
    let (mut v, _) = container();
    let ordinary = std::ptr::from_ref(v.ai_chat.as_ref());
    let cx = Shell {
        window: WindowSlot::from_raw(42),
        view: ViewSlot::from_raw(3),
        viewport: v.viewport,
        lang: crate::format::lang(),
    };
    v.seat_accessibility(cx.window);
    retained(&mut v, false);
    assert_eq!(ordinary, std::ptr::from_ref(v.ai_chat.as_ref()));
    for lang in Lang::ALL {
        let controls = measure(&mut v, lang);
        for target in [
            Control::Add,
            Control::Metrics,
            Control::Trash,
            Control::Artifacts,
            Control::Thread,
        ] {
            assert!(controls.iter().any(|(c, _)| *c == target));
        }
        assert!(!controls.iter().any(|(c, _)| *c == Control::Open));
        let r = &v.assignment_slot.current.as_ref().unwrap().rooms;
        let (label, text) = r.message(lang).unwrap();
        assert_eq!(
            label,
            t(lang, Key::RoomChatRemoved).replace("{name}", "Scout")
        );
        assert_eq!(text, "Synthetic transcript");
    }
    let add = measure(&mut v, cx.lang)
        .into_iter()
        .find(|(c, _)| *c == Control::Add)
        .unwrap()
        .1;
    let target = v
        .page_controls_semantics(&cx)
        .unwrap()
        .children
        .into_iter()
        .find(|n| n.bounds == Some(add))
        .unwrap()
        .occurrence;
    assert!(v.page_controls_action(target, Action::Focus));
    assert!(v.page_controls_key(
        &Input::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    let p = v.assignment_slot.current.as_mut().unwrap();
    assert!(matches!(p.rooms.screen, Some(Screen::Add)));
    assert_eq!(p.metrics_thread(Control::Metrics), None);
    let old_nonce = p.nonce;
    let mut summary = p.summary().unwrap().clone();
    let thread = summary.target.thread();
    let mut info = p.rooms.room.clone().unwrap();
    let member = RosterBot::from(crate::bots::tests::bot(
        BotId::mint(),
        koru_store_core::ids::WorkspaceId::from_uuid(info.workspace_id),
        "Member",
        false,
    ));
    let member_id = member.id.as_uuid();
    p.rooms.job = channel(Reply::List(
        vec![Entry {
            id: member_id,
            label: member.name.clone(),
            avatar: Some(member.avatar),
        }],
        None,
    ));
    assert!(v.maintain_assignment_chat());
    assert!(
        measure(&mut v, cx.lang)
            .iter()
            .any(|(c, _)| *c == Control::Pick(0))
    );
    assert!(!v.page_controls_action(target, Action::Click));
    assert!(v.run_assignment_control(Control::Pick(0)));
    assert!(!v.run_assignment_control(Control::Pick(0)));
    v.assignment_slot.current.as_mut().unwrap().rooms.job = channel(Reply::Changed);
    // Process the command result separately so the new resolve receiver
    // gets the fake owner's answer before the pane polls it. The default
    // test transport immediately returns Offline on every call.
    assert!(v.maintain_room());
    let p = v.assignment_slot.current.as_mut().unwrap();
    assert_ne!(p.nonce, old_nonce);
    assert_eq!(p.thread, Some(thread));
    assert!(p.job.is_some() && p.session.is_none());
    info.lead_bot = Some(member_id);
    info.participants.insert(
        0,
        ReferenceParticipant {
            bot_id: member_id,
            name: member.name.clone(),
            avatar: Some(member.avatar),
            active: true,
            deleted: false,
        },
    );
    summary.participants = info.participants.clone();
    p.job = channel(Resolved {
        bot: Some(member),
        summary,
        accounts: vec![],
        names: Default::default(),
        room: Some(info),
        held: None,
        revision: 5,
    });
    assert!(v.maintain_assignment_chat());
    assert!(v.assignment_slot.mounted() && !v.assignment_slot.covers_chat());
    let p = v.assignment_slot.current.as_ref().unwrap();
    assert_eq!(p.thread, Some(thread));
    assert_eq!(p.session.as_ref().unwrap().bot.id.as_uuid(), member_id);
    assert_eq!(p.rooms.room.as_ref().unwrap().lead_bot, Some(member_id));
    assert!(p.people().iter().any(|p| p.deleted && p.name == "Scout"));
    assert!(p.rooms.held.is_none() && p.error.is_none());
}

#[test]
fn retained_trash_requires_an_explicit_choice_before_delete() {
    let (mut v, _) = container();
    retained(&mut v, true);
    for lang in Lang::ALL {
        let controls = measure(&mut v, lang);
        assert!(controls.iter().any(|(c, _)| *c == Control::Restore));
        assert!(!controls.iter().any(|(c, _)| *c == Control::Add));
        assert!(controls.iter().any(|(c, _)| *c == Control::Delete));
    }
    assert!(!v.run_assignment_control(Control::Confirm));
    assert!(v.run_assignment_control(Control::Delete));
    assert!(!v.assignment_slot.pending());
    assert!(v.page_controls_key(
        &Input::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(!v.run_assignment_control(Control::Confirm));
    assert!(v.run_assignment_control(Control::Restore));
    assert!(v.assignment_slot.pending());
}

#[test]
fn new_room_members_show_the_second_bot_as_lead_and_retire_stale_actions() {
    use accesskit::Action;
    let (mut v, _) = container();
    let (bot, mut summary) = fixture();
    let mut info = room(&summary);
    summary.origin = None;
    let lead = Uuid::new_v4();
    info.lead_bot = Some(lead);
    for i in 1..8 {
        info.participants.push(ReferenceParticipant {
            bot_id: if i == 1 { lead } else { Uuid::new_v4() },
            name: format!("Internationalization · مرحبا · member {i}"),
            avatar: Some(2),
            active: true,
            deleted: false,
        });
    }
    summary.participants = info.participants.clone();
    mount(&mut v, &bot, &summary);
    let p = v.assignment_slot.current.as_mut().unwrap();
    p.rooms.room = Some(info);
    p.header.invalidate();
    for lang in Lang::ALL {
        let cx = Shell {
            window: WindowSlot::from_raw(42),
            view: ViewSlot::from_raw(3),
            viewport: v.viewport,
            lang,
        };
        let controls = measure(&mut v, lang);
        let rect = controls
            .iter()
            .find(|(c, _)| *c == Control::Members)
            .unwrap()
            .1;
        let open = v
            .page_controls_semantics(&cx)
            .unwrap()
            .children
            .into_iter()
            .find(|n| n.bounds == Some(rect))
            .unwrap()
            .occurrence;
        assert!(v.page_controls_action(open, Action::Click));
        let first = measure(&mut v, lang);
        assert!(first.iter().any(|(c, _)| *c == Control::Next));
        let tree = v.page_controls_semantics(&cx).unwrap();
        let members = tree
            .children
            .iter()
            .filter(|n| n.role == accesskit::Role::Label)
            .collect::<Vec<_>>();
        assert_eq!(members.len(), PAGE);
        let leads = members
            .iter()
            .filter(|n| {
                n.label
                    .as_deref()
                    .unwrap()
                    .contains(t(lang, Key::RoomPaneLead))
            })
            .collect::<Vec<_>>();
        assert_eq!(leads.len(), 1);
        assert!(leads[0].label.as_deref().unwrap().contains("member 1"));
        crate::bots::tests::assert_publishable("Members", &[tree]);
        assert!(!v.page_controls_action(open, Action::Click));
        assert!(v.run_assignment_control(Control::Next));
        assert!(
            measure(&mut v, lang)
                .iter()
                .any(|(c, _)| *c == Control::Previous)
        );
        assert_eq!(
            v.assignment_slot
                .current
                .as_ref()
                .unwrap()
                .rooms
                .members_page()
                .count(),
            PAGE
        );
        assert!(v.page_controls_key(
            &Input::Named(NamedKey::Escape),
            None,
            ModifiersState::empty()
        ));
        assert_eq!(
            v.assignment_slot.current.as_ref().unwrap().header.focus,
            Some(Control::Members)
        );
    }
}

#[test]
fn lead_picker_filters_deletions_and_reversible_holds() {
    let (mut v, _) = container();
    let (bot, summary) = fixture();
    mount(&mut v, &bot, &summary);
    let mut room = room(&summary);
    for deleted in [true, false] {
        room.participants.push(ReferenceParticipant {
            bot_id: Uuid::new_v4(),
            name: "Held".into(),
            avatar: Some(2),
            active: false,
            deleted,
        });
    }
    let p = v.assignment_slot.current.as_mut().unwrap();
    p.rooms.room = Some(room);
    p.header.invalidate();
    assert!(v.run_assignment_control(Control::Lead));
    let r = &v.assignment_slot.current.as_ref().unwrap().rooms;
    assert_eq!(r.entries.len(), 1);
    assert_eq!(r.entries[0].id, bot.id.as_uuid());
    assert!(!v.run_assignment_control(Control::EntryMetrics(0)));
    assert!(v.run_assignment_control(Control::Pick(0)));
    assert!(v.assignment_slot.pending());
}

#[test]
fn app_trash_opens_selected_room_without_a_roster() {
    let (mut v, _) = container();
    let thread = ChatId::new();
    {
        assert!(v.open_workspace_rooms(true));
        let p = v.assignment_slot.current.as_mut().unwrap();
        assert!(p.thread.is_none() && p.session.is_none());
        assert!(matches!(p.rooms.screen, Some(Screen::Trash)));
        p.rooms.job = channel(Reply::List(vec![], Some(Uuid::new_v4())));
        assert!(v.maintain_assignment_chat());
        assert!(v.run_assignment_control(Control::Next));
        let p = v.assignment_slot.current.as_mut().unwrap();
        p.rooms.job = channel(Reply::List(
            vec![Entry {
                id: thread.as_uuid(),
                label: "Retained".into(),
                avatar: None,
            }],
            None,
        ));
        assert!(v.maintain_assignment_chat());
        for lang in Lang::ALL {
            let controls = measure(&mut v, lang);
            let rect = |control| controls.iter().find(|(c, _)| *c == control).unwrap().1;
            let pick = rect(Control::Pick(0));
            let metrics = rect(Control::EntryMetrics(0));
            assert_eq!(metrics.x < pick.x, lang.is_rtl());
            assert!(pick.x + pick.w <= metrics.x || metrics.x + metrics.w <= pick.x);
            let pane = v.assignment_slot.current.as_ref().unwrap();
            assert_eq!(pane.metrics_thread(Control::EntryMetrics(0)), Some(thread));
            assert_eq!(pane.metrics_thread(Control::EntryMetrics(1)), None);
            assert_eq!(pane.metrics_thread(Control::Metrics), None);
            let label = pane.room_label(Control::EntryMetrics(0), lang);
            assert!(label.contains("Retained") && label.contains(t(lang, Key::MetricsView)));
        }
        let controls = measure(&mut v, crate::format::lang());
        assert!(controls.iter().any(|(c, _)| *c == Control::Previous));
        let (_, pick) = controls
            .iter()
            .find(|(c, _)| *c == Control::Pick(0))
            .unwrap();
        let (x, y) = pick.centre();
        assert!(v.page_controls_press(x, y));
        assert_eq!(
            v.assignment_slot.current.as_ref().unwrap().thread,
            Some(thread)
        );
        assert!(v.assignment_slot.pending());
    }
}

#[test]
fn room_metrics_opens_by_keyboard_even_after_the_last_speaker_left() {
    let (mut v, _) = container();
    retained(&mut v, false);
    let thread = v.assignment_slot.current.as_ref().unwrap().thread;
    assert!(thread.is_some());
    let controls = measure(&mut v, crate::format::lang());
    let p = v.assignment_slot.current.as_mut().unwrap();
    assert_eq!(p.metrics_thread(Control::Metrics), thread);
    assert_eq!(p.metrics_thread(Control::EntryMetrics(0)), None);
    let index = controls
        .iter()
        .position(|(c, _)| *c == Control::Metrics)
        .unwrap();
    for _ in 0..=index {
        assert!(v.page_controls_key(&Input::Named(NamedKey::Tab), None, ModifiersState::empty()));
    }
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().header.focus,
        Some(Control::Metrics)
    );
    v.window_focused = false;
    assert!(v.page_controls_key(
        &Input::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert!(!v.assignment_slot.open());
    assert!(matches!(v.tabs().active_tab().view, TabView::BotMetrics(_)));
}

#[test]
fn a_deleted_owner_retires_the_live_surface_and_resolves_exactly_once() {
    let (mut v, _) = container();
    let (bot, mut summary) = fixture();
    mount(&mut v, &bot, &summary);
    summary.participants[0].active = false;
    summary.participants[0].deleted = true;
    assert!(v.refresh_assignment_chat(&[summary.clone()]));
    assert!(!v.assignment_slot.mounted() && v.assignment_slot.pending());
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().thread,
        Some(summary.target.thread())
    );
    assert!(!v.refresh_assignment_chat(&[summary]));
}

#[test]
fn long_multiline_and_non_latin_history_preserves_every_character() {
    let body = format!(
        "{}{}{}",
        "証拠".repeat(180),
        "\n".repeat(24),
        "تابع 🪴".repeat(136)
    );
    let parts: Vec<_> = (0..).map_while(|i| fragment(&body, i)).collect();
    assert!(parts.len() > 5);
    assert_eq!(parts.concat(), body);
}

#[test]
fn existing_assigned_room_is_searchable_and_reopens_by_id_without_creating_anything() {
    use crate::bots::roster::inbox;
    let (mut v, _) = container();
    let (bot, mut summary) = fixture();
    summary.title = "Launch planning".into();
    summary.participants.push(ReferenceParticipant {
        bot_id: Uuid::new_v4(),
        name: "Atlas".into(),
        avatar: Some(12),
        active: true,
        deleted: false,
    });
    let thread = summary.target.thread();
    let info = room(&summary);
    let existing = RoomThread {
        thread: thread.as_uuid(),
        bot: Some(bot.id.as_uuid()),
        settings_revision: Some(1),
        title: summary.title.clone(),
        revision: 3,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 1,
        room: info.clone(),
    };
    let row = inbox::room_key(existing.thread);
    let mut latest = existing;
    // Listing an old Room observes its newest published reply once.
    // Rename, lead changes and a person's message move metadata only.
    for (at, position, unread) in [
        (7, 12, false),
        (8, 12, false),
        (9, 12, false),
        (10, 12, false),
        (10, 13, true),
    ] {
        latest.updated_at_ms = at;
        if at == 8 {
            latest.title = "Launch planning (renamed)".into();
        } else if at == 9 {
            latest.room.lead_bot = Some(bot.id.as_uuid());
        }
        v.explore.bots_mut().inbox_fixture(
            bot.home,
            vec![latest.clone()],
            vec![(thread, position)],
            vec![],
            3,
        );
        v.maintain_chat_status();
        let roster = v.explore.bots_mut();
        assert!(roster.press_key(inbox::UNREAD));
        assert_eq!(roster.keyboard_stops().contains(&row), unread);
        assert!(roster.press_key(inbox::SHOW));
    }
    // A visible reply, including one seen in another window, clears
    // unread independently of the waiting count.
    assert!(!crate::mainview::chat_status::reply_unread(
        thread, 13, true
    ));
    v.maintain_chat_status();
    let roster = v.explore.bots_mut();
    assert!(roster.press_key(inbox::BOTS));
    assert!(!roster.press_key(row));
    assert!(roster.press_key(inbox::ROOMS));
    assert!(roster.press_key(inbox::SEARCH));
    let words = "LaUnCh";
    crate::input_engine::with(|engine| {
        assert!(roster.search_key(
            engine,
            &Input::Character(words.into()),
            Some(words),
            ModifiersState::empty()
        ));
    });
    assert_eq!(roster.search_text(), words);
    let at = Rect::new(0., 0., 290., 620.);
    let (x, y) = roster.with_input_frame(at, 0., |_, frame| {
        assert!(frame.nodes.iter().any(|n| n.name == "Room faces"));
        frame.node(row).unwrap().rect.centre()
    });
    assert!(roster.context_menu(at, 0., x, y));
    assert_eq!(roster.take_room_menu(), Some((thread, (x, y))));
    let tree = crate::panes::explore::accessibility::roster_tree(roster);
    crate::bots::tests::assert_publishable("Room search", &tree);
    assert!(roster.mouse_down(at, 0., x, y));
    assert_eq!(roster.take_room(), Some(thread));
    let mut previous = None;
    for pass in 0..2 {
        if pass == 1 {
            let roster = v.explore.bots_mut();
            assert!(roster.press_key(row));
            assert_eq!(roster.take_room(), Some(thread));
        }
        assert!(v.open_assignment_chat(thread));
        assert_eq!(v.assignment_slot.opening_thread(), Some(thread));
        v.assignment_slot.current.as_mut().unwrap().job = channel(Resolved {
            bot: Some(bot.clone()),
            summary: summary.clone(),
            accounts: vec![],
            names: Default::default(),
            room: Some(info.clone()),
            held: None,
            revision: 3,
        });
        assert!(v.maintain_assignment_chat());
        assert!(v.assignment_slot.mounted());
        let nonce = v.assignment_slot.current.as_ref().unwrap().nonce;
        if let Some(was) = previous {
            assert!(!v.find_room(thread, Some(was)));
        }
        previous = Some(nonce);
        let controls = measure(&mut v, crate::format::lang());
        assert!(controls.iter().any(|(c, _)| *c == Control::ChatMenu));
        v.maintain_chat_status();
        let roster = v.explore.bots_mut();
        assert!(roster.press_key(inbox::UNREAD));
        assert!(roster.keyboard_stops().contains(&row));
        assert_eq!(roster.waiting_count(), Some(3));
        assert!(v.close_assignment_chat());
        v.maintain_chat_status();
        let roster = v.explore.bots_mut();
        assert!(!roster.press_key(row));
        // The same chat in a full tab represents the Room, not the Bot
        // whose session carries it.
        roster.set_current_conversation(Some((bot.id, thread)));
        assert!(roster.keyboard_stops().contains(&row));
        roster.set_current_conversation(None);
        assert!(!roster.keyboard_stops().contains(&row));
        assert!(roster.press_key(inbox::SHOW));
    }
}

#[test]
fn room_actions_hold_the_same_unsent_editor_until_it_is_parked() {
    let (mut v, _) = container();
    let (bot, mut summary) = fixture();
    let mut second = summary.participants[0].clone();
    second.bot_id = Uuid::new_v4();
    second.name = "Review".into();
    summary.participants.push(second.clone());
    let thread = summary.target.thread();
    let mut info = room(&summary);
    info.lead_bot = Some(second.bot_id);
    let home = WorkspaceId::from_uuid(bot.home.as_uuid());
    v.tabs_mut().active_mut().home = Some(home);
    assert_ne!(v.current_workspace(), Some(home));
    assert!(v.open_assignment_chat(thread));
    v.assignment_slot.current.as_mut().unwrap().job = channel(Resolved {
        bot: Some(bot),
        summary,
        room: Some(info),
        held: None,
        revision: 4,
        names: Default::default(),
        accounts: vec![],
    });
    assert!(v.maintain_assignment_chat());
    assert!(v.page_surface_mut().unwrap().key(
        &Input::Character("draft".into()),
        Some("draft"),
        ModifiersState::empty()
    ));
    let editor = std::ptr::from_ref(v.page_surface().unwrap());
    let check = |v: &MainView| {
        let chat = v.page_surface().unwrap();
        assert_eq!(std::ptr::from_ref(chat), editor);
        assert_eq!(chat.composer_text_for_host_test(), "draft");
    };
    for lang in Lang::ALL {
        let controls = measure(&mut v, lang);
        for c in [Control::Add, Control::Stop, Control::ChatMenu] {
            assert!(controls.iter().any(|(key, _)| *key == c));
        }
        assert!(
            v.assignment_slot
                .current
                .as_ref()
                .unwrap()
                .names(lang)
                .contains(t(lang, Key::RoomPaneLead))
        );
    }
    assert!(v.run_assignment_control(Control::Add));
    let third = Uuid::new_v4();
    v.assignment_slot.current.as_mut().unwrap().rooms.job = channel(Reply::List(
        vec![Entry {
            id: third,
            label: "Third".into(),
            avatar: None,
        }],
        None,
    ));
    assert!(v.maintain_room());
    assert!(v.run_assignment_control(Control::Pick(0)));
    v.assignment_slot.current.as_mut().unwrap().rooms.job = channel(Reply::Changed);
    assert!(v.maintain_room());
    check(&v);
    assert!(v.run_assignment_control(Control::ChatMenu));
    let menu = measure(&mut v, Lang::En);
    for c in [
        Control::Members,
        Control::Lead,
        Control::Metrics,
        Control::Trash,
        Control::Find,
    ] {
        assert!(menu.iter().any(|(key, _)| *key == c));
    }
    assert!(v.run_assignment_control(Control::Members));
    assert!(
        measure(&mut v, Lang::En)
            .iter()
            .any(|(key, _)| *key == Control::Lead)
    );
    check(&v);
    assert!(v.run_assignment_control(Control::Lead));
    assert!(v.run_assignment_control(Control::Pick(0)));
    v.assignment_slot.current.as_mut().unwrap().rooms.job = channel(Reply::Changed);
    assert!(v.maintain_room());
    check(&v);
    assert!(v.run_assignment_control(Control::Stop));
    assert!(!v.run_assignment_control(Control::Stop));
    check(&v);
    assert!(v.run_assignment_control(Control::ChatMenu));
    assert!(v.run_assignment_control(Control::Trash));
    assert!(v.run_assignment_control(Control::Back));
    check(&v);
    assert!(v.run_assignment_control(Control::ChatMenu));
    assert!(v.run_assignment_control(Control::Metrics));
    assert!(!v.assignment_slot.open());
    assert_eq!(v.tabs().active_tab().home, Some(home));
    let saved = v.assignment_slot.take_draft(thread).unwrap();
    assert_eq!(std::ptr::from_ref(saved.as_ref()), editor);
    assert_eq!(saved.composer_text_for_host_test(), "draft");
}

#[test]
fn assign_two_add_one_switch_tab_and_reopen_the_same_draft_through_rooms() {
    use crate::bots::roster::inbox;
    use crate::mainview::{
        assignment::{Action, Page},
        harness::on_document,
    };
    use koru_editor::Editing;

    let (mut v, mut w) = on_document();
    let (bot, mut summary) = fixture();
    let thread = summary.target.thread();
    let doc = DocumentId::new();
    let home = WorkspaceId::from_uuid(bot.home.as_uuid());
    let tab = v.tabs_mut().active_mut();
    tab.home = Some(home);
    tab.document = Some(doc);
    v.pane_context.as_mut().unwrap().3 = Some(home);
    let node = v.assignment_document_root(doc).unwrap();
    let choices = [
        work::Bot {
            id: bot.id,
            name: bot.name.clone(),
            avatar: bot.avatar,
        },
        work::Bot {
            id: BotId::mint(),
            name: "Review".into(),
            avatar: 2,
        },
        work::Bot {
            id: BotId::mint(),
            name: "Publish".into(),
            avatar: 3,
        },
    ];

    assert!(v.begin_assignment(doc, node, "Plan launch".into(), None, false));
    v.assignments.listing = channel(choices.to_vec());
    assert!(v.maintain_assignments());
    v.assignment_action(Action::Choose(0));
    v.assignment_action(Action::Go(Page::Bots));
    v.assignment_action(Action::Choose(1));
    assert!(v.pending_assignment_pills.is_empty());
    v.assignment_action(Action::Submit);
    let modal = v.assignments.modal.as_mut().unwrap();
    assert!(modal.submitting);
    let draft = modal.draft.clone();
    let Command::Assign {
        id,
        assignees,
        entity,
        ..
    } = draft.submit(modal.input.value()).unwrap()
    else {
        panic!("expected ordinary assignment")
    };
    assert_eq!(assignees, [bot.id, choices[1].id]);
    assert_eq!(entity.document_id, doc.as_uuid());
    let accepted = |request| Response::Accepted {
        request,
        message: Uuid::new_v4(),
        thread: thread.as_uuid(),
        sequence: 1,
        replayed: false,
    };
    assert!(draft.accepted(accepted(Uuid::new_v4())).is_err());
    let answer = draft.accepted(accepted(id));
    modal.job = channel((draft, answer));
    assert!(v.maintain_assignments());
    assert!(!v.assignments.open());
    let pill = v.pending_assignment_pills.pop().unwrap();
    assert_eq!(
        (pill.thread, pill.document, pill.node),
        (thread.as_uuid(), doc, node)
    );
    assert_eq!(v.assignment_slot.opening_thread(), Some(thread));
    w.ws.insert_pill(
        node,
        0,
        &koru_core::attributes::bot_assignment(pill.thread, &pill.label),
    )
    .unwrap();
    let leaf = v.active_editing_leaf().unwrap();
    leaf.body_mut().rebuild(&w.ws);
    leaf.reflow();

    let origin = summary.origin.as_mut().unwrap();
    origin.document_id = Some(doc.as_uuid());
    origin.node_id = Some(node.as_uuid());
    summary.title = "Plan launch".into();
    let participant = |i: usize| ReferenceParticipant {
        bot_id: choices[i].id.as_uuid(),
        name: choices[i].name.clone(),
        avatar: Some(choices[i].avatar),
        active: true,
        deleted: false,
    };
    summary.participants.push(participant(1));
    let resolve = |v: &mut MainView, summary: &ReferenceSummary| {
        let mut info = room(summary);
        info.lead_bot = Some(bot.id.as_uuid());
        v.assignment_slot.current.as_mut().unwrap().job = channel(Resolved {
            bot: Some(bot.clone()),
            summary: summary.clone(),
            accounts: vec![],
            names: Default::default(),
            room: Some(info.clone()),
            held: None,
            revision: summary.participants.len() as u64,
        });
        assert!(v.maintain_assignment_chat());
        info
    };
    resolve(&mut v, &summary);
    assert!(v.page_showing(thread));
    let text = "unsent";
    assert_eq!(
        v.page_key(
            &mut w.ws,
            &Input::Character(text.into()),
            Some(text),
            ModifiersState::empty()
        ),
        Some(true)
    );
    let press = |v: &mut MainView, c| {
        let (x, y) = measure(v, Lang::En)
            .into_iter()
            .find(|(key, _)| *key == c)
            .unwrap()
            .1
            .centre();
        assert!(v.page_controls_press(x, y));
    };
    press(&mut v, Control::Add);
    let third = &choices[2];
    v.assignment_slot.current.as_mut().unwrap().rooms.job = channel(Reply::List(
        vec![Entry {
            id: third.id.as_uuid(),
            avatar: Some(third.avatar),
            label: third.name.clone(),
        }],
        None,
    ));
    assert!(v.maintain_room());
    press(&mut v, Control::Pick(0));
    let state = &mut v.assignment_slot.current.as_mut().unwrap().rooms;
    let Some(Command::AddParticipant {
        id,
        thread: target,
        bot: added,
    }) = state.sent.take()
    else {
        panic!("expected membership change")
    };
    assert_eq!((target, added), (thread, third.id));
    let receipt = Response::Changed {
        request: id,
        replayed: false,
    };
    assert!(State::receipt(receipt.clone(), Uuid::new_v4()).is_err());
    state.job = channel(State::receipt(receipt, id).unwrap());
    assert!(v.maintain_room());
    assert_eq!(
        v.page_surface().unwrap().composer_text_for_host_test(),
        text
    );
    summary.participants.push(participant(2));
    let mut info = room(&summary);
    info.lead_bot = Some(bot.id.as_uuid());

    assert!(v.open_welcome_tab());
    v.dismiss_stale_page_chat();
    assert!(!v.page_live());
    assert_eq!(
        v.assignment_slot.drafts[&thread].composer_text_for_host_test(),
        text
    );
    let entry = RoomThread {
        thread: thread.as_uuid(),
        bot: Some(bot.id.as_uuid()),
        settings_revision: Some(1),
        title: summary.title.clone(),
        revision: 3,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 2,
        room: info,
    };
    v.explore
        .bots_mut()
        .inbox_fixture(bot.home, vec![entry], vec![], vec![], 0);
    assert!(v.open_workspace_rooms(false));
    let roster = v.explore.bots_mut();
    let row = inbox::room_key(thread.as_uuid());
    assert_eq!(
        roster
            .keyboard_stops()
            .iter()
            .filter(|k| **k == row)
            .count(),
        1
    );
    assert!(roster.press_key(row));
    let picked = roster.take_room().unwrap();
    assert_eq!(picked, thread);
    assert!(v.open_workspace_room(picked));
    resolve(&mut v, &summary);
    assert!(!v.assignment_slot.open());
    assert_eq!(v.active_view().chat_id(), Some(thread));
    let count = v.tabs().len();
    assert!(v.open_workspace_room(picked));
    resolve(&mut v, &summary);
    assert_eq!(v.tabs().len(), count);
    assert!(!v.page_showing(thread));
    let chat = v
        .active_view()
        .chat_view_mut()
        .unwrap()
        .dictation_surface_mut();
    assert_eq!(chat.composer_text_for_host_test(), text);
}
