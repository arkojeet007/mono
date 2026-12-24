// SPDX-License-Identifier: MPL-2.0

use std::{fmt, path::PathBuf};

pub use crate::MatchSpan;
pub use koru_store_wire::directory_roots::{DirectoryPath, DirectoryRootId, WorkspaceId};

pub const DATABASE_NAME: &str = "directory-search.db";
pub const SCHEMA_VERSION: i64 = 1;
/// Independent of the editor's much smaller whole-buffer layout limit.
pub const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_QUERY_BYTES: usize = 1024;
pub const MAX_QUERY_TERMS: usize = 16;
pub const MAX_RESULTS: usize = 100;
pub const MAX_BATCH_ENTRIES: usize = 256;
pub const MAX_BATCH_BODY_BYTES: usize = 16 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, IndexError>;

#[derive(Debug)]
pub enum IndexError {
    Sql(rusqlite::Error),
    Io(std::io::Error),
    Invalid(&'static str),
    IncompatibleSchema { found: i64 },
    ForeignDatabase,
}
impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql(e) => write!(f, "directory search database: {e}"),
            Self::Io(e) => write!(f, "directory search storage: {e}"),
            Self::Invalid(e) => write!(f, "directory search: {e}"),
            Self::IncompatibleSchema { found } => {
                write!(f, "unsupported directory search schema {found}")
            }
            Self::ForeignDatabase => write!(f, "not a directory search database"),
        }
    }
}
impl std::error::Error for IndexError {}
impl From<rusqlite::Error> for IndexError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}
impl From<std::io::Error> for IndexError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootSpec {
    pub root: DirectoryRootId,
    pub workspace: WorkspaceId,
    /// Native object identity, never a lossy display path.
    pub identity: String,
    pub label: String,
}

/// Unique across process restarts and deleting/rebuilding the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanToken {
    pub(crate) root: DirectoryRootId,
    pub(crate) generation: String,
}
impl ScanToken {
    pub fn root(&self) -> DirectoryRootId {
        self.root
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    Link,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Lossless path relative to the bound root. Labels are never addresses.
    pub path: DirectoryPath,
    pub name: String,
    pub relative_label: String,
    pub kind: EntryKind,
    /// Only already-local, supported UTF-8 text; None for binary/remote entries.
    /// Over-budget or NUL-containing text is downgraded to name/path indexing.
    pub body: Option<String>,
    pub stamp: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchedField {
    Name,
    Path,
    Body,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub root: DirectoryRootId,
    pub workspace: WorkspaceId,
    pub root_label: String,
    pub path: DirectoryPath,
    pub name: String,
    pub relative_label: String,
    pub kind: EntryKind,
    pub stamp: String,
    pub field: MatchedField,
    pub snippet: String,
    pub spans: Vec<MatchSpan>,
}

#[derive(Clone, Debug)]
pub struct RootProgress {
    pub root: DirectoryRootId,
    pub label: String,
    pub available: bool,
    pub scanning: bool,
    /// Some child entries could not be inspected; retained cache is not proof
    /// that those entries still exist. A later complete scan clears this.
    pub incomplete: bool,
    pub published_entries: u64,
    pub staged_entries: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub has_more: bool,
    pub roots: Vec<RootProgress>,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub roots: u64,
    pub published_entries: u64,
    pub staged_entries: u64,
    pub body_bytes: u64,
    pub sqlite_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DiskStats {
    pub database: Option<PathBuf>,
    pub database_bytes: u64,
    pub wal_bytes: u64,
    pub shared_memory_bytes: u64,
}
