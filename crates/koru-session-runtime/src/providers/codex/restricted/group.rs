// SPDX-License-Identifier: MPL-2.0

//! The delegated service has a trusted leaf and one sibling per worker
//! incarnation. Never accept a caller-provided path for recursive retirement.
use super::{empty, incarnation_name, valid_incarnation};
use crate::providers::{ProviderFailure, ProviderStage};
use std::{
    fs, io,
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const GRACE: Duration = Duration::from_secs(2);

fn delegated() -> io::Result<PathBuf> {
    let membership = fs::read_to_string("/proc/self/cgroup")?;
    let parent = membership
        .trim_end()
        .strip_prefix("0::/")
        .and_then(|s| s.strip_suffix("/trusted"))
        .filter(|s| s.split('/').all(|part| !matches!(part, "" | "." | "..")))
        .ok_or(io::ErrorKind::PermissionDenied)?;
    let root = Path::new("/sys/fs/cgroup").join(parent);
    let c_path = std::ffi::CString::new(root.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs initializes stat on success and c_path is NUL terminated.
    let cgroup_v2 = unsafe {
        libc::statfs(c_path.as_ptr(), stat.as_mut_ptr()) == 0
            && stat.assume_init().f_type == libc::CGROUP2_SUPER_MAGIC
    };
    if !cgroup_v2
        || root.canonicalize()? != root
        || fs::read_to_string(root.join("cgroup.type"))?.trim() != "domain"
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let enabled = fs::read_to_string(root.join("cgroup.subtree_control"))?;
    for controller in ["cpu", "memory", "pids"] {
        let limit = fs::read_to_string(root.join(format!("{controller}.max")))?;
        if !enabled.split_whitespace().any(|s| s == controller)
            || limit
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .is_none_or(|v| v == 0)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(root)
}

pub(super) fn worker(incarnation: [u8; 16]) -> io::Result<PathBuf> {
    let path = delegated()?.join(incarnation_name(incarnation));
    // A second start cannot adopt an existing group, even an idle one.
    fs::create_dir(&path)?;
    fs::write(path.join("cgroup.subtree_control"), "+cpu +memory +pids")?;
    kill_empty(&path)?;
    Ok(path)
}

fn kill_empty(path: &Path) -> io::Result<()> {
    // This also proves the service was delegated write access. v2 alone
    // does not imply that the service can kill a different UID.
    fs::write(path.join("cgroup.kill"), "1")?;
    let deadline = Instant::now() + GRACE;
    loop {
        if empty(&fs::read_to_string(path.join("cgroup.events"))?) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn cleanup(incarnation: Option<[u8; 16]>) -> io::Result<()> {
    let wanted = incarnation.map(incarnation_name);
    for item in fs::read_dir(delegated()?)? {
        let item = item?;
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
        if !valid_incarnation(name) || wanted.as_ref().is_some_and(|w| w != name) {
            continue;
        }
        let path = item.path();
        kill_empty(&path)?;
        for leaf in fs::read_dir(&path)? {
            let leaf = leaf?;
            if leaf.file_type()?.is_dir() {
                fs::remove_dir(leaf.path())?;
            }
        }
        // rmdir is also the final fence against a still-populated group.
        fs::remove_dir(path)?;
    }
    Ok(())
}

pub(in crate::providers) struct ProviderGroup {
    path: PathBuf,
    cancel: Option<mpsc::Sender<()>>,
    watchdog: Option<JoinHandle<()>>,
}

impl ProviderGroup {
    pub(in crate::providers) fn probe(
        incarnation: [u8; 16],
        command: &mut Command,
        deadline: Instant,
    ) -> io::Result<Self> {
        let path = worker(incarnation)?;
        Self::arm(&path, command, deadline).inspect_err(|_| {
            let _ = cleanup(Some(incarnation));
        })
    }

    pub(super) fn arm(worker: &Path, command: &mut Command, deadline: Instant) -> io::Result<Self> {
        if deadline <= Instant::now() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // The proof has one provider at a time. A surviving process or an
        // unresolved orphan holds this slot until supervisor reconciliation.
        let path = worker.join("session");
        fs::create_dir(&path)?;
        let mut group = Self {
            path,
            cancel: None,
            watchdog: None,
        };
        kill_empty(&group.path)?;
        let procs = fs::File::options()
            .write(true)
            .open(group.path.join("cgroup.procs"))?;
        // Arm before spawning. A blocked handshake, a full pipe or a stalled
        // wait cannot delay the cutoff. Keep enforcing it if spawn races the
        // deadline. The supervisor still requires positive empty evidence.
        let (cancel, wait) = mpsc::channel();
        let kill = group.path.join("cgroup.kill");
        let timer = thread::Builder::new()
            .name("provider-deadline".into())
            .spawn(move || {
                let mut remaining = deadline.saturating_duration_since(Instant::now());
                while let Err(mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(remaining) {
                    let _ = fs::write(&kill, "1");
                    remaining = Duration::from_millis(50);
                }
            })?;
        group.cancel = Some(cancel);
        group.watchdog = Some(timer);
        // SAFETY: after fork the child only makes a single write(2) on
        // the captured fd. Writing zero moves the calling process itself.
        // The CLOEXEC fd closes before the image-owned helper gains control.
        unsafe {
            command.pre_exec(move || {
                if libc::write(procs.as_raw_fd(), b"0".as_ptr().cast(), 1) != 1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(group)
    }

    pub(in crate::providers) fn retire(&self, child: &mut Child) -> Result<(), ProviderFailure> {
        let failure = |e: io::Error| ProviderFailure::io(ProviderStage::Shutdown, &e);
        // Cross-UID killpg can fail. Kill the whole leaf first and bound the
        // reap independently. A timeout must never claim "ended by force".
        kill_empty(&self.path).map_err(failure)?;
        let deadline = Instant::now() + GRACE;
        while child.try_wait().map_err(failure)?.is_none() {
            if Instant::now() >= deadline {
                return Err(failure(io::ErrorKind::TimedOut.into()));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

impl Drop for ProviderGroup {
    fn drop(&mut self) {
        // Never let a stale timer target a later session with the same path.
        drop(self.cancel.take());
        if let Some(watchdog) = self.watchdog.take() {
            let _ = watchdog.join();
        }
        // rmdir never removes a populated group. Leave an unconfirmed
        // group for the engine to reap under the worker incarnation fence.
        let _ = fs::remove_dir(&self.path);
    }
}
