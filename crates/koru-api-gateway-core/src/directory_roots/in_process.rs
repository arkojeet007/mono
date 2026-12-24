// SPDX-License-Identifier: MPL-2.0

//! **The folders on disk, for the tools that run inside this process.**
//!
//! Koru chats and Bots run their tools in the gateway itself. They reach a
//! workspace's folders on disk through the handlers the routes run, as a
//! caller holding the two folder scopes an agent may hold: reading, and
//! writing where a folder's owner set it to read and write. So the checks
//! that decide — the folder is attached and active, the path stays inside
//! it, the folder is open to writing — are the route's own, whoever asked.
//! Nothing here decides anything a route does not, and nothing here can
//! attach a folder, detach one or change a folder's access.
//!
//! Which workspace a caller may name is not this module's question: the
//! tool executor checks it before a folder tool runs, as it does for every
//! tool that names a workspace.

use super::*;
use koru_mcp_server::{ExternalFolders, FolderError, FolderFailure};
use std::future::Future;
use std::sync::{OnceLock, Weak};
use std::time::Duration;

/// Long enough for the largest text Koru edits on a slow disk. A call that
/// outlives it is reported as unavailable rather than held.
const DEADLINE: Duration = Duration::from_secs(60);

/// The label this process's own tools carry in the Store's caller record.
const LABEL: &str = "koru-tools";

#[derive(Clone)]
pub struct InProcessFolders {
    state: Arc<OnceLock<Weak<GatewayState>>>,
    /// The gateway's runtime. A chat's tools run on threads of their own,
    /// where no runtime is current, so the one the gateway was composed on
    /// is kept.
    runtime: Option<tokio::runtime::Handle>,
}

impl InProcessFolders {
    /// For a host composed before the gateway state exists — the chat tools
    /// are — to be [bound](Self::bind) once it does. Until then every call
    /// answers that folders are unavailable. Call on the gateway's runtime.
    pub fn unbound() -> Self {
        Self {
            state: Arc::new(OnceLock::new()),
            runtime: tokio::runtime::Handle::try_current().ok(),
        }
    }

    pub fn bound(state: &Arc<GatewayState>) -> Self {
        let folders = Self::unbound();
        folders.bind(state);
        folders
    }

    /// Once: a second gateway state is not swapped in under a running host.
    pub fn bind(&self, state: &Arc<GatewayState>) -> bool {
        self.state.set(Arc::downgrade(state)).is_ok()
    }

    fn principal() -> GatewayPrincipal {
        GatewayPrincipal {
            label: LABEL.into(),
            scopes: vec![READ_SCOPE.into(), AGENT_WRITE_SCOPE.into()],
        }
    }

    /// Run one route handler to its answer and read the answer back as the
    /// route's client would.
    fn run<T, Call, Answer>(&self, call: Call) -> Result<T, FolderError>
    where
        T: DeserializeOwned + Send + 'static,
        Call: FnOnce(Arc<GatewayState>, GatewayPrincipal) -> Answer + Send + 'static,
        Answer: Future<Output = Response> + Send + 'static,
    {
        let state = self
            .state
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(unavailable)?;
        let runtime = self
            .runtime
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok())
            .ok_or_else(unavailable)?;
        let (answer, waiting) = std::sync::mpsc::sync_channel(1);
        runtime.spawn(async move {
            let response = call(state, Self::principal()).await;
            let _ = answer.send(decode::<T>(response).await);
        });
        waiting
            .recv_timeout(DEADLINE)
            .unwrap_or_else(|_| Err(unavailable()))
    }
}

fn unavailable() -> FolderError {
    FolderError::Failure(FolderFailure {
        status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        code: "capability_unavailable".into(),
        message: "Folders on disk are unavailable on this host".into(),
        waiting_on: Vec::new(),
        body: None,
    })
}

async fn decode<T: DeserializeOwned>(response: Response) -> Result<T, FolderError> {
    let status = response.status();
    // Already in this process's memory; the routes bound what they answer.
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .map_err(|_| unavailable())?;
    if status.is_success() {
        return serde_json::from_slice(&bytes).map_err(|_| unavailable());
    }
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    let text = |field: &str, otherwise: &str| {
        body.get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or(otherwise)
            .to_owned()
    };
    Err(FolderError::Failure(FolderFailure {
        status: status.as_u16(),
        code: text("code", "directory_worker_failed"),
        message: text("message", "Directory operation could not finish"),
        waiting_on: Vec::new(),
        body: body.is_object().then_some(body),
    }))
}

impl ExternalFolders for InProcessFolders {
    fn list(&self) -> Result<DirectoryRootsSnapshot, FolderError> {
        self.run(|state, principal| list(State(state), Extension(principal)))
    }
    fn entries(&self, target: &DirectoryTarget) -> Result<DirectoryListing, FolderError> {
        let target = target.clone();
        self.run(move |state, principal| entries(State(state), Extension(principal), Json(target)))
    }
    fn read_file(&self, target: &DirectoryTarget) -> Result<DirectoryFile, FolderError> {
        let target = target.clone();
        self.run(move |state, principal| {
            read_file(State(state), Extension(principal), Json(target))
        })
    }
    fn search(&self, query: &DirectorySearchQuery) -> Result<DirectorySearchPage, FolderError> {
        let query = query.clone();
        self.run(move |state, principal| {
            search::query(State(state), Extension(principal), Json(query))
        })
    }
    fn inspect_entry(&self, target: &DirectoryTarget) -> Result<DirectoryEntryInfo, FolderError> {
        let target = target.clone();
        self.run(move |state, principal| {
            mutations::inspect(State(state), Extension(principal), Json(target))
        })
    }
    fn create_entry(
        &self,
        request: &CreateDirectoryEntry,
    ) -> Result<DirectoryEntryInfo, FolderError> {
        let request = request.clone();
        self.run(move |state, principal| {
            mutations::create(State(state), Extension(principal), Json(request))
        })
    }
    fn rename_entry(
        &self,
        request: &RenameDirectoryEntry,
    ) -> Result<DirectoryRenameResult, FolderError> {
        let request = request.clone();
        self.run(move |state, principal| {
            mutations::rename(State(state), Extension(principal), Json(request))
        })
    }
    fn recycle_entry(
        &self,
        request: &RecycleDirectoryEntry,
    ) -> Result<DirectoryRecycleResult, FolderError> {
        let request = request.clone();
        self.run(move |state, principal| {
            mutations::recycle(State(state), Extension(principal), Json(request))
        })
    }
    fn save_file(&self, request: &SaveDirectoryFile) -> Result<DirectoryWriteResult, FolderError> {
        let request = request.clone();
        self.run(move |state, principal| {
            save_file(State(state), Extension(principal), Json(request))
        })
    }
    fn copy_file(&self, request: &CopyDirectoryFile) -> Result<DirectoryWriteResult, FolderError> {
        let request = request.clone();
        self.run(move |state, principal| {
            copy_file(State(state), Extension(principal), Json(request))
        })
    }
}

#[cfg(test)]
mod tests;
