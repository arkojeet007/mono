// SPDX-License-Identifier: MPL-2.0

//! Unit tests for `koru-session-host::code` against a fake `GitRunner`,
//! in-memory `CodeFs` and fake `SessionControl` (zero disk, zero processes).
//! Covers every host scenario listed in TECHNICAL.final §13.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use koru_git::{GitError, GitInvocation, GitOutput, GitRunner, normalize_path_for_compare};
use koru_session_protocol::{
    AttentionState, BuiltInProfileKey, CapabilitySet, ControllerState, HandoverState, ProcessState,
    ProjectId, RemoveWorktreeOutcome, SessionId, SessionMode, SessionOrigin, SessionProfileKey,
    SessionSummary, UnpublishedCommit, WorktreeListOutcome, WorktreeStartSpec, WorktreeTaskState,
};

use super::{CodeFs, CodeService, KORU_TASK_FILE, SessionControl, setup_command_argv_for};

#[derive(Default)]
struct MemoryFs {
    files: Mutex<BTreeMap<String, Result<Vec<u8>, String>>>,
    dirs: Mutex<BTreeSet<String>>,
    modules: Mutex<BTreeMap<String, Vec<String>>>,
    dot_git: Mutex<BTreeSet<String>>,
    fail_writes_matching: Mutex<Option<String>>,
}

impl MemoryFs {
    fn key(path: &Path) -> String {
        normalize_path_for_compare(&path.to_string_lossy(), true)
    }

    fn add_dir(&self, path: &str) {
        self.dirs
            .lock()
            .unwrap()
            .insert(normalize_path_for_compare(path, true));
    }

    fn remove_dir(&self, path: &str) {
        self.dirs
            .lock()
            .unwrap()
            .remove(&normalize_path_for_compare(path, true));
    }

    fn set_unreadable(&self, path: &str) {
        self.files.lock().unwrap().insert(
            normalize_path_for_compare(path, true),
            Err("permission denied".to_owned()),
        );
    }

    fn set_modules(&self, modules_dir: &str, git_dirs: Vec<String>) {
        self.modules
            .lock()
            .unwrap()
            .insert(normalize_path_for_compare(modules_dir, true), git_dirs);
    }

    fn mark_dot_git(&self, dir: &str) {
        self.dot_git
            .lock()
            .unwrap()
            .insert(normalize_path_for_compare(dir, true));
    }

    fn fail_writes_containing(&self, needle: Option<&str>) {
        *self.fail_writes_matching.lock().unwrap() = needle.map(str::to_owned);
    }
}

impl CodeFs for Arc<MemoryFs> {
    fn write_atomic(&self, path: &Path, content: &[u8]) -> Result<(), String> {
        let key = MemoryFs::key(path);
        if let Some(ref needle) = *self.fail_writes_matching.lock().unwrap()
            && key.contains(&needle.to_ascii_lowercase())
        {
            return Err("simulated write failure".to_owned());
        }
        self.files.lock().unwrap().insert(key, Ok(content.to_vec()));
        Ok(())
    }

    fn read_utf8(&self, path: &Path) -> Result<Option<String>, String> {
        let key = MemoryFs::key(path);
        match self.files.lock().unwrap().get(&key) {
            None => Ok(None),
            Some(Ok(bytes)) => String::from_utf8(bytes.clone())
                .map(Some)
                .map_err(|e| e.to_string()),
            Some(Err(err)) => Err(err.clone()),
        }
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        self.files.lock().unwrap().remove(&MemoryFs::key(path));
        Ok(())
    }

    fn path_exists(&self, path: &Path) -> bool {
        let key = MemoryFs::key(path);
        self.dirs.lock().unwrap().contains(&key) || self.files.lock().unwrap().contains_key(&key)
    }

    fn ensure_line_in_file(&self, path: &Path, line: &str) -> Result<(), String> {
        let existing = self.read_utf8(path)?.unwrap_or_default();
        if existing.lines().any(|l| l.trim() == line) {
            return Ok(());
        }
        let updated = format!("{existing}{line}\n");
        self.write_atomic(path, updated.as_bytes())
    }

    fn find_git_dirs_under_modules(&self, modules_dir: &Path) -> Result<Vec<String>, String> {
        Ok(self
            .modules
            .lock()
            .unwrap()
            .get(&MemoryFs::key(modules_dir))
            .cloned()
            .unwrap_or_default())
    }

    fn has_dot_git(&self, dir: &Path) -> bool {
        self.dot_git.lock().unwrap().contains(&MemoryFs::key(dir))
    }

    fn count_files(&self, dir: &Path, limit: u32) -> u32 {
        let prefix = format!("{}/", MemoryFs::key(dir).trim_end_matches('/'));
        let files = self.files.lock().unwrap();
        let found = files
            .keys()
            .filter(|key| {
                key.replace('\\', "/")
                    .starts_with(&prefix.replace('\\', "/"))
            })
            .count();
        u32::try_from(found).unwrap_or(u32::MAX).min(limit)
    }
}

struct FakeSessions {
    running: Mutex<Vec<SessionSummary>>,
    refuse_stop: Mutex<bool>,
    setup_started: Mutex<Vec<(String, Vec<String>)>>,
}

impl Default for FakeSessions {
    fn default() -> Self {
        Self {
            running: Mutex::new(Vec::new()),
            refuse_stop: Mutex::new(false),
            setup_started: Mutex::new(Vec::new()),
        }
    }
}

impl FakeSessions {
    fn sample_session(name: &str, cwd: &str) -> SessionSummary {
        use std::str::FromStr as _;
        SessionSummary {
            id: SessionId::mint(),
            parent_session_id: None,
            project_id: None,
            profile: SessionProfileKey::BuiltIn(BuiltInProfileKey::from_str("shell").unwrap()),
            display_name: name.to_owned(),
            working_directory: Some(cwd.to_owned()),
            mode: SessionMode::RawPty,
            process: ProcessState::Running,
            controller: ControllerState::Detached,
            managed: None,
            active_turn_id: None,
            attention: AttentionState::default(),
            pending_attachment_count: 0,
            handover: HandoverState::Idle,
            model: None,
            origin: SessionOrigin::Manual,
            raw_working: false,
            capabilities: CapabilitySet::default(),
            created_at_ms: 1,
        }
    }
}

impl SessionControl for FakeSessions {
    fn sessions_in_worktree(&self, worktree_path: &str) -> Vec<SessionSummary> {
        super::filter_sessions_in_worktree(
            self.running.lock().unwrap().clone(),
            worktree_path,
            true,
        )
    }

    fn stop_sessions_in_worktree(
        &self,
        worktree_path: &str,
        _timeout: Duration,
    ) -> Result<(), Vec<SessionSummary>> {
        let targets = self.sessions_in_worktree(worktree_path);
        if targets.is_empty() {
            return Ok(());
        }
        if *self.refuse_stop.lock().unwrap() {
            return Err(targets);
        }
        self.running.lock().unwrap().retain(|s| {
            !s.working_directory
                .as_deref()
                .is_some_and(|cwd| koru_git::path_is_inside(cwd, worktree_path, true))
        });
        Ok(())
    }

    fn start_setup_terminal(
        &self,
        _project_id: ProjectId,
        worktree_path: &str,
        argv: Vec<String>,
    ) -> Result<SessionSummary, String> {
        self.setup_started
            .lock()
            .unwrap()
            .push((worktree_path.to_owned(), argv));
        Ok(Self::sample_session("Setup", worktree_path))
    }
}

/// Scriptable fake `GitRunner` keeping in-memory config, refs, worktrees, and call log.
#[derive(Clone)]
struct FakeGit {
    state: Arc<Mutex<FakeGitState>>,
}

struct FakeGitState {
    version: Result<String, GitError>,
    toplevel: String,
    common_dir: String,
    worktrees: Vec<FakeWt>,
    refs: BTreeMap<String, String>,
    remote_refs_after_fetch: BTreeMap<String, String>,
    fetch_fails: bool,
    config: BTreeMap<String, String>,
    fail_config_key: Option<String>,
    status_by_cwd: BTreeMap<String, Vec<u8>>,
    status_second_call: Option<Vec<u8>>,
    status_calls: usize,
    ls_files_by_cwd: BTreeMap<String, Vec<u8>>,
    git_dir_by_cwd: BTreeMap<String, String>,
    unpublished_by_git_dir: BTreeMap<String, bool>,
    detached_unpublished: BTreeSet<String>,
    branch_unpublished: BTreeSet<String>,
    remove_fails_keep_listed: bool,
    remove_fails_unlisted_leave_files: bool,
    /// How many files `ls-tree` says the base holds.
    tree_files: u32,
    /// `worktree add` makes its branch and then fails, as Git does when the
    /// checkout cannot be written.
    add_fails: bool,
    /// Run in the middle of `worktree add`, handed the new folder.
    during_add: Option<DuringAdd>,
    calls: Vec<Vec<String>>,
    fs: Arc<MemoryFs>,
}

/// What a test runs in the middle of `git worktree add`.
type DuringAdd = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
struct FakeWt {
    path: String,
    branch: Option<String>,
    oid: String,
    locked: bool,
    prunable: bool,
}

impl FakeGit {
    fn new(fs: Arc<MemoryFs>) -> Self {
        fs.add_dir("D:/repo");
        Self {
            state: Arc::new(Mutex::new(FakeGitState {
                version: Ok("git version 2.47.1.windows.1\n".to_owned()),
                toplevel: "D:/repo".to_owned(),
                common_dir: "D:/repo/.git".to_owned(),
                worktrees: vec![FakeWt {
                    path: "D:/repo".to_owned(),
                    branch: Some("main".to_owned()),
                    oid: "1111111111111111111111111111111111111111".to_owned(),
                    locked: false,
                    prunable: false,
                }],
                refs: BTreeMap::from([
                    (
                        "refs/heads/main".to_owned(),
                        "1111111111111111111111111111111111111111".to_owned(),
                    ),
                    (
                        "refs/remotes/origin/main".to_owned(),
                        "1111111111111111111111111111111111111111".to_owned(),
                    ),
                    (
                        "HEAD".to_owned(),
                        "1111111111111111111111111111111111111111".to_owned(),
                    ),
                ]),
                remote_refs_after_fetch: BTreeMap::new(),
                fetch_fails: false,
                config: BTreeMap::new(),
                fail_config_key: None,
                status_by_cwd: BTreeMap::new(),
                status_second_call: None,
                status_calls: 0,
                ls_files_by_cwd: BTreeMap::new(),
                git_dir_by_cwd: BTreeMap::new(),
                unpublished_by_git_dir: BTreeMap::new(),
                detached_unpublished: BTreeSet::new(),
                branch_unpublished: BTreeSet::new(),
                remove_fails_keep_listed: false,
                remove_fails_unlisted_leave_files: false,
                tree_files: 0,
                add_fails: false,
                during_add: None,
                calls: Vec::new(),
                fs,
            })),
        }
    }

    fn ok(stdout: impl Into<Vec<u8>>) -> Result<GitOutput, GitError> {
        Ok(GitOutput {
            status: 0,
            stdout: stdout.into(),
            stderr: Vec::new(),
        })
    }

    fn err(stderr: &str) -> Result<GitOutput, GitError> {
        Ok(GitOutput {
            status: 1,
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        })
    }
}

impl GitRunner for FakeGit {
    fn run(&self, inv: &GitInvocation) -> Result<GitOutput, GitError> {
        let mut st = self.state.lock().unwrap();
        // Strip leading `-c k=v -c k=v`
        let sub: Vec<String> = inv.args.iter().skip(4).cloned().collect();
        st.calls.push(sub.clone());

        if sub.first().map(String::as_str) == Some("--version") {
            return match &st.version {
                Ok(s) => Self::ok(s.as_bytes().to_vec()),
                Err(e) => Err(e.clone()),
            };
        }

        if sub.first().map(String::as_str) == Some("--git-dir") {
            // `git --git-dir <dir> rev-parse|rev-list ...`
            let git_dir = sub[1].clone();
            if sub.get(2).map(String::as_str) == Some("rev-parse") {
                return Self::ok(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n".to_vec());
            }
            if sub.get(2).map(String::as_str) == Some("rev-list") {
                let norm = normalize_path_for_compare(&git_dir, true);
                let has_unpub = st
                    .unpublished_by_git_dir
                    .get(&norm)
                    .copied()
                    .unwrap_or(false);
                return if has_unpub {
                    Self::ok(b"deadbeefdeadbeefdeadbeefdeadbeefdeadbeef\n".to_vec())
                } else {
                    Self::ok(Vec::new())
                };
            }
        }

        match sub.first().map(String::as_str) {
            Some("rev-parse") => {
                if sub.iter().any(|a| a == "--show-toplevel") {
                    let out = format!("{}\n{}\n", st.toplevel, st.common_dir);
                    return Self::ok(out.into_bytes());
                }
                if sub.iter().any(|a| a == "--absolute-git-dir") {
                    let cwd = inv.cwd.as_deref().unwrap_or("");
                    let norm = normalize_path_for_compare(cwd, true);
                    if let Some(gd) = st.git_dir_by_cwd.get(&norm) {
                        return Self::ok(format!("{gd}\n").into_bytes());
                    }
                    let leaf = Path::new(cwd)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "wt".to_owned());
                    return Self::ok(format!("{}/worktrees/{leaf}\n", st.common_dir).into_bytes());
                }
                if sub.iter().any(|a| a == "--verify") {
                    let rev = sub.last().unwrap().clone();
                    if rev == "HEAD"
                        && let Some(cwd) = inv.cwd.as_deref()
                        && let Some(wt) = st
                            .worktrees
                            .iter()
                            .find(|w| koru_git::paths_equal(&w.path, cwd, true))
                    {
                        return Self::ok(format!("{}\n", wt.oid).into_bytes());
                    }
                    if let Some(oid) = st.refs.get(&rev) {
                        return Self::ok(format!("{oid}\n").into_bytes());
                    }
                    return Self::err("fatal: Needed a single revision");
                }
                Self::err("unexpected rev-parse")
            }
            Some("check-ref-format") => Self::ok(Vec::new()),
            Some("for-each-ref") => {
                if sub.iter().any(|a| a == "refs/remotes/*/HEAD") {
                    return Self::ok(
                        b"refs/remotes/origin/HEAD\0refs/remotes/origin/main\n".to_vec(),
                    );
                }
                Self::ok(b"refs/heads/main\0main\nrefs/remotes/origin/main\0origin/main\n".to_vec())
            }
            Some("config") => {
                if sub.iter().any(|a| a == "--get-regexp") {
                    let mut buf = Vec::new();
                    for (k, v) in &st.config {
                        buf.extend_from_slice(k.to_ascii_lowercase().as_bytes());
                        buf.push(b'\n');
                        buf.extend_from_slice(v.as_bytes());
                        buf.push(0);
                    }
                    return Self::ok(buf);
                }
                if sub.iter().any(|a| a == "--unset-all") {
                    let key = sub.last().unwrap().to_ascii_lowercase();
                    st.config.remove(&key);
                    return Self::ok(Vec::new());
                }
                // `-- <key> <value>`
                let len = sub.len();
                let key = sub[len - 2].clone();
                let val = sub[len - 1].clone();
                if let Some(ref fail_key) = st.fail_config_key
                    && key
                        .to_ascii_lowercase()
                        .contains(&fail_key.to_ascii_lowercase())
                {
                    return Self::err("error: could not lock config file");
                }
                // Preserve subsection case like real Git (`koruworktree.<name>.<field>`)
                let stored = normalize_git_config_key(&key);
                st.config.insert(stored, val);
                Self::ok(Vec::new())
            }
            Some("fetch") => {
                if st.fetch_fails {
                    return Self::err("fatal: unable to access remote");
                }
                // Apply explicit refspec updates
                let refspec = sub.last().unwrap().clone();
                if let Some((_src, dst)) = refspec.split_once(':')
                    && let Some(new_oid) = st.remote_refs_after_fetch.get(dst).cloned()
                {
                    st.refs.insert(dst.to_owned(), new_oid);
                }
                Self::ok(Vec::new())
            }
            Some("worktree") => match sub.get(1).map(String::as_str) {
                Some("list") => {
                    let mut out = Vec::new();
                    for wt in &st.worktrees {
                        out.extend_from_slice(format!("worktree {}\0", wt.path).as_bytes());
                        out.extend_from_slice(format!("HEAD {}\0", wt.oid).as_bytes());
                        if let Some(br) = &wt.branch {
                            out.extend_from_slice(format!("branch refs/heads/{br}\0").as_bytes());
                        } else {
                            out.extend_from_slice(b"detached\0");
                        }
                        if wt.locked {
                            out.extend_from_slice(b"locked\0");
                        }
                        if wt.prunable {
                            out.extend_from_slice(b"prunable\0");
                        }
                        out.push(0);
                    }
                    Self::ok(out)
                }
                Some("add") => {
                    // worktree add --no-track -b <branch> -- <path> <base>
                    let b_idx = sub.iter().position(|a| a == "-b").unwrap();
                    let branch = sub[b_idx + 1].clone();
                    let dash_idx = sub.iter().position(|a| a == "--").unwrap();
                    let wt_path = sub[dash_idx + 1].clone();
                    let base_ref = sub[dash_idx + 2].clone();
                    let oid =
                        st.refs.get(&base_ref).cloned().unwrap_or_else(|| {
                            "1111111111111111111111111111111111111111".to_owned()
                        });
                    st.refs.insert(format!("refs/heads/{branch}"), oid.clone());
                    if let Some(during) = st.during_add.clone() {
                        during(&wt_path);
                    }
                    if st.add_fails {
                        return Self::err("error: unable to create file: Filename too long");
                    }
                    st.fs.add_dir(&wt_path);
                    st.worktrees.push(FakeWt {
                        path: wt_path,
                        branch: Some(branch),
                        oid,
                        locked: false,
                        prunable: false,
                    });
                    Self::ok(Vec::new())
                }
                Some("remove") => {
                    let wt_path = sub.last().unwrap().clone();
                    if st.remove_fails_keep_listed {
                        return Self::err("fatal: failed to delete: Permission denied");
                    }
                    if st.remove_fails_unlisted_leave_files {
                        st.worktrees
                            .retain(|w| !koru_git::paths_equal(&w.path, &wt_path, true));
                        return Self::err("warning: failed to remove directory (file in use)");
                    }
                    st.worktrees
                        .retain(|w| !koru_git::paths_equal(&w.path, &wt_path, true));
                    st.fs.remove_dir(&wt_path);
                    Self::ok(Vec::new())
                }
                _ => Self::err("unexpected worktree subcommand"),
            },
            Some("status") => {
                st.status_calls += 1;
                if st.status_calls >= 2
                    && let Some(second) = st.status_second_call.clone()
                {
                    return Self::ok(second);
                }
                let cwd = inv.cwd.as_deref().unwrap_or("");
                let norm = normalize_path_for_compare(cwd, true);
                let data = st.status_by_cwd.get(&norm).cloned().unwrap_or_default();
                Self::ok(data)
            }
            Some("ls-files") => {
                let cwd = inv.cwd.as_deref().unwrap_or("");
                let norm = normalize_path_for_compare(cwd, true);
                let data = st.ls_files_by_cwd.get(&norm).cloned().unwrap_or_default();
                Self::ok(data)
            }
            Some("rev-list") => {
                let cwd = inv.cwd.as_deref().unwrap_or("");
                if sub.iter().any(|a| a == "--branches")
                    && sub.iter().any(|a| a.starts_with("--exclude=refs/heads/"))
                {
                    // branch_unpublished
                    let full_ref = sub.iter().find(|a| a.starts_with("refs/heads/")).unwrap();
                    let br = full_ref.strip_prefix("refs/heads/").unwrap();
                    if st.branch_unpublished.contains(br) {
                        return Self::ok(b"9999999999999999999999999999999999999999\n".to_vec());
                    }
                    return Self::ok(Vec::new());
                }
                if sub.iter().any(|a| a == "--branches") {
                    // detached_unpublished
                    let norm = normalize_path_for_compare(cwd, true);
                    if st.detached_unpublished.contains(&norm) {
                        return Self::ok(b"8888888888888888888888888888888888888888\n".to_vec());
                    }
                    return Self::ok(Vec::new());
                }
                Self::ok(b"0\n".to_vec())
            }
            Some("ls-tree") => Self::ok("blob\n".repeat(st.tree_files as usize).into_bytes()),
            Some("branch") => {
                let branch = sub.last().unwrap().clone();
                st.refs.remove(&format!("refs/heads/{branch}"));
                Self::ok(Vec::new())
            }
            _ => Self::ok(Vec::new()),
        }
    }
}

fn normalize_git_config_key(key: &str) -> String {
    if let Some(first) = key.find('.') {
        let section = key[..first].to_ascii_lowercase();
        let rest = &key[first + 1..];
        if let Some(last) = rest.rfind('.') {
            let sub = &rest[..last];
            let var = rest[last + 1..].to_ascii_lowercase();
            format!("{section}.{sub}.{var}")
        } else {
            format!("{section}.{}", rest.to_ascii_lowercase())
        }
    } else {
        key.to_ascii_lowercase()
    }
}

fn sample_start(chat: &str, task: &str) -> WorktreeStartSpec {
    WorktreeStartSpec {
        chat: chat.to_owned(),
        profile: "profile-a".to_owned(),
        agent: "claude".to_owned(),
        model: "claude-sonnet".to_owned(),
        mode: "agent".to_owned(),
        task: task.to_owned(),
    }
}

#[test]
fn git_missing_or_old_returns_git_unavailable() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    git.state.lock().unwrap().version = Ok("git version 2.35.1\n".to_owned());
    let svc = CodeService::with_case_sensitivity(git, fs, true);
    let out = svc.list_worktrees("D:/repo").unwrap();
    assert_eq!(
        out,
        WorktreeListOutcome::GitUnavailable {
            found_version: Some("2.35.1".to_owned())
        }
    );
}

#[test]
fn create_replay_requires_complete_record_matching_chat_and_task() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();
    let project = ProjectId::mint();

    // 1. Task-file write fails -> returns error, and repeating still fails (never false success).
    fs.fail_writes_containing(Some(KORU_TASK_FILE));
    let spec = sample_start("chat-1", "Fix the rail");
    assert!(
        svc.create_worktree(
            project,
            "D:/repo",
            "fix-rail",
            "origin/main",
            Some(&spec),
            100,
            &sessions
        )
        .is_err()
    );
    fs.fail_writes_containing(None);
    assert!(
        svc.create_worktree(
            project,
            "D:/repo",
            "fix-rail",
            "origin/main",
            Some(&spec),
            101,
            &sessions
        )
        .is_err()
    );

    // 2. Config write fails before `chat` is written -> returns error; repeat still fails.
    git.state.lock().unwrap().fail_config_key = Some("chat".to_owned());
    assert!(
        svc.create_worktree(
            project,
            "D:/repo",
            "fix-two",
            "origin/main",
            Some(&spec),
            102,
            &sessions
        )
        .is_err()
    );
    git.state.lock().unwrap().fail_config_key = None;
    assert!(
        svc.create_worktree(
            project,
            "D:/repo",
            "fix-two",
            "origin/main",
            Some(&spec),
            103,
            &sessions
        )
        .is_err()
    );

    // 3. Complete create succeeds, and exact repeat replays it; different task returns name taken.
    let created = svc
        .create_worktree(
            project,
            "D:/repo",
            "fix-three",
            "origin/main",
            Some(&spec),
            104,
            &sessions,
        )
        .unwrap();
    assert_eq!(created.worktree.name, "fix-three");
    assert_eq!(
        created.worktree.koru.as_ref().unwrap().task,
        WorktreeTaskState::Pending
    );

    let replayed = svc
        .create_worktree(
            project,
            "D:/repo",
            "fix-three",
            "origin/main",
            Some(&spec),
            105,
            &sessions,
        )
        .unwrap();
    assert_eq!(replayed.worktree.path, created.worktree.path);

    let other_task = sample_start("chat-1", "Different task");
    let err = svc
        .create_worktree(
            project,
            "D:/repo",
            "fix-three",
            "origin/main",
            Some(&other_task),
            106,
            &sessions,
        )
        .unwrap_err();
    assert!(err.message.contains("name taken"));
}

#[test]
fn create_fetches_explicit_refspec_and_falls_back_when_offline() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let new_oid = "2222222222222222222222222222222222222222".to_owned();
    git.state
        .lock()
        .unwrap()
        .remote_refs_after_fetch
        .insert("refs/remotes/origin/main".to_owned(), new_oid.clone());

    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();
    let project = ProjectId::mint();

    // Online: explicit refspec updates `refs/remotes/origin/main` and new worktree starts from it.
    let created = svc
        .create_worktree(
            project,
            "D:/repo",
            "online-wt",
            "origin/main",
            None,
            200,
            &sessions,
        )
        .unwrap();
    assert!(!created.fetch_failed);
    assert_eq!(
        git.state
            .lock()
            .unwrap()
            .config
            .get("koruworktree.online-wt.baseoid")
            .map(String::as_str),
        Some(new_oid.as_str())
    );

    // Offline with local copy: creates with fetch_failed = true.
    git.state.lock().unwrap().fetch_fails = true;
    let offline = svc
        .create_worktree(
            project,
            "D:/repo",
            "offline-wt",
            "origin/main",
            None,
            201,
            &sessions,
        )
        .unwrap();
    assert!(offline.fetch_failed);

    // Offline with NO local copy: fails.
    assert!(
        svc.create_worktree(
            project,
            "D:/repo",
            "missing-base",
            "origin/does-not-exist",
            None,
            202,
            &sessions
        )
        .is_err()
    );
}

#[test]
fn create_starts_setup_terminal_when_configured_and_records_no_task_when_start_absent() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    git.state.lock().unwrap().config.insert(
        "koru.setup".to_owned(),
        "bash scripts/setup/worktree.sh".to_owned(),
    );

    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();
    let project = ProjectId::mint();

    let created = svc
        .create_worktree(
            project,
            "D:/repo",
            "with-setup",
            "origin/main",
            None,
            300,
            &sessions,
        )
        .unwrap();
    assert!(created.setup_session.is_some());
    assert_eq!(created.worktree.koru.as_ref().unwrap().chat, None);
    assert_eq!(
        created.worktree.koru.as_ref().unwrap().task,
        WorktreeTaskState::None
    );
    assert_eq!(sessions.setup_started.lock().unwrap().len(), 1);

    // Verify platform setup argv builders (C7).
    let win_argv = setup_command_argv_for("echo hi", true, None);
    assert_eq!(
        win_argv,
        vec![
            "powershell.exe",
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "echo hi"
        ]
    );
    let unix_argv = setup_command_argv_for("echo hi", false, Some("/bin/zsh"));
    assert_eq!(unix_argv, vec!["/bin/zsh", "-lc", "echo hi"]);
    let fallback_argv = setup_command_argv_for("echo hi", false, None);
    assert_eq!(fallback_argv, vec!["/bin/sh", "-c", "echo hi"]);
}

#[test]
fn remove_checks_uncommitted_detached_submodules_deinit_legacy_and_tags_without_network() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let wt = "D:/repo/.wt/feat";
    fs.add_dir(wt);
    {
        let mut st = git.state.lock().unwrap();
        st.worktrees.push(FakeWt {
            path: wt.to_owned(),
            branch: Some("feat".to_owned()),
            oid: "1111111111111111111111111111111111111111".to_owned(),
            locked: false,
            prunable: false,
        });
        // Uncommitted file + hand-cloned repo treated as untracked (A7) + ignored file
        st.status_by_cwd.insert(
            normalize_path_for_compare(wt, true),
            b"1 .M N... 100644 100644 100644 a b src/a.rs\0? nested-clone/\0! local.db\0".to_vec(),
        );
    }

    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();

    // Without anyway -> refused because uncommitted files exist.
    let check = svc.check_removal("D:/repo", wt, &sessions).unwrap();
    assert_eq!(check.uncommitted, vec!["src/a.rs", "nested-clone/"]);
    assert_eq!(check.ignored, vec!["local.db"]);
    assert!(check.unpublished.is_empty());

    let refused = svc
        .remove_worktree("D:/repo", wt, false, false, 400, &sessions)
        .unwrap();
    assert!(matches!(refused, RemoveWorktreeOutcome::Refused { .. }));

    // Add a deinitialized submodule under `<private_git_dir>/modules/docs` AND a
    // legacy checked-out submodule keeping `.git` inside its own folder.
    fs.set_modules(
        "D:/repo/.git/worktrees/feat/modules",
        vec!["D:/repo/.git/worktrees/feat/modules/docs".to_owned()],
    );
    fs.mark_dot_git("D:/repo/.wt/feat/vendor/legacy");
    {
        let mut st = git.state.lock().unwrap();
        st.ls_files_by_cwd.insert(
            normalize_path_for_compare(wt, true),
            b"160000 1111111111111111111111111111111111111111 0\tvendor/legacy\0".to_vec(),
        );
        st.git_dir_by_cwd.insert(
            normalize_path_for_compare("D:/repo/.wt/feat/vendor/legacy", true),
            "D:/repo/.wt/feat/vendor/legacy/.git".to_owned(),
        );
        // Both submodules hold an unpublished commit (e.g. on a local branch or local tag).
        st.unpublished_by_git_dir.insert(
            normalize_path_for_compare("D:/repo/.git/worktrees/feat/modules/docs", true),
            true,
        );
        st.unpublished_by_git_dir.insert(
            normalize_path_for_compare("D:/repo/.wt/feat/vendor/legacy/.git", true),
            true,
        );
    }

    // Even with `anyway = true`, unpublished submodule commits are refused with NO network call!
    let calls_before = git.state.lock().unwrap().calls.len();
    let refused_sub = svc
        .remove_worktree("D:/repo", wt, true, false, 401, &sessions)
        .unwrap();
    let RemoveWorktreeOutcome::Refused { check } = refused_sub else {
        panic!("expected refusal for unpublished submodule commits");
    };
    assert_eq!(check.unpublished.len(), 2);
    assert!(
        check
            .unpublished
            .iter()
            .any(|u| matches!(u, UnpublishedCommit::Submodule { path } if path == "docs"))
    );
    assert!(
        check
            .unpublished
            .iter()
            .any(|u| matches!(u, UnpublishedCommit::Submodule { path } if path == "vendor/legacy"))
    );
    // Verify ZERO remote/fetch/ls-remote calls happened during removal.
    {
        let st = git.state.lock().unwrap();
        assert!(
            st.calls[calls_before..]
                .iter()
                .all(|c| !matches!(c.first().map(String::as_str), Some("fetch" | "ls-remote")))
        );
    }

    // Once pushed to a remote-tracking ref, removal with `anyway = true` succeeds
    // and passes `--force --force` because submodules are present.
    git.state.lock().unwrap().unpublished_by_git_dir.clear();
    let removed = svc
        .remove_worktree("D:/repo", wt, true, false, 402, &sessions)
        .unwrap();
    assert_eq!(
        removed,
        RemoveWorktreeOutcome::Removed {
            branch_deleted: false
        }
    );
}

#[test]
fn remove_refuses_detached_unpublished_new_findings_stuck_session_and_reports_leftover_files() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let wt = "D:/repo/.wt/det";
    fs.add_dir(wt);
    {
        let mut st = git.state.lock().unwrap();
        st.worktrees.push(FakeWt {
            path: wt.to_owned(),
            branch: None,
            oid: "8888888888888888888888888888888888888888".to_owned(),
            locked: false,
            prunable: false,
        });
        st.detached_unpublished
            .insert(normalize_path_for_compare(wt, true));
    }
    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();

    // 1. Detached HEAD with commit on no branch -> refused even with anyway=true.
    let res = svc
        .remove_worktree("D:/repo", wt, true, false, 500, &sessions)
        .unwrap();
    assert!(matches!(
        res,
        RemoveWorktreeOutcome::Refused { ref check }
            if check.unpublished.contains(&UnpublishedCommit::DetachedHead)
    ));
    git.state.lock().unwrap().detached_unpublished.clear();

    // 2. Session that refuses to stop -> stops before deleting and names the session.
    sessions
        .running
        .lock()
        .unwrap()
        .push(FakeSessions::sample_session("Build terminal", wt));
    *sessions.refuse_stop.lock().unwrap() = true;
    let stuck = svc
        .remove_worktree("D:/repo", wt, false, false, 501, &sessions)
        .unwrap();
    assert!(matches!(
        stuck,
        RemoveWorktreeOutcome::Failed { ref message, files_remain: false }
            if message.contains("Build terminal")
    ));
    *sessions.refuse_stop.lock().unwrap() = false;

    // 3. New findings at second check (uncommitted file appeared after confirmation without anyway).
    git.state.lock().unwrap().status_calls = 0;
    git.state.lock().unwrap().status_second_call = Some(b"? late-file.txt\0".to_vec());
    let _first = svc.check_removal("D:/repo", wt, &sessions).unwrap();
    let second_refused = svc
        .remove_worktree("D:/repo", wt, false, false, 502, &sessions)
        .unwrap();
    assert!(matches!(
        second_refused,
        RemoveWorktreeOutcome::Refused { ref check } if check.uncommitted == vec!["late-file.txt"]
    ));
    git.state.lock().unwrap().status_second_call = None;

    // 4. Git fails while worktree is still listed -> files_remain = false.
    git.state.lock().unwrap().remove_fails_keep_listed = true;
    let still_listed = svc
        .remove_worktree("D:/repo", wt, true, false, 503, &sessions)
        .unwrap();
    assert!(matches!(
        still_listed,
        RemoveWorktreeOutcome::Failed {
            files_remain: false,
            ..
        }
    ));
    git.state.lock().unwrap().remove_fails_keep_listed = false;

    // 5. Git unlists worktree but leaves files behind -> files_remain = true, Koru deletes nothing.
    git.state.lock().unwrap().remove_fails_unlisted_leave_files = true;
    let leftovers = svc
        .remove_worktree("D:/repo", wt, true, false, 504, &sessions)
        .unwrap();
    assert!(matches!(
        leftovers,
        RemoveWorktreeOutcome::Failed {
            files_remain: true,
            ..
        }
    ));
    assert!(fs.path_exists(Path::new(wt)));
}

#[test]
fn remove_handles_missing_folder_and_keeps_section_so_name_is_not_reused() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();
    let project = ProjectId::mint();

    let created = svc
        .create_worktree(
            project,
            "D:/repo",
            "reuse-test",
            "origin/main",
            None,
            600,
            &sessions,
        )
        .unwrap();
    // Simulate folder deleted outside Koru.
    fs.remove_dir(&created.worktree.path);
    git.state
        .lock()
        .unwrap()
        .worktrees
        .last_mut()
        .unwrap()
        .prunable = true;

    let removed = svc
        .remove_worktree(
            "D:/repo",
            &created.worktree.path,
            false,
            false,
            601,
            &sessions,
        )
        .unwrap();
    assert_eq!(
        removed,
        RemoveWorktreeOutcome::Removed {
            branch_deleted: false
        }
    );

    // Name cannot be reused (C16).
    let reuse_err = svc
        .create_worktree(
            project,
            "D:/repo",
            "reuse-test",
            "origin/main",
            None,
            602,
            &sessions,
        )
        .unwrap_err();
    assert!(reuse_err.message.contains("name taken"));
}

#[test]
fn set_worktree_chat_writes_four_keys_then_chat_and_refuses_second_call() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();
    let project = ProjectId::mint();

    let created = svc
        .create_worktree(
            project,
            "D:/repo",
            "no-task",
            "origin/main",
            None,
            700,
            &sessions,
        )
        .unwrap();
    svc.set_worktree_chat(
        "D:/repo",
        &created.worktree.path,
        "chat-first",
        "prof-1",
        "claude",
        "sonnet",
        "agent",
    )
    .unwrap();

    // Second call refused because chat is already recorded (§8).
    assert!(
        svc.set_worktree_chat(
            "D:/repo",
            &created.worktree.path,
            "chat-second",
            "prof-2",
            "codex",
            "gpt-5",
            "agent",
        )
        .is_err()
    );

    // Unreadable koru-task surfaces as WorktreeTaskState::Unreadable, never None (§6).
    fs.set_unreadable("D:/repo/.git/worktrees/no-task/koru-task");
    let WorktreeListOutcome::Worktrees { worktrees, .. } = svc.list_worktrees("D:/repo").unwrap()
    else {
        panic!("expected worktrees");
    };
    let wt = worktrees.iter().find(|w| w.name == "no-task").unwrap();
    assert_eq!(
        wt.koru.as_ref().unwrap().task,
        WorktreeTaskState::Unreadable
    );
}

#[test]
fn two_concurrent_creates_serialize_on_repo_queue_and_both_succeed() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let svc = Arc::new(CodeService::with_case_sensitivity(
        git.clone(),
        Arc::clone(&fs),
        true,
    ));
    let project = ProjectId::mint();

    let svc1 = Arc::clone(&svc);
    let svc2 = Arc::clone(&svc);
    let t1 = std::thread::spawn(move || {
        let sessions = FakeSessions::default();
        svc1.create_worktree(
            project,
            "D:/repo",
            "first",
            "origin/main",
            None,
            800,
            &sessions,
        )
    });
    let t2 = std::thread::spawn(move || {
        let sessions = FakeSessions::default();
        svc2.create_worktree(
            project,
            "D:/repo",
            "second",
            "origin/main",
            None,
            801,
            &sessions,
        )
    });

    assert!(t1.join().unwrap().is_ok());
    assert!(t2.join().unwrap().is_ok());
}

#[test]
fn create_worktree_in_respects_custom_folder_override() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let sessions = FakeSessions::default();
    let project = ProjectId::mint();

    let created = svc
        .create_worktree_in(
            project,
            "D:/repo",
            "custom-wt",
            "origin/main",
            Some("D:/custom-worktrees"),
            None,
            900,
            &sessions,
        )
        .unwrap();
    assert_eq!(created.worktree.path, "D:/custom-worktrees/custom-wt");
    assert_eq!(created.worktree.name, "custom-wt");
}

/// **The host can say where a creation is while Git is still writing it.**
/// The question arrives on another thread, so it reads the list of running
/// creations and counts the new folder's files itself; the creation's own
/// thread is inside `git worktree add`.
#[test]
fn create_reports_its_step_and_file_count_while_git_checks_out() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    git.state.lock().unwrap().tree_files = 4;
    git.state.lock().unwrap().config.insert(
        "koru.setup".to_owned(),
        "bash scripts/setup/worktree.sh".to_owned(),
    );
    let svc = Arc::new(CodeService::with_case_sensitivity(
        git.clone(),
        Arc::clone(&fs),
        true,
    ));
    let project = ProjectId::mint();
    let seen = Arc::new(Mutex::new(None));
    git.state.lock().unwrap().during_add = Some(Arc::new({
        let (svc, fs, seen) = (Arc::clone(&svc), Arc::clone(&fs), Arc::clone(&seen));
        move |folder: &str| {
            for name in ["a.rs", "src/b.rs"] {
                fs.write_atomic(&Path::new(folder).join(name), b"x")
                    .unwrap();
            }
            *seen.lock().unwrap() = svc.create_progress(project, "evernote");
        }
    }));

    assert_eq!(svc.create_progress(project, "evernote"), None);
    svc.create_worktree(
        project,
        "D:/repo",
        "evernote",
        "origin/main",
        None,
        100,
        &FakeSessions::default(),
    )
    .unwrap();

    let progress = seen
        .lock()
        .unwrap()
        .clone()
        .expect("a creation was running");
    assert_eq!(
        progress.step,
        koru_session_protocol::WorktreeCreateStep::Checkout
    );
    assert_eq!(progress.fetch_ref.as_deref(), Some("origin/main"));
    assert!(!progress.fetch_failed);
    assert_eq!(
        progress.setup.as_deref(),
        Some("bash scripts/setup/worktree.sh")
    );
    assert_eq!(progress.files_done, Some(2));
    assert_eq!(progress.files_total, Some(4));
    // Another project's creation of the same name is not this one.
    assert_eq!(svc.create_progress(ProjectId::mint(), "evernote"), None);
    // Answered: there is nothing left to describe.
    assert_eq!(svc.create_progress(project, "evernote"), None);
    git.state.lock().unwrap().during_add = None;
}

/// **A checkout that fails gives its branch back.** Git removes the folder
/// it could not fill but keeps the branch it made first, and a branch of that
/// name is exactly what refuses the same request a second time.
#[test]
fn a_failed_checkout_takes_its_branch_back_so_the_name_can_be_tried_again() {
    let fs = Arc::new(MemoryFs::default());
    let git = FakeGit::new(Arc::clone(&fs));
    git.state.lock().unwrap().add_fails = true;
    let svc = CodeService::with_case_sensitivity(git.clone(), Arc::clone(&fs), true);
    let project = ProjectId::mint();
    let sessions = FakeSessions::default();

    let failure = svc
        .create_worktree(project, "D:/repo", "retry", "main", None, 100, &sessions)
        .unwrap_err();
    assert!(failure.message.contains("Filename too long"));
    assert!(
        !git.state
            .lock()
            .unwrap()
            .refs
            .contains_key("refs/heads/retry")
    );
    assert_eq!(svc.create_progress(project, "retry"), None);

    git.state.lock().unwrap().add_fails = false;
    svc.create_worktree(project, "D:/repo", "retry", "main", None, 200, &sessions)
        .unwrap();
}
