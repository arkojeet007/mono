// SPDX-License-Identifier: MPL-2.0

//! Whose page an id is, decided before anything is written (D34, D44; rows
//! S3, S6, S7). Every refusal here answers `document_exists`, which the
//! clipper meets with its own read of the lists; none writes a row, a list
//! entry or a location.

use super::*;

fn two_workspaces(f: &mut Fixture) -> (WorkspaceId, WorkspaceId) {
    (f.workspace("A"), f.workspace("B"))
}

fn assert_untouched(f: &mut Fixture, workspace: WorkspaceId, id: DocumentId) {
    assert!(!f.live_list(workspace).contains(id), "listed in memory");
    assert!(!f.durable_list(workspace).contains(id), "listed on disk");
}

fn retry(
    f: &mut Fixture,
    workspace: WorkspaceId,
    id: DocumentId,
) -> Vec<std::result::Result<DocumentId, Code>> {
    f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(id, "Moved", None, "retried")],
    )
    .0
}

/// The remote move of `remote_cross_workspace_move_releases_the_old_derived_location`,
/// with the retry the plan's review found: right after the old workspace lets
/// go, nothing locates the page, and a retry into the old one would have
/// listed it there again.
#[test]
fn a_retry_into_the_old_workspace_of_a_remote_move_is_refused_in_either_order() {
    for removal_first in [false, true] {
        let mut f = Fixture::new();
        let (a, b) = two_workspaces(&mut f);
        let (moved, _) = f
            .store
            .create_document(a, "Moved", "document", None, None, when(1))
            .unwrap();
        let add_to_b = |f: &mut Fixture| {
            f.edit_list(b, |list| {
                list.add_document_at(moved, "Moved", "document", None, None)
                    .unwrap();
            })
        };
        if !removal_first {
            add_to_b(&mut f);
        }
        f.edit_list(a, |list| {
            list.remove_document(moved).unwrap();
        });
        assert_eq!(f.store.locate(moved).unwrap(), None);

        assert_eq!(retry(&mut f, a, moved), [Err(Code::DocumentExists)]);
        assert_untouched(&mut f, a, moved);
        assert_eq!(f.store.locate(moved).unwrap(), None, "no location recorded");

        if removal_first {
            add_to_b(&mut f);
        }
        f.store
            .provision_replica_document(b, moved, when(4))
            .unwrap();
        assert_eq!(f.store.locate(moved).unwrap(), Some(b));
        let entry = f
            .live_list(b)
            .entries()
            .into_iter()
            .find(|entry| entry.id == moved)
            .expect("B's page is intact");
        assert_eq!(entry.title, "Moved");
    }
}

#[test]
fn after_a_completed_move_a_fresh_insert_into_the_old_workspace_is_refused() {
    let mut f = Fixture::new();
    let (a, b) = two_workspaces(&mut f);
    let (moved, _) = f
        .store
        .create_document(a, "Moved", "page", None, None, when(1))
        .unwrap();
    f.store
        .transfer_documents(a, b, moved, None, 0, when(2))
        .unwrap();
    assert!(
        f.repo(a).document(moved).unwrap().is_none(),
        "A's bytes are gone"
    );

    assert_eq!(retry(&mut f, a, moved), [Err(Code::DocumentExists)]);
    assert_untouched(&mut f, a, moved);
    assert_eq!(f.store.locate(moved).unwrap(), Some(b));
}

#[test]
fn a_delayed_request_after_a_move_and_a_removal_for_good_does_not_revive_the_page() {
    let mut f = Fixture::new();
    let (a, b) = two_workspaces(&mut f);
    let (moved, _) = f
        .store
        .create_document(a, "Moved", "page", None, None, when(1))
        .unwrap();
    f.store
        .transfer_documents(a, b, moved, None, 0, when(2))
        .unwrap();
    // Removed for good in B: the purge event, then the entry.
    let system = loro::LoroDoc::new();
    system
        .get_map("pages")
        .ensure_mergeable_map("purged")
        .unwrap()
        .ensure_mergeable_map(&moved.to_storage())
        .unwrap()
        .insert("event", "removed")
        .unwrap();
    system.commit();
    f.store
        .import_document(
            b,
            "",
            "koru-system",
            None,
            system.export(loro::ExportMode::snapshot()).unwrap(),
            when(3),
        )
        .unwrap();
    f.edit_list(b, |list| {
        list.remove_document(moved).unwrap();
    });

    assert_eq!(retry(&mut f, a, moved), [Err(Code::DocumentExists)]);
    assert_eq!(retry(&mut f, b, moved), [Err(Code::DocumentExists)]);
    for workspace in [a, b] {
        assert_untouched(&mut f, workspace, moved);
    }
}

#[test]
fn an_id_another_workspace_keeps_is_refused_and_its_location_is_untouched() {
    let mut f = Fixture::new();
    let (a, b) = two_workspaces(&mut f);
    let (theirs, _) = f
        .store
        .create_document(b, "Theirs", "page", None, None, when(1))
        .unwrap();

    assert_eq!(retry(&mut f, a, theirs), [Err(Code::DocumentExists)]);
    assert_untouched(&mut f, a, theirs);
    assert!(f.repo(a).document(theirs).unwrap().is_none());
    assert_eq!(f.store.locate(theirs).unwrap(), Some(b));
}

#[test]
fn a_location_with_no_list_entry_behind_it_still_refuses_a_fresh_insert() {
    let mut f = Fixture::new();
    let (a, b) = two_workspaces(&mut f);
    // B holds a body its list does not name, and the catalog names B: an
    // empty body sync provisioned, or a stale row.
    let held = DocumentId::new();
    let mut repo = f.repo(b);
    repo.create_document(held, DocumentKind::Document, when(1))
        .unwrap();
    repo.commit_updates(&koru_store_core::ports::UpdateBatch {
        document: held,
        updates: vec![page("held")],
        version_vector: Vec::new(),
        frontiers: Vec::new(),
        received_at: when(1),
        origins: vec![UpdateOrigin::Store],
    })
    .unwrap();
    f.catalog_control
        .execute(
            "INSERT INTO document_locations (document_id, workspace_id) VALUES (?1, ?2)",
            params![held.to_storage(), b.to_storage()],
        )
        .unwrap();

    assert_eq!(retry(&mut f, a, held), [Err(Code::DocumentExists)]);
    assert_untouched(&mut f, a, held);
    assert!(f.repo(a).document(held).unwrap().is_none());
}

/// D44: B's list claims the Web clips page, and nothing else about it has
/// arrived — no body, no location. A first save into A would list the same
/// page in two workspaces.
#[test]
fn a_together_parent_another_list_holds_is_refused_whole() {
    let mut f = Fixture::new();
    let (a, b) = two_workspaces(&mut f);
    let web_clips = DocumentId::new();
    f.edit_list(b, |list| {
        list.add_document_at(web_clips, "Web clips", "page", None, None)
            .unwrap();
    });
    assert_eq!(f.store.locate(web_clips).unwrap(), None);
    let before = f.live_list(a).version();

    let clip = DocumentId::new();
    let (outcomes, room) = f.import(
        a,
        BatchImportMode::Together,
        vec![
            entry(web_clips, "Web clips", None, "web clips"),
            entry(clip, "Clip", Some(web_clips), "clip"),
        ],
    );
    // The clip's slot answers `document_exists`, never a generic failure, so
    // it reaches the helper's read-back.
    assert_eq!(
        outcomes,
        [Err(Code::DocumentExists), Err(Code::DocumentExists)]
    );
    assert!(room.is_empty());
    assert_eq!(f.live_list(a).version(), before, "A's list is unchanged");
    assert!(f.repo(a).document(clip).unwrap().is_none());
    assert!(f.repo(a).document(web_clips).unwrap().is_none());

    // Without `together`, an importer that names its own fresh parent is
    // not asked to pay for the look across workspaces.
    let (folder, note) = (DocumentId::new(), DocumentId::new());
    let (outcomes, _) = f.import(
        a,
        BatchImportMode::EachOnItsOwn,
        vec![
            entry(folder, "Folder", None, "folder"),
            entry(note, "Note", Some(folder), "note"),
        ],
    );
    assert_eq!(outcomes, [Ok(folder), Ok(note)]);
}
