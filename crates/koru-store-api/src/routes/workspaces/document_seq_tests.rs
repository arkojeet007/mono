// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use koru_store_core::errors::Code;
use koru_store_core::ids::{DocumentId, WorkspaceId};
use koru_store_core::service::Store;
use koru_store_core::{Locale, Scope, Timestamp};
use koru_store_sqlite::{SqliteBackend, SqliteCatalog};
use koru_store_wire::DOCUMENT_SEQ_HEADER;
use loro::{ExportMode, LoroDoc};
use tower::ServiceExt as _;

use crate::{AppState, auth::Caller};

const MIME: &str = "application/octet-stream";

fn at(ms: i64) -> Timestamp {
    Timestamp::from_millis(1_770_000_000_000 + ms)
}

struct Fixture {
    state: Arc<AppState>,
    workspace: WorkspaceId,
    document: DocumentId,
}

impl Fixture {
    fn new() -> Self {
        let mut store = Store::open(
            SqliteCatalog::in_memory().unwrap(),
            SqliteBackend::in_memory(),
        )
        .unwrap();
        let profile = store
            .create_profile("Owner", None, None, Locale::parse("en").unwrap(), at(0))
            .unwrap();
        let workspace = store.create_workspace(profile.id, "W", at(0)).unwrap().id;
        let seed = LoroDoc::new();
        seed.get_text("body").insert(0, "first").unwrap();
        let document = store
            .import_document(
                workspace,
                "title",
                "page",
                None,
                seed.export(ExportMode::Snapshot).unwrap(),
                at(1),
            )
            .unwrap()
            .0;
        // Every flush after this makes a checkpoint. The second prunes the
        // earlier rows, so counting retained updates cannot pass this test.
        store.checkpoints.every_updates = 1;
        Self {
            state: Arc::new(AppState::new(
                store,
                "<memory>".into(),
                "sequence-test".into(),
                at(1).millis(),
            )),
            workspace,
            document,
        }
    }

    async fn post(&self, route: &str, body: Vec<u8>, mime: &str, scope: Scope) -> Response {
        let mut request = Request::post(format!(
            "/v1/workspaces/{}/{route}/{}",
            self.workspace, self.document
        ))
        .header(header::CONTENT_TYPE, mime)
        .body(Body::from(body))
        .unwrap();
        request.extensions_mut().insert(Caller {
            scopes: vec![scope],
            label: "test".into(),
        });
        crate::router_for_trusted_requests(self.state.clone())
            .oneshot(request)
            .await
            .unwrap()
    }

    async fn read(&self, route: &str, body: Vec<u8>, seq: u64) -> Vec<u8> {
        let response = self.post(route, body, MIME, Scope::ReadDocuments).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], MIME);
        assert_eq!(response.headers()[DOCUMENT_SEQ_HEADER], seq.to_string());
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }
}

#[tokio::test]
async fn document_seq_tracks_commits_through_checkpoint_pruning() {
    let f = Fixture::new();
    let observer = LoroDoc::new();
    let seed = f.read("snapshot", vec![], 1).await;
    observer.import(&seed).unwrap();
    assert_eq!(observer.get_text("body").to_string(), "first");
    let writer = LoroDoc::new();
    writer.import(&seed).unwrap();
    for seq in 2..=4 {
        let before = observer.oplog_vv();
        let current = f.read("updates-since", before.encode(), seq - 1).await;
        assert!(
            current.is_empty(),
            "even an exported empty Loro frame is too much work"
        );
        writer.get_text("body").insert(0, "next ").unwrap();
        let update = writer.export(ExportMode::updates(&before)).unwrap();
        {
            let mut store = f.state.store.lock().unwrap();
            store
                .apply_update(f.workspace, f.document, update, at(seq as i64), None)
                .unwrap();
            // Live now contains an uncommitted change. The same is true
            // after a failed flush. Neither read can label it with seq-1.
            assert_eq!(
                store
                    .snapshot_with_seq(f.workspace, f.document)
                    .unwrap_err()
                    .code,
                Code::VersionUnavailable
            );
            assert_eq!(
                store
                    .updates_since_with_seq(f.workspace, f.document, &before)
                    .unwrap_err()
                    .code,
                Code::VersionUnavailable
            );
        }
        let unverified = f.post("snapshot", vec![], MIME, Scope::ReadDocuments).await;
        assert!(!unverified.headers().contains_key(DOCUMENT_SEQ_HEADER));
        let committed = f
            .state
            .store
            .lock()
            .unwrap()
            .flush(f.workspace, f.document, at(seq as i64))
            .unwrap();
        assert_eq!(committed, Some(seq));
        let delta = f.read("updates-since", before.encode(), seq).await;
        // A full snapshot could be imported too, but it would also seed a
        // blank document. A genuine delta cannot supply the base history.
        let empty = LoroDoc::new();
        assert!(empty.import(&delta).unwrap().pending.is_some());
        assert!(observer.import(&delta).unwrap().pending.is_none());
        assert_eq!(observer.oplog_vv(), writer.oplog_vv());
        let cold = LoroDoc::new();
        cold.import(&f.read("snapshot", vec![], seq).await).unwrap();
        assert_eq!(cold.oplog_vv(), observer.oplog_vv());
        assert_eq!(
            cold.get_text("body").to_string(),
            writer.get_text("body").to_string()
        );
    }
}

#[tokio::test]
async fn document_seq_rejects_invalid_reads_before_export() {
    let f = Fixture::new();
    for route in ["snapshot", "updates-since"] {
        let denied = f.post(route, vec![], MIME, Scope::EditDocuments).await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    }
    for (body, mime) in [
        (vec![0xff], MIME),
        (loro::VersionVector::default().encode(), "application/json"),
    ] {
        let invalid = f
            .post("updates-since", body, mime, Scope::ReadDocuments)
            .await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert!(!invalid.headers().contains_key(DOCUMENT_SEQ_HEADER));
    }
}
