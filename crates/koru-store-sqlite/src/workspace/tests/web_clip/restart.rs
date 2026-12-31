// SPDX-License-Identifier: MPL-2.0

//! P3 holds for as long as the leftover exists, not for a number of days:
//! an interrupted first write is finished after a restart, after two
//! checkpoints have pruned its first update, and with the clock eight days
//! on (past the seeded create's seven-day receipt). Real files, under an
//! isolated `KORU_ROOT`.

use super::*;
use koru_store_core::lifecycle::LiveDocument;

fn isolated_directory() -> tempfile::TempDir {
    let root = std::path::PathBuf::from(
        std::env::var_os("KORU_ROOT").expect("isolated KORU_ROOT required"),
    );
    assert!(root.is_absolute());
    assert_eq!(root.file_name().unwrap(), "web-clip-test-root");
    assert_eq!(root.parent().unwrap().file_name().unwrap(), "target");
    std::fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root).unwrap()
}

#[test]
fn an_interrupted_first_write_is_finished_after_a_restart_two_checkpoints_and_eight_days() {
    let root = isolated_directory();
    let catalog = root.path().join("catalog.db");
    let open = || {
        Store::open(
            SqliteCatalog::open(&catalog).unwrap(),
            SqliteBackend::new(root.path()),
        )
        .unwrap()
    };
    let mut store = open();
    let owner = store
        .create_profile("Owner", None, None, Locale::default(), when(0))
        .unwrap()
        .id;
    let workspace = store.create_workspace(owner, "W", when(0)).unwrap().id;
    drop(store);

    // The body an interrupted import stored, edited once, and checkpointed
    // twice: the second checkpoint prunes the first update.
    let id = DocumentId::new();
    let mut repo = SqliteBackend::new(root.path())
        .open_workspace(workspace)
        .unwrap();
    repo.create_document(id, DocumentKind::Document, when(1))
        .unwrap();
    let doc = loro::LoroDoc::from_snapshot(&page("first")).unwrap();
    let batch = |bytes: Vec<u8>, at: Timestamp| koru_store_core::ports::UpdateBatch {
        document: id,
        updates: vec![bytes],
        version_vector: Vec::new(),
        frontiers: Vec::new(),
        received_at: at,
        origins: vec![UpdateOrigin::Store],
    };
    repo.commit_updates(&batch(page("first"), when(1))).unwrap();
    let checkpoint = |doc: &loro::LoroDoc, seq: u64, at: Timestamp| {
        LiveDocument::from_snapshot(id, &doc.export(loro::ExportMode::Snapshot).unwrap())
            .unwrap()
            .checkpoint(seq, at)
            .unwrap()
    };
    repo.commit_checkpoint(id, &checkpoint(&doc, 1, when(1)))
        .unwrap();
    let before = doc.oplog_vv();
    let body = doc.get_text("body");
    body.insert(body.len_unicode(), " edited").unwrap();
    doc.commit();
    repo.commit_updates(&batch(
        doc.export(loro::ExportMode::updates(&before)).unwrap(),
        when(2),
    ))
    .unwrap();
    repo.commit_checkpoint(id, &checkpoint(&doc, 2, when(2)))
        .unwrap();
    assert_eq!(repo.checkpoints(id).unwrap().len(), 2);
    assert_eq!(
        repo.update_count(id).unwrap(),
        1,
        "the first update is pruned"
    );
    drop(repo);

    let eight_days_on = when(8 * 24 * 60 * 60 * 1000);
    let mut store = open();
    let (outcomes, room) = store
        .import_documents_with(
            workspace,
            vec![entry(id, "Clip", None, "second")],
            BatchImportMode::Together,
            eight_days_on,
        )
        .unwrap();
    assert_eq!(codes(outcomes), [Ok(id)]);
    assert!(!room.is_empty());
    drop(store);

    let mut store = open();
    assert_eq!(
        text_of(&store.snapshot(workspace, id).unwrap()),
        "first edited"
    );
    assert!(
        store
            .documents(workspace)
            .unwrap()
            .iter()
            .any(|listed| listed.id == id)
    );
    assert_eq!(store.locate(id).unwrap(), Some(workspace));
}
