// SPDX-License-Identifier: MPL-2.0

//! First-party, device-local directory operations. These are not MCP resources.

pub use koru_store_wire::directory_roots::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const READ_SCOPE: &str = "directory_roots.read";
pub const WRITE_SCOPE: &str = "directory_roots.write";
/// **Writing as a Bot or an agent**: files may be created, saved, renamed and
/// moved to the Recycle Bin, and only in a folder the person opened to it
/// ([`DirectoryMcpAccess::ReadWrite`]). It attaches nothing, detaches nothing
/// and cannot change a folder's access; those stay with [`WRITE_SCOPE`].
pub const AGENT_WRITE_SCOPE: &str = "directory_roots.agent_write";
pub const CAPABILITY: &str = "directory-roots";
pub const SEARCH_CAPABILITY: &str = "directory-search";
pub const MUTATION_CAPABILITY: &str = "directory-mutations";

/// **The largest text file Koru opens for editing**: its bytes, and its lines
/// (CR, LF and CRLF each one separator). One limit for both sides: the
/// gateway reads and saves nothing past it, and the editor refuses an edit
/// that would cross it. Chosen by measuring typing in a file at the limit
/// (`cargo run --release -p koru-ui --example notepad_probe -- --large`).
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
pub const MAX_TEXT_LINES: usize = 20_000;
/// The most a save or copy request may carry: the file's bytes travel as a
/// JSON array of numbers, at most four characters each, beside its target.
pub const MAX_WRITE_BODY_BYTES: usize = MAX_TEXT_BYTES * 4 + 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct AttachDirectory {
    pub workspace: WorkspaceId,
    pub path: DirectoryPath,
    pub expected_revision: u64,
    pub release_dormant: Option<DirectoryRootId>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ResolveDirectory {
    pub path: DirectoryPath,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ResolvedDirectory {
    pub binding: Option<DirectoryRootState>,
    pub relative: DirectoryPath,
    pub is_directory: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryTarget {
    pub root: DirectoryRootId,
    pub relative: DirectoryPath,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectoryEntryKind {
    Directory,
    File,
    Link,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryEntry {
    pub relative: DirectoryPath,
    pub name: String,
    pub kind: DirectoryEntryKind,
    pub bytes: u64,
    /// False means a background read must not hydrate or otherwise fetch it.
    pub locally_available: bool,
    /// When the entry last changed on disk, in milliseconds since the
    /// epoch: what a folder page sorts and dates by. Absent from an
    /// Agent older than the field, and for an entry whose time the
    /// file system does not give.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryListing {
    pub entries: Vec<DirectoryEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryFile {
    pub bytes: Vec<u8>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct SaveDirectoryFile {
    pub target: DirectoryTarget,
    pub expected_fingerprint: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CopyDirectoryFile {
    /// New included filename within an active attached root.
    pub target: DirectoryTarget,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryWriteResult {
    pub file: DirectoryFile,
    /// Original recovery files deliberately retained after Save, or candidates
    /// retained after an ambiguous native outcome. No automatic pruning.
    pub recovery_paths: Vec<DirectoryPath>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectoryCreateKind {
    File,
    Directory,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CreateDirectoryEntry {
    pub target: DirectoryTarget,
    pub kind: DirectoryCreateKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryEntryInfo {
    pub entry: DirectoryEntry,
    /// Native object identity used to reject a replaced rename source.
    pub identity: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RenameDirectoryEntry {
    pub source: DirectoryTarget,
    /// A new basename in the same root and containing folder.
    pub destination: DirectoryTarget,
    pub expected_identity: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryRenameResult {
    /// Canonical pre-rename spelling observed from the held native object.
    pub source: DirectoryTarget,
    /// Canonical acknowledged destination and the same native object identity.
    pub entry: DirectoryEntryInfo,
}

/// Move one reviewed item to the operating system's Recycle Bin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecycleDirectoryEntry {
    pub target: DirectoryTarget,
    /// The native identity read when the item was chosen; an item replaced
    /// since then is refused.
    pub expected_identity: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryRecycleResult {
    /// Canonical spelling of what was moved, observed from the native object.
    pub target: DirectoryTarget,
    pub kind: DirectoryEntryKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectorySearchQuery {
    pub workspace: WorkspaceId,
    pub query: String,
    #[serde(default)]
    pub offset: u32,
    /// Bounded by the gateway; zero uses the default page size.
    #[serde(default)]
    pub limit: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RefreshDirectories {
    pub workspace: WorkspaceId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectoryMatchedField {
    Name,
    Contents,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectorySearchHit {
    pub target: DirectoryTarget,
    pub name: String,
    pub kind: DirectoryEntryKind,
    pub root_label: String,
    pub path_label: String,
    pub matched_field: DirectoryMatchedField,
    pub snippet: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectoryIndexPhase {
    NotIndexed,
    Indexing,
    Ready,
    Unavailable,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryIndexStatus {
    pub root: DirectoryRootId,
    pub phase: DirectoryIndexPhase,
    pub indexed_entries: u64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectorySearchPage {
    pub hits: Vec<DirectorySearchHit>,
    pub roots: Vec<DirectoryIndexStatus>,
    pub next_offset: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryIndexStats {
    pub rows: u64,
    /// Local cache plus any SQLite sidecars; observed off the UI thread.
    pub disk_bytes: u64,
    pub roots: Vec<DirectoryIndexStatus>,
}
