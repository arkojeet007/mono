// SPDX-License-Identifier: MPL-2.0

//! **The workspace last in front, written down** (web clipper TECHNICAL §10,
//! "Which workspace"; PLAN Increment 7; ADR-000-cliptargetrecord).
//!
//! A web clip saved while Koru is closed starts the Agent, which then knows no
//! window. So that it can still name the workspace the person last had in
//! front, and how long that has been the answer, the Agent writes one small
//! file whenever the front changes: `<root>/agent/clip-target-v1.json`.
//!
//! ## What it is, and what it is not
//!
//! - **A hint, not running state.** The registry keeps what is *running* in
//!   memory, by rule (`registry.rs`); this says what was *last in front*,
//!   which is a fact about the past that outlives the windows.
//! - **Deleting it loses nothing that matters.** Without it the helper takes
//!   the newest workspace and says it has held for 0 ms, so the extension
//!   asks the person before anything is sent. A file that cannot be read, is
//!   too large, or does not parse is treated exactly as a missing one. A
//!   later build that changes the shape writes a file of another name.
//! - **No date or time of day.** The reading is the computer's time since it
//!   started ([`since_start`]): it counts through sleep and is the same in
//!   every process, so a later Agent can compare it with the clock now.
//!
//! ## Off the loop
//!
//! The event loop only queues the newest front. A worker owns the disk, and
//! writes the latest of what it was given by replacing the file whole, so a
//! slow disk never sits in front of a window's message.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use koru_store_core::ids::{ProfileId, WorkspaceId};
use serde::{Deserialize, Serialize};

use crate::registry::Front;

/// More than any record this writes; a larger file is not one of ours.
const MAX_BYTES: u64 = 4 * 1024;

/// The computer's time since it started, **counting through sleep**, the
/// same in every process. `None` where it cannot be read.
pub fn since_start() -> Option<Duration> {
    platform::since_start()
}

#[cfg(target_os = "macos")]
mod platform {
    use std::time::Duration;

    /// `CLOCK_MONOTONIC` on macOS is the continuous clock: it keeps counting
    /// while the computer sleeps (`clock_gettime(3)`), unlike
    /// `CLOCK_UPTIME_RAW`, which `Instant` uses.
    pub fn since_start() -> Option<Duration> {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` is a valid, writable timespec.
        if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
            return None;
        }
        Some(Duration::new(
            u64::try_from(now.tv_sec).ok()?,
            u32::try_from(now.tv_nsec).ok()?,
        ))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::time::Duration;

    /// `CLOCK_BOOTTIME`: `CLOCK_MONOTONIC` plus the time suspended.
    pub fn since_start() -> Option<Duration> {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` is a valid, writable timespec.
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) } != 0 {
            return None;
        }
        Some(Duration::new(
            u64::try_from(now.tv_sec).ok()?,
            u32::try_from(now.tv_nsec).ok()?,
        ))
    }
}

#[cfg(windows)]
mod platform {
    use std::time::Duration;

    /// `GetTickCount64`: milliseconds since the system started, including
    /// time asleep and hibernated.
    pub fn since_start() -> Option<Duration> {
        // SAFETY: no arguments, no failure mode.
        let millis = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        Some(Duration::from_millis(millis))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod platform {
    pub fn since_start() -> Option<std::time::Duration> {
        None
    }
}

/// The file's one shape. Ids in their storage form; the reading in
/// milliseconds, absent when the clock could not be read.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Record {
    profile: String,
    workspace: String,
    workspace_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since_start_ms: Option<u64>,
}

impl Record {
    fn of(front: &Front) -> Self {
        Self {
            profile: front.profile.to_storage(),
            workspace: front.workspace.to_storage(),
            workspace_name: front.workspace_name.clone(),
            since_start_ms: front
                .since_start
                .and_then(|reading| u64::try_from(reading.as_millis()).ok()),
        }
    }

    fn front(self) -> Option<Front> {
        Some(Front {
            profile: ProfileId::parse(&self.profile)?,
            workspace: WorkspaceId::parse(&self.workspace)?,
            workspace_name: self.workspace_name,
            since_start: self.since_start_ms.map(Duration::from_millis),
        })
    }
}

/// The front written at `path`, or `None` for a file that is missing,
/// unreadable, too large or not this shape: each is a record that says
/// nothing.
pub fn read(path: &Path) -> Option<Front> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice::<Record>(&bytes).ok()?.front()
}

/// Writes the front off the Agent's loop.
pub struct Writer {
    sender: Option<mpsc::Sender<Front>>,
}

impl Writer {
    /// A worker writing to `path`. Without a worker (it could not be
    /// started) nothing is written, and a later start asks the person.
    pub fn open(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel();
        let live = std::thread::Builder::new()
            .name("koru-agent clip target".into())
            .spawn(move || write_fronts(&path, &receiver))
            .is_ok();
        Self {
            sender: live.then_some(sender),
        }
    }

    pub fn disabled() -> Self {
        Self { sender: None }
    }

    /// Queue `front`; the worker writes the newest it has been given.
    pub fn write(&self, front: Front) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(front);
        }
    }
}

fn write_fronts(path: &Path, receiver: &mpsc::Receiver<Front>) {
    while let Ok(mut front) = receiver.recv() {
        // Only the newest matters.
        while let Ok(newer) = receiver.try_recv() {
            front = newer;
        }
        if let Err(error) = write(path, &front) {
            tracing::warn!(%error, "the workspace last in front could not be written down");
        }
    }
}

/// Replace the file at `path` with `front`, whole, or leave it as it was.
pub fn write(path: &Path, front: &Front) -> std::io::Result<()> {
    let body = serde_json::to_vec(&Record::of(front)).map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::account::cloud_sync::write_replacing(path, &body)
}

#[cfg(test)]
mod tests;
