// SPDX-License-Identifier: MPL-2.0

//! Device-local directory bindings. Paths are data, never instructions to the
//! Store to open a file. The native adapter resolves identity outside its lock.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::errors::{Code, Error, Result};
pub use crate::ids::DirectoryRootId;
use crate::ids::WorkspaceId;

/// A lossless OS path, including names which are not Unicode. This value is
/// installation-local and must never enter a synchronized manifest or export.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "encoding", content = "value", rename_all = "snake_case")]
pub enum DirectoryPath {
    UnixBytes(Vec<u8>),
    WindowsWide(Vec<u16>),
}

impl DirectoryPath {
    pub fn from_path(path: &Path) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self::UnixBytes(path.as_os_str().as_bytes().to_vec())
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self::WindowsWide(path.as_os_str().encode_wide().collect())
        }
    }

    pub fn to_path_buf(&self) -> Result<PathBuf> {
        match self {
            #[cfg(unix)]
            Self::UnixBytes(bytes) => {
                use std::os::unix::ffi::OsStringExt;
                Ok(std::ffi::OsString::from_vec(bytes.clone()).into())
            }
            #[cfg(windows)]
            Self::WindowsWide(wide) => {
                use std::os::windows::ffi::OsStringExt;
                Ok(std::ffi::OsString::from_wide(wide).into())
            }
            _ => Err(Error::new(
                Code::InvalidRequest,
                "directory path belongs to another platform",
            )),
        }
    }

    fn valid_root(&self) -> bool {
        let no_nul = match self {
            Self::UnixBytes(bytes) => !bytes.contains(&0),
            Self::WindowsWide(wide) => !wide.contains(&0),
        };
        no_nul && self.to_path_buf().is_ok_and(|path| path.is_absolute())
    }
}

/// Stable native directory identity and identities of its resolved ancestors.
/// Keys include a volume/device identity. The Store compares opaque keys and
/// never guesses case sensitivity or resolves symlinks itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DirectoryRootIdentity {
    pub object_key: String,
    pub ancestor_keys: Vec<String>,
}

impl DirectoryRootIdentity {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.object_key == other.object_key
            || self.ancestor_keys.contains(&other.object_key)
            || other.ancestor_keys.contains(&self.object_key)
    }

    fn valid(&self) -> bool {
        !self.object_key.is_empty()
            && self
                .ancestor_keys
                .iter()
                .all(|key| !key.is_empty() && key != &self.object_key)
            && self.ancestor_keys.iter().collect::<BTreeSet<_>>().len() == self.ancestor_keys.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DirectoryRoot {
    pub id: DirectoryRootId,
    pub workspace: WorkspaceId,
    pub path: DirectoryPath,
    pub identity: DirectoryRootIdentity,
    pub position: u32,
    /// Restoration must not take a directory from a newer binding. Maintained
    /// by the Store; clients may only submit `None` on a new binding.
    pub blocked_by: Option<DirectoryRootId>,
    /// What Bots and agents may do here. Absent from a registry written
    /// before the field, and from one whose folder was never opened to
    /// writing: read only. A new binding always starts there.
    #[serde(default, skip_serializing_if = "DirectoryMcpAccess::is_read")]
    pub mcp_access: DirectoryMcpAccess,
}

/// **What Bots and agents connected through MCP may do in an attached
/// folder.** The person's own choice, one folder at a time, from the folder's
/// menu. `Read` is listing, searching and reading. `ReadWrite` adds creating,
/// saving, renaming and moving to the Recycle Bin. It limits nothing the
/// person does in Koru themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DirectoryMcpAccess {
    #[default]
    Read,
    ReadWrite,
}

impl DirectoryMcpAccess {
    pub fn is_read(&self) -> bool {
        *self == Self::Read
    }

    pub fn allows_writing(self) -> bool {
        self == Self::ReadWrite
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DirectoryRootStatus {
    Active,
    Dormant,
    Blocked,
    /// Retained but not currently selectable (for example an archived workspace).
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DirectoryRootState {
    pub root: DirectoryRoot,
    pub status: DirectoryRootStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DirectoryRootsSnapshot {
    pub revision: u64,
    pub roots: Vec<DirectoryRootState>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AddDirectoryRoot {
    pub expected_revision: u64,
    pub root: DirectoryRoot,
    /// The user explicitly accepted Use elsewhere for this dormant binding.
    pub release_dormant: Option<DirectoryRootId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RemoveDirectoryRoot {
    pub expected_revision: u64,
    pub id: DirectoryRootId,
}

/// Change what Bots and agents may do in one attached folder. Addressed by
/// the binding's own id and nothing else: asking for the access a folder
/// already has is not a conflict, whatever else changed meanwhile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetDirectoryRootAccess {
    pub id: DirectoryRootId,
    pub access: DirectoryMcpAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RootLifecycle {
    Active,
    Dormant,
    Unavailable,
    Gone,
}

/// The only persisted shape. Lifecycle comes from the authoritative catalog,
/// never from a cached status supplied by a client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DirectoryRoots {
    format_version: u32,
    revision: u64,
    roots: Vec<DirectoryRoot>,
}

impl DirectoryRoots {
    pub(crate) fn load(value: Option<&str>) -> Result<Self> {
        let Some(value) = value else {
            return Ok(Self {
                format_version: 1,
                revision: 0,
                roots: Vec::new(),
            });
        };
        // Read the version first: a newer shape need not be parseable by us.
        let json: serde_json::Value = serde_json::from_str(value)
            .map_err(|_| Error::new(Code::CorruptState, "directory registry is not valid JSON"))?;
        let version = json
            .get("format_version")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                Error::new(
                    Code::CorruptState,
                    "directory registry version is missing or invalid",
                )
            })?;
        if version != 1 {
            return Err(Error::new(
                Code::SchemaTooNew,
                "unsupported directory registry format",
            ));
        }
        let registry: Self = serde_json::from_value(json).map_err(|_| {
            Error::new(
                Code::CorruptState,
                "directory registry has an invalid shape",
            )
        })?;
        let mut ids = BTreeSet::new();
        for root in &registry.roots {
            if !ids.insert(root.id)
                || !root.identity.valid()
                || !root.path.valid_root()
                || root.blocked_by == Some(root.id)
            {
                return Err(Error::new(
                    Code::CorruptState,
                    "directory registry contains an invalid binding",
                ));
            }
        }
        Ok(registry)
    }

    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self)
            .map_err(|_| Error::new(Code::Internal, "directory registry serialization failed"))
    }

    fn advance(&mut self) -> Result<()> {
        self.revision = self.revision.checked_add(1).ok_or_else(|| {
            Error::new(Code::CorruptState, "directory registry revision exhausted")
        })?;
        Ok(())
    }

    fn expect_revision(&self, expected: u64) -> Result<()> {
        if self.revision != expected {
            return Err(Error::bare(Code::DirectoryRootsChanged));
        }
        Ok(())
    }

    /// Gather every lifecycle fact before changing anything: a failed catalog
    /// read is never evidence of absence and cannot partially prune bindings.
    pub(crate) fn reconcile(
        &mut self,
        mut lifecycle: impl FnMut(WorkspaceId) -> Result<RootLifecycle>,
    ) -> Result<DirectoryRootsSnapshot> {
        let mut states = BTreeMap::new();
        for root in &self.roots {
            if let std::collections::btree_map::Entry::Vacant(entry) = states.entry(root.workspace)
            {
                entry.insert(lifecycle(root.workspace)?);
            }
        }
        let before = self.roots.clone();
        self.roots
            .retain(|root| states[&root.workspace] != RootLifecycle::Gone);
        let existing: BTreeSet<_> = self.roots.iter().map(|root| root.id).collect();
        for root in &mut self.roots {
            if root.blocked_by.is_some_and(|id| !existing.contains(&id)) {
                root.blocked_by = None;
            }
        }
        // A previously inactive root can become selectable through a catalog
        // restore. Keep the established claimant; never let two roots open it.
        let mut claimants: Vec<DirectoryRoot> = Vec::new();
        for root in &mut self.roots {
            if states[&root.workspace] == RootLifecycle::Active && root.blocked_by.is_none() {
                if let Some(other) = claimants
                    .iter()
                    .find(|other| root.identity.overlaps(&other.identity))
                {
                    root.blocked_by = Some(other.id);
                } else {
                    claimants.push(root.clone());
                }
            }
        }
        if before != self.roots {
            self.advance()?;
        }
        Ok(DirectoryRootsSnapshot {
            revision: self.revision,
            roots: self
                .roots
                .iter()
                .map(|root| DirectoryRootState {
                    root: root.clone(),
                    status: match states[&root.workspace] {
                        RootLifecycle::Dormant => DirectoryRootStatus::Dormant,
                        RootLifecycle::Unavailable => DirectoryRootStatus::Unavailable,
                        _ if root.blocked_by.is_some() => DirectoryRootStatus::Blocked,
                        _ => DirectoryRootStatus::Active,
                    },
                })
                .collect(),
        })
    }

    pub(crate) fn add(
        &mut self,
        request: AddDirectoryRoot,
        snapshot: &DirectoryRootsSnapshot,
    ) -> Result<()> {
        self.expect_revision(request.expected_revision)?;
        let root = request.root;
        if !root.path.valid_root()
            || !root.identity.valid()
            || root.blocked_by.is_some()
            // Writing is opened by the person, on a folder already attached.
            || !root.mcp_access.is_read()
            || self.roots.iter().any(|old| old.id == root.id)
        {
            return Err(Error::new(
                Code::InvalidRequest,
                "invalid new directory binding",
            ));
        }
        if snapshot.roots.iter().any(|old| {
            old.status == DirectoryRootStatus::Active && old.root.identity.overlaps(&root.identity)
        }) {
            return Err(Error::bare(Code::DirectoryRootOverlap));
        }
        if let Some(release) = request.release_dormant {
            let old = snapshot
                .roots
                .iter()
                .find(|old| old.root.id == release)
                .ok_or_else(|| Error::bare(Code::DirectoryRootUnavailable))?;
            if old.status != DirectoryRootStatus::Dormant
                || old.root.identity.object_key != root.identity.object_key
            {
                return Err(Error::bare(Code::DirectoryRootUnavailable));
            }
        } else if snapshot.roots.iter().any(|old| {
            old.status == DirectoryRootStatus::Dormant
                && old.root.identity.object_key == root.identity.object_key
        }) {
            return Err(Error::bare(Code::DirectoryRootOverlap));
        }
        self.advance()?;
        self.roots
            .retain(|old| Some(old.id) != request.release_dormant);
        // A dormant ancestor/descendant is retained. Restoring it cannot steal
        // the directory selected here; removing this binding releases it.
        for old in &mut self.roots {
            if old.identity.overlaps(&root.identity) {
                old.blocked_by = Some(root.id);
            }
        }
        self.roots.push(root);
        Ok(())
    }

    pub(crate) fn remove(&mut self, request: RemoveDirectoryRoot) -> Result<()> {
        self.expect_revision(request.expected_revision)?;
        if !self.roots.iter().any(|root| root.id == request.id) {
            return Err(Error::bare(Code::DirectoryRootUnavailable));
        }
        self.advance()?;
        self.roots.retain(|root| root.id != request.id);
        Ok(())
    }

    /// The same access again changes nothing and advances nothing.
    pub(crate) fn set_access(&mut self, request: SetDirectoryRootAccess) -> Result<()> {
        let Some(root) = self.roots.iter_mut().find(|root| root.id == request.id) else {
            return Err(Error::bare(Code::DirectoryRootUnavailable));
        };
        if root.mcp_access == request.access {
            return Ok(());
        }
        root.mcp_access = request.access;
        self.advance()
    }
}

#[cfg(test)]
mod tests;
