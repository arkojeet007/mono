// SPDX-License-Identifier: MPL-2.0

use super::*;

pub(crate) struct Route {
    pub id: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub client: &'static str,
    pub summary: &'static str,
    pub scope: &'static str,
}

/// The five changes to a file or folder that a Bot or an agent may make
/// where the folder allows it.
fn agent_writable(id: &str) -> bool {
    matches!(
        id,
        "directory_roots_save_file"
            | "directory_roots_copy_file"
            | "directory_roots_create_entry"
            | "directory_roots_rename_entry"
            | "directory_roots_recycle_entry"
    )
}

/// Who may call a route, in the words both references print.
pub(crate) fn admission(route: &Route) -> String {
    if agent_writable(route.id) {
        format!(
            "Requires `{READ_SCOPE}` with either the Agent-vouched first-party `{WRITE_SCOPE}`, or an explicitly requested `{AGENT_WRITE_SCOPE}` in a folder whose MCP access is read and write. Desktop-local only; unavailable to mobile and hosted gateways."
        )
    } else if route.scope == WRITE_SCOPE {
        format!(
            "Requires explicitly requested `{WRITE_SCOPE}` and Agent-vouched first-party admission. Desktop-local only; unavailable to MCP, mobile and hosted gateways."
        )
    } else {
        format!(
            "Requires explicitly requested `{READ_SCOPE}`. Desktop-local only; unavailable to mobile and hosted gateways."
        )
    }
}

pub(crate) const ROUTES: &[Route] = &[
    Route {
        id: "directory_roots_inspect_entry",
        method: "POST",
        path: "/v1/directory-roots/inspect-entry",
        client: "directory_roots().inspect_entry",
        summary: "Inspect an included local item's native identity before renaming",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_create_entry",
        method: "POST",
        path: "/v1/directory-roots/create-entry",
        client: "directory_roots().create_entry",
        summary: "Create an empty included file or folder exclusively; requires directory read and write access",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_rename_entry",
        method: "POST",
        path: "/v1/directory-roots/rename-entry",
        client: "directory_roots().rename_entry",
        summary: "Rename the reviewed native object in its current folder without replacing another item; requires directory read and write access",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_recycle_entry",
        method: "POST",
        path: "/v1/directory-roots/recycle-entry",
        client: "directory_roots().recycle_entry",
        summary: "Move the reviewed native item to the operating system's Recycle Bin, never deleting it outright; requires directory read and write access",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_search",
        method: "POST",
        path: "/v1/directory-roots/search",
        client: "directory_roots().search",
        summary: "Search included local file names and supported text without exposing them to native AI or MCP search",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_refresh",
        method: "POST",
        path: "/v1/directory-roots/refresh",
        client: "directory_roots().refresh",
        summary: "Queue a bounded background rescan; requires directory read and write access",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_index_stats",
        method: "POST",
        path: "/v1/directory-roots/index-stats",
        client: "directory_roots().index_stats",
        summary: "Read local index row count, cache bytes including sidecars, and scan progress",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_check_file",
        method: "POST",
        path: "/v1/directory-roots/check-file",
        client: "directory_roots().check_file",
        summary: "Check bounded local text without hydrating placeholders",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_save_file",
        method: "POST",
        path: "/v1/directory-roots/save-file",
        client: "directory_roots().save_file",
        summary: "Save bounded text only against its unchanged disk baseline; requires directory read and write access",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_copy_file",
        method: "POST",
        path: "/v1/directory-roots/copy-file",
        client: "directory_roots().copy_file",
        summary: "Create a new included file exclusively; requires directory read and write access",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_list",
        method: "GET",
        path: "/v1/directory-roots",
        client: "directory_roots().list",
        summary: "Read this device's directory bindings and current workspace lifecycle",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_attach",
        method: "POST",
        path: "/v1/directory-roots",
        client: "directory_roots().attach",
        summary: "Attach a local folder after explicit selection and overlap validation",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_remove",
        method: "POST",
        path: "/v1/directory-roots/remove",
        client: "directory_roots().remove",
        summary: "Remove a directory binding without changing its files",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_set_access",
        method: "POST",
        path: "/v1/directory-roots/access",
        client: "directory_roots().set_access",
        summary: "Set what Bots and agents may do in one attached folder: read, or read and write",
        scope: WRITE_SCOPE,
    },
    Route {
        id: "directory_roots_resolve",
        method: "POST",
        path: "/v1/directory-roots/resolve",
        client: "directory_roots().resolve",
        summary: "Resolve a selected path without scanning its contents",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_entries",
        method: "POST",
        path: "/v1/directory-roots/entries",
        client: "directory_roots().entries",
        summary: "List included children of one local folder",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_read_file",
        method: "POST",
        path: "/v1/directory-roots/read-file",
        client: "directory_roots().read_file",
        summary: "Read bounded UTF-8 text from an included file",
        scope: READ_SCOPE,
    },
    Route {
        id: "directory_roots_external_path",
        method: "POST",
        path: "/v1/directory-roots/external-path",
        client: "directory_roots().external_path",
        summary: "Validate a local path for explicit Open in app",
        scope: READ_SCOPE,
    },
];

pub(crate) fn extend_openapi(document: &mut serde_json::Value) {
    let mut schemas = schemars::generate::SchemaSettings::openapi3().into_generator();
    for route in ROUTES {
        let (request, response) = match route.id {
            "directory_roots_inspect_entry" => (
                Some(schemas.subschema_for::<DirectoryTarget>()),
                schemas.subschema_for::<DirectoryEntryInfo>(),
            ),
            "directory_roots_create_entry" => (
                Some(schemas.subschema_for::<CreateDirectoryEntry>()),
                schemas.subschema_for::<DirectoryEntryInfo>(),
            ),
            "directory_roots_rename_entry" => (
                Some(schemas.subschema_for::<RenameDirectoryEntry>()),
                schemas.subschema_for::<DirectoryRenameResult>(),
            ),
            "directory_roots_recycle_entry" => (
                Some(schemas.subschema_for::<RecycleDirectoryEntry>()),
                schemas.subschema_for::<DirectoryRecycleResult>(),
            ),
            "directory_roots_search" => (
                Some(schemas.subschema_for::<DirectorySearchQuery>()),
                schemas.subschema_for::<DirectorySearchPage>(),
            ),
            "directory_roots_refresh" => (
                Some(schemas.subschema_for::<RefreshDirectories>()),
                schemas.subschema_for::<Vec<DirectoryIndexStatus>>(),
            ),
            "directory_roots_index_stats" => (
                Some(schemas.subschema_for::<RefreshDirectories>()),
                schemas.subschema_for::<DirectoryIndexStats>(),
            ),
            "directory_roots_save_file" => (
                Some(schemas.subschema_for::<SaveDirectoryFile>()),
                schemas.subschema_for::<DirectoryWriteResult>(),
            ),
            "directory_roots_copy_file" => (
                Some(schemas.subschema_for::<CopyDirectoryFile>()),
                schemas.subschema_for::<DirectoryWriteResult>(),
            ),
            "directory_roots_list" => (None, schemas.subschema_for::<DirectoryRootsSnapshot>()),
            "directory_roots_attach" => (
                Some(schemas.subschema_for::<AttachDirectory>()),
                schemas.subschema_for::<DirectoryRootsSnapshot>(),
            ),
            "directory_roots_remove" => (
                Some(schemas.subschema_for::<RemoveDirectoryRoot>()),
                schemas.subschema_for::<DirectoryRootsSnapshot>(),
            ),
            "directory_roots_set_access" => (
                Some(schemas.subschema_for::<SetDirectoryRootAccess>()),
                schemas.subschema_for::<DirectoryRootsSnapshot>(),
            ),
            "directory_roots_resolve" => (
                Some(schemas.subschema_for::<ResolveDirectory>()),
                schemas.subschema_for::<ResolvedDirectory>(),
            ),
            "directory_roots_entries" => (
                Some(schemas.subschema_for::<DirectoryTarget>()),
                schemas.subschema_for::<DirectoryListing>(),
            ),
            "directory_roots_read_file" | "directory_roots_check_file" => (
                Some(schemas.subschema_for::<DirectoryTarget>()),
                schemas.subschema_for::<DirectoryFile>(),
            ),
            "directory_roots_external_path" => (
                Some(schemas.subschema_for::<DirectoryTarget>()),
                schemas.subschema_for::<DirectoryPath>(),
            ),
            _ => unreachable!("directory route schema"),
        };
        let mut operation = serde_json::json!({
            "operationId": route.id, "summary": route.summary,
            "description": format!("{} Paths and file bytes do not enter native documents or synchronization.", admission(route)),
            "security": [{"bearerAuth": [route.scope]}],
            "responses": {
                "200": {"description": "Directory operation result", "content": {"application/json": {"schema": response}}},
                "400": {"description": "Invalid path or unsupported file"},
                "403": {"description": "A required directory scope is absent, or the folder is read only for Bots and agents"},
                "409": {"description": "Binding revision, overlap or root availability changed"},
                "503": {"description": "Native directory capability or filesystem is unavailable"}
            }
        });
        if matches!(
            route.id,
            "directory_roots_save_file"
                | "directory_roots_copy_file"
                | "directory_roots_refresh"
                | "directory_roots_create_entry"
                | "directory_roots_rename_entry"
                | "directory_roots_recycle_entry"
        ) {
            operation["security"] = serde_json::json!([{"bearerAuth": [READ_SCOPE, WRITE_SCOPE]}]);
        }
        // A Bot or an agent reaches the five changes to a file or folder with
        // the agents' write scope, and only in a folder set to read and write.
        if agent_writable(route.id) {
            operation["security"] = serde_json::json!([
                {"bearerAuth": [READ_SCOPE, WRITE_SCOPE]},
                {"bearerAuth": [READ_SCOPE, AGENT_WRITE_SCOPE]}
            ]);
        }
        if let Some(request) = request {
            operation["requestBody"] = serde_json::json!({"required": true, "content": {"application/json": {"schema": request}}});
        }
        document["paths"][route.path][route.method.to_ascii_lowercase()] = operation;
    }
    document["components"]["schemas"]
        .as_object_mut()
        .expect("OpenAPI schemas")
        .extend(
            schemas
                .take_definitions(true)
                .into_iter()
                .map(|(name, schema)| {
                    (
                        name,
                        serde_json::to_value(schema).expect("directory schema serializes"),
                    )
                }),
        );
}
