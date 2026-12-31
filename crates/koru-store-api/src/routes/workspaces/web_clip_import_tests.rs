// SPDX-License-Identifier: MPL-2.0

//! `POST /v1/workspaces/{id}/documents/import` as the web clipper's helper
//! meets it (`docs/features/web-clipper/PLAN.final.md`, Increment 2): through
//! the router, with the room a window would have joined.

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use axum::response::Response;
use koru_store_core::errors::Code;
use koru_store_core::ids::{DocumentId, WorkspaceId};
use koru_store_core::manifest::Manifest;
use koru_store_core::service::Store;
use koru_store_core::{Locale, Scope, Timestamp};
use koru_store_sqlite::{SqliteBackend, SqliteCatalog};
use koru_store_wire::{DOCUMENT_SEQ_HEADER, ImportDocuments, ImportedDocuments, NewDocument};
use loro_protocol::protocol::{BatchId, CrdtType, ProtocolMessage};
use tokio::sync::mpsc;
use tower::ServiceExt as _;

use crate::rooms::Room;
use crate::{AppState, auth::Caller};

fn at(ms: i64) -> Timestamp {
    Timestamp::from_millis(1_770_000_000_000 + ms)
}

fn page(text: &str) -> Vec<u8> {
    let doc = loro::LoroDoc::new();
    doc.get_text("body").insert(0, text).unwrap();
    doc.commit();
    doc.export(loro::ExportMode::Snapshot).unwrap()
}

fn text_of(snapshot: &[u8]) -> String {
    loro::LoroDoc::from_snapshot(snapshot)
        .unwrap()
        .get_text("body")
        .to_string()
}

fn new_document(id: DocumentId, parent: Option<DocumentId>, text: &str) -> NewDocument {
    NewDocument {
        id: Some(id),
        title: text.into(),
        kind: "page".into(),
        mime: None,
        parent,
        index: None,
        trashed_at: None,
        snapshot: Some(page(text)),
    }
}

struct Fixture {
    state: Arc<AppState>,
    workspace: WorkspaceId,
    manifest: DocumentId,
    dir: Option<tempfile::TempDir>,
}

impl Fixture {
    fn in_memory() -> Self {
        Self::over(
            Store::open(
                SqliteCatalog::in_memory().unwrap(),
                SqliteBackend::in_memory(),
            )
            .unwrap(),
            None,
        )
    }

    /// For the faults only: a fault needs a second connection to the
    /// workspace's database, which a store in memory does not hand out.
    fn in_a_temporary_directory() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(
            SqliteCatalog::open(&dir.path().join("catalog.db")).unwrap(),
            SqliteBackend::new(dir.path()),
        )
        .unwrap();
        Self::over(store, Some(dir))
    }

    fn over(mut store: crate::KoruStore, dir: Option<tempfile::TempDir>) -> Self {
        let profile = store
            .create_profile("Owner", None, None, Locale::parse("en").unwrap(), at(0))
            .unwrap();
        let workspace = store.create_workspace(profile.id, "A", at(0)).unwrap().id;
        let manifest = store.manifest_id(workspace).unwrap();
        Self {
            state: Arc::new(AppState::new(
                store,
                "<test>".into(),
                "web-clip-test".into(),
                at(0).millis(),
            )),
            workspace,
            manifest,
            dir,
        }
    }

    fn another_workspace(&self) -> WorkspaceId {
        let mut store = self.state.store.lock().unwrap();
        let owner = store.workspace(self.workspace).unwrap().owner;
        store.create_workspace(owner, "B", at(0)).unwrap().id
    }

    async fn send(&self, request: Request<Body>) -> Response {
        let mut request = request;
        request.extensions_mut().insert(Caller {
            scopes: vec![Scope::EditDocuments, Scope::ReadDocuments],
            label: "test".into(),
        });
        crate::router_for_trusted_requests(self.state.clone())
            .oneshot(request)
            .await
            .unwrap()
    }

    async fn import(&self, documents: Vec<NewDocument>, together: bool) -> Response {
        let body = serde_json::to_vec(&ImportDocuments {
            documents,
            together,
        })
        .unwrap();
        self.send(
            Request::post(format!(
                "/v1/workspaces/{}/documents/import",
                self.workspace
            ))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap(),
        )
        .await
    }

    async fn answers(
        &self,
        documents: Vec<NewDocument>,
        together: bool,
    ) -> Vec<Result<DocumentId, String>> {
        let response = self.import(documents, together).await;
        assert!(response.status().is_success(), "{}", response.status());
        let answer: ImportedDocuments =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        answer
            .documents
            .into_iter()
            .map(|answer| answer.id.ok_or_else(|| answer.code.unwrap()))
            .collect()
    }

    /// The public snapshot route: the bytes, and the durable sequence when
    /// the Store can vouch that they are written.
    async fn snapshot(&self, document: DocumentId) -> (Vec<u8>, Option<String>) {
        let response = self
            .send(
                Request::post(format!(
                    "/v1/workspaces/{}/snapshot/{document}",
                    self.workspace
                ))
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::empty())
                .unwrap(),
            )
            .await;
        assert!(response.status().is_success(), "{}", response.status());
        let seq = response
            .headers()
            .get(DOCUMENT_SEQ_HEADER)
            .map(|value| value.to_str().unwrap().to_owned());
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (bytes, seq)
    }

    async fn list(&self) -> Manifest {
        Manifest::from_snapshot(&self.snapshot(self.manifest).await.0).unwrap()
    }

    /// A window in the list's room.
    fn join(&self) -> mpsc::UnboundedReceiver<Vec<u8>> {
        let (sender, receiver) = mpsc::unbounded_channel();
        assert!(self.state.rooms.join(
            Room::Manifest(self.workspace),
            self.state.rooms.next_connection(),
            sender
        ));
        receiver
    }

    /// A sync batch whose first frame is accepted and whose second is
    /// refused: the batch returns before its flush and its broadcast, and
    /// leaves the first frame waiting to be written.
    async fn refused_sync_batch(&self) -> DocumentId {
        let earlier = DocumentId::new();
        let mut peer = self.list().await;
        let before = peer.version();
        peer.add_document(earlier, "Earlier", "page", None).unwrap();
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
                batch_id: BatchId([1; 8]),
            },
            at(1),
        );
        assert!(outcome.broadcast.is_none(), "a refused batch tells no one");
        earlier
    }

    /// Run SQL on the workspace's database beside the Store's own
    /// connection: how a test puts a fault on one write.
    fn on_workspace_db(&self, sql: &str) {
        let dir = self.dir.as_ref().expect("a store on disk");
        koru_store_sqlite::db::open(&SqliteBackend::new(dir.path()).workspace_db(self.workspace))
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }
}

/// What a window receives, applied the way a window applies it.
fn apply_room(observer: &mut Manifest, room: &mut mpsc::UnboundedReceiver<Vec<u8>>) -> usize {
    let mut messages = 0;
    while let Ok(frame) = room.try_recv() {
        let Ok(ProtocolMessage::DocUpdate { updates, .. }) =
            loro_protocol::encoding::decode(&frame)
        else {
            continue;
        };
        for update in updates {
            observer.import(&update).unwrap();
        }
        messages += 1;
    }
    messages
}

#[tokio::test]
async fn a_queued_change_is_not_evidence_until_the_import_writes_it() {
    let f = Fixture::in_memory();
    let mut observer = f.list().await;
    let mut room = f.join();
    let earlier = f.refused_sync_batch().await;

    // Sign-off check 2: the list read while the change is queued carries no
    // sequence, so the helper cannot count it as a fact.
    let (_, seq) = f.snapshot(f.manifest).await;
    assert_eq!(seq, None);

    let clip = DocumentId::new();
    assert_eq!(
        f.answers(vec![new_document(clip, None, "clip")], true)
            .await,
        [Ok(clip)]
    );
    let (bytes, seq) = f.snapshot(f.manifest).await;
    assert!(seq.is_some(), "after the import's flush it is durable");
    let list = Manifest::from_snapshot(&bytes).unwrap();
    assert!(list.contains(clip) && list.contains(earlier));

    // Sign-off check 3: the window that joined before the refused batch sees
    // both from the room's actual messages, without reopening.
    assert!(!observer.contains(earlier));
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.contains(clip) && observer.contains(earlier));
}

#[tokio::test]
async fn an_open_window_sees_the_clip_when_the_listing_cannot_be_rewritten() {
    let f = Fixture::in_a_temporary_directory();
    let mut observer = f.list().await;
    let mut room = f.join();
    let earlier = f.refused_sync_batch().await;
    let clip = DocumentId::new();
    f.on_workspace_db(&format!(
        "CREATE TRIGGER listing BEFORE INSERT ON documents WHEN NEW.doc_id = '{}'
             BEGIN SELECT RAISE(ABORT, 'injected fault'); END;",
        clip.to_storage()
    ));

    assert_eq!(
        f.answers(vec![new_document(clip, None, "clip")], true)
            .await,
        [Ok(clip)]
    );
    assert!(
        !f.state
            .store
            .lock()
            .unwrap()
            .documents(f.workspace)
            .unwrap()
            .iter()
            .any(|listed| listed.id == clip),
        "the fault did hold the listing back"
    );
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.contains(clip) && observer.contains(earlier));
    // Durable replay agrees.
    let repo = koru_store_core::service::Backend::open_workspace(
        &SqliteBackend::new(f.dir.as_ref().unwrap().path()),
        f.workspace,
    )
    .unwrap();
    let durable = match koru_store_core::recovery::open_document(&repo, f.manifest).unwrap() {
        koru_store_core::ports::Opened::Normal(live) => live.export_snapshot().unwrap(),
        _ => panic!("the durable list did not replay"),
    };
    let durable = Manifest::from_snapshot(&durable).unwrap();
    assert!(durable.contains(clip) && durable.contains(earlier));
}

#[tokio::test]
async fn a_claim_by_another_workspace_answers_the_clip_document_exists() {
    let f = Fixture::in_memory();
    let b = f.another_workspace();
    let web_clips = DocumentId::new();
    {
        let mut store = f.state.store.lock().unwrap();
        let list = store.manifest_id(b).unwrap();
        let mut peer = Manifest::from_snapshot(&store.snapshot(b, list).unwrap()).unwrap();
        let before = peer.version();
        peer.add_document(web_clips, "Web clips", "page", None)
            .unwrap();
        store
            .apply_update(
                b,
                list,
                peer.export_updates_since(&before).unwrap(),
                at(1),
                None,
            )
            .unwrap();
        store.flush(b, list, at(1)).unwrap();
    }
    let mut room = f.join();
    let before = f.list().await.version();

    let clip = DocumentId::new();
    let answers = f
        .answers(
            vec![
                new_document(web_clips, None, "web clips"),
                new_document(clip, Some(web_clips), "clip"),
            ],
            true,
        )
        .await;
    // Never a generic failure: the helper's read-back decides (D44).
    assert_eq!(answers[1], Err(Code::DocumentExists.as_str().to_owned()));
    assert_eq!(answers[0], Err(Code::DocumentExists.as_str().to_owned()));
    assert_eq!(f.list().await.version(), before);
    assert!(room.try_recv().is_err(), "nothing reaches the room");
}

#[tokio::test]
async fn a_malformed_entry_in_a_together_request_writes_nothing_and_tells_no_one() {
    let f = Fixture::in_memory();
    let mut room = f.join();
    let before = f.list().await.version();
    let (web_clips, clip) = (DocumentId::new(), DocumentId::new());
    let mut child = new_document(clip, Some(web_clips), "clip");
    child.snapshot = None;

    let answers = f
        .answers(
            vec![new_document(web_clips, None, "web clips"), child],
            true,
        )
        .await;
    let invalid = Err(Code::InvalidRequest.as_str().to_owned());
    assert_eq!(answers, [invalid.clone(), invalid]);
    assert_eq!(f.list().await.version(), before);
    assert!(
        f.state
            .store
            .lock()
            .unwrap()
            .locate(web_clips)
            .unwrap()
            .is_none()
    );
    assert!(room.try_recv().is_err(), "no broadcast");
}

/// A1, through the public wire: an id names one page by the callers'
/// convention, not by anything the Store checks. The first call is cut off
/// after it stores its body (its list commit fails, and so does putting the
/// body back, as a crash would leave it); the retry sends the same id with
/// different text. Only the first text survives.
#[tokio::test]
async fn an_interrupted_save_retried_with_other_text_keeps_the_first() {
    let f = Fixture::in_a_temporary_directory();
    let clip = DocumentId::new();
    f.on_workspace_db(&format!(
        "CREATE TRIGGER list_commit BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'
         BEGIN SELECT RAISE(ABORT, 'injected fault'); END;
         CREATE TRIGGER keep_body BEFORE DELETE ON loro_documents WHEN OLD.id = '{}'
         BEGIN SELECT RAISE(ABORT, 'injected fault'); END;",
        f.manifest.to_storage(),
        clip.to_storage()
    ));
    let response = f
        .import(vec![new_document(clip, None, "first")], true)
        .await;
    assert!(!response.status().is_success());
    f.on_workspace_db("DROP TRIGGER list_commit; DROP TRIGGER keep_body;");
    assert!(
        !f.list().await.contains(clip),
        "cut off before its list entry"
    );

    assert_eq!(
        f.answers(vec![new_document(clip, None, "second")], true)
            .await,
        [Ok(clip)]
    );
    assert!(f.list().await.contains(clip));
    let (bytes, seq) = f.snapshot(clip).await;
    assert!(seq.is_some());
    assert_eq!(text_of(&bytes), "first");
}

/// The import's own commit fails after a good pre-flush (row S0). Nothing of
/// the import is kept, and the earlier change that the flush wrote still
/// reaches the window that joined before the refused batch: every later room
/// message starts after it, so it would not otherwise learn it until it
/// reopened.
#[tokio::test]
async fn a_failed_commit_after_a_good_pre_flush_still_sends_the_drained_change() {
    let f = Fixture::in_a_temporary_directory();
    let mut observer = f.list().await;
    let mut room = f.join();
    let earlier = f.refused_sync_batch().await;
    // The first write to the list (the pre-flush) goes through; the second
    // (the import's own commit) is refused.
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

    let clip = DocumentId::new();
    let response = f.import(vec![new_document(clip, None, "clip")], true).await;
    assert_eq!(response.status().as_u16(), 503);
    f.on_workspace_db("DROP TRIGGER second_list; DROP TRIGGER count_list; DROP TABLE fault_seen;");

    let (bytes, seq) = f.snapshot(f.manifest).await;
    assert!(seq.is_some(), "the live list is a written one");
    let live = Manifest::from_snapshot(&bytes).unwrap();
    assert!(live.contains(earlier) && !live.contains(clip));
    assert!(!observer.contains(earlier));
    assert_eq!(apply_room(&mut observer, &mut room), 1);
    assert!(observer.contains(earlier) && !observer.contains(clip));
    assert!(room.try_recv().is_err());
}

mod trash;
