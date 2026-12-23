// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn room_failure_names_the_member_before_the_next_reply_without_retry_controls() {
    let (mut view, _, _) = surface();
    let state = view.managed.as_mut().unwrap();
    let host = state.snapshot.conversation.label.bot_id.as_uuid();
    let other = Uuid::new_v4();
    state.snapshot.room = Some(crate::managed_surface::tests::fixture_room(&[host, other]));
    let id = Uuid::new_v4();
    let mut note = managed::tests::message(1, id);
    note.kind = "setup_note".into();
    note.sender = other.to_string();
    note.content.body.clear();
    note.content.references = vec![serde_json::json!({
        "notice":"session_setup_failed", "turn":Uuid::new_v4(), "reason":"provider"
    })];
    state.ingest(note);
    let reply = Uuid::new_v4();
    let mut next = managed::tests::message(2, reply);
    next.sender = host.to_string();
    state.ingest(next);
    view.rebuild_managed_navigation(400.);
    let rows = &view.managed.as_ref().unwrap().navigation.rows;
    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        [id, reply]
    );
    let row = &rows[0];
    assert_eq!(row.before, Some(MessageId::from_uuid(reply)));
    assert_eq!(row.heading, "Specialist 1");
    assert_eq!(row.body, "The provider reported an error");
    assert!(row.height > 0. && row.action.is_none());
    assert!(rows[1].body.starts_with("Lead · "));
    assert_eq!(rows[1].targets[0].name, "Specialist 0");
    let mut speaker_x = Vec::new();
    for row in rows {
        let tree = row.compact_tree(
            &mut view.engine,
            &view.bot_faces,
            400.,
            &crate::CardLinkPaint::default(),
        );
        let frame = questions::elements::layout(
            &tree,
            Rect::new(0., 0., 400., row.height),
            koru_draw::el::FrameCx::root(),
        );
        speaker_x.push(frame.rect_of("Room speaker").unwrap().x);
    }
    assert_eq!(speaker_x[0], speaker_x[1]);
    assert!(speaker_x[0] < 20.);
    view.place_managed_navigation(None, 0.);
    view.conversation_hit_rect = Rect::new(0., 0., 400., 440.);
    let details = view.attention_card_semantics().unwrap().details;
    assert!(details.contains("Specialist 1 · The provider reported an error\nSpecialist 0 · Lead"));
    view.managed
        .as_mut()
        .unwrap()
        .snapshot
        .room
        .as_mut()
        .unwrap()
        .lead_bot = Some(other);
    view.rebuild_managed_navigation(400.);
    let rows = &view.navigation().rows;
    assert_eq!(rows[0].body, "Lead · The provider reported an error");
    assert!(!rows[1].body.contains("Lead"));
}

#[test]
fn room_failure_notices_map_closed_provider_reasons_to_localized_copy() {
    for (reason, expected_key) in [
        ("rate_limited", Words::BotsFailureRateLimited),
        ("quota_exceeded", Words::BotsFailureQuotaExceeded),
        ("provider_overloaded", Words::BotsFailureOverloaded),
        ("provider_timeout", Words::RunFailureTimedOut),
        ("model_unavailable", Words::AiFailureModelUnavailable),
        ("reasoning_rejected", Words::AiAgentReasoningRejected),
        ("missing_executable", Words::TerminalManagedInstallRequired),
        (
            "provider_version",
            Words::TerminalManagedProviderIncompatible,
        ),
        ("provider_handshake", Words::BotsRoutineFailureHandshake),
        ("authentication_required", Words::BotsEngineAuthRequired),
    ] {
        let (mut view, _, _) = surface();
        let state = view.managed.as_mut().unwrap();
        let host = state.snapshot.conversation.label.bot_id.as_uuid();
        let other = Uuid::new_v4();
        state.snapshot.room = Some(crate::managed_surface::tests::fixture_room(&[host, other]));
        let id = Uuid::new_v4();
        let mut note = managed::tests::message(1, id);
        note.kind = "setup_note".into();
        note.sender = other.to_string();
        note.content.body.clear();
        note.content.references = vec![serde_json::json!({
            "notice": "session_setup_failed",
            "turn": Uuid::new_v4(),
            "reason": reason
        })];
        state.ingest(note);
        view.rebuild_managed_navigation(400.);
        let row = view
            .navigation()
            .rows
            .iter()
            .find(|r| r.id == id)
            .expect("room failure row");
        assert_eq!(
            row.body,
            t(view.lang, expected_key),
            "unexpected room notice copy for {reason}"
        );
    }
}

#[test]
fn room_transcript_keeps_host_guest_and_permanently_removed_faces_distinct() {
    let (mut view, _, _) = surface();
    let state = view.managed.as_mut().unwrap();
    let host = state.snapshot.conversation.label.bot_id.as_uuid();
    let ids = [host, Uuid::new_v4(), Uuid::new_v4()];
    let mut room = crate::managed_surface::tests::fixture_room(&ids);
    room.participants[1].active = false; // archived, not deleted
    room.participants[2].active = false;
    room.participants[2].deleted = true;
    for (index, bot) in ids.iter().enumerate() {
        let mut message = managed::tests::message(index as u64 + 1, Uuid::new_v4());
        message.sender = bot.to_string();
        let mut old = room.participants[index].clone();
        old.deleted = false; // an older history page
        message.sender_info = Some(old);
        state.ingest(message);
    }
    state.snapshot.room = Some(room);
    view.rebuild_managed_navigation(248.);
    let rows = &view.navigation().rows;
    assert_eq!(rows.len(), 3);
    for (index, row) in rows.iter().enumerate() {
        assert!(row.height > 0. && row.action.is_none());
        assert_eq!(row.targets[0].avatar, Some(index as u8));
        assert_eq!(row.targets[0].bot.as_uuid(), ids[index]);
        assert_eq!(row.targets[0].name.contains("removed"), index == 2);
        assert!(row.targets[0].name.contains(&format!("Specialist {index}")));
    }
    view.place_managed_navigation(None, 0.);
    view.conversation_hit_rect = Rect::new(0., 0., 248., 440.);
    let accessible = view.attention_card_semantics().unwrap();
    assert!(
        accessible
            .details
            .contains("Specialist 2 · removed\nSaved reply")
    );
    assert!(accessible.controls.is_empty());
}

#[test]
fn typed_suggestions_require_a_visible_invitation_and_an_explicit_person_click() {
    let (mut view, jobs, _) = surface();
    let state = view.managed.as_mut().unwrap();
    let thread = state.thread();
    let host = state.snapshot.conversation.label.bot_id.as_uuid();
    let new = Uuid::new_v4();
    state.snapshot.room = Some(crate::managed_surface::tests::fixture_room(&[
        host,
        Uuid::new_v4(),
    ]));
    let mut note = managed::tests::message(1, Uuid::new_v4());
    note.sender = host.to_string();
    note.content
        .references
        .push(serde_json::json!({"kind":"suggest_participant","bot":new}));
    state.ingest(note.clone()); // arbitrary prose cannot offer membership
    view.set_mention_names(&HashMap::from([(new, "Comms".into())]));
    view.rebuild_managed_navigation(280.);
    assert!(view.navigation().room_actions.is_empty());
    note.id = Uuid::new_v4();
    note.sequence = 2;
    note.kind = "setup_note".into();
    note.content.body.clear();
    view.managed.as_mut().unwrap().ingest(note);
    view.rebuild_managed_navigation(280.);
    view.place_managed_navigation(None, 0.);
    view.conversation_hit_rect = Rect::new(0., 0., 280., 400.);
    let controls = view.attention_card_semantics().unwrap().controls;
    assert_eq!(controls.len(), 1);
    assert!(controls[0].name.contains("Add @Comms"));
    assert!(jobs.try_recv().is_err());
    let key = controls[0].key;
    assert!(view.attention_card_activate(key));
    assert!(!view.attention_card_activate(key));
    let Command::Engine {
        command:
            wire::Command::AddParticipant {
                id,
                thread: called,
                bot,
            },
        ..
    } = jobs.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!((called, bot.as_uuid()), (thread, new));
    view.managed_reply(
        thread,
        wire::Response::Changed {
            request: id,
            replayed: false,
        },
    );
    assert!(
        !view.attention_card_activate(key),
        "already accepted, refresh not here yet"
    );
    view.managed.as_mut().unwrap().snapshot.room =
        Some(crate::managed_surface::tests::fixture_room(&[host, new]));
    assert!(
        !view.attention_card_activate(key),
        "old rendered actions revalidate membership"
    );
    view.rebuild_managed_navigation(280.);
    assert!(view.navigation().room_actions.is_empty());
    assert!(jobs.try_recv().is_err());
}

#[test]
fn keyboard_can_open_a_lone_pause_even_after_back_to_thread() {
    let (mut view, jobs, _) = surface();
    let state = view.managed.as_mut().unwrap();
    let thread = state.thread();
    let host = state.snapshot.conversation.label.bot_id.as_uuid();
    let mut room = crate::managed_surface::tests::fixture_room(&[host, Uuid::new_v4()]);
    room.pause_target = Some(Uuid::new_v4());
    room.hop_count = 4;
    room.paused_reason = Some("hop_limit".into());
    state.snapshot.room = Some(room);
    state.snapshot.conversation.label.purpose = koru_ai_core::bots::BotChatPurpose::Additional;
    view.rebuild_managed_navigation(320.);
    view.place_managed_navigation(None, 0.);
    for _ in 0..2 {
        assert!(view.focus_managed_navigation(false));
        assert_eq!(
            view.managed_navigation_key(&Key::Named(NamedKey::Enter), ModifiersState::empty()),
            Some(true)
        );
        assert!(view.assignment_attention_open());
        assert!(
            matches!(jobs.try_recv().unwrap(),Command::RoutineReview{command:koru_ai_wire::bot_routines::Command::Reviews{thread:Some(id),..},..} if id==thread)
        );
        assert!(view.dismiss_assignment_attention());
    }
}

#[test]
fn published_artifact_evidence_is_neither_prose_nor_a_handoff() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let mut message = crate::managed::tests::message(1, Uuid::new_v4());
    let id = message.id;
    let attachment = Uuid::new_v4();
    message.kind = "setup_note".into();
    message.content.body.clear();
    message.content.attachments.push(serde_json::json!({
        "id": attachment, "file_name": "report.txt", "mime_type": "text/plain", "byte_count": 7
    }));
    message.content.references.push(serde_json::json!({
        "notice": "artifact_published", "turn": Uuid::new_v4(), "artifact": Uuid::new_v4(),
        "attachment": attachment, "file_name": "report.txt", "kind": "file"
    }));
    assert!(!crate::managed::is_visible_message(&message));
    assert!(super::handoff::card(&message.content.references[0], koru_i18n::Lang::En).is_none());
    view.managed.as_mut().unwrap().ingest(message);
    view.rebuild_managed_navigation(420.0);
    assert!(!view.navigation().rows.iter().any(|r| r.id == id));
}

/// **A Bot's own words carry no name in its own conversations**: the tab
/// says whose chat it is (2026-11-23, replacing the single-Bot-main-only
/// rule). A Bot that joined is still named on each of its messages.
#[test]
fn a_bots_own_words_are_never_named_in_its_conversations_but_a_guests_are() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let state = view.managed.as_mut().unwrap();
    let bot = state.snapshot.conversation.label.bot_id.as_uuid();
    state.snapshot.participants = vec![wire::Participant {
        bot,
        name: "Scout".into(),
        deleted: false,
    }];
    let mut message = crate::managed::tests::message(1, Uuid::new_v4());
    message.sender = bot.to_string();
    let id = message.id;
    state.ingest(message);
    view.rebuild_managed_navigation(420.0);
    assert!(!view.navigation().rows.iter().any(|r| r.id == id));
    view.managed
        .as_mut()
        .unwrap()
        .snapshot
        .conversation
        .label
        .purpose = koru_ai_core::bots::BotChatPurpose::Additional;
    view.rebuild_managed_navigation(420.0);
    assert!(
        !view.navigation().rows.iter().any(|r| r.id == id),
        "an additional conversation is the Bot's own too"
    );
    let guest = Uuid::new_v4();
    let state = view.managed.as_mut().unwrap();
    state.snapshot.conversation.label.purpose = koru_ai_core::bots::BotChatPurpose::Main;
    state.snapshot.participants.push(wire::Participant {
        bot: guest,
        name: "Guest".into(),
        deleted: false,
    });
    let mut said = crate::managed::tests::message(2, Uuid::new_v4());
    said.sender = guest.to_string();
    let guest_words = said.id;
    state.ingest(said);
    view.rebuild_managed_navigation(420.0);
    let rows = &view.navigation().rows;
    assert!(!rows.iter().any(|r| r.id == id), "still not the host's");
    assert!(
        rows.iter()
            .any(|r| r.id == guest_words && !r.targets.is_empty())
    );
}
use crate::managed_surface::tests::surface;

#[test]
fn compact_threads_reserve_their_painted_height_and_the_scroll_tail() {
    let (mut view, _, _) = surface();
    // A running turn must not add a Stop card or reserve space above the links.
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: ["Scout", "CFO"]
            .into_iter()
            .map(|name| wire::Card {
                bot_name: name.into(),
                ..side()
            })
            .collect(),
        ..Default::default()
    });
    for width in [180.0, 420.0, 1000.0] {
        view.rebuild_managed_navigation(width);
        let end = view.place_managed_navigation(None, 80.0);
        let rows = &view.managed.as_ref().unwrap().navigation.rows;
        assert_eq!(rows.len(), 2);
        for row in rows {
            let viewport = Rect::new(24.0, 60.0, width, 240.0);
            let at = row.rect(viewport, 0.0);
            let scrolled = row.rect(viewport, 48.0);
            assert_eq!(scrolled.y, at.y - 48.0);
            assert!(scrolled.contains(at.x + 1.0, at.y - 48.0 + 1.0));
            let tree = row.compact_tree(
                &mut view.engine,
                &view.bot_faces,
                width,
                &crate::CardLinkPaint::default(),
            );
            let frame = questions::elements::layout(
                &tree,
                Rect::new(0.0, row.top, width, row.height),
                koru_draw::el::FrameCx::root(),
            );
            let identity = frame.rect_of("Bot identity").unwrap();
            assert!(row.height >= identity.h && identity.h > 0.0);
            assert!(identity.y >= row.top);
            assert!(identity.y + identity.h <= row.top + row.height + 0.01);
        }
        assert!(rows[1].top >= rows[0].top + rows[0].height + CARD_GAP);
        assert_eq!(view.managed_navigation_extent(), end);
        assert!(view.conversation_content_extent() >= end);
    }
}

#[test]
fn side_threads_have_no_join_stop_or_composer_and_reject_sends() {
    let (mut view, commands, _) = surface();
    let thread = view.managed.as_ref().unwrap().thread();
    let state = view.managed.as_mut().unwrap();
    state.snapshot.joined = false;
    state.snapshot.origin = Some(wire::Origin {
        thread: ChatId::new(),
        bot: Uuid::new_v4(),
        name: "CFO".into(),
        title: "Main".into(),
        main: true,
    });
    view.composer.set_text("a draft that must remain unsent");
    assert!(view.observing_bot_thread());
    view.rebuild_managed_navigation(420.0);
    assert!(
        !view
            .navigation()
            .rows
            .iter()
            .any(|row| matches!(row.action, Some(Action::Join)))
    );
    assert_eq!(view.composer_rect().h, 0.0);
    assert!(!view.send_composer());
    assert!(!view.queue_command(Command::Engine {
        thread,
        command: wire::Command::Join {
            id: Uuid::new_v4(),
            thread
        }
    }));
    assert!(commands.try_recv().is_err());
    assert_eq!(view.composer.text(), "a draft that must remain unsent");
}

#[test]
fn native_thread_links_open_the_thread_and_do_not_turn_a_main_chat_read_only() {
    let (mut view, commands, _) = surface();
    let bot = koru_ai_core::bots::BotId::mint();
    let chat = ChatId::new();
    let delegated = MessageId::new();
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![wire::Card {
            bot: Some(bot),
            bot_name: "Scout".into(),
            thread: Some(chat),
            ..side()
        }],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    assert!(!view.observing_bot_thread());
    assert!(
        !view.offers_retry(delegated),
        "the exchange replaces retrying the ask"
    );
    assert!(view.navigation().rows[0].compact());
    assert!(view.focus_managed_navigation(false));
    assert_eq!(
        view.managed_navigation_key(&Key::Named(NamedKey::Enter), ModifiersState::empty()),
        Some(true)
    );
    assert_eq!(
        view.take_open_bot_conversation(),
        Some((bot, "Scout".into(), chat))
    );
    assert!(commands.try_recv().is_err());
    view.managed.as_mut().unwrap().snapshot.origin = Some(wire::Origin {
        thread: ChatId::new(),
        bot: bot.as_uuid(),
        name: "Scout".into(),
        title: "Main".into(),
        main: true,
    });
    assert!(view.observing_bot_thread());
    assert!(!view.composer_key(
        &Key::Character("x".into()),
        Some("x"),
        ModifiersState::empty()
    ));
}

#[test]
fn native_exchange_stays_with_its_sender_when_the_next_message_has_no_id() {
    let (mut view, _, _) = surface();
    view.managed.as_mut().unwrap().snapshot.turns.clear();
    let sender = MessageId::new();
    let mut ask = view.user_card("I will ask Scout.", Vec::new(), 420.0);
    ask.id = Some(sender);
    ask.role = ChatRole::Assistant;
    let pending = view.user_card("Another question", Vec::new(), 420.0);
    assert!(pending.id.is_none(), "an optimistic send has no durable ID");
    view.message_layouts = vec![ask, pending];
    let mut card = side();
    card.dispatches.push(wire::Dispatch {
        stalled: None,
        group: Uuid::new_v4(),
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: card.bot.unwrap(),
        name: "Scout".into(),
        state: "owed".into(),
        reply: None,
        preview: None,
    });
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card.clone()],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    // Unanswered is said as waiting (2026-11-23), not a bare *Messaged*.
    assert_eq!(
        view.navigation().rows[0].body,
        "Messaged · waiting for a reply"
    );
    assert!(view.navigation().rows[0].stalled.is_none());
    card.dispatches[0].state = "answered".into();
    card.dispatches[0].reply = Some(Uuid::new_v4());
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    view.position_conversation_items();
    let receipt = &view.navigation().rows[0];
    assert!(receipt.body.contains("1 of 1 replied"));
    assert!(receipt.top > view.message_layouts[0].top);
    assert!(receipt.top + receipt.height <= view.message_layouts[1].top);

    // A refreshed transcript may not have loaded the sender yet. Its old
    // receipt must not appear to describe the new turn at the tail.
    view.message_layouts.remove(0);
    view.rebuild_managed_navigation(420.0);
    assert!(view.navigation().rows.is_empty());
}

fn side() -> wire::Card {
    wire::Card {
        id: Uuid::new_v4(),
        sequence: 2,
        message: Uuid::new_v4(),
        kind: "thread".into(),
        title: "Synthetic side".into(),
        thread: Some(ChatId::new()),
        bot: Some(koru_ai_core::bots::BotId::mint()),
        bot_name: "Collaborator".into(),
        workspace: None,
        document: None,
        messages: 3,
        outputs: 1,
        state: "active".into(),
        dispatches: Vec::new(),
        routine: None,
    }
}

#[test]
fn exchanges_group_by_causal_turn_and_count_only_recorded_replies() {
    let (mut view, commands, _) = surface();
    let sender = MessageId::new();
    let mut source = view.user_card("Asking both bots", Vec::new(), 420.0);
    source.id = Some(sender);
    view.message_layouts = vec![source];
    let group = Uuid::new_v4();
    let mut first = side();
    first.dispatches.push(wire::Dispatch {
        stalled: None,
        group,
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: koru_ai_core::bots::BotId::mint(),
        name: "CFO".into(),
        state: "answered".into(),
        reply: Some(Uuid::new_v4()),
        preview: None,
    });
    let mut second = side();
    second.messages = 99; // Unrelated history must not count as replies.
    second.dispatches.push(wire::Dispatch {
        stalled: None,
        group,
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: koru_ai_core::bots::BotId::mint(),
        name: "Scout".into(),
        state: "owed".into(),
        reply: None,
        preview: None,
    });
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![first.clone(), second.clone()],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    let index = view
        .navigation()
        .rows
        .iter()
        .position(|r| r.id == group)
        .unwrap();
    let row = &view.navigation().rows[index];
    assert_eq!(row.targets.len(), 2);
    assert!(row.body.contains("1 of 2 replied"));
    assert!(row.height > 0.0);
    view.navigation_mut().cursor = index;
    view.navigation_mut().target_cursor = 1;
    assert!(view.activate_managed_navigation(index));
    // The Bot it talked to opens as itself, not their private conversation
    // (2026-11-23: that is the Bot menu's *Private conversations*).
    assert_eq!(
        view.take_open_bot(),
        Some((second.bot.unwrap(), second.bot_name.clone()))
    );
    assert_eq!(view.take_open_bot_conversation(), None);
    assert!(commands.try_recv().is_err(), "observing sends no command");

    first.dispatches[0].group = Uuid::new_v4();
    let rows = exchange::rows(&[first, second], &view.message_layouts, koru_i18n::Lang::En);
    assert_eq!(rows.len(), 2, "different turns never merge");
}

#[test]
fn returned_words_are_grouped_bounded_markdown_below_the_origin_work() {
    use koru_ai_core::bots::BotReplyPreview;
    let (mut view, _, _) = surface();
    let sender = MessageId::new();
    let answer = MessageId::new();
    let mut ask = view.user_card("", Vec::new(), 420.0);
    ask.id = Some(sender);
    ask.role = ChatRole::Assistant;
    ask.state = MessageState::Complete;
    ask.markdown = "I am asking Scout now.".into(); // folded into work
    view.message_layouts = vec![ask];
    view.work_layouts = vec![work_view::WorkLayout {
        message: sender,
        top: 0.0,
        live: false,
        bot: false,
        thinking: false,
        started_ms: 0,
        header: std::rc::Rc::new(view.engine.simple_layout("Worked for 1m", role::ui())),
        header_text: "Worked for 1m".into(),
        open: false,
        lines: vec![],
        height: work_view::HEADER_H,
    }];
    let mut card = side();
    card.dispatches.push(wire::Dispatch {
        stalled: None,
        group: Uuid::new_v4(),
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: card.bot.unwrap(),
        name: "Scout".into(),
        state: "answered".into(),
        reply: Some(answer.as_uuid()),
        preview: BotReplyPreview::new(
            answer,
            "**Actual answer**\n\nRead [source](https://example.com).",
        ),
    });
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card.clone()],
        ..Default::default()
    });
    for width in [180.0, 420.0] {
        view.rebuild_managed_navigation(width);
        view.position_conversation_items();
        assert_eq!(message_height(&view.message_layouts[0]), 0.0);
        let row = &view.managed.as_ref().unwrap().navigation.rows[0];
        assert!(
            row.top - work_view::HEADER_H <= 8.0,
            "no phantom answer/action slot"
        );
        assert_eq!(row.replies.len(), 1);
        assert_eq!(row.replies[0].preview.message, answer);
        assert_eq!(row.replies[0].blocks[0].text, "Actual answer");
        assert_eq!(row.replies[0].blocks[1].links[0].url, "https://example.com");
        let tree = row.compact_tree(
            &mut view.engine,
            &view.bot_faces,
            width,
            &crate::CardLinkPaint::default(),
        );
        let frame = questions::elements::layout(
            &tree,
            Rect::new(0.0, row.top, width, row.height),
            koru_draw::el::FrameCx::root(),
        );
        let reply = frame
            .nodes
            .iter()
            .position(|node| node.name == "Bot reply")
            .unwrap();
        assert!(
            frame
                .nodes
                .iter()
                .filter(|node| node.name == "Reply paragraph")
                .all(|node| node.parent == Some(reply)
                    && node.rect.x >= 0.0
                    && node.rect.x + node.rect.w <= width + 0.01)
        );
        assert!(
            frame.rect_of("Bot reply").unwrap().y > frame.rect_of("Centered targets").unwrap().y
        );
        let parent = view.conversation_turn_rect(0, Rect::new(0.0, 0.0, width, 800.0));
        assert_eq!(parent.y, 0.0);
        assert!(parent.h >= row.top + row.height);
    }
    // Exercise the real painter: work and exchange have the same measured
    // owner, and reply paragraphs remain nested under their reply column.
    view.viewport = Rect::new(0.0, 0.0, 500.0, 800.0);
    let area = view.conversation_rect();
    view.rebuild_managed_navigation(area.w);
    view.position_conversation_items();
    view.message_width = area.w;
    view.messages_dirty = false;
    let inspection =
        koru_draw::inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0.0, 0.0, 500.0, 800.0));
    view.draw_messages(&mut Scene::new(), Affine::IDENTITY);
    let snapshot = inspection.finish();
    let turn = snapshot
        .records
        .iter()
        .position(|node| node.name == "Conversation turn")
        .unwrap();
    for name in ["Turn work", "Bot message thread"] {
        let record = snapshot
            .records
            .iter()
            .find(|node| node.name == name)
            .unwrap();
        assert_eq!(record.parent, Some(turn));
        assert!(record.rect().y0 >= snapshot.records[turn].rect().y0);
        assert!(record.rect().y1 <= snapshot.records[turn].rect().y1 + 0.01);
    }
    // Legitimate usage survives, without empty body padding or action reserve.
    view.message_layouts[0].usage = Some(view.engine.simple_layout("1k tokens", role::hint()));
    assert_eq!(message_content_height(&view.message_layouts[0]), 0.0);
    assert_eq!(view.message_layouts[0].padding_x(), 0.0);
    assert_eq!(view.message_layouts[0].padding_y(), 0.0);
    assert_eq!(
        message_height(&view.message_layouts[0]),
        role::hint().metrics.line_height + USAGE_GAP
    );
    // Before completion, a payload cannot masquerade as a returned reply.
    card.dispatches[0].state = "owed".into();
    card.dispatches[0].reply = None;
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    assert!(view.navigation().rows[0].replies.is_empty());
    assert_eq!(
        view.navigation().rows[0].body,
        "Messaged · waiting for a reply"
    );
}

#[test]
fn native_preview_must_match_the_recorded_reply_and_is_not_invented() {
    let (mut view, _, _) = surface();
    let sender = MessageId::new();
    let mut source = view.user_card("Asking Scout", Vec::new(), 420.0);
    source.id = Some(sender);
    view.message_layouts = vec![source];
    let mut card = side();
    let answer = Uuid::new_v4();
    card.dispatches.push(wire::Dispatch {
        stalled: None,
        group: Uuid::new_v4(),
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: koru_ai_core::bots::BotId::mint(),
        name: "Scout".into(),
        state: "answered".into(),
        reply: Some(answer),
        preview: koru_ai_core::bots::BotReplyPreview::new(MessageId::new(), "Wrong answer"),
    });
    let rows = exchange::rows(&[card.clone()], &view.message_layouts, view.lang);
    assert!(rows[0].replies.is_empty());
    card.dispatches[0].preview.as_mut().unwrap().message = MessageId::from_uuid(answer);
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    let row = view
        .navigation()
        .rows
        .iter()
        .find(|row| !row.replies.is_empty())
        .unwrap();
    assert_eq!(row.replies.len(), 1);
    assert_eq!(row.replies[0].preview.message.as_uuid(), answer);
    let next = view.user_card("A later optimistic send", Vec::new(), 420.0);
    assert!(next.id.is_none());
    view.message_layouts.push(next);
    view.position_conversation_items();
    let row = view
        .navigation()
        .rows
        .iter()
        .find(|row| !row.replies.is_empty())
        .unwrap();
    assert_eq!(row.after, Some(sender));
    assert!(row.top + row.height <= view.message_layouts[1].top);
    view.message_layouts.remove(0);
    view.rebuild_managed_navigation(420.0);
    assert!(
        !view
            .navigation()
            .rows
            .iter()
            .any(|row| !row.replies.is_empty()),
        "an unloaded native origin never moves its reply below a different turn"
    );
}

#[test]
fn host_navigation_opens_the_target_starter_without_joining_or_losing_draft() {
    let (mut surface, commands, _) = surface();
    let card = side();
    surface.composer.set_text("unfinished draft");
    surface.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card.clone()],
        ..Default::default()
    });
    surface.rebuild_managed_navigation(420.0);
    let index = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .position(|r| r.id == card.id)
        .unwrap();
    assert!(surface.activate_managed_navigation(index));
    assert_eq!(
        surface.take_open_bot_conversation(),
        Some((card.bot.unwrap(), card.bot_name, card.thread.unwrap()))
    );
    assert!(surface.take_open_bot_conversation().is_none());
    assert_eq!(surface.composer.text(), "unfinished draft");
    assert!(commands.try_recv().is_err(), "opening never sends or joins");
}

#[test]
fn join_is_explicit_and_running_turns_add_no_stop_cards() {
    let (mut surface, commands, _) = surface();
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.joined = false;
    let mut second = state.snapshot.turns[0].clone();
    second.id = Uuid::new_v4();
    second.bot = Uuid::new_v4();
    second.session = Some(Uuid::new_v4());
    second.worker = Some(Uuid::new_v4());
    second.reply_message = Some(Uuid::new_v4());
    state.snapshot.turns.push(second.clone());
    surface.rebuild_managed_navigation(400.0);
    let join = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .position(|r| matches!(r.action, Some(Action::Join)))
        .unwrap();
    surface.activate_managed_navigation(join);
    let Command::Engine {
        thread,
        command: wire::Command::Join { id, .. },
    } = commands.try_recv().unwrap()
    else {
        panic!("Join command");
    };
    assert!(
        !surface.managed.as_ref().unwrap().snapshot.joined,
        "wait for read-back"
    );
    surface.managed_reply(
        thread,
        wire::Response::Changed {
            request: id,
            replayed: false,
        },
    );
    assert_eq!(surface.navigation().rows.len(), 1, "only Join is shown");
    assert!(surface.activate_send_button());
    let Command::Engine {
        command: wire::Command::Stop { turn, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("Stop command");
    };
    let primary = surface.managed.as_ref().unwrap().primary_turn().unwrap();
    assert_eq!(turn.id, primary.id);
    assert_eq!(turn.worker, primary.worker);
    assert_eq!(turn.session, primary.session);
    assert_ne!(turn.id, second.id, "the composer stops its own Bot");
}

#[test]
fn outputs_open_native_document_and_partial_pages_keep_the_complete_view() {
    let (mut surface, commands, _) = surface();
    let mut card = side();
    let document = DocumentId::new();
    card.kind = "output".into();
    card.thread = None;
    card.bot = None;
    card.document = Some(document);
    let state = &mut surface.managed.as_mut().unwrap().navigation;
    state.ingest(Page {
        items: vec![card.clone()],
        ..Default::default()
    });
    assert!(!state.ingest(Page {
        items: vec![],
        next: Some(Uuid::new_v4()),
        after: None,
        ..Default::default()
    }));
    assert_eq!(state.items.len(), 1);
    surface.rebuild_managed_navigation(420.0);
    let index = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .position(|r| r.id == card.id)
        .unwrap();
    surface.activate_managed_navigation(index);
    assert!(
        matches!(surface.take_open_document_request(),Some(koru_link::KoruLink::Document{document:id,..}) if id==document.as_uuid())
    );
    assert!(commands.try_recv().is_err());
}

/// **A page saved several times between two messages is one card**
/// (2026-11-25: "Scout keeps storing these artifacts"). Another page, or
/// the same page after the next message, keeps its own.
#[test]
fn a_page_saved_several_times_between_two_messages_is_one_card() {
    let (mut surface, _, _) = surface();
    let notes = DocumentId::new();
    let output = |document: DocumentId, sequence: u64| {
        let mut card = side();
        card.kind = "output".into();
        card.thread = None;
        card.bot = None;
        card.document = Some(document);
        card.sequence = sequence;
        card
    };
    let cards = vec![
        output(notes, 2),
        output(notes, 3),
        output(notes, 4),
        output(DocumentId::new(), 5),
    ];
    let state = &mut surface.managed.as_mut().unwrap().navigation;
    state.ingest(Page {
        items: cards.clone(),
        ..Default::default()
    });
    surface.rebuild_managed_navigation(420.0);
    let rows = &surface.managed.as_ref().unwrap().navigation.rows;
    let shown = |card: &wire::Card| rows.iter().any(|row| row.id == card.id);
    assert!(shown(&cards[0]));
    assert!(!shown(&cards[1]) && !shown(&cards[2]));
    assert!(shown(&cards[3]), "another page keeps its card");
}

#[test]
fn disappearing_join_returns_focus_to_composer_and_reposition_is_stable() {
    let (mut surface, _, _) = surface();
    surface.managed.as_mut().unwrap().snapshot.joined = false;
    surface.rebuild_managed_navigation(360.0);
    let end = surface.position_conversation_items();
    let again = surface.position_conversation_items();
    assert_eq!(end, again);
    assert!(surface.focus_managed_navigation(true));
    surface.managed.as_mut().unwrap().snapshot.joined = true;
    surface.rebuild_managed_navigation(360.0);
    assert!(surface.focus == Focus::Composer);
}

#[test]
fn bot_branch_is_refused_before_either_carrier_or_navigation_is_created() {
    let (mut surface, commands, _) = surface();
    let thread = surface.managed.as_ref().unwrap().thread();
    let reply = MessageId::new();
    let request = BranchChatRequest {
        branch_chat_id: ChatId::new(),
        through_message_id: reply,
        title: "branch".into(),
    };
    assert!(!surface.perform_response_action(ResponseAction::Branch(reply)));
    assert!(!surface.queue_command(Command::Branch(thread, request.clone())));
    assert!(
        surface
            .managed_command(Command::Branch(thread, request))
            .is_none()
    );
    assert!(!surface.queue_command(Command::Engine {
        thread,
        command: wire::Command::Branch {
            id: uuid::Uuid::new_v4(),
            thread,
            branch: ChatId::new(),
            through: reply.as_uuid(),
            title: "branch".into(),
        },
    }));
    assert!(commands.try_recv().is_err());
    assert!(
        surface
            .managed
            .as_ref()
            .unwrap()
            .navigation
            .pending
            .is_none()
    );
}

#[test]
fn unsent_branch_does_not_leave_navigation_disabled() {
    let (mut surface, _, _) = surface();
    let thread = surface.managed.as_ref().unwrap().thread();
    surface.reader = None;
    assert!(!surface.queue_command(Command::Branch(
        thread,
        BranchChatRequest {
            branch_chat_id: ChatId::new(),
            through_message_id: MessageId::new(),
            title: "Synthetic".into()
        }
    )));
    assert!(
        surface
            .managed
            .as_ref()
            .unwrap()
            .navigation
            .pending
            .is_none()
    );
}

#[test]
fn eight_languages_have_nonempty_navigation_and_limit_words() {
    assert_eq!(
        t(koru_i18n::Lang::En, Words::BotsEngineJoin),
        "Join conversation"
    );
    assert_eq!(
        t(koru_i18n::Lang::En, Words::BotsEnginePageNumber),
        "Page {}"
    );
    assert_eq!(
        t(koru_i18n::Lang::En, Words::BotsEngineBranchTitle),
        "{} — branch"
    );
    for lang in koru_i18n::Lang::ALL {
        for word in [
            Words::BotsEngineReadAlong,
            Words::BotsEngineJoin,
            Words::BotsEngineOrigin,
            Words::BotsEngineThreadSummary,
            Words::BotsEngineChainLimit,
        ] {
            assert!(!t(lang, word).trim().is_empty());
        }
        let (mut surface, _, _) = surface();
        surface.lang = lang;
        surface.managed.as_mut().unwrap().snapshot.joined = false;
        surface.managed.as_mut().unwrap().navigation = State::new(Page {
            items: vec![side()],
            ..Default::default()
        });
        surface.rebuild_managed_navigation(320.0);
        assert!(
            surface
                .managed
                .as_ref()
                .unwrap()
                .navigation
                .rows
                .iter()
                .all(|r| r.height.is_finite() && r.height > 0.0)
        );
    }
}

#[test]
fn origin_navigation_uses_the_origin_starter_not_the_asking_participant() {
    let (mut surface, _, _) = surface();
    let origin = ChatId::new();
    let bot = Uuid::new_v4();
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.origin = Some(wire::Origin {
        thread: origin,
        bot,
        name: "Origin owner".into(),
        title: "Origin conversation".into(),
        main: false,
    });
    surface.rebuild_managed_navigation(400.0);
    let index = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .position(|r| r.id == origin.as_uuid())
        .unwrap();
    assert!(
        surface.managed.as_ref().unwrap().navigation.rows[index]
            .body
            .contains("Origin conversation")
    );
    surface.activate_managed_navigation(index);
    let request = surface.take_open_bot_conversation().unwrap();
    assert_eq!(request.0.as_uuid(), bot);
    assert_eq!(request.2, origin);
}

/// **A Bot that could not start answering is said, with Retry** (Steven,
/// 2026-11-23: "if it times out, we can retry"). The row names the failure
/// in place of *waiting*, and its Retry is the engine's own Retry for that
/// turn, in the two Bots' conversation.
#[test]
fn a_recipient_that_could_not_start_offers_retry() {
    let (mut view, commands, _) = surface();
    view.managed.as_mut().unwrap().snapshot.turns.clear();
    let sender = MessageId::new();
    let mut ask = view.user_card("I will ask Claude.", Vec::new(), 420.0);
    ask.id = Some(sender);
    view.message_layouts = vec![ask];
    let mut card = side();
    let turn = Uuid::new_v4();
    card.dispatches.push(wire::Dispatch {
        stalled: Some(turn),
        group: Uuid::new_v4(),
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: card.bot.unwrap(),
        name: "Claude".into(),
        state: "delivered".into(),
        reply: None,
        preview: None,
    });
    let chat = card.thread.unwrap();
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card],
        ..Default::default()
    });
    view.rebuild_managed_navigation(420.0);
    let row = &view.navigation().rows[0];
    assert_eq!(row.body, "Messaged · couldn't start");
    let stalled = row.stalled.clone().expect("a Retry");
    assert_eq!(
        (stalled.chat, stalled.turn, stalled.words.as_str()),
        (chat, turn, "Retry")
    );
    assert!(view.retry_stalled(stalled));
    let sent = commands.try_recv().expect("the Retry went");
    assert!(
        matches!(
            &sent,
            Command::Engine {
                thread,
                command: wire::Command::Retry { turn: retried, fresh: false, thread: inner, .. },
            } if *thread == chat && *inner == chat && *retried == turn
        ),
        "the engine's Retry for that turn"
    );
}

/// A Bot's output card naming `document`, at `sequence`.
fn output_card(document: DocumentId, sequence: u64) -> wire::Card {
    let mut card = side();
    card.kind = "output".into();
    card.thread = None;
    card.bot = None;
    card.workspace = Some(koru_ai_core::WorkspaceId::new());
    card.document = Some(document);
    card.sequence = sequence;
    card
}

/// **A document a Bot made is a tile** (2026-12-01): it names the page and
/// its kind, asks the host once for its preview, and opens the page.
#[test]
fn a_document_a_bot_made_is_a_tile_that_asks_once_for_its_preview() {
    let (mut surface, _, _) = surface();
    let document = DocumentId::new();
    let card = output_card(document, 3);
    let state = &mut surface.managed.as_mut().unwrap().navigation;
    state.ingest(Page {
        items: vec![card.clone()],
        ..Default::default()
    });
    surface.rebuild_managed_navigation(420.0);
    let row = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .find(|r| r.id == card.id)
        .unwrap();
    let tile = row.tile.as_ref().expect("a tile");
    assert_eq!(tile.kind, "Doc");
    assert!(!tile.two_up, "one to a line in a narrow chat");
    assert_eq!(row.height, super::tile::height());
    assert_eq!(
        surface.take_document_preview_requests(),
        vec![crate::DocumentPreviewRequest {
            workspace: card.workspace,
            document,
            revision: 3,
        }]
    );
    surface.rebuild_managed_navigation(420.0);
    assert!(
        surface.take_document_preview_requests().is_empty(),
        "asked once"
    );
    let index = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .position(|r| r.id == card.id)
        .unwrap();
    surface.activate_managed_navigation(index);
    assert!(matches!(
        surface.take_open_document_request(),
        Some(koru_link::KoruLink::Document { document: id, .. }) if id == document.as_uuid()
    ));
}

/// **Two tiles share a line where the chat is wide** and stack where it
/// is not.
#[test]
fn two_tiles_share_a_line_in_a_wide_chat_and_stack_in_a_narrow_one() {
    let (mut surface, _, _) = surface();
    let cards = vec![
        output_card(DocumentId::new(), 2),
        output_card(DocumentId::new(), 3),
        output_card(DocumentId::new(), 4),
    ];
    surface.managed.as_mut().unwrap().navigation.ingest(Page {
        items: cards.clone(),
        ..Default::default()
    });
    let places = |surface: &mut ChatSurface, width: f32| {
        surface.rebuild_managed_navigation(width);
        surface.position_conversation_items();
        let rows = &surface.managed.as_ref().unwrap().navigation.rows;
        cards
            .iter()
            .map(|card| {
                let row = rows.iter().find(|r| r.id == card.id).unwrap();
                (row.top, row.tile.as_ref().unwrap().col)
            })
            .collect::<Vec<_>>()
    };
    let wide = places(&mut surface, 720.0);
    assert_eq!((wide[0].1, wide[1].1, wide[2].1), (0, 1, 0));
    assert_eq!(wide[0].0, wide[1].0, "the second sits beside the first");
    assert!(wide[2].0 > wide[0].0, "the third starts the next line");
    let narrow = places(&mut surface, 420.0);
    assert!(narrow.iter().all(|(_, col)| *col == 0));
    assert!(narrow[0].0 < narrow[1].0 && narrow[1].0 < narrow[2].0);
}

/// **The host's preview reaches the tile; an older one never replaces a
/// newer one, and a later save asks again.**
#[test]
fn a_preview_fills_its_tile_and_a_later_save_asks_again() {
    let (mut surface, _, _) = surface();
    let document = DocumentId::new();
    surface.managed.as_mut().unwrap().navigation.ingest(Page {
        items: vec![output_card(document, 3)],
        ..Default::default()
    });
    surface.rebuild_managed_navigation(420.0);
    surface.take_document_preview_requests();
    let drawn = |width: f32| crate::DocumentPreview {
        scene: std::sync::Arc::new(vello::Scene::new()),
        page_width: width,
    };
    let tile_width = |surface: &ChatSurface| {
        surface.managed.as_ref().unwrap().navigation.rows[0]
            .tile
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .map(|preview| preview.page_width)
    };
    assert!(surface.set_document_preview(document, 3, Some(drawn(700.0))));
    assert_eq!(tile_width(&surface), Some(700.0));
    assert!(
        !surface.set_document_preview(document, 2, Some(drawn(500.0))),
        "older"
    );
    assert_eq!(tile_width(&surface), Some(700.0));
    surface.managed.as_mut().unwrap().navigation.ingest(Page {
        items: vec![output_card(document, 3), output_card(document, 9)],
        ..Default::default()
    });
    surface.rebuild_managed_navigation(420.0);
    let asked = surface.take_document_preview_requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].revision, 9, "the newer save is asked for");
    assert_eq!(
        tile_width(&surface),
        Some(700.0),
        "the old drawing shows meanwhile"
    );
}

/// A long title is cut to two lines, with `…` where it was cut.
#[test]
fn a_tiles_title_is_cut_to_two_lines() {
    let mut engine = koru_draw::text::TextEngine::new();
    let short = "Weekly plan";
    assert_eq!(super::tile::title_within(&mut engine, short, 200.0), short);
    let long = "Video in Koru: play video files and embed videos in documents, with captions, chapters and a picture-in-picture player";
    let cut = super::tile::title_within(&mut engine, long, 200.0);
    assert!(cut.ends_with('\u{2026}') && cut.len() < long.len());
    let lines = engine
        .simple_layout_wrapped(&cut, koru_draw::theme::role::section_heading(), 200.0)
        .lines()
        .count();
    assert!(lines <= 2);
}

/// **A handoff is a card** (2026-12-01: "Show the icons for the models
/// before the model mention … Show the document as an artifact the user
/// can click"): each agent's mark beside its name, the file as a tile that
/// opens it — and no line of text besides.
#[test]
fn a_handoff_is_a_card_with_both_agents_and_its_file() {
    let path = if cfg!(windows) {
        r"D:\build\weware\.koru\handoffs\2026-12-01-151734-gemini-to-gpt.md"
    } else {
        "/build/weware/.koru/handoffs/2026-12-01-151734-gemini-to-gpt.md"
    };
    let reference = serde_json::json!({
        "notice": "agent_switched",
        "from": "Antigravity · Gemini 4 Neon (High)",
        "to": "Codex · GPT-6.2-Astra",
        "from_provider": "antigravity",
        "to_provider": "codex",
        "note": false,
        "path": path,
    });
    let card = super::handoff::card(&reference, koru_i18n::Lang::En).unwrap();
    assert_eq!(card.heading, "Handed over");
    assert_eq!(
        card.from_provider.as_ref().map(|p| p.as_str()),
        Some("agent-antigravity")
    );
    assert_eq!(
        card.to_provider.as_ref().map(|p| p.as_str()),
        Some("agent-codex")
    );
    let file = card.file.as_ref().unwrap();
    assert_eq!(file.name, "2026-12-01-151734-gemini-to-gpt.md");
    assert_eq!(file.holds, "The conversation so far");
    assert_eq!(file.path, path);
    assert!(
        super::handoff::card(
            &serde_json::json!({"notice": "folder_moved"}),
            koru_i18n::Lang::En
        )
        .is_none()
    );

    // In the chat: a card that opens the file, and no notice line.
    let (mut surface, _, _) = surface();
    let mut message = crate::managed::tests::message(7, Uuid::new_v4());
    message.kind = "setup_note".into();
    message.content.body.clear();
    message.content.references = vec![reference];
    let id = message.id;
    surface.managed.as_mut().unwrap().ingest(message);
    surface.rebuild_managed_navigation(420.0);
    let row = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .find(|r| r.id == id)
        .expect("the card");
    assert!(matches!(&row.action, Some(super::Action::File(file)) if file == path));
    assert!(row.targets.is_empty(), "the card opens the file, not a Bot");
    let card = row.handoff.as_ref().unwrap();
    assert!(card.wrap, "two lines in a narrow chat");
    assert_eq!(row.height, super::handoff::height(card));
    surface.notice_layouts.clear();
    surface.rebuild_managed_notices(420.0);
    assert!(surface.notice_layouts.is_empty(), "no line of text besides");
}

#[test]
fn cards_skip_hidden_approval_and_stopped_messages_and_move_above_new_messages() {
    let (mut surface, _, _) = surface();
    let bot = surface
        .managed
        .as_ref()
        .unwrap()
        .snapshot
        .conversation
        .label
        .bot_id
        .as_uuid();
    let doc = DocumentId::new();
    let mut thread_card = side();
    thread_card.sequence = 2;
    let output = output_card(doc, 2);
    let mut later_card = side();
    later_card.sequence = 6;

    // Hidden approval answer at seq 3 (`body == ""`, `references` has `answer`)
    // and hidden `turn_stopped` marker at seq 4, followed by a visible user
    // message at seq 5.
    let mut approval = crate::managed::tests::message(3, Uuid::new_v4());
    approval.sender = "person:owner".into();
    approval.content.body.clear();
    approval.content.references = vec![serde_json::json!({
        "question": Uuid::new_v4(),
        "answer": {"kind": "approval", "decision": "approve"}
    })];
    let mut stopped = crate::managed::tests::message(4, Uuid::new_v4());
    stopped.sender = bot.to_string();
    stopped.content.body.clear();
    stopped.content.references = vec![serde_json::json!({
        "notice": "turn_stopped",
        "turn": Uuid::new_v4()
    })];
    let mut user_msg = crate::managed::tests::message(5, Uuid::new_v4());
    user_msg.sender = "person:owner".into();
    user_msg.content.body = "Do you see outrank as an option for mcp services?".into();
    let user_msg_id = MessageId::from_uuid(user_msg.id);

    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.ingest(approval);
        state.ingest(stopped);
        state.ingest(user_msg);
        state.navigation.ingest(Page {
            items: vec![thread_card.clone(), output.clone(), later_card.clone()],
            ..Default::default()
        });
    }
    let transcript = surface.managed.as_ref().unwrap().transcript();
    surface.transcript = Some(transcript);
    surface.rebuild_messages(420.0);

    let msg_top = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(user_msg_id))
        .expect("visible user message layout")
        .top;
    let rows = &surface.managed.as_ref().unwrap().navigation.rows;
    let thread_row = rows.iter().find(|r| r.id == thread_card.id).unwrap();
    let output_row = rows.iter().find(|r| r.id == output.id).unwrap();
    let later_row = rows.iter().find(|r| r.id == later_card.id).unwrap();

    // Cards at seq 2 must skip hidden seq 3 and seq 4, anchor before visible
    // seq 5, and sit ABOVE it — never stuck at the bottom!
    assert_eq!(thread_row.before, Some(user_msg_id));
    assert_eq!(output_row.before, Some(user_msg_id));
    assert!(
        thread_row.top < msg_top && output_row.top < msg_top,
        "cards before hidden messages must sit above seq 5 ({msg_top}), got thread={} output={}",
        thread_row.top,
        output_row.top
    );
    // Card at seq 6 happened after seq 5, so it sits below seq 5 for now.
    assert_eq!(later_row.before, None);
    assert!(later_row.top > msg_top);

    // Once a newer visible message arrives at seq 7, the seq 6 card moves UP above it.
    let mut newer_msg = crate::managed::tests::message(7, Uuid::new_v4());
    newer_msg.sender = "person:owner".into();
    newer_msg.content.body = "Follow-up".into();
    let newer_id = MessageId::from_uuid(newer_msg.id);
    surface.managed.as_mut().unwrap().ingest(newer_msg);
    let transcript = surface.managed.as_ref().unwrap().transcript();
    surface.transcript = Some(transcript);
    surface.rebuild_messages(420.0);

    let newer_top = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(newer_id))
        .unwrap()
        .top;
    let later_row = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .find(|r| r.id == later_card.id)
        .unwrap();
    assert_eq!(later_row.before, Some(newer_id));
    assert!(
        later_row.top < newer_top,
        "seq 6 card must move above newer seq 7 message"
    );
}

#[test]
fn cards_older_than_loaded_history_wait_until_their_history_is_loaded() {
    let (mut surface, _, _) = surface();
    let mut old_card = side();
    old_card.sequence = 78;
    let early_output = output_card(DocumentId::new(), 0);
    let mut recent_card = side();
    recent_card.sequence = 320;

    let mut hidden_first = crate::managed::tests::message(313, Uuid::new_v4());
    hidden_first.sender = "person:owner".into();
    hidden_first.content.body.clear();
    hidden_first.content.references = vec![serde_json::json!({
        "question": Uuid::new_v4(),
        "answer": {"kind": "approval", "decision": "approve"}
    })];
    let mut visible_recent = crate::managed::tests::message(325, Uuid::new_v4());
    visible_recent.sender = "person:owner".into();
    visible_recent.content.body = "Recent question".into();
    let visible_recent_id = MessageId::from_uuid(visible_recent.id);

    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.before = Some(313);
        state.ingest(hidden_first);
        state.ingest(visible_recent);
        state.navigation.ingest(Page {
            items: vec![old_card.clone(), early_output.clone(), recent_card.clone()],
            ..Default::default()
        });
    }
    let transcript = surface.managed.as_ref().unwrap().transcript();
    surface.transcript = Some(transcript);
    surface.rebuild_messages(420.0);

    let rows = &surface.managed.as_ref().unwrap().navigation.rows;
    assert!(
        !rows.iter().any(|r| r.id == old_card.id),
        "unloaded seq 78 card must not appear while before=Some(313)"
    );
    assert!(
        !rows.iter().any(|r| r.id == early_output.id),
        "unloaded seq 0 output must not appear while before=Some(313)"
    );
    let recent_row = rows.iter().find(|r| r.id == recent_card.id).unwrap();
    assert_eq!(recent_row.before, Some(visible_recent_id));

    // Once older history is loaded (`before = None`), old cards appear in place.
    let mut old_msg = crate::managed::tests::message(79, Uuid::new_v4());
    old_msg.sender = "person:owner".into();
    old_msg.content.body = "Old question".into();
    let old_msg_id = MessageId::from_uuid(old_msg.id);
    {
        let state = surface.managed.as_mut().unwrap();
        state.before = None;
        state.ingest(old_msg);
    }
    let transcript = surface.managed.as_ref().unwrap().transcript();
    surface.transcript = Some(transcript);
    surface.rebuild_messages(420.0);

    let rows = &surface.managed.as_ref().unwrap().navigation.rows;
    assert_eq!(
        rows.iter().find(|r| r.id == old_card.id).unwrap().before,
        Some(old_msg_id)
    );
    assert_eq!(
        rows.iter()
            .find(|r| r.id == early_output.id)
            .unwrap()
            .before,
        Some(old_msg_id)
    );
}

#[test]
fn document_artifact_stays_at_creation_point_never_duplicated_or_stuck_at_bottom() {
    let (mut surface, _, _) = surface();
    let bot = surface
        .managed
        .as_ref()
        .unwrap()
        .snapshot
        .conversation
        .label
        .bot_id
        .as_uuid();
    let doc = DocumentId::new();

    // Turn 1: user asks, Bot replies and creates `doc`.
    let mut u1 = crate::managed::tests::message(1, Uuid::new_v4());
    u1.sender = "person:owner".into();
    u1.content.body = "Create the FAQ".into();
    let mut b1 = crate::managed::tests::message(2, Uuid::new_v4());
    b1.sender = bot.to_string();
    b1.content.body = "Created the FAQ.".into();
    let b1_id = MessageId::from_uuid(b1.id);

    // Turn 2: user sends a follow-up, Bot edits the SAME `doc` at seq 4.
    let mut u2 = crate::managed::tests::message(3, Uuid::new_v4());
    u2.sender = "person:owner".into();
    u2.content.body = "Update the FAQ".into();
    let u2_id = MessageId::from_uuid(u2.id);
    let mut b2 = crate::managed::tests::message(4, Uuid::new_v4());
    b2.sender = bot.to_string();
    b2.content.body = "Updated the FAQ.".into();

    let mut created = output_card(doc, 2);
    created.message = b1.id;
    let mut edited = output_card(doc, 4);
    edited.message = b2.id;

    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.ingest(u1);
        state.ingest(b1);
        state.ingest(u2);
        state.ingest(b2);
        // Deliberately pass the newer edit first (matching SQLite `ORDER BY id`).
        state.navigation.ingest(Page {
            items: vec![edited.clone(), created.clone()],
            ..Default::default()
        });
    }
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    surface.rebuild_messages(420.0);

    let rows: Vec<_> = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .filter(|r| r.tile.as_ref().is_some_and(|t| t.document == doc))
        .collect();
    assert_eq!(rows.len(), 1, "document shows once in the chat timeline");
    let tile_row = rows[0];
    assert_eq!(tile_row.id, created.id, "kept at the creation card");
    assert_eq!(tile_row.after, Some(b1_id), "anchored to creating reply");
    assert_eq!(
        tile_row.tile.as_ref().unwrap().revision,
        4,
        "preview revision still reflects the latest edit"
    );
    let b1_top = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(b1_id))
        .unwrap()
        .top;
    let u2_top = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(u2_id))
        .unwrap()
        .top;
    assert!(
        tile_row.top > b1_top && tile_row.top < u2_top,
        "artifact sits between creating reply ({b1_top}) and follow-up ({u2_top}), got {}",
        tile_row.top
    );
}

#[test]
fn mid_turn_document_sits_above_live_work_indicator() {
    let (mut surface, _, _) = surface();
    let doc = DocumentId::new();

    let mut u1 = crate::managed::tests::message(10, Uuid::new_v4());
    u1.sender = "person:owner".into();
    u1.content.body = "Create five docs".into();
    let live_reply = MessageId::new();

    let mut created = output_card(doc, 11);
    created.message = Uuid::new_v4(); // setup_note, not a visible message

    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.ingest(u1);
        state.navigation.ingest(Page {
            items: vec![created.clone()],
            ..Default::default()
        });
    }
    let mut transcript = surface.managed.as_ref().unwrap().transcript();
    transcript.messages.push(koru_ai_core::Message {
        id: live_reply,
        chat_id: transcript.chat.id,
        ordinal: 1,
        role: ChatRole::Assistant,
        state: MessageState::Pending,
        markdown: "The FAQ saved, creating the rest.".into(),
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: koru_ai_core::Timestamp::from_millis(11),
        completed_at: None,
    });
    surface.transcript = Some(transcript);
    surface.rebuild_messages(420.0);

    let tile_row = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .find(|r| r.id == created.id)
        .expect("mid-turn output tile");
    assert_eq!(tile_row.after, Some(live_reply));
    let work = surface
        .work_layouts
        .iter()
        .find(|w| w.message == live_reply)
        .expect("live work status");
    assert!(
        tile_row.top < work.top,
        "created artifact ({}) sits above live status ({})",
        tile_row.top,
        work.top
    );
}

#[test]
fn bot_reply_linking_a_document_renders_a_preview_tile_and_clickable_title_link() {
    let (mut surface, _, _) = surface();
    let doc = DocumentId::new();
    let expected_workspace = surface.owned_destination();
    surface
        .document_titles
        .insert(doc, "Launch-Day Briefing".into());

    let reply_id = Uuid::new_v4();
    let mut reply = crate::managed::tests::message(10, reply_id);
    reply.content.body =
        format!("Your briefing is ready: [[koru://doc/{doc}]]\n\nIt fits on one page.");
    let reply2_id = Uuid::new_v4();
    let mut reply2 = crate::managed::tests::message(12, reply2_id);
    reply2.content.body = format!("[[koru://doc/{doc}]]");

    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.ingest(reply);
    }
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    surface.rebuild_messages(420.0);

    // 1. Inline raw token became a clickable titled link.
    let layout = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(MessageId::from_uuid(reply_id)))
        .expect("bot reply layout");
    let first_block = layout.blocks.first().expect("first block");
    assert!(
        !first_block.text.contains("[[koru://doc/"),
        "raw token must not remain visible: {:?}",
        first_block.text
    );
    assert!(
        first_block.text.contains("Launch-Day Briefing"),
        "expected resolved title in block text: {:?}",
        first_block.text
    );
    assert_eq!(first_block.links.len(), 1);
    assert_eq!(first_block.links[0].url, format!("koru://doc/{doc}"));

    // 2. Preview tile is anchored under the message and requests a preview.
    let tiles: Vec<_> = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .filter(|r| r.tile.as_ref().is_some_and(|t| t.document == doc))
        .collect();
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].after, Some(MessageId::from_uuid(reply_id)));
    let tile = tiles[0].tile.as_ref().unwrap();
    assert_eq!(tile.title, "Launch-Day Briefing");
    assert_eq!(tile.revision, 10);
    assert_eq!(
        surface.take_document_preview_requests(),
        vec![crate::DocumentPreviewRequest {
            workspace: expected_workspace,
            document: doc,
            revision: 10,
        }]
    );

    // 3. Clicking the tile opens the document.
    let index = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .position(|r| r.tile.as_ref().is_some_and(|t| t.document == doc))
        .unwrap();
    surface.activate_managed_navigation(index);
    assert!(matches!(
        surface.take_open_document_request(),
        Some(koru_link::KoruLink::Document { document: id, .. }) if id == doc.as_uuid()
    ));

    // 4. A later standalone link-only reply strips the raw link block and
    // refreshes the single tile's preview revision without duplicating it.
    surface.managed.as_mut().unwrap().ingest(reply2);
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    surface.rebuild_messages(420.0);

    let second_layout = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(MessageId::from_uuid(reply2_id)))
        .expect("second reply layout");
    assert!(
        second_layout.blocks.is_empty() && second_layout.folded_empty_answer(),
        "standalone link-only Bot message collapses so the preview tile stands for it"
    );
    let tiles_after: Vec<_> = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .filter(|r| r.tile.as_ref().is_some_and(|t| t.document == doc))
        .collect();
    assert_eq!(tiles_after.len(), 1, "must not duplicate the preview tile");
    assert_eq!(tiles_after[0].after, Some(MessageId::from_uuid(reply_id)));
    assert_eq!(tiles_after[0].tile.as_ref().unwrap().revision, 12);
    assert_eq!(
        surface.take_document_preview_requests(),
        vec![crate::DocumentPreviewRequest {
            workspace: expected_workspace,
            document: doc,
            revision: 12,
        }]
    );
}

#[test]
fn linked_document_does_not_duplicate_existing_output_card_tile() {
    let (mut surface, _, _) = surface();
    let doc = DocumentId::new();
    let reply_id = Uuid::new_v4();
    let mut reply = crate::managed::tests::message(10, reply_id);
    reply.content.body = format!("Created [[koru://doc/{doc}]]");
    let mut created = output_card(doc, 9);
    created.message = reply_id;

    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.ingest(reply);
        state.navigation.ingest(Page {
            items: vec![created.clone()],
            ..Default::default()
        });
    }
    surface.transcript = Some(surface.managed.as_ref().unwrap().transcript());
    surface.rebuild_messages(420.0);

    let tiles: Vec<_> = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .filter(|r| r.tile.as_ref().is_some_and(|t| t.document == doc))
        .collect();
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].id, created.id);
    assert_eq!(tiles[0].tile.as_ref().unwrap().revision, 10);
}

#[test]
fn handoff_card_anchors_above_live_pending_thinking_row() {
    let (mut surface, _, _) = surface();
    let user_id = Uuid::new_v4();
    let mut user_msg = crate::managed::tests::message(10, user_id);
    user_msg.sender = "person".into();
    user_msg.kind = "message".into();
    user_msg.content.body = "Create the routine".into();

    let handoff_id = Uuid::new_v4();
    let mut handoff_msg = crate::managed::tests::message(11, handoff_id);
    handoff_msg.sender = "system".into();
    handoff_msg.kind = "setup_note".into();
    handoff_msg.content.references = vec![serde_json::json!({
        "notice": "agent_switched",
        "from": "Personal",
        "to": "Koru",
        "from_kind": "claude-acp",
        "to_kind": "claude-acp",
        "path": "handoffs/2026-12-07-personal-to-koru.md",
        "note": false
    })];

    let pending_id = MessageId::new();
    {
        let state = surface.managed.as_mut().unwrap();
        state.messages.clear();
        state.ingest(user_msg);
        state.ingest(handoff_msg);
    }
    let mut transcript = surface.managed.as_ref().unwrap().transcript();
    transcript.messages.push(koru_ai_core::Message {
        id: pending_id,
        chat_id: transcript.chat.id,
        ordinal: 1,
        role: ChatRole::Assistant,
        state: MessageState::Pending,
        markdown: String::new(),
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: koru_ai_core::Timestamp::from_millis(12),
        completed_at: None,
    });
    surface.transcript = Some(transcript);
    surface.rebuild_messages(520.0);

    let handoff_row = surface
        .managed
        .as_ref()
        .unwrap()
        .navigation
        .rows
        .iter()
        .find(|r| r.id == handoff_id)
        .expect("handoff row is built");
    let pending_layout = surface
        .message_layouts
        .iter()
        .find(|m| m.role == ChatRole::Assistant && m.state == MessageState::Pending)
        .expect("live pending thinking row is built");

    assert_eq!(
        handoff_row.before, pending_layout.id,
        "handoff card must anchor before the live pending reply"
    );
    assert!(
        handoff_row.top < pending_layout.top,
        "thinking indicator ({}) must sit below the handoff card ({})",
        pending_layout.top,
        handoff_row.top
    );
}

/// Web links in Bot exchange/Routine timeline cards get the same link preview
/// projection and OpenGraph hover card lookup as main-chat replies.
#[test]
fn timeline_card_reply_links_project_previews_and_open_og_card() {
    use koru_ai_core::bots::BotReplyPreview;
    let url = "https://timeline-card-og.test/showcase";
    crate::link_preview::insert_for_test(
        url,
        crate::link_preview::Preview {
            title: Some("Showcase Details".into()),
            description: Some("Public showcase overview".into()),
            site: "timeline-card-og.test".into(),
            image: None,
            icon: None,
        },
    );

    let (mut view, _, _) = surface();
    view.viewport = Rect::new(0.0, 0.0, 720.0, 520.0);
    view.conversation_hit_rect = Rect::new(0.0, 0.0, 720.0, 420.0);
    let sender = MessageId::new();
    let answer = MessageId::new();
    let mut ask = view.user_card("", Vec::new(), 420.0);
    ask.id = Some(sender);
    ask.role = ChatRole::Assistant;
    ask.state = MessageState::Complete;
    ask.markdown = "Checking showcase links".into();
    view.message_layouts = vec![ask];

    let mut card = side();
    card.dispatches.push(wire::Dispatch {
        stalled: None,
        group: Uuid::new_v4(),
        origin_reply: Some(sender.as_uuid()),
        message: Uuid::new_v4(),
        recipient: card.bot.unwrap(),
        name: "Research".into(),
        state: "answered".into(),
        reply: Some(answer.as_uuid()),
        preview: BotReplyPreview::new(
            answer,
            &format!("Read [Curator's invitation]({url}) and {url}"),
        ),
    });
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: vec![card],
        ..Default::default()
    });
    let width = view.conversation_rect().w;
    view.rebuild_managed_navigation(width);
    view.position_conversation_items();

    let row = &view.managed.as_ref().unwrap().navigation.rows[0];
    let block = &row.replies[0].blocks[0];
    assert!(
        !block.text.contains(crate::link_preview::LEAD),
        "a timeline link without an icon must start with its label: {:?}",
        block.text
    );
    assert!(
        block.text.contains("Showcase Details"),
        "bare link in timeline card must project OG title: {:?}",
        block.text
    );

    let area = view.conversation_hit_rect;
    let rect = row.rect(area, view.conversation_scroll);
    let mut found = None;
    let mut y = rect.y + 4.0;
    while y < rect.y + rect.h && found.is_none() {
        let mut x = rect.x + 4.0;
        while x < rect.x + rect.w {
            if let Some(link) = view.conversation_link_at(x, y)
                && link.url == url
            {
                found = Some((x, y, link));
                break;
            }
            x += 4.0;
        }
        y += 4.0;
    }
    let (x, y, link) = found.expect("conversation_link_at must hit link in timeline card");
    assert_eq!(link.url, url);
    assert!(view.mouse_move(x, y));
}

#[test]
fn workspace_labels_refresh_in_both_panes_and_drop_old_profile_titles() {
    use koru_ai_core::{ProfileId, WorkspaceId};
    let profile = ProfileId::new();
    let space = WorkspaceId::new();
    let install = |p: ProfileId, title: &str| {
        ChatSurface::set_bot_workspace_names(p.as_uuid(), std::iter::once((space.as_uuid(), title)))
    };
    let v = install(profile, "Acme");
    let make = || {
        let (mut view, _, _) = surface();
        let state = view.managed.as_mut().unwrap();
        state.snapshot.conversation.chat.profile_id = Some(profile);
        let host = state.snapshot.conversation.label.bot_id.as_uuid();
        state.snapshot.room = Some(crate::managed_surface::tests::fixture_room(&[host]));
        for (i, author) in ["person:owner".into(), host.to_string()]
            .into_iter()
            .enumerate()
        {
            let mut message = managed::tests::message(i as u64 + 1, Uuid::new_v4());
            message.workspace = Some(space);
            message.sender = author;
            state.ingest(message);
        }
        view.rebuild_managed_navigation(240.);
        view
    };
    let mut panes = [make(), make()];
    assert_eq!(v, install(profile, "Acme"));
    for pane in &panes {
        assert!(!pane.workspace_labels_changed());
        assert!(
            pane.navigation()
                .rows
                .iter()
                .any(|r| r.heading == "You · Acme")
        );
        assert!(
            pane.navigation()
                .rows
                .iter()
                .any(|r| r.targets.iter().any(|t| t.name == "Specialist 0 · Acme"))
        );
    }
    install(profile, "Research");
    for pane in &mut panes {
        assert!(pane.workspace_labels_changed());
        pane.rebuild_managed_navigation(240.);
        assert!(
            pane.navigation()
                .rows
                .iter()
                .all(|r| r.heading.ends_with(" · Research"))
        );
    }
    install(ProfileId::new(), "Private");
    for pane in &mut panes {
        assert!(pane.workspace_labels_changed());
        pane.rebuild_managed_navigation(240.);
        assert!(
            pane.navigation()
                .rows
                .iter()
                .all(|r| !r.heading.contains("Research") && !r.heading.contains("Private"))
        );
    }
    install(profile, "Acme");
    ChatSurface::set_bot_workspace_names(profile.as_uuid(), std::iter::empty());
    panes[0].rebuild_managed_navigation(240.);
    assert!(
        panes[0]
            .navigation()
            .rows
            .iter()
            .all(|r| !r.heading.contains("Acme"))
    );
}
