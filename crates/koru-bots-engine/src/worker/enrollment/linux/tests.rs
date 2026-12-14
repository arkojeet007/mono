// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::{
    os::fd::{AsRawFd, FromRawFd},
    path::PathBuf,
    process::{Command, Stdio},
};

// Anonymous memory files give the real Linux flock and close-on-process-exit
// behavior. Reopening through procfs creates an independent file description.
struct MemoryFile {
    _file: File,
    path: PathBuf,
}

impl MemoryFile {
    fn new() -> Self {
        unsafe extern "C" {
            fn memfd_create(
                name: *const std::ffi::c_char,
                flags: std::ffi::c_uint,
            ) -> std::ffi::c_int;
        }
        const MFD_CLOEXEC: u32 = 1;
        // SAFETY: The name is a static NUL-terminated C string. A successful
        // call returns one fresh, owned descriptor which File closes once.
        let file = unsafe {
            let fd = memfd_create(c"koru-enrollment-test".as_ptr(), MFD_CLOEXEC);
            assert!(fd >= 0, "{}", std::io::Error::last_os_error());
            File::from_raw_fd(fd)
        };
        Self {
            path: format!("/proc/self/fd/{}", file.as_raw_fd()).into(),
            _file: file,
        }
    }
}

#[test]
fn agent_death_revokes_the_link_and_fences_replacement_until_engine_exit() {
    let engine = MemoryFile::new();
    let marker = MemoryFile::new();
    let allocation = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let enroll = || Proof::acknowledged(allocation, bot, &[5; 32]).unwrap();
    let mut bootstrap = Bootstrap {
        launch_id: Uuid::new_v4(),
        root: "/data/proof".into(),
        segment: "test".into(),
        authority: "a".repeat(64),
    };
    let first = enroll();
    let owner = bootstrap
        .install(first, &engine.path, &marker.path)
        .unwrap();
    let stale = bootstrap.clone();
    let stale_worker = bot_worker::Bootstrap {
        bot,
        incarnation: first.worker_id(&stale.authority),
        root: stale.root.clone(),
        segment: stale.segment.clone(),
        capability: stale.authority.clone(),
    };
    first.check_worker(&stale_worker).unwrap();
    // Transfer the only locked descriptor to a process that blocks on its
    // input pipe. No data is written to its output. SIGKILL skips cleanup.
    let mut child = Command::new("/bin/cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::from(owner))
        .spawn()
        .unwrap();
    let current = || Proof::live_session(&marker.path);
    assert_eq!(current().unwrap(), first.session);
    assert!(
        bootstrap
            .install(enroll(), &engine.path, &marker.path)
            .is_err()
    );
    assert_eq!(current().unwrap(), first.session);
    let running = lock_engine(&engine.path).unwrap();
    assert!(lock_engine(&engine.path).is_err());
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(matches!(current(), Err(Error::Unauthenticated)));
    assert!(
        bootstrap
            .install(enroll(), &engine.path, &marker.path)
            .is_err()
    );
    running.unlock().unwrap();
    drop(running);
    // Repeat the same proof digest and pipe secret to isolate rotation of
    // the volatile session from other sources of fresh randomness.
    let second = enroll();
    let next = bootstrap
        .install(second, &engine.path, &marker.path)
        .unwrap();
    assert_eq!(current().unwrap(), second.session);
    assert_ne!(second.session, first.session);
    assert!(second.check_engine(&stale).is_err());
    assert!(second.check_worker(&stale_worker).is_err());
    second.check_engine(&bootstrap).unwrap();
    // A child halfway through fork/exec still holds a duplicate. Graceful
    // teardown unlocks explicitly so this copy cannot extend the link.
    let inherited = next.try_clone().unwrap();
    next.unlock().unwrap();
    drop(next);
    assert!(matches!(current(), Err(Error::Unauthenticated)));
    drop(inherited);
}

#[test]
fn partial_marker_and_shared_lock_cannot_authorize_a_session() {
    let marker = MemoryFile::new();
    let mut owner = OpenOptions::new().write(true).open(&marker.path).unwrap();
    owner.try_lock().unwrap();
    let session = Uuid::new_v4();
    let value = session.to_string();
    let current = || Proof::live_session(&marker.path);
    owner.write_all(&value.as_bytes()[..35]).unwrap();
    assert!(matches!(current(), Err(Error::Unauthenticated)));
    owner.write_all(&value.as_bytes()[35..]).unwrap();
    assert_eq!(current().unwrap(), session);
    owner.write_all(b"x").unwrap();
    assert!(matches!(current(), Err(Error::Unauthenticated)));
    owner.set_len(36).unwrap();
    owner.unlock().unwrap();
    drop(owner);
    let reader = File::open(&marker.path).unwrap();
    reader.try_lock_shared().unwrap();
    assert!(matches!(current(), Err(Error::Unauthenticated)));
}
