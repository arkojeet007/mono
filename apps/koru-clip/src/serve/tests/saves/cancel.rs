// SPDX-License-Identifier: MPL-2.0

//! **Cancel** (PLAN Increment 9, S6; TECHNICAL §20 *Cancel*; D16) through
//! `converse` against a Store served over its own routes, each send counted
//! where the Store received it.
//!
//! The line is the one send (step 10). Before it, a `cancel` sends nothing
//! and is answered `cancelled`, and a port lost sends nothing; after it, the
//! Store's answer is the answer. A [`Gated`] Store port lets a test put the
//! browser's move on one side of that line or the other, and
//! [`Browser::settled`](super::port::Browser::settled) makes it a fact that
//! the helper read it there, not a race. The race itself is the last test.

use std::cell::RefCell;
use std::sync::Mutex;

use clip::publish::{Answer, Entry, Failure};

use super::*;
use crate::serve::tests::port::{Browser, Port};
use crate::served_store::RouteStore;

/// The served Store's publication port, with the browser's moves put just
/// before the line (`before`: the capability check, which comes first in
/// the publication) and just after it (`at_send`: the one send, before it
/// leaves for the Store).
struct Gated<'a, B, A> {
    route: RouteStore<'a>,
    browser: RefCell<Browser>,
    before: B,
    at_send: A,
}

impl<B: Fn(&mut Browser), A: Fn(&mut Browser)> Store for Gated<'_, B, A> {
    fn imports_together(&self) -> Result<bool, Failure> {
        (self.before)(&mut self.browser.borrow_mut());
        self.route.imports_together()
    }

    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
        deadline: Instant,
    ) -> Result<Vec<Answer>, Failure> {
        (self.at_send)(&mut self.browser.borrow_mut());
        self.route.import_together(workspace, entries, deadline)
    }
}

fn nothing(_: &mut Browser) {}

/// The helper has read everything sent so far: a cancel among it is heard.
fn settle(browser: &mut Browser) {
    browser.settled();
}

/// The browser closes the port, and the helper has read its end.
fn lose(browser: &mut Browser) {
    browser.close();
    browser.settled();
}

fn first_hello(clip: uuid::Uuid) -> serde_json::Value {
    serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": clip, "recheck": []
    })
}

fn cancel(clip: uuid::Uuid) -> serde_json::Value {
    serde_json::json!({ "type": "cancel", "clip_id": clip })
}

/// One save of `clip` into the served Store's first workspace, the page
/// and `after` on a port the browser keeps open, with the browser's moves
/// at the line.
fn save_gated(
    served: &Served,
    clip: uuid::Uuid,
    after: &[serde_json::Value],
    before: impl Fn(&mut Browser),
    at_send: impl Fn(&mut Browser),
) -> (End, Vec<FromHelper>) {
    let d = served.workspaces[0];
    let mut rest = page(clip, d);
    rest.extend_from_slice(after);
    let (port, browser) = Port::open(framed(&rest));
    let store = Gated {
        route: served.store_port(),
        browser: RefCell::new(browser),
        before,
        at_send,
    };
    let facts = StoreFacts::new(&served.client, placed(served));
    let body = serde_json::to_vec(&first_hello(clip)).unwrap();
    let Ok(FromExtension::Hello(hello)) = contract::decode_from_extension(&body) else {
        panic!("not a hello");
    };
    let mut written = Vec::new();
    let end = converse(
        &contact(served),
        &store,
        &served.store_port(),
        &facts,
        &hello,
        port,
        &mut written,
    );
    (end, answers(&written))
}

fn listed(served: &Served, clip: uuid::Uuid) -> bool {
    holds(
        &served.list(served.workspaces[0]),
        DocumentId::from_uuid(clip),
    )
}

/// **Before the send:** a `cancel` after `commit`, read before step 10,
/// sends nothing and is answered `cancelled`. In a workspace that never had
/// a clip, nothing is listed: no clip, and no Web clips (P2, TECHNICAL §20
/// *Between the two pages*).
#[test]
fn a_cancel_after_commit_and_before_the_send_sends_nothing_and_leaves_no_web_clips() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let clip = uuid::Uuid::new_v4();
    let (end, answered) = save_gated(&served, clip, &[cancel(clip)], settle, nothing);
    assert_eq!(end, End::Done);
    assert!(
        matches!(answered.as_slice(), [FromHelper::Ready(_), FromHelper::Cancelled(c)] if c.clip_id == clip && c.is_final.is_none()),
        "{answered:?}"
    );
    assert_eq!(served.imports(), 0, "nothing reached the Store");
    let list = served.list(d);
    assert!(!holds(&list, web_clips(d, 0)), "no Web clips");
    assert!(!holds(&list, DocumentId::from_uuid(clip)));
}

/// **After the send:** a `cancel` that arrives once the publication has
/// left is answered with what the Store did: `saved`, with the result (D16).
/// The person is never told *cancelled* about a clip that is in Koru.
#[test]
fn a_cancel_after_the_send_is_answered_with_what_the_store_did() {
    let served = Served::in_memory(1);
    let clip = uuid::Uuid::new_v4();
    let cancel_now = |browser: &mut Browser| {
        browser.send(framed(&[cancel(clip)]));
        browser.settled();
    };
    let (end, answered) = save_gated(&served, clip, &[], nothing, cancel_now);
    assert_eq!(end, End::Done);
    let Some(FromHelper::Saved(saved)) = answered.last() else {
        panic!("{answered:?}");
    };
    assert_eq!(saved.clip_id, clip);
    assert!(!saved.replayed);
    assert_eq!(saved.pictures_total, Some(0), "the result, not a lookup");
    assert!(
        !answered
            .iter()
            .any(|a| matches!(a, FromHelper::Cancelled(_))),
        "never cancelled: {answered:?}"
    );
    assert_eq!(served.imports(), 1, "one send");
    assert!(listed(&served, clip));
}

/// **The port lost before the send:** the helper stops, sends nothing, and
/// has no one to answer (TECHNICAL §10).
#[test]
fn a_port_lost_after_commit_and_before_the_send_sends_nothing() {
    let served = Served::in_memory(1);
    let clip = uuid::Uuid::new_v4();
    let (end, answered) = save_gated(&served, clip, &[], lose, nothing);
    assert_eq!(end, End::Done);
    assert!(
        matches!(answered.as_slice(), [FromHelper::Ready(_)]),
        "{answered:?}"
    );
    assert_eq!(served.imports(), 0);
    assert!(!listed(&served, clip));
}

/// **The port lost after the send:** the helper waits for the Store, and
/// the clip is in Koru. Its answer goes to a port no one reads, which is
/// why a lost port after `commit` settles nothing (D18).
#[test]
fn a_port_lost_after_the_send_still_lets_the_store_finish() {
    let served = Served::in_memory(1);
    let clip = uuid::Uuid::new_v4();
    let (end, answered) = save_gated(&served, clip, &[], nothing, lose);
    assert_eq!(end, End::Done);
    assert!(
        matches!(answered.last(), Some(FromHelper::Saved(_))),
        "{answered:?}"
    );
    assert_eq!(served.imports(), 1);
    assert!(listed(&served, clip));
}

/// After `commit` the contract allows only `cancel` for this clip. Anything
/// else is `protocol`, and nothing is sent.
#[test]
fn after_commit_anything_but_this_clips_cancel_is_protocol_and_sends_nothing() {
    let served = Served::in_memory(1);
    let clip = uuid::Uuid::new_v4();
    let other = uuid::Uuid::new_v4();
    let (end, answered) = save_gated(&served, clip, &[cancel(other)], settle, nothing);
    assert_eq!(end, End::Answered(Code::Protocol));
    assert!(
        matches!(answered.last(), Some(FromHelper::Error(e)) if e.code == Code::Protocol),
        "{answered:?}"
    );
    assert_eq!(served.imports(), 0);
}

/// **The race at the line.** A cancel sent at a spread of moments, 25 µs apart, while the
/// helper reads, builds and publishes. Whatever the timing, the answer and
/// the Store agree: `cancelled` and nothing received, nothing listed; or
/// `saved` and one send received, the clip listed. Never `cancelled` for a
/// clip the Store has.
#[test]
fn the_race_at_the_send_never_answers_cancelled_for_a_clip_in_koru() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let (mut cancelled, mut saved) = (0, 0);
    for step in 0..40u64 {
        let clip = uuid::Uuid::new_v4();
        let (port, browser) = Port::open(framed(&page(clip, d)));
        let facts = StoreFacts::new(&served.client, placed(&served));
        let body = serde_json::to_vec(&first_hello(clip)).unwrap();
        let Ok(FromExtension::Hello(hello)) = contract::decode_from_extension(&body) else {
            panic!("not a hello");
        };
        let before = served.imports();
        let browser = Mutex::new(browser);
        let mut written = Vec::new();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_micros(step * 25));
                browser.lock().unwrap().send(framed(&[cancel(clip)]));
            });
            converse(
                &contact(&served),
                &served.store_port(),
                &served.store_port(),
                &facts,
                &hello,
                port,
                &mut written,
            );
        });
        drop(browser);
        let answered = answers(&written);
        let received = served.imports() - before;
        match answered.last() {
            Some(FromHelper::Cancelled(_)) => {
                assert_eq!(received, 0, "step {step}: cancelled, yet sent");
                assert!(!listed(&served, clip), "step {step}");
                cancelled += 1;
            }
            Some(FromHelper::Saved(s)) => {
                assert_eq!(received, 1, "step {step}: saved, sent once");
                assert!(!s.replayed);
                assert!(listed(&served, clip), "step {step}");
                saved += 1;
            }
            other => panic!("step {step}: {other:?}"),
        }
    }
    println!("RACE 40 cancels across 0 to 1 ms: {cancelled} cancelled, {saved} saved");
    assert_eq!(cancelled + saved, 40);
}
