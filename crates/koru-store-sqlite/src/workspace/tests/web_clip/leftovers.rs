// SPDX-License-Identifier: MPL-2.0

//! An interrupted first write is finished (D31, narrowed by D34; rows S8 and
//! S9). An empty leftover takes the content sent; any other keeps the content
//! it has, and nothing is ever merged into it. What D34 does not let the
//! import finish answers `document_exists`, as it always did.

use super::*;

/// What an import that was cut off after its body leaves: the body, written,
/// and no list entry or location.
pub(super) fn interrupted_first_write(
    f: &Fixture,
    workspace: WorkspaceId,
    text: &str,
) -> DocumentId {
    let id = DocumentId::new();
    let mut repo = f.repo(workspace);
    repo.create_document(id, DocumentKind::Document, when(1))
        .unwrap();
    repo.commit_updates(&koru_store_core::ports::UpdateBatch {
        document: id,
        updates: vec![page(text)],
        version_vector: Vec::new(),
        frontiers: Vec::new(),
        received_at: when(1),
        origins: vec![UpdateOrigin::Store],
    })
    .unwrap();
    id
}

#[test]
fn an_interrupted_first_write_is_finished_with_the_content_it_has() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let id = interrupted_first_write(&f, workspace, "first");
    assert_eq!(f.store.locate(id).unwrap(), None);

    for mode in [BatchImportMode::EachOnItsOwn, BatchImportMode::Together] {
        let (outcomes, room) = f.import(workspace, mode, vec![entry(id, "Clip", None, "second")]);
        if mode == BatchImportMode::EachOnItsOwn {
            assert_eq!(outcomes, [Ok(id)]);
            assert!(!room.is_empty());
        } else {
            // Finished once; a second try is an ordinary retry.
            assert_eq!(outcomes, [Err(Code::DocumentExists)]);
        }
    }
    assert!(f.durable_list(workspace).contains(id));
    assert_eq!(f.text(workspace, id), "first", "nothing is merged");
    assert_eq!(
        f.store.locate(id).unwrap(),
        Some(workspace),
        "P3 includes the location"
    );
    f.reopen();
    assert_eq!(f.text(workspace, id), "first");
    assert_eq!(f.store.locate(id).unwrap(), Some(workspace));
}

#[test]
fn an_open_empty_replica_takes_the_content_sent() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let id = DocumentId::new();
    f.store
        .provision_replica_document(workspace, id, when(1))
        .unwrap();
    assert!(
        f.store.version(workspace, id).unwrap().is_empty(),
        "open, and empty"
    );

    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![entry(id, "Clip", None, "sent")],
    );
    assert_eq!(outcomes, [Ok(id)]);
    assert_eq!(f.text(workspace, id), "sent");
    assert_eq!(text_of(&replayed(&f.repo(workspace), id)), "sent");
    assert!(f.durable_list(workspace).contains(id));
}

#[test]
fn a_leftover_with_edits_still_waiting_is_written_and_kept() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let id = DocumentId::new();
    f.store
        .provision_replica_document(workspace, id, when(1))
        .unwrap();
    f.store
        .apply_update(workspace, id, page("pending"), when(1), UpdateOrigin::Store)
        .unwrap();

    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![entry(id, "Clip", None, "sent")],
    );
    assert_eq!(outcomes, [Ok(id)]);
    assert_eq!(f.text(workspace, id), "pending");
    // The list names it only once its content is durable.
    assert_eq!(text_of(&replayed(&f.repo(workspace), id)), "pending");
}

#[test]
fn a_leftover_whose_content_is_only_in_a_checkpoint_is_kept() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let id = interrupted_first_write(&f, workspace, "checkpointed");
    let mut repo = f.repo(workspace);
    let live =
        koru_store_core::lifecycle::LiveDocument::from_snapshot(id, &page("checkpointed")).unwrap();
    repo.commit_checkpoint(id, &live.checkpoint(1, when(1)).unwrap())
        .unwrap();
    repo.connection
        .execute(
            "DELETE FROM loro_updates WHERE document_id = ?1",
            params![id.to_storage()],
        )
        .unwrap();
    assert_eq!(repo.update_count(id).unwrap(), 0);
    assert_eq!(repo.checkpoints(id).unwrap().len(), 1);

    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![entry(id, "Clip", None, "sent")],
    );
    assert_eq!(outcomes, [Ok(id)]);
    assert_eq!(f.text(workspace, id), "checkpointed");
}

#[test]
fn an_interrupted_seeded_create_is_left_to_the_seeded_route() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let manifest = f.store.manifest_id(workspace).unwrap();
    let id = DocumentId::new();
    let seeded = |f: &mut Fixture| {
        f.store.create_seeded_document_with_origin(
            workspace,
            "Seeded",
            "page",
            None,
            None,
            "test:owner",
            "key",
            "hash",
            id,
            page("seeded"),
            None,
            when(1),
        )
    };
    // Cut off after its content, before its list entry.
    f.fault(
        workspace,
        "list_journal",
        &format!(
            "BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'",
            manifest.to_storage()
        ),
    );
    assert!(seeded(&mut f).is_err());
    f.lift(workspace, "list_journal");
    assert!(
        f.repo(workspace).document(id).unwrap().is_some(),
        "content first"
    );
    assert!(!f.live_list(workspace).contains(id));

    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(id, "Clip", None, "sent")],
    );
    assert_eq!(outcomes, [Err(Code::DocumentExists)]);
    assert!(room.is_empty());
    assert!(!f.live_list(workspace).contains(id));

    seeded(&mut f).unwrap();
    assert!(f.durable_list(workspace).contains(id));
    assert_eq!(f.text(workspace, id), "seeded");
}

#[test]
fn the_list_and_the_system_document_are_never_finished() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let manifest = f.store.manifest_id(workspace).unwrap();
    let (system, _) = f
        .store
        .import_document(workspace, "", "koru-system", None, page("system"), when(1))
        .unwrap();
    let before = f.live_list(workspace).version();

    for id in [manifest, system] {
        for mode in [BatchImportMode::EachOnItsOwn, BatchImportMode::Together] {
            let (outcomes, room) = f.import(workspace, mode, vec![entry(id, "Clip", None, "sent")]);
            assert_eq!(outcomes, [Err(Code::DocumentExists)]);
            assert!(room.is_empty());
        }
    }
    assert_eq!(f.live_list(workspace).version(), before);
    assert_eq!(f.text(workspace, system), "system");
}
