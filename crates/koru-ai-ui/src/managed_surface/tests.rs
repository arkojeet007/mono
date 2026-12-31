// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::managed::tests::opened;
use crate::reader::Reader;
use std::sync::mpsc::{Receiver, SyncSender};

pub(crate) fn fixture_room(ids: &[uuid::Uuid]) -> koru_ai_core::bots::references::RoomInfo {
    use koru_ai_core::bots::references::{ReferenceParticipant, RoomInfo};
    RoomInfo {
        workspace_id: uuid::Uuid::new_v4(),
        lead_bot: ids.first().copied(),
        last_active_bot: None,
        hop_count: 0,
        hop_limit: 4,
        paused_reason: None,
        pause_target: None,
        queue_target: None,
        participants: ids
            .iter()
            .enumerate()
            .map(|(i, id)| ReferenceParticipant {
                bot_id: *id,
                name: format!("Specialist {i}"),
                avatar: Some(i as u8),
                active: true,
                deleted: false,
            })
            .collect(),
    }
}

#[test]
fn room_document_chip_keeps_the_inline_destination_and_context_id() {
    let (mut surface, commands, _) = surface();
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.turns.clear();
    let lead = state.snapshot.conversation.label.bot_id.as_uuid();
    state.snapshot.room = Some(fixture_room(&[lead, uuid::Uuid::new_v4()]));
    let page = koru_ai_core::DocumentId::new();
    surface.composer.set_text("Write our findings under ");
    assert!(
        surface
            .composer
            .insert_document(page, "Best Sandboxes for Micro VMs")
    );
    assert!(surface.send_composer());
    let (body, references) = commands
        .try_iter()
        .find_map(|command| match command {
            Command::Engine {
                command: C::Send {
                    body, references, ..
                },
                ..
            } => Some((body, references)),
            _ => None,
        })
        .expect("Room message");
    assert_eq!(
        body,
        format!("Write our findings under [[koru://doc/{page}]]")
    );
    assert!(references.contains(&serde_json::json!({"kind":"document","document_id":page})));
}

#[test]
fn room_addresses_are_ordered_chips_not_prose_and_inactive_recipients_keep_the_draft() {
    let (mut surface, commands, _) = surface();
    let a = uuid::Uuid::new_v4();
    let b = uuid::Uuid::new_v4();
    let c = uuid::Uuid::new_v4();
    let mut room = fixture_room(&[a, b, c]);
    room.participants[2].active = false;
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.turns.clear();
    state.snapshot.room = Some(room);
    state.snapshot.conversation.label.bot_id = koru_ai_core::bots::BotId::from_uuid(a);
    surface.sync_room_choices();
    surface.set_mention_choices(&crate::ExtraSection::default());
    assert_eq!(
        surface
            .mention_choices()
            .choices
            .iter()
            .map(|choice| choice.id.clone())
            .collect::<Vec<_>>(),
        [
            a.to_string(),
            b.to_string(),
            koru_editor::components::entity_picker::ROOM_EVERYONE.to_string()
        ]
    );
    assert_eq!(
        surface.composer_placeholder_key(),
        koru_i18n::Key::RoomChatPlaceholder
    );
    let draft =
        format!("@Specialist 2 [[koru://bot/{b}#B]] [[koru://bot/{a}#A]] [[koru://bot/{b}#B]]");
    surface.composer.set_message(&draft, |_| String::new());
    assert!(surface.send_composer());
    let (thread, command) = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Engine {
                thread,
                command: command @ C::Send { .. },
            } => Some((thread, command)),
            _ => None,
        })
        .expect("one native send");
    let C::Send { mentions, .. } = &command else {
        panic!()
    };
    assert_eq!(
        mentions.iter().map(|b| b.as_uuid()).collect::<Vec<_>>(),
        [b, a]
    );
    assert!(surface.managed_failed(
        thread,
        command,
        koru_ai_wire::Failure {
            code: "needs_lead".into(),
            message: "developer".into(),
            retryable: false,
            details: Default::default()
        }
    ));
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(
            surface.lang,
            koru_i18n::Key::RoomChatNeedsLead
        ))
    );
    surface
        .managed
        .as_mut()
        .unwrap()
        .snapshot
        .room
        .as_mut()
        .unwrap()
        .participants[1]
        .active = false;
    assert!(surface.send_composer());
    assert!(commands.try_recv().is_err());
    assert_eq!(surface.composer.message().markdown, draft);
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, koru_i18n::Key::RoomChatStale))
    );
    surface.leave_managed();
    assert!(surface.mention_choices().choices.is_empty());
}

#[test]
fn room_aliases_expand_to_real_members_and_keep_their_faces_without_a_roster() {
    use winit::keyboard::{Key, ModifiersState};
    for alias in ["@all ", "@Everyone "] {
        let (mut view, jobs, _) = surface();
        let ids = [
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
        ];
        let mut room = fixture_room(&ids);
        room.participants[0].avatar = Some(55);
        room.participants[1].avatar = Some(67);
        room.participants[2].active = false;
        room.participants[3].deleted = true;
        let state = view.managed.as_mut().unwrap();
        state.snapshot.turns.clear();
        state.snapshot.room = Some(room);
        view.sync_room_choices();
        view.set_bot_faces(Default::default());
        assert_eq!(view.bot_faces[&ids[0]], 55);
        assert_eq!(view.bot_faces[&ids[1]], 67);
        assert_eq!(
            view.mention_choices()
                .choices
                .iter()
                .map(|c| c.face)
                .collect::<Vec<_>>(),
            vec![Some(55), Some(67), None],
            "Room @ mention rows carry each member's avatar face while @all keeps the glyph"
        );
        for ch in format!("{alias}hello").chars() {
            let s = ch.to_string();
            view.composer.key(
                &Key::Character(s.as_str().into()),
                Some(&s),
                ModifiersState::empty(),
            );
        }
        let body = view.composer.message().markdown;
        assert!(
            body.contains(&ids[0].to_string())
                && body.contains(&ids[1].to_string())
                && body.ends_with(" hello"),
            "{body}"
        );
        assert!(view.send_composer());
        let mentions = jobs
            .try_iter()
            .find_map(|cmd| match cmd {
                Command::Engine {
                    command: C::Send { mentions, .. },
                    ..
                } => Some(mentions),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            mentions.iter().map(|b| b.as_uuid()).collect::<Vec<_>>(),
            ids[..2]
        );
    }
}

#[test]
fn room_stop_fences_the_actual_floor_even_while_parked() {
    let (mut view, jobs, _) = surface();
    let state = view.managed.as_mut().unwrap();
    let host = state.snapshot.conversation.label.bot_id.as_uuid();
    let other = uuid::Uuid::new_v4();
    state.snapshot.room = Some(fixture_room(&[host, other]));
    let turn = &mut state.snapshot.turns[0];
    turn.bot = other;
    turn.state = "parked".into();
    turn.session = None;
    let active = turn.id;
    assert!(view.activate_send_button());
    let Command::Engine {
        thread,
        command: command @ C::StopRoom { .. },
    } = jobs.try_recv().unwrap()
    else {
        panic!()
    };
    assert!(
        matches!(&command,C::StopRoom{thread:room,target,..} if *target==active && *room==thread)
    );
    assert!(view.managed_failed(
        thread,
        command,
        koru_ai_wire::Failure {
            code: "queue_full".into(),
            message: "developer".into(),
            retryable: false,
            details: Default::default()
        }
    ));
    assert_eq!(
        view.status.as_deref(),
        Some(koru_i18n::t(view.lang, koru_i18n::Key::RoomChatQueueFull))
    );
}

#[test]
fn a_new_native_question_stays_after_the_previous_answer_while_waiting() {
    let (mut surface, _, _) = surface();
    let state = surface.managed.as_mut().unwrap();
    let mut first = crate::managed::tests::message(1, uuid::Uuid::new_v4());
    first.sender = "person:fixture".into();
    first.content.body = "Tell me a joke".into();
    let mut reply = crate::managed::tests::message(2, uuid::Uuid::new_v4());
    reply.content.body = "A short joke.".into();
    reply.content.in_reply_to = Some(first.id);
    let mut next = crate::managed::tests::message(3, uuid::Uuid::new_v4());
    next.sender = "person:fixture".into();
    next.content.body = "What is the news?".into();
    let expected = [first.id, reply.id, next.id].map(MessageId::from_uuid);
    for message in [first, reply, next] {
        state.ingest(message);
    }
    surface.transcript = Some(state.transcript());
    surface.rebuild_messages(640.0);
    let shown: Vec<_> = surface
        .message_layouts
        .iter()
        .filter_map(|m| m.id)
        .collect();
    assert_eq!(&shown[..3], &expected);
    surface.rebuild_messages(480.0);
    let shown: Vec<_> = surface
        .message_layouts
        .iter()
        .filter_map(|m| m.id)
        .collect();
    assert_eq!(
        &shown[..3],
        &expected,
        "resizing must preserve engine order"
    );
}

#[test]
fn native_instruction_notice_reaches_the_existing_visible_status_surface() {
    let (mut surface, _, _) = surface();
    let state = surface.managed.as_ref().unwrap();
    let mut entry = crate::managed::tests::event(state, 1, None);
    entry.observation.event = koru_ai_wire::bot_threads::AgentEvent::Notice {
        turn_id: entry.observation.turn.id.to_string().parse().unwrap(),
        text: "Edited instructions were unavailable; built-in instructions were used.".into(),
    };
    let update = managed::Refreshed {
        navigation: Default::default(),
        snapshot: state.snapshot.clone(),
        messages: vec![],
        after: state.after,
        feed: managed::Feed {
            summary_rev: 0,
            boot: uuid::Uuid::new_v4(),
            cursor: 1,
            gap: false,
            entries: vec![entry],
        },
        questions: vec![],
        attention: Default::default(),
    };
    assert!(surface.managed_refreshed(update));
    assert_eq!(
        surface.status.as_deref(),
        Some("Edited instructions were unavailable; built-in instructions were used.")
    );
    assert!(surface.managed.as_ref().unwrap().notice.is_none());
}

#[test]
fn assigning_the_window_profile_never_lists_ordinary_chats_for_a_bot() {
    let (mut surface, commands, _) = surface();
    let profile = koru_ai_core::ProfileId::new();
    surface.transcript.as_mut().unwrap().chat.profile_id = Some(profile);
    assert!(surface.set_profile(Some(profile)));
    assert!(commands.try_recv().is_err());
    assert!(!surface.queue_command(Command::ListChats(Some(profile))));
    assert!(surface.status.is_none());
    assert!(surface.activate_send_button());
    assert!(matches!(
        commands.try_recv().unwrap(),
        Command::Engine {
            command: C::Stop { .. },
            ..
        }
    ));
}

#[test]
fn attachment_send_keeps_ids_and_receipt_identity_on_the_engine_carrier() {
    let (mut surface, _, _) = surface();
    let thread = surface.managed.as_ref().unwrap().thread();
    let operation_id = uuid::Uuid::new_v4();
    let attachment = koru_ai_core::ChatAttachmentId::new();
    let request = koru_ai_wire::SendTurnRequest {
        destination_workspace: None,
        operation_id,
        chat_id: thread,
        surface: SURFACE,
        markdown: "with a file".into(),
        explicit_refs: vec![],
        reasoning_override: None,
        web_search: false,
        system_prompt_override: None,
        replace_pinned_documents: true,
        attachment_ids: vec![attachment],
        answers: None,
        skills: vec!["review-doc".into()],
        mini_app_host: None,
        mini_app_refinement: None,
    };
    let Some(Command::Engine {
        command:
            C::Send {
                id,
                attachments,
                references,
                thread: sent_thread,
                ..
            },
        ..
    }) = surface.managed_command(Command::Send(request))
    else {
        panic!("engine send expected")
    };
    assert_eq!(id, operation_id);
    assert_eq!(sent_thread, thread);
    assert_eq!(attachments, vec![serde_json::json!(attachment.as_uuid())]);
    assert_eq!(
        references,
        vec![serde_json::json!({"kind":"skill","name":"review-doc"})]
    );
}

pub(crate) fn surface() -> (ChatSurface, Receiver<Command>, SyncSender<Update>) {
    let opened = opened();
    let mut surface = ChatSurface::new_owned_at(None);
    surface.bind_owned(crate::OwnedConversation {
        chat: opened.snapshot.conversation.chat.id,
        destination: WorkspaceId::new(),
        provider: opened
            .snapshot
            .conversation
            .chat
            .current_model
            .provider
            .clone(),
        offers: Default::default(),
        refusals: &[],
    });
    let (reader, commands, updates) = Reader::test_pair();
    surface.reader = Some(reader);
    surface.managed_opened(opened);
    while commands.try_recv().is_ok() {}
    (surface, commands, updates)
}

fn send(surface: &mut ChatSurface) -> C {
    let state = surface.managed.as_ref().unwrap();
    C::Send {
        workspace: None,
        from_card: None,
        mentions: Vec::new(),
        id: uuid::Uuid::new_v4(),
        bot: state.snapshot.conversation.label.bot_id,
        thread: state.thread(),
        body: "Keep exactly this".into(),
        in_reply_to: None,
        attachments: vec![],
        references: vec![],
    }
}

#[test]
fn acceptance_is_not_a_running_attempt_and_stop_names_real_turn() {
    let (mut surface, commands, _updates) = surface();
    let command = send(&mut surface);
    let C::Send { id, thread, .. } = command else {
        unreachable!()
    };
    surface.managed.as_mut().unwrap().pending_send = Some(command);
    assert!(surface.managed_reply(
        thread,
        R::Accepted {
            request: id,
            message: uuid::Uuid::new_v4(),
            thread: thread.as_uuid(),
            sequence: 1,
            replayed: false
        }
    ));
    assert!(surface.attempt.is_none() && surface.pending_assistant_message_id.is_none());
    let actual = surface.managed.as_ref().unwrap().primary_turn().unwrap();
    assert_eq!(surface.send_mode(), queue::SendMode::Stop);
    assert!(surface.activate_send_button());
    let Command::Engine {
        command: C::Stop { turn, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected stop")
    };
    assert_eq!(
        (turn.id, turn.generation, turn.worker, turn.session),
        (actual.id, actual.generation, actual.worker, actual.session)
    );
}

#[test]
fn directed_workspace_is_fixed_for_room_and_required_for_global_main_only() {
    use koru_ai_core::bots::SendWorkspace;
    let (mut surface, commands, _updates) = surface();
    let a = WorkspaceId::new();
    let b = WorkspaceId::new();
    surface.set_context_workspace(Some(a));
    assert_eq!(surface.managed_send_workspace(), None);
    surface.managed.as_mut().unwrap().snapshot.send_workspace = Some(SendWorkspace::Fixed(b));
    assert!(surface.send_to_bot("Fixed"));
    assert!(commands.try_iter().any(
        |cmd| matches!(cmd,Command::Engine{command:C::Send{workspace:Some(w),..},..} if w==b)
    ));
    surface.managed.as_mut().unwrap().snapshot.send_workspace = Some(SendWorkspace::Window);
    surface.set_context_workspace(None);
    assert!(!surface.send_to_bot("No fallback"));
}

#[test]
fn uncertain_send_reuses_id_after_rebinding_and_never_clears_other_chat() {
    let (mut surface, commands, _updates) = surface();
    let a = WorkspaceId::new();
    surface.set_context_workspace(Some(a));
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.send_workspace = Some(koru_ai_core::bots::SendWorkspace::Window);
    state.snapshot.turns.clear();
    surface.composer.set_text("Keep exactly this");
    assert!(surface.send_composer());
    let command=commands.try_iter().find_map(|cmd|match cmd{
        Command::Engine{command,..} if matches!(&command,C::Send{workspace:Some(w),..} if *w==a)=>Some(command),
        _=>None,
    }).expect("send captures workspace at acceptance");
    let serialized = serde_json::to_value(&command).unwrap();
    let C::Send { id, thread, .. } = command else {
        unreachable!()
    };
    let snapshot = surface.managed.as_ref().unwrap().snapshot.clone();
    surface.managed.as_mut().unwrap().pending_send = Some(command.clone());
    surface.managed_failed(
        thread,
        command,
        koru_ai_wire::Failure {
            code: "gateway_unavailable".into(),
            message: "offline".into(),
            retryable: true,
            details: Default::default(),
        },
    );
    assert!(surface.managed.as_ref().unwrap().retry_send);
    surface.leave_managed();
    surface.set_context_workspace(Some(WorkspaceId::new()));
    assert!(surface.managed.is_none());
    assert_eq!(surface.managed_outbox.len(), 1);
    surface.managed_opened(managed::Opened {
        navigation: Default::default(),
        snapshot,
        messages: vec![],
        before: None,
        after: 0,
        settings: None,
        questions: vec![],
        attention: Default::default(),
    });
    surface.maintain_managed(Instant::now() + Duration::from_secs(3));
    let retried = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|c| match c {
            Command::Engine {
                command: C::Send { .. },
                ..
            } => Some(c),
            _ => None,
        })
        .unwrap();
    let Command::Engine {
        command: retried, ..
    } = retried
    else {
        unreachable!()
    };
    assert_eq!(serde_json::to_value(retried).unwrap(), serialized);
    assert!(!surface.managed_reply(
        ChatId::new(),
        R::Accepted {
            request: id,
            message: uuid::Uuid::new_v4(),
            thread: thread.as_uuid(),
            sequence: 1,
            replayed: false
        }
    ));
    assert!(surface.managed.as_ref().unwrap().pending_send.is_some());
}

#[test]
fn changing_native_model_keeps_the_actual_running_turn_and_stop_target() {
    let (mut surface, commands, _) = surface();
    let state = surface.managed.as_ref().unwrap();
    let thread = state.thread();
    let actual = state.primary_turn().unwrap();
    let turns = serde_json::to_value(&state.snapshot.turns).unwrap();
    let mut next = state.snapshot.conversation.chat.current_model.clone();
    next.requested_model = "next-model".into();
    let revision = state.snapshot.settings_revision + 1;
    assert!(surface.managed_reply(
        thread,
        R::Settings {
            request: uuid::Uuid::new_v4(),
            revision,
            model: next.clone(),
            mode: None,
            fast: None,
            replayed: false,
        }
    ));
    assert_eq!(
        serde_json::to_value(&surface.managed.as_ref().unwrap().snapshot.turns).unwrap(),
        turns
    );
    assert_eq!(
        surface.transcript.as_ref().unwrap().chat.current_model,
        next
    );
    assert_eq!(surface.send_mode(), queue::SendMode::Stop);
    assert!(surface.status.is_none());
    assert!(surface.activate_send_button());
    assert!(commands.try_iter().any(|command| matches!(command, Command::Engine { command: C::Stop { turn, .. }, .. } if (turn.id, turn.generation, turn.worker, turn.session) == (actual.id, actual.generation, actual.worker, actual.session))));
}

#[test]
fn hidden_surface_has_no_poll_deadline_or_new_jobs() {
    let (mut surface, commands, _updates) = surface();
    surface.deactivate();
    assert!(surface.reader.is_none());
    surface.maintain_managed(Instant::now() + Duration::from_secs(2));
    assert!(commands.try_recv().is_err());
    assert!(!surface.managed.as_ref().unwrap().polling);
}

#[test]
fn model_controls_preserve_conversation_fields_and_never_change_global_defaults() {
    let (mut surface, commands, _updates) = surface();
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.conversation.chat.agent_mode = Some("plan".into());
    state.snapshot.conversation.chat.agent_fast = Some(true);
    state.snapshot.settings_revision = 7;
    let thread = state.thread();
    let mut model = state.snapshot.conversation.chat.current_model.clone();
    model.requested_model = "another-model".into();
    assert!(surface.queue_command(Command::UpdateModel(
        thread,
        UpdateChatModelRequest {
            model: model.clone()
        }
    )));
    let Command::Engine {
        command:
            C::Settings {
                revision,
                mode,
                fast,
                model: selected,
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected engine settings")
    };
    assert_eq!(revision, 7);
    assert_eq!(mode.as_deref(), Some("plan"));
    assert_eq!(fast, Some(true));
    assert_eq!(selected, model);
    assert!(commands.try_recv().is_err());
}

#[test]
fn history_loading_is_bounded_and_local_blocks_offer_no_durable_link() {
    let (mut surface, commands, _updates) = surface();
    surface.managed.as_mut().unwrap().before = Some(40);
    surface.follow_tail = false;
    surface.conversation_scroll = 0.0;
    let now = Instant::now();
    surface.maintain_managed(now);
    surface.maintain_managed(now);
    let reads = std::iter::from_fn(|| commands.try_recv().ok())
        .filter(|command| {
            matches!(
                command,
                Command::Engine {
                    command: C::History {
                        before: Some(40),
                        ..
                    },
                    ..
                }
            )
        })
        .count();
    assert_eq!(reads, 1);
    assert!(surface.managed.as_ref().unwrap().history_pending);
}

/// **The setup's role goes to the Bot as the person's first message**
/// (2026-11-23): one Send to the conversation's own Bot, with the words as
/// typed, and the composer's draft untouched. Nothing for empty words.
#[test]
fn the_setup_role_is_sent_as_the_first_message() {
    let (mut surface, commands, _) = surface();
    surface.composer.set_text("a draft of my own");
    while commands.try_recv().is_ok() {}
    assert!(!surface.send_to_bot("   "));
    assert!(surface.send_to_bot("Hi WebDev\n\nWebDev builds koru.do."));
    let sent = commands.try_iter().find_map(|command| match command {
        Command::Engine {
            command: C::Send { body, bot, .. },
            ..
        } => Some((body, bot)),
        _ => None,
    });
    let state = surface.managed.as_ref().unwrap();
    assert_eq!(
        sent,
        Some((
            "Hi WebDev\n\nWebDev builds koru.do.".to_owned(),
            state.snapshot.conversation.label.bot_id
        ))
    );
    assert_eq!(surface.composer.text(), "a draft of my own");
}

/// **A Bot's *Waiting to start…* says so for three seconds and goes**
/// (Steven, 2026-11-25): the line shows when words wait and nothing runs,
/// asks for the tick that takes it down, is gone after it, and a later wait
/// says so again.
#[test]
fn the_waiting_line_goes_after_three_seconds() {
    let (mut surface, _, _) = surface();
    let waiting = koru_i18n::t(surface.lang, koru_i18n::Key::BotsEngineWaiting);
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.turns.clear();
    state.snapshot.waiting_messages = 1;
    let start = std::time::Instant::now();
    assert!(surface.maintain_waiting_line(start), "the clock starts");
    assert_eq!(surface.managed_line(), Some(waiting));
    let down = surface
        .maintenance_deadline()
        .expect("a tick to take it down");
    assert!(down <= start + WAITING_LINE_FOR);

    assert!(surface.maintain_waiting_line(start + WAITING_LINE_FOR));
    surface.managed_waiting_since = Some(start - WAITING_LINE_FOR);
    assert_eq!(surface.managed_line(), None, "gone, though it still waits");
    assert!(!surface.maintain_waiting_line(start + WAITING_LINE_FOR * 2));

    // The wait ends; the next one says so again.
    surface.managed.as_mut().unwrap().snapshot.waiting_messages = 0;
    surface.maintain_waiting_line(start + WAITING_LINE_FOR * 2);
    assert!(surface.managed_waiting_since.is_none());
    surface.managed.as_mut().unwrap().snapshot.waiting_messages = 1;
    assert_eq!(surface.managed_line(), Some(waiting));
}

/// **Another agent's model hands a Bot's conversation over** (2026-12-01):
/// a `Settings` with the handoff, sent again while the conversation works
/// and while the old agent writes its note, until the switch answers.
#[test]
fn another_agents_model_is_a_handoff_sent_again_until_the_conversation_moves() {
    let (mut surface, commands, _updates) = surface();
    surface.owned.as_mut().unwrap().offers.handoff = true;
    let state = surface.managed.as_ref().unwrap();
    let thread = state.thread();
    let mut model = state.snapshot.conversation.chat.current_model.clone();
    model.provider = koru_ai_core::AiProviderId::parse("agent-handoff-target").unwrap();
    model.requested_model = "target-model".into();
    assert_ne!(
        model.provider,
        state.snapshot.conversation.chat.current_model.provider
    );
    assert!(surface.queue_command(Command::UpdateModel(
        thread,
        UpdateChatModelRequest {
            model: model.clone()
        }
    )));
    let Command::Engine { command: sent, .. } = commands.try_recv().unwrap() else {
        panic!("expected engine settings")
    };
    let C::Settings {
        id,
        mode,
        fast,
        handoff: Some(handoff),
        ..
    } = &sent
    else {
        panic!("a handoff")
    };
    let id = *id;
    assert_eq!((mode, fast), (&None, &None), "the old agent's mode stays");
    assert!(!handoff.skip_note);
    assert_ne!(handoff.from, handoff.to);
    let to = handoff.to.clone();
    // The conversation works: said, and sent again shortly.
    assert!(surface.managed_failed(
        thread,
        sent.clone(),
        koru_ai_wire::Failure {
            code: "bot_working".into(),
            message: String::new(),
            retryable: false,
            details: Default::default(),
        }
    ));
    let waiting = surface.managed_line().unwrap().to_owned();
    assert!(waiting.contains(&to), "{waiting}");
    surface.maintain_managed(Instant::now());
    assert!(
        !commands.try_iter().any(|c| matches!(
            c,
            Command::Engine {
                command: C::Settings { .. },
                ..
            }
        )),
        "not at once"
    );
    surface.maintain_managed(Instant::now() + Duration::from_secs(4));
    assert!(commands.try_iter().any(|c| matches!(
        c,
        Command::Engine { command: C::Settings { id: again, .. }, .. } if again == id
    )));
    // The old agent writes its note.
    assert!(surface.managed_reply(thread, R::HandoffWriting { request: id }));
    let writing = surface.managed_line().unwrap().to_owned();
    assert!(writing.contains("handoff note"), "{writing}");
    // Moved.
    assert!(surface.managed_reply(
        thread,
        R::Settings {
            request: id,
            revision: 9,
            model: model.clone(),
            mode: None,
            fast: None,
            replayed: false,
        }
    ));
    assert!(surface.managed.as_ref().unwrap().handoff.is_none());
    assert_eq!(
        surface.transcript.as_ref().unwrap().chat.current_model,
        model
    );
    assert!(
        surface
            .managed_line()
            .is_none_or(|line| !line.contains(&to))
    );
    // A refusal that is not the conversation working ends it.
    assert!(surface.queue_command(Command::UpdateModel(
        thread,
        UpdateChatModelRequest {
            model: {
                let mut back = model.clone();
                back.provider = koru_ai_core::AiProviderId::parse("agent-another").unwrap();
                back
            }
        }
    )));
    let Command::Engine { command: back, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    assert!(surface.managed_failed(
        thread,
        back,
        koru_ai_wire::Failure {
            code: "bot_conflict".into(),
            message: String::new(),
            retryable: false,
            details: Default::default(),
        }
    ));
    assert!(surface.managed.as_ref().unwrap().handoff.is_none());
}

/// Without the owner's handoff offer, the conversation keeps its agent.
#[test]
fn a_conversation_without_handoffs_keeps_its_agent() {
    let (mut surface, commands, _updates) = surface();
    let state = surface.managed.as_ref().unwrap();
    let thread = state.thread();
    let mut model = state.snapshot.conversation.chat.current_model.clone();
    model.provider = koru_ai_core::AiProviderId::parse("agent-handoff-target").unwrap();
    surface.queue_command(Command::UpdateModel(
        thread,
        UpdateChatModelRequest { model },
    ));
    assert!(!commands.try_iter().any(|c| matches!(
        c,
        Command::Engine {
            command: C::Settings { .. },
            ..
        }
    )));
}

/// **A host opens the model picker** (a Bot's *Switch model…*,
/// 2026-12-01): only once the chat is read.
#[test]
fn a_host_opens_the_model_picker_once_the_chat_is_read() {
    let mut unread = ChatSurface::new_owned_at(None);
    assert!(!unread.open_model_choice());
    assert!(!unread.chat_model_open);
    let (mut surface, _commands, _updates) = surface();
    assert!(surface.open_model_choice());
    assert!(surface.chat_model_open);
}

/// **Choosing another agent's model only chooses it** (2026-12-01: "there
/// should be an explicit switch button. I also don't see the effort
/// selection"): nothing is sent; the picker offers its levels, the note
/// toggle and *Switch*, which sends the handoff with what was chosen.
#[test]
fn another_agents_model_waits_for_switch_with_its_level_and_note() {
    use koru_agent_config_ui::effort::{Effort, Level};
    use koru_agent_config_ui::picker::Outcome;
    let (mut surface, commands, _updates) = surface();
    surface.owned.as_mut().unwrap().offers.handoff = true;
    let state = surface.managed.as_mut().unwrap();
    state.ingest(crate::managed::tests::message(90, uuid::Uuid::new_v4()));
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    assert!(surface.open_model_choice());
    let target = koru_ai_core::AiProviderId::parse("agent-handoff-target").unwrap();
    assert!(
        surface.apply_picker_outcome(Outcome::Model {
            provider: target.clone(),
            model: "target-model".into(),
        }) == Some(true)
    );
    assert!(
        !commands.try_iter().any(|c| matches!(
            c,
            Command::Engine {
                command: C::Settings { .. },
                ..
            }
        )),
        "chosen, not sent"
    );
    let offer = surface.switch_offer().expect("the switch row");
    assert!(offer.label.starts_with("Switch to"), "{}", offer.label);
    assert_eq!(offer.note.as_ref().map(|(_, on)| *on), Some(true));
    // Its level and the note, kept with the choice.
    surface.apply_picker_outcome(Outcome::Level(Effort::Level(Level::High)));
    surface.apply_picker_outcome(Outcome::SwitchNote(false));
    let staged = surface.handoff_choice.clone().unwrap();
    assert_eq!(
        staged.model.default_reasoning,
        ReasoningChoice::Level(koru_ai_core::ReasoningLevel::High)
    );
    assert!(!staged.note);
    // Switch.
    assert_eq!(surface.apply_picker_outcome(Outcome::Switch), Some(true));
    assert!(!surface.chat_model_open);
    assert!(surface.handoff_choice.is_none());
    let Some(C::Settings {
        model,
        handoff: Some(handoff),
        ..
    }) = commands.try_iter().find_map(|c| match c {
        Command::Engine {
            command: settings @ C::Settings { .. },
            ..
        } => Some(settings),
        _ => None,
    })
    else {
        panic!("the handoff")
    };
    assert_eq!(model.provider, target);
    assert_eq!(
        model.default_reasoning,
        ReasoningChoice::Level(koru_ai_core::ReasoningLevel::High)
    );
    assert!(handoff.skip_note);
    // Opening the picker again starts on the chat's own model.
    surface.handoff_choice = Some(staged);
    surface.open_model_choice();
    assert!(surface.handoff_choice.is_none());
}

#[test]
fn same_provider_account_switch_sends_handoff_with_account() {
    use koru_agent_config_ui::picker::{AccountChoice, Outcome};
    let (mut surface, commands, _updates) = surface();
    surface.owned.as_mut().unwrap().offers.handoff = true;
    let state = surface.managed.as_mut().unwrap();
    state.ingest(crate::managed::tests::message(90, uuid::Uuid::new_v4()));
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    let provider = surface
        .transcript
        .as_ref()
        .unwrap()
        .chat
        .current_model
        .provider
        .clone();
    let key = crate::agents::agent_key(&provider)
        .expect("agent key")
        .to_owned();
    let choice = |id: &str, label: &str, active: bool| AccountChoice {
        id: Some(id.into()),
        label: label.into(),
        letter: label[..1].to_uppercase(),
        color: None,
        detail: Some("Max".into()),
        active,
        usable: true,
        limits: Vec::new(),
        note: None,
    };
    surface.set_agent_accounts(vec![crate::AgentAccountsView {
        key,
        choices: vec![
            choice("personal", "Personal", true),
            choice("koru", "Koru team", false),
        ],
        chats: std::sync::Arc::new(std::collections::HashMap::new()),
    }]);
    assert!(surface.open_model_choice());
    surface.apply_picker_outcome(Outcome::Account {
        provider: provider.clone(),
        account: Some("koru".into()),
    });
    let offer = surface.switch_offer().expect("account switch footer");
    assert_eq!(offer.label, "Switch to Koru team");
    assert_eq!(surface.apply_picker_outcome(Outcome::Switch), Some(true));
    let Some(C::Settings {
        model,
        handoff: Some(handoff),
        ..
    }) = commands.try_iter().find_map(|c| match c {
        Command::Engine {
            command: settings @ C::Settings { .. },
            ..
        } => Some(settings),
        _ => None,
    })
    else {
        panic!("expected account switch handoff settings command");
    };
    assert_eq!(model.provider, provider);
    assert_eq!(handoff.from, "Personal");
    assert_eq!(handoff.to, "Koru team");
    assert!(!handoff.skip_note);
    assert_eq!(
        handoff.account,
        Some(koru_ai_wire::bot_threads::HandoffAccount::Account { id: "koru".into() })
    );
}

#[test]
fn exhausted_account_defaults_handoff_note_off_so_switch_exports_transcript_directly() {
    use koru_agent_config_ui::picker::{AccountChoice, AccountLimit, Outcome};
    let (mut surface, commands, _updates) = surface();
    surface.owned.as_mut().unwrap().offers.handoff = true;
    let state = surface.managed.as_mut().unwrap();
    state.ingest(crate::managed::tests::message(90, uuid::Uuid::new_v4()));
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    let provider = surface
        .transcript
        .as_ref()
        .unwrap()
        .chat
        .current_model
        .provider
        .clone();
    let key = crate::agents::agent_key(&provider)
        .expect("agent key")
        .to_owned();
    surface.set_agent_accounts(vec![crate::AgentAccountsView {
        key,
        choices: vec![
            AccountChoice {
                id: Some("koru".into()),
                label: "Koru".into(),
                letter: "K".into(),
                color: None,
                detail: Some("Max".into()),
                active: true,
                usable: true,
                limits: vec![AccountLimit {
                    label: "Week".into(),
                    left: 0.0,
                    amount: "Limit reached".into(),
                    resets: Some("resets Dec 12".into()),
                    low: true,
                }],
                note: None,
            },
            AccountChoice {
                id: Some("personal".into()),
                label: "Personal".into(),
                letter: "P".into(),
                color: None,
                detail: Some("Max".into()),
                active: false,
                usable: true,
                limits: Vec::new(),
                note: None,
            },
        ],
        chats: std::sync::Arc::new(std::collections::HashMap::new()),
    }]);
    assert!(surface.open_model_choice());
    surface.apply_picker_outcome(Outcome::Account {
        provider: provider.clone(),
        account: Some("personal".into()),
    });
    let offer = surface.switch_offer().expect("account switch footer");
    assert_eq!(offer.label, "Switch to Personal");
    assert_eq!(
        offer.note.as_ref().map(|(_, checked)| *checked),
        Some(false),
        "exhausted account must default Handoff note off"
    );
    assert_eq!(surface.apply_picker_outcome(Outcome::Switch), Some(true));
    let Some(C::Settings {
        handoff: Some(handoff),
        ..
    }) = commands.try_iter().find_map(|c| match c {
        Command::Engine {
            command: settings @ C::Settings { .. },
            ..
        } => Some(settings),
        _ => None,
    })
    else {
        panic!("expected account switch handoff settings command");
    };
    assert!(handoff.skip_note);
}

#[test]
fn failed_handoff_note_turn_accelerates_resend_so_switch_completes_automatically() {
    let (mut surface, commands, _updates) = surface();
    surface.owned.as_mut().unwrap().offers.handoff = true;
    let thread = surface.managed.as_ref().unwrap().thread();
    let bot = surface
        .managed
        .as_ref()
        .unwrap()
        .snapshot
        .conversation
        .label
        .bot_id;
    let mut model = surface
        .transcript
        .as_ref()
        .unwrap()
        .chat
        .current_model
        .clone();
    model.provider = koru_ai_core::AiProviderId::parse("agent-handoff-target").unwrap();
    surface.queue_command(Command::UpdateModel(
        thread,
        UpdateChatModelRequest { model },
    ));
    let Some(Command::Engine {
        command: C::Settings { id, .. },
        ..
    }) = commands.try_iter().find(|c| {
        matches!(
            c,
            Command::Engine {
                command: C::Settings {
                    handoff: Some(_),
                    ..
                },
                ..
            }
        )
    })
    else {
        panic!("expected handoff command");
    };
    assert!(surface.managed_reply(thread, R::HandoffWriting { request: id }));
    let before = surface
        .managed
        .as_ref()
        .unwrap()
        .handoff
        .as_ref()
        .unwrap()
        .resend_at
        .expect("scheduled");
    assert!(before > Instant::now() + Duration::from_secs(1));

    // Simulate the outgoing account hitting its limit during the note turn.
    let mut snapshot = surface.managed.as_ref().unwrap().snapshot.clone();
    snapshot.turns = vec![koru_ai_wire::bot_threads::ActiveTurn {
        id: uuid::Uuid::new_v4(),
        bot: bot.as_uuid(),
        generation: 1,
        state: "needs_you".into(),
        session: None,
        worker: Some(uuid::Uuid::new_v4()),
        reply_message: None,
        details: serde_json::json!({"setup_failure": "run_ended"}),
        created_at_ms: 1,
    }];
    surface.managed_refreshed(crate::managed::Refreshed {
        navigation: Default::default(),
        snapshot,
        messages: vec![],
        after: 0,
        feed: crate::managed::Feed {
            summary_rev: 0,
            boot: uuid::Uuid::nil(),
            cursor: 0,
            gap: false,
            entries: vec![],
        },
        questions: vec![],
        attention: Default::default(),
    });
    let after = surface
        .managed
        .as_ref()
        .unwrap()
        .handoff
        .as_ref()
        .unwrap()
        .resend_at
        .expect("accelerated");
    assert!(
        after <= Instant::now() + Duration::from_millis(200),
        "failed handoff note must accelerate resend instead of waiting"
    );
}

#[test]
fn an_image_alone_is_sent_and_leaves_the_composer_empty() {
    let (mut surface, commands, _) = surface();
    let thread = surface.managed.as_ref().unwrap().thread();
    let mut draft = crate::attachments::Draft::from_path(
        std::path::PathBuf::from("shot.png"),
        koru_ai_core::AttachmentSource::FilePicker,
    );
    draft.state = crate::attachments::DraftState::Stored;
    surface.strips.push(thread, draft);
    surface.focus = crate::Focus::Composer;
    surface.composer.set_focused(true);
    assert!(surface.key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        None,
        winit::keyboard::ModifiersState::empty()
    ));
    let sent = commands.try_recv();
    let Ok(Command::Engine {
        command: C::Send { id, .. },
        ..
    }) = sent
    else {
        panic!("engine send expected")
    };
    assert!(surface.managed_reply(
        thread,
        R::Accepted {
            request: id,
            message: uuid::Uuid::new_v4(),
            thread: thread.as_uuid(),
            sequence: 1,
            replayed: false
        }
    ));
    assert!(surface.strip().is_empty());
}
