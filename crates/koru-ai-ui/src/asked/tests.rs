// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::tests::{transcript, unchosen_settings};

fn boot(surface: &mut ChatSurface) {
    surface.apply_update(Update::Boot {
        settings: unchosen_settings(&[]),
        chats: Vec::new(),
        transcript: None,
        link_missing: false,
        destinations: Vec::new(),
        destination_error: None,
    });
}

/// Asked before the chat has anyone to answer it: the words wait in the box,
/// go once there is a chat, and go once.
#[test]
fn words_to_send_go_once_the_chat_can_send() {
    let mut surface = ChatSurface::new();
    let (reader, commands, _updates) = Reader::test_pair();
    surface.reader = Some(reader);
    let now = Instant::now();
    surface.hand_words("what did the vet say?", true);
    surface.maintain_asked(now);
    assert!(commands.try_recv().is_err(), "nobody to send it to yet");
    assert_eq!(surface.composer.text(), "what did the vet say?");

    surface.transcript = Some(transcript());
    assert!(surface.maintain_asked(now));
    let mut sent = 0;
    while let Ok(command) = commands.recv_timeout(Duration::from_millis(50)) {
        if let Command::Send(request) = command {
            assert_eq!(request.markdown, "what did the vet say?");
            sent += 1;
        }
    }
    assert_eq!(sent, 1);
    assert!(!surface.maintain_asked(now), "and not a second time");
}

/// **The agent chosen before is checked first**, which takes a moment after
/// the settings are there: the words wait for it, the list of agents stays
/// shut, and they go by themselves.
#[test]
fn words_wait_while_the_agent_chosen_before_is_checked() {
    let mut surface = ChatSurface::new();
    let (reader, commands, _updates) = Reader::test_pair();
    surface.reader = Some(reader);
    surface.hand_words("what did the vet say?", true);
    surface.bring(Brought::Text("one\ntwo".into()));
    let claude = AiProviderId::parse("agent-claude").unwrap();
    let mut settings = unchosen_settings(&["agent-claude"]);
    settings.selected_provider = Some(claude.clone());
    surface.apply_update(Update::Boot {
        settings,
        chats: Vec::new(),
        transcript: None,
        link_missing: false,
        destinations: Vec::new(),
        destination_error: None,
    });
    let now = Instant::now();
    surface.maintain_brought();
    surface.maintain_asked(now);
    assert!(surface.waits_to_send());
    assert!(!surface.chat_model_open);
    assert!(surface.status.is_none());

    surface.apply_update(Update::Validation(ProviderValidationResponse {
        provider: claude,
        status: ProviderValidationStatus::Ready,
        models: Vec::new(),
        selected_model: None,
        failure: None,
    }));
    surface.maintain_brought();
    let made = surface.transcript.clone().expect("a chat to send it to");
    surface.apply_update(Update::Created(made));
    assert_eq!(surface.strip().len(), 1, "the text is attached");
    assert!(surface.waits_to_send(), "until the text is stored");
    drop(commands);
}

/// Nobody is set up to answer: the words are kept in the box.
#[test]
fn words_nobody_can_answer_stay_in_the_box() {
    let mut surface = ChatSurface::new();
    let (reader, commands, _updates) = Reader::test_pair();
    surface.reader = Some(reader);
    surface.hand_words("hello", true);
    boot(&mut surface);
    surface.maintain_asked(Instant::now());
    assert!(
        !commands
            .try_iter()
            .any(|command| matches!(command, Command::Send(_)))
    );
    assert_eq!(surface.composer.text(), "hello");
}

/// Words brought along are never sent by themselves, and words the person
/// went on editing are theirs to send.
#[test]
fn words_not_asked_to_go_are_not_sent() {
    for send in [false, true] {
        let mut surface = ChatSurface::new();
        let (reader, commands, _updates) = Reader::test_pair();
        surface.reader = Some(reader);
        surface.hand_words("hello", send);
        if send {
            surface.composer.set_text("hello again");
        }
        surface.transcript = Some(transcript());
        assert!(!surface.maintain_asked(Instant::now()));
        assert!(commands.try_recv().is_err());
    }
}

#[test]
fn a_chat_that_never_starts_does_not_send_much_later() {
    let mut surface = ChatSurface::new();
    surface.hand_words("hello", true);
    surface.maintain_asked(Instant::now() + SEND_WITHIN);
    assert!(surface.asked.is_none());
    assert_eq!(surface.composer.text(), "hello");
}

/// What the host wants kept is kept while the words are only here, and let go
/// when the service has them — or when the chat is closed with them unsent.
#[test]
fn the_keeper_is_let_go_when_the_words_are_safe_or_the_chat_is_closed() {
    use std::rc::Rc;
    let accepted = || koru_ai_wire::SendTurnAccepted {
        replayed: false,
        user_message_id: koru_ai_core::MessageId::new(),
        assistant_message_id: koru_ai_core::MessageId::new(),
        attempt_id: koru_ai_core::InferenceAttemptId::new(),
    };
    for send in [false, true] {
        let mut surface = ChatSurface::new();
        let keeper = Rc::new(());
        surface.hand_words("hello", send);
        surface.keep_until_sent(Box::new(Rc::clone(&keeper)));
        surface.maintain_asked(Instant::now());
        assert_eq!(Rc::strong_count(&keeper), 2, "nobody has taken it");
        if send {
            surface.apply_update(Update::Accepted(accepted()));
        } else {
            drop(surface);
        }
        assert_eq!(Rc::strong_count(&keeper), 1);
    }
}
