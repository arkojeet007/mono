// SPDX-License-Identifier: MPL-2.0

//! Koru Projects worktree manager inside `koru-session-host`.
//!
//! Implements TECHNICAL.final §§4–11:
//! - Git's `worktree list` is the truth; Koru keeps a small overlay in the
//!   repository's local Git config (`koru.*`, `koruWorktree.<name>.*`).
//! - One serialized queue per repository (keyed by common Git dir) protects
//!   `worktree add`, `worktree remove` and config writes from `.git/config.lock`
//!   collisions.
//! - Rule 1: Koru never deletes a worktree file itself; only `git worktree remove` does.
//! - Rule 2: Removal keeps the branch unless *Delete branch too* is requested
//!   and every commit on it is reachable from a remote-tracking ref or another
//!   local branch.

pub mod process_runner;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use koru_git::{
    GitError, GitRunner, GitWorktreeEntry, GitWorktreeHead, KoruGitConfig, ProjectGitConfig,
    WorktreeGitRecord, cmd_absolute_git_dir, cmd_branch_unpublished, cmd_check_ref_format_branch,
    cmd_config_get_koru, cmd_config_set, cmd_config_unset, cmd_count_tree_files, cmd_delete_branch,
    cmd_detached_unpublished, cmd_diff_numstat, cmd_fetch_remote_branch, cmd_list_branches,
    cmd_ls_files_stage, cmd_merge_base, cmd_probe_repo, cmd_remote_heads,
    cmd_rev_parse_head_in_git_dir, cmd_rev_parse_verify, cmd_status_porcelain,
    cmd_submodule_unpublished, cmd_unpushed_count, cmd_version, cmd_worktree_add,
    cmd_worktree_list, cmd_worktree_remove, is_valid_worktree_name, normalize_path_for_compare,
    parse_branch_refs, parse_koru_config, parse_numstat, parse_repo_probe, parse_status_v2,
    parse_submodule_entries, parse_u32_count, parse_unique_remote_default, parse_version,
    parse_worktree_list, path_is_inside, paths_equal, platform_case_insensitive,
};
use koru_session_protocol::{
    ErrorCode, PendingTaskResult, ProjectGitSettings, ProjectId, RemovalCheck,
    RemoveWorktreeOutcome, SessionFailure, SessionSummary, UnpublishedCommit, WorktreeBaseInfo,
    WorktreeBaseSource, WorktreeChanges, WorktreeCreateProgress, WorktreeCreateStep,
    WorktreeCreated, WorktreeHead, WorktreeKoruMeta, WorktreeListOutcome, WorktreeStartSpec,
    WorktreeStatus, WorktreeSummary, WorktreeTaskState,
};

/// File name inside each worktree's private Git folder holding the pending task (§6).
pub const KORU_TASK_FILE: &str = "koru-task";

/// Default worktree folder relative to the project root (C5).
pub const DEFAULT_WORKTREE_FOLDER: &str = ".wt";

/// Maximum ignored paths named explicitly in `RemovalCheck` (C8: up to ten, then *and N more*).
pub const MAX_IGNORED_NAMES: usize = 10;

/// Timeout for stopping Koru-owned sessions inside a worktree before removal (§7).
pub const STOP_SESSIONS_TIMEOUT: Duration = Duration::from_secs(10);

/// Minimal filesystem seam so host unit tests run without touching disk.
pub trait CodeFs: Send + Sync {
    fn write_atomic(&self, path: &Path, content: &[u8]) -> Result<(), String>;
    fn read_utf8(&self, path: &Path) -> Result<Option<String>, String>;
    fn remove_file(&self, path: &Path) -> Result<(), String>;
    fn path_exists(&self, path: &Path) -> bool;
    fn ensure_line_in_file(&self, path: &Path, line: &str) -> Result<(), String>;
    fn find_git_dirs_under_modules(&self, modules_dir: &Path) -> Result<Vec<String>, String>;
    fn has_dot_git(&self, dir: &Path) -> bool;
    /// How many files are under `dir`, not counting anything named `.git`,
    /// stopping at `limit`. A folder that is not there yet holds none.
    fn count_files(&self, dir: &Path, limit: u32) -> u32;
}

/// Host session seam for stopping worktree sessions and launching the Setup terminal.
pub trait SessionControl {
    fn sessions_in_worktree(&self, worktree_path: &str) -> Vec<SessionSummary>;
    fn stop_sessions_in_worktree(
        &self,
        worktree_path: &str,
        timeout: Duration,
    ) -> Result<(), Vec<SessionSummary>>;
    fn start_setup_terminal(
        &self,
        project_id: ProjectId,
        worktree_path: &str,
        argv: Vec<String>,
    ) -> Result<SessionSummary, String>;
}

/// Build the platform shell argv for `koru.setup` (C7).
pub fn setup_command_argv(command: &str) -> Vec<String> {
    setup_command_argv_for(
        command,
        cfg!(windows),
        std::env::var("SHELL").ok().as_deref(),
    )
}

pub fn setup_command_argv_for(
    command: &str,
    windows: bool,
    unix_shell: Option<&str>,
) -> Vec<String> {
    if windows {
        vec![
            "powershell.exe".to_owned(),
            "-NoLogo".to_owned(),
            "-NoProfile".to_owned(),
            "-NonInteractive".to_owned(),
            "-Command".to_owned(),
            command.to_owned(),
        ]
    } else {
        match unix_shell.filter(|s| !s.is_empty()) {
            Some(shell) => vec![shell.to_owned(), "-lc".to_owned(), command.to_owned()],
            None => vec!["/bin/sh".to_owned(), "-c".to_owned(), command.to_owned()],
        }
    }
}

/// One mutex per repository (keyed by normalized common Git dir) so concurrent
/// creates, removes and config writes never collide on `.git/config.lock` (§5).
#[derive(Default)]
pub struct RepoQueues {
    locks: Mutex<BTreeMap<String, Arc<Mutex<()>>>>,
}

impl RepoQueues {
    pub fn lock_for(&self, common_dir: &str, case_insensitive: bool) -> Arc<Mutex<()>> {
        let key = normalize_path_for_compare(common_dir, case_insensitive);
        let mut guard = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(guard.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
    }
}

/// One creation that has not answered yet, and where its files are landing.
struct RunningCreate {
    project: ProjectId,
    name: String,
    progress: WorktreeCreateProgress,
    /// The folder `git worktree add` is filling, once it has started.
    folder: Option<String>,
}

/// The creations in flight, for `CreateWorktreeProgress` to read.
///
/// **Its own lock, never the repository's.** A creation holds its
/// repository's queue for as long as Git runs; a reader that waited for that
/// would learn the step only once there were no more steps.
#[derive(Default)]
struct RunningCreates {
    entries: Mutex<Vec<RunningCreate>>,
}

impl RunningCreates {
    fn update(&self, project: ProjectId, name: &str, change: impl FnOnce(&mut RunningCreate)) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = entries
            .iter_mut()
            .find(|e| e.project == project && e.name == name)
        {
            change(entry);
        }
    }
}

/// Takes a creation off the list however it ends, an early `?` included.
struct RunningCreateGuard<'a> {
    running: &'a RunningCreates,
    project: ProjectId,
    name: String,
}

impl Drop for RunningCreateGuard<'_> {
    fn drop(&mut self) {
        let mut entries = self
            .running
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        entries.retain(|e| !(e.project == self.project && e.name == self.name));
    }
}

/// Stateful Koru Projects operations coordinator inside `koru-session-host`.
pub struct CodeService<R: GitRunner, F: CodeFs> {
    git: R,
    fs: F,
    queues: RepoQueues,
    running_creates: RunningCreates,
    case_insensitive: bool,
}

impl<R: GitRunner, F: CodeFs> CodeService<R, F> {
    pub fn new(git: R, fs: F) -> Self {
        Self {
            git,
            fs,
            queues: RepoQueues::default(),
            running_creates: RunningCreates::default(),
            case_insensitive: platform_case_insensitive(),
        }
    }

    #[cfg(test)]
    pub fn with_case_sensitivity(git: R, fs: F, case_insensitive: bool) -> Self {
        Self {
            git,
            fs,
            queues: RepoQueues::default(),
            running_creates: RunningCreates::default(),
            case_insensitive,
        }
    }

    fn check_git_version(&self) -> Result<(), WorktreeListOutcome> {
        match self.git.run(&cmd_version()) {
            Ok(out) if out.success() => match parse_version(&out.stdout) {
                Some(v) if v.is_supported() => Ok(()),
                Some(v) => Err(WorktreeListOutcome::GitUnavailable {
                    found_version: Some(v.to_string()),
                }),
                None => Err(WorktreeListOutcome::GitUnavailable {
                    found_version: None,
                }),
            },
            Ok(_) | Err(GitError::NotInstalled) => Err(WorktreeListOutcome::GitUnavailable {
                found_version: None,
            }),
            Err(_) => Err(WorktreeListOutcome::GitUnavailable {
                found_version: None,
            }),
        }
    }

    fn probe_repo(&self, project_root: &str) -> Result<koru_git::RepoProbe, ProbeFailure> {
        if let Err(WorktreeListOutcome::GitUnavailable { found_version }) = self.check_git_version()
        {
            return Err(ProbeFailure::GitUnavailable { found_version });
        }
        let out = self
            .git
            .run(&cmd_probe_repo(project_root))
            .map_err(|e| ProbeFailure::Error(e.to_string()))?;
        if !out.success() {
            return Err(ProbeFailure::NotARepository);
        }
        parse_repo_probe(&out.stdout).ok_or(ProbeFailure::NotARepository)
    }

    fn config_path(common_dir: &str) -> String {
        join_path_str(common_dir, "config")
    }

    fn read_config(&self, common_dir: &str) -> KoruGitConfig {
        let cfg_file = Self::config_path(common_dir);
        match self.git.run(&cmd_config_get_koru(&cfg_file)) {
            Ok(out) if out.success() => parse_koru_config(&out.stdout),
            _ => KoruGitConfig::default(),
        }
    }

    fn list_git_worktrees(&self, project_root: &str) -> Result<Vec<GitWorktreeEntry>, String> {
        let out = self
            .git
            .run(&cmd_worktree_list(project_root))
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err(out.stderr_text());
        }
        Ok(parse_worktree_list(&out.stdout))
    }

    fn private_git_dir_for(
        &self,
        worktree_path: &str,
        common_dir: &str,
        missing: bool,
    ) -> Option<String> {
        if !missing {
            if let Ok(out) = self.git.run(&cmd_absolute_git_dir(worktree_path))
                && out.success()
            {
                let dir = out.stdout_text();
                if !dir.is_empty() {
                    return Some(dir);
                }
            }
        }
        // Fallback for a worktree whose folder was deleted outside Koru:
        // inspect `<common_dir>/worktrees/<leaf>` by matching `gitdir` or leaf name.
        let leaf = Path::new(worktree_path).file_name()?.to_string_lossy();
        let candidate = join_path_str(&join_path_str(common_dir, "worktrees"), &leaf);
        if self.fs.path_exists(Path::new(&candidate)) {
            return Some(candidate);
        }
        None
    }

    fn task_state_for(&self, private_git_dir: Option<&str>) -> WorktreeTaskState {
        let Some(git_dir) = private_git_dir else {
            return WorktreeTaskState::None;
        };
        let task_path = Path::new(git_dir).join(KORU_TASK_FILE);
        match self.fs.read_utf8(&task_path) {
            Ok(Some(_)) => WorktreeTaskState::Pending,
            Ok(None) => WorktreeTaskState::None,
            Err(_) => WorktreeTaskState::Unreadable,
        }
    }

    fn build_summary(
        &self,
        entry: &GitWorktreeEntry,
        index: usize,
        common_dir: &str,
        config: &KoruGitConfig,
    ) -> WorktreeSummary {
        let home = index == 0;
        let missing = entry.prunable || !self.fs.path_exists(Path::new(&entry.path));
        let matched = find_record_for_path(config, &entry.path, self.case_insensitive);
        let name = matched
            .map(|rec| rec.name.clone())
            .unwrap_or_else(|| fallback_worktree_name(entry));
        let head = match &entry.head {
            GitWorktreeHead::Branch { name } => WorktreeHead::Branch { name: name.clone() },
            GitWorktreeHead::Detached { oid } => WorktreeHead::Detached { oid: oid.clone() },
            GitWorktreeHead::Unborn => WorktreeHead::Unborn,
        };
        let koru = matched.map(|rec| {
            let private_dir = self.private_git_dir_for(&entry.path, common_dir, missing);
            let task = self.task_state_for(private_dir.as_deref());
            WorktreeKoruMeta {
                created_ms: rec.created_ms,
                base_ref: rec.base_ref.clone(),
                chat: rec.chat.clone(),
                profile: rec.profile.clone(),
                agent: rec.agent.clone(),
                model: rec.model.clone(),
                mode: rec.mode.clone(),
                task,
            }
        });

        WorktreeSummary {
            path: entry.path.clone(),
            name,
            home,
            locked: entry.locked,
            missing,
            head,
            koru,
        }
    }

    /// `ListWorktrees` (§8)
    pub fn list_worktrees(
        &self,
        project_root: &str,
    ) -> Result<WorktreeListOutcome, SessionFailure> {
        let probe = match self.probe_repo(project_root) {
            Ok(probe) => probe,
            Err(ProbeFailure::NotARepository) => return Ok(WorktreeListOutcome::NotARepository),
            Err(ProbeFailure::GitUnavailable { found_version }) => {
                tracing::warn!(
                    target: "koru_code",
                    found_version = found_version.as_deref().unwrap_or("missing"),
                    "git unavailable or older than 2.36"
                );
                return Ok(WorktreeListOutcome::GitUnavailable { found_version });
            }
            Err(ProbeFailure::Error(message)) => {
                return Err(SessionFailure {
                    code: ErrorCode::Internal,
                    message,
                });
            }
        };

        let entries = self
            .list_git_worktrees(&probe.toplevel)
            .map_err(|message| SessionFailure {
                code: ErrorCode::Internal,
                message,
            })?;
        let config = self.read_config(&probe.common_dir);

        let worktrees = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.bare)
            .map(|(idx, entry)| self.build_summary(entry, idx, &probe.common_dir, &config))
            .collect();

        let default_base = self
            .git
            .run(&cmd_remote_heads(&probe.toplevel))
            .ok()
            .filter(|o| o.success())
            .and_then(|o| parse_unique_remote_default(&o.stdout))
            .map(|d| d.ref_name);

        let branches = self
            .git
            .run(&cmd_list_branches(&probe.toplevel))
            .ok()
            .filter(|o| o.success())
            .map(|o| {
                parse_branch_refs(&o.stdout)
                    .into_iter()
                    .map(|b| b.short_name)
                    .collect()
            })
            .unwrap_or_default();

        Ok(WorktreeListOutcome::Worktrees {
            worktrees,
            branches,
            default_base,
        })
    }

    /// `WorktreeStatus` (§8, C21)
    pub fn worktree_status(
        &self,
        project_root: &str,
        worktree_path: &str,
        now_ms: i64,
    ) -> Result<WorktreeStatus, SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let config = self.read_config(&probe.common_dir);
        let record = find_record_for_path(&config, worktree_path, self.case_insensitive);

        // Determine comparison base: recorded base first, else unique remote default, else none (§8).
        let (base_info, base_rev_for_merge_base) = if let Some(rec) = record
            && let Some(ref_name) = rec.base_ref.clone()
        {
            let rev = rec.base_oid.clone().unwrap_or_else(|| ref_name.clone());
            (
                Some(WorktreeBaseInfo {
                    ref_name,
                    source: WorktreeBaseSource::Recorded,
                }),
                Some(rev),
            )
        } else {
            let unique = self
                .git
                .run(&cmd_remote_heads(&probe.toplevel))
                .ok()
                .filter(|o| o.success())
                .and_then(|o| parse_unique_remote_default(&o.stdout));
            match unique {
                Some(d) => (
                    Some(WorktreeBaseInfo {
                        ref_name: d.ref_name,
                        source: WorktreeBaseSource::RemoteDefault,
                    }),
                    Some(d.full_ref),
                ),
                None => (None, None),
            }
        };

        // Unpushed commits do not depend on the base (§8).
        let unpushed = self
            .git
            .run(&cmd_unpushed_count(worktree_path))
            .ok()
            .filter(|o| o.success())
            .and_then(|o| parse_u32_count(&o.stdout));

        // `+/−` compares the working tree with merge-base(HEAD, base); None if unknown (C21).
        let changes = if let Some(base_rev) = base_rev_for_merge_base {
            self.compute_changes(worktree_path, &base_rev)
        } else {
            None
        };

        Ok(WorktreeStatus {
            read_at_ms: now_ms,
            base: base_info,
            changes,
            unpushed,
        })
    }

    fn compute_changes(&self, worktree_path: &str, base_rev: &str) -> Option<WorktreeChanges> {
        let head_oid = self.resolve_oid(worktree_path, "HEAD")?;
        let base_oid = self.resolve_oid(worktree_path, base_rev)?;
        let mb_cmd = cmd_merge_base(worktree_path, &head_oid, &base_oid).ok()?;
        let mb_out = self.git.run(&mb_cmd).ok()?;
        if !mb_out.success() {
            return None;
        }
        let merge_base = mb_out.stdout_text();
        let diff_cmd = cmd_diff_numstat(worktree_path, &merge_base).ok()?;
        let diff_out = self.git.run(&diff_cmd).ok()?;
        if !diff_out.success() {
            return None;
        }
        let numstat = parse_numstat(&diff_out.stdout);

        let status_out = self
            .git
            .run(&cmd_status_porcelain(worktree_path, false))
            .ok()?;
        if !status_out.success() {
            return None;
        }
        let status = parse_status_v2(&status_out.stdout);

        Some(WorktreeChanges {
            files: numstat.files,
            added: numstat.added,
            removed: numstat.removed,
            untracked: status.untracked.len() as u32,
            not_measured: numstat.not_measured,
        })
    }

    fn resolve_oid(&self, cwd: &str, rev: &str) -> Option<String> {
        let cmd = cmd_rev_parse_verify(cwd, rev).ok()?;
        let out = self.git.run(&cmd).ok()?;
        if !out.success() {
            return None;
        }
        let oid = out.stdout_text();
        if oid.is_empty() { None } else { Some(oid) }
    }

    /// `CreateWorktreeProgress`: how far the creation of `name` has got, or
    /// `None` when none is running.
    ///
    /// The files are counted here, on the asker's thread: the creation's own
    /// thread is inside `git worktree add` and cannot say.
    pub fn create_progress(
        &self,
        project: ProjectId,
        name: &str,
    ) -> Option<WorktreeCreateProgress> {
        let (mut progress, folder) = {
            let entries = self
                .running_creates
                .entries
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let entry = entries
                .iter()
                .find(|e| e.project == project && e.name == name)?;
            (entry.progress.clone(), entry.folder.clone())
        };
        if progress.step == WorktreeCreateStep::Checkout
            && let Some(folder) = folder
        {
            let limit = progress.files_total.unwrap_or(u32::MAX);
            progress.files_done = Some(self.fs.count_files(Path::new(&folder), limit));
        }
        Some(progress)
    }

    fn begin_create(
        &self,
        project: ProjectId,
        name: &str,
        setup: Option<&str>,
    ) -> RunningCreateGuard<'_> {
        let mut entries = self
            .running_creates
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        entries.retain(|e| !(e.project == project && e.name == name));
        entries.push(RunningCreate {
            project,
            name: name.to_owned(),
            progress: WorktreeCreateProgress {
                step: WorktreeCreateStep::CheckName,
                fetch_ref: None,
                fetch_failed: false,
                setup: setup.map(str::to_owned),
                files_done: None,
                files_total: None,
            },
            folder: None,
        });
        RunningCreateGuard {
            running: &self.running_creates,
            project,
            name: name.to_owned(),
        }
    }

    /// How many files `rev` holds, for the checkout's total. `None` when Git
    /// will not say: the count is a courtesy, never a reason to fail.
    fn count_tree_files(&self, cwd: &str, rev: &str) -> Option<u32> {
        let cmd = cmd_count_tree_files(cwd, rev).ok()?;
        let out = self.git.run(&cmd).ok()?;
        if !out.success() {
            return None;
        }
        let files = out
            .stdout
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .count();
        u32::try_from(files).ok().filter(|n| *n > 0)
    }

    /// `CreateWorktree` (§7, C5, C6, C7, C10, C11, C16)
    #[allow(clippy::too_many_arguments)]
    pub fn create_worktree(
        &self,
        project_id: ProjectId,
        project_root: &str,
        name: &str,
        base: &str,
        start: Option<&WorktreeStartSpec>,
        now_ms: i64,
        sessions: &dyn SessionControl,
    ) -> Result<WorktreeCreated, SessionFailure> {
        self.create_worktree_in(
            project_id,
            project_root,
            name,
            base,
            None,
            start,
            now_ms,
            sessions,
        )
    }

    /// `CreateWorktree` with an optional custom parent `folder` (defaulting to
    /// `koru.worktreeFolder` or `.wt` under `project_root`).
    #[allow(clippy::too_many_arguments)]
    pub fn create_worktree_in(
        &self,
        project_id: ProjectId,
        project_root: &str,
        name: &str,
        base: &str,
        folder: Option<&str>,
        start: Option<&WorktreeStartSpec>,
        now_ms: i64,
        sessions: &dyn SessionControl,
    ) -> Result<WorktreeCreated, SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let repo_lock = self
            .queues
            .lock_for(&probe.common_dir, self.case_insensitive);
        let _guard = repo_lock.lock().unwrap_or_else(|e| e.into_inner());

        if !is_valid_worktree_name(name) {
            return Err(invalid_request("invalid worktree name"));
        }

        let config = self.read_config(&probe.common_dir);
        let branch_prefix = config.project.branch_prefix.as_deref().unwrap_or("");
        let branch = format!("{branch_prefix}{name}");

        // Lost-reply replay check (§7):
        // Returns the existing worktree ONLY when its record is complete (`chat` present),
        // the recorded chat id matches the request's, AND `koru-task` holds the request's task.
        if let Some(spec) = start
            && let Some(rec) = config.worktrees.get(name)
            && rec.removed_ms.is_none()
            && rec.chat.as_deref() == Some(spec.chat.as_str())
            && let Some(existing_path) = rec.path.as_deref()
        {
            let entries = self.list_git_worktrees(&probe.toplevel).unwrap_or_default();
            if let Some((idx, entry)) = entries
                .iter()
                .enumerate()
                .find(|(_, e)| paths_equal(&e.path, existing_path, self.case_insensitive))
            {
                let private_dir =
                    self.private_git_dir_for(&entry.path, &probe.common_dir, entry.prunable);
                if let Some(dir) = private_dir {
                    let task_path = Path::new(&dir).join(KORU_TASK_FILE);
                    if let Ok(Some(saved_task)) = self.fs.read_utf8(&task_path)
                        && saved_task == spec.task
                    {
                        let summary = self.build_summary(entry, idx, &probe.common_dir, &config);
                        return Ok(WorktreeCreated {
                            worktree: summary,
                            setup_session: None,
                            fetch_failed: false,
                        });
                    }
                }
            }
        }

        // From here the creation is on the list `CreateWorktreeProgress` reads.
        let _running = self.begin_create(project_id, name, config.project.setup.as_deref());
        let step = |change: &dyn Fn(&mut RunningCreate)| {
            self.running_creates
                .update(project_id, name, |entry| change(entry));
        };

        // 1. Check the name (C6, C16): must pass `check-ref-format --branch` and not be taken
        // by a branch, a folder, or any `koruWorktree` section (including removed ones).
        let check_ref_cmd = cmd_check_ref_format_branch(&probe.toplevel, &branch)
            .map_err(|m| invalid_request(&m))?;
        let check_ref_out = self
            .git
            .run(&check_ref_cmd)
            .map_err(|e| internal_error(e.to_string()))?;
        if !check_ref_out.success() {
            return Err(invalid_request("invalid branch name"));
        }

        if config.worktrees.contains_key(name) {
            return Err(conflict("name taken"));
        }
        let branch_ref = format!("refs/heads/{branch}");
        if self.resolve_oid(&probe.toplevel, &branch_ref).is_some() {
            return Err(conflict("name taken"));
        }

        let custom_folder = folder.map(str::trim).filter(|f| !f.is_empty());
        let wt_folder_cfg = custom_folder
            .or(config.project.worktree_folder.as_deref())
            .unwrap_or(DEFAULT_WORKTREE_FOLDER);
        let wt_parent = resolve_worktree_parent(&probe.toplevel, wt_folder_cfg);
        let wt_path = join_path_str(&wt_parent, name);
        if self.fs.path_exists(Path::new(&wt_path)) {
            return Err(conflict("name taken"));
        }

        // 2. Fetch the base if it is a remote ref (C11).
        let (create_from_ref, fetch_failed) =
            self.prepare_base_ref(&probe.toplevel, base, &|remote_ref| {
                step(&|entry| {
                    entry.progress.step = WorktreeCreateStep::Fetch;
                    entry.progress.fetch_ref = Some(remote_ref.to_owned());
                });
            })?;
        let files_total = self.count_tree_files(&probe.toplevel, &create_from_ref);
        step(&|entry| {
            entry.progress.step = WorktreeCreateStep::Checkout;
            entry.progress.fetch_failed = fetch_failed;
            entry.progress.files_total = files_total;
            entry.folder = Some(wt_path.clone());
        });

        // Add `/.wt/` to `.git/info/exclude` when using the default `.wt` folder (C5).
        let default_wt_parent = resolve_worktree_parent(&probe.toplevel, DEFAULT_WORKTREE_FOLDER);
        if paths_equal(&wt_parent, &default_wt_parent, self.case_insensitive) {
            let exclude_path = Path::new(&probe.common_dir).join("info").join("exclude");
            let _ = self.fs.ensure_line_in_file(&exclude_path, "/.wt/");
        }

        // 3. `git worktree add --no-track -b <branch> -- <path> <base>`
        let add_cmd = cmd_worktree_add(&probe.toplevel, &branch, &wt_path, &create_from_ref)
            .map_err(|m| invalid_request(&m))?;
        let add_out = self
            .git
            .run(&add_cmd)
            .map_err(|e| internal_error(e.to_string()))?;
        if !add_out.success() {
            // Git removes the half-made folder itself but leaves the branch
            // it made first, and a branch of that name is what refuses the
            // retry. It did not exist a moment ago (checked above, under this
            // repository's lock), so it holds nothing but the base.
            if self.resolve_oid(&probe.toplevel, &branch_ref).is_some()
                && let Ok(delete_cmd) = cmd_delete_branch(&probe.toplevel, &branch)
            {
                let _ = self.git.run(&delete_cmd);
            }
            return Err(SessionFailure {
                code: ErrorCode::InvalidRequest,
                message: non_empty_err(&add_out.stderr_text(), "git worktree add failed"),
            });
        }
        step(&|entry| {
            entry.progress.step = WorktreeCreateStep::Save;
            entry.progress.files_done = entry.progress.files_total;
            entry.folder = None;
        });

        // Read back the actual commit OID and private Git directory from the new worktree.
        let base_oid = self.resolve_oid(&wt_path, "HEAD").ok_or_else(|| {
            internal_error("worktree created, but could not read its HEAD commit".to_owned())
        })?;
        let private_git_dir = self
            .private_git_dir_for(&wt_path, &probe.common_dir, false)
            .ok_or_else(|| {
                internal_error("worktree created, but could not locate its Git folder".to_owned())
            })?;

        // 4. Write the record (§6, §7): `koru-task` first, then keys, `chat` LAST.
        // Failure at any point returns an error, never a success!
        if let Some(spec) = start {
            let task_path = Path::new(&private_git_dir).join(KORU_TASK_FILE);
            self.fs
                .write_atomic(&task_path, spec.task.as_bytes())
                .map_err(|e| {
                    internal_error(format!(
                        "worktree created, but failed to save task file: {e}"
                    ))
                })?;
        }

        let cfg_file = Self::config_path(&probe.common_dir);
        let section = format!("koruWorktree.{name}");
        self.write_config_key(&cfg_file, &format!("{section}.path"), &wt_path)?;
        self.write_config_key(
            &cfg_file,
            &format!("{section}.created"),
            &now_ms.to_string(),
        )?;
        self.write_config_key(&cfg_file, &format!("{section}.baseRef"), base)?;
        self.write_config_key(&cfg_file, &format!("{section}.baseOid"), &base_oid)?;

        if let Some(spec) = start {
            self.write_config_key(&cfg_file, &format!("{section}.profile"), &spec.profile)?;
            self.write_config_key(&cfg_file, &format!("{section}.agent"), &spec.agent)?;
            self.write_config_key(&cfg_file, &format!("{section}.model"), &spec.model)?;
            self.write_config_key(&cfg_file, &format!("{section}.mode"), &spec.mode)?;
            // Written LAST (§6): a record is complete only when `chat` is present.
            self.write_config_key(&cfg_file, &format!("{section}.chat"), &spec.chat)?;
            // Update last-used agent for this project (C10).
            let _ = self.write_config_key(&cfg_file, "koru.agent", &spec.agent);
        }

        // 5. Start Setup terminal if `koru.setup` is configured (C7).
        let setup_session = if let Some(setup_cmd) = config.project.setup.as_deref() {
            step(&|entry| entry.progress.step = WorktreeCreateStep::Setup);
            let argv = setup_command_argv(setup_cmd);
            match sessions.start_setup_terminal(project_id, &wt_path, argv) {
                Ok(session) => Some(session),
                Err(err) => {
                    tracing::warn!(target: "koru_code", error = %err, "failed to start setup terminal");
                    None
                }
            }
        } else {
            None
        };

        tracing::info!(
            target: "koru_code",
            fetch_failed,
            has_setup = setup_session.is_some(),
            has_task = start.is_some(),
            "worktree created"
        );

        let updated_config = self.read_config(&probe.common_dir);
        let worktree = WorktreeSummary {
            path: wt_path.clone(),
            name: name.to_owned(),
            home: false,
            locked: false,
            missing: false,
            head: WorktreeHead::Branch { name: branch },
            koru: Some(WorktreeKoruMeta {
                created_ms: Some(now_ms),
                base_ref: Some(base.to_owned()),
                chat: start.map(|s| s.chat.clone()),
                profile: start.map(|s| s.profile.clone()),
                agent: start.map(|s| s.agent.clone()),
                model: start.map(|s| s.model.clone()),
                mode: start.map(|s| s.mode.clone()),
                task: if start.is_some() {
                    WorktreeTaskState::Pending
                } else {
                    WorktreeTaskState::None
                },
            }),
        };
        let _ = updated_config;

        Ok(WorktreeCreated {
            worktree,
            setup_session,
            fetch_failed,
        })
    }

    /// `on_fetch` is told the remote branch just before it is fetched.
    fn prepare_base_ref(
        &self,
        toplevel: &str,
        base: &str,
        on_fetch: &dyn Fn(&str),
    ) -> Result<(String, bool), SessionFailure> {
        // Check whether `base` is a remote ref `<remote>/<branch>`:
        // Either `refs/remotes/<base>` already exists, or `<remote>/<branch>` has a
        // slash and is not a local branch (`refs/heads/<base>`).
        let remote_candidate = base.strip_prefix("refs/remotes/").unwrap_or(base);
        let is_local_branch = self
            .resolve_oid(toplevel, &format!("refs/heads/{base}"))
            .is_some();

        if !is_local_branch
            && let Some((remote, branch)) = remote_candidate.split_once('/')
            && !remote.is_empty()
            && !branch.is_empty()
        {
            let target_ref = format!("refs/remotes/{remote}/{branch}");
            on_fetch(&format!("{remote}/{branch}"));
            let fetch_cmd = cmd_fetch_remote_branch(toplevel, remote, branch)
                .map_err(|m| invalid_request(&m))?;
            let fetched = match self.git.run(&fetch_cmd) {
                Ok(out) if out.success() => true,
                _ => false,
            };
            if fetched {
                // Verify the exact ref we just fetched into.
                if self.resolve_oid(toplevel, &target_ref).is_some() {
                    return Ok((target_ref, false));
                }
            }
            // Fetch failed: fall back to local copy of that ref if it exists (C11).
            if self.resolve_oid(toplevel, &target_ref).is_some() {
                return Ok((target_ref, true));
            }
            return Err(SessionFailure {
                code: ErrorCode::InvalidRequest,
                message: format!("Could not fetch {remote}/{branch} and no local copy exists"),
            });
        }

        // Local branch or commit-ish: verify with `--verify --end-of-options`.
        let verify_ref = if is_local_branch {
            format!("refs/heads/{base}")
        } else {
            base.to_owned()
        };
        if self.resolve_oid(toplevel, &verify_ref).is_none() {
            return Err(invalid_request("base revision not found"));
        }
        Ok((verify_ref, false))
    }

    fn write_config_key(
        &self,
        cfg_file: &str,
        key: &str,
        value: &str,
    ) -> Result<(), SessionFailure> {
        let cmd = cmd_config_set(cfg_file, key, value).map_err(|m| invalid_request(&m))?;
        let out = self
            .git
            .run(&cmd)
            .map_err(|e| internal_error(format!("failed to write Git config: {e}")))?;
        if !out.success() {
            return Err(internal_error(non_empty_err(
                &out.stderr_text(),
                "failed to write Git config",
            )));
        }
        Ok(())
    }

    /// `PendingTask` (§8)
    pub fn pending_task(
        &self,
        project_root: &str,
        worktree_path: &str,
    ) -> Result<PendingTaskResult, SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let entries = self
            .list_git_worktrees(&probe.toplevel)
            .map_err(internal_error)?;
        let entry = entries
            .iter()
            .find(|e| paths_equal(&e.path, worktree_path, self.case_insensitive))
            .ok_or_else(|| not_found("worktree not found"))?;
        let missing = entry.prunable || !self.fs.path_exists(Path::new(&entry.path));
        let Some(private_dir) = self.private_git_dir_for(&entry.path, &probe.common_dir, missing)
        else {
            return Ok(PendingTaskResult::None);
        };
        let task_path = Path::new(&private_dir).join(KORU_TASK_FILE);
        match self.fs.read_utf8(&task_path) {
            Ok(Some(text)) => Ok(PendingTaskResult::Task { text }),
            Ok(None) => Ok(PendingTaskResult::None),
            Err(message) => Ok(PendingTaskResult::Unreadable { message }),
        }
    }

    /// `TaskDelivered` (§7, §8)
    pub fn task_delivered(
        &self,
        project_root: &str,
        worktree_path: &str,
    ) -> Result<(), SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let repo_lock = self
            .queues
            .lock_for(&probe.common_dir, self.case_insensitive);
        let _guard = repo_lock.lock().unwrap_or_else(|e| e.into_inner());

        let entries = self
            .list_git_worktrees(&probe.toplevel)
            .map_err(internal_error)?;
        let entry = entries
            .iter()
            .find(|e| paths_equal(&e.path, worktree_path, self.case_insensitive))
            .ok_or_else(|| not_found("worktree not found"))?;
        let missing = entry.prunable || !self.fs.path_exists(Path::new(&entry.path));
        if let Some(private_dir) = self.private_git_dir_for(&entry.path, &probe.common_dir, missing)
        {
            let task_path = Path::new(&private_dir).join(KORU_TASK_FILE);
            self.fs
                .remove_file(&task_path)
                .map_err(|e| internal_error(format!("failed to clear task file: {e}")))?;
        }
        Ok(())
    }

    /// `SetWorktreeChat` (§6, §7, §8): records the four keys first and `chat` LAST;
    /// refused when the worktree already has a recorded chat.
    #[allow(clippy::too_many_arguments)]
    pub fn set_worktree_chat(
        &self,
        project_root: &str,
        worktree_path: &str,
        chat: &str,
        profile: &str,
        agent: &str,
        model: &str,
        mode: &str,
    ) -> Result<(), SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let repo_lock = self
            .queues
            .lock_for(&probe.common_dir, self.case_insensitive);
        let _guard = repo_lock.lock().unwrap_or_else(|e| e.into_inner());

        let entries = self
            .list_git_worktrees(&probe.toplevel)
            .map_err(internal_error)?;
        let entry = entries
            .iter()
            .find(|e| paths_equal(&e.path, worktree_path, self.case_insensitive))
            .ok_or_else(|| not_found("worktree not found"))?;

        let config = self.read_config(&probe.common_dir);
        let existing = find_record_for_path(&config, &entry.path, self.case_insensitive);
        if let Some(rec) = existing
            && rec.chat.is_some()
        {
            return Err(conflict("worktree already has a recorded chat"));
        }

        let name = existing
            .map(|rec| rec.name.clone())
            .unwrap_or_else(|| fallback_worktree_name(entry));
        let cfg_file = Self::config_path(&probe.common_dir);
        let section = format!("koruWorktree.{name}");

        if existing.is_none() {
            self.write_config_key(&cfg_file, &format!("{section}.path"), &entry.path)?;
        }
        self.write_config_key(&cfg_file, &format!("{section}.profile"), profile)?;
        self.write_config_key(&cfg_file, &format!("{section}.agent"), agent)?;
        self.write_config_key(&cfg_file, &format!("{section}.model"), model)?;
        self.write_config_key(&cfg_file, &format!("{section}.mode"), mode)?;
        // Written LAST (§6).
        self.write_config_key(&cfg_file, &format!("{section}.chat"), chat)?;
        let _ = self.write_config_key(&cfg_file, "koru.agent", agent);
        Ok(())
    }

    /// `CheckRemoval` (C8, §7, §8) — read-only inspection.
    pub fn check_removal(
        &self,
        project_root: &str,
        worktree_path: &str,
        sessions: &dyn SessionControl,
    ) -> Result<RemovalCheck, SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let (check, _entry, _has_submodules) =
            self.inspect_removal(&probe, worktree_path, sessions)?;
        Ok(check)
    }

    /// `RemoveWorktree` (C8, C16, §7, §8)
    #[allow(clippy::too_many_arguments)]
    pub fn remove_worktree(
        &self,
        project_root: &str,
        worktree_path: &str,
        anyway: bool,
        delete_branch: bool,
        now_ms: i64,
        sessions: &dyn SessionControl,
    ) -> Result<RemoveWorktreeOutcome, SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;

        // Verify the worktree is listed, not main, and not locked before stopping sessions.
        let initial_entries = self
            .list_git_worktrees(&probe.toplevel)
            .map_err(internal_error)?;
        let (initial_idx, initial_entry) = initial_entries
            .iter()
            .enumerate()
            .find(|(_, e)| paths_equal(&e.path, worktree_path, self.case_insensitive))
            .ok_or_else(|| not_found("worktree not found"))?;
        if initial_idx == 0 {
            return Err(invalid_request("the main worktree cannot be removed"));
        }
        if initial_entry.locked {
            return Err(invalid_request("a locked worktree cannot be removed"));
        }

        // Step 3: Stop every Koru-owned session inside the folder (§7).
        if let Err(stuck) =
            sessions.stop_sessions_in_worktree(&initial_entry.path, STOP_SESSIONS_TIMEOUT)
        {
            let names: Vec<String> = stuck.iter().map(|s| s.display_name.clone()).collect();
            let message = if names.is_empty() {
                "A session inside the worktree did not stop within 10 seconds".to_owned()
            } else {
                format!(
                    "Could not stop session(s) before removal: {}",
                    names.join(", ")
                )
            };
            tracing::warn!(target: "koru_code", "removal stopped because a session did not exit");
            return Ok(RemoveWorktreeOutcome::Failed {
                message,
                files_remain: false,
            });
        }

        // Serialize removal + config writes per repository (§5).
        let repo_lock = self
            .queues
            .lock_for(&probe.common_dir, self.case_insensitive);
        let _guard = repo_lock.lock().unwrap_or_else(|e| e.into_inner());

        // Step 4: Check again now that Koru's own writers are stopped (§7).
        let (check, entry, has_submodules) =
            self.inspect_removal(&probe, &initial_entry.path, sessions)?;

        if !check.unpublished.is_empty() || (!anyway && !check.uncommitted.is_empty()) {
            tracing::info!(
                target: "koru_code",
                unpublished = check.unpublished.len(),
                uncommitted = check.uncommitted.len(),
                "worktree removal refused at re-check"
            );
            return Ok(RemoveWorktreeOutcome::Refused { check });
        }

        // Step 5: `git worktree remove` with the exact path Git listed (Rule 1).
        let rm_cmd = cmd_worktree_remove(&probe.toplevel, &entry.path, anyway, has_submodules)
            .map_err(|m| invalid_request(&m))?;
        let rm_out = match self.git.run(&rm_cmd) {
            Ok(out) => out,
            Err(err) => {
                return Ok(self.classify_remove_failure(
                    &probe,
                    &entry.path,
                    err.to_string(),
                    now_ms,
                ));
            }
        };

        if !rm_out.success() {
            let message = non_empty_err(&rm_out.stderr_text(), "git worktree remove failed");
            return Ok(self.classify_remove_failure(&probe, &entry.path, message, now_ms));
        }

        // Step 6: Record `removed` time in Git config so the name is never reused (C16).
        self.mark_removed(&probe.common_dir, &entry.path, now_ms);

        let mut branch_deleted = false;
        if delete_branch
            && check.branch_deletable
            && let Some(branch) = check.branch_name.as_deref()
            && let Ok(del_cmd) = cmd_delete_branch(&probe.toplevel, branch)
            && let Ok(del_out) = self.git.run(&del_cmd)
            && del_out.success()
        {
            branch_deleted = true;
        }

        tracing::info!(
            target: "koru_code",
            branch_deleted,
            anyway,
            "worktree removed"
        );

        Ok(RemoveWorktreeOutcome::Removed { branch_deleted })
    }

    fn classify_remove_failure(
        &self,
        probe: &koru_git::RepoProbe,
        exact_path: &str,
        message: String,
        now_ms: i64,
    ) -> RemoveWorktreeOutcome {
        let still_listed = self
            .list_git_worktrees(&probe.toplevel)
            .map(|list| {
                list.iter()
                    .any(|e| paths_equal(&e.path, exact_path, self.case_insensitive))
            })
            .unwrap_or(true);

        if still_listed {
            RemoveWorktreeOutcome::Failed {
                message,
                files_remain: false,
            }
        } else {
            // Git removed the worktree registration, possibly leaving files behind.
            self.mark_removed(&probe.common_dir, exact_path, now_ms);
            let files_remain = self.fs.path_exists(Path::new(exact_path));
            RemoveWorktreeOutcome::Failed {
                message,
                files_remain,
            }
        }
    }

    fn mark_removed(&self, common_dir: &str, exact_path: &str, now_ms: i64) {
        let config = self.read_config(common_dir);
        if let Some(rec) = find_record_for_path(&config, exact_path, self.case_insensitive) {
            let cfg_file = Self::config_path(common_dir);
            let _ = self.write_config_key(
                &cfg_file,
                &format!("koruWorktree.{}.removed", rec.name),
                &now_ms.to_string(),
            );
        }
    }

    fn inspect_removal(
        &self,
        probe: &koru_git::RepoProbe,
        worktree_path: &str,
        sessions: &dyn SessionControl,
    ) -> Result<(RemovalCheck, GitWorktreeEntry, bool), SessionFailure> {
        let entries = self
            .list_git_worktrees(&probe.toplevel)
            .map_err(internal_error)?;
        let (idx, entry) = entries
            .iter()
            .enumerate()
            .find(|(_, e)| paths_equal(&e.path, worktree_path, self.case_insensitive))
            .ok_or_else(|| not_found("worktree not found"))?;
        if idx == 0 {
            return Err(invalid_request("the main worktree cannot be removed"));
        }
        if entry.locked {
            return Err(invalid_request("a locked worktree cannot be removed"));
        }

        let missing = entry.prunable || !self.fs.path_exists(Path::new(&entry.path));
        let stops = sessions.sessions_in_worktree(&entry.path);
        let mut uncommitted = Vec::new();
        let mut ignored = Vec::new();
        let mut ignored_total = 0u32;
        let mut unpublished = Vec::new();

        // 1. Working tree status (uncommitted, untracked, ignored, dirty submodules).
        if !missing {
            match self.git.run(&cmd_status_porcelain(&entry.path, true)) {
                Ok(out) if out.success() => {
                    let report = parse_status_v2(&out.stdout);
                    uncommitted.extend(report.changed);
                    uncommitted.extend(report.untracked);
                    ignored_total = report.ignored.len() as u32;
                    ignored.extend(report.ignored.into_iter().take(MAX_IGNORED_NAMES));
                }
                Ok(out) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: non_empty_err(&out.stderr_text(), "git status failed"),
                    });
                }
                Err(err) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: err.to_string(),
                    });
                }
            }
        }

        // 2. Detached HEAD check (C8).
        if !missing && matches!(entry.head, GitWorktreeHead::Detached { .. }) {
            match self.git.run(&cmd_detached_unpublished(&entry.path)) {
                Ok(out) if out.success() => {
                    if !out.stdout_text().is_empty() {
                        unpublished.push(UnpublishedCommit::DetachedHead);
                    }
                }
                Ok(out) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: non_empty_err(
                            &out.stderr_text(),
                            "could not inspect detached HEAD",
                        ),
                    });
                }
                Err(err) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: err.to_string(),
                    });
                }
            }
        }

        // 3. Submodule repositories (C8, §7): two sets joined and deduplicated.
        //    (a) Every repository under `<private_git_dir>/modules` at any depth.
        //    (b) Every registered submodule (index mode 160000) checked out at any depth.
        let mut submodule_git_dirs: BTreeMap<String, (String, String)> = BTreeMap::new(); // norm -> (git_dir, display_path)
        let private_dir = self.private_git_dir_for(&entry.path, &probe.common_dir, missing);
        if let Some(ref pdir) = private_dir {
            let modules_path = Path::new(pdir).join("modules");
            match self.fs.find_git_dirs_under_modules(&modules_path) {
                Ok(dirs) => {
                    for dir in dirs {
                        let display =
                            submodule_display_from_modules(&modules_path, Path::new(&dir));
                        let norm = normalize_path_for_compare(&dir, self.case_insensitive);
                        submodule_git_dirs.entry(norm).or_insert((dir, display));
                    }
                }
                Err(detail) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed { detail });
                }
            }
        }

        if !missing {
            self.collect_checked_out_submodules(
                &entry.path,
                "",
                &mut submodule_git_dirs,
                &mut unpublished,
            );
        }

        let has_submodules = !submodule_git_dirs.is_empty();

        // Check every submodule repo locally (HEAD + all local refs including tags & stash, never network).
        for (git_dir, display_path) in submodule_git_dirs.values() {
            let has_head = match self.git.run(&cmd_rev_parse_head_in_git_dir(git_dir)) {
                Ok(out) => out.success(),
                Err(err) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: format!("could not inspect submodule {display_path}: {err}"),
                    });
                    continue;
                }
            };
            match self.git.run(&cmd_submodule_unpublished(git_dir, has_head)) {
                Ok(out) if out.success() => {
                    if !out.stdout_text().is_empty() {
                        unpublished.push(UnpublishedCommit::Submodule {
                            path: display_path.clone(),
                        });
                    }
                }
                Ok(out) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: format!(
                            "could not inspect submodule {display_path}: {}",
                            non_empty_err(&out.stderr_text(), "rev-list failed")
                        ),
                    });
                }
                Err(err) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: format!("could not inspect submodule {display_path}: {err}"),
                    });
                }
            }
        }

        // 4. Branch deletability (C8).
        let (branch_name, branch_deletable) = match &entry.head {
            GitWorktreeHead::Branch { name } => {
                let deletable = cmd_branch_unpublished(&probe.toplevel, name)
                    .ok()
                    .and_then(|cmd| self.git.run(&cmd).ok())
                    .is_some_and(|out| out.success() && out.stdout_text().is_empty());
                (Some(name.clone()), deletable)
            }
            GitWorktreeHead::Detached { .. } | GitWorktreeHead::Unborn => (None, false),
        };

        let check = RemovalCheck {
            stops,
            uncommitted,
            ignored,
            ignored_total,
            unpublished,
            branch_deletable,
            branch_name,
        };

        Ok((check, entry.clone(), has_submodules))
    }

    fn collect_checked_out_submodules(
        &self,
        root_dir: &str,
        rel_prefix: &str,
        found: &mut BTreeMap<String, (String, String)>,
        unpublished: &mut Vec<UnpublishedCommit>,
    ) {
        let out = match self.git.run(&cmd_ls_files_stage(root_dir)) {
            Ok(out) if out.success() => out,
            Ok(out) => {
                unpublished.push(UnpublishedCommit::InspectionFailed {
                    detail: non_empty_err(&out.stderr_text(), "git ls-files --stage failed"),
                });
                return;
            }
            Err(err) => {
                unpublished.push(UnpublishedCommit::InspectionFailed {
                    detail: err.to_string(),
                });
                return;
            }
        };

        let mut seen_paths = BTreeSet::new();
        for sub_rel in parse_submodule_entries(&out.stdout) {
            if !seen_paths.insert(sub_rel.clone()) {
                continue;
            }
            let sub_abs = join_path_str(root_dir, &sub_rel);
            let display = if rel_prefix.is_empty() {
                sub_rel.clone()
            } else {
                format!("{rel_prefix}/{sub_rel}")
            };
            if !self.fs.has_dot_git(Path::new(&sub_abs)) {
                // Uninitialized submodule checkout; if it was ever initialized and
                // deinitialized, `<private_git_dir>/modules` already caught it.
                continue;
            }
            match self.git.run(&cmd_absolute_git_dir(&sub_abs)) {
                Ok(gd_out) if gd_out.success() => {
                    let git_dir = gd_out.stdout_text();
                    if git_dir.is_empty() {
                        unpublished.push(UnpublishedCommit::InspectionFailed {
                            detail: format!(
                                "could not locate Git directory for submodule {display}"
                            ),
                        });
                        continue;
                    }
                    let norm = normalize_path_for_compare(&git_dir, self.case_insensitive);
                    found.entry(norm).or_insert((git_dir, display.clone()));
                    // Recurse into nested submodules.
                    self.collect_checked_out_submodules(&sub_abs, &display, found, unpublished);
                }
                Ok(gd_out) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: format!(
                            "could not locate Git directory for submodule {display}: {}",
                            non_empty_err(&gd_out.stderr_text(), "rev-parse failed")
                        ),
                    });
                }
                Err(err) => {
                    unpublished.push(UnpublishedCommit::InspectionFailed {
                        detail: format!(
                            "could not locate Git directory for submodule {display}: {err}"
                        ),
                    });
                }
            }
        }
    }

    /// `ProjectGitSettings` (§8)
    pub fn project_git_settings(
        &self,
        project_root: &str,
    ) -> Result<ProjectGitSettings, SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let config = self.read_config(&probe.common_dir);
        Ok(project_settings_from_config(config.project))
    }

    /// `SetProjectGitSettings` (§8)
    pub fn set_project_git_settings(
        &self,
        project_root: &str,
        settings: &ProjectGitSettings,
    ) -> Result<(), SessionFailure> {
        let probe = self.probe_repo_or_fail(project_root)?;
        let repo_lock = self
            .queues
            .lock_for(&probe.common_dir, self.case_insensitive);
        let _guard = repo_lock.lock().unwrap_or_else(|e| e.into_inner());

        let cfg_file = Self::config_path(&probe.common_dir);
        self.set_or_unset(
            &cfg_file,
            "koru.worktreeFolder",
            settings.worktree_folder.as_deref(),
        )?;
        self.set_or_unset(&cfg_file, "koru.setup", settings.setup.as_deref())?;
        self.set_or_unset(&cfg_file, "koru.agent", settings.agent.as_deref())?;
        self.set_or_unset(
            &cfg_file,
            "koru.branchPrefix",
            settings.branch_prefix.as_deref(),
        )?;
        Ok(())
    }

    fn set_or_unset(
        &self,
        cfg_file: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), SessionFailure> {
        match value.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => self.write_config_key(cfg_file, key, v),
            None => {
                let cmd = cmd_config_unset(cfg_file, key).map_err(|m| invalid_request(&m))?;
                // `git config --unset-all` exits 5 when the key does not exist; ignore that.
                let _ = self.git.run(&cmd);
                Ok(())
            }
        }
    }

    fn probe_repo_or_fail(
        &self,
        project_root: &str,
    ) -> Result<koru_git::RepoProbe, SessionFailure> {
        match self.probe_repo(project_root) {
            Ok(probe) => Ok(probe),
            Err(ProbeFailure::NotARepository) => {
                Err(invalid_request("project is not a Git repository"))
            }
            Err(ProbeFailure::GitUnavailable { found_version }) => Err(SessionFailure {
                code: ErrorCode::InvalidRequest,
                message: match found_version {
                    Some(v) => format!("Projects need Git 2.36 or later (found {v})"),
                    None => "Projects need Git 2.36 or later".to_owned(),
                },
            }),
            Err(ProbeFailure::Error(message)) => Err(internal_error(message)),
        }
    }
}

/// Helper for matching sessions inside a worktree path (used by `SessionControl` impl).
pub fn filter_sessions_in_worktree(
    sessions: Vec<SessionSummary>,
    worktree_path: &str,
    case_insensitive: bool,
) -> Vec<SessionSummary> {
    sessions
        .into_iter()
        .filter(|s| {
            matches!(s.process, koru_session_protocol::ProcessState::Running)
                && s.working_directory
                    .as_deref()
                    .is_some_and(|cwd| path_is_inside(cwd, worktree_path, case_insensitive))
        })
        .collect()
}

enum ProbeFailure {
    NotARepository,
    GitUnavailable { found_version: Option<String> },
    Error(String),
}

fn find_record_for_path<'a>(
    config: &'a KoruGitConfig,
    path: &str,
    case_insensitive: bool,
) -> Option<&'a WorktreeGitRecord> {
    config.worktrees.values().find(|rec| {
        rec.removed_ms.is_none()
            && rec
                .path
                .as_deref()
                .is_some_and(|p| paths_equal(p, path, case_insensitive))
    })
}

fn fallback_worktree_name(entry: &GitWorktreeEntry) -> String {
    match &entry.head {
        GitWorktreeHead::Branch { name } if !name.is_empty() => name.clone(),
        _ => Path::new(&entry.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| entry.path.clone()),
    }
}

fn resolve_worktree_parent(toplevel: &str, folder_cfg: &str) -> String {
    let path = Path::new(folder_cfg);
    if path.is_absolute() {
        folder_cfg.to_owned()
    } else {
        join_path_str(toplevel, folder_cfg)
    }
}

fn join_path_str(base: &str, child: &str) -> String {
    let sep = if base.contains('\\') && !base.contains('/') {
        '\\'
    } else {
        '/'
    };
    let trimmed = base.trim_end_matches(['/', '\\']);
    let child_trimmed = child.trim_start_matches(['/', '\\']);
    format!("{trimmed}{sep}{child_trimmed}")
}

fn submodule_display_from_modules(modules_root: &Path, git_dir: &Path) -> String {
    git_dir
        .strip_prefix(modules_root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| git_dir.to_string_lossy().into_owned())
}

fn project_settings_from_config(cfg: ProjectGitConfig) -> ProjectGitSettings {
    ProjectGitSettings {
        worktree_folder: cfg.worktree_folder,
        setup: cfg.setup,
        agent: cfg.agent,
        branch_prefix: cfg.branch_prefix,
    }
}

fn invalid_request(message: &str) -> SessionFailure {
    SessionFailure {
        code: ErrorCode::InvalidRequest,
        message: message.to_owned(),
    }
}

fn conflict(message: &str) -> SessionFailure {
    SessionFailure {
        code: ErrorCode::IdempotencyConflict,
        message: message.to_owned(),
    }
}

fn not_found(message: &str) -> SessionFailure {
    SessionFailure {
        code: ErrorCode::ProjectNotFound,
        message: message.to_owned(),
    }
}

fn internal_error(message: String) -> SessionFailure {
    SessionFailure {
        code: ErrorCode::Internal,
        message,
    }
}

fn non_empty_err(stderr: &str, fallback: &str) -> String {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}
