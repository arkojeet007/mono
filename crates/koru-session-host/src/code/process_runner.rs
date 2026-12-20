// SPDX-License-Identifier: MPL-2.0

//! OS-backed `GitRunner` and `CodeFs` implementations for `koru-session-host`.
//!
//! Enforces every bound from TECHNICAL.final C22:
//! - at most `MAX_CONCURRENT_GIT_PROCESSES` (4) Git processes at once;
//! - per-call timeout (10 s reads, 15 s fetch, 120 s worktree add/remove) with
//!   whole process-tree termination;
//! - combined stdout/stderr capped at 8 MiB;
//! - `KORU_CODE_DEBUG` logs only argument shapes and durations, never paths or
//!   branch names (§11).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use koru_git::{GitError, GitInvocation, GitOutput, GitRunner, MAX_CONCURRENT_GIT_PROCESSES};

use super::CodeFs;

/// Concurrency semaphore limiting simultaneous Git child processes (C22).
struct ConcurrencyGate {
    active: Mutex<usize>,
    ready: Condvar,
    limit: usize,
}

impl ConcurrencyGate {
    fn new(limit: usize) -> Self {
        Self {
            active: Mutex::new(0),
            ready: Condvar::new(),
            limit,
        }
    }

    fn acquire(&self) -> Permit<'_> {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= self.limit {
            active = self.ready.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active += 1;
        Permit { gate: self }
    }
}

struct Permit<'a> {
    gate: &'a ConcurrencyGate,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut active = self.gate.active.lock().unwrap_or_else(|e| e.into_inner());
        *active = active.saturating_sub(1);
        self.gate.ready.notify_one();
    }
}

/// Real process-spawning `GitRunner`.
pub struct ProcessGitRunner {
    gate: ConcurrencyGate,
}

impl Default for ProcessGitRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessGitRunner {
    pub fn new() -> Self {
        Self {
            gate: ConcurrencyGate::new(MAX_CONCURRENT_GIT_PROCESSES),
        }
    }
}

impl GitRunner for ProcessGitRunner {
    fn run(&self, invocation: &GitInvocation) -> Result<GitOutput, GitError> {
        let _permit = self.gate.acquire();
        let started = Instant::now();
        let result = run_process(invocation);

        if koru_env::switch(koru_env::name::KORU_CODE_DEBUG) {
            let elapsed_ms = started.elapsed().as_millis();
            match &result {
                Ok(out) => tracing::info!(
                    target: "koru_code",
                    shape = invocation.shape,
                    status = out.status,
                    elapsed_ms,
                    stdout_bytes = out.stdout.len(),
                    "git call completed"
                ),
                Err(err) => tracing::info!(
                    target: "koru_code",
                    shape = invocation.shape,
                    elapsed_ms,
                    error = %err,
                    "git call failed"
                ),
            }
        }

        result
    }
}

fn run_process(invocation: &GitInvocation) -> Result<GitOutput, GitError> {
    let mut cmd = Command::new("git");
    cmd.args(&invocation.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(cwd) = &invocation.cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in &invocation.env {
        cmd.env(k, v);
    }

    configure_platform_command(&mut cmd);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(GitError::NotInstalled);
        }
        Err(err) => return Err(GitError::Io(err.to_string())),
    };

    let tree_killer = ProcessTreeKiller::attach(&child);

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let limit = invocation.max_output_bytes;
    let total_bytes = Arc::new(AtomicUsize::new(0));
    let overflowed = Arc::new(AtomicBool::new(false));
    let killer_shared = Arc::new(Mutex::new(tree_killer));

    let stdout_handle = spawn_bounded_reader(
        stdout_pipe,
        limit,
        Arc::clone(&total_bytes),
        Arc::clone(&overflowed),
        Arc::clone(&killer_shared),
    );
    let stderr_handle = spawn_bounded_reader(
        stderr_pipe,
        limit,
        Arc::clone(&total_bytes),
        Arc::clone(&overflowed),
        Arc::clone(&killer_shared),
    );

    let timeout = invocation.kind.timeout();
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if overflowed.load(Ordering::Acquire) {
                    kill_child_tree(&mut child, &killer_shared);
                    break None;
                }
                if Instant::now() >= deadline {
                    timed_out = true;
                    kill_child_tree(&mut child, &killer_shared);
                    break None;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                std::thread::sleep(remaining.min(Duration::from_millis(15)));
            }
            Err(err) => {
                kill_child_tree(&mut child, &killer_shared);
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(GitError::Io(err.to_string()));
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();

    if overflowed.load(Ordering::Acquire) {
        return Err(GitError::OutputLimitExceeded);
    }
    if timed_out {
        return Err(GitError::TimedOut);
    }

    let code = exit_status.and_then(|s| s.code()).unwrap_or(-1);

    Ok(GitOutput {
        status: code,
        stdout,
        stderr,
    })
}

fn spawn_bounded_reader<R: std::io::Read + Send + 'static>(
    pipe: Option<R>,
    limit: usize,
    total_bytes: Arc<AtomicUsize>,
    overflowed: Arc<AtomicBool>,
    killer: Arc<Mutex<ProcessTreeKiller>>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let Some(mut reader) = pipe else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let prev = total_bytes.fetch_add(n, Ordering::AcqRel);
                    if prev.saturating_add(n) > limit {
                        overflowed.store(true, Ordering::Release);
                        if let Ok(mut k) = killer.lock() {
                            k.terminate_tree();
                        }
                        break;
                    }
                    out.extend_from_slice(&buf[..n]);
                }
                Err(_) => break,
            }
        }
        out
    })
}

fn kill_child_tree(child: &mut Child, killer: &Arc<Mutex<ProcessTreeKiller>>) {
    if let Ok(mut k) = killer.lock() {
        k.terminate_tree();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
fn configure_platform_command(cmd: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn configure_platform_command(cmd: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    // Put git in its own process group so timeout/overflow kills the whole tree.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

#[cfg(not(any(windows, unix)))]
fn configure_platform_command(_cmd: &mut Command) {}

#[cfg(windows)]
struct ProcessTreeKiller {
    job: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for ProcessTreeKiller {}

#[cfg(windows)]
impl ProcessTreeKiller {
    fn attach(child: &Child) -> Self {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !job.is_null() {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                let _ = AssignProcessToJobObject(job, child.as_raw_handle() as _);
            }
            Self { job }
        }
    }

    fn terminate_tree(&mut self) {
        if !self.job.is_null() {
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(self.job, 1);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for ProcessTreeKiller {
    fn drop(&mut self) {
        if !self.job.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.job);
            }
            self.job = std::ptr::null_mut();
        }
    }
}

#[cfg(unix)]
struct ProcessTreeKiller {
    pid: i32,
}

#[cfg(unix)]
impl ProcessTreeKiller {
    fn attach(child: &Child) -> Self {
        Self {
            pid: child.id() as i32,
        }
    }

    fn terminate_tree(&mut self) {
        if self.pid > 0 {
            unsafe {
                libc::killpg(self.pid, libc::SIGKILL);
            }
        }
    }
}

#[cfg(not(any(windows, unix)))]
struct ProcessTreeKiller;

#[cfg(not(any(windows, unix)))]
impl ProcessTreeKiller {
    fn attach(_child: &Child) -> Self {
        Self
    }
    fn terminate_tree(&mut self) {}
}

/// Real filesystem implementation of [`CodeFs`].
#[derive(Clone, Copy, Default)]
pub struct OsCodeFs;

impl CodeFs for OsCodeFs {
    fn write_atomic(&self, path: &Path, content: &[u8]) -> Result<(), String> {
        use std::io::Write as _;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = temp_sibling(path);
        let write_result = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(content)?;
            f.sync_all()?;
            drop(f);
            #[cfg(windows)]
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            std::fs::rename(&tmp, path)
        })();
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(err.to_string());
        }
        Ok(())
    }

    fn read_utf8(&self, path: &Path) -> Result<Option<String>, String> {
        match std::fs::read(path) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| format!("invalid UTF-8: {e}")),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }

    fn path_exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn ensure_line_in_file(&self, path: &Path, line: &str) -> Result<(), String> {
        let existing = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(err.to_string()),
        };
        if existing.lines().any(|l| l.trim() == line) {
            return Ok(());
        }
        let mut updated = existing;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(line);
        updated.push('\n');
        self.write_atomic(path, updated.as_bytes())
    }

    fn find_git_dirs_under_modules(&self, modules_dir: &Path) -> Result<Vec<String>, String> {
        if !modules_dir.exists() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        walk_modules_dir(modules_dir, &mut found).map_err(|e| e.to_string())?;
        Ok(found)
    }

    fn has_dot_git(&self, dir: &Path) -> bool {
        dir.join(".git").exists()
    }

    fn count_files(&self, dir: &Path, limit: u32) -> u32 {
        let mut count = 0u32;
        let mut pending = vec![dir.to_path_buf()];
        while let Some(folder) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                if entry.file_name() == ".git" {
                    continue;
                }
                // The entry's own type: a link is one file, never followed.
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                    Ok(_) => {
                        count += 1;
                        if count >= limit {
                            return limit;
                        }
                    }
                    Err(_) => {}
                }
            }
        }
        count
    }
}

fn temp_sibling(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "koru-task".into());
    name.push(format!(".tmp-{}", uuid::Uuid::new_v4()));
    path.with_file_name(name)
}

fn walk_modules_dir(dir: &Path, found: &mut Vec<String>) -> std::io::Result<()> {
    let head = dir.join("HEAD");
    let has_git_markers =
        head.is_file() && (dir.join("objects").is_dir() || dir.join("config").is_file());
    if has_git_markers {
        found.push(dir.to_string_lossy().into_owned());
        // Nested submodules inside this submodule live under `<this>/modules/`.
        let nested = dir.join("modules");
        if nested.is_dir() {
            walk_modules_dir(&nested, found)?;
        }
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            walk_modules_dir(&path, found)?;
        }
    }
    Ok(())
}
