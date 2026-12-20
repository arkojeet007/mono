// SPDX-License-Identifier: MPL-2.0
use super::*;
mod profile;
mod retained;
use crate::bots_engine::window::readiness::Refusal;
use koru_ai_wire::bot_threads::{Command as C, Response as R};

fn principal() -> crate::GatewayPrincipal {
    crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    }
}
fn request(f: &Fixture, command: C) -> R {
    f.gateway
        .thread_command(&principal(), command, |_| Ok(()))
        .ok()
        .unwrap()
}

#[test]
fn create_room_round_trips_an_unassigned_room_and_checks_current_authority() {
    use koru_ai_core::bots::BotCommand;

    let f = Fixture::new();
    let create = |name: &str| {
        let mut command = form(&f);
        if let BotCommand::CreateBotWithRole { config, .. } = &mut command {
            config.name = name.into();
        }
        creation(f.gateway.window_command(command).unwrap())
            .bot
            .unwrap()
            .id
    };
    let (a, b) = (create("One"), create("Two"));
    let workspace = f.store.home.as_uuid();
    let id = Uuid::new_v4();
    let command = C::CreateRoom {
        id,
        workspace,
        title: "編集 · مؤتمر".into(),
        bots: vec![a, b],
        lead: None,
    };
    let mut denied = principal();
    denied.scopes.clear();
    assert!(matches!(
        f.gateway
            .thread_command(&denied, command.clone(), |_| Ok(())),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
    let mut elsewhere = command.clone();
    if let C::CreateRoom { workspace, .. } = &mut elsewhere {
        *workspace = Uuid::new_v4();
    }
    assert!(matches!(
        f.gateway
            .thread_command(&principal(), elsewhere, |_| Ok(())),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
    let call = |command| {
        let encoded = serde_json::to_vec(&command).unwrap();
        let response = request(&f, serde_json::from_slice(&encoded).unwrap());
        serde_json::from_slice::<R>(&serde_json::to_vec(&response).unwrap()).unwrap()
    };
    let R::RoomChanged {
        request,
        room,
        replayed: false,
    } = call(command.clone())
    else {
        panic!("expected a room")
    };
    assert_eq!(request, id);
    assert_eq!(room.title, "編集 · مؤتمر");
    assert_eq!(room.room.lead_bot, Some(a.as_uuid()));
    assert_eq!(room.room.workspace_id, workspace);
    assert_eq!(room.room.participants.len(), 2);
    assert!(matches!(call(command.clone()), R::RoomChanged {
        request, room: same, replayed: true
    } if request == id && same == room));
    assert!(
        matches!(call(C::WorkspaceRooms { include_global: false, membership: None, workspace, after: None, limit: 8 }),
        R::WorkspaceRooms { items, next: None, .. } if items == [room])
    );
    let mut other_lead = command.clone();
    if let C::CreateRoom { id, lead, .. } = &mut other_lead {
        *id = Uuid::new_v4();
        *lead = Some(b);
    }
    assert!(matches!(
        call(other_lead),
        R::RoomChanged { room, .. } if room.room.lead_bot == Some(b.as_uuid())
    ));
    f.store.moved.store(true, Ordering::Relaxed);
    assert!(matches!(
        f.gateway.thread_command(&principal(), command, |_| Ok(())),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
}

#[test]
fn native_rename_is_revision_checked_receipted_and_requires_bot_authority() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let read = || match request(
        &f,
        C::Read {
            thread: bot.main_chat,
        },
    ) {
        R::Read { snapshot } => snapshot,
        _ => panic!("thread snapshot"),
    };
    let before = read();
    let command = C::Rename {
        id: Uuid::new_v4(),
        thread: bot.main_chat,
        revision: before.revision,
        title: "News discussion".into(),
    };
    let denied = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![],
    };
    assert!(matches!(
        f.gateway
            .thread_command(&denied, command.clone(), |_| Ok(())),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
    assert!(matches!(
        request(&f, command.clone()),
        R::Changed {
            replayed: false,
            ..
        }
    ));
    assert!(matches!(
        request(&f, command),
        R::Changed { replayed: true, .. }
    ));
    let after = read();
    assert_eq!(after.conversation.chat.title, "News discussion");
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(after.settings_revision, before.settings_revision);
    let stale = C::Rename {
        id: Uuid::new_v4(),
        thread: bot.main_chat,
        revision: before.revision,
        title: "Stale title".into(),
    };
    assert!(matches!(
        f.gateway.thread_command(&principal(), stale, |_| Ok(())),
        Err(Refusal::Engine(Error::RevisionConflict))
    ));
    assert_eq!(read().conversation.chat.title, "News discussion");
}
#[test]
fn queue_reads_recheck_workspace_and_keep_the_workers_stamp() {
    use koru_ai_core::bots::queue::*;
    use koru_ai_wire::bot_routines::{Command, Response};
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap()
        .id
        .as_uuid();
    let workspace = f.store.home;
    let call = |cmd| f.gateway.routine_command(&principal(), cmd);
    let request = Waiting {
        include_global: false,
        workspace,
        filter: Some(Filter::Bot(bot)),
        cursor: None,
    };
    let Response::Waiting { page: rows } = call(Command::Waiting(request)).unwrap() else {
        panic!()
    };
    assert_eq!(rows.total, Count::default());
    assert!(rows.groups.iter().any(|g| g.bot == Some(bot)));
    let Response::WaitingCards { page: cards } = call(Command::WaitingCards(WaitingCards {
        include_global: false,
        workspace,
        filter: None,
        cursor: None,
        start: None,
    }))
    .unwrap() else {
        panic!()
    };
    assert_eq!(rows.stamp, cards.stamp);
    let Response::Marks { page } = call(Command::Marks(Marks {
        include_global: false,
        workspace,
        groups: vec![Some(bot), None],
        cursor: None,
    }))
    .unwrap() else {
        panic!()
    };
    assert_eq!(rows.stamp, page.stamp);
    let other = WorkspaceId::new();
    assert_eq!(
        call(Command::Waiting(Waiting {
            include_global: false,
            workspace: other,
            ..request
        }))
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        call(Command::Marks(Marks {
            include_global: false,
            workspace: other,
            groups: vec![],
            cursor: None
        }))
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        call(Command::WaitingCards(WaitingCards {
            include_global: false,
            workspace: other,
            filter: None,
            cursor: None,
            start: None
        }))
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        f.gateway
            .routine_command(
                &crate::GatewayPrincipal {
                    label: "no".into(),
                    scopes: vec![]
                },
                Command::Waiting(request)
            )
            .err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn marked_send_rejects_unknown_occurrence_and_wrong_workspace() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    for workspace in [f.store.home, WorkspaceId::new()] {
        let request = C::Send {
            workspace: None,
            from_card: Some(koru_ai_core::bots::queue::CardSource {
                workspace,
                occurrence: Uuid::new_v4(),
            }),
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            bot: bot.id,
            thread: bot.main_chat,
            body: "Synthetic input".into(),
            in_reply_to: Some(Uuid::new_v4()),
            attachments: vec![],
            references: vec![],
        };
        assert!(matches!(
            f.gateway.thread_command(&principal(), request, |_| Ok(())),
            Err(Refusal::Engine(Error::NotAllowed))
        ));
    }
}

#[test]
fn typed_chat_uses_actual_message_identity_receipts_and_history() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let command = C::Send {
        workspace: None,
        from_card: None,
        mentions: Vec::new(),
        id: Uuid::new_v4(),
        bot: bot.id,
        thread: bot.main_chat,
        body: "Synthetic input".into(),
        in_reply_to: None,
        attachments: vec![],
        references: vec![],
    };
    let R::Accepted {
        message,
        sequence,
        replayed,
        ..
    } = request(&f, command.clone())
    else {
        panic!()
    };
    assert!(!replayed);
    let R::Accepted {
        message: again,
        replayed,
        ..
    } = request(&f, command)
    else {
        panic!()
    };
    assert!(replayed);
    assert_eq!(message, again);
    let R::Read { snapshot } = request(
        &f,
        C::Read {
            thread: bot.main_chat,
        },
    ) else {
        panic!()
    };
    assert_eq!(snapshot.head_sequence, sequence);
    assert_eq!(snapshot.waiting_messages, 1);
    assert!(snapshot.turns.is_empty()); // Acceptance does not fabricate a turn.
    assert_eq!(snapshot.conversation.chat.id, bot.main_chat);
    let R::History {
        messages,
        before,
        after,
    } = request(
        &f,
        C::History {
            thread: bot.main_chat,
            before: None,
        },
    )
    else {
        panic!()
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, message);
    assert_eq!(messages[0].content.body, "Synthetic input");
    assert_eq!(messages[0].created_at_ms, 2);
    assert_eq!(before, None);
    assert_eq!(after, sequence);
    let R::History {
        messages, after, ..
    } = request(
        &f,
        C::Since {
            thread: bot.main_chat,
            after,
        },
    )
    else {
        panic!()
    };
    assert!(messages.is_empty());
    assert_eq!(after, sequence);
    let R::Observed {
        boot,
        cursor,
        gap,
        entries,
        assign_summary_rev,
    } = request(
        &f,
        C::Observe {
            thread: bot.main_chat,
            boot: None,
            after: 0,
        },
    )
    else {
        panic!()
    };
    assert!(gap);
    assert!(entries.is_empty());
    assert!(assign_summary_rev > 0);
    let R::Observed {
        gap,
        assign_summary_rev: unchanged,
        ..
    } = request(
        &f,
        C::Observe {
            thread: bot.main_chat,
            boot: Some(boot),
            after: cursor,
        },
    )
    else {
        panic!()
    };
    assert!(!gap);
    assert_eq!(unchanged, assign_summary_rev);
    let R::Attention { items, next } = request(
        &f,
        C::Attention {
            thread: bot.main_chat,
            after: None,
        },
    ) else {
        panic!()
    };
    assert!(items.is_empty());
    assert!(next.is_none());
    assert!(matches!(
        f.gateway.thread_command(
            &principal(),
            C::Continue {
                id: Uuid::new_v4(),
                thread: bot.main_chat,
                operations: vec![]
            },
            |_| Ok(())
        ),
        Err(Refusal::Engine(Error::InvalidRequest))
    ));
    f.store.moved.store(true, Ordering::Relaxed);
    assert!(matches!(
        f.gateway.thread_command(
            &principal(),
            C::History {
                thread: bot.main_chat,
                before: None
            },
            |_| Ok(())
        ),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
}

#[test]
fn typed_settings_keep_exact_receipts_and_validate_before_mutation() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let mut model = bot.config.model.clone();
    model.requested_model = "specific".into();
    let command = C::Settings {
        id: Uuid::new_v4(),
        bot: bot.id,
        thread: bot.main_chat,
        revision: 1,
        model,
        mode: None,
        fast: Some(true),
        handoff: None,
    };
    assert!(matches!(
        f.gateway
            .thread_command(&principal(), command.clone(), |c| {
                crate::bots_engine::window::readiness::validate(None, c)
            }),
        Err(Refusal::Runtime(_))
    ));
    let R::Read { snapshot } = request(
        &f,
        C::Read {
            thread: bot.main_chat,
        },
    ) else {
        panic!()
    };
    assert_eq!(snapshot.settings_revision, 1);
    let R::Settings {
        revision,
        model,
        replayed,
        ..
    } = request(&f, command.clone())
    else {
        panic!()
    };
    assert_eq!(revision, 2);
    assert_eq!(model.requested_model, "specific");
    assert!(!replayed);
    let R::Settings {
        revision, replayed, ..
    } = f
        .gateway
        .thread_command(&principal(), command, |_| {
            panic!("replayed settings rediscovered runtime")
        })
        .ok()
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(revision, 2);
    assert!(replayed);
    let denied = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![],
    };
    assert!(matches!(
        f.gateway.thread_command(
            &denied,
            C::Read {
                thread: bot.main_chat
            },
            |_| Ok(())
        ),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
}

/// The engine's history read answers with one synthetic message at the
/// asked position: a published Bot reply after sequence 6, a person's
/// words anywhere else. Every other request reaches the real engine.
fn with_history(f: &mut Fixture, reply: Uuid, words: Uuid) {
    let inner = f.gateway.call.clone();
    f.gateway.call = Arc::new(move |request: person::Request| {
        if let Command::Read {
            query: Query::History { after, .. },
        } = &request.command
        {
            let (id, sender, body) = if *after == 6 {
                (reply, "bot:synthetic", "# Plan\n\nShip it on Friday.")
            } else {
                (words, "person:synthetic", "My own words")
            };
            return Ok(person::Reply(serde_json::json!([{
                "id": id,
                "sequence": after + 1,
                "sender": sender,
                "kind": "words",
                "content": {
                    "body": body,
                    "attachments": [],
                    "references": [],
                    "in_reply_to": null,
                    "deadline_ms": null,
                    "reply_to": "thread",
                },
                "created_at_ms": 2,
            }])));
        }
        inner(request)
    });
}

#[test]
fn a_bot_reply_saves_once_per_request_into_the_bots_workspace() {
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let (reply, words) = (Uuid::new_v4(), Uuid::new_v4());
    with_history(&mut f, reply, words);
    let writes = f.store.writes.load(Ordering::Relaxed);
    let save = C::SaveReply {
        id: Uuid::new_v4(),
        thread: bot.main_chat,
        message: reply,
        sequence: 7,
        title: "  Launch plan ".into(),
        document: Uuid::new_v4(),
    };
    let C::SaveReply { document, .. } = save.clone() else {
        unreachable!()
    };
    let R::Saved {
        document: saved,
        workspace,
        title,
        ..
    } = request(&f, save.clone())
    else {
        panic!("saved")
    };
    assert_eq!(saved, document);
    assert_eq!(workspace, f.store.home.as_uuid(), "the Bot's own workspace");
    assert_eq!(title, "Launch plan");
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes + 1);

    // A retry after a lost answer finds the page it made.
    assert!(matches!(request(&f, save.clone()), R::Saved { .. }));
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes + 1);

    // Another request cannot claim that page.
    let C::SaveReply {
        thread,
        message,
        sequence,
        title,
        ..
    } = save
    else {
        unreachable!()
    };
    let rival = C::SaveReply {
        id: Uuid::new_v4(),
        thread,
        message,
        sequence,
        title,
        document,
    };
    assert!(matches!(
        f.gateway.thread_command(&principal(), rival, |_| Ok(())),
        Err(Refusal::Engine(Error::Conflict))
    ));

    // Only the engine's copy of a Bot reply is saved: a person's message,
    // or an id that is not at that position, is refused.
    for (message, sequence) in [(words, 3), (Uuid::new_v4(), 7)] {
        let refused = C::SaveReply {
            id: Uuid::new_v4(),
            thread: bot.main_chat,
            message,
            sequence,
            title: "Not a reply".into(),
            document: Uuid::new_v4(),
        };
        assert!(matches!(
            f.gateway.thread_command(&principal(), refused, |_| Ok(())),
            Err(Refusal::Engine(Error::InvalidRequest))
        ));
    }
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes + 1);
}

/// **Another agent's model hands the conversation off** (2026-12-01):
/// while work is owed it waits; a conversation its agent never answered
/// has no note to ask for, and switches at once, with the handoff file in
/// the Bot's folder and the switch in the chat. (The note itself, asked of
/// an agent that answered, is the engine's: `person::tests::handoff`.)
#[test]
fn another_agents_model_hands_the_conversation_off_with_a_file() {
    use koru_ai_core::bots::*;
    use koru_ai_wire::bot_threads::Handoff;
    let setup = |f: &Fixture, folder: &std::path::Path| {
        f.fs.entries
            .lock()
            .unwrap()
            .insert(folder.to_path_buf(), true);
        let mut command = form(f);
        if let BotCommand::CreateBotWithRole { folder: choice, .. } = &mut command {
            *choice = BotFolderChoice::Selected {
                path: folder.to_str().unwrap().to_owned(),
            };
        }
        creation(f.gateway.window_command(command).unwrap())
            .bot
            .unwrap()
    };
    let settings = |bot: &Bot, model: &koru_ai_core::ModelSelection, handoff| C::Settings {
        id: Uuid::new_v4(),
        bot: bot.id,
        thread: bot.main_chat,
        revision: 1,
        model: model.clone(),
        mode: None,
        fast: None,
        handoff,
    };
    let names = |skip_note| {
        Some(Handoff {
            from: "Claude · Opus 5.5".into(),
            to: "Codex · GPT-5.5".into(),
            skip_note,
            account: None,
        })
    };
    let other = |bot: &Bot| {
        let kind = koru_ai_provider_agent::agent_provider_kinds()
            .into_iter()
            .find(|kind| kind.id != bot.config.model.provider)
            .unwrap();
        koru_ai_core::ModelSelection {
            provider: kind.id,
            requested_model: koru_ai_core::AGENT_DEFAULT_MODEL.into(),
            default_reasoning: Default::default(),
        }
    };

    // Work owed: the switch waits for it.
    let f = Fixture::new();
    let folder = tempfile::tempdir().unwrap();
    let bot = setup(&f, folder.path());
    let model = other(&bot);
    assert!(matches!(
        f.gateway
            .thread_command(&principal(), settings(&bot, &model, None), |_| Ok(())),
        Err(Refusal::Engine(Error::InvalidRequest))
    ));
    request(
        &f,
        C::Send {
            workspace: None,
            from_card: None,
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            bot: bot.id,
            thread: bot.main_chat,
            body: "Synthetic input".into(),
            in_reply_to: None,
            attachments: vec![],
            references: vec![],
        },
    );
    assert!(matches!(
        f.gateway
            .thread_command(&principal(), settings(&bot, &model, names(false)), |_| Ok(
                ()
            )),
        Err(Refusal::Engine(Error::TurnRunning))
    ));

    // Never answered: no note to ask for; the switch, at once.
    let f = Fixture::new();
    let folder = tempfile::tempdir().unwrap();
    let bot = setup(&f, folder.path());
    let model = other(&bot);
    let R::Settings {
        revision,
        model: now,
        ..
    } = request(&f, settings(&bot, &model, names(false)))
    else {
        panic!("the switch")
    };
    assert_eq!(revision, 2);
    assert_eq!(now.provider, model.provider);
    let dir = folder.path().join(".koru").join("handoffs");
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let text = std::fs::read_to_string(dir.join(&files[0])).unwrap();
    assert!(text.contains("# Handoff: Claude · Opus 5.5 → Codex · GPT-5.5"));
    assert!(text.contains("wrote no note"));
    let R::History { messages, .. } = request(
        &f,
        C::History {
            thread: bot.main_chat,
            before: None,
        },
    ) else {
        panic!()
    };
    let switched = serde_json::to_string(&messages).unwrap();
    assert!(switched.contains("agent_switched"), "{switched}");
    assert!(switched.contains(&files[0]), "{switched}");
}
