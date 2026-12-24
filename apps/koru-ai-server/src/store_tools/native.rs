// SPDX-License-Identifier: MPL-2.0

//! Per-invocation native authority, checked by the existing Store owner at use.
use super::*;
mod profile;
use koru_mcp_server::native::{NativeStoreIdentity, NativeWriteError};
use koru_store_core::ids::{ProfileId, UserScopeId};
use koru_store_core::ports::DocumentVersion;
use koru_store_core::service::NativeUpdateError;
use koru_store_core::{
    CreationOriginLookup, NativeEffectBinding, NativeEffectKind, ProvenSeededCreation,
};
use koru_store_server::{Announcements, WorkerStore};
pub use profile::{PageProof, apply_page_edit, page_present, prove_page_edit};

/// Supplied only by trusted Run classification and current AI owner evidence.
/// These values are not accepted from tool arguments or an HTTP principal.
#[derive(Clone)]
pub struct NativeStoreAuthority {
    pub owner_scope: UserScopeId,
    pub expected_profile: ProfileId,
    /// Home and request placement must still match the target at use.
    pub directed: Option<(WorkspaceId, WorkspaceId)>,
    pub workspace: WorkspaceId,
}

/// Which user pages/notes a scoped native task writer may modify when a Bot
/// calls `update_task` or `delete_task`. Standalone `task-list` documents and
/// workspace `koru-system` task lists are always writable inside the Bot's
/// home workspace.
#[derive(Clone, Debug)]
pub enum NativePageEditScope {
    Workspace,
    Selected(std::collections::HashSet<DocumentId>),
}

impl NativePageEditScope {
    fn allows_document(&self, document: DocumentId) -> bool {
        match self {
            Self::Workspace => true,
            Self::Selected(pages) => pages.contains(&document),
        }
    }
}

pub fn native_store_backend(
    client: StoreWorkerClient,
    authority: NativeStoreAuthority,
) -> Arc<LocalBackend> {
    Arc::new(LocalBackend::with_embedded(Arc::new(NativeStore {
        client,
        authority,
        required_tags: Vec::new(),
        task_writes: None,
    })))
}

/// [`native_store_backend`] on a host that holds folders on disk: the same
/// checked Store, and the folder tools answered by `folders`. The authority
/// decides which workspace a call may name; the gateway behind `folders`
/// decides what a folder takes.
pub fn native_folder_store_backend(
    client: StoreWorkerClient,
    authority: NativeStoreAuthority,
    folders: Arc<dyn koru_mcp_server::ExternalFolders>,
) -> Arc<LocalBackend> {
    Arc::new(
        LocalBackend::with_embedded(Arc::new(NativeStore {
            client,
            authority,
            required_tags: Vec::new(),
            task_writes: None,
        }))
        .with_external_folders(folders),
    )
}

/// Only the trusted page executor supplies the resolved tags. A live
/// recheck at the fence keeps a deleted tag out of the page.
pub fn native_page_store_backend(
    client: StoreWorkerClient,
    authority: NativeStoreAuthority,
    required_tags: Vec<uuid::Uuid>,
) -> Arc<LocalBackend> {
    Arc::new(LocalBackend::with_embedded(Arc::new(NativeStore {
        client,
        authority,
        required_tags,
        task_writes: None,
    })))
}

/// Scoped native backend for Bot task and task-list writes (`create_task`,
/// `update_task`, `delete_task`, `create_task_list`, `update_task_list`).
///
/// Only hidden `task-list` and `koru-system` documents can be created; user
/// pages stay exclusively behind the lease/fence native write path.
pub fn native_task_store_backend(
    client: StoreWorkerClient,
    authority: NativeStoreAuthority,
    page_edits: NativePageEditScope,
) -> Arc<LocalBackend> {
    Arc::new(LocalBackend::with_embedded(Arc::new(NativeStore {
        client,
        authority,
        required_tags: Vec::new(),
        task_writes: Some(page_edits),
    })))
}

/// Targeted metadata for a new edit intent; no document body is read.
pub fn native_document_title(
    client: StoreWorkerClient,
    authority: NativeStoreAuthority,
    document: DocumentId,
) -> Result<String, ToolError> {
    let workspace = authority.workspace;
    NativeStore {
        client,
        authority,
        required_tags: Vec::new(),
        task_writes: None,
    }
    .read(workspace, move |store| {
        let entry = live_entry(store, workspace, document, true)?;
        let mut end = entry.title.len().min(256);
        while !entry.title.is_char_boundary(end) {
            end -= 1;
        }
        let title = entry.title[..end].to_owned();
        if title.trim().is_empty() {
            return Err(invalid("native result requires a title"));
        }
        Ok(title)
    })
}

struct NativeStore {
    client: StoreWorkerClient,
    authority: NativeStoreAuthority,
    task_writes: Option<NativePageEditScope>,
    required_tags: Vec<uuid::Uuid>,
}
fn denied() -> ToolError {
    ToolError {
        code: "permission_denied".into(),
        message: "The current native document authority does not allow this operation.".into(),
        details: None,
    }
}
fn unsupported() -> ToolError {
    ToolError {
        code: "native_operation_unsupported".into(),
        message: "This Store adapter exposes only scoped native document operations.".into(),
        details: None,
    }
}
fn native_update_error(error: NativeUpdateError) -> NativeWriteError {
    match error {
        NativeUpdateError::Refused(error) => NativeWriteError::Refused(error.into()),
        NativeUpdateError::Unconfirmed(error) => NativeWriteError::Unconfirmed(error.into()),
    }
}
impl NativeStoreAuthority {
    /// The private upload owner checked the live turn before entering here.
    /// Recheck owner and placement at the same Store hop that stores the bytes.
    pub fn put_image(
        &self,
        client: StoreWorkerClient,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<Blob, ToolError> {
        let authority = self.clone();
        let mime = mime.to_owned();
        let filename = filename.map(str::to_owned);
        client
            .with_store(move |store| {
                authority.check(store, authority.workspace)?;
                store
                    .put_blob(
                        authority.workspace,
                        &bytes,
                        &mime,
                        filename.as_deref(),
                        Timestamp::now(),
                        None,
                    )
                    .map_err(ToolError::from)
            })
            .map_err(worker_error)?
    }

    /// The read check every native operation passes, made now against
    /// current Store state. Also the pinned read's (M6), which must apply the
    /// reader's own authority and no other.
    pub(super) fn check(
        &self,
        store: &mut WorkerStore,
        workspace: WorkspaceId,
    ) -> Result<(), ToolError> {
        if workspace != self.workspace
            || store.local_user_scope().map_err(ToolError::from)? != self.owner_scope
            || store
                .current_placement_profile(workspace)
                .map_err(ToolError::from)?
                != Some(self.expected_profile)
        {
            return Err(denied());
        }
        if let Some((home, request)) = self.directed {
            for source in [home, request] {
                if store
                    .current_placement_profile(source)
                    .map_err(ToolError::from)?
                    != Some(self.expected_profile)
                {
                    return Err(denied());
                }
                store.workspace(source).map_err(ToolError::from)?;
            }
        }
        store.workspace(workspace).map_err(ToolError::from)?;
        store
            .profile(self.expected_profile)
            .map_err(ToolError::from)?;
        Ok(())
    }
}
impl NativeStore {
    fn read<T: Send + 'static>(
        &self,
        workspace: WorkspaceId,
        operation: impl FnOnce(&mut WorkerStore) -> Result<T, ToolError> + Send + 'static,
    ) -> Result<T, ToolError> {
        let authority = self.authority.clone();
        self.client
            .with_store(move |store| {
                authority.check(store, workspace)?;
                operation(store)
            })
            .map_err(worker_error)?
    }
    fn query_tasks_with<F>(&self, query: TaskQuery, run: F) -> Result<TaskQueryResponse, ToolError>
    where
        F: FnOnce(TaskQuery) -> Result<TaskQueryResponse, ToolError>,
    {
        let workspace = self.authority.workspace;
        if query.workspaces.is_empty() || query.workspaces.iter().any(|id| *id != workspace) {
            return Err(denied());
        }
        self.read(workspace, |_| Ok(()))?;
        let result = run(query)?;
        // Derived task projection is outside the Store lock. Recheck before
        // exposing rows/definitions/cursor; this is not a cross-service atomic snapshot.
        self.read(workspace, |_| Ok(()))?;
        Ok(result)
    }
    /// One native effect in one Store hop. What it commits is told to the
    /// rooms open views listen to before it answers (`Announcements`), as
    /// the Store's own routes tell them.
    fn effect<T: Send + 'static>(
        &self,
        binding: NativeEffectBinding,
        operation: impl FnOnce(&mut WorkerStore, &mut Announcements) -> Result<T, NativeWriteError>
        + Send
        + 'static,
    ) -> Result<T, NativeWriteError> {
        let authority = self.authority.clone();
        let tags = self.required_tags.clone();
        self.client
            .with_store_announcing(move |store, announcements| {
                store
                    .check_native_effect(&binding)
                    .map_err(|error| NativeWriteError::Refused(error.into()))?;
                authority
                    .check(store, binding.workspace)
                    .map_err(NativeWriteError::Refused)?;
                if !tags.is_empty() {
                    profile::check_tags(store, binding.workspace, &tags)?;
                }
                operation(store, announcements)
            })
            .map_err(|error| NativeWriteError::Unconfirmed(worker_error(error)))?
    }
}
fn live_entry(
    store: &mut WorkerStore,
    workspace: WorkspaceId,
    document: DocumentId,
    page: bool,
) -> Result<DocumentEntry, ToolError> {
    let entry = store
        .document_entry_live(workspace, document)
        .map_err(ToolError::from)?
        .ok_or_else(denied)?;
    if page && entry.kind != "page" {
        return Err(denied());
    }
    Ok(entry)
}

fn live_entries(entries: Vec<DocumentEntry>) -> Vec<DocumentEntry> {
    let by_id: std::collections::HashMap<DocumentId, (Option<DocumentId>, bool)> = entries
        .iter()
        .map(|entry| (entry.id, (entry.parent, entry.trashed_at.is_some())))
        .collect();
    entries
        .into_iter()
        .filter(|entry| {
            let mut current = Some(entry.id);
            let mut steps = 0usize;
            while let Some(id) = current {
                if steps > by_id.len() {
                    return false;
                }
                steps += 1;
                let Some(&(parent, trashed)) = by_id.get(&id) else {
                    return false;
                };
                if trashed {
                    return false;
                }
                current = parent;
            }
            true
        })
        .collect()
}

impl EmbeddedStore for NativeStore {
    fn workspaces(&self) -> Result<Vec<Workspace>, ToolError> {
        let workspace = self.authority.workspace;
        self.read(workspace, move |store| {
            Ok(vec![store.workspace(workspace).map_err(ToolError::from)?])
        })
    }
    fn workspace(&self, workspace: WorkspaceId) -> Result<Workspace, ToolError> {
        self.read(workspace, move |store| {
            store.workspace(workspace).map_err(ToolError::from)
        })
    }
    fn documents(&self, workspace: WorkspaceId) -> Result<Vec<DocumentEntry>, ToolError> {
        self.read(workspace, move |store| {
            store
                .documents(workspace)
                .map(live_entries)
                .map_err(ToolError::from)
        })
    }
    fn is_trashed(&self, workspace: WorkspaceId, document: DocumentId) -> Result<bool, ToolError> {
        self.read(workspace, move |store| {
            let entries = store.documents(workspace).map_err(ToolError::from)?;
            let by_id: std::collections::HashMap<DocumentId, (Option<DocumentId>, bool)> = entries
                .iter()
                .map(|entry| (entry.id, (entry.parent, entry.trashed_at.is_some())))
                .collect();
            if !by_id.contains_key(&document) {
                return Ok(false);
            }
            let mut current = Some(document);
            let mut steps = 0usize;
            while let Some(id) = current {
                if steps > by_id.len() {
                    return Ok(false);
                }
                steps += 1;
                let Some(&(parent, trashed)) = by_id.get(&id) else {
                    return Ok(false);
                };
                if trashed {
                    return Ok(true);
                }
                current = parent;
            }
            Ok(false)
        })
    }
    fn document_entry(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
    ) -> Result<Option<DocumentEntry>, ToolError> {
        self.read(workspace, move |store| {
            store
                .document_entry_live(workspace, document)
                .map_err(ToolError::from)
        })
    }
    fn snapshot(&self, workspace: WorkspaceId, document: DocumentId) -> Result<Vec<u8>, ToolError> {
        self.read(workspace, move |store| {
            live_entry(store, workspace, document, false)?;
            store.snapshot(workspace, document).map_err(ToolError::from)
        })
    }
    fn search(&self, request: SearchRequest) -> Result<SearchResponse, ToolError> {
        let workspace = self.authority.workspace;
        if request.query.workspaces.is_empty()
            || request.query.workspaces.iter().any(|id| *id != workspace)
        {
            return Err(denied());
        }
        self.read(workspace, |_| Ok(()))?;
        let result = flatten(self.client.search(request))?;
        // Derived search is outside the Store lock. Recheck before exposing any
        // snippets/counts/cursor; this is not a cross-service atomic snapshot.
        self.read(workspace, |_| Ok(()))?;
        Ok(result)
    }
    fn creation_origin(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
    ) -> Result<CreationOriginLookup, ToolError> {
        self.read(workspace, move |store| {
            let origin = store
                .creation_origin(workspace, document)
                .map_err(ToolError::from)?;
            // An unleased Prepared creation legitimately has no candidate yet.
            // Existing origin bytes remain private unless the page is visible.
            if !matches!(origin, CreationOriginLookup::Missing) {
                live_entry(store, workspace, document, true)?;
            }
            Ok(origin)
        })
    }
    fn seed_document_with_origin(
        &self,
        request: EmbeddedSeedDocument,
        identity: NativeStoreIdentity,
    ) -> Result<ProvenSeededCreation, NativeWriteError> {
        if request.parent.is_some() && self.authority.directed.is_none() {
            return Err(NativeWriteError::Refused(denied()));
        }
        let fingerprint = *blake3::Hash::from_hex(&request.request_hash)
            .map_err(|_| NativeWriteError::Refused(invalid("invalid native fingerprint")))?
            .as_bytes();
        let binding = identity.binding(
            self.authority.owner_scope,
            request.workspace,
            NativeEffectKind::CreateDocument,
            fingerprint,
        )?;
        let workspace = request.workspace;
        self.effect(binding.clone(), move |store, announcements| {
            if let Some(parent) = request.parent {
                live_entry(store, workspace, parent, true)?;
            }
            if request.index.is_some()
                || request.kind != "page"
                || request.idempotency_key != identity.request_key
            {
                return Err(NativeWriteError::Refused(denied()));
            }
            // Once the Store seed/publication begins, any returned error may
            // follow durable bytes. Its original-origin proof resolves retries.
            let created = store
                .create_native_document_at(
                    &binding,
                    &request.title,
                    request.parent,
                    request.initial_update,
                    request.attribution.as_deref(),
                    Timestamp::now(),
                )
                .map_err(native_update_error)?;
            if let Some(delta) = created.creation.manifest_delta.clone() {
                announcements.manifest(workspace, delta);
            }
            Ok(created)
        })
    }
    fn persist_update_at_version(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
        expected_version: Vec<u8>,
        update: Vec<u8>,
        identity: NativeStoreIdentity,
        request_fingerprint: [u8; 32],
    ) -> Result<DocumentVersion, NativeWriteError> {
        if identity.candidate != document {
            return Err(NativeWriteError::Refused(denied()));
        }
        let binding = identity.binding(
            self.authority.owner_scope,
            workspace,
            NativeEffectKind::EditDocument,
            request_fingerprint,
        )?;
        self.effect(binding.clone(), move |store, announcements| {
            live_entry(store, workspace, document, true).map_err(NativeWriteError::Refused)?;
            let version = store
                .apply_native_update_at_version(
                    &binding,
                    &expected_version,
                    update.clone(),
                    Timestamp::now(),
                    koru_store_core::ports::UpdateOrigin::Store,
                )
                .map_err(native_update_error)?;
            // Applied and flushed: a window with the page open takes the
            // same bytes, as from the Store's typed update command.
            announcements.document(document, update);
            Ok(version)
        })
    }
    fn retain_creation_version(
        &self,
        workspace: WorkspaceId,
        identity: NativeStoreIdentity,
        request_hash: String,
    ) -> Result<DocumentVersion, ToolError> {
        self.read(workspace, move |store| {
            live_entry(store, workspace, identity.candidate, true)?;
            store
                .retain_creation_version(
                    workspace,
                    identity.candidate,
                    &identity.scope,
                    &identity.request_key,
                    &request_hash,
                    Timestamp::now(),
                )
                .map_err(ToolError::from)
        })
    }
    fn query_tasks(&self, query: TaskQuery) -> Result<TaskQueryResponse, ToolError> {
        self.query_tasks_with(query, |query| flatten(self.client.query_tasks(query)))
    }
    fn blobs(&self, workspace: WorkspaceId) -> Result<Vec<Blob>, ToolError> {
        self.read(workspace, move |store| {
            store.blobs(workspace).map_err(ToolError::from)
        })
    }
    fn get_blob(&self, workspace: WorkspaceId, hash: BlobHash) -> Result<Vec<u8>, ToolError> {
        self.read(workspace, move |store| {
            store.get_blob(workspace, &hash).map_err(ToolError::from)
        })
    }
    // The neutral executor cannot escape its native path through an ordinary
    // create/update helper or unrelated history/write operations. When
    // `task_writes` is armed for a Bot task/list tool call, only hidden
    // `task-list` / `koru-system` creation and task-target updates are admitted.
    fn create_document(
        &self,
        workspace: WorkspaceId,
        title: String,
        kind: String,
        attribution: Option<&str>,
    ) -> Result<DocumentId, ToolError> {
        if self.task_writes.is_none() {
            return Err(unsupported());
        }
        if kind != koru_core::explore::KIND_TASK_LIST && kind != koru_core::explore::KIND_SYSTEM {
            return Err(denied());
        }
        let authority = self.authority.clone();
        let attribution = attribution.map(str::to_owned);
        self.client
            .with_store_announcing(move |store, announcements| {
                authority.check(store, workspace)?;
                let (document, delta) = store
                    .create_document_attributed(
                        workspace,
                        &title,
                        &kind,
                        None,
                        None,
                        attribution.as_deref(),
                        Timestamp::now(),
                    )
                    .map_err(ToolError::from)?;
                announcements.manifest(workspace, delta);
                Ok(document)
            })
            .map_err(worker_error)?
    }
    fn manifest_id(&self, _: WorkspaceId) -> Result<DocumentId, ToolError> {
        Err(unsupported())
    }
    fn ensure_file_note(
        &self,
        _: WorkspaceId,
        _: DocumentId,
    ) -> Result<(DocumentId, bool), ToolError> {
        Err(unsupported())
    }
    fn seed_document(&self, _: EmbeddedSeedDocument) -> Result<EmbeddedSeededDocument, ToolError> {
        Err(unsupported())
    }
    fn persist_update(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
        update: Vec<u8>,
    ) -> Result<(), ToolError> {
        let Some(scope) = self.task_writes.clone() else {
            return Err(unsupported());
        };
        let authority = self.authority.clone();
        self.client
            .with_store_announcing(move |store, announcements| {
                authority.check(store, workspace)?;
                let entry = live_entry(store, workspace, document, false)?;
                let allowed = match entry.kind.as_str() {
                    koru_core::explore::KIND_TASK_LIST | koru_core::explore::KIND_SYSTEM => true,
                    koru_core::explore::KIND_DOCUMENT | koru_core::explore::KIND_NOTE => {
                        scope.allows_document(document)
                    }
                    _ => false,
                };
                if !allowed {
                    return Err(denied());
                }
                let at = Timestamp::now();
                store
                    .apply_update(
                        workspace,
                        document,
                        update.clone(),
                        at,
                        koru_store_core::ports::UpdateOrigin::Store,
                    )
                    .map_err(ToolError::from)?;
                let committed = store
                    .flush(workspace, document, at)
                    .map_err(ToolError::from)?;
                if committed.is_some() {
                    announcements.document(document, update);
                }
                Ok(())
            })
            .map_err(worker_error)?
    }
    fn capture_history(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
        request: CaptureHistory,
    ) -> Result<HistoryEntry, ToolError> {
        let Some(scope) = self.task_writes.clone() else {
            return Err(unsupported());
        };
        let reason = HistoryReason::parse(&request.reason)
            .ok_or_else(|| invalid("unknown history reason"))?;
        self.read(workspace, move |store| {
            let entry = live_entry(store, workspace, document, false)?;
            let allowed = match entry.kind.as_str() {
                koru_core::explore::KIND_TASK_LIST | koru_core::explore::KIND_SYSTEM => true,
                koru_core::explore::KIND_DOCUMENT | koru_core::explore::KIND_NOTE => {
                    scope.allows_document(document)
                }
                _ => false,
            };
            if !allowed {
                return Err(denied());
            }
            store
                .capture_history(
                    workspace,
                    document,
                    request.frontiers.as_deref(),
                    reason,
                    Timestamp::now(),
                    request.label.as_deref(),
                    request.message.as_deref(),
                    request.boundary.as_deref(),
                )
                .map(wire_history_entry)
                .map_err(ToolError::from)
        })
    }
    fn history(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
        query: HistoryQuery,
    ) -> Result<HistoryPage, ToolError> {
        if self.authority.directed.is_none() {
            return Err(unsupported());
        }
        let before = match (query.before_at, query.before_id) {
            (Some(at), Some(id)) => Some((Timestamp::from_millis(at), id)),
            (None, None) => None,
            _ => return Err(invalid("history cursor is incomplete")),
        };
        let limit = query.limit.unwrap_or(50).clamp(1, 200);
        self.read(workspace, move |store| {
            live_entry(store, workspace, document, true)?;
            let entries = store
                .history_entries(workspace, document, before, limit)
                .map_err(ToolError::from)?;
            let stale = store
                .history_staleness(workspace, document)
                .map_err(ToolError::from)?;
            let next = entries
                .last()
                .filter(|_| entries.len() == limit)
                .map(|last| (last.recorded_at.millis(), last.id));
            Ok(HistoryPage {
                entries: entries.into_iter().map(wire_history_entry).collect(),
                next_before_at: next.map(|v| v.0),
                next_before_id: next.map(|v| v.1),
                stale,
            })
        })
    }
    fn history_snapshot(
        &self,
        workspace: WorkspaceId,
        id: HistoryEntryId,
    ) -> Result<Vec<u8>, ToolError> {
        if self.authority.directed.is_none() {
            return Err(unsupported());
        }
        self.read(workspace, move |store| {
            let version = store
                .history_version(workspace, id)
                .map_err(ToolError::from)?;
            live_entry(store, workspace, version.document, true)?;
            Ok(version.snapshot)
        })
    }
    fn status(&self) -> Result<Status, ToolError> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests;
