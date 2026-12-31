// SPDX-License-Identifier: MPL-2.0

//! A task page's document with two entries in the list (web clipper D37,
//! D45). Its id is derived (`page_document_id`), so two devices that each
//! make the page before they meet leave two entries for it, each with its
//! own child. Removing the page tree for good removes both, and the
//! tombstone names exactly what the removal took.

use super::*;
use crate::system::tests::FakeStore;
use koru_store_core::manifest::Manifest;
use std::collections::BTreeSet;

#[test]
fn a_task_page_with_two_entries_is_removed_whole_and_its_tombstone_names_what_was_removed() {
    for a_wins in [true, false] {
        let workspace = WorkspaceId::new();
        let mut ws = Workspace::new(WorkspaceDoc::create(workspace, "fixture").unwrap());
        ws.current = Some(workspace);
        let system_id = DocumentId::new();
        let parent = DocumentId::new();
        let page = PageKey::Bucket(koru_core::tasks::Bucket::Today);
        let page_doc = page_document_id(workspace, page, 0);
        let (note_a, note_b) = (DocumentId::new(), DocumentId::new());
        let mut system = koru_core::system::SystemDoc::create().unwrap();
        system.add_page_generation(page, 0).unwrap();
        let store = std::sync::Arc::new(FakeStore::new([(system_id, system)]));
        ws.system_store_for_tests = Some(store.clone());

        let at = koru_store_core::model::Timestamp::from_millis(1);
        let mut a = Manifest::create(explore::store_workspace(workspace), "fixture", at).unwrap();
        a.add_document(
            explore::store_document(system_id),
            "",
            koru_core::explore::KIND_SYSTEM,
            None,
        )
        .unwrap();
        a.add_document(
            explore::store_document(parent),
            "parent",
            koru_core::explore::KIND_DOCUMENT,
            None,
        )
        .unwrap();
        let mut b = Manifest::from_snapshot(&a.export_snapshot().unwrap()).unwrap();
        let (pa, pb) = if a_wins { (1, 2) } else { (2, 1) };
        a.set_peer_id(pa).unwrap();
        b.set_peer_id(pb).unwrap();
        for (side, note) in [(&mut a, note_a), (&mut b, note_b)] {
            side.add_document(
                explore::store_document(page_doc),
                "Today",
                koru_core::explore::KIND_DOCUMENT,
                Some(explore::store_document(parent)),
            )
            .unwrap();
            side.add_document(
                explore::store_document(note),
                "note",
                koru_core::explore::KIND_DOCUMENT,
                Some(explore::store_document(page_doc)),
            )
            .unwrap();
        }
        a.import(&b.export_all_updates().unwrap()).unwrap();
        a.trash_document(
            explore::store_document(parent),
            koru_store_core::model::Timestamp::from_millis(2),
            None,
        )
        .unwrap();
        let listed = |m: &Manifest| -> BTreeSet<DocumentId> {
            m.entries()
                .into_iter()
                .map(|e| explore::koru_document(e.id))
                .collect()
        };
        let before = listed(&a);
        ws.manifest = Some(a);

        ws.ensure_system(false);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !ws.system.as_ref().unwrap().pages_loaded() {
            assert!(Instant::now() < deadline);
            ws.system.as_mut().unwrap().tick();
            std::thread::yield_now();
        }
        let directory = tempfile::tempdir().unwrap();
        ws.store = Some(("test".into(), Some(directory.path().to_path_buf())));
        let sources =
            purge_sources::SnapshotServer::new(workspace, [parent, page_doc, note_a, note_b]);
        ws.client = Some(sources.client());

        assert!(!ws.purge_document(parent).unwrap());
        wait_for_purge_events(&mut ws);
        let recorded: BTreeSet<DocumentId> = ws
            .document_purge_events()
            .unwrap()
            .unwrap()
            .iter()
            .map(|event| DocumentId::from_uuid(event.document_id))
            .collect();
        assert_eq!(
            recorded,
            BTreeSet::from([parent, page_doc, note_a, note_b]),
            "a wins: {a_wins}: the tombstone names the children of both entries"
        );
        let link = store.link(system_id);
        link.acks(
            loro_protocol::BatchId((link.sent().len() as u64).to_le_bytes()),
            loro_protocol::UpdateStatusCode::Ok,
        );
        ws.system.as_mut().unwrap().tick();
        assert!(ws.purge_document(parent).unwrap());

        let manifest = ws.manifest.as_ref().unwrap();
        let after = listed(manifest);
        let removed: BTreeSet<_> = before.difference(&after).copied().collect();
        assert_eq!(
            removed, recorded,
            "a wins: {a_wins}: removed exactly what it recorded"
        );
        assert!(
            !manifest.contains(explore::store_document(page_doc)),
            "a wins: {a_wins}: the second entry did not come back"
        );
        let reloaded = Manifest::from_snapshot(&manifest.export_snapshot().unwrap()).unwrap();
        assert_eq!(listed(&reloaded), after);
    }
}
