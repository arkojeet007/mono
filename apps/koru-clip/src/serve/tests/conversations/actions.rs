// SPDX-License-Identifier: MPL-2.0

//! Open in Koru and Undo through `converse` (PLAN Increment 6; D39; the
//! lookup's action column, TECHNICAL §10), against the Koru fake. Every
//! action is one `hello` answered once, never `saved` or `ready`.

use clip::act;

use crate::fake_koru::store_document;

use super::*;

fn action(
    clip: uuid::Uuid,
    workspace: Option<WorkspaceId>,
    store: &str,
    purpose: &str,
) -> serde_json::Value {
    let mut hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "purpose": purpose, "clip_id": clip,
        "koru_store": store, "recheck": []
    });
    if let Some(workspace) = workspace {
        hello["workspace_id"] = serde_json::json!(workspace.as_uuid());
    }
    hello
}

impl Koru {
    /// The one answer to an action on `clip`, bound to `D` on this Store.
    fn act(&self, clip: uuid::Uuid, purpose: &str) -> FromHelper {
        let out = self.talk(action(clip, Some(self.d()), HERE, purpose), &[]);
        assert_eq!(out.len(), 1, "one answer, and nothing else: {out:?}");
        out.into_iter().next().unwrap()
    }

    fn calls(&self) -> (usize, usize) {
        (self.koru.opens.get(), self.koru.trashes.get())
    }
}

fn opened(clip: uuid::Uuid) -> FromHelper {
    FromHelper::Opened(contract::Acted { clip_id: clip })
}

fn undone(clip: uuid::Uuid) -> FromHelper {
    FromHelper::Undone(contract::Acted { clip_id: clip })
}

fn error(clip: uuid::Uuid, code: Code, cause: Option<Cause>) -> FromHelper {
    FromHelper::Error(contract::ErrorMessage {
        clip_id: Some(clip),
        code,
        cause,
        front: None,
    })
}

/// Vector: **a replayed state cannot swallow an action.** The clip is saved,
/// which a `hello` for a save would answer `saved`, `replayed`; an action
/// acts on it instead.
#[test]
fn a_saved_clip_is_acted_on_not_replayed() {
    let k = koru(1);
    let clip = uuid::Uuid::new_v4();
    k.save(clip, false);
    assert_eq!(k.koru.sends.get(), 1);

    assert_eq!(k.act(clip, "open"), opened(clip));
    assert_eq!(k.calls(), (1, 0));
    assert_eq!(k.act(clip, "undo"), undone(clip));
    assert_eq!(k.calls(), (1, 1));
    let lists = k.koru.lists.borrow();
    assert!(lists[&k.d()].1.is_trashed(store_document(doc(clip))));
    assert_eq!(k.koru.sends.get(), 1, "an action never publishes");
}

/// Vector: **a lost reply.** Undo acted and its answer never reached the
/// browser, so Undo is still there; pressed again, it answers `undone`
/// from the list, without a second call (D39).
#[test]
fn undo_pressed_again_after_a_lost_answer_is_undone() {
    let k = koru(1);
    let clip = uuid::Uuid::new_v4();
    k.save(clip, false);
    let _lost = k.act(clip, "undo");
    assert_eq!(k.act(clip, "undo"), undone(clip));
    assert_eq!(k.calls(), (0, 1));
}

/// Route-level answers as the helper words them: opening a clip in Trash
/// answers `clip_gone` (Trash), and Undo of it `undone`; removed for good,
/// either answers `clip_gone` (removed). Nothing is called.
#[test]
fn a_clip_in_trash_or_removed_for_good() {
    let k = koru(1);
    let clip = uuid::Uuid::new_v4();
    k.save(clip, false);
    k.koru.trash(k.d(), doc(clip));
    assert_eq!(
        k.act(clip, "open"),
        error(clip, Code::ClipGone, Some(Cause::Trash))
    );
    assert_eq!(k.act(clip, "undo"), undone(clip));

    k.koru.remove(k.d(), doc(clip));
    k.koru.purge(k.d(), doc(clip));
    for purpose in ["open", "undo"] {
        assert_eq!(
            k.act(clip, purpose),
            error(clip, Code::ClipGone, Some(Cause::Removed))
        );
    }
    assert_eq!(k.calls(), (0, 0));
}

/// Row 2: the clip moved to another workspace of this Store. Undo puts it
/// in Trash where it is now.
#[test]
fn undo_acts_where_the_clip_is_now() {
    let k = koru(2);
    let (a, b) = (k.workspaces[0], k.workspaces[1]);
    let clip = uuid::Uuid::new_v4();
    k.save(clip, false);
    k.koru.remove(a, doc(clip));
    k.koru.publish(b, doc(clip), None);
    assert_eq!(k.act(clip, "undo"), undone(clip));
    assert!(
        k.koru.lists.borrow()[&b]
            .1
            .is_trashed(store_document(doc(clip)))
    );
}

/// Sign-off check 2, at the helper: a Trash edit accepted and not yet
/// written is not a fact, so Undo cannot be answered `undone` from it, and
/// nothing is called. Once written, it can.
#[test]
fn a_queued_trash_edit_cannot_settle_undo_and_a_written_one_can() {
    let k = koru(1);
    let clip = uuid::Uuid::new_v4();
    k.save(clip, false);
    k.koru.trash(k.d(), doc(clip));
    k.koru.queued.borrow_mut().insert(k.d());
    assert_eq!(
        k.act(clip, "undo"),
        error(clip, Code::KoruUnavailable, None)
    );
    assert_eq!(k.calls(), (0, 0));

    k.koru.queued.borrow_mut().clear();
    assert_eq!(k.act(clip, "undo"), undone(clip));
    assert_eq!(k.calls(), (0, 0));
}

/// The rest of the action column: nothing is done, and the button stays.
#[test]
fn every_other_row_does_nothing() {
    let k = koru(1);
    let saved = uuid::Uuid::new_v4();
    k.save(saved, false);

    // Row 5: bound to another Store.
    let elsewhere = uuid::Uuid::new_v4();
    let out = k.talk(action(elsewhere, Some(k.d()), OTHER, "undo"), &[]);
    assert_eq!(out, [error(elsewhere, Code::OtherStore, None)]);

    // Row 7: the list once held it and does not now.
    let once = uuid::Uuid::new_v4();
    k.koru.publish(k.d(), doc(once), None);
    k.koru.remove(k.d(), doc(once));
    for purpose in ["open", "undo"] {
        assert_eq!(k.act(once, purpose), error(once, Code::Unconfirmed, None));
    }

    // Row 10: never here.
    let never = uuid::Uuid::new_v4();
    assert_eq!(k.act(never, "undo"), error(never, Code::Unconfirmed, None));

    // No destination: never saved.
    let out = k.talk(action(never, None, HERE, "open"), &[]);
    assert_eq!(out, [error(never, Code::Unconfirmed, None)]);

    // A destination this Store lacks: never `workspace_gone` for an action.
    let out = k.talk(action(never, Some(WorkspaceId::new()), HERE, "undo"), &[]);
    assert_eq!(out, [error(never, Code::Unconfirmed, None)]);

    // Row 9: the list could not be read as a fact.
    k.koru.queued.borrow_mut().insert(k.d());
    assert_eq!(
        k.act(saved, "open"),
        error(saved, Code::KoruUnavailable, None)
    );

    assert_eq!(k.calls(), (0, 0));
    assert_eq!(k.koru.sends.get(), 1);
}

/// What a call that does not do the work answers.
#[test]
fn a_call_that_does_not_act() {
    let k = koru(1);
    let clip = uuid::Uuid::new_v4();
    k.save(clip, false);
    let cases = [
        // Put in Trash between the lookup and the call: done all the same.
        (
            act::Failure::Refused(act::IN_TRASH.into()),
            "undo",
            undone(clip),
        ),
        (
            act::Failure::Refused(act::REMOVED.into()),
            "undo",
            error(clip, Code::ClipGone, Some(Cause::Removed)),
        ),
        (
            act::Failure::Refused("storage_failed".into()),
            "undo",
            error(clip, Code::Unconfirmed, None),
        ),
        (
            act::Failure::NotSent,
            "undo",
            error(clip, Code::KoruUnavailable, None),
        ),
        // A lost reply from the Store: pressed again, the lookup decides.
        (
            act::Failure::MayHaveBeenSent,
            "undo",
            error(clip, Code::KoruUnavailable, None),
        ),
        (
            act::Failure::NotSent,
            "open",
            error(clip, Code::KoruUnavailable, None),
        ),
    ];
    for (failure, purpose, expected) in cases {
        *k.koru.act_failure.borrow_mut() = Some(failure.clone());
        assert_eq!(k.act(clip, purpose), expected, "{failure:?}");
    }
    *k.koru.act_failure.borrow_mut() = None;
    assert!(
        !k.koru.lists.borrow()[&k.d()]
            .1
            .is_trashed(store_document(doc(clip)))
    );
}
