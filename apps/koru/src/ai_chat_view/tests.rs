// SPDX-License-Identifier: MPL-2.0

use super::*;

fn origin() -> PassageOrigin {
    PassageOrigin {
        workspace: koru_core::WorkspaceId::new(),
        document: koru_core::DocumentId::new(),
        node: koru_core::NodeId::new(),
    }
}

fn held(origin: PassageOrigin) -> Option<Box<HeldOrigin>> {
    Some(Box::new(HeldOrigin { origin, chat: None }))
}

fn first(chat: ChatId, opening: &str) -> koru_ai_ui::FirstTurn {
    koru_ai_ui::FirstTurn {
        chat,
        opening: opening.into(),
    }
}

/// **The link is owed once, to the chat the tab opened for**: nothing while
/// the surface is still booting, nothing while nothing was sent, and the
/// origin with the accepted message exactly once.
#[test]
fn the_origin_is_handed_over_once_with_the_first_accepted_message() {
    let from = origin();
    let mut waiting = held(from);
    let chat = ChatId::new();

    assert_eq!(origin_link(&mut waiting, None, || None), None, "booting");
    assert!(waiting.is_some());
    assert_eq!(origin_link(&mut waiting, Some(chat), || None), None);
    assert!(waiting.is_some(), "typed and not sent keeps the origin");

    let link = origin_link(&mut waiting, Some(chat), || {
        Some(first(chat, "Is this priced right?"))
    });
    assert_eq!(link, Some((from, first(chat, "Is this priced right?"))));
    assert!(waiting.is_none());
    assert_eq!(
        origin_link(&mut waiting, Some(chat), || Some(first(chat, "again"))),
        None,
        "a second message owes nothing"
    );
}

/// **A tab switched to another chat before anything was sent forgets the
/// paragraph**: what is sent from it afterwards is not about that paragraph,
/// and the first message of the other chat is not taken on its behalf.
#[test]
fn switching_the_tab_to_another_chat_drops_the_origin() {
    let mut waiting = held(origin());
    let (opened_for, other) = (ChatId::new(), ChatId::new());
    assert_eq!(origin_link(&mut waiting, Some(opened_for), || None), None);

    let mut asked = false;
    let link = origin_link(&mut waiting, Some(other), || {
        asked = true;
        Some(first(other, "Something else"))
    });
    assert_eq!(link, None);
    assert!(waiting.is_none());
    assert!(!asked, "the other chat's first message is left where it is");
}

/// An acceptance the surface reports for a chat other than the one the
/// origin is bound to links nothing and keeps the origin.
#[test]
fn an_acceptance_for_another_chat_links_nothing() {
    let mut waiting = held(origin());
    let (opened_for, other) = (ChatId::new(), ChatId::new());
    assert_eq!(
        origin_link(&mut waiting, Some(opened_for), || Some(first(other, "x"))),
        None
    );
    assert!(waiting.is_some());
}
