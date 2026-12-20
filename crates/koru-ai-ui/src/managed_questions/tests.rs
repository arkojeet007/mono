// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn stop_is_silent_but_input_refusal_remains_visible() {
    let mut opened = crate::managed::tests::opened();
    for (sequence, kind, notice) in [
        (1, "words", "turn_stopped"),
        (2, "setup_note", "input_too_large"),
    ] {
        let mut message = crate::managed::tests::message(sequence, Uuid::new_v4());
        message.kind = kind.into();
        message.content.body.clear();
        message.content.references = vec![serde_json::json!({"notice":notice})];
        opened.messages.push(message);
    }
    let mut surface = ChatSurface::new_owned_at(None);
    surface.managed_opened(opened);
    surface.rebuild_managed_notices(400.0);
    assert_eq!(surface.notice_layouts.len(), 1);
    assert!(surface.transcript.as_ref().unwrap().messages.is_empty());
    assert!(surface.attempt.is_none());
    assert!(
        notice_words(
            koru_i18n::Lang::En,
            &serde_json::json!({"notice":"turn_stopped"})
        )
        .is_none()
    );
    assert!(
        notice_words(
            koru_i18n::Lang::En,
            &serde_json::json!({"notice":"input_too_large"})
        )
        .unwrap()
        .contains("saved")
    );
}

#[test]
fn lost_workspace_has_a_durable_explanation_in_the_thread() {
    let lang = koru_i18n::Lang::En;
    let gone = notice_words(lang, &serde_json::json!({"notice":"workspace_untraced"})).unwrap();
    assert_eq!(
        gone,
        "This request could not be traced to a workspace you can use, so it was not run."
    );
    let id = Uuid::new_v4();
    let unavailable = notice_words(
        lang,
        &serde_json::json!({"notice":"workspace_unavailable","workspace":id}),
    )
    .unwrap();
    assert!(unavailable.contains(&id.to_string()));
}

#[test]
fn waiting_notice_names_the_occupants_and_the_global_setting_without_an_attempt() {
    let mut opened = crate::managed::tests::opened();
    let mut notice = crate::managed::tests::message(1, Uuid::new_v4());
    notice.kind = "setup_note".into();
    notice.content.body.clear();
    notice.content.references = vec![
        serde_json::json!({"notice":"waiting_for_capacity","running_bots":[{"name":"First bot"},{"name":"Second bot"}],"limit":2}),
    ];
    let words = notice_words(koru_i18n::Lang::En, &notice.content.references[0]).unwrap();
    assert!(words.contains("First bot, Second bot"));
    assert!(words.contains("Settings > Bots > Bots that can work at once"));
    opened.messages.push(notice);
    let mut surface = ChatSurface::new_owned_at(None);
    surface.managed_opened(opened);
    surface.rebuild_managed_notices(400.0);
    assert_eq!(surface.notice_layouts.len(), 1);
    assert!(surface.attempt.is_none());
    assert!(surface.transcript.as_ref().unwrap().messages.is_empty());
}
use crate::reader::Reader;
use std::sync::mpsc::{Receiver, SyncSender};

fn question(secret: bool) -> wire::Prompt {
    serde_json::from_value(serde_json::json!({"kind":"questions", "questions":[{
        "id":"first", "header":"Choice", "question":"What should happen?", "secret":secret,
        "options":[], "allow_other":true
    }], "blocking":true, "delivery":"in_turn"}))
    .unwrap()
}

fn surface(
    prompt: wire::Prompt,
    available: bool,
) -> (ChatSurface, Receiver<Command>, SyncSender<Update>, Uuid) {
    let mut opened = managed::tests::opened();
    let id = Uuid::new_v4();
    opened.snapshot.turns[0].state = "needs_you".into();
    opened.questions = vec![wire::Question {
        id,
        turn: opened.snapshot.turns[0].id,
        prompt,
        answer: None,
        state: "open".into(),
        delivery_state: "none".into(),
        provider_available: available,
    }];
    let mut surface = ChatSurface::new_owned_at(None);
    surface.bind_owned(OwnedConversation {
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
    surface.rebuild_messages(600.0);
    while commands.try_recv().is_ok() {}
    (surface, commands, updates, id)
}

#[test]
fn answered_question_precedes_the_reply_even_after_relayout() {
    let mut opened = managed::tests::opened();
    let id = Uuid::new_v4();
    let reply = Uuid::new_v4();
    let turn = &mut opened.snapshot.turns[0];
    turn.state = "answered".into();
    turn.reply_message = Some(reply);
    opened.questions = vec![wire::Question {
        id,
        turn: turn.id,
        prompt: question(false),
        answer: Some(wire::Answer::Questions {
            answers: Some(vec![wire::QuestionAnswer {
                question_id: "first".into(),
                value: wire::QuestionAnswerValue::Text {
                    text: "Search".into(),
                },
            }]),
        }),
        state: "answered".into(),
        delivery_state: "sent".into(),
        provider_available: true,
    }];
    let mut message = managed::tests::message(11, reply);
    message.published_reply = true;
    opened.messages = vec![message];
    let mut surface = ChatSurface::new_owned_at(None);
    surface.managed_opened(opened);
    for width in [600., 360.] {
        surface.rebuild_messages(width);
        let card = &surface.managed_cards[&id];
        let response = surface
            .message_layouts
            .iter()
            .find(|m| m.id == Some(MessageId::from_uuid(reply)))
            .unwrap();
        assert!(!card.open && card.height > 0.);
        assert!(card.top + card.height <= response.top);
    }
}

#[test]
fn secret_form_sends_exact_answer_then_forgets_it_on_acceptance() {
    let (mut surface, commands, _updates, id) = surface(question(true), true);
    assert_eq!(surface.focus, Focus::ManagedQuestion(id));
    assert_eq!(
        surface.send_mode(),
        queue::SendMode::Stop,
        "waiting for a question remains stoppable"
    );
    surface.managed_question_key(
        id,
        &Key::Character("s".into()),
        Some("synthetic secret"),
        ModifiersState::empty(),
    );
    surface.managed_question_key(
        id,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    let Command::Engine { thread, command } = commands.try_recv().unwrap() else {
        panic!("expected answer")
    };
    assert!(!format!("{command:?}").contains("synthetic secret"));
    let wire::Command::Answer {
        id: request,
        question,
        answer: wire::Answer::Questions {
            answers: Some(answers),
        },
    } = command
    else {
        panic!("expected question answer")
    };
    assert_eq!(question, id);
    assert!(
        matches!(&answers[0].value, wire::QuestionAnswerValue::Text { text } if text == "synthetic secret")
    );
    surface.managed_reply(
        thread,
        wire::Response::Answered {
            request,
            question: id,
            continued: false,
            replayed: false,
        },
    );
    let card = &surface.managed_cards[&id];
    assert!(card.form.is_none() && card.pending.is_none());
    assert!(!card.body(surface.lang).contains("synthetic secret"));
    assert!(
        card.body(surface.lang)
            .contains(t(surface.lang, Words::AiQuestionsWithheld))
    );
    // A pre-acknowledgement snapshot still says open. It cannot reopen the
    // accepted form or restore the secret input.
    surface.rebuild_messages(600.0);
    assert!(!surface.managed_cards[&id].open);
    assert!(surface.managed_cards[&id].form.is_none());
}

#[test]
fn secret_provider_loss_offers_reask_but_plain_answers_can_continue() {
    let (mut surface, commands, _updates, id) = surface(question(true), false);
    assert!(surface.managed_cards[&id].form.is_none());
    surface.activate_managed_question(id, questions::Control::Option(0, 0));
    assert!(
        matches!(commands.try_recv().unwrap(), Command::Engine { command: wire::Command::Reask { question, .. }, .. } if question == id)
    );
    let (plain, _, _updates, plain_id) = self::surface(question(false), false);
    assert!(plain.managed_cards[&plain_id].form.is_some());
}

#[test]
fn approval_uses_the_exact_offered_choice_and_has_no_ordinary_attempt() {
    let choice = Uuid::new_v4();
    let prompt: wire::Prompt = serde_json::from_value(
        serde_json::json!({"kind":"approval", "summary":"command_execution",
        "choices":[{"id":choice,"intent":"reject_remembered","label":""}]}),
    )
    .unwrap();
    let (mut surface, commands, _updates, id) = surface(prompt, true);
    surface.activate_managed_question(id, questions::Control::Option(0, 0));
    let Command::Engine {
        command:
            wire::Command::Answer {
                answer:
                    wire::Answer::Approval {
                        decision,
                        choice: Some(sent),
                    },
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("expected approval choice")
    };
    assert_eq!(sent.as_uuid(), choice);
    assert_eq!(decision, wire::ApprovalDecision::Reject);
    assert!(surface.attempt.is_none());
}

#[test]
fn uncertain_answer_retries_same_receipt_and_tab_reaches_composer() {
    let (mut surface, commands, _updates, id) = surface(question(false), true);
    let card = surface.managed_cards.get_mut(&id).unwrap();
    card.form.as_mut().unwrap().1.cursor = questions::Control::Submit;
    assert_eq!(
        surface.managed_question_key(
            id,
            &Key::Named(NamedKey::Tab),
            None,
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert_eq!(surface.focus, Focus::Composer);
    assert!(surface.step_managed_question(None, false));
    assert_eq!(surface.focus, Focus::ManagedQuestion(id));
    surface.activate_managed_question(id, questions::Control::Skip);
    let Command::Engine { thread, command } = commands.try_recv().unwrap() else {
        panic!("expected skipped form")
    };
    let original = serde_json::to_value(&command).unwrap();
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
    surface.maintain_managed_requests(Instant::now() + Duration::from_secs(3));
    let Command::Engine { command, .. } = commands.try_recv().unwrap() else {
        panic!("expected retry")
    };
    assert_eq!(serde_json::to_value(command).unwrap(), original);
}

#[test]
fn saved_questions_use_real_history_without_empty_user_answer_cards() {
    let (mut surface, _, _updates, id) = surface(question(true), true);
    let state = surface.managed.as_mut().unwrap();
    let prompt = state.questions[0].prompt.clone();
    state.questions.clear();
    let mut asked = managed::tests::message(1, Uuid::new_v4());
    asked.kind = "setup_note".into();
    asked.content.body.clear();
    asked.content.references =
        vec![serde_json::json!({"notice":"question","question":id,"prompt":prompt})];
    state.ingest(asked);
    let mut answered = managed::tests::message(2, Uuid::new_v4());
    answered.sender = "person:fixture".into();
    answered.content.body.clear();
    answered.content.references = vec![
        serde_json::json!({"question":id,"answer":{"kind":"questions","answers":[{"question_id":"first","value":{"kind":"withheld"}}]}}),
    ];
    state.ingest(answered);
    assert!(state.transcript().messages.is_empty());
    state.requests_dirty = true;
    surface.rebuild_messages(600.0);
    let card = &surface.managed_cards[&id];
    assert!(!card.open && card.form.is_none());
    assert_eq!(
        card.heading(surface.lang),
        t(surface.lang, Words::AiQuestionsAnswered)
    );
    assert!(
        card.body(surface.lang)
            .contains(t(surface.lang, Words::AiQuestionsWithheld))
    );
}

/// **A Bot's move is said in each of its conversations** (2026-12-01):
/// where it went, and that the conversation continues in a new session.
#[test]
fn a_folder_move_note_says_where_and_that_a_new_session_follows() {
    let words = super::notice_words(
        koru_i18n::Lang::En,
        &serde_json::json!({"notice": "folder_moved", "from": null, "to": "/build/guia"}),
    )
    .unwrap();
    assert!(
        words.contains("/build/guia") && words.contains("new session"),
        "{words}"
    );
}

/// **A handoff is said in the chat** (2026-12-01): the note asked, the
/// switch with its file — or without a note — and a model change.
#[test]
fn a_handoff_is_said_in_the_conversation() {
    let say = |reference: serde_json::Value| {
        super::notice_words(koru_i18n::Lang::En, &reference).unwrap()
    };
    assert_eq!(
        say(
            serde_json::json!({"notice": "handoff_note", "from": "Claude · Opus 5.5", "to": "Codex · GPT-5.5"})
        ),
        "Asked Claude · Opus 5.5 for a handoff note for Codex · GPT-5.5"
    );
    let path = ".koru/handoffs/2026-12-01-140200-claude-to-codex.md";
    assert_eq!(
        say(
            serde_json::json!({"notice": "agent_switched", "from": "A", "to": "B", "note": true, "path": path})
        ),
        format!("Handed over from A to B. The note and the conversation are in {path}")
    );
    assert!(
        say(serde_json::json!({"notice": "agent_switched", "from": "A", "to": "B", "note": false, "path": path}))
            .contains("without a note")
    );
    assert_eq!(
        say(
            serde_json::json!({"notice": "agent_switched", "from": "A", "to": "B", "note": false, "path": null})
        ),
        "Handed over from A to B"
    );
    assert_eq!(
        say(
            serde_json::json!({"notice": "model_switched", "from": "default", "to": "claude-sonnet-5-5"})
        ),
        "Model changed from default to claude-sonnet-5-5"
    );
}

/// **A permission says what it runs, and goes once allowed** (2026-12-01:
/// "Is not clear what command the bot wants to run … Once run, hide the
/// box"): the card names the command; allowed, it takes no room and is not
/// drawn; rejected, it stays.
#[test]
fn a_permission_names_its_command_and_goes_once_allowed() {
    let allow = Uuid::new_v4();
    let reject = Uuid::new_v4();
    let prompt: wire::Prompt = serde_json::from_value(serde_json::json!({
        "kind": "approval",
        "summary": "command_execution",
        "detail": "npm run build",
        "choices": [
            {"id": reject, "intent": "reject", "label": ""},
            {"id": allow, "intent": "allow", "label": ""},
        ],
    }))
    .unwrap();
    let (mut surface, _commands, _updates, id) = surface(prompt.clone(), true);
    let card = &surface.managed_cards[&id];
    assert_eq!(card.body(surface.lang), "Run a command\nnpm run build");
    assert!(card.height > 0.0 && !card.hidden());
    surface.activate_managed_question(id, questions::Control::Option(0, 1));
    // Still shown while the answer is on its way.
    assert!(!surface.managed_cards[&id].hidden());
    settle(&mut surface, id);
    let card = &surface.managed_cards[&id];
    assert!(card.hidden(), "allowed");
    assert_eq!(card.height, 0.0);

    let (mut surface, _commands, _updates, id) = self::surface(prompt, true);
    surface.activate_managed_question(id, questions::Control::Option(0, 0));
    settle(&mut surface, id);
    assert!(!surface.managed_cards[&id].hidden(), "rejected stays");
}

/// The engine took the card's answer.
fn settle(surface: &mut ChatSurface, id: Uuid) {
    let request = surface.managed_cards[&id]
        .pending
        .as_ref()
        .and_then(request_id)
        .expect("an answer on its way");
    let thread = surface.managed.as_ref().unwrap().thread();
    surface.settle_managed_request(
        thread,
        &wire::Response::Answered {
            request,
            question: id,
            continued: true,
            replayed: false,
        },
    );
    surface.rebuild_messages(600.0);
}

#[test]
fn approval_buttons_work_by_click_and_keyboard_in_observed_bot_threads() {
    let allow = Uuid::new_v4();
    let allow_always = Uuid::new_v4();
    let reject = Uuid::new_v4();
    let prompt: wire::Prompt = serde_json::from_value(serde_json::json!({
        "kind": "approval",
        "summary": "mcp__koru_run__message_bot",
        "choices": [
            {"id": allow, "intent": "allow", "label": "Yes"},
            {"id": allow_always, "intent": "allow_remembered", "label": "Yes, and don't ask again for Message Bot commands"},
            {"id": reject, "intent": "reject", "label": "No"},
        ],
    }))
    .unwrap();

    // 1. Clicking the "Yes" button in an observed (between-bots) thread sends Answer.
    let (mut surface, commands, _updates, id) = surface(prompt.clone(), true);
    surface.managed.as_mut().unwrap().snapshot.origin = Some(wire::Origin {
        thread: ChatId::new(),
        bot: Uuid::new_v4(),
        name: "Oli".into(),
        title: "Main".into(),
        main: true,
    });
    assert!(surface.observing_bot_thread());
    surface.set_viewport(Rect::new(0.0, 0.0, 640.0, 640.0));
    surface.conversation_hit_rect = Rect::new(20.0, 20.0, 600.0, 600.0);
    surface.rebuild_messages(600.0);

    let card = &surface.managed_cards[&id];
    let row = Rect::new(
        surface.conversation_hit_rect.x,
        surface.conversation_hit_rect.y - surface.conversation_scroll + card.top,
        surface.conversation_hit_rect.w,
        card.height,
    );
    let mut hit = false;
    let mut y = row.y + 40.0;
    while y < row.y + row.h {
        if surface.mouse_down(row.x + row.w * 0.5, y)
            && surface.managed_cards[&id].pending.is_some()
        {
            hit = true;
            break;
        }
        y += 8.0;
    }
    assert!(
        hit,
        "clicking an approval button in an observed thread must send the answer"
    );
    assert!(matches!(
        commands.try_recv().ok(),
        Some(Command::Engine {
            command: wire::Command::Answer {
                question,
                answer: wire::Answer::Approval {
                    decision: wire::ApprovalDecision::Approve,
                    ..
                },
                ..
            },
            ..
        }) if question == id
    ));

    // 2. Pressing Enter while focused on an approval card in an observed thread also answers.
    let (mut surface, commands, _updates, id) = self::surface(prompt, true);
    surface.managed.as_mut().unwrap().snapshot.origin = Some(wire::Origin {
        thread: ChatId::new(),
        bot: Uuid::new_v4(),
        name: "Oli".into(),
        title: "Main".into(),
        main: true,
    });
    assert!(surface.observing_bot_thread());
    assert_eq!(surface.focus, Focus::ManagedQuestion(id));
    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty(),));
    assert!(matches!(
        commands.try_recv().ok(),
        Some(Command::Engine {
            command: wire::Command::Answer {
                question,
                answer: wire::Answer::Approval {
                    decision: wire::ApprovalDecision::Approve,
                    choice: Some(choice),
                },
                ..
            },
            ..
        }) if question == id && choice.as_uuid() == allow
    ));
}

#[test]
fn confirmed_write_notices_name_the_maker_and_keep_the_reply_separate() {
    let mut opened = crate::managed::tests::opened();
    for (i,reference) in [
        serde_json::json!({"notice":"operation_applied","maker_name":"Scout","reference":{"title":"Minutes"}}),
        serde_json::json!({"notice":"operation_no_page","maker_name":"Scout","changed":false}),
        serde_json::json!({"notice":"bot_created","maker_name":"Scout","name":"Guide"}),
    ].into_iter().enumerate(){
        let words=notice_words(koru_i18n::Lang::En,&reference).unwrap();
        assert!(words.contains("Scout") && words.contains(["Minutes","no changes","Guide"][i]));
        let mut message=crate::managed::tests::message((i+1) as u64,Uuid::new_v4());
        message.kind="setup_note".into();
        message.content.body.clear();
        message.content.references=vec![reference];
        opened.messages.push(message);
    }
    let mut surface = ChatSurface::new_owned_at(None);
    surface.managed_opened(opened);
    surface.rebuild_managed_notices(320.0);
    assert_eq!(surface.notice_layouts.len(), 3);
    assert!(surface.transcript.as_ref().unwrap().messages.is_empty());
}
