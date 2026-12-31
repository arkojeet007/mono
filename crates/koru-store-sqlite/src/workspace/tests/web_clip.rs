// SPDX-License-Identifier: MPL-2.0

//! The batch import the web clipper publishes through, made repeatable and
//! owned (`docs/features/web-clipper/PLAN.final.md`, Increment 2; rows S0 to
//! S10 of TECHNICAL.final §10).
//!
//! In memory, on one backend shared by reference: a test can open a second
//! handle on a workspace's bytes, put a fault on the very table a step
//! writes, and reopen the Store on the same bytes without a file.

use super::*;
use crate::{SqliteBackend, SqliteCatalog};
use koru_store_core::{
    Locale, Manifest, ProfileId, WorkspaceId,
    ports::UpdateOrigin,
    service::{Backend, BatchImportMode, ImportDocument, Store, WorkspaceManifestInspection},
};
use std::rc::Rc;

mod cost;
mod durable_point;
mod history;
mod leftovers;
mod ownership;
#[cfg(feature = "disk-tests")]
mod restart;
mod together;
mod two_entries;

#[derive(Clone)]
struct Memory(Rc<SqliteBackend>);
impl Backend for Memory {
    type Workspace = SqliteWorkspace;
    type Blobs = crate::SqliteBlobs;
    fn open_workspace(&self, id: WorkspaceId) -> Result<Self::Workspace> {
        self.0.open_workspace(id)
    }
    fn create_workspace(&self, id: WorkspaceId) -> Result<Self::Workspace> {
        self.0.create_workspace(id)
    }
    fn inspect_workspace_manifest(&self, id: WorkspaceId) -> WorkspaceManifestInspection {
        self.0.inspect_workspace_manifest(id)
    }
    fn prepare_workspace_manifest_inspection(
        &self,
        id: WorkspaceId,
    ) -> Box<dyn FnOnce() -> WorkspaceManifestInspection + Send> {
        self.0.prepare_workspace_manifest_inspection(id)
    }
    fn delete_workspace(&self, id: WorkspaceId) -> Result<()> {
        self.0.delete_workspace(id)
    }
    fn objects(&self) -> Result<Self::Blobs> {
        Backend::objects(self.0.as_ref())
    }
}

struct Fixture {
    store: Store<SqliteCatalog, Memory>,
    backend: Memory,
    catalog: koru_sqlite::MemoryName,
    catalog_control: Connection,
    owner: ProfileId,
}

impl Fixture {
    fn new() -> Self {
        let backend = Memory(Rc::new(SqliteBackend::in_memory()));
        let catalog = koru_sqlite::MemoryName::fresh("web-clip-catalog");
        let catalog_control = koru_sqlite::open_memory(&catalog).unwrap();
        let mut store = Store::open(
            SqliteCatalog::in_named_memory(&catalog).unwrap(),
            backend.clone(),
        )
        .unwrap();
        let owner = store
            .create_profile("Owner", None, None, Locale::default(), when(0))
            .unwrap()
            .id;
        Self {
            store,
            backend,
            catalog,
            catalog_control,
            owner,
        }
    }

    fn workspace(&mut self, name: &str) -> WorkspaceId {
        self.store
            .create_workspace(self.owner, name, when(0))
            .unwrap()
            .id
    }

    /// A new Store on the same bytes, as a restart would open them.
    fn reopen(&mut self) {
        self.store = Store::open(
            SqliteCatalog::in_named_memory(&self.catalog).unwrap(),
            self.backend.clone(),
        )
        .unwrap();
    }

    /// A second handle on a workspace's bytes, beside the Store's own.
    fn repo(&self, workspace: WorkspaceId) -> SqliteWorkspace {
        self.backend.0.open_workspace(workspace).unwrap()
    }

    /// The list as the Store holds it now, written or not.
    fn live_list(&mut self, workspace: WorkspaceId) -> Manifest {
        let id = self.store.manifest_id(workspace).unwrap();
        Manifest::from_snapshot(&self.store.snapshot(workspace, id).unwrap()).unwrap()
    }

    /// The list replayed from what is durably written, through a second
    /// handle and nothing the Store holds in memory.
    fn durable_list(&mut self, workspace: WorkspaceId) -> Manifest {
        let id = self.store.manifest_id(workspace).unwrap();
        Manifest::from_snapshot(&replayed(&self.repo(workspace), id)).unwrap()
    }

    /// An edit to the list as a peer makes it, accepted and **not** written.
    fn queue_list_edit(&mut self, workspace: WorkspaceId, edit: impl FnOnce(&mut Manifest)) {
        let id = self.store.manifest_id(workspace).unwrap();
        let mut peer = self.live_list(workspace);
        let before = peer.version();
        edit(&mut peer);
        self.store
            .apply_update(
                workspace,
                id,
                peer.export_updates_since(&before).unwrap(),
                when(1),
                UpdateOrigin::Store,
            )
            .unwrap();
    }

    /// The same edit, written.
    fn edit_list(&mut self, workspace: WorkspaceId, edit: impl FnOnce(&mut Manifest)) {
        self.queue_list_edit(workspace, edit);
        let id = self.store.manifest_id(workspace).unwrap();
        self.store.flush(workspace, id, when(1)).unwrap();
    }

    fn import(
        &mut self,
        workspace: WorkspaceId,
        mode: BatchImportMode,
        entries: Vec<ImportDocument>,
    ) -> (Vec<std::result::Result<DocumentId, Code>>, Vec<u8>) {
        let (outcomes, delta) = self
            .store
            .import_documents_with(workspace, entries, mode, when(2))
            .unwrap();
        (codes(outcomes), delta)
    }

    fn text(&mut self, workspace: WorkspaceId, id: DocumentId) -> String {
        text_of(&self.store.snapshot(workspace, id).unwrap())
    }

    /// Refuse one kind of write in a workspace's database until lifted.
    fn fault(&self, workspace: WorkspaceId, name: &str, on: &str) {
        self.repo(workspace)
            .connection
            .execute_batch(&format!(
                "CREATE TRIGGER {name} {on} BEGIN SELECT RAISE(ABORT, 'injected fault'); END;"
            ))
            .unwrap();
    }

    fn lift(&self, workspace: WorkspaceId, name: &str) {
        self.repo(workspace)
            .connection
            .execute_batch(&format!("DROP TRIGGER {name};"))
            .unwrap();
    }
}

fn when(ms: i64) -> Timestamp {
    Timestamp::from_millis(1_770_000_000_000 + ms)
}

/// A page whose body says `text`.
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

fn entry(id: DocumentId, title: &str, parent: Option<DocumentId>, text: &str) -> ImportDocument {
    ImportDocument {
        id,
        title: title.into(),
        kind: "page".into(),
        mime: None,
        parent,
        index: None,
        trashed_at: None,
        snapshot: page(text),
    }
}

fn codes(outcomes: Vec<Result<DocumentId>>) -> Vec<std::result::Result<DocumentId, Code>> {
    outcomes
        .into_iter()
        .map(|outcome| outcome.map_err(|error| error.code()))
        .collect()
}

/// A document replayed from its durable rows through `recovery`, as a
/// restart would read it.
fn replayed(repo: &SqliteWorkspace, id: DocumentId) -> Vec<u8> {
    match koru_store_core::recovery::open_document(repo, id).unwrap() {
        koru_store_core::ports::Opened::Normal(live)
        | koru_store_core::ports::Opened::Fresh(live) => live.export_snapshot().unwrap(),
        koru_store_core::ports::Opened::Recovered(..) => panic!("the durable rows did not replay"),
    }
}

/// Row S0: an accepted change to the list that is still waiting to be
/// written, as a sync batch whose later frame was refused leaves it.
fn a_refused_sync_batch(f: &mut Fixture, workspace: WorkspaceId) -> DocumentId {
    let earlier = DocumentId::new();
    f.queue_list_edit(workspace, |list| {
        list.add_document(earlier, "Earlier", "page", None).unwrap();
    });
    let manifest = f.store.manifest_id(workspace).unwrap();
    assert!(
        f.store
            .apply_update(
                workspace,
                manifest,
                vec![7; 9],
                when(1),
                UpdateOrigin::Store
            )
            .is_err(),
        "the later frame is refused"
    );
    earlier
}

#[test]
fn a_queued_list_change_is_written_first_and_the_durable_list_holds_the_page() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let manifest = f.store.manifest_id(workspace).unwrap();
    // A window that joined before the refused batch.
    let mut observer = f.live_list(workspace);
    let earlier = a_refused_sync_batch(&mut f, workspace);

    // Sign-off check 2: a queued change is not evidence.
    assert_eq!(
        f.store
            .snapshot_with_seq(workspace, manifest)
            .unwrap_err()
            .code(),
        Code::VersionUnavailable
    );

    let clip = DocumentId::new();
    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(clip, "Clip", None, "clip")],
    );
    assert_eq!(outcomes, [Ok(clip)]);

    // At once, from durable bytes on a second handle: no closing flush may
    // hide a failure.
    let durable = f.durable_list(workspace);
    assert!(durable.contains(clip), "the durable list replays the page");
    assert!(durable.contains(earlier), "and the change it depends on");
    assert!(f.store.snapshot_with_seq(workspace, manifest).is_ok());

    // Sign-off check 3, at the Store: a window that joined before the refused
    // batch learns both from what this import sends to the room.
    assert!(!observer.contains(earlier) && !observer.contains(clip));
    observer.import(&room).unwrap();
    assert!(observer.contains(clip) && observer.contains(earlier));
}

#[test]
fn a_queued_list_change_is_written_before_a_trash_change() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let (page_id, _) = f
        .store
        .create_document(workspace, "Page", "page", None, None, when(1))
        .unwrap();
    let mut observer = f.live_list(workspace);
    let earlier = a_refused_sync_batch(&mut f, workspace);

    let room = f
        .store
        .trash_document_entry(workspace, page_id, when(3), None)
        .unwrap();

    let durable = f.durable_list(workspace);
    assert!(
        durable.is_trashed(page_id),
        "the durable list replays the trash"
    );
    assert!(durable.contains(earlier));
    let manifest = f.store.manifest_id(workspace).unwrap();
    assert!(f.store.snapshot_with_seq(workspace, manifest).is_ok());
    assert!(!observer.contains(earlier) && !observer.is_trashed(page_id));
    observer.import(&room).unwrap();
    assert!(observer.is_trashed(page_id) && observer.contains(earlier));
}

#[test]
fn an_earlier_change_that_cannot_be_written_stops_the_import_before_anything_is_written() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let manifest = f.store.manifest_id(workspace).unwrap();
    a_refused_sync_batch(&mut f, workspace);
    f.fault(
        workspace,
        "list_journal",
        &format!(
            "BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'",
            manifest.to_storage()
        ),
    );

    let clip = DocumentId::new();
    let error = f
        .store
        .import_documents(workspace, vec![entry(clip, "Clip", None, "clip")], when(2))
        .unwrap_err();
    assert_eq!(error.code(), Code::StorageFailed);
    assert!(
        error
            .message()
            .starts_with("earlier changes to the workspace's list"),
        "refused at row S0, before any body: {}",
        error.message()
    );
    assert!(
        f.repo(workspace).document(clip).unwrap().is_none(),
        "no body"
    );
    assert!(!f.live_list(workspace).contains(clip));

    // The same for Trash, and the list in memory is as it was.
    let (page_id, _) = {
        f.lift(workspace, "list_journal");
        f.store
            .create_document(workspace, "Page", "page", None, None, when(3))
            .unwrap()
    };
    a_refused_sync_batch(&mut f, workspace);
    f.fault(
        workspace,
        "list_journal",
        &format!(
            "BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'",
            manifest.to_storage()
        ),
    );
    let error = f
        .store
        .trash_document_entry(workspace, page_id, when(4), None)
        .unwrap_err();
    assert_eq!(error.code(), Code::StorageFailed);
    assert!(
        error
            .message()
            .starts_with("earlier changes to the workspace's list")
    );
    assert!(!f.live_list(workspace).is_trashed(page_id));
}

#[test]
fn a_trash_change_that_cannot_be_stored_puts_the_list_in_memory_back() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let manifest = f.store.manifest_id(workspace).unwrap();
    let (page_id, _) = f
        .store
        .create_document(workspace, "Page", "page", None, None, when(1))
        .unwrap();
    f.fault(
        workspace,
        "list_journal",
        &format!(
            "BEFORE INSERT ON loro_updates WHEN NEW.document_id = '{}'",
            manifest.to_storage()
        ),
    );
    assert!(
        f.store
            .trash_document_entry(workspace, page_id, when(2), None)
            .is_err()
    );
    assert!(!f.live_list(workspace).is_trashed(page_id));
    assert!(f.store.snapshot_with_seq(workspace, manifest).is_ok());
    f.lift(workspace, "list_journal");
    f.store
        .trash_document_entry(workspace, page_id, when(3), None)
        .unwrap();
    assert!(f.durable_list(workspace).is_trashed(page_id));
}
