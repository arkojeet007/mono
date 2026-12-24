// SPDX-License-Identifier: MPL-2.0

//! Explicitly scoped local directory metadata. Internal audience is not an
//! authorization check: each handler requires its dedicated Store permission.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Extension, Path, State},
};
use koru_store_core::{
    errors::{Code, Error},
    ids::DirectoryRootId,
    model::Scope,
};
use koru_store_wire::{
    AddDirectoryRoot, DirectoryRootsSnapshot, RemoveDirectoryRoot, SetDirectoryRootAccess,
};

use crate::{
    auth::Caller,
    error::{ApiError, ApiResult},
    state::AppState,
};

fn lock(state: &Arc<AppState>) -> ApiResult<std::sync::MutexGuard<'_, crate::state::KoruStore>> {
    state.store.lock().map_err(|_| {
        ApiError::from(Error::new(
            Code::Internal,
            "the store lock was poisoned by an earlier failure",
        ))
    })
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
) -> ApiResult<Json<DirectoryRootsSnapshot>> {
    caller.require(Scope::ReadDirectoryRoots)?;
    Ok(Json(lock(&state)?.directory_roots()?))
}

pub async fn add(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Json(request): Json<AddDirectoryRoot>,
) -> ApiResult<Json<DirectoryRootsSnapshot>> {
    caller.require(Scope::EditDirectoryRoots)?;
    Ok(Json(lock(&state)?.add_directory_root(request)?))
}

pub async fn remove(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<DirectoryRootId>,
    Json(request): Json<RemoveDirectoryRoot>,
) -> ApiResult<Json<DirectoryRootsSnapshot>> {
    caller.require(Scope::EditDirectoryRoots)?;
    if id != request.id {
        return Err(Error::new(
            Code::InvalidRequest,
            "directory root id differs between route and body",
        )
        .into());
    }
    Ok(Json(lock(&state)?.remove_directory_root(request)?))
}

/// What Bots and agents may do in one attached folder. The person's own
/// choice, so it needs the permission that attaches and detaches a folder.
pub async fn set_access(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<DirectoryRootId>,
    Json(request): Json<SetDirectoryRootAccess>,
) -> ApiResult<Json<DirectoryRootsSnapshot>> {
    caller.require(Scope::EditDirectoryRoots)?;
    if id != request.id {
        return Err(Error::new(
            Code::InvalidRequest,
            "directory root id differs between route and body",
        )
        .into());
    }
    Ok(Json(lock(&state)?.set_directory_root_access(request)?))
}
