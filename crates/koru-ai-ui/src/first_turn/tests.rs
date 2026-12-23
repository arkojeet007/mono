// SPDX-License-Identifier: MPL-2.0

use std::sync::mpsc::Receiver;

use koru_ai_core::{DocumentId, InferenceAttemptId, MessageId};
use winit::keyboard::{Key, ModifiersState};

use super::FirstTurn;
use crate::reader::{Command, Update};
use crate::tests::{transcript, unmade_claude_chat};
use crate::{ChatSurface, Focus};

fn typed(surface: &mut ChatSurface, text: &str) {
    for ch in text.chars() {
        let s = ch.to_string();
        surface.composer.key(
            &Key::Character(s.as_str().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
}

/// Send what is in the composer, answering the workspace-access question an
/// agent chat asks first when the message names a page. `true` once the
/// message itself was handed to the service.
fn send(surface: &mut ChatSurface, commands: &Receiver<Command>) -> bool {
    assert!(surface.send_composer());
    for _ in 0..4 {
        let mut asked = None;
        for command in commands.try_iter() {
            match command {
                Command::Send(_) => return true,
                Command::AddGrants(chat, _, _, op) => asked = Some((chat, op)),
                _ => {}
            }
        }
        let Some((chat, op)) = asked else {
            return false;
        };
        let policy = surface.transcript.as_ref().unwrap().tool_policy.clone();
        surface.apply_update(Update::GrantsAdded {
            chat,
            op,
            result: Ok(policy),
        });
    }
    false
}

fn accept(surface: &mut ChatSurface) {
    surface.apply_update(Update::Accepted(koru_ai_wire::SendTurnAccepted {
        attempt_id: InferenceAttemptId::new(),
        user_message_id: MessageId::new(),
        assistant_message_id: MessageId::new(),
        replayed: false,
    }));
}

fn failure() -> koru_ai_wire::Failure {
    koru_ai_wire::Failure {
        code: "ai_storage".into(),
        message: "The chat could not be saved.".into(),
        retryable: true,
        details: Default::default(),
    }
}

/// **The quote goes in after the page**, and both are there: the page chip
/// first, the passage as a quote under it, the caret under that with the
/// keyboard in the composer.
#[test]
fn a_passage_is_quoted_under_the_page_the_chat_was_opened_on() {
    let (mut surface, _commands, _updates) = unmade_claude_chat();
    let page = DocumentId::new();
    assert!(surface.attach_document(page, "Vendor plan".into()));
    assert!(surface.insert_quote("Check the vendor quotes"));
    assert_eq!(surface.focus, Focus::Composer);
    typed(&mut surface, "Which is cheapest?");
    let text = surface.composer.text();
    let chip = koru_link::document_link(page.as_uuid(), None);
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle:?} is not in {text:?}"))
    };
    assert!(at(&chip) < at("> Check the vendor quotes"));
    assert!(at("> Check the vendor quotes") < at("Which is cheapest?"));
    assert!(!surface.insert_quote(" \n "), "nothing to quote");
}

/// **Said once, at the first acceptance, with what the person typed** —
/// not the page the chat was opened on and not the passage quoted. Nothing
/// before the service answers, and nothing for the second message.
#[test]
fn the_first_accepted_message_is_said_once_with_what_was_typed() {
    let (mut surface, commands, _updates) = unmade_claude_chat();
    while commands.try_recv().is_ok() {}
    let chat = surface.shown_chat_id().expect("a chat not made yet");
    assert!(surface.attach_document(DocumentId::new(), "Vendor plan".into()));
    assert!(surface.insert_quote("Check the vendor quotes"));
    typed(&mut surface, "Which one is  cheapest?");
    assert!(send(&mut surface, &commands), "the message left");
    assert_eq!(
        surface.take_first_turn_accepted(),
        None,
        "sent is not accepted"
    );
    accept(&mut surface);
    assert_eq!(
        surface.take_first_turn_accepted(),
        Some(FirstTurn {
            chat,
            opening: "Which one is cheapest?".into()
        })
    );
    assert_eq!(surface.take_first_turn_accepted(), None, "once");

    surface.composer.set_text("And over five years?");
    assert!(surface.send_composer());
    accept(&mut surface);
    assert_eq!(
        surface.take_first_turn_accepted(),
        None,
        "the second message is not the first"
    );
}

/// **Sending only the page and the passage is still a first message**; it
/// just has no words of its own, and the host names the link by its kind.
#[test]
fn a_message_of_only_the_page_and_the_passage_has_no_opening() {
    let (mut surface, commands, _updates) = unmade_claude_chat();
    while commands.try_recv().is_ok() {}
    let chat = surface.shown_chat_id().unwrap();
    assert!(surface.attach_document(DocumentId::new(), "Vendor plan".into()));
    assert!(surface.insert_quote("Check the vendor quotes"));
    assert!(send(&mut surface, &commands));
    accept(&mut surface);
    assert_eq!(
        surface.take_first_turn_accepted(),
        Some(FirstTurn {
            chat,
            opening: String::new()
        })
    );
}

/// **Making the chat is not sending to it.** A pasted picture makes the chat
/// so the picture has somewhere to be stored, and so does an attached or an
/// imported file; none of them is a message. The message that follows is the
/// first one.
#[test]
fn making_the_chat_without_sending_says_nothing() {
    let (mut surface, commands, _updates) = unmade_claude_chat();
    while commands.try_recv().is_ok() {}
    let chat = surface.shown_chat_id().unwrap();
    assert!(surface.begin_attachment_paste());
    assert!(
        commands
            .try_iter()
            .any(|command| matches!(command, Command::Create(request) if request.chat_id == chat)),
        "the paste made the chat"
    );
    assert!(!surface.chat_unmade());
    assert_eq!(surface.take_first_turn_accepted(), None);

    // What attaching or importing a file does first.
    let (mut attached, commands, _updates) = unmade_claude_chat();
    while commands.try_recv().is_ok() {}
    let chat = attached.shown_chat_id().unwrap();
    assert!(attached.make_unmade_chat());
    assert!(!attached.chat_unmade());
    assert_eq!(attached.take_first_turn_accepted(), None);
    attached.composer.set_text("Read the attached file");
    assert!(attached.send_composer());
    accept(&mut attached);
    assert_eq!(
        attached.take_first_turn_accepted(),
        Some(FirstTurn {
            chat,
            opening: "Read the attached file".into()
        }),
        "the message after it is the first one"
    );
}

/// **A creation the service refuses and a send that fails say nothing.** The
/// message comes back to the composer; sent again and accepted, it is the
/// first one, with its words.
#[test]
fn a_refused_creation_and_a_failed_send_say_nothing() {
    let (mut surface, commands, _updates) = unmade_claude_chat();
    while commands.try_recv().is_ok() {}
    let chat = surface.shown_chat_id().unwrap();
    surface.composer.set_text("Plan the launch");
    assert!(surface.send_composer());
    while commands.try_recv().is_ok() {}
    surface.apply_update(Update::CreateFailed(chat, failure()));
    surface.apply_update(Update::SendFailed(failure()));
    assert_eq!(surface.take_first_turn_accepted(), None);
    assert_eq!(surface.composer.text(), "Plan the launch", "it is back");

    assert!(surface.send_composer());
    accept(&mut surface);
    assert_eq!(
        surface.take_first_turn_accepted(),
        Some(FirstTurn {
            chat,
            opening: "Plan the launch".into()
        })
    );
}

/// **Only the chat that was started here, while it is the one on screen.**
/// A tab switched to another chat before anything was sent is answering for
/// that chat, which nobody is waiting on.
#[test]
fn another_chat_on_screen_is_not_the_one_awaited() {
    let (mut surface, commands, _updates) = unmade_claude_chat();
    while commands.try_recv().is_ok() {}
    let awaited = surface.shown_chat_id().unwrap();
    let other = transcript();
    assert_ne!(other.chat.id, awaited);
    surface.transcript = Some(other);
    surface.unmade_chat = None;
    surface.composer.set_text("A message in an older chat");
    assert!(surface.send_composer());
    accept(&mut surface);
    assert_eq!(surface.take_first_turn_accepted(), None);
}
