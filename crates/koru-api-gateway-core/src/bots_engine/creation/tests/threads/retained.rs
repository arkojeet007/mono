// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::{
    ChatId,
    bots::{BotCommand, BotRequestId, BotResponse},
};
use koru_ai_wire::bot_threads::EntityOrigin;

#[test]
fn botless_room_open_activity_trash_and_exact_restoration_use_workspace_authority() {
    check_room(None);
}

#[test]
fn room_attachment_cleanup_requires_the_original_confirmed_commit() {
    use super::super::purge::FailurePoint;
    for point in [
        FailurePoint::Busy,
        FailurePoint::Before,
        FailurePoint::After,
    ] {
        check_room(Some(point));
    }
}

fn check_room(failure: Option<super::super::purge::FailurePoint>) {
    use super::super::purge::FailurePoint;
    let mut f = Fixture::new();
    let id = Uuid::new_v4();
    let lookups = failure.map(|point| f.lose_purge(point, id));
    let workspace = f.store.home;
    let create = |name: &str| {
        let mut command = form(&f);
        if let BotCommand::CreateBotWithRole { config, .. } = &mut command {
            config.name = name.into();
        }
        creation(f.gateway.window_command(command).unwrap())
            .bot
            .unwrap()
    };
    let first = create("One");
    let second = create("Two");
    let call = |command: C| {
        let input = serde_json::from_slice(&serde_json::to_vec(&command).unwrap()).unwrap();
        let reply = request(&f, input);
        serde_json::from_slice::<R>(&serde_json::to_vec(&reply).unwrap()).unwrap()
    };
    let R::Accepted { thread, .. } = call(C::Assign {
        id: Uuid::new_v4(),
        thread: None,
        assignees: vec![first.id, second.id],
        mentions: vec![],
        entity: EntityOrigin {
            workspace_id: workspace.as_uuid(),
            document_id: Uuid::new_v4(),
            node_id: None,
            entity_kind: "document".into(),
            title_snapshot: "Research".into(),
            excerpt_snapshot: "Review".into(),
        },
        instructions: "Review".into(),
        supplied_context: vec![],
        attachments: vec![],
    }) else {
        panic!("assignment")
    };
    let thread = ChatId::from_uuid(thread);
    let R::Read { snapshot } = call(C::Read { thread }) else {
        panic!("room snapshot")
    };
    assert_eq!(snapshot.room.unwrap().lead_bot, Some(first.id.as_uuid()));

    for bot in [second, first] {
        f.gateway
            .window_command(BotCommand::Trash {
                request_id: BotRequestId::from_uuid(Uuid::new_v4()),
                bot_id: bot.id,
                expected_revision: bot.revision,
            })
            .unwrap();
        f.gateway
            .window_command(BotCommand::DeleteBotForever {
                request_id: BotRequestId::from_uuid(Uuid::new_v4()),
                bot_id: bot.id,
                deleted_by: None,
            })
            .unwrap();
    }
    let R::Room { room } = call(C::Read { thread }) else {
        panic!("retained snapshot")
    };
    assert_eq!(room.bot, None);
    assert_eq!(room.settings_revision, None);
    assert_eq!(room.room.participants.len(), 2);
    assert!(room.room.participants.iter().all(|p| !p.active));
    let BotResponse::Activity { activity } = f
        .gateway
        .window_command(BotCommand::ListActivity {
            include_global: false,
            workspace,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("activity")
    };
    assert_eq!(activity.rooms[0].thread, thread);
    assert!(activity.entries.is_empty());
    let list = || {
        call(C::WorkspaceRooms {
            include_global: false,
            membership: None,
            workspace: workspace.as_uuid(),
            after: None,
            limit: 1,
        })
    };
    assert!(
        matches!(list(),R::WorkspaceRooms{items,next:None,membership:None} if items==[room.clone()])
    );
    let trash = Uuid::new_v4();
    let R::RoomChanged { room: held, .. } = call(C::TrashRoom {
        id: trash,
        thread,
        revision: room.revision,
    }) else {
        panic!("trash")
    };
    assert_eq!(held.held_by, Some(trash));
    let BotResponse::TrashedChats { page } = f
        .gateway
        .window_command(BotCommand::ListTrashedBotChats {
            include_global: false,
            workspace,
            cursor: None,
            limit: 10,
        })
        .unwrap()
    else {
        panic!("trash list")
    };
    assert_eq!(page.rooms, [held.clone()]);
    let R::RoomChanged { room: back, .. } = call(C::RestoreRoom {
        id: Uuid::new_v4(),
        thread,
        revision: held.revision,
        source: trash,
    }) else {
        panic!("restore")
    };
    assert_eq!(back.lifecycle, "active");
    let source = Uuid::new_v4();
    let R::RoomChanged { room: current, .. } = call(C::TrashRoom {
        id: source,
        thread,
        revision: back.revision,
    }) else {
        panic!("trashed again")
    };
    assert!(
        f.gateway
            .thread_command(
                &principal(),
                C::PurgeRoom {
                    id: Uuid::new_v4(),
                    thread,
                    revision: held.revision,
                    source: trash
                },
                |_| Ok(())
            )
            .is_err()
    );
    let purge = C::PurgeRoom {
        id,
        thread,
        source,
        revision: current.revision,
    };
    let (root, attachments, chosen) = f.managed_files(Uuid::new_v4(), thread.as_uuid());
    let result = f
        .gateway
        .thread_command(&principal(), purge.clone(), |_| Ok(()));
    if let Some(lookups) = lookups {
        assert_eq!(
            lookups.load(Ordering::SeqCst),
            usize::from(failure != Some(FailurePoint::Busy))
        );
    }
    assert!(f.gateway.files.canonical(&root).is_ok());
    assert!(f.gateway.files.canonical(&chosen).is_ok());
    match failure {
        Some(FailurePoint::Busy | FailurePoint::Before) => {
            let error = if failure == Some(FailurePoint::Busy) {
                Error::TurnRunning
            } else {
                Error::EngineUnavailable
            };
            assert!(matches!(result, Err(Refusal::Engine(e)) if e == error));
            assert!(f.gateway.files.canonical(&attachments).is_ok());
            assert!(matches!(
                call(purge.clone()),
                R::RoomPurged {
                    replayed: false,
                    ..
                }
            ));
        }
        _ => assert!(
            matches!(result, Ok(R::RoomPurged { replayed, .. }) if replayed == failure.is_some())
        ),
    }
    assert!(f.gateway.files.canonical(&attachments).is_err());
    assert!(matches!(call(purge), R::RoomPurged { replayed: true, .. }));
    assert!(
        matches!(list(),R::WorkspaceRooms{items,next:None,membership:None} if items.is_empty())
    );
}
