// SPDX-License-Identifier: MPL-2.0

//! Koru Code worktree vocabulary (protocol v25, `code` capability).
//!
//! Pure data types shared between `koru-session-host`, `koru-session-wire`,
//! `koru-session-client`, `koru-session-backend`, and the window.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SessionSummary;

/// Head state of a worktree reported by Git.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorktreeHead {
    Branch { name: String },
    Detached { oid: String },
    Unborn,
}

/// Custody state of the worktree's `koru-task` file (§6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeTaskState {
    None,
    Pending,
    Unreadable,
}

/// Koru-owned metadata read from the repository's local Git config (`koruWorktree.<name>.*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeKoruMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub task: WorktreeTaskState,
}

/// One worktree row derived from `git worktree list` and Koru's config overlay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeSummary {
    pub path: String,
    pub name: String,
    pub home: bool,
    pub locked: bool,
    pub missing: bool,
    pub head: WorktreeHead,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub koru: Option<WorktreeKoruMeta>,
}

/// Answer to `ListWorktrees`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorktreeListOutcome {
    Worktrees {
        worktrees: Vec<WorktreeSummary>,
        /// Candidate base branches (local and remote) for the New worktree dialog.
        #[serde(default)]
        branches: Vec<String>,
        /// Unique remote default branch (e.g. `origin/main`), if exactly one remote declares one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_base: Option<String>,
    },
    /// The project's folder is not inside a Git repository.
    NotARepository,
    /// `git` is not installed or is older than 2.36.
    GitUnavailable {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        found_version: Option<String>,
    },
}

/// Where a worktree's comparison base came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeBaseSource {
    Recorded,
    RemoteDefault,
}

/// Resolved comparison base for `+/−` diff stats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeBaseInfo {
    pub ref_name: String,
    pub source: WorktreeBaseSource,
}

/// Line and file counts compared against the merge base of `HEAD` and `base` (C21).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeChanges {
    pub files: u32,
    pub added: u64,
    pub removed: u64,
    pub untracked: u32,
    pub not_measured: u32,
}

/// On-demand status snapshot for one worktree. `None` means unknown, never zero (C21).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeStatus {
    pub read_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<WorktreeBaseInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<WorktreeChanges>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpushed: Option<u32>,
}

/// Agent start details supplied when creating a worktree with a task (§7, §8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeStartSpec {
    pub chat: String,
    pub profile: String,
    pub agent: String,
    pub model: String,
    pub mode: String,
    pub task: String,
}

/// Result of `CreateWorktree`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeCreated {
    pub worktree: WorktreeSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_session: Option<SessionSummary>,
    pub fetch_failed: bool,
}

/// Result of `PendingTask`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingTaskResult {
    Task { text: String },
    None,
    Unreadable { message: String },
}

/// A reason removal is refused outright with no override (C8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnpublishedCommit {
    DetachedHead,
    Submodule { path: String },
    InspectionFailed { detail: String },
}

/// Pre-removal safety inspection (C8, §7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemovalCheck {
    pub stops: Vec<SessionSummary>,
    pub uncommitted: Vec<String>,
    /// Up to ten ignored names for display, with `ignored_total` carrying the full count.
    pub ignored: Vec<String>,
    pub ignored_total: u32,
    pub unpublished: Vec<UnpublishedCommit>,
    pub branch_deletable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
}

/// Result of `RemoveWorktree`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoveWorktreeOutcome {
    Removed { branch_deleted: bool },
    Refused { check: RemovalCheck },
    Failed { message: String, files_remain: bool },
}

/// Per-project Koru Code Git settings (`koru.*`, §6).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectGitSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_prefix: Option<String>,
}
