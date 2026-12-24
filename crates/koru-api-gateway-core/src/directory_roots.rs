// SPDX-License-Identifier: MPL-2.0

//! Local filesystem port, composed only by the desktop gateway host. Scope
//! checks precede registry access and every call into the port.

use crate::{GatewayPrincipal, GatewayState, failure, store_caller};
use axum::{
    Extension, Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use koru_api_wire::directory_roots::*;
use serde::{Serialize, de::DeserializeOwned};
use std::sync::Arc;

mod catalog;
mod in_process;
mod mutations;
pub mod search;
pub use in_process::InProcessFolders;
#[cfg(test)]
mod tests;
pub(crate) use catalog::{ROUTES, admission, extend_openapi};

#[derive(Debug)]
pub struct DirectoryError {
    pub code: &'static str,
    pub message: String,
    pub recovery_paths: Vec<DirectoryPath>,
}
impl DirectoryError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            recovery_paths: Vec::new(),
        }
    }
}
pub type DirectoryResult<T> = Result<T, DirectoryError>;

/// Internal background-read observation, never part of the public wire model.
/// Revision identifies held-file metadata; it is not the editor save baseline.
#[derive(Clone, Debug)]
pub struct DirectoryIndexFile {
    pub bytes: Vec<u8>,
    pub revision: String,
}

/// Synchronous native work is always called on a blocking worker, never a UI
/// or async reactor thread. Tests provide an in-memory implementation.
pub trait DirectoryFs: Send + Sync {
    fn supports_mutations(&self) -> bool {
        false
    }
    fn inspect_entry(
        &self,
        _root: &DirectoryRoot,
        _relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Native item inspection is unavailable on this host",
        ))
    }
    fn create_entry(
        &self,
        _root: &DirectoryRoot,
        _request: &CreateDirectoryEntry,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Native item creation is unavailable on this host",
        ))
    }
    fn rename_entry(
        &self,
        _root: &DirectoryRoot,
        _request: &RenameDirectoryEntry,
    ) -> DirectoryResult<DirectoryRenameResult> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Native item rename is unavailable on this host",
        ))
    }
    /// Move the reviewed item to the operating system's Recycle Bin. Never a
    /// permanent deletion: an item that cannot be recycled is refused.
    fn recycle_entry(
        &self,
        _root: &DirectoryRoot,
        _request: &RecycleDirectoryEntry,
    ) -> DirectoryResult<DirectoryRecycleResult> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Moving items to the Recycle Bin is unavailable on this host",
        ))
    }
    /// Background indexing uses its own byte budget, with no editor layout or
    /// line limit. None means name-only indexing (binary/unsupported/too large).
    fn read_index_text(
        &self,
        _root: &DirectoryRoot,
        _relative: &DirectoryPath,
    ) -> DirectoryResult<Option<DirectoryIndexFile>> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Background text indexing is unavailable on this host",
        ))
    }
    /// Recheck an indexed body through metadata only, without opening its data
    /// stream or hydrating an unavailable placeholder.
    fn index_revision(
        &self,
        _root: &DirectoryRoot,
        _relative: &DirectoryPath,
    ) -> DirectoryResult<String> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Index metadata checks are unavailable on this host",
        ))
    }
    fn check_file(
        &self,
        _root: &DirectoryRoot,
        _relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryFile> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "Background file checks are unavailable on this host",
        ))
    }
    fn save_file(
        &self,
        _root: &DirectoryRoot,
        _request: &SaveDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "File saving is unavailable on this host",
        ))
    }
    fn copy_file(
        &self,
        _root: &DirectoryRoot,
        _request: &CopyDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        Err(DirectoryError::new(
            "capability_unavailable",
            "File creation is unavailable on this host",
        ))
    }
    fn external_path(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryPath>;
    fn identify(
        &self,
        path: &DirectoryPath,
    ) -> DirectoryResult<(DirectoryPath, DirectoryRootIdentity)>;
    fn resolve(
        &self,
        path: &DirectoryPath,
        roots: &[DirectoryRootState],
    ) -> DirectoryResult<ResolvedDirectory>;
    fn entries(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryListing>;
    fn read_file(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryFile>;
}

pub(crate) fn router() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/v1/directory-roots", get(list).post(attach))
        .route("/v1/directory-roots/remove", post(remove))
        .route("/v1/directory-roots/access", post(set_access))
        .route("/v1/directory-roots/resolve", post(resolve))
        .route("/v1/directory-roots/entries", post(entries))
        .route("/v1/directory-roots/read-file", post(read_file))
        .route("/v1/directory-roots/check-file", post(check_file))
        // A file at the edit limit is more than axum's default body: its
        // bytes are a JSON array of numbers.
        .route(
            "/v1/directory-roots/save-file",
            post(save_file).layer(DefaultBodyLimit::max(MAX_WRITE_BODY_BYTES)),
        )
        .route(
            "/v1/directory-roots/copy-file",
            post(copy_file).layer(DefaultBodyLimit::max(MAX_WRITE_BODY_BYTES)),
        )
        .route("/v1/directory-roots/external-path", post(external_path))
        .route("/v1/directory-roots/search", post(search::query))
        .route("/v1/directory-roots/refresh", post(search::refresh))
        .route("/v1/directory-roots/index-stats", post(search::stats))
        .route(
            "/v1/directory-roots/inspect-entry",
            post(mutations::inspect),
        )
        .route("/v1/directory-roots/create-entry", post(mutations::create))
        .route("/v1/directory-roots/rename-entry", post(mutations::rename))
        .route(
            "/v1/directory-roots/recycle-entry",
            post(mutations::recycle),
        )
}

fn gate(
    state: &GatewayState,
    principal: &GatewayPrincipal,
    scope: &str,
) -> Result<Arc<dyn DirectoryFs>, Response> {
    gate_port(principal, scope, || state.directory_fs.get().cloned())
}

fn gate_port(
    principal: &GatewayPrincipal,
    scope: &str,
    port: impl FnOnce() -> Option<Arc<dyn DirectoryFs>>,
) -> Result<Arc<dyn DirectoryFs>, Response> {
    if !principal.scopes.iter().any(|held| held == scope) {
        return Err(failure(
            StatusCode::FORBIDDEN,
            "permission_denied",
            "Directory access requires a first-party session",
        ));
    }
    port().ok_or_else(|| {
        failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "capability_unavailable",
            "Directory files are unavailable on this host",
        )
    })
}

fn failed(error: DirectoryError) -> Response {
    let status = match error.code {
        "not_found" => StatusCode::NOT_FOUND,
        "changed_on_disk" | "directory_root_unavailable" | "already_exists" => StatusCode::CONFLICT,
        "read_only" | "folder_read_only" => StatusCode::FORBIDDEN,
        "invalid_request" | "unsupported_file" | "recycle_unavailable" => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    (
        status,
        Json(serde_json::json!({
            "code": error.code, "message": error.message, "waiting_on": [],
            "retryable": false, "recovery_paths": error.recovery_paths,
        })),
    )
        .into_response()
}

fn write_gate_port(
    principal: &GatewayPrincipal,
    port: impl FnOnce() -> Option<Arc<dyn DirectoryFs>>,
) -> Result<Arc<dyn DirectoryFs>, Response> {
    // File mutation resolves the active binding through the read contract.
    // Neither scope silently implies the other; check both before port lookup.
    if !principal.scopes.iter().any(|scope| scope == READ_SCOPE) {
        return Err(failure(
            StatusCode::FORBIDDEN,
            "permission_denied",
            "File writes require directory read and write access",
        ));
    }
    gate_port(principal, WRITE_SCOPE, port)
}

/// **The port for a change to a file or folder inside an attached folder.**
/// Two callers reach it: the person's own window, which holds the vouched
/// write scope, and a Bot or agent, which holds the agents' write scope and
/// nothing stronger. Which folders the second may change is
/// [`writable_root`]'s question; attaching, detaching and a folder's access
/// stay behind the vouched scope alone.
fn file_write_gate(
    state: &GatewayState,
    principal: &GatewayPrincipal,
) -> Result<Arc<dyn DirectoryFs>, Response> {
    file_write_gate_port(principal, || state.directory_fs.get().cloned())
}

fn file_write_gate_port(
    principal: &GatewayPrincipal,
    port: impl FnOnce() -> Option<Arc<dyn DirectoryFs>>,
) -> Result<Arc<dyn DirectoryFs>, Response> {
    let holds = |scope: &str| principal.scopes.iter().any(|held| held == scope);
    if holds(READ_SCOPE) && !holds(WRITE_SCOPE) && holds(AGENT_WRITE_SCOPE) {
        return gate_port(principal, AGENT_WRITE_SCOPE, port);
    }
    write_gate_port(principal, port)
}

/// **A Bot or an agent changes files only where the person opened the folder
/// to it.** The person's own window is not asked: the setting is about what
/// connects through MCP, and limits nothing they do in Koru themselves.
fn permit_write(principal: &GatewayPrincipal, root: &DirectoryRoot) -> DirectoryResult<()> {
    if principal.scopes.iter().any(|held| held == WRITE_SCOPE) || root.mcp_access.allows_writing() {
        return Ok(());
    }
    Err(DirectoryError::new(
        "folder_read_only",
        "This folder is read only for Bots and agents. Its owner can set MCP access to Read and write from the folder's menu in Koru.",
    ))
}

/// The active folder a change lands in, once this caller may change it.
async fn writable_root(
    state: &GatewayState,
    principal: &GatewayPrincipal,
    target: &DirectoryTarget,
) -> Result<DirectoryRoot, Response> {
    let root = active_root(state, principal, target).await?;
    permit_write(principal, &root).map_err(failed)?;
    Ok(root)
}

async fn save_file(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<SaveDirectoryFile>,
) -> Response {
    let port = match file_write_gate(&state, &principal) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let root = match writable_root(&state, &principal, &request.target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let result = port.save_file(&root, &request)?;
        if let Some(index) = index {
            index.observe(root, vec![request.target.relative], lookup);
        }
        Ok(result)
    })
    .await
}

async fn copy_file(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<CopyDirectoryFile>,
) -> Response {
    let port = match file_write_gate(&state, &principal) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let root = match writable_root(&state, &principal, &request.target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let result = port.copy_file(&root, &request)?;
        if let Some(index) = index {
            index.observe(root, vec![request.target.relative], lookup);
        }
        Ok(result)
    })
    .await
}

async fn store<T: DeserializeOwned>(
    state: &GatewayState,
    principal: &GatewayPrincipal,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> Result<T, Response> {
    let bytes = body
        .map(|body| serde_json::to_vec(&body).expect("JSON value serializes"))
        .unwrap_or_default();
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(bytes))
        .expect("fixed directory Store request");
    let response = state
        .store
        .request(request, store_caller(principal))
        .await
        .map_err(|_| {
            failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "store_unavailable",
                "Directory registry is unavailable",
            )
        })?;
    if !response.status().is_success() {
        return Err(response);
    }
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .map_err(|_| {
            failure(
                StatusCode::BAD_GATEWAY,
                "invalid_response",
                "Invalid directory registry response",
            )
        })?;
    serde_json::from_slice(&bytes).map_err(|_| {
        failure(
            StatusCode::BAD_GATEWAY,
            "invalid_response",
            "Invalid directory registry response",
        )
    })
}
async fn snapshot(
    state: &GatewayState,
    principal: &GatewayPrincipal,
) -> Result<DirectoryRootsSnapshot, Response> {
    store(
        state,
        principal,
        "GET",
        "/v1/internal/directory-roots",
        None,
    )
    .await
}
async fn blocking<T: Serialize + Send + 'static>(
    work: impl FnOnce() -> DirectoryResult<T> + Send + 'static,
) -> Response {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => failed(error),
        Err(_) => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "directory_worker_failed",
            "Directory operation could not finish",
        ),
    }
}
async fn list(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
) -> Response {
    if let Err(error) = gate(&state, &principal, READ_SCOPE) {
        return error;
    }
    match snapshot(&state, &principal).await {
        Ok(value) => {
            search::reconcile(&state, &value).await;
            Json(value).into_response()
        }
        Err(error) => error,
    }
}
async fn attach(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<AttachDirectory>,
) -> Response {
    let port = match gate(&state, &principal, WRITE_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let path = request.path;
    let (path, identity) = match tokio::task::spawn_blocking(move || port.identify(&path)).await {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return failed(error),
        Err(_) => {
            return failed(DirectoryError::new(
                "directory_worker_failed",
                "Could not inspect folder",
            ));
        }
    };
    let request = AddDirectoryRoot {
        expected_revision: request.expected_revision,
        release_dormant: request.release_dormant,
        root: DirectoryRoot {
            id: DirectoryRootId::new(),
            workspace: request.workspace,
            path,
            identity,
            position: 0,
            blocked_by: None,
            mcp_access: DirectoryMcpAccess::Read,
        },
    };
    match store::<DirectoryRootsSnapshot>(
        &state,
        &principal,
        "POST",
        "/v1/internal/directory-roots",
        Some(serde_json::to_value(request).expect("typed root serializes")),
    )
    .await
    {
        Ok(value) => {
            search::reconcile(&state, &value).await;
            Json(value).into_response()
        }
        Err(error) => error,
    }
}
async fn remove(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<RemoveDirectoryRoot>,
) -> Response {
    if let Err(error) = gate(&state, &principal, WRITE_SCOPE) {
        return error;
    }
    let uri = format!("/v1/internal/directory-roots/{}/remove", request.id);
    match store::<DirectoryRootsSnapshot>(
        &state,
        &principal,
        "POST",
        &uri,
        Some(serde_json::to_value(request).expect("typed removal serializes")),
    )
    .await
    {
        Ok(value) => {
            search::reconcile(&state, &value).await;
            Json(value).into_response()
        }
        Err(error) => error,
    }
}
/// What Bots and agents may do in one attached folder: the person's own
/// choice, so it is taken only from the window that attaches and detaches.
async fn set_access(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<SetDirectoryRootAccess>,
) -> Response {
    if let Err(error) = gate(&state, &principal, WRITE_SCOPE) {
        return error;
    }
    let uri = format!("/v1/internal/directory-roots/{}/access", request.id);
    match store::<DirectoryRootsSnapshot>(
        &state,
        &principal,
        "POST",
        &uri,
        Some(serde_json::to_value(request).expect("typed access serializes")),
    )
    .await
    {
        Ok(value) => Json(value).into_response(),
        Err(error) => error,
    }
}
async fn resolve(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<ResolveDirectory>,
) -> Response {
    let port = match gate(&state, &principal, READ_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let roots = match snapshot(&state, &principal).await {
        Ok(value) => value.roots,
        Err(error) => return error,
    };
    blocking(move || port.resolve(&request.path, &roots)).await
}
async fn active_root(
    state: &GatewayState,
    principal: &GatewayPrincipal,
    target: &DirectoryTarget,
) -> Result<DirectoryRoot, Response> {
    snapshot(state, principal)
        .await?
        .roots
        .into_iter()
        .find(|binding| {
            binding.root.id == target.root && binding.status == DirectoryRootStatus::Active
        })
        .map(|binding| binding.root)
        .ok_or_else(|| {
            failed(DirectoryError::new(
                "directory_root_unavailable",
                "This folder is no longer active in the workspace",
            ))
        })
}
async fn entries(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(target): Json<DirectoryTarget>,
) -> Response {
    let port = match gate(&state, &principal, READ_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let root = match active_root(&state, &principal, &target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let listing = port.entries(&root, &target.relative)?;
        if let Some(index) = index {
            // The directory observation refreshes only its immediate children,
            // matching the focus contract for expanded tree sections.
            index.observe(root, vec![target.relative], lookup);
        }
        Ok(listing)
    })
    .await
}
async fn read_file(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(target): Json<DirectoryTarget>,
) -> Response {
    let port = match gate(&state, &principal, READ_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let root = match active_root(&state, &principal, &target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let result = port.read_file(&root, &target.relative);
        if let Some(index) = index {
            index.observe(root, vec![target.relative], lookup);
        }
        result
    })
    .await
}

async fn check_file(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(target): Json<DirectoryTarget>,
) -> Response {
    let port = match gate(&state, &principal, READ_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let root = match active_root(&state, &principal, &target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let result = port.check_file(&root, &target.relative);
        if let Some(index) = index {
            // Missing/excluded files must invalidate their old derived rows;
            // the worker distinguishes absence from I/O unavailability.
            index.observe(root, vec![target.relative], lookup);
        }
        result
    })
    .await
}

async fn external_path(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(target): Json<DirectoryTarget>,
) -> Response {
    let port = match gate(&state, &principal, READ_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    let root = match active_root(&state, &principal, &target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    blocking(move || port.external_path(&root, &target.relative)).await
}
