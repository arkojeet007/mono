// SPDX-License-Identifier: MPL-2.0

//! `POST /v1/workspaces/{id}/documents/{document}/trash`, the route the web
//! clipper's Undo calls (`docs/features/web-clipper/PLAN.final.md`,
//! Increment 6; TECHNICAL §10 "Trash", D39): each answer, and sign-off
//! checks 2 and 3 through the router with the room a window would have
//! joined.

use super::*;

impl Fixture {
    async fn trash(&self, document: DocumentId) -> Response {
        self.send(
            Request::post(format!(
                "/v1/workspaces/{}/documents/{document}/trash",
                self.workspace
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
    }

    /// The route's answer: done, or the HTTP status and the code.
    async fn undo(&self, document: DocumentId) -> Result<(), (u16, String)> {
        let response = self.trash(document).await;
        let status = response.status().as_u16();
        if status == 200 {
            return Ok(());
        }
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        Err((status, body["code"].as_str().unwrap().to_owned()))
    }

    fn page(&self, parent: Option<DocumentId>) -> DocumentId {
        self.state
            .store
            .lock()
            .unwrap()
            .create_document(self.workspace, "Page", "page", parent, None, at(1))
            .unwrap()
            .0
    }

    /// A peer's change to the list, accepted and written, as sync would.
    fn peer_edit(&self, edit: impl FnOnce(&mut Manifest)) {
        let mut store = self.state.store.lock().unwrap();
        let mut peer =
            Manifest::from_snapshot(&store.snapshot(self.workspace, self.manifest).unwrap())
                .unwrap();
        let before = peer.version();
        edit(&mut peer);
        store
            .apply_update(
                self.workspace,
                self.manifest,
                peer.export_updates_since(&before).unwrap(),
                at(2),
                None,
            )
            .unwrap();
        store.flush(self.workspace, self.manifest, at(2)).unwrap();
    }

    /// A sync batch carrying `edit`, whose first frame is accepted and whose
    /// second is refused: the edit waits to be written, and no one is told.
    async fn queued_peer_edit(&self, edit: impl FnOnce(&mut Manifest)) {
        let mut peer = self.list().await;
        let before = peer.version();
        edit(&mut peer);
        let frame = peer.export_updates_since(&before).unwrap();
        let outcome = crate::protocol::handle(
            &mut self.state.store.lock().unwrap(),
            &Caller {
                scopes: Scope::ALL.to_vec(),
                label: "peer".into(),
            },
            ProtocolMessage::DocUpdate {
                crdt: CrdtType::Loro,
                room_id: Room::Manifest(self.workspace).to_id(),
                updates: vec![frame, vec![7; 9]],
                batch_id: BatchId([2; 8]),
            },
            at(2),
        );
        assert!(outcome.broadcast.is_none(), "a refused batch tells no one");
    }

    /// The list as a restart would replay it, from a second handle on disk.
    fn durable_list(&self) -> Manifest {
        let repo = koru_store_core::service::Backend::open_workspace(
            &SqliteBackend::new(self.dir.as_ref().unwrap().path()),
            self.workspace,
        )
        .unwrap();
        let durable = match koru_store_core::recovery::open_document(&repo, self.manifest).unwrap()
        {
            koru_store_core::ports::Opened::Normal(live) => live.export_snapshot().unwrap(),
            _ => panic!("the durable list did not replay"),
        };
        Manifest::from_snapshot(&durable).unwrap()
    }

    fn listed_in_trash(&self, document: DocumentId) -> Option<bool> {
        self.state
            .store
            .lock()
            .unwrap()
            .documents(self.workspace)
            .unwrap()
            .iter()
            .find(|listed| listed.id == document)
            .map(|listed| listed.trashed_at.is_some())
    }
}

fn refused(code: Code) -> Result<(), (u16, String)> {
    Err((409, code.as_str().to_owned()))
}

#[tokio::test]
async fn each_answer() {
    let f = Fixture::in_memory();
    let page = f.page(None);
    let mut room = f.join();

    // Listed outside Trash: done, and the room is told.
    assert_eq!(f.undo(page).await, Ok(()));
    assert!(f.list().await.is_trashed(page));
    assert_eq!(f.listed_in_trash(page), Some(true));
    assert_eq!(apply_room(&mut f.list().await, &mut room), 1);

    // Again: already in Trash, nothing changes, no one is told.
    let before = f.list().await.version();
    assert_eq!(f.undo(page).await, refused(Code::DocumentInTrash));
    assert_eq!(f.list().await.version(), before);
    assert!(room.try_recv().is_err());

    // Under a parent in Trash: in Trash by inheritance.
    let parent = f.page(None);
    let child = f.page(Some(parent));
    assert_eq!(f.undo(parent).await, Ok(()));
    assert_eq!(f.undo(child).await, refused(Code::DocumentInTrash));

    // Once held and taken off the list (removed for good, or moved away).
    let gone = f.page(None);
    f.peer_edit(|list| {
        list.remove_document(gone).unwrap();
    });
    assert!(!f.list().await.contains(gone));
    assert_eq!(f.undo(gone).await, refused(Code::DocumentRemoved));

    // Never this workspace's.
    assert_eq!(
        f.undo(DocumentId::new()).await,
        Err((404, Code::DocumentNotFound.as_str().to_owned()))
    );

    // Not an id.
    let response = f
        .send(
            Request::post(format!(
                "/v1/workspaces/{}/documents/not-an-id/trash",
                f.workspace
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await;
    assert_eq!(response.status().as_u16(), 400);
    let _ = room.try_recv();
    assert!(room.try_recv().is_err());
}

#[tokio::test]
async fn a_purge_event_answers_removed() {
    let f = Fixture::in_memory();
    let page = f.page(None);
    // A purge event in the workspace's system document, as the window
    // writes it when Trash is emptied, and the page taken off the list.
    {
        let mut store = f.state.store.lock().unwrap();
        let system = store
            .create_document(f.workspace, "System", "koru-system", None, None, at(1))
            .unwrap()
            .0;
        let doc = loro::LoroDoc::new();
        doc.get_map("pages")
            .insert_container("purged", loro::LoroMap::new())
            .unwrap()
            .insert(&page.to_string(), 1)
            .unwrap();
        doc.commit();
        store
            .apply_update(
                f.workspace,
                system,
                doc.export(loro::ExportMode::Snapshot).unwrap(),
                at(2),
                None,
            )
            .unwrap();
        store.flush(f.workspace, system, at(2)).unwrap();
    }
    // Purged and never held by this list's history is still removed.
    let purged_elsewhere = DocumentId::new();
    {
        let mut store = f.state.store.lock().unwrap();
        let system = store
            .documents(f.workspace)
            .unwrap()
            .into_iter()
            .find(|entry| entry.kind == "koru-system")
            .unwrap()
            .id;
        let mut doc =
            loro::LoroDoc::from_snapshot(&store.snapshot(f.workspace, system).unwrap()).unwrap();
        let before = doc.oplog_vv();
        let purged = doc
            .get_map("pages")
            .get("purged")
            .and_then(|value| value.into_container().ok())
            .and_then(|container| container.into_map().ok())
            .unwrap();
        purged.insert(&purged_elsewhere.to_string(), 1).unwrap();
        doc.commit();
        let _ = &mut doc;
        store
            .apply_update(
                f.workspace,
                system,
                doc.export(loro::ExportMode::updates(&before)).unwrap(),
                at(3),
                None,
            )
            .unwrap();
        store.flush(f.workspace, system, at(3)).unwrap();
    }
    assert_eq!(
        f.undo(purged_elsewhere).await,
        refused(Code::DocumentRemoved)
    );
    // The page itself is still listed: Trash first, as the window would.
    assert_eq!(f.undo(page).await, Ok(()));
}

/// Increment 2's queued-change test, through this route: the earlier change
/// is written before the Trash, and the window that joined before the
/// refused batch sees both from the room's actual messages.
#[tokio::test]
async fn a_queued_change_is_written_first_and_reaches_an_open_window() {
    let f = Fixture::in_memory();
    let page = f.page(None);
    let mut observer = f.list().await;
    let mut room = f.join();
    let earlier = f.refused_sync_batch().await;
    let (_, seq) = f.snapshot(f.manifest).await;
    assert_eq!(seq, None, "queued: not evidence");

    assert_eq!(f.undo(page).await, Ok(()));
    let (bytes, seq) = f.snapshot(f.manifest).await;
    assert!(seq.is_some(), "written");
    let list = Manifest::from_snapshot(&bytes).unwrap();
    assert!(list.is_trashed(page) && list.contains(earlier));

    // Sign-off check 3.
    assert!(!observer.contains(earlier) && !observer.is_trashed(page));
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.contains(earlier) && observer.is_trashed(page));
}

/// Sign-off check 2: a Trash edit still waiting to be written is not
/// evidence (the list read carries no sequence), and the route decides only
/// after writing it, so a repeated Undo is told the page is in Trash from
/// committed evidence.
#[tokio::test]
async fn a_queued_trash_edit_is_not_evidence_and_a_written_one_is() {
    let f = Fixture::in_memory();
    let page = f.page(None);
    let mut observer = f.list().await;
    let mut room = f.join();
    f.queued_peer_edit(|list| list.trash_document(page, at(2), None).unwrap())
        .await;
    let (bytes, seq) = f.snapshot(f.manifest).await;
    assert_eq!(seq, None, "the queued Trash proves nothing yet");
    assert!(Manifest::from_snapshot(&bytes).unwrap().is_trashed(page));

    assert_eq!(f.undo(page).await, refused(Code::DocumentInTrash));
    let (bytes, seq) = f.snapshot(f.manifest).await;
    assert!(seq.is_some(), "the route wrote it before deciding");
    assert!(Manifest::from_snapshot(&bytes).unwrap().is_trashed(page));
    // Refused, and still the window that joined before the refused batch is
    // sent the edit the route wrote (sign-off check 3).
    assert!(!observer.is_trashed(page));
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.is_trashed(page));
    // A second Undo drains nothing and sends nothing.
    assert_eq!(f.undo(page).await, refused(Code::DocumentInTrash));
    assert!(room.try_recv().is_err());
}

/// Sign-off check 2: Undo's own commit fails after a good pre-flush. The
/// list in memory is the prior live list (with the drained change, without
/// the deletion), nothing is sent, and the next import does not carry the
/// deletion, in memory, to the room, or on disk.
#[tokio::test]
async fn a_failed_commit_after_a_good_pre_flush_restores_the_live_list() {
    let f = Fixture::in_a_temporary_directory();
    let page = f.page(None);
    let mut observer = f.list().await;
    let mut room = f.join();
    let earlier = f.refused_sync_batch().await;
    // The first write to the list (the pre-flush) goes through; the second
    // (Undo's own commit) is refused.
    f.on_workspace_db(&format!(
        "CREATE TABLE fault_seen (n INTEGER NOT NULL);
         INSERT INTO fault_seen VALUES (0);
         CREATE TRIGGER count_list AFTER INSERT ON loro_updates WHEN NEW.document_id = '{m}'
         BEGIN UPDATE fault_seen SET n = n + 1; END;
         CREATE TRIGGER second_list BEFORE INSERT ON loro_updates
           WHEN NEW.document_id = '{m}' AND (SELECT n FROM fault_seen) >= 1
         BEGIN SELECT RAISE(ABORT, 'injected fault'); END;",
        m = f.manifest.to_storage()
    ));

    assert_eq!(
        f.undo(page).await,
        Err((503, Code::StorageFailed.as_str().to_owned()))
    );
    f.on_workspace_db("DROP TRIGGER second_list; DROP TRIGGER count_list; DROP TABLE fault_seen;");
    let durable = f.durable_list();
    assert!(durable.contains(earlier), "the pre-flush was good");
    assert!(!durable.is_trashed(page));
    let (bytes, seq) = f.snapshot(f.manifest).await;
    assert!(seq.is_some(), "the live list is a written one");
    let live = Manifest::from_snapshot(&bytes).unwrap();
    assert!(live.contains(earlier) && !live.is_trashed(page));
    // The window is sent the change the pre-flush wrote, not the deletion.
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.contains(earlier) && !observer.is_trashed(page));

    let clip = DocumentId::new();
    assert_eq!(
        f.answers(vec![new_document(clip, None, "clip")], true)
            .await,
        [Ok(clip)]
    );
    let live = f.list().await;
    assert!(live.contains(clip) && !live.is_trashed(page));
    let durable = f.durable_list();
    assert!(durable.contains(clip) && !durable.is_trashed(page));
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.contains(clip) && observer.contains(earlier));
    assert!(
        !observer.is_trashed(page),
        "the room never carries the deletion"
    );
    // And Undo, tried again, does what it was asked.
    assert_eq!(f.undo(page).await, Ok(()));
}

/// Sign-off checks 2 and 3: once Undo's change is written, a listing that
/// cannot be rewritten does not undo it. The deletion is kept, the window
/// that joined before the refused batch sees it (and the drained change),
/// and the durable list replays both.
#[tokio::test]
async fn a_failed_reindex_after_a_good_commit_keeps_and_sends_the_deletion() {
    let f = Fixture::in_a_temporary_directory();
    let page = f.page(None);
    let mut observer = f.list().await;
    let mut room = f.join();
    let earlier = f.refused_sync_batch().await;
    f.on_workspace_db(&format!(
        "CREATE TRIGGER listing BEFORE INSERT ON documents
           WHEN NEW.doc_id = '{}' AND NEW.trashed_at IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'injected fault'); END;",
        page.to_storage()
    ));

    assert_eq!(f.undo(page).await, Ok(()));
    assert_eq!(
        f.listed_in_trash(page),
        Some(false),
        "the fault did hold the listing back"
    );
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.is_trashed(page) && observer.contains(earlier));
    let durable = f.durable_list();
    assert!(durable.is_trashed(page) && durable.contains(earlier));
    assert!(f.list().await.is_trashed(page));
    // A repeated Undo is told it is done, from the written list.
    assert_eq!(f.undo(page).await, refused(Code::DocumentInTrash));
}

/// A pre-flush that fails stops the route before anything is written, and
/// tells no one.
#[tokio::test]
async fn an_earlier_change_that_cannot_be_written_stops_undo() {
    let f = Fixture::in_a_temporary_directory();
    let page = f.page(None);
    let mut room = f.join();
    f.refused_sync_batch().await;
    f.on_workspace_db(&format!(
        "CREATE TRIGGER list_commit BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'
         BEGIN SELECT RAISE(ABORT, 'injected fault'); END;",
        f.manifest.to_storage()
    ));
    assert_eq!(
        f.undo(page).await,
        Err((503, Code::StorageFailed.as_str().to_owned()))
    );
    f.on_workspace_db("DROP TRIGGER list_commit;");
    assert!(!f.durable_list().is_trashed(page));
    assert!(room.try_recv().is_err());
}
