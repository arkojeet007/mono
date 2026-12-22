// SPDX-License-Identifier: MPL-2.0
use super::*;
#[test]
fn unread_is_local_to_this_list_and_applies_after_scope_and_search() {
    let mut f = Filters {
        kind: Kind::Rooms,
        unread: true,
        ..Default::default()
    };
    f.search(" DéMo ");
    assert_eq!(
        f.visibility(Kind::Bots, "Démo", false, true),
        Visibility::Excluded
    );
    assert_eq!(
        f.visibility(Kind::Rooms, "Outside", false, false),
        Visibility::Excluded
    );
    assert_eq!(
        f.visibility(Kind::Rooms, "Démo", false, true),
        Visibility::Shown
    );
    assert_eq!(
        f.visibility(Kind::Rooms, "Démo", false, false),
        Visibility::Read
    );
    assert_eq!(
        f.visibility(Kind::Rooms, "Démo", true, false),
        Visibility::Shown
    );
    assert_eq!(
        Filters::default().visibility(Kind::Bots, "Outside", false, false),
        Visibility::Shown
    );
}

#[test]
fn thread_labels_survive_truncation_and_announce_the_most_important_state_first() {
    use koru_ai_core::bots::{
        references::ReferenceOrigin,
        threads::{Row, State},
    };
    use koru_draw::{
        el::{FrameCx, Name},
        geometry::Rect,
        text::TextEngine,
    };
    use koru_i18n::{Key as Words, t};
    use uuid::Uuid;
    let mut engine = TextEngine::new();
    let mut cache = Default::default();
    let key = Key::model(17, "thread");
    let title = "Long name · مهم · 価値 ".repeat(8);
    for lang in koru_i18n::Lang::ALL {
        for (state, status, can_read) in [
            (State::NeedsYou, Words::AssignmentNeedsYou, true),
            (State::Working, Words::AssignmentWorking, true),
            (State::Quiet, Words::ChatsStatusUnread, false),
        ] {
            let data = Row {
                thread: Uuid::nil(),
                bot: None,
                room: false,
                title: title.clone(),
                state,
                origin: Some(ReferenceOrigin {
                    workspace_id: Uuid::nil(),
                    entity_kind: "document".into(),
                    document_id: None,
                    node_id: None,
                    title_snapshot: "Snapshot".into(),
                }),
                kind: "chat".into(),
                page_name: can_read.then(|| "Renamed".into()),
                result_count: 0,
                activity_ms: 101,
                newest_reply: None,
            };
            let row = ThreadRow {
                key,
                lang,
                title: &title,
                activity: Some(&data),
                source: Some("Scout"),
                time: "12:34",
                unread: true,
                selected: true,
            }
            .element(None, None);
            let frame = row.layout(
                &mut engine,
                &mut cache,
                Rect::new(0., 0., 204., 56.),
                FrameCx::root(),
            );
            assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
            let node = frame.node(key).unwrap();
            let Some(Name::Text(label)) = node.label.as_ref() else {
                panic!("missing accessible name")
            };
            assert_eq!(
                label,
                &format!(
                    "{title} · {} · Scout · {} · 12:34",
                    t(lang, status),
                    if can_read { "Renamed" } else { "Snapshot" }
                )
            );
            let scoped = ThreadRow {
                key,
                lang,
                title: &title,
                activity: Some(&data),
                source: None,
                time: "12:34",
                unread: true,
                selected: true,
            }
            .element(None, None)
            .layout(
                &mut engine,
                &mut cache,
                Rect::new(0., 0., 204., 56.),
                FrameCx::root(),
            );
            assert!(scoped.rect_of("Thread activity").is_none());
            assert!(matches!(
                &scoped.node(key).unwrap().label,
                Some(Name::Text(label)) if label.contains(t(lang, status))
            ));
        }
    }
}

#[test]
fn chat_commands_follow_the_host_in_every_language() {
    assert_eq!(ChatCommand::menu(false), &[ChatCommand::Find]);
    assert_eq!(
        ChatCommand::menu(true),
        &[ChatCommand::Find, ChatCommand::OpenMain]
    );
    for lang in koru_i18n::Lang::ALL {
        for command in ChatCommand::menu(true) {
            assert!(!koru_i18n::t(lang, command.label()).trim().is_empty());
        }
    }
}

#[test]
fn avatar_keeps_membership_order_through_lead_and_activity_changes() {
    use koru_ai_core::bots::references::{ReferenceParticipant, RoomInfo};
    use uuid::Uuid;
    let mut r = RoomThread {
        thread: Uuid::new_v4(),
        bot: None,
        settings_revision: None,
        title: String::new(),
        revision: 1,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 1,
        room: RoomInfo {
            workspace_id: Uuid::new_v4(),
            lead_bot: None,
            last_active_bot: None,
            hop_count: 0,
            hop_limit: 4,
            paused_reason: None,
            pause_target: None,
            queue_target: None,
            participants: (0..6)
                .map(|i| ReferenceParticipant {
                    bot_id: Uuid::from_u128(u128::from(i) + 1),
                    name: i.to_string(),
                    avatar: (i != 0).then_some(i),
                    active: i % 2 == 0,
                    deleted: i == 2,
                })
                .collect(),
        },
    };
    let before = RoomAvatar::new(&r, 32).unwrap();
    assert_eq!(
        before.members.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
        [0, 1, 3, 4]
    );
    r.room.last_active_bot = Some(r.room.participants[5].bot_id);
    r.room.lead_bot = r.room.last_active_bot;
    r.room.participants[0].active = false;
    r.room.participants.rotate_right(1); // Lead first, as in WorkspaceRooms.
    assert_eq!(RoomAvatar::new(&r, 32), Some(before));
    r.room.participants.clear();
    assert!(RoomAvatar::new(&r, 32).is_none());
}
