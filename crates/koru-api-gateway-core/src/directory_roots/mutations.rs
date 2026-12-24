// SPDX-License-Identifier: MPL-2.0

//! First-party native creation, rename and recycling; filesystem success is
//! independent of derived cache work. All native calls and serialization run
//! off the reactor.
use super::*;

// Keep successful rename notifications in native execution order, including
// concurrent first-party API clients. The index queue must see A→B before B→C.
static MUTATIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn supported(port: &dyn DirectoryFs) -> Result<(), Response> {
    if port.supports_mutations() {
        Ok(())
    } else {
        Err(failed(DirectoryError::new(
            "capability_unavailable",
            "Native file management is unavailable on this host",
        )))
    }
}

fn fresh_binding(
    expected: &DirectoryRoot,
    lookup: &search::RootLookup,
) -> DirectoryResult<DirectoryRoot> {
    let current = lookup(expected.id)?;
    if current.id != expected.id
        || current.workspace != expected.workspace
        || current.path != expected.path
        || current.identity != expected.identity
    {
        return Err(DirectoryError::new(
            "directory_root_unavailable",
            "The folder binding changed; refresh and try again",
        ));
    }
    Ok(current)
}

pub(super) async fn inspect(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(target): Json<DirectoryTarget>,
) -> Response {
    let port = match gate(&state, &principal, READ_SCOPE) {
        Ok(port) => port,
        Err(error) => return error,
    };
    if let Err(error) = supported(port.as_ref()) {
        return error;
    }
    let root = match active_root(&state, &principal, &target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    blocking(move || port.inspect_entry(&root, &target.relative)).await
}

pub(super) async fn create(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<CreateDirectoryEntry>,
) -> Response {
    let port = match file_write_gate(&state, &principal) {
        Ok(port) => port,
        Err(error) => return error,
    };
    if let Err(error) = supported(port.as_ref()) {
        return error;
    }
    let root = match writable_root(&state, &principal, &request.target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let _order = MUTATIONS.lock().map_err(|_| {
            DirectoryError::new("filesystem_error", "A prior file operation failed")
        })?;
        let root = fresh_binding(&root, &lookup)?;
        let result = port.create_entry(&root, &request);
        // An ambiguous acknowledgement may still have created an item. Cache
        // observation cannot turn its mutation error into a successful reply.
        if let Some(index) = index {
            let observed = result
                .as_ref()
                .map(|created| created.entry.relative.clone())
                .unwrap_or(request.target.relative);
            index.observe(root, vec![observed], lookup);
        }
        result
    })
    .await
}

fn validate_rename(request: &RenameDirectoryEntry) -> DirectoryResult<()> {
    if request.source.root != request.destination.root
        || request.expected_identity.is_empty()
        || request.expected_identity.len() > 512
    {
        return Err(DirectoryError::new(
            "invalid_request",
            "Rename requires one root and the reviewed item identity",
        ));
    }
    Ok(())
}

pub(super) async fn rename(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<RenameDirectoryEntry>,
) -> Response {
    let port = match file_write_gate(&state, &principal) {
        Ok(port) => port,
        Err(error) => return error,
    };
    if let Err(error) = supported(port.as_ref()) {
        return error;
    }
    if let Err(error) = validate_rename(&request) {
        return failed(error);
    }
    let root = match writable_root(&state, &principal, &request.source).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let _order = MUTATIONS.lock().map_err(|_| {
            DirectoryError::new("filesystem_error", "A prior file operation failed")
        })?;
        let root = fresh_binding(&root, &lookup)?;
        let result = port.rename_entry(&root, &request)?;
        if result.source.relative != result.entry.entry.relative {
            if let Some(index) = index {
                index.renamed(root, result.clone(), lookup);
            }
        }
        Ok(result)
    })
    .await
}

fn validate_recycle(request: &RecycleDirectoryEntry) -> DirectoryResult<()> {
    if request.expected_identity.is_empty() || request.expected_identity.len() > 512 {
        return Err(DirectoryError::new(
            "invalid_request",
            "Recycling requires the reviewed item identity",
        ));
    }
    Ok(())
}

pub(super) async fn recycle(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    Json(request): Json<RecycleDirectoryEntry>,
) -> Response {
    let port = match file_write_gate(&state, &principal) {
        Ok(port) => port,
        Err(error) => return error,
    };
    if let Err(error) = supported(port.as_ref()) {
        return error;
    }
    if let Err(error) = validate_recycle(&request) {
        return failed(error);
    }
    let root = match writable_root(&state, &principal, &request.target).await {
        Ok(root) => root,
        Err(error) => return error,
    };
    let index = state.directory_search.get().cloned();
    let lookup = search::lookup(&state, &principal);
    blocking(move || {
        let _order = MUTATIONS.lock().map_err(|_| {
            DirectoryError::new("filesystem_error", "A prior file operation failed")
        })?;
        let root = fresh_binding(&root, &lookup)?;
        let result = port.recycle_entry(&root, &request);
        // Whatever the answer, the index looks at the place again: an
        // unconfirmed outcome may still have moved something away.
        if let Some(index) = index {
            let observed = result
                .as_ref()
                .map(|recycled| recycled.target.relative.clone())
                .unwrap_or(request.target.relative);
            index.observe(root, vec![observed], lookup);
        }
        result
    })
    .await
}

#[cfg(test)]
mod tests;
