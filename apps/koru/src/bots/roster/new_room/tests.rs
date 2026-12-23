// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::bots::{
    link::Listing,
    tests::{assert_publishable, bot},
};
use crate::bots_hub::{Features, Snapshot};
use koru_ai_core::bots::references::{ReferenceParticipant, RoomInfo, RoomThread};
use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
use std::sync::Arc;
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

fn choices(count: usize) -> Vec<Choice> {
    (0..count)
        .map(|i| Choice {
            kind: koru_chats_ui::inbox::Kind::Bots,
            id: BotId::mint(),
            name: format!("The international review team · {} · مشروع", i),
            avatar: 1,
        })
        .collect()
}

fn roster(home: WorkspaceId) -> (BotsRoster, Receiver<Command>) {
    let (link, commands, _) = BotsLink::test_pair();
    let mut roster = BotsRoster::with_link(link);
    roster.set_workspace(Some(home));
    roster.set_shown(true);
    (roster, commands)
}

fn snapshot(
    home: WorkspaceId,
    choices: &[Choice],
    enabled: bool,
    rooms: Vec<RoomThread>,
) -> Update {
    let features = Features {
        create_room: enabled,
        ..Default::default()
    };
    Update {
        features,
        snapshot: Some(Arc::new(Snapshot {
            features,
            progress: None,
            archived_rooms: rooms
                .iter()
                .filter(|r| r.lifecycle == "archived")
                .cloned()
                .collect(),
            rooms: rooms
                .into_iter()
                .filter(|r| r.lifecycle == "active")
                .collect(),
            room_replies: vec![],
            bots: choices
                .iter()
                .map(|b| bot(b.id, home, &b.name, false))
                .collect(),
            activity: BotActivityPage {
                entries: vec![],
                rooms: vec![],
                truncated: false,
                next_cursor: None,
            },
            creations: Listing::all(vec![]),
            waiting: None,
        })),
        ..Default::default()
    }
}

impl BotsRoster {
    pub(crate) fn offer_room_for_test(&mut self, home: WorkspaceId) {
        self.set_workspace(Some(home));
        self.receive_snapshot(snapshot(home, &choices(2), true, vec![]));
    }
}

fn created_room(
    thread: ChatId,
    workspace: Uuid,
    title: String,
    lead: Option<BotId>,
    choices: &[Choice],
) -> RoomThread {
    RoomThread {
        thread: thread.as_uuid(),
        bot: lead.map(|b| b.as_uuid()),
        settings_revision: Some(1),
        title,
        revision: 1,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 1,
        room: RoomInfo {
            workspace_id: workspace,
            lead_bot: lead.map(|b| b.as_uuid()),
            last_active_bot: None,
            hop_count: 0,
            hop_limit: 4,
            paused_reason: None,
            pause_target: None,
            queue_target: None,
            participants: choices
                .iter()
                .map(|b| ReferenceParticipant {
                    bot_id: b.id.as_uuid(),
                    name: b.name.clone(),
                    active: true,
                    deleted: false,
                    avatar: Some(b.avatar),
                })
                .collect(),
        },
    }
}

impl BotsRoster {
    // The compact host gets an ordinary worker receipt first. The test
    // delivers the corresponding directory row on a later update.
    pub(crate) fn accept_room_for_test(&mut self, thread: ChatId) -> RoomThread {
        let choices = self.room_choices();
        let (link, commands, _) = BotsLink::test_pair();
        let previous = self.link.replace(link);
        assert!(self.maintain_room_form());
        let Command::Room { command, reply } = commands.try_recv().unwrap() else {
            panic!("expected room creation");
        };
        let Thread::CreateRoom {
            workspace,
            title,
            bots,
            lead,
            ..
        } = *command
        else {
            panic!("expected room creation");
        };
        assert_eq!(workspace, self.workspace.unwrap().as_uuid());
        assert_eq!(bots, [choices[0].id, choices[1].id]);
        assert_eq!(lead, Some(choices[1].id));
        assert!(commands.try_recv().is_err());
        reply.send(Ok(thread)).unwrap();
        assert!(self.maintain_room_form());
        self.link = previous;
        created_room(thread, workspace, title, lead, &choices)
    }
}

fn prepared() -> (BotsRoster, Receiver<Command>, Vec<Choice>) {
    let home = WorkspaceId::new();
    let (mut r, rx) = roster(home);
    let choices = choices(2);
    r.receive_snapshot(snapshot(home, &choices, true, vec![]));
    assert!(r.press_key(inbox::NEW_ROOM));
    let form = r.room_form_mut().unwrap();
    crate::input_engine::with(|e| form.topic.borrow_mut().set_text(e, "Launch"));
    for b in &choices {
        assert!(form.activate(b.key(false)));
    }
    assert_eq!(form.lead, Some(choices[0].id));
    assert!(form.activate(LEAD));
    assert!(form.activate(choices[1].key(true)));
    (r, rx, choices)
}

#[test]
fn pins_override_mixed_recency_and_unpin_restores_it() {
    use crate::bots::roster::pins::{self, Pin};
    let home = WorkspaceId::new();
    let (mut roster, _) = roster(home);
    let bots = choices(2);
    let chat = ChatId::new();
    let mut room = created_room(
        chat,
        home.as_uuid(),
        "Planning".into(),
        Some(bots[0].id),
        &bots,
    );
    room.updated_at_ms = i64::MAX;
    roster.receive_snapshot(snapshot(home, &bots, true, vec![room]));
    let b = Pin::Bot(bots[1].id);
    let r = Pin::Room(chat);
    let first = |roster: &BotsRoster| {
        let mut stops = Vec::new();
        roster.chat_stops(&mut stops);
        stops
            .into_iter()
            .find(|&k| k == b.key() || k == r.key())
            .unwrap()
    };
    assert_eq!(first(&roster), r.key());
    assert!(roster.change_pin(b, Words::ChatsPin));
    assert!(roster.change_pin(r, Words::ChatsPin));
    assert_eq!(first(&roster), b.key());
    assert!(roster.change_pin(r, Words::ChatPinUp));
    assert_eq!(roster.visible_pins(), [r, b]);
    assert!(roster.change_pin(r, Words::ChatPinDown));
    let mut saved = Vec::new();
    pins::capture(
        &mut saved,
        koru_core::WorkspaceId::from_uuid(home.as_uuid()),
    );
    let other = WorkspaceId::new();
    roster.set_workspace(Some(other));
    assert!(roster.pins().is_empty());
    saved[0].0 = koru_core::WorkspaceId::from_uuid(other.as_uuid());
    pins::restore(&saved);
    assert_eq!(roster.pins(), [b, r]);
    roster.set_workspace(Some(home));
    assert!(roster.change_pin(b, Words::ChatsUnpin));
    assert!(roster.change_pin(r, Words::ChatsUnpin));
    assert!(roster.pins().is_empty());
}

#[test]
fn room_menu_tracks_revision_and_archive_source_and_trashes_immediately() {
    use inbox::RoomAction::*;
    let home = WorkspaceId::new();
    let (mut roster, commands) = roster(home);
    let bots = choices(2);
    let chat = ChatId::new();
    let mut room = created_room(
        chat,
        home.as_uuid(),
        "Planning".into(),
        Some(bots[0].id),
        &bots,
    );
    roster.receive_snapshot(snapshot(home, &bots, true, vec![room.clone()]));
    assert_eq!(roster.room_actions(chat), [Archive(1), Trash(1)]);
    assert!(!roster.change_room(chat, Cancel));
    assert!(commands.try_recv().is_err());
    assert!(roster.change_room(chat, Archive(1)));
    assert!(!roster.change_room(chat, Trash(1)));
    let Command::Room { command, reply } = commands.try_recv().unwrap() else {
        panic!()
    };
    let Thread::ArchiveRoom {
        id,
        thread,
        revision: 1,
    } = *command
    else {
        panic!()
    };
    assert_eq!(thread, chat);
    reply.send(Ok(chat)).unwrap();
    assert!(roster.poll_room_change());
    assert_eq!(roster.take_changed_room(), Some(chat));
    assert!(roster.take_trashed_room().is_none());
    room.lifecycle = "archived".into();
    room.revision = 2;
    room.held_by = Some(id);
    roster.receive_snapshot(snapshot(home, &bots, true, vec![room.clone()]));
    assert!(!roster.visible_room(chat));
    roster.toggle_archived();
    assert!(roster.visible_room(chat));
    assert_eq!(roster.room_actions(chat), [Unarchive(2, id), Trash(2)]);
    assert!(!roster.change_room(chat, Trash(1)));
    assert!(!roster.change_room(chat, Unarchive(2, Uuid::new_v4())));
    assert!(roster.change_room(chat, Unarchive(2, id)));
    let Command::Room { command, reply } = commands.try_recv().unwrap() else {
        panic!()
    };
    assert!(
        matches!(*command, Thread::RestoreRoom {thread, revision: 2, source, ..} if thread==chat && source==id)
    );
    reply.send(Ok(chat)).unwrap();
    assert!(roster.poll_room_change());
    room.lifecycle = "active".into();
    room.held_by = None;
    room.revision = 3;
    roster.receive_snapshot(snapshot(home, &bots, true, vec![room]));
    assert!(roster.change_room(chat, Trash(3)));
    let Command::Room { command, reply } = commands.try_recv().unwrap() else {
        panic!()
    };
    let Thread::TrashRoom {
        id: trash_id,
        thread,
        revision: 3,
    } = *command
    else {
        panic!()
    };
    assert_eq!(thread, chat);
    reply.send(Ok(chat)).unwrap();
    assert!(roster.poll_room_change());
    let trashed = roster.take_trashed_room().expect("trashed room receipt");
    assert_eq!(trashed.thread, chat);
    assert_eq!(trashed.source, trash_id);
    assert_eq!(trashed.name, "Planning");
    // A failed trash clears pending trash and surfaces a notice.
    assert!(roster.change_room(chat, Trash(3)));
    let Command::Room { reply, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    reply.send(Err(Failure::Unanswered)).unwrap();
    assert!(roster.poll_room_change());
    assert!(roster.take_trashed_room().is_none());
    assert!(roster.notice().is_some());
    assert!(roster.visible_room(chat));
}

#[test]
fn new_room_requires_a_current_offer_and_an_eligible_local_bot() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let (mut r, rx) = roster(home);
    let choices = choices(3);
    r.receive_snapshot(snapshot(home, &choices, false, vec![]));
    assert!(!r.offers_room());
    assert!(!r.press_key(inbox::NEW_ROOM));
    assert!(r.visible_bot(&r.bots[0]));
    r.receive_snapshot(snapshot(home, &choices, true, vec![]));
    assert!(r.offers_room());
    assert!(!r.keyboard_stops().contains(&inbox::NEW_ROOM));
    r.bots[2].home = WorkspaceId::new();
    assert!(r.focus_chat_control(inbox::ADD));
    assert!(r.key(Press::Open));
    assert!(r.take_add_menu());
    assert!(r.press_key(inbox::NEW_ROOM));
    let f = r.room_form_mut().unwrap();
    assert_eq!(f.choices.len(), 2);
    crate::input_engine::with(|e| f.topic.borrow_mut().set_text(e, "Room"));
    for i in 0..2 {
        assert!(f.activate(f.choices[i].key(false)));
    }
    assert!(f.activate(CREATE));
    // The offer is lost between the click and dispatch.
    r.receive_snapshot(snapshot(home, &choices, false, vec![]));
    assert!(r.maintain_room_form());
    assert!(rx.try_recv().is_err());
    assert!(!r.room_form_mut().unwrap().activate(CREATE));
    r.receive_snapshot(snapshot(home, &choices, true, vec![]));
    assert!(r.room_form_mut().unwrap().can_create());
    assert!(r.room_form_mut().unwrap().activate(CANCEL));
    assert!(r.room_form().is_none());
}

#[test]
fn receipt_is_single_use_retry_resends_the_same_id_and_the_other_list_updates() {
    let _theme = crate::tests::lock_theme();
    let (mut r, rx, choices) = prepared();
    let home = r.workspace.unwrap();
    let (mut other, _) = roster(home);
    other.receive_snapshot(snapshot(home, &choices, true, vec![]));
    assert!(other.press_key(inbox::ROOMS));
    let mut request = None;
    let thread = ChatId::new();
    let mut room = None;
    for lost in [true, false] {
        let f = r.room_form_mut().unwrap();
        assert!(f.activate(CREATE));
        assert!(!f.activate(CREATE));
        assert!(r.maintain_room_form());
        let Command::Room { command, reply } = rx.try_recv().unwrap() else {
            panic!()
        };
        let Thread::CreateRoom {
            id,
            workspace,
            bots,
            title,
            lead,
        } = *command
        else {
            panic!()
        };
        assert_eq!(bots, [choices[0].id, choices[1].id]);
        assert_eq!(lead, Some(choices[1].id));
        assert_eq!(workspace, home.as_uuid());
        assert_eq!(title, "Launch");
        if lost {
            request = Some(id);
            room = Some(created_room(thread, workspace, title, lead, &choices));
            drop(reply);
            assert!(r.maintain_room_form());
            assert!(r.take_room().is_none());
            let f = r.room_form_mut().unwrap();
            assert_eq!(f.error, Some(Words::RoomUnknown));
            assert!(!f.activate(choices[0].key(false)));
            assert!(f.activate(CLOSE));
            assert!(r.press_key(inbox::NEW_ROOM));
        } else {
            assert_eq!(Some(id), request);
            reply.send(Ok(thread)).unwrap();
            assert!(r.maintain_room_form());
            assert_eq!(r.take_room(), Some(thread));
            assert_eq!(r.take_room(), None);
        }
    }
    assert!(r.room_form().is_none());
    assert!(!other.visible_room(thread));
    other.receive_snapshot(snapshot(home, &choices, true, vec![room.unwrap()]));
    assert!(other.visible_room(thread));
    let key = inbox::room_key(thread.as_uuid());
    assert_eq!(
        other.keyboard_stops().iter().filter(|k| **k == key).count(),
        1
    );
    assert!(other.press_key(key));
    assert_eq!(other.take_room(), Some(thread));
}

#[test]
fn refusal_preserves_the_topic_and_lead_and_switching_workspace_retires_the_reply() {
    let _theme = crate::tests::lock_theme();
    let (mut r, rx, bots) = prepared();
    let mut before = None;
    for denied in [true, false] {
        assert!(r.room_form_mut().unwrap().activate(CREATE));
        r.maintain_room_form();
        let Command::Room { command, reply } = rx.try_recv().unwrap() else {
            panic!()
        };
        let Thread::CreateRoom { id, .. } = *command else {
            panic!()
        };
        if denied {
            before = Some(id);
            reply
                .send(Err(Failure::Refused("not_allowed".into())))
                .unwrap();
            assert!(r.maintain_room_form());
            let f = r.room_form().unwrap();
            assert_eq!(f.error, Some(Words::RoomDenied));
            assert_eq!(f.topic.borrow().raw_text(), "Launch");
            assert_eq!(f.lead, Some(bots[1].id));
            assert!(!f.locked());
        } else {
            assert_ne!(Some(id), before);
            r.set_workspace(Some(WorkspaceId::new()));
            assert!(reply.send(Ok(ChatId::new())).is_err());
            assert!(r.room_form().is_none());
            assert_eq!(r.take_room(), None);
        }
    }
}

#[test]
fn minimum_maximum_lead_replacement_and_unicode_title() {
    let _theme = crate::tests::lock_theme();
    let mut form = RoomForm::new(WorkspaceId::new(), Lang::En, choices(9));
    let rows = form.choices.clone();
    assert!(form.activate(rows[3].key(false)));
    assert!(!form.activate(CREATE));
    assert!(form.activate(rows[1].key(false)));
    assert_eq!(form.lead, Some(rows[3].id));
    for valid in [false, true] {
        let title = "歌".repeat(if valid { 256 } else { 257 });
        crate::input_engine::with(|e| form.topic.borrow_mut().set_text(e, &title));
        assert_eq!(form.can_create(), valid);
    }
    assert!(form.activate(rows[3].key(false)));
    assert_eq!(form.lead, Some(rows[1].id));
    assert!(!form.can_create());
    for i in [0, 2, 3, 4, 5, 6, 7] {
        assert!(form.activate(rows[i].key(false)));
    }
    assert!(form.can_create());
    assert!(!form.activate(rows[8].key(false)));
    assert_eq!(form.selected.len(), 8);
    assert!(form.activate(LEAD));
    assert!(!form.activate(rows[8].key(true)));
    form.sync(true, rows[2..].to_vec());
    assert_eq!(form.error, Some(Words::RoomMemberGone));
    assert_eq!(form.lead, Some(rows[2].id));
    assert!(!form.activate(rows[1].key(false)));
}

#[test]
fn every_locale_exposes_the_measured_picker_and_rejects_replaced_actions() {
    let _theme = crate::tests::lock_theme();
    let mut engine = TextEngine::new();
    let window = WindowSlot::from_raw(11);
    let view = ViewSlot::from_raw(5);
    let mut f = RoomForm::new(WorkspaceId::new(), Lang::En, choices(9));
    let paint = |f: &mut RoomForm, engine: &mut TextEngine, size| {
        f.draw(&mut Scene::new(), Affine::IDENTITY, engine, size)
    };
    let dark = koru_draw::theme::is_dark();
    for lang in Lang::ALL {
        f.set_lang(lang);
        for size in [(320., 360.), (400., 614.), (1100., 880.)] {
            koru_draw::theme::set_dark(size.0 < 400.);
            paint(&mut f, &mut engine, size);
            let node = f.semantics(window, view).unwrap();
            assert!(
                node.children
                    .iter()
                    .any(|n| n.occurrence == f.focused(window, view))
            );
            assert_publishable("New room", &[node]);
            for key in [TITLE, SEARCH, CANCEL, CREATE] {
                let n = f.frame.as_ref().unwrap().node(key).unwrap();
                assert!(
                    n.rect.w > 0.
                        && n.rect.h > 0.
                        && n.rect.x >= 0.
                        && n.rect.x + n.rect.w <= size.0 + 0.5,
                    "{lang:?} {key:?} {:?}",
                    n.rect
                );
            }
        }
    }
    koru_draw::theme::set_dark(dark);
    let set = f.focused(window, view);
    assert!(f.action(
        &mut engine,
        set,
        accesskit::Action::SetValue,
        Some(&accesskit::ActionData::Value("題".into()))
    ));
    assert_eq!(f.topic.borrow().value(), "題");
    let tab = Input::Named(NamedKey::Tab);
    f.key(&mut engine, &tab, None, ModifiersState::empty());
    assert_eq!(f.focus, SEARCH);
    f.key(
        &mut engine,
        &Input::Character("7".into()),
        Some("7"),
        ModifiersState::empty(),
    );
    paint(&mut f, &mut engine, (600., 660.));
    let choice = f.choices[7].key(false);
    let pos = f
        .frame
        .as_ref()
        .unwrap()
        .node(choice)
        .unwrap()
        .hit_region()
        .unwrap();
    assert!(pos.w > 0. && pos.h > 0.);
    f.press(&mut engine, pos.x + pos.w * 0.5, pos.y + pos.h * 0.5);
    assert_eq!(f.selected, vec![f.choices[7].id]);
    assert!(f.activate(LEAD));
    paint(&mut f, &mut engine, (600., 660.));
    let old = f.focused(window, view);
    assert!(f.is_target(old));
    f.sync(true, f.choices[..7].to_vec());
    paint(&mut f, &mut engine, (600., 660.));
    assert!(!f.action(&mut engine, old, accesskit::Action::Click, None));
    assert!(f.selected.is_empty());
    f.key(
        &mut engine,
        &Input::Named(NamedKey::Escape),
        None,
        ModifiersState::empty(),
    );
    assert!(f.closed);
}
