// SPDX-License-Identifier: MPL-2.0

//! The facts, decoded from real list bytes, and the verified read through
//! the real client.

use std::time::{Duration, Instant};

use clip::lookup::{Destination, Facts, Held, HeldBefore, Lookup, Row};
use koru_core::ids::{DocumentId, WorkspaceId};

use super::{Placed, Reader, StoreFacts};
use crate::fake_koru::FakeKoru;

fn far() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

fn placed(workspaces: &[(WorkspaceId, u128)]) -> Vec<Placed> {
    workspaces
        .iter()
        .map(|(workspace, profile)| Placed {
            workspace: *workspace,
            profile: uuid::Uuid::from_u128(*profile),
        })
        .collect()
}

#[test]
fn held_in_trash_by_an_ancestor_and_once_held_are_read_from_the_list_bytes() {
    let d = WorkspaceId::new();
    let koru = FakeKoru::new(&[d]);
    let (folder, clip, gone) = (DocumentId::new(), DocumentId::new(), DocumentId::new());
    koru.publish(d, folder, None);
    koru.publish(d, clip, Some(folder));
    koru.publish(d, gone, None);
    koru.remove(d, gone);
    let facts = StoreFacts::new(&koru, placed(&[(d, 1)]));
    let list = facts.list(d).unwrap();
    assert_eq!(list.held(clip), Held::Yes { in_trash: false });
    assert_eq!(list.held(gone), Held::No);
    assert_eq!(list.held_before(gone), HeldBefore::Yes);
    assert_eq!(list.held_before(DocumentId::new()), HeldBefore::No);
    koru.trash(d, folder);
    let list = facts.list(d).unwrap();
    assert_eq!(list.held(clip), Held::Yes { in_trash: true });
}

#[test]
fn a_purge_event_in_a_system_document_is_removed_for_good() {
    let d = WorkspaceId::new();
    let koru = FakeKoru::new(&[d]);
    let clip = DocumentId::new();
    koru.purge(d, clip);
    // A system entry whose body has not arrived holds no evidence.
    koru.edit(d, |list| {
        list.add_document(
            crate::fake_koru::store_document(DocumentId::new()),
            "",
            "koru-system",
            None,
        )
        .unwrap();
    });
    let facts = StoreFacts::new(&koru, placed(&[(d, 1)]));
    let list = facts.list(d).unwrap();
    assert!(list.purged(clip));
    assert!(!list.purged(DocumentId::new()));
    assert_eq!(facts.system_reads(), 2);
    assert_eq!(
        Lookup::new(&facts, far()).row(clip, Destination::Known(d), true),
        Row::RemovedForGood
    );
}

/// PLAN, final review check 2, at the adapter: a list holding a change that
/// is accepted and not yet written comes without the durable sequence. It
/// settles nothing (row 9); once flushed, the same change settles it.
#[test]
fn a_list_without_the_durable_sequence_settles_nothing_until_flushed() {
    let d = WorkspaceId::new();
    let koru = FakeKoru::new(&[d]);
    let clip = DocumentId::new();
    koru.publish(d, clip, None);
    koru.queued.borrow_mut().insert(d);
    let facts = StoreFacts::new(&koru, placed(&[(d, 1)]));
    assert_eq!(
        Lookup::new(&facts, far()).row(clip, Destination::Known(d), true),
        Row::NotAFact
    );
    koru.queued.borrow_mut().clear();
    assert_eq!(
        Lookup::new(&facts, far()).row(clip, Destination::Known(d), true),
        Row::Held { workspace: d }
    );
}

#[test]
fn the_profile_is_the_other_workspaces_listed_under_the_same_one() {
    let (a, b, c) = (WorkspaceId::new(), WorkspaceId::new(), WorkspaceId::new());
    let koru = FakeKoru::new(&[a, b, c]);
    let facts = StoreFacts::new(&koru, placed(&[(a, 1), (b, 1), (c, 2)]));
    assert_eq!(facts.profile_of(a), vec![b]);
    assert_eq!(facts.profile_of(c), Vec::<WorkspaceId>::new());
}

/// The real client's verified read: a snapshot served without the durable
/// sequence header is not a fact; with it, the bytes are.
#[test]
fn the_client_reads_a_list_only_with_its_durable_sequence() {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for header in ["", "x-koru-document-seq: 7\r\n"] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let read = stream.read(&mut chunk).unwrap();
                request.extend_from_slice(&chunk[..read]);
            }
            assert!(String::from_utf8_lossy(&request).contains("/snapshot/"));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\n{header}Content-Length: 3\r\nConnection: close\r\n\r\nabc"
            )
            .unwrap();
        }
    });
    let client = koru_store_client::Client::new(koru_store_client::Discovery {
        port,
        token: "t".into(),
        expires_at_millis: i64::MAX,
    });
    let (workspace, document) = (WorkspaceId::new(), DocumentId::new());
    assert!(Reader::verified(&client, workspace, document).is_err());
    assert_eq!(
        Reader::verified(&client, workspace, document).unwrap(),
        Some(b"abc".to_vec())
    );
    server.join().unwrap();
}
