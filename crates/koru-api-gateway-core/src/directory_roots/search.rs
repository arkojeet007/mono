// SPDX-License-Identifier: MPL-2.0

//! First-party local search boundary. The native host owns the derived cache
//! and worker; this module owns authorization and fresh Store lifecycle reads.

use super::*;

/// Called only from blocking workers. A failed catalog read is never absence.
/// The callback holds a weak gateway reference so a queued scan cannot keep a
/// stopped host alive. Callers compare the returned binding with their job.
pub type RootLookup = Arc<dyn Fn(DirectoryRootId) -> DirectoryResult<DirectoryRoot> + Send + Sync>;

pub trait DirectorySearch: Send + Sync {
    fn refresh(
        &self,
        snapshot: DirectoryRootsSnapshot,
        workspace: WorkspaceId,
        lookup: RootLookup,
    ) -> DirectoryResult<Vec<DirectoryIndexStatus>>;
    fn query(
        &self,
        snapshot: DirectoryRootsSnapshot,
        request: DirectorySearchQuery,
        lookup: RootLookup,
    ) -> DirectoryResult<DirectorySearchPage>;
    fn stats(
        &self,
        snapshot: DirectoryRootsSnapshot,
        workspace: WorkspaceId,
    ) -> DirectoryResult<DirectoryIndexStats>;
    /// Incremental observations from opened/checked files and visible folders.
    /// The callback must return promptly; physical work belongs in its queue.
    fn observe(&self, root: DirectoryRoot, paths: Vec<DirectoryPath>, lookup: RootLookup);
    /// Acknowledged native rename, delivered in mutation order. The native
    /// service overrides this with scoped subtree work for directory receipts.
    fn renamed(&self, root: DirectoryRoot, receipt: DirectoryRenameResult, lookup: RootLookup) {
        self.observe(
            root,
            vec![receipt.source.relative, receipt.entry.entry.relative],
            lookup,
        );
    }
    fn reconcile(&self, snapshot: DirectoryRootsSnapshot) -> DirectoryResult<()>;
}

fn search_gate(
    state: &GatewayState,
    principal: &GatewayPrincipal,
    write: bool,
) -> Result<Arc<dyn DirectorySearch>, Response> {
    search_gate_port(
        principal,
        write,
        || state.directory_fs.get().cloned(),
        || state.directory_search.get().cloned(),
    )
}

fn search_gate_port(
    principal: &GatewayPrincipal,
    write: bool,
    files: impl FnOnce() -> Option<Arc<dyn DirectoryFs>>,
    index: impl FnOnce() -> Option<Arc<dyn DirectorySearch>>,
) -> Result<Arc<dyn DirectorySearch>, Response> {
    if write {
        write_gate_port(principal, files)?;
    } else {
        gate_port(principal, READ_SCOPE, files)?;
    }
    index().ok_or_else(|| {
        failed(DirectoryError::new(
            "capability_unavailable",
            "Local file search is unavailable on this host",
        ))
    })
}

#[cfg(test)]
#[path = "search/tests.rs"]
mod tests;

pub(super) fn lookup(state: &Arc<GatewayState>, principal: &GatewayPrincipal) -> RootLookup {
    let state = Arc::downgrade(state);
    let principal = principal.clone();
    let runtime = tokio::runtime::Handle::current();
    Arc::new(move |id| {
        let state = state.upgrade().ok_or_else(|| {
            DirectoryError::new("directory_worker_failed", "The local gateway has stopped")
        })?;
        let roots = runtime
            .block_on(snapshot(&state, &principal))
            .map_err(|_| {
                DirectoryError::new("store_unavailable", "Directory registry is unavailable")
            })?;
        roots
            .roots
            .into_iter()
            .find(|binding| binding.root.id == id && binding.status == DirectoryRootStatus::Active)
            .map(|binding| binding.root)
            .ok_or_else(|| {
                DirectoryError::new(
                    "directory_root_unavailable",
                    "This folder is no longer active in the workspace",
                )
            })
    })
}

pub(super) async fn query(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<DirectorySearchQuery>,
) -> Response {
    let port = match search_gate(&state, &principal, false) {
        Ok(port) => port,
        Err(error) => return error,
    };
    // Bound work independently of transport limits, without logging query text.
    if request.query.len() > 1024 || request.limit > 100 || request.offset > 10_000 {
        return failed(DirectoryError::new(
            "invalid_request",
            "Local search request exceeds its query or page limit",
        ));
    }
    let roots = match snapshot(&state, &principal).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let lookup = lookup(&state, &principal);
    blocking(move || port.query(roots, request, lookup)).await
}

pub(super) async fn refresh(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<RefreshDirectories>,
) -> Response {
    let port = match search_gate(&state, &principal, true) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let roots = match snapshot(&state, &principal).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    let lookup = lookup(&state, &principal);
    blocking(move || port.refresh(roots, request.workspace, lookup)).await
}

pub(super) async fn stats(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<RefreshDirectories>,
) -> Response {
    let port = match search_gate(&state, &principal, false) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let roots = match snapshot(&state, &principal).await {
        Ok(value) => value,
        Err(error) => return error,
    };
    blocking(move || port.stats(roots, request.workspace)).await
}

/// Cache cleanup cannot turn a successful authoritative binding change into a
/// failed operation. The next query reconciles again before exposing results.
pub(super) async fn reconcile(state: &GatewayState, roots: &DirectoryRootsSnapshot) {
    if let Some(index) = state.directory_search.get().cloned() {
        let roots = roots.clone();
        let _ = tokio::task::spawn_blocking(move || index.reconcile(roots)).await;
    }
}
