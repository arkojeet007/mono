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
    assert!(v.open_assignment_pane(thread));
    v.assignment_slot.current.as_mut().unwrap().job = channel(Resolved {
        bot: None,
        summary,
        accounts: vec![],
        names: Default::default(),
        room: Some(info),
        held: Some(held),
        revision: 4,
    });
    assert!(v.maintain_assignment_pane());
    let message = Message {
        sender_info: Some(speaker.clone()),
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
    assert!(v.maintain_assignment_pane());
    assert!(v.assignment_slot.waiting() && !v.assignment_slot.mounted());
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
        .assignment_pane_semantics(&cx)
        .unwrap()
        .children
        .into_iter()
        .find(|n| n.bounds == Some(add))
        .unwrap()
        .occurrence;
    assert!(v.assignment_pane_action(target, Action::Focus));
    assert!(v.assignment_pane_key(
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
    assert!(v.maintain_assignment_pane());
    assert!(
        measure(&mut v, cx.lang)
            .iter()
            .any(|(c, _)| *c == Control::Pick(0))
    );
    assert!(!v.assignment_pane_action(target, Action::Click));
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
    assert!(v.maintain_assignment_pane());
    assert!(v.assignment_slot.mounted() && !v.assignment_slot.waiting());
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
    assert!(v.assignment_pane_key(
        &Input::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(!v.run_assignment_control(Control::Confirm));
    assert!(v.run_assignment_control(Control::Restore));
    assert!(v.assignment_slot.pending());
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
fn workspace_directory_and_trash_open_selected_room_without_a_roster() {
    let (mut v, _) = container();
    let thread = ChatId::new();
    for trash in [false, true] {
        assert!(v.open_workspace_rooms(trash));
        let p = v.assignment_slot.current.as_mut().unwrap();
        assert!(p.thread.is_none() && p.session.is_none());
        assert!(matches!(p.rooms.screen,Some(Screen::Directory(t)) if t==trash));
        p.rooms.job = channel(Reply::List(vec![], Some(Uuid::new_v4())));
        assert!(v.maintain_assignment_pane());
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
        assert!(v.maintain_assignment_pane());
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
        assert!(v.assignment_pane_press(x, y));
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
        assert!(v.assignment_pane_key(&Input::Named(NamedKey::Tab), None, ModifiersState::empty()));
    }
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().header.focus,
        Some(Control::Metrics)
    );
    v.window_focused = false;
    assert!(v.assignment_pane_key(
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
    assert!(v.refresh_assignment_pane(&[summary.clone()]));
    assert!(!v.assignment_slot.mounted() && v.assignment_slot.pending());
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().thread,
        Some(summary.target.thread())
    );
    assert!(!v.refresh_assignment_pane(&[summary]));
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
