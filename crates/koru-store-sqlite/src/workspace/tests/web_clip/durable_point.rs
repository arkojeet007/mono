// SPDX-License-Identifier: MPL-2.0

//! The list's commit is the point after which an import succeeds. Each write
//! fails in turn, and each is read back at once, while the workspace is still
//! open: before the point every row is as it was found, after it the call
//! succeeds and the opening repair finishes the projections.

use super::*;

fn on_journal_of(id: DocumentId) -> String {
    format!(
        "BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'",
        id.to_storage()
    )
}

#[test]
fn a_body_that_cannot_be_written_is_refused_and_leaves_no_row() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let (kept, failing) = (DocumentId::new(), DocumentId::new());
    f.fault(workspace, "body", &on_journal_of(failing));
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![
            entry(kept, "Kept", None, "kept"),
            entry(failing, "Failing", None, "failing"),
        ],
    );
    assert_eq!(outcomes[0], Ok(kept));
    assert!(outcomes[1].is_err());
    assert!(f.repo(workspace).document(failing).unwrap().is_none());
    let live = f.live_list(workspace);
    assert!(live.contains(kept) && !live.contains(failing));

    // Together, the same failure stores nothing of the request.
    let (first, second) = (DocumentId::new(), DocumentId::new());
    f.fault(workspace, "body_together", &on_journal_of(second));
    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![
            entry(first, "First", None, "first"),
            entry(second, "Second", Some(first), "second"),
        ],
    );
    assert!(
        outcomes.iter().all(|outcome| outcome.is_err()),
        "{outcomes:?}"
    );
    assert!(room.is_empty(), "nothing reaches the room");
    assert!(f.repo(workspace).document(first).unwrap().is_none());
    assert!(!f.live_list(workspace).contains(first));
    assert!(!f.durable_list(workspace).contains(first));
}

#[test]
fn a_list_that_cannot_take_an_entry_puts_every_body_back() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    // A list written by a newer build is read-only here, so adding to it fails
    // after the first body is stored.
    let id = f.store.manifest_id(workspace).unwrap();
    let peer = loro::LoroDoc::from_snapshot(&f.store.snapshot(workspace, id).unwrap()).unwrap();
    let before = peer.oplog_vv();
    peer.get_map("meta").insert("schema_version", 999).unwrap();
    peer.commit();
    f.store
        .apply_update(
            workspace,
            id,
            peer.export(loro::ExportMode::updates(&before)).unwrap(),
            when(1),
            UpdateOrigin::Store,
        )
        .unwrap();
    f.store.flush(workspace, id, when(1)).unwrap();

    let (first, second) = (DocumentId::new(), DocumentId::new());
    let error = f
        .store
        .import_documents(
            workspace,
            vec![
                entry(first, "First", None, "first"),
                entry(second, "Second", None, "second"),
            ],
            when(2),
        )
        .unwrap_err();
    assert_eq!(error.code(), Code::SchemaTooNew);
    let repo = f.repo(workspace);
    assert!(
        repo.document(first).unwrap().is_none(),
        "the body is put back"
    );
    assert!(repo.document(second).unwrap().is_none());
    assert!(!f.live_list(workspace).contains(first));
}

#[test]
fn a_list_commit_that_fails_returns_every_row_to_how_it_was_found() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let manifest = f.store.manifest_id(workspace).unwrap();
    let observer = f.live_list(workspace);
    // An empty leftover the import would fill, beside a fresh entry.
    let empty = DocumentId::new();
    f.store
        .provision_replica_document(workspace, empty, when(1))
        .unwrap();
    let fresh = DocumentId::new();
    f.fault(workspace, "list_commit", &on_journal_of(manifest));

    assert!(
        f.store
            .import_documents(
                workspace,
                vec![
                    entry(fresh, "Fresh", None, "fresh"),
                    entry(empty, "Filled", None, "filled"),
                ],
                when(2),
            )
            .is_err()
    );
    let repo = f.repo(workspace);
    assert!(
        repo.document(fresh).unwrap().is_none(),
        "the new row is gone"
    );
    let found = repo
        .document(empty)
        .unwrap()
        .expect("the leftover row stays");
    assert_eq!(repo.update_count(empty).unwrap(), 0, "and is empty again");
    assert!(repo.checkpoints(empty).unwrap().is_empty());
    assert_eq!(found.kind, DocumentKind::Document);
    for list in [f.live_list(workspace), f.durable_list(workspace)] {
        assert!(!list.contains(fresh) && !list.contains(empty));
        assert_eq!(list.version(), observer.version());
    }

    // The same request then succeeds whole.
    f.lift(workspace, "list_commit");
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![
            entry(fresh, "Fresh", None, "fresh"),
            entry(empty, "Filled", None, "filled"),
        ],
    );
    assert_eq!(outcomes, [Ok(fresh), Ok(empty)]);
    assert_eq!(f.text(workspace, empty), "filled");
}

#[test]
fn after_the_list_is_stored_a_listing_that_cannot_be_rewritten_does_not_fail_the_import() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let mut observer = f.live_list(workspace);
    let clip = DocumentId::new();
    f.fault(
        workspace,
        "listing",
        &format!(
            "BEFORE INSERT ON documents WHEN NEW.doc_id = '{}'",
            clip.to_storage()
        ),
    );

    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(clip, "Clip", None, "clip")],
    );
    assert_eq!(outcomes, [Ok(clip)]);
    // At once, while the workspace is open.
    assert!(f.live_list(workspace).contains(clip));
    assert!(f.durable_list(workspace).contains(clip));
    assert_eq!(f.text(workspace, clip), "clip");
    assert_eq!(f.store.locate(clip).unwrap(), Some(workspace));
    // Sign-off check 3: an open window learns of it all the same.
    observer.import(&room).unwrap();
    assert!(observer.contains(clip));

    assert!(
        !f.store
            .documents(workspace)
            .unwrap()
            .iter()
            .any(|listed| listed.id == clip),
        "the fault did hold the listing back"
    );

    // Opening the workspace is the repair.
    f.lift(workspace, "listing");
    f.reopen();
    assert!(
        f.store
            .documents(workspace)
            .unwrap()
            .iter()
            .any(|listed| listed.id == clip)
    );
}

#[test]
fn after_the_list_is_stored_a_location_that_cannot_be_recorded_does_not_fail_the_import() {
    for failing_at in 0..2 {
        let mut f = Fixture::new();
        let workspace = f.workspace("W");
        let ids = [DocumentId::new(), DocumentId::new()];
        let failing = ids[failing_at];
        f.catalog_control
            .execute_batch(&format!(
                "CREATE TRIGGER location BEFORE INSERT ON document_locations
                 WHEN NEW.document_id = '{}'
                 BEGIN SELECT RAISE(ABORT, 'injected fault'); END;",
                failing.to_storage()
            ))
            .unwrap();

        let (outcomes, _) = f.import(
            workspace,
            BatchImportMode::EachOnItsOwn,
            vec![
                entry(ids[0], "First", None, "first"),
                entry(ids[1], "Second", None, "second"),
            ],
        );
        assert_eq!(outcomes, [Ok(ids[0]), Ok(ids[1])]);
        for id in ids {
            assert!(f.live_list(workspace).contains(id));
            assert!(f.durable_list(workspace).contains(id));
        }
        assert_eq!(f.text(workspace, failing), ["first", "second"][failing_at]);
        assert_eq!(
            f.store.locate(ids[1 - failing_at]).unwrap(),
            Some(workspace),
            "the other location is recorded"
        );

        f.catalog_control
            .execute_batch("DROP TRIGGER location;")
            .unwrap();
        f.reopen();
        f.store.documents(workspace).unwrap();
        assert_eq!(f.store.locate(failing).unwrap(), Some(workspace));
    }
}
