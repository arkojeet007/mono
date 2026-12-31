// SPDX-License-Identifier: MPL-2.0

//! Whether a list once held an id has three answers (D43; rows S3 and S4).
//! A list restored from a backup keeps its removed entries when the backup
//! carried its full history; one whose history was trimmed cannot say, and
//! a clip is never published into it.

use super::*;
use koru_store_core::bundle::ImportMode;

/// A workspace that held `removed` and let it go, exported with only its
/// list, and restored into a second Store. `trim` cuts the list's history
/// first, as a hand-made backup could.
fn restored(trim: bool) -> (Fixture, WorkspaceId, DocumentId) {
    let mut source = Fixture::new();
    let workspace = source.workspace("W");
    let manifest = source.store.manifest_id(workspace).unwrap();
    let (removed, _) = source
        .store
        .create_document(workspace, "Gone", "page", None, None, when(1))
        .unwrap();
    source.edit_list(workspace, |list| {
        list.remove_document(removed).unwrap();
    });
    let mut bundle = source.store.export_workspace(workspace, when(2)).unwrap();
    bundle
        .manifest
        .documents
        .retain(|document| document.id == manifest);
    bundle.snapshots.retain(|(id, _)| *id == manifest);
    if trim {
        let doc = loro::LoroDoc::from_snapshot(&bundle.snapshots[0].1).unwrap();
        let trimmed = doc
            .export(loro::ExportMode::shallow_snapshot(&doc.oplog_frontiers()))
            .unwrap();
        bundle.manifest.documents[0].checksum = koru_store_core::lifecycle::checksum(&trimmed);
        bundle.snapshots[0].1 = trimmed;
    }
    bundle.validate().expect("today's checks accept it");

    let mut target = Fixture::new();
    let owner = target.owner;
    target
        .store
        .import_workspace(&bundle, ImportMode::Restore, owner, when(3))
        .unwrap();
    (target, workspace, removed)
}

#[test]
fn a_list_restored_with_its_history_refuses_the_id_it_let_go() {
    let (mut f, workspace, removed) = restored(false);
    for mode in [BatchImportMode::EachOnItsOwn, BatchImportMode::Together] {
        let (outcomes, room) =
            f.import(workspace, mode, vec![entry(removed, "Gone", None, "again")]);
        assert_eq!(outcomes, [Err(Code::DocumentExists)]);
        assert!(room.is_empty());
    }
    assert!(!f.live_list(workspace).contains(removed));
    // A fresh id is not held back by history it is not in.
    let fresh = DocumentId::new();
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![entry(fresh, "Fresh", None, "fresh")],
    );
    assert_eq!(outcomes, [Ok(fresh)]);
}

#[test]
fn a_list_restored_with_trimmed_history_publishes_no_clip() {
    let (mut f, workspace, removed) = restored(true);
    assert_eq!(
        f.live_list(workspace)
            .history()
            .held_before(DocumentId::new()),
        koru_store_core::HeldBefore::Unknown
    );
    let fresh = DocumentId::new();
    let before = f.live_list(workspace).version();
    for id in [removed, fresh] {
        let (outcomes, room) = f.import(
            workspace,
            BatchImportMode::Together,
            vec![entry(id, "Clip", None, "clip")],
        );
        assert_eq!(
            outcomes,
            [Err(Code::DocumentExists)],
            "unknown is unclear ownership"
        );
        assert!(room.is_empty());
    }
    assert_eq!(f.live_list(workspace).version(), before);

    // D43 is the clipper's publication: an importer's fresh ids still go in.
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(fresh, "Imported", None, "imported")],
    );
    assert_eq!(outcomes, [Ok(fresh)]);
}

#[test]
fn an_ordinary_retry_with_full_history_is_unaffected() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let (gone, _) = f
        .store
        .create_document(workspace, "Gone", "page", None, None, when(1))
        .unwrap();
    f.edit_list(workspace, |list| {
        list.remove_document(gone).unwrap();
    });
    let (web_clips, clip) = (DocumentId::new(), DocumentId::new());
    let request = || {
        vec![
            entry(web_clips, "Web clips", None, "web clips"),
            entry(clip, "Clip", Some(web_clips), "clip"),
        ]
    };
    let (outcomes, _) = f.import(workspace, BatchImportMode::Together, request());
    assert_eq!(outcomes, [Ok(web_clips), Ok(clip)]);
    let (outcomes, room) = f.import(workspace, BatchImportMode::Together, request());
    assert_eq!(
        outcomes,
        [Err(Code::DocumentExists), Err(Code::DocumentExists)],
        "the retry finds both listed"
    );
    assert!(room.is_empty());
}
