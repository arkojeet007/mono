// SPDX-License-Identifier: MPL-2.0

//! The publication and its read-back, against the Store fake. The first test
//! runs it gated, so every Store call holds the publishing thread as the real
//! client does (TECHNICAL §20).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use koru_core::ids::{WorkspaceId, web_clips_document_id};

use super::capture;
use super::fake::{FakeStore, State, stores_everything};
use crate::assembly::Capture;
use crate::contract::{Cause, Code};
use crate::lookup::Lookup;
use crate::publish::{self, Answer, Failure, Outcome, STORE_CALL};

fn a_capture() -> Capture {
    capture(
        "Words.\n\n![p](koru-clip:0)\n",
        &[(0, "https://example.org/p")],
        1,
    )
}

fn publish_into(store: &FakeStore, workspace: WorkspaceId, capture: &Capture) -> Outcome {
    let lists = Lookup::new(store, Instant::now() + STORE_CALL);
    publish::publish(store, store, &lists, workspace, capture, "Web clips")
}

fn one_workspace() -> (FakeStore, WorkspaceId) {
    let workspace = WorkspaceId::new();
    (
        FakeStore::new(State::with_workspaces(&[workspace])),
        workspace,
    )
}

fn clip_id(capture: &Capture) -> koru_core::ids::DocumentId {
    koru_core::ids::DocumentId::from_uuid(capture.begin.clip_id)
}

fn unconfirmed() -> Outcome {
    Outcome::Failed {
        code: Code::Unconfirmed,
        cause: None,
    }
}

/// The first save into a workspace: Web clips and the clip in **one**
/// request, with `together`, Web clips at the end of the top level (R7) and
/// the clip under it at index 0. Run on a worker against the gated fake:
/// it cannot answer before the Store has.
#[test]
fn the_first_clip_and_web_clips_are_sent_as_one_call() {
    let workspace = WorkspaceId::new();
    let (done, finished) = mpsc::channel();
    let (open_tx, open_rx) = mpsc::channel::<mpsc::Sender<()>>();
    let worker = std::thread::spawn(move || {
        let (store, open) = FakeStore::gated(State::with_workspaces(&[workspace]));
        open_tx.send(open).unwrap();
        let outcome = publish_into(&store, workspace, &a_capture());
        done.send((outcome, store.sent.take())).unwrap();
    });
    let open = open_rx.recv().unwrap();
    let mut released = 0;
    let (outcome, sent) = loop {
        if let Ok(answer) = finished.recv_timeout(Duration::from_millis(50)) {
            break answer;
        }
        open.send(()).unwrap();
        released += 1;
        assert!(released < 20, "the publication never answered");
    };
    worker.join().unwrap();
    // `imports_together`, `D`'s list, the import.
    assert_eq!(released, 3, "answered before the Store did");
    assert_eq!(
        outcome,
        Outcome::Saved {
            pictures_total: 1,
            pictures_missing: 1
        }
    );
    assert_eq!(sent.len(), 1, "one request, not one a page");
    let (to, entries) = &sent[0];
    assert_eq!(*to, workspace);
    let web_clips = web_clips_document_id(workspace, 0);
    assert_eq!(entries.len(), 2);
    assert_eq!(
        (entries[0].page.id, entries[0].parent, entries[0].index),
        (web_clips, None, None)
    );
    assert_eq!(entries[0].page.title, "Web clips");
    assert_eq!(
        (entries[1].parent, entries[1].index),
        (Some(web_clips), Some(0))
    );
}

/// Web clips already listed: the clip alone, still with `together`, the
/// Store applies row S4 only in that mode.
#[test]
fn a_clip_alone_is_still_sent_with_together() {
    let (store, workspace) = one_workspace();
    store
        .state
        .borrow_mut()
        .publish(workspace, web_clips_document_id(workspace, 0), None);
    let outcome = publish_into(&store, workspace, &a_capture());
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    let sent = store.sent.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1.len(),
        1,
        "Web clips is not sent, created or touched"
    );
}

/// The import carries one 30-second budget, set when it is sent (R11).
#[test]
fn the_import_carries_one_thirty_second_budget() {
    let (store, workspace) = one_workspace();
    let before = Instant::now();
    publish_into(&store, workspace, &a_capture());
    let deadline = store.deadlines.borrow()[0];
    assert!(deadline >= before + STORE_CALL && deadline <= Instant::now() + STORE_CALL);
}

/// A listed Web clips answers `document_exists` and is left alone (D36):
/// the clip's own answer decides.
#[test]
fn a_parent_that_exists_does_not_fail_the_clip() {
    let (mut store, workspace) = one_workspace();
    store.importer = Box::new(|_, _, _| {
        Ok(vec![
            Answer::Refused("document_exists".into()),
            Answer::Stored,
        ])
    });
    assert!(matches!(
        publish_into(&store, workspace, &a_capture()),
        Outcome::Saved { .. }
    ));
}

/// TECHNICAL §20, *Lost answer*: the first try stored the clip and its
/// answer was lost. The retry is told `document_exists`, and the read-back
/// finds it listed: `replayed`, with no counts (D30), and nothing written
/// twice.
#[test]
fn the_clip_already_listed_is_replayed_from_the_read_back() {
    let (mut store, workspace) = one_workspace();
    let capture = a_capture();
    publish_into(&store, workspace, &capture);
    store.importer = Box::new(|_, _, entries| {
        Ok(vec![
            Answer::Refused("document_exists".into());
            entries.len()
        ])
    });
    // The retry's own lookup at `hello` would answer row 1; here the Store's
    // refusal is met first, as when the two tries race.
    let outcome = publish::read_back(&store, workspace, clip_id(&capture));
    assert_eq!(outcome, Outcome::Replayed { workspace });
    let again = publish_into(&store, workspace, &capture);
    assert_eq!(again, Outcome::Replayed { workspace });
}

/// TECHNICAL §20, *A moved clip*, between the lookup and the create: the
/// Store says the id exists, and the read-back names the workspace it moved
/// to.
#[test]
fn a_clip_moved_before_the_create_is_replayed_where_it_is_now() {
    let (a, b) = (WorkspaceId::new(), WorkspaceId::new());
    let mut store = FakeStore::new(State::with_workspaces(&[a, b]));
    let capture = a_capture();
    let id = clip_id(&capture);
    store.importer = Box::new(move |state, _, entries| {
        state.publish(b, id, None);
        Ok(vec![
            Answer::Refused("document_exists".into());
            entries.len()
        ])
    });
    assert_eq!(
        publish_into(&store, a, &capture),
        Outcome::Replayed { workspace: b }
    );
    assert_eq!(store.sends(), 1);
}

/// The read-back of a clip in Trash, or removed for good, is `clip_gone`;
/// a refusal is never `koru_unavailable` (TECHNICAL §20, error codes).
#[test]
fn a_read_back_in_trash_or_removed_for_good_is_clip_gone() {
    let (store, workspace) = one_workspace();
    let capture = a_capture();
    let id = clip_id(&capture);
    store.state.borrow_mut().publish(workspace, id, None);
    store.state.borrow_mut().list(workspace).trash(id);
    assert_eq!(
        publish::read_back(&store, workspace, id),
        Outcome::Failed {
            code: Code::ClipGone,
            cause: Some(Cause::Trash)
        }
    );
    {
        let mut state = store.state.borrow_mut();
        state.list(workspace).remove(id);
        state.list(workspace).purged.insert(id);
        state.locations.remove(&id);
    }
    assert_eq!(
        publish::read_back(&store, workspace, id),
        Outcome::Failed {
            code: Code::ClipGone,
            cause: Some(Cause::Removed)
        }
    );
}

/// Rows 5 to 10 in the read-back are `unconfirmed`: the request may be
/// written, and nothing proves it. A location with no list entry included.
#[test]
fn a_read_back_that_finds_no_list_holding_it_is_unconfirmed() {
    let (mut store, workspace) = one_workspace();
    let capture = a_capture();
    let id = clip_id(&capture);
    store.importer = Box::new(move |state, workspace, entries| {
        state.locations.insert(id, workspace);
        Ok(vec![
            Answer::Refused("document_exists".into());
            entries.len()
        ])
    });
    assert_eq!(publish_into(&store, workspace, &capture), unconfirmed());
}

/// The read-back's lists unreadable: row 9 of the read-back column is
/// `unconfirmed`, never `koru_unavailable`: the request may be written.
#[test]
fn a_read_back_that_cannot_read_is_unconfirmed() {
    let (mut store, workspace) = one_workspace();
    store.importer = Box::new(move |state, workspace, entries| {
        state.unreadable.insert(workspace);
        Ok(vec![
            Answer::Refused("document_exists".into());
            entries.len()
        ])
    });
    assert_eq!(publish_into(&store, workspace, &a_capture()), unconfirmed());
}

/// PLAN, Increment 4, retained at sign-off: **the D44 refusal, for the whole
/// pair**. Another workspace's list holds Web clips; the Store refuses the
/// pair whole as `document_exists`. Expected: the read-back, `unconfirmed`,
/// and exactly one send.
#[test]
fn a_d44_refusal_of_the_whole_pair_is_read_back_unconfirmed_after_one_send() {
    let (a, b) = (WorkspaceId::new(), WorkspaceId::new());
    let mut store = FakeStore::new(State::with_workspaces(&[a, b]));
    store
        .state
        .borrow_mut()
        .list(b)
        .hold(web_clips_document_id(a, 0), None);
    store.importer = Box::new(|_, _, entries| {
        Ok(vec![
            Answer::Refused("document_exists".into());
            entries.len()
        ])
    });
    assert_eq!(publish_into(&store, a, &a_capture()), unconfirmed());
    assert_eq!(store.sends(), 1);
    assert_eq!(store.sent.borrow()[0].1.len(), 2, "the pair was asked for");
}

#[test]
fn a_refusal_with_a_code_is_write_failed_never_unavailable() {
    let (mut store, workspace) = one_workspace();
    store.importer = Box::new(|_, _, entries| {
        Ok(vec![
            Answer::Refused("storage_failed".into());
            entries.len()
        ])
    });
    assert_eq!(
        publish_into(&store, workspace, &a_capture()),
        Outcome::Failed {
            code: Code::WriteFailed,
            cause: Some(Cause::Store)
        }
    );
}

/// TECHNICAL §20, *One send*: sent and not answered is `unconfirmed`, and
/// the helper does not send again. The browser's retry is a second attempt,
/// which the Store refuses; once the first is let through, the next contact
/// finds the clip.
#[test]
fn no_answer_after_sending_is_unconfirmed_and_sent_once() {
    let (mut store, workspace) = one_workspace();
    let capture = a_capture();
    store.importer = Box::new(|_, _, _| Err(Failure::MayHaveBeenSent));
    assert_eq!(publish_into(&store, workspace, &capture), unconfirmed());
    assert_eq!(store.sends(), 1);

    // The Store holds the first; the retry is refused, and stays unconfirmed.
    store.importer = Box::new(|_, _, entries| {
        Ok(vec![
            Answer::Refused("document_exists".into());
            entries.len()
        ])
    });
    store
        .state
        .borrow_mut()
        .locations
        .insert(clip_id(&capture), workspace);
    assert_eq!(publish_into(&store, workspace, &capture), unconfirmed());
    assert_eq!(store.sends(), 2);

    // The first is let through: the next contact finds the clip listed.
    store.importer = stores_everything();
    store
        .state
        .borrow_mut()
        .publish(workspace, clip_id(&capture), None);
    let lists = Lookup::new(&store, Instant::now() + STORE_CALL);
    assert_eq!(
        lists.row(
            clip_id(&capture),
            crate::lookup::Destination::Known(workspace),
            true
        ),
        crate::lookup::Row::Held { workspace }
    );
}

/// TECHNICAL §20, *The endpoint moved*: the pinned send sent nothing, and the
/// answer is `koru_unavailable`.
#[test]
fn a_publication_that_was_not_sent_is_koru_unavailable() {
    let (mut store, workspace) = one_workspace();
    store.importer = Box::new(|_, _, _| Err(Failure::NotSent));
    assert_eq!(
        publish_into(&store, workspace, &a_capture()),
        Outcome::Failed {
            code: Code::KoruUnavailable,
            cause: None
        }
    );
}

/// A Store that would ignore `together` is not asked at all.
#[test]
fn a_store_without_together_is_sent_nothing() {
    let (store, workspace) = one_workspace();
    store.state.borrow_mut().together = false;
    assert_eq!(
        publish_into(&store, workspace, &a_capture()),
        Outcome::Failed {
            code: Code::KoruUnavailable,
            cause: None
        }
    );
    assert_eq!(store.sends(), 0);
}

/// `D`'s list cannot be read: whether Web clips is listed is not a fact, so
/// nothing is sent.
#[test]
fn an_unreadable_destination_list_sends_nothing() {
    let (store, workspace) = one_workspace();
    store.state.borrow_mut().unreadable.insert(workspace);
    assert_eq!(
        publish_into(&store, workspace, &a_capture()),
        Outcome::Failed {
            code: Code::KoruUnavailable,
            cause: None
        }
    );
    assert_eq!(store.sends(), 0);
}

/// Generation 0 in Trash: nothing is sent until the generation search
/// (Increment 5) can step past it.
#[test]
fn web_clips_in_trash_sends_nothing_in_this_increment() {
    let (store, workspace) = one_workspace();
    {
        let mut state = store.state.borrow_mut();
        state.publish(workspace, web_clips_document_id(workspace, 0), None);
        state
            .list(workspace)
            .trash(web_clips_document_id(workspace, 0));
    }
    assert_eq!(publish_into(&store, workspace, &a_capture()), unconfirmed());
    assert_eq!(store.sends(), 0);
}
