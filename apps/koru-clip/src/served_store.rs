// SPDX-License-Identifier: MPL-2.0

//! **A real Store, served over its own HTTP routes,** for the helper's tests
//! (PLAN Increment 5: "through the route"). The Store is `koru-store-core`
//! over SQLite, behind `koru_store_api::router` with its token check, on a
//! port of `127.0.0.1`. The helper reaches it with the same store client,
//! the same verified reads ([`crate::facts::StoreFacts`]) and the same
//! pinned, sent-once import ([`crate::store::request`],
//! [`crate::store::answers`]) as a running Koru. Only the gateway session
//! that hands the client its credential is left out.
//!
//! Every import request is counted **at the server**, so "one send" is what
//! the Store received, not what the helper believes it sent.
//!
//! Nothing here touches a person's folders: the Store is in memory, or in a
//! temporary directory the test owns.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use clip::act::{self, Act};
use clip::publish::{Answer, Entry, Failure, Store, TOGETHER_CAPABILITY};
use koru_core::ids::{DocumentId, WorkspaceId};
use koru_store_api::{AppState, KoruStore};
use koru_store_client::{Discovery, Pin};
use koru_store_core::manifest::Manifest;
use koru_store_core::ports::UpdateOrigin;
use koru_store_core::service::Store as Service;
use koru_store_core::{Locale, Scope, Timestamp};
use koru_store_sqlite::{SqliteBackend, SqliteCatalog};

pub fn store_workspace(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

pub fn store_document(id: DocumentId) -> koru_store_core::ids::DocumentId {
    koru_store_core::ids::DocumentId::from_uuid(id.as_uuid())
}

pub fn document(id: koru_store_core::ids::DocumentId) -> DocumentId {
    DocumentId::from_uuid(id.as_uuid())
}

/// One run of the server: stopped when dropped.
struct Running {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct Served {
    pub state: Arc<AppState>,
    pub client: koru_store_client::Client,
    pub port: u16,
    /// Import requests the Store received, over every run.
    pub imports: Arc<AtomicUsize>,
    /// Trash requests the Store received, in this run.
    pub trashes: Arc<AtomicUsize>,
    /// Open in Koru requests: there is no Agent here, so each is accepted
    /// and counted.
    pub opens: AtomicUsize,
    pub workspaces: Vec<WorkspaceId>,
    dir: Option<tempfile::TempDir>,
    running: Option<Running>,
}

impl Served {
    /// A Store in memory with one Profile holding `count` workspaces.
    pub fn in_memory(count: usize) -> Self {
        let store = Service::open(
            SqliteCatalog::in_memory().unwrap(),
            SqliteBackend::in_memory(),
        )
        .unwrap();
        Self::with_workspaces(store, None, count)
    }

    /// The same in a temporary directory, so the Store can be closed, its
    /// files worked on, and opened again ([`Served::reopen`]).
    pub fn on_disk(count: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Self::open_dir(&dir);
        Self::with_workspaces(store, Some(dir), count)
    }

    fn open_dir(dir: &tempfile::TempDir) -> KoruStore {
        Service::open(
            SqliteCatalog::open(&dir.path().join("catalog.db")).unwrap(),
            SqliteBackend::new(dir.path()),
        )
        .unwrap()
    }

    fn with_workspaces(mut store: KoruStore, dir: Option<tempfile::TempDir>, count: usize) -> Self {
        let now = Timestamp::now();
        let profile = store
            .create_profile("Owner", None, None, Locale::parse("en").unwrap(), now)
            .unwrap();
        let workspaces = (0..count)
            .map(|n| {
                let made = store
                    .create_workspace(profile.id, &format!("W{n}"), now)
                    .unwrap();
                WorkspaceId::from_uuid(made.id.as_uuid())
            })
            .collect();
        Self::serve(store, dir, workspaces, Arc::new(AtomicUsize::new(0)))
    }

    fn serve(
        store: KoruStore,
        dir: Option<tempfile::TempDir>,
        workspaces: Vec<WorkspaceId>,
        imports: Arc<AtomicUsize>,
    ) -> Self {
        let state = Arc::new(AppState::new(
            store,
            "<served for a test>".into(),
            "koru-clip-test".into(),
            Timestamp::now().millis(),
        ));
        let (token, expires_at_millis) = state.sessions.mint(
            "koru-clip test",
            vec![Scope::ReadDocuments, Scope::EditDocuments],
            Timestamp::now().millis(),
        );
        let counted = imports.clone();
        let trashes = Arc::new(AtomicUsize::new(0));
        let counted_trashes = trashes.clone();
        let app = koru_store_api::router(state.clone()).layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let counted = counted.clone();
                let counted_trashes = counted_trashes.clone();
                async move {
                    if request.method() == axum::http::Method::POST {
                        let path = request.uri().path();
                        if path.ends_with("/documents/import") {
                            counted.fetch_add(1, Ordering::SeqCst);
                        } else if path.ends_with("/trash") {
                            counted_trashes.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    next.run(request).await
                }
            },
        ));
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app)
                    .with_graceful_shutdown(async move {
                        let _ = stopped.await;
                    })
                    .await
                    .unwrap();
            });
        });
        let client = koru_store_client::Client::new(Discovery {
            port,
            token,
            expires_at_millis,
        });
        Self {
            state,
            client,
            port,
            imports,
            trashes,
            opens: AtomicUsize::new(0),
            workspaces,
            dir,
            running: Some(Running {
                stop: Some(stop),
                thread: Some(thread),
            }),
        }
    }

    /// Stop serving and close the Store, run `between` on its directory,
    /// then open it again and serve it on a new port. On disk only.
    pub fn reopen(self, between: impl FnOnce(&std::path::Path)) -> Self {
        let Self {
            state,
            running,
            dir,
            workspaces,
            imports,
            ..
        } = self;
        drop(running);
        // The router's clones went with the server; this is the last one.
        let state = Arc::try_unwrap(state).unwrap_or_else(|_| panic!("the Store is still shared"));
        drop(state);
        let dir = dir.expect("reopen needs a Store on disk");
        between(dir.path());
        let store = Self::open_dir(&dir);
        Self::serve(store, Some(dir), workspaces, imports)
    }

    pub fn imports(&self) -> usize {
        self.imports.load(Ordering::SeqCst)
    }

    pub fn trashes(&self) -> usize {
        self.trashes.load(Ordering::SeqCst)
    }

    pub fn opens(&self) -> usize {
        self.opens.load(Ordering::SeqCst)
    }

    /// A change to `workspace`'s list accepted and **not yet written**: the
    /// Store serves the list without its durable sequence until something
    /// writes it ([`Served::write_list`]).
    pub fn queue_edit(&self, workspace: WorkspaceId, change: impl FnOnce(&mut Manifest)) {
        let mut list = self.list(workspace);
        list.set_peer_id(9).unwrap();
        let before = list.version();
        change(&mut list);
        let update = list.export_updates_since(&before).unwrap();
        self.with_store(|store| {
            let w = store_workspace(workspace);
            let id = store.manifest_id(w).unwrap();
            store
                .apply_update(w, id, update, Timestamp::now(), UpdateOrigin::Store)
                .unwrap();
        });
    }

    /// Write whatever `workspace`'s list holds that is not yet written.
    pub fn write_list(&self, workspace: WorkspaceId) {
        self.with_store(|store| {
            let w = store_workspace(workspace);
            let id = store.manifest_id(w).unwrap();
            store.flush(w, id, Timestamp::now()).unwrap();
        });
    }

    pub fn with_store<T>(&self, work: impl FnOnce(&mut KoruStore) -> T) -> T {
        work(&mut self.state.store.lock().unwrap())
    }

    /// `workspace`'s list as the Store holds it now.
    pub fn list(&self, workspace: WorkspaceId) -> Manifest {
        self.with_store(|store| {
            let w = store_workspace(workspace);
            let list = store.manifest_id(w).unwrap();
            Manifest::from_snapshot(&store.snapshot(w, list).unwrap()).unwrap()
        })
    }

    /// A change to `workspace`'s list made elsewhere and arriving here, as
    /// sync delivers it: `change` edits a copy of the list as it was at
    /// `base`, under `peer`. The other device's list is returned, for its
    /// next change ([`Served::arrives_from`]).
    pub fn arrives(
        &self,
        workspace: WorkspaceId,
        base: &[u8],
        peer: u64,
        change: impl FnOnce(&mut Manifest),
    ) -> Manifest {
        let mut other = Manifest::from_snapshot(base).unwrap();
        other.set_peer_id(peer).unwrap();
        self.arrives_from(workspace, &mut other, change);
        other
    }

    /// The other device's next change, made on its own list, which has not
    /// heard anything from here since.
    pub fn arrives_from(
        &self,
        workspace: WorkspaceId,
        other: &mut Manifest,
        change: impl FnOnce(&mut Manifest),
    ) {
        let before = other.version();
        change(other);
        let update = other.export_updates_since(&before).unwrap();
        self.with_store(|store| {
            let w = store_workspace(workspace);
            let list = store.manifest_id(w).unwrap();
            let now = Timestamp::now();
            store
                .apply_update(w, list, update, now, UpdateOrigin::Store)
                .unwrap();
            store.flush(w, list, now).unwrap();
        });
    }

    /// `workspace`'s list's bytes now, for a change made elsewhere later.
    pub fn list_bytes(&self, workspace: WorkspaceId) -> Vec<u8> {
        self.list(workspace).export_snapshot().unwrap()
    }

    /// A change made by a window on this computer: edit the list as it is.
    pub fn edit_list(&self, workspace: WorkspaceId, change: impl FnOnce(&mut Manifest)) {
        let base = self.list_bytes(workspace);
        self.arrives(workspace, &base, 7, change);
    }

    pub fn trash(&self, workspace: WorkspaceId, id: DocumentId) {
        self.with_store(|store| {
            store
                .trash_document_entry(
                    store_workspace(workspace),
                    store_document(id),
                    Timestamp::now(),
                    None,
                )
                .unwrap();
        });
    }

    pub fn restore(&self, workspace: WorkspaceId, id: DocumentId) {
        self.edit_list(workspace, |list| {
            list.restore_document(store_document(id)).unwrap();
        });
    }

    /// The pages `workspace` lists under `parent`, in their order.
    pub fn children(&self, workspace: WorkspaceId, parent: Option<DocumentId>) -> Vec<DocumentId> {
        let mut listed: Vec<_> = self.with_store(|store| {
            store
                .documents(store_workspace(workspace))
                .unwrap()
                .into_iter()
                .filter(|entry| entry.parent.map(document) == parent && entry.kind == "page")
                .map(|entry| (entry.ordinal, document(entry.id)))
                .collect()
        });
        listed.sort();
        listed.into_iter().map(|(_, id)| id).collect()
    }

    pub fn store_port(&self) -> RouteStore<'_> {
        RouteStore {
            client: &self.client,
            pinned_port: self.port,
            opens: &self.opens,
        }
    }
}

/// The publication's Store port over the served routes: the helper's own
/// request and answer mapping, sent once to the pinned endpoint.
pub struct RouteStore<'a> {
    pub client: &'a koru_store_client::Client,
    pub pinned_port: u16,
    pub opens: &'a AtomicUsize,
}

/// Open in Koru and Undo over the served routes: Undo through the Trash
/// route, sent once to the pinned endpoint, read as the helper reads it.
impl Act for RouteStore<'_> {
    fn open(&self, _clip: DocumentId, _deadline: Instant) -> Result<(), act::Failure> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn trash(
        &self,
        workspace: WorkspaceId,
        clip: DocumentId,
        deadline: Instant,
    ) -> Result<(), act::Failure> {
        let pin = Pin {
            port: self.pinned_port,
            deadline,
        };
        crate::store::trashed(self.client.trash_document_once(
            store_workspace(workspace),
            store_document(clip),
            pin,
            None,
        ))
    }
}

impl Store for RouteStore<'_> {
    fn imports_together(&self) -> Result<bool, Failure> {
        self.client
            .status()
            .map(|status| status.capabilities.iter().any(|c| c == TOGETHER_CAPABILITY))
            .map_err(|_| Failure::NotSent)
    }

    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
        deadline: Instant,
    ) -> Result<Vec<Answer>, Failure> {
        let sent = entries.len();
        let body = crate::store::request(entries);
        let pin = Pin {
            port: self.pinned_port,
            deadline,
        };
        crate::store::answers(
            self.client
                .import_documents_once(store_workspace(workspace), &body, pin, None),
            sent,
        )
    }
}
