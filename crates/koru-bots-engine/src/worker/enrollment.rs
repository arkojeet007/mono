// SPDX-License-Identifier: MPL-2.0

//! The connected qualification Agent pins its one acknowledged proof until
//! the operator link ends. The allocation survives reconnects. The proof,
//! private pipe secrets and resulting process identities do not.

use super::Bootstrap;
use crate::{Error, bot_worker};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Proof {
    allocation: Uuid,
    pub(crate) bot: Uuid,
    session: Uuid,
}

impl Proof {
    fn new(allocation: Uuid, bot: Uuid, session: Uuid) -> Result<Self, Error> {
        if allocation.is_nil() || bot.is_nil() || session.is_nil() {
            return Err(Error::Unauthenticated);
        }
        Ok(Self {
            allocation,
            bot,
            session,
        })
    }

    // The existing registration proof covers allocation, generation one,
    // Bot, fresh signing key and challenge. No private key enters a marker.
    fn acknowledged(allocation: Uuid, bot: Uuid, digest: &[u8; 32]) -> Result<Self, Error> {
        // Even an identical acknowledged challenge after a restart must
        // never revive a bootstrap from the previous link.
        let proof = Uuid::new_v5(&allocation, digest);
        Self::new(
            allocation,
            bot,
            Uuid::new_v5(&proof, Uuid::new_v4().as_bytes()),
        )
    }

    fn process_id(self, role: &[u8], secret: &str) -> Uuid {
        let mut hasher = blake3::Hasher::new_derive_key("Koru qualification process v1");
        hasher.update(self.allocation.as_bytes());
        hasher.update(self.bot.as_bytes());
        hasher.update(self.session.as_bytes());
        hasher.update(role);
        hasher.update(secret.as_bytes());
        Uuid::from_bytes(hasher.finalize().as_bytes()[..16].try_into().unwrap())
    }

    fn engine_id(self, authority: &str) -> Uuid {
        self.process_id(b"engine", authority)
    }

    pub(crate) fn worker_id(self, capability: &str) -> Uuid {
        self.process_id(b"worker", capability)
    }

    pub(crate) fn check_engine(self, bootstrap: &Bootstrap) -> Result<(), Error> {
        if bootstrap.launch_id != self.engine_id(&bootstrap.authority) {
            return Err(Error::Unauthenticated);
        }
        Ok(())
    }

    pub(crate) fn check_worker(self, bootstrap: &bot_worker::Bootstrap) -> Result<(), Error> {
        if bootstrap.bot != self.bot
            || bootstrap.incarnation != self.worker_id(&bootstrap.capability)
        {
            return Err(Error::Unauthenticated);
        }
        Ok(())
    }

    pub(crate) fn check_current(self, current: Self) -> Result<(), Error> {
        if current != self {
            return Err(Error::Unauthenticated);
        }
        Ok(())
    }
}

#[cfg(all(target_os = "linux", feature = "guest-qualification"))]
pub(crate) use linux::{configured, engine_lock};

#[cfg(all(target_os = "linux", feature = "guest-qualification"))]
mod linux {
    use super::*;
    use std::{
        fs::{self, File, OpenOptions, TryLockError},
        io::{Read, Write},
        os::unix::fs::OpenOptionsExt,
        path::Path,
    };

    const ALLOCATION: &str = "/etc/koru-connected";
    const MARKER: &str = "/run/qualification/enrolled";
    const ENGINE: &str = "/run/qualification/engine.lock";

    pub(crate) fn configured() -> Result<bool, Error> {
        Path::new(ALLOCATION)
            .try_exists()
            .map_err(|_| Error::Unauthenticated)
    }

    pub(crate) fn engine_lock() -> Result<File, Error> {
        lock_engine(Path::new(ENGINE))
    }

    fn lock_engine(path: &Path) -> Result<File, Error> {
        let lock = File::open(path).map_err(|_| Error::EngineUnavailable)?;
        lock.try_lock().map_err(|_| Error::EngineUnavailable)?;
        Ok(lock)
    }

    fn id(path: &str) -> Result<Uuid, Error> {
        fs::read_to_string(path)
            .map_err(|_| Error::Unauthenticated)?
            .trim()
            .parse()
            .map_err(|_| Error::Unauthenticated)
    }

    impl Bootstrap {
        /// Call only after the operator accepts the generation-one proof.
        /// Keep the returned lock with that connection. A leftover UUID in
        /// /run cannot authorize a restart after the Agent exits.
        pub fn bind_qualification(
            &mut self,
            allocation: Uuid,
            bot: Uuid,
            digest: &[u8; 32],
        ) -> Result<File, Error> {
            let proof = Proof::acknowledged(allocation, bot, digest)?;
            self.install(proof, Path::new(ENGINE), Path::new(MARKER))
        }

        fn install(&mut self, proof: Proof, engine: &Path, path: &Path) -> Result<File, Error> {
            // Serialize replacement with engine startup. Otherwise the new
            // owner could momentarily hold the previous session's UUID while
            // acquiring the marker lock and replacing its contents.
            let _engine = lock_engine(engine)?;
            let mut marker = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(path)
                .map_err(|_| Error::EngineUnavailable)?;
            marker.try_lock().map_err(|_| Error::EngineUnavailable)?;
            marker
                .set_len(0)
                .and_then(|_| marker.write_all(proof.session.to_string().as_bytes()))
                .map_err(|_| Error::EngineUnavailable)?;
            self.launch_id = proof.engine_id(&self.authority);
            Ok(marker)
        }
    }

    impl Proof {
        pub(crate) fn current() -> Result<Self, Error> {
            if !cfg!(feature = "provider-runtime")
                || fs::read_to_string("/proc/self/cgroup").as_deref().ok()
                    != Some("0::/fixture/trusted\n")
            {
                return Err(Error::Unauthenticated);
            }
            Self::new(
                id(ALLOCATION)?,
                id("/bot-id")?,
                Self::live_session(Path::new(MARKER))?,
            )
        }

        fn live_session(path: &Path) -> Result<Uuid, Error> {
            let mut file = File::open(path).map_err(|_| Error::Unauthenticated)?;
            let mut bytes = [0; 36];
            file.read_exact(&mut bytes)
                .map_err(|_| Error::Unauthenticated)?;
            if file.metadata().map_err(|_| Error::Unauthenticated)?.len() != bytes.len() as u64
                || !matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock))
            {
                return Err(Error::Unauthenticated);
            }
            Uuid::try_parse_ascii(&bytes).map_err(|_| Error::Unauthenticated)
        }

        pub(crate) fn require_live(self) -> Result<(), Error> {
            self.check_current(Self::current()?)
        }
    }

    #[cfg(all(test, target_env = "gnu"))]
    mod tests;
}

#[cfg(test)]
mod tests;
