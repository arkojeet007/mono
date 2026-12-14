// SPDX-License-Identifier: MPL-2.0

//! The `GitRunner` trait and hardened invocation descriptor.
//!
//! All bounds live here as named constants so the host and tests share one
//! source of truth (TECHNICAL.final C22).

use std::time::Duration;

/// Maximum concurrent Git processes the session host may run at once (C22).
pub const MAX_CONCURRENT_GIT_PROCESSES: usize = 4;

/// Maximum output bytes captured from a single Git invocation (C22: 8 MiB).
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// Timeout for read-only Git invocations (C22: 10 s).
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout for network fetch before worktree creation (C22: 15 s).
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// Timeout for `worktree add` and `worktree remove` (C22: 120 s).
pub const WORKTREE_MUTATION_TIMEOUT: Duration = Duration::from_secs(120);

/// Minimum supported Git version (C2: 2.36.0).
pub const MIN_GIT_VERSION: (u32, u32, u32) = (2, 36, 0);

/// Class of a Git invocation, deciding timeout and optional-lock policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitCallKind {
    /// Read-only inspection (`GIT_OPTIONAL_LOCKS=0`, 10 s timeout).
    Read,
    /// Network fetch before create (15 s timeout).
    Fetch,
    /// Config writes and lightweight mutations (10 s timeout, no optional-lock disable).
    ConfigWrite,
    /// `git worktree add` / `git worktree remove` (120 s timeout).
    WorktreeMutation,
}

impl GitCallKind {
    pub const fn timeout(self) -> Duration {
        match self {
            Self::Read | Self::ConfigWrite => READ_TIMEOUT,
            Self::Fetch => FETCH_TIMEOUT,
            Self::WorktreeMutation => WORKTREE_MUTATION_TIMEOUT,
        }
    }

    pub const fn is_read(self) -> bool {
        matches!(self, Self::Read)
    }
}

/// A single hardened `git` invocation, always represented as an argv list
/// (never a shell string).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitInvocation {
    /// Working directory for `git`, or `None` for directory-independent calls
    /// such as `git --version`.
    pub cwd: Option<String>,
    /// Exact argument vector passed to `git` (starting with `-c color.ui=false`
    /// and `-c core.pager=cat`).
    pub args: Vec<String>,
    /// Environment overrides applied on top of the inherited environment.
    pub env: Vec<(String, String)>,
    /// Timeout and lock class.
    pub kind: GitCallKind,
    /// Maximum combined output size before aborting with `OutputLimitExceeded`.
    pub max_output_bytes: usize,
    /// Redacted argument shape for `KORU_CODE_DEBUG` logs (never carries paths,
    /// branch names, or task text).
    pub shape: &'static str,
}

impl GitInvocation {
    pub(crate) fn new(
        cwd: Option<String>,
        sub_args: Vec<String>,
        kind: GitCallKind,
        shape: &'static str,
    ) -> Self {
        let mut args = Vec::with_capacity(sub_args.len() + 4);
        args.push("-c".to_owned());
        args.push("color.ui=false".to_owned());
        args.push("-c".to_owned());
        args.push("core.pager=cat".to_owned());
        args.extend(sub_args);

        let mut env = vec![("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned())];
        if kind.is_read() {
            env.push(("GIT_OPTIONAL_LOCKS".to_owned(), "0".to_owned()));
        }

        Self {
            cwd,
            args,
            env,
            kind,
            max_output_bytes: MAX_OUTPUT_BYTES,
            shape,
        }
    }
}

/// Captured bytes from a finished Git process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.status == 0
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_owned()
    }

    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_owned()
    }
}

/// Transport / execution failure of a Git invocation.
///
/// A non-zero exit code is returned in [`GitOutput`], not as a `GitError`, so
/// callers can distinguish "Git answered with exit code 1" from "Git timed out
/// or overflowed the output cap".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitError {
    /// `git` executable could not be found on `PATH`.
    NotInstalled,
    /// Invocation exceeded its timeout and its process tree was killed.
    TimedOut,
    /// Output exceeded `max_output_bytes` (8 MiB).
    OutputLimitExceeded,
    /// Operating-system spawn or pipe error.
    Io(String),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("git is not installed"),
            Self::TimedOut => f.write_str("git command timed out"),
            Self::OutputLimitExceeded => f.write_str("git output exceeded the size limit"),
            Self::Io(message) => write!(f, "git execution failed: {message}"),
        }
    }
}

impl std::error::Error for GitError {}

/// Host-supplied seam that executes a [`GitInvocation`].
pub trait GitRunner: Send + Sync {
    fn run(&self, invocation: &GitInvocation) -> Result<GitOutput, GitError>;
}
