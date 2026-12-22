// SPDX-License-Identifier: MPL-2.0
use super::*;

fn page(body: &str) -> WorkspaceDoc {
    let bytes = koru_import_markdown::document_snapshot(
        koru_core::WorkspaceId::new(),
        "Private role title",
        body,
    )
    .unwrap();
    WorkspaceDoc::from_snapshot(&bytes).unwrap()
}

#[test]
fn profile_only_shows_a_short_excerpt_under_the_role_title() {
    assert_eq!(excerpt(&page("")), None);
    assert_eq!(
        excerpt(&page("Review my specs.\n\nAsk before posting.")),
        Some("Review my specs. Ask before posting.".into())
    );
    let long = excerpt(&page(&"猫".repeat(400))).unwrap();
    assert_eq!(long, format!("{}…", "猫".repeat(180)));
}

#[test]
fn switching_members_drops_late_profile_reads_and_does_not_poll_the_store() {
    let (link, queue, _) = BotsLink::test_pair();
    let a = BotId::mint();
    let b = BotId::mint();
    let mut read = Read::default();
    assert!(read.pass(&link, a, 1));
    let Command::Profile { reply: old, .. } = queue.try_recv().unwrap() else {
        panic!()
    };
    assert!(read.pass(&link, b, 1));
    let Command::Profile { bot, reply } = queue.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(bot, b);
    assert!(old.send(None).is_err());
    let saved = crate::bots::tests::bot(b, WorkspaceId::new(), "B", false);
    assert!(reply.send(Some(Details::from_bot(&saved))).is_ok());
    assert!(read.pass(&link, b, 1));
    assert!(read.get(a).is_none());
    assert!(read.get(b).is_some());
    assert!(!read.pass(&link, b, 1));
    assert!(queue.try_recv().is_err());
    assert!(read.pass(&link, b, 2));
    assert!(read.get(b).is_none());
}
