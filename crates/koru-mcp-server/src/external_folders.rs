// SPDX-License-Identifier: MPL-2.0

//! **Folders on disk that a workspace holds**, through MCP.
//!
//! A folder added to a workspace (Library → *External folder…*) is visible to
//! Bots, Koru chats and agents connected through the local MCP: they list a
//! workspace's folders, list what is in one, search them and read a file.
//!
//! **Read only until the person says otherwise.** Each folder has its own
//! *MCP access* in its menu: *Read*, where every folder starts, or *Read and
//! write* (the user's decisions of 2026-12-03 and 2026-12-22). In a folder set
//! to read and write these tools also create a file or a folder, save over a
//! file that has not changed since it was read, rename, and move to the
//! Recycle Bin. Nothing here deletes permanently.
//!
//! Every call goes to the Agent's gateway, the one place that resolves a path
//! inside a folder, refuses one that leaves it, and refuses a change to a
//! folder that is read only. The local bridge reaches it over a connection of
//! its own that names the two folder scopes an agent may hold, so the bridge's
//! main connection keeps the scopes it is given by default. A host that *is*
//! the gateway — Koru chats, Bots — reaches it in process, through
//! [`ExternalFolders`].
//!
//! Paths are what an agent can write: relative to the folder, `/` between
//! names, `""` for the folder itself. Nothing absolute and no `..` is taken.

use std::path::{Component, Path, PathBuf};

use koru_api_client::Client;
use koru_api_client::directory_roots::{
    AGENT_WRITE_SCOPE, CopyDirectoryFile, CreateDirectoryEntry, DirectoryCreateKind,
    DirectoryEntryInfo, DirectoryEntryKind, DirectoryFile, DirectoryListing, DirectoryMcpAccess,
    DirectoryPath, DirectoryRecycleResult, DirectoryRenameResult, DirectoryRootId,
    DirectoryRootStatus, DirectoryRootsSnapshot, DirectorySearchPage, DirectorySearchQuery,
    DirectoryTarget, DirectoryWriteResult, PublicError, READ_SCOPE, RecycleDirectoryEntry,
    RenameDirectoryEntry, SaveDirectoryFile,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{LocalBackend, StoreWorkspaceId, ToolError, from, workspace};

pub(crate) const LIST_FOLDERS: &str = "list_external_folders";
pub(crate) const LIST_ENTRIES: &str = "list_external_folder";
pub(crate) const READ: &str = "read_external_file";
pub(crate) const SEARCH: &str = "search_external_files";
pub(crate) const WRITE: &str = "write_external_file";
pub(crate) const CREATE_FOLDER: &str = "create_external_folder";
pub(crate) const RENAME: &str = "rename_external_entry";
pub(crate) const RECYCLE: &str = "recycle_external_entry";

/// Every tool this module serves, in the order the Folders toolset lists them.
pub(crate) const NAMES: [&str; 8] = [
    LIST_FOLDERS,
    LIST_ENTRIES,
    SEARCH,
    READ,
    WRITE,
    CREATE_FOLDER,
    RENAME,
    RECYCLE,
];

/// The four that only read. A host that gives a caller no way to change
/// anything lists these alone.
pub const READ_NAMES: [&str; 4] = [LIST_FOLDERS, LIST_ENTRIES, SEARCH, READ];

/// The four that change something on disk, where the folder allows it.
pub const WRITE_NAMES: [&str; 4] = [WRITE, CREATE_FOLDER, RENAME, RECYCLE];

/// The most bytes one read answers, as `read_file` caps a Koru file.
const READ_CAP: usize = 1024 * 1024;
const SEARCH_DEFAULT: u32 = 50;
/// The gateway's own page limit. It was 200 here, and the gateway refused
/// every search an agent asked for with a limit above 100.
const SEARCH_CAP: u32 = 100;

/// **What the folder tools ask of whoever holds the folders on disk.**
///
/// The local bridge answers over its gateway connection. A host that is the
/// gateway answers in process, by the same handlers its routes run — so the
/// checks that decide (the folder is attached and active, the path stays
/// inside it, the folder is open to writing) are one set, wherever the call
/// came from. An implementation here decides nothing of its own.
pub trait ExternalFolders: Send + Sync {
    fn list(&self) -> Result<DirectoryRootsSnapshot, PublicError>;
    fn entries(&self, target: &DirectoryTarget) -> Result<DirectoryListing, PublicError>;
    fn read_file(&self, target: &DirectoryTarget) -> Result<DirectoryFile, PublicError>;
    fn search(&self, query: &DirectorySearchQuery) -> Result<DirectorySearchPage, PublicError>;
    fn inspect_entry(&self, target: &DirectoryTarget) -> Result<DirectoryEntryInfo, PublicError>;
    fn create_entry(
        &self,
        request: &CreateDirectoryEntry,
    ) -> Result<DirectoryEntryInfo, PublicError>;
    fn rename_entry(
        &self,
        request: &RenameDirectoryEntry,
    ) -> Result<DirectoryRenameResult, PublicError>;
    fn recycle_entry(
        &self,
        request: &RecycleDirectoryEntry,
    ) -> Result<DirectoryRecycleResult, PublicError>;
    fn save_file(&self, request: &SaveDirectoryFile) -> Result<DirectoryWriteResult, PublicError>;
    fn copy_file(&self, request: &CopyDirectoryFile) -> Result<DirectoryWriteResult, PublicError>;
}

impl ExternalFolders for Client {
    fn list(&self) -> Result<DirectoryRootsSnapshot, PublicError> {
        self.directory_roots().list()
    }
    fn entries(&self, target: &DirectoryTarget) -> Result<DirectoryListing, PublicError> {
        self.directory_roots().entries(target)
    }
    fn read_file(&self, target: &DirectoryTarget) -> Result<DirectoryFile, PublicError> {
        self.directory_roots().read_file(target)
    }
    fn search(&self, query: &DirectorySearchQuery) -> Result<DirectorySearchPage, PublicError> {
        self.directory_roots().search(query)
    }
    fn inspect_entry(&self, target: &DirectoryTarget) -> Result<DirectoryEntryInfo, PublicError> {
        self.directory_roots().inspect_entry(target)
    }
    fn create_entry(
        &self,
        request: &CreateDirectoryEntry,
    ) -> Result<DirectoryEntryInfo, PublicError> {
        self.directory_roots().create_entry(request)
    }
    fn rename_entry(
        &self,
        request: &RenameDirectoryEntry,
    ) -> Result<DirectoryRenameResult, PublicError> {
        self.directory_roots().rename_entry(request)
    }
    fn recycle_entry(
        &self,
        request: &RecycleDirectoryEntry,
    ) -> Result<DirectoryRecycleResult, PublicError> {
        self.directory_roots().recycle_entry(request)
    }
    fn save_file(&self, request: &SaveDirectoryFile) -> Result<DirectoryWriteResult, PublicError> {
        self.directory_roots().save_file(request)
    }
    fn copy_file(&self, request: &CopyDirectoryFile) -> Result<DirectoryWriteResult, PublicError> {
        self.directory_roots().copy_file(request)
    }
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FolderRequest {
    pub workspace_id: String,
    /// `folder_id` from `list_external_folders`.
    pub folder_id: String,
    /// Relative to the folder, `/` between names. Absent or empty: the
    /// folder itself.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadRequest {
    pub workspace_id: String,
    pub folder_id: String,
    /// The file, relative to the folder, `/` between names.
    pub path: String,
    /// Byte offset. Defaults to zero.
    pub offset: Option<usize>,
    /// Number of bytes, capped at 1 MiB per call.
    pub length: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchRequest {
    pub workspace_id: String,
    /// Words to find in names and in the text of files.
    pub query: String,
    /// At most 100. Defaults to 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteRequest {
    pub workspace_id: String,
    pub folder_id: String,
    /// The file, relative to the folder, `/` between names.
    pub path: String,
    /// The whole file as UTF-8 text, at most 1 MiB.
    pub text: String,
    /// `fingerprint` from `read_external_file`, to save over that file.
    /// Absent: create a new file.
    pub fingerprint: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EntryRequest {
    pub workspace_id: String,
    pub folder_id: String,
    /// Relative to the folder, `/` between names.
    pub path: String,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RenameRequest {
    pub workspace_id: String,
    pub folder_id: String,
    /// The file or folder, relative to the folder, `/` between names.
    pub path: String,
    /// The new name alone; it stays in the same folder.
    pub new_name: String,
}

impl LocalBackend {
    /// Answer one of [`NAMES`].
    pub(crate) fn invoke_external_folders(
        &self,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        match tool {
            LIST_FOLDERS => {
                let a: super::WorkspaceRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let folders = self
                    .folders_read(|folders| folders.list())?
                    .roots
                    .into_iter()
                    .filter(|binding| {
                        binding.root.workspace.as_uuid() == ws.as_uuid()
                            && binding.status == DirectoryRootStatus::Active
                    })
                    .map(|binding| {
                        let path = binding.root.path.to_path_buf().unwrap_or_default();
                        json!({
                            "folder_id": binding.root.id.to_storage(),
                            "name": folder_name(&path),
                            "path": shown(&path),
                            "access": access_name(binding.root.mcp_access),
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({ "folders": folders }))
            }
            LIST_ENTRIES => {
                let a: FolderRequest = from(arguments)?;
                let target = self.target(&a.workspace_id, &a.folder_id, a.path.as_deref())?;
                let listing = self.folders_read(|folders| folders.entries(&target))?;
                let entries = listing
                    .entries
                    .into_iter()
                    .map(|entry| {
                        json!({
                            "name": entry.name,
                            "path": relative_text(&entry.relative),
                            "kind": kind_name(entry.kind),
                            "bytes": entry.bytes,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({ "entries": entries }))
            }
            READ => {
                use base64::Engine as _;
                let a: ReadRequest = from(arguments)?;
                let target = self.target(&a.workspace_id, &a.folder_id, Some(&a.path))?;
                let file = self.folders_read(|folders| folders.read_file(&target))?;
                let bytes = file.bytes;
                let offset = a.offset.unwrap_or(0).min(bytes.len());
                let length = a.length.unwrap_or(READ_CAP).min(READ_CAP);
                let end = offset.saturating_add(length).min(bytes.len());
                let slice = &bytes[offset..end];
                // Text an agent reads as text; anything else as base64, the
                // way `read_file` answers for a Koru file.
                let body = match std::str::from_utf8(slice) {
                    Ok(text) => json!({ "text": text }),
                    Err(_) => json!({
                        "base64": base64::engine::general_purpose::STANDARD.encode(slice)
                    }),
                };
                let mut answer = json!({
                    "folder_id": a.folder_id,
                    "path": relative_text(&target.relative),
                    "offset": offset,
                    "length": end - offset,
                    "total_bytes": bytes.len(),
                    "eof": end == bytes.len(),
                    // Of the whole file, whatever part this call read: what
                    // `write_external_file` takes to save over it.
                    "fingerprint": file.fingerprint,
                });
                if let (Value::Object(answer), Value::Object(body)) = (&mut answer, body) {
                    answer.extend(body);
                }
                Ok(answer)
            }
            SEARCH => {
                let a: SearchRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let query = DirectorySearchQuery {
                    workspace: ws,
                    query: a.query,
                    offset: 0,
                    limit: a.limit.unwrap_or(SEARCH_DEFAULT).clamp(1, SEARCH_CAP),
                };
                let page = self.folders_read(|folders| folders.search(&query))?;
                let hits = page
                    .hits
                    .into_iter()
                    .map(|hit| {
                        json!({
                            "folder_id": hit.target.root.to_storage(),
                            "path": relative_text(&hit.target.relative),
                            "name": hit.name,
                            "kind": kind_name(hit.kind),
                            "folder": hit.root_label,
                            "snippet": hit.snippet,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({ "hits": hits }))
            }
            WRITE => {
                let a: WriteRequest = from(arguments)?;
                let target = self.entry_target(&a.workspace_id, &a.folder_id, &a.path)?;
                let bytes = a.text.into_bytes();
                // **A file that exists is saved only over what was read.**
                // With a fingerprint the gateway saves against that baseline
                // and refuses a file changed since. Without one it creates,
                // and refuses a name that is taken — so neither path can
                // write over text the agent never saw.
                let (written, created) = match a.fingerprint {
                    Some(expected_fingerprint) => {
                        let request = SaveDirectoryFile {
                            target: target.clone(),
                            expected_fingerprint,
                            bytes,
                        };
                        (
                            self.folders_change(|folders| folders.save_file(&request))?,
                            false,
                        )
                    }
                    None => {
                        let request = CopyDirectoryFile {
                            target: target.clone(),
                            bytes,
                        };
                        let created = self
                            .folders_change(|folders| folders.copy_file(&request))
                            .map_err(|error| match error.code.as_str() {
                                "already_exists" => ToolError {
                                    code: error.code,
                                    message: "A file is already there. Read it with read_external_file and pass its fingerprint to save over it.".into(),
                                    details: None,
                                },
                                _ => error,
                            })?;
                        (created, true)
                    }
                };
                Ok(json!({
                    "folder_id": a.folder_id,
                    "path": relative_text(&target.relative),
                    "created": created,
                    "bytes": written.file.bytes.len(),
                    "fingerprint": written.file.fingerprint,
                }))
            }
            CREATE_FOLDER => {
                let a: EntryRequest = from(arguments)?;
                let request = CreateDirectoryEntry {
                    target: self.entry_target(&a.workspace_id, &a.folder_id, &a.path)?,
                    kind: DirectoryCreateKind::Directory,
                };
                let made = self.folders_change(|folders| folders.create_entry(&request))?;
                Ok(json!({
                    "folder_id": a.folder_id,
                    "path": relative_text(&made.entry.relative),
                    "kind": kind_name(made.entry.kind),
                }))
            }
            RENAME => {
                let a: RenameRequest = from(arguments)?;
                let source = self.entry_target(&a.workspace_id, &a.folder_id, &a.path)?;
                let destination = DirectoryTarget {
                    root: source.root,
                    relative: sibling(&source.relative, &a.new_name)?,
                };
                // The item as it is now is the one renamed: the gateway
                // refuses one replaced between these two calls.
                let found = self.folders_read(|folders| folders.inspect_entry(&source))?;
                let request = RenameDirectoryEntry {
                    source,
                    destination,
                    expected_identity: found.identity,
                };
                let renamed = self.folders_change(|folders| folders.rename_entry(&request))?;
                Ok(json!({
                    "folder_id": a.folder_id,
                    "from": relative_text(&renamed.source.relative),
                    "path": relative_text(&renamed.entry.entry.relative),
                    "kind": kind_name(renamed.entry.entry.kind),
                }))
            }
            RECYCLE => {
                let a: EntryRequest = from(arguments)?;
                let target = self.entry_target(&a.workspace_id, &a.folder_id, &a.path)?;
                let found = self.folders_read(|folders| folders.inspect_entry(&target))?;
                let request = RecycleDirectoryEntry {
                    target,
                    expected_identity: found.identity,
                };
                let moved = self.folders_change(|folders| folders.recycle_entry(&request))?;
                Ok(json!({
                    "folder_id": a.folder_id,
                    "path": relative_text(&moved.target.relative),
                    "kind": kind_name(moved.kind),
                    "moved_to": "recycle_bin",
                }))
            }
            _ => Err(ToolError::invalid(format!("unknown tool {tool}"))),
        }
    }

    /// `folder_id` and `path` as the gateway names a place, once the folder
    /// is known to be one of `workspace_id`'s: a folder of another workspace
    /// is not reached by naming its id under this one.
    fn target(
        &self,
        workspace_id: &str,
        folder_id: &str,
        path: Option<&str>,
    ) -> Result<DirectoryTarget, ToolError> {
        let ws = workspace(workspace_id)?;
        let root = DirectoryRootId::parse(folder_id)
            .ok_or_else(|| ToolError::invalid("folder_id is not a folder id"))?;
        let relative = relative_path(path.unwrap_or(""))?;
        let held = self
            .folders_read(|folders| folders.list())?
            .roots
            .into_iter()
            .any(|binding| binding.root.id == root && same_workspace(binding.root.workspace, ws));
        if !held {
            return Err(ToolError::invalid(
                "folder_id is not a folder of this workspace; list_external_folders names them",
            ));
        }
        Ok(DirectoryTarget { root, relative })
    }

    /// [`Self::target`] for something inside the folder: the attached folder
    /// itself is not created, renamed or moved from here.
    fn entry_target(
        &self,
        workspace_id: &str,
        folder_id: &str,
        path: &str,
    ) -> Result<DirectoryTarget, ToolError> {
        let target = self.target(workspace_id, folder_id, Some(path))?;
        if relative_text(&target.relative).is_empty() {
            return Err(ToolError::invalid(
                "path names a file or folder inside the folder, not the folder itself",
            ));
        }
        Ok(target)
    }

    /// Ask for something that changes nothing, which is safe to ask twice:
    /// over the bridge's connection it is asked again once if the gateway the
    /// connection was made against has gone.
    fn folders_read<T>(
        &self,
        call: impl Fn(&dyn ExternalFolders) -> Result<T, PublicError>,
    ) -> Result<T, ToolError> {
        self.folders(true, call)
    }

    /// Ask for a change. **Never asked twice on a lost answer**: a create, a
    /// save, a rename or a move that may have happened is reported as it
    /// failed, for the agent to look again, rather than repeated against a
    /// folder that may already hold its result. A gateway that refused the
    /// connection before doing anything is the one case dialled again.
    fn folders_change<T>(
        &self,
        call: impl Fn(&dyn ExternalFolders) -> Result<T, PublicError>,
    ) -> Result<T, ToolError> {
        self.folders(false, call)
    }

    fn folders<T>(
        &self,
        repeatable: bool,
        call: impl Fn(&dyn ExternalFolders) -> Result<T, PublicError>,
    ) -> Result<T, ToolError> {
        if let Some(port) = &self.folder_port {
            return call(port.as_ref()).map_err(tool_error);
        }
        if self.embedded.is_some() {
            return Err(ToolError {
                code: "external_folders_unavailable".into(),
                message: "This Koru host has no folders on disk.".into(),
                details: None,
            });
        }
        let client = self.folders_connected()?;
        match call(&client) {
            Err(PublicError::Failure(failure)) if spent(&failure.code) => {
                self.held_folders().take();
                let fresh = self.folders_connected()?;
                call(&fresh).map_err(tool_error)
            }
            Err(PublicError::Transport(error)) => {
                self.held_folders().take();
                if !repeatable {
                    return Err(ToolError::from(error));
                }
                let fresh = self.folders_connected()?;
                call(&fresh).map_err(tool_error)
            }
            other => other.map_err(tool_error),
        }
    }

    fn held_folders(&self) -> std::sync::MutexGuard<'_, Option<Client>> {
        self.folders.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn folders_connected(&self) -> Result<Client, ToolError> {
        let mut held = self.held_folders();
        if let Some(client) = held.as_ref() {
            return Ok(client.clone());
        }
        // Reading, and writing as an agent: the second opens nothing until a
        // person sets a folder to read and write.
        let scopes = [READ_SCOPE, AGENT_WRITE_SCOPE];
        let client = match (&self.dialer, self.root.as_deref()) {
            // A hermetic test's transport answers for every scope it grants.
            (Some(dialer), _) => dialer()?,
            (None, Some(root)) => Client::open_at_with_scopes(&self.segment, root, &scopes)?,
            (None, None) => Client::ensure_with_scopes(&self.segment, &scopes)?,
        };
        *held = Some(client.clone());
        Ok(client)
    }
}

fn same_workspace(
    held: koru_api_client::directory_roots::WorkspaceId,
    asked: StoreWorkspaceId,
) -> bool {
    held.as_uuid() == asked.as_uuid()
}

/// A connection the gateway no longer knows: dial again rather than fail.
fn spent(code: &str) -> bool {
    matches!(code, "unauthenticated" | "gateway_unavailable")
}

fn tool_error(error: PublicError) -> ToolError {
    match error {
        PublicError::Failure(failure) => ToolError {
            code: failure.code,
            message: failure.message,
            details: None,
        },
        PublicError::Transport(error) => ToolError::from(error),
    }
}

fn access_name(access: DirectoryMcpAccess) -> &'static str {
    match access {
        DirectoryMcpAccess::Read => "read",
        DirectoryMcpAccess::ReadWrite => "read_write",
    }
}

/// An agent's path, checked: relative, no `..`, no drive or root.
fn relative_path(text: &str) -> Result<DirectoryPath, ToolError> {
    let mut path = PathBuf::new();
    for part in text.split(['/', '\\']).filter(|part| !part.is_empty()) {
        let piece = Path::new(part);
        let mut components = piece.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(name)), None) => path.push(name),
            (Some(Component::CurDir), None) => {}
            _ => {
                return Err(ToolError::invalid(
                    "path is relative to the folder: names separated by /, no .. and no drive",
                ));
            }
        }
    }
    Ok(DirectoryPath::from_path(&path))
}

/// Where `entry` would be under `name`, in the folder it is in now. A name is
/// one name: nothing with a separator, a drive or a `..` moves it elsewhere.
fn sibling(entry: &DirectoryPath, name: &str) -> Result<DirectoryPath, ToolError> {
    let invalid =
        || ToolError::invalid("new_name is one name, without / and without a folder before it");
    if name.contains(['/', '\\']) {
        return Err(invalid());
    }
    let mut parts = Path::new(name).components();
    let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
        return Err(invalid());
    };
    let entry = entry.to_path_buf().map_err(|_| invalid())?;
    Ok(DirectoryPath::from_path(&match entry.parent() {
        Some(parent) => parent.join(name),
        None => PathBuf::from(name),
    }))
}

/// A relative path as an agent writes one back: `/` between names.
fn relative_text(path: &DirectoryPath) -> String {
    path.to_path_buf()
        .map(|path| {
            path.components()
                .filter_map(|component| match component {
                    Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| shown(path))
}

/// The folder's place on disk as a person reads it — no `\\?\` prefix.
fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

fn kind_name(kind: DirectoryEntryKind) -> &'static str {
    match kind {
        DirectoryEntryKind::Directory => "folder",
        DirectoryEntryKind::File => "file",
        DirectoryEntryKind::Link => "link",
    }
}

#[cfg(test)]
mod tests;
