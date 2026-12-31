// SPDX-License-Identifier: MPL-2.0

//! **S3, through the routes** (PLAN Increment 6): Open in Koru and Undo on a
//! clip the helper saved into a real Store, with Undo sent through the
//! Trash route, counted at the server, and the clip read back from the list
//! the Store serves.

use super::*;

fn action(clip: DocumentId, workspace: WorkspaceId, purpose: &str) -> serde_json::Value {
    serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "purpose": purpose, "clip_id": clip.as_uuid(),
        "workspace_id": workspace.as_uuid(), "koru_store": HERE, "recheck": []
    })
}

/// The one answer to an action.
fn act(served: &Served, clip: DocumentId, workspace: WorkspaceId, purpose: &str) -> FromHelper {
    let out = talk(served, action(clip, workspace, purpose), &[]);
    assert_eq!(out.len(), 1, "one answer, and nothing else: {out:?}");
    out.into_iter().next().unwrap()
}

fn undone(clip: DocumentId) -> FromHelper {
    FromHelper::Undone(contract::Acted {
        clip_id: clip.as_uuid(),
    })
}

fn gone_to_trash(clip: DocumentId) -> FromHelper {
    FromHelper::Error(contract::ErrorMessage {
        clip_id: Some(clip.as_uuid()),
        code: Code::ClipGone,
        cause: Some(Cause::Trash),
        front: None,
    })
}

/// Open is accepted; Undo puts the clip in Trash through the route, once;
/// pressed again it is `undone` without a second call; opening it now
/// answers `clip_gone` (Trash). Web clips stays.
#[test]
fn s3_open_then_undo_then_again() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let (clip, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)));

    assert_eq!(
        act(&served, clip, d, "open"),
        FromHelper::Opened(contract::Acted {
            clip_id: clip.as_uuid()
        })
    );
    assert_eq!(served.opens(), 1);

    assert_eq!(act(&served, clip, d, "undo"), undone(clip));
    assert_eq!(served.trashes(), 1);
    let list = served.list(d);
    assert!(is_trashed(&list, clip));
    assert!(holds(&list, web_clips(d, 0)) && !is_trashed(&list, web_clips(d, 0)));

    assert_eq!(act(&served, clip, d, "undo"), undone(clip));
    assert_eq!(served.trashes(), 1, "answered from the list");
    assert_eq!(act(&served, clip, d, "open"), gone_to_trash(clip));
    assert_eq!(served.opens(), 1);
    assert_eq!(served.imports(), 1, "an action never publishes");
}

/// Sign-off check 2, through the routes: a Trash edit the Store accepted and
/// has not written cannot answer Undo, and nothing is sent; written, it
/// answers `undone`.
#[test]
fn a_queued_trash_edit_cannot_settle_undo_and_a_written_one_can() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let (clip, _) = save(&served, d);
    served.queue_edit(d, |list| {
        list.trash_document(store_document(clip), Timestamp::now(), None)
            .unwrap();
    });
    assert!(
        is_trashed(&served.list(d), clip),
        "the Store holds the edit in memory"
    );
    assert_eq!(
        act(&served, clip, d, "undo"),
        FromHelper::error(Some(clip.as_uuid()), Code::KoruUnavailable)
    );
    assert_eq!(served.trashes(), 0);

    served.write_list(d);
    assert_eq!(act(&served, clip, d, "undo"), undone(clip));
    assert_eq!(served.trashes(), 0);
}
