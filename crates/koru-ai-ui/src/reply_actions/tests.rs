// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::bot_presentation::tests::bot_surface;
use crate::reader::Reader;

#[test]
fn bot_details_shares_the_side_actions_and_its_tooltip_hit_target() {
    let (mut surface, reply, _) = bot_surface();
    surface.set_viewport(Rect::new(0.0, 0.0, 1220.0, 720.0));
    let area = surface.conversation_rect();
    surface.rebuild_messages(area.w);
    let index = surface
        .message_layouts
        .iter()
        .position(|m| m.id == Some(reply))
        .unwrap();
    surface.response_message_hover = Some(index);
    let message = &surface.message_layouts[index];
    let actions: Vec<_> = surface.reply_actions(message).collect();
    assert_eq!(
        actions,
        [
            ReplyAction::Copy,
            ReplyAction::Reply,
            ReplyAction::Forward,
            ReplyAction::Store,
            ReplyAction::Link,
            ReplyAction::Details
        ]
    );
    let card = message_card(
        area,
        area.y + message.top,
        surface.shown_message_height(message),
        message,
    );
    let rects: Vec<_> = actions
        .iter()
        .enumerate()
        .map(|(slot, _)| surface.reply_action_rect(message, card, slot))
        .collect();
    assert!(message.side_actions);
    assert!(rects[0].x > card.x + card.w);
    assert!(rects.last().unwrap().x + ACTION_H <= area.x + area.w);
    assert_eq!(rects[0].y + ACTION_H, card.y + card.h);
    let gutter = (card.x + card.w + 1., rects[0].y + 1.);
    assert_eq!(
        surface.response_message_hover_at(gutter.0, gutter.1, Some(index)),
        Some(index)
    );
    assert!(
        surface
            .response_action_hover_at(gutter.0, gutter.1)
            .is_none()
    );
    for (slot, action) in actions.iter().enumerate() {
        let at = rects[slot];
        assert_eq!(at.y, rects[0].y);
        if slot > 0 {
            assert!(rects[slot - 1].x + rects[slot - 1].w < at.x);
        }
        let point = (at.x + at.w * 0.5, at.y + at.h * 0.5);
        let hint = surface.reply_tooltip_at(point.0, point.1).unwrap();
        assert_eq!(hint.label, t(surface.lang, action.words()));
        assert_eq!(hint.anchor, at);
        assert_eq!(
            surface.response_action_hover_at(point.0, point.1),
            Some((index, *action))
        );
    }
    let anchor = surface.bot_work_anchor(reply).unwrap();
    assert_eq!(anchor, *rects.last().unwrap());
    assert!(surface.mouse_down(anchor.x + 1.0, anchor.y + 1.0));
    assert!(surface.bot_work_open());
    surface.close_bot_work();
    surface.focus_work(work_view::WorkHit::Header(reply));
    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty()));
    assert!(surface.bot_work_open());
}

#[test]
fn copying_quoting_or_forwarding_a_reply_does_not_address_its_mentions() {
    let (mut surface, reply, _) = bot_surface();
    let area = surface.conversation_rect();
    surface.rebuild_messages(area.w);
    let index = surface
        .message_layouts
        .iter()
        .position(|m| m.id == Some(reply))
        .unwrap();
    surface.response_message_hover = Some(index);
    surface.message_layouts[index].markdown = format!(
        "Hi [[{}]]",
        koru_link::bot_link(uuid::Uuid::new_v4(), "Tres")
    );
    let message = &surface.message_layouts[index];
    let card = message_card(
        area,
        area.y + message.top,
        surface.shown_message_height(message),
        message,
    );
    for slot in 0..3 {
        let at = surface.reply_action_rect(message, card, slot);
        let action = surface.response_action_at(at.x + 1., at.y + 1.).unwrap();
        match action {
            ResponseAction::Copy(text)
            | ResponseAction::Reply(text)
            | ResponseAction::Forward(text) => {
                assert_eq!(text, "Hi @Tres");
            }
            _ => panic!("expected a text action"),
        }
    }
}

#[test]
fn narrow_bot_reply_keeps_a_reachable_row_below_the_bubble() {
    let (mut surface, reply, _) = bot_surface();
    let area = Rect::new(0., 0., 280., 640.);
    surface.rebuild_messages(area.w);
    let message = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(reply))
        .unwrap();
    assert!(!message.side_actions);
    let card = message_card(area, 0., surface.shown_message_height(message), message);
    let copy = surface.reply_action_rect(message, card, 0);
    assert!(copy.y >= message.padding_y() + message_content_height(message));
    assert!(copy.x + ACTION_H <= area.w);
}

#[test]
fn legacy_bot_refuses_branch_commands_but_ordinary_chat_still_branches() {
    let (mut surface, reply, _) = bot_surface();
    let chat = surface.current_chat_id().unwrap();
    let (reader, commands, _) = Reader::test_pair();
    surface.reader = Some(reader);
    let request = BranchChatRequest {
        branch_chat_id: ChatId::new(),
        through_message_id: reply,
        title: "branch".into(),
    };
    assert!(!surface.perform_response_action(ResponseAction::Branch(reply)));
    assert!(!surface.owned_admits(&Command::Branch(chat, request.clone())));
    assert!(!surface.queue_command(Command::Branch(chat, request.clone())));
    assert!(commands.try_recv().is_err());
    surface.owned = None;
    surface.working_bot = None;
    assert!(!surface.bot_chat_flow());
    let area = surface.conversation_rect();
    surface.rebuild_messages(area.w);
    let message = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(reply))
        .unwrap();
    assert_eq!(
        surface.reply_actions(message).collect::<Vec<_>>(),
        [
            ReplyAction::Copy,
            ReplyAction::Reply,
            ReplyAction::Forward,
            ReplyAction::Branch,
            ReplyAction::Store,
            ReplyAction::Link
        ]
    );
    assert!(surface.queue_command(Command::Branch(chat, request)));
    assert!(matches!(commands.try_recv().unwrap(), Command::Branch(id, _) if id == chat));
}

#[test]
fn native_actions_keep_capability_limits_and_observer_only_has_details() {
    let (mut surface, reply, _) = bot_surface();
    let (native, _, _) = crate::managed_surface::tests::surface();
    surface.managed = native.managed;
    let area = surface.conversation_rect();
    surface.rebuild_messages(area.w);
    let message = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(reply))
        .unwrap();
    assert_eq!(
        surface.reply_actions(message).collect::<Vec<_>>(),
        [
            ReplyAction::Copy,
            ReplyAction::Reply,
            ReplyAction::Forward,
            ReplyAction::Details
        ]
    );
    // A published Bot reply in the engine's history saves as a document;
    // its layout block ids are still no link target.
    surface.managed.as_mut().unwrap().messages.insert(
        9,
        koru_ai_wire::bot_threads::Message {
            workspace: None,
            sender_info: None,
            published_reply: false,
            id: reply.as_uuid(),
            sequence: 9,
            sender: "bot:synthetic".into(),
            kind: "words".into(),
            content: koru_ai_wire::bot_threads::Content {
                body: "Done.".into(),
                attachments: vec![],
                references: vec![],
                in_reply_to: None,
                deadline_ms: None,
                reply_to: "thread".into(),
            },
            created_at_ms: 1,
        },
    );
    let message = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(reply))
        .unwrap();
    assert_eq!(
        surface.reply_actions(message).collect::<Vec<_>>(),
        [
            ReplyAction::Copy,
            ReplyAction::Reply,
            ReplyAction::Forward,
            ReplyAction::Store,
            ReplyAction::Details
        ]
    );
    let state = surface.managed.as_mut().unwrap();
    state.snapshot.joined = false;
    state.snapshot.origin = Some(koru_ai_wire::bot_threads::Origin {
        thread: ChatId::new(),
        bot: uuid::Uuid::new_v4(),
        name: "CFO".into(),
        title: "Main".into(),
        main: true,
    });
    assert!(surface.observing_bot_thread());
    let message = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(reply))
        .unwrap();
    assert_eq!(
        surface.reply_actions(message).collect::<Vec<_>>(),
        [ReplyAction::Details]
    );
}

#[test]
fn retry_has_its_own_localized_tooltip_and_never_takes_the_branch_label() {
    let mut surface = ChatSurface::new();
    let (reply, _) = crate::work_view::tests::finished(&mut surface);
    surface
        .transcript
        .as_mut()
        .unwrap()
        .messages
        .iter_mut()
        .find(|m| m.id == reply)
        .unwrap()
        .state = MessageState::Failed;
    let area = surface.conversation_rect();
    surface.rebuild_messages(area.w);
    let index = surface
        .message_layouts
        .iter()
        .position(|m| m.id == Some(reply))
        .unwrap();
    surface.response_message_hover = Some(index);
    let message = &surface.message_layouts[index];
    assert_eq!(
        surface.reply_actions(message).collect::<Vec<_>>(),
        [ReplyAction::Retry]
    );
    let card = message_card(
        area,
        area.y + message.top,
        surface.shown_message_height(message),
        message,
    );
    let at = surface.reply_action_rect(message, card, 0);
    assert_eq!(
        surface
            .reply_tooltip_at(at.x + 1.0, at.y + 1.0)
            .unwrap()
            .label,
        "Retry reply"
    );
}

/// **Reply and Forward** (2026-11-30): on the agent's reply and on the
/// person's own message, the person's beside its card on the left; Reply
/// puts the message in a bar at the composer's top, which a send turns into
/// the message's first quote — a reply's opening words; Forward asks the
/// host where to, and a forward handed to a chat is its bar, sent whole.
#[test]
fn reply_and_forward_quote_the_message_in_the_bar_then_in_the_send() {
    let (mut surface, reply, _) = bot_surface();
    let area = surface.conversation_rect();
    surface.rebuild_messages(area.w);
    let message = surface
        .message_layouts
        .iter()
        .find(|m| m.id == Some(reply))
        .unwrap();
    let actions: Vec<_> = surface.reply_actions(message).collect();
    assert!(actions.contains(&ReplyAction::Reply) && actions.contains(&ReplyAction::Forward));
    if let Some(own) = surface
        .message_layouts
        .iter()
        .find(|m| m.role == ChatRole::User && m.id.is_some())
    {
        let actions: Vec<_> = surface.reply_actions(own).collect();
        // Copy, Reply and Forward: the person's own words copy too.
        assert_eq!(
            actions,
            [ReplyAction::Copy, ReplyAction::Reply, ReplyAction::Forward]
        );
        let card = message_card(
            area,
            area.y + own.top,
            surface.shown_message_height(own),
            own,
        );
        let last = surface.reply_action_rect(own, card, 1);
        assert!(last.x + last.w <= card.x, "to the left of the card");
    }

    let long = format!("{} end", "word ".repeat(100));
    assert!(surface.perform_response_action(ResponseAction::Reply(long.clone())));
    assert!(surface.quoted_here().is_some());
    assert!(surface.quote_band() > 0.0);
    let passage = surface.quoted_here().unwrap().passage();
    assert!(
        passage.ends_with('\u{2026}') && passage.chars().count() <= 281,
        "a short quote"
    );
    surface.fold_quoted_into_composer();
    assert!(surface.quoted_here().is_none());
    let sent = surface.composer.message().markdown;
    assert!(sent.trim_start().starts_with("> word"), "{sent}");

    assert!(surface.perform_response_action(ResponseAction::Forward("The whole answer".into())));
    assert_eq!(
        surface.take_forward_request().as_deref(),
        Some("The whole answer")
    );
    assert_eq!(surface.take_forward_request(), None);
    surface.composer.stash();
    surface.forward_here(None, "The whole answer".into());
    assert!(
        surface.composer_has_content(),
        "a forward alone can be sent"
    );
    surface.fold_quoted_into_composer();
    assert_eq!(
        surface.composer.message().markdown.trim(),
        "> The whole answer"
    );
}
