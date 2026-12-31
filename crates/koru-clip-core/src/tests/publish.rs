// SPDX-License-Identifier: MPL-2.0

//! The publication against a Store fake that **blocks as the real client
//! blocks**: every call holds its caller's thread until the test lets it go,
//! so a caller that ran the Store on a thread meant to answer somebody would
//! hang in a test and not in a browser (TECHNICAL §20).

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};

use super::capture;
use crate::contract::{Cause, Code};
use crate::publish::{self, Answer, Entry, Failure, Listing, Outcome, Store};

/// One recorded import: the workspace and the entries, in order. The port has
/// no other import, so every one was sent with `together`.
type Sent = (WorkspaceId, Vec<Entry>);

type Answers = Box<dyn Fn(&[Entry]) -> Result<Vec<Answer>, Failure> + Send + Sync>;

struct BlockingStore {
    together: bool,
    listing: Listing,
    answers: Answers,
    sent: Arc<Mutex<Vec<Sent>>>,
    /// Each call waits here for the test's go-ahead, as a request waits on a
    /// socket.
    gate: Mutex<Receiver<()>>,
}

impl BlockingStore {
    fn new(listing: Listing) -> (Self, Sender<()>, Arc<Mutex<Vec<Sent>>>) {
        let (open, gate) = mpsc::channel();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let store = Self {
            together: true,
            listing,
            answers: Box::new(|entries| Ok(vec![Answer::Stored; entries.len()])),
            sent: Arc::clone(&sent),
            gate: Mutex::new(gate),
        };
        (store, open, sent)
    }

    fn block(&self) {
        self.gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .expect("the test never let the call through");
    }
}

impl Store for BlockingStore {
    fn imports_together(&self) -> Result<bool, Failure> {
        self.block();
        Ok(self.together)
    }

    fn listing(&self, _: WorkspaceId, _: DocumentId) -> Result<Listing, Failure> {
        self.block();
        Ok(self.listing)
    }

    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
    ) -> Result<Vec<Answer>, Failure> {
        self.block();
        let answers = (self.answers)(&entries);
        self.sent.lock().unwrap().push((workspace, entries));
        answers
    }
}

/// Publish on a worker, letting each Store call through in turn; checks the
/// publication is still waiting before each one is released.
fn publish_with(store: BlockingStore, open: Sender<()>, calls: usize) -> Outcome {
    let workspace = WorkspaceId::new();
    publish_into(store, open, calls, workspace)
}

fn publish_into(
    store: BlockingStore,
    open: Sender<()>,
    calls: usize,
    workspace: WorkspaceId,
) -> Outcome {
    let (done, finished) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let capture = capture(
            "Words.\n\n![p](koru-clip:0)\n",
            &[(0, "https://example.org/p")],
            1,
        );
        done.send(publish::publish(&store, workspace, &capture, "Web clips"))
            .unwrap();
    });
    for _ in 0..calls {
        assert!(
            finished.recv_timeout(Duration::from_millis(50)).is_err(),
            "the publication answered before the Store did"
        );
        open.send(()).unwrap();
    }
    let outcome = finished
        .recv_timeout(Duration::from_secs(10))
        .expect("the publication answered");
    worker.join().unwrap();
    outcome
}

/// The first save into a workspace: Web clips and the clip in **one**
/// request, with `together`, Web clips at the end of the top level (R7) and
/// the clip under it at index 0.
#[test]
fn the_first_clip_and_web_clips_are_sent_as_one_call() {
    let (store, open, sent) = BlockingStore::new(Listing::NotListed);
    let workspace = WorkspaceId::new();
    let outcome = publish_into(store, open, 3, workspace);
    assert_eq!(
        outcome,
        Outcome::Saved {
            pictures_total: 1,
            pictures_missing: 1
        }
    );
    let sent = sent.lock().unwrap();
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

/// Web clips already listed: the clip alone, still with `together` — the
/// Store applies row S4 only in that mode.
#[test]
fn a_clip_alone_is_still_sent_with_together() {
    let (store, open, sent) = BlockingStore::new(Listing::Listed);
    let outcome = publish_with(store, open, 3);
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1.len(),
        1,
        "Web clips is not sent, created or touched"
    );
}

/// A listed Web clips answers `document_exists` and is left alone (D36):
/// the clip's own answer decides.
#[test]
fn a_parent_that_exists_does_not_fail_the_clip() {
    let (mut store, open, _) = BlockingStore::new(Listing::NotListed);
    store.answers = Box::new(|_| {
        Ok(vec![
            Answer::Refused("document_exists".into()),
            Answer::Stored,
        ])
    });
    assert!(matches!(
        publish_with(store, open, 3),
        Outcome::Saved { .. }
    ));
}

/// Nothing this increment cannot prove becomes **Saved**: the clip's id
/// already there is `unconfirmed` until the read-back (Increment 4).
#[test]
fn the_clip_already_there_is_unconfirmed_not_saved() {
    let (mut store, open, _) = BlockingStore::new(Listing::Listed);
    store.answers = Box::new(|_| Ok(vec![Answer::Refused("document_exists".into())]));
    assert_eq!(
        publish_with(store, open, 3),
        Outcome::Failed {
            code: Code::Unconfirmed,
            cause: None
        }
    );
}

#[test]
fn a_refusal_with_a_code_is_write_failed_never_unavailable() {
    let (mut store, open, _) = BlockingStore::new(Listing::Listed);
    store.answers = Box::new(|_| Ok(vec![Answer::Refused("storage_failed".into())]));
    assert_eq!(
        publish_with(store, open, 3),
        Outcome::Failed {
            code: Code::WriteFailed,
            cause: Some(Cause::Store)
        }
    );
}

/// Sent and not answered: `unconfirmed`, and the helper does not send again.
#[test]
fn no_answer_after_sending_is_unconfirmed_and_sent_once() {
    let (mut store, open, sent) = BlockingStore::new(Listing::Listed);
    store.answers = Box::new(|_| Err(Failure::MayHaveBeenSent));
    assert_eq!(
        publish_with(store, open, 3),
        Outcome::Failed {
            code: Code::Unconfirmed,
            cause: None
        }
    );
    assert_eq!(sent.lock().unwrap().len(), 1);
}

/// A Store that would ignore `together` is not asked at all.
#[test]
fn a_store_without_together_is_sent_nothing() {
    let (mut store, open, sent) = BlockingStore::new(Listing::NotListed);
    store.together = false;
    assert_eq!(
        publish_with(store, open, 1),
        Outcome::Failed {
            code: Code::KoruUnavailable,
            cause: None
        }
    );
    assert!(sent.lock().unwrap().is_empty());
}

/// Generation 0 in Trash: nothing is sent until the generation search
/// (Increment 5) can step past it.
#[test]
fn web_clips_in_trash_sends_nothing_in_this_increment() {
    let (store, open, sent) = BlockingStore::new(Listing::InTrash);
    assert_eq!(
        publish_with(store, open, 2),
        Outcome::Failed {
            code: Code::Unconfirmed,
            cause: None
        }
    );
    assert!(sent.lock().unwrap().is_empty());
}
