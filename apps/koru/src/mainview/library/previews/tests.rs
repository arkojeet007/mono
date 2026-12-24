// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_store_wire::previews::PreviewNode;

fn preview(document: DocumentId, revision: &str) -> DocumentPreview {
    DocumentPreview {
        document: koru_store_core::ids::DocumentId::from_uuid(document.as_uuid()),
        revision: revision.into(),
        modified_at: 1,
        nodes: vec![PreviewNode {
            depth: 1,
            kind: "paragraph".into(),
            text: "Passport".into(),
            heading: None,
            list_style: None,
            done: false,
            blob: None,
            mime: None,
            place: None,
        }],
    }
}

/// A request standing in for the worker: the test answers it.
fn in_flight(previews: &mut LibraryPreviews, asked: &[DocumentId]) -> mpsc::Sender<Answer> {
    let (send, receive) = mpsc::channel();
    for d in asked {
        previews.asked.insert(*d);
    }
    previews.inflight = Some((receive, Instant::now(), asked.len()));
    send
}

/// **One request in flight**: what is wanted meanwhile waits for it; an
/// answer lands in the cache, a revision that did not move is no change,
/// and a refresh lets the next want ask again.
#[test]
fn wants_queue_behind_the_request_and_a_still_revision_is_no_change() {
    let mut previews = LibraryPreviews::default();
    let (a, b) = (DocumentId::new(), DocumentId::new());
    assert!(!previews.want(&[a]), "no client, no request");
    assert!(previews.asked.is_empty(), "and nothing marked asked");

    let answer = in_flight(&mut previews, &[a]);
    assert!(!previews.want(&[a, b]), "out already: b waits");
    assert_eq!(previews.queued, vec![b], "a is not asked twice");

    answer
        .send(Ok(PreviewResponse {
            previews: vec![preview(a, "r1")],
            projected: true,
        }))
        .unwrap();
    assert!(previews.poll(), "a's preview arrived");
    assert_eq!(previews.get(a).unwrap().revision, "r1");
    assert!(previews.queued.is_empty(), "the queue was sent on");

    let answer = in_flight(&mut previews, &[a]);
    answer
        .send(Ok(PreviewResponse {
            previews: vec![preview(a, "r1")],
            projected: true,
        }))
        .unwrap();
    assert!(!previews.poll(), "the same revision is no change");

    previews.refresh();
    assert!(previews.asked.is_empty());
}

/// **No read model, no waiting**: a store that has none says so once and is
/// not asked again.
#[test]
fn a_store_without_a_read_model_is_not_asked_again() {
    let mut previews = LibraryPreviews::default();
    let a = DocumentId::new();
    let answer = in_flight(&mut previews, &[a]);
    answer
        .send(Ok(PreviewResponse {
            previews: Vec::new(),
            projected: false,
        }))
        .unwrap();
    previews.poll();
    previews.refresh();
    let _ = in_flight(&mut previews, &[]);
    previews.inflight = None;
    assert!(!previews.want(&[a]));
    assert!(previews.queued.is_empty());
}
