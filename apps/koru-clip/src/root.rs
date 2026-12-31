// SPDX-License-Identifier: MPL-2.0

//! The one root this helper serves (D41).
//!
//! **Everything goes through it:** the Agent, the gateway, `ClipTarget`, the
//! identity, the logs and `doctor`. It is the channel's own, or the root the
//! generated launcher names in `KORU_ROOT` when a development build
//! registered under `KORU_CLIP_REGISTER=1`. A missing or invalid root stops
//! the helper with `koru_unavailable`; it never falls back to another Koru.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// The channel-level root: the directory product services are rooted at.
    pub path: PathBuf,
    /// Named by `KORU_ROOT`, rather than the channel's own.
    pub explicit: bool,
}

impl Root {
    /// `KORU_ROOT` if it is set, or the channel's own root.
    ///
    /// A `KORU_ROOT` that is relative, or not a directory, is no root: `None`.
    pub fn resolve(koru_root: Option<std::ffi::OsString>) -> Option<Self> {
        match koru_root {
            Some(value) => {
                let path = PathBuf::from(value);
                (path.is_absolute() && path.is_dir()).then_some(Self {
                    path,
                    explicit: true,
                })
            }
            None => koru_channel::channel_root().map(|path| Self {
                path,
                explicit: false,
            }),
        }
    }

    /// Where the Store keeps its data, and the logs with it, as `koru-mcp`.
    pub fn store(&self) -> PathBuf {
        koru_channel::store_root_under(&self.path)
    }

    /// The root to dial product services under: `Some` only for an explicit
    /// one, so the channel's own is dialled exactly as every other client
    /// dials it.
    pub fn explicit_path(&self) -> Option<&Path> {
        self.explicit.then_some(self.path.as_path())
    }
}

/// The Agent's endpoint, by **the Agent's own rule** (`koru_agent::endpoint`):
/// `for_service_channel_root` for an explicit root, `for_service` otherwise.
/// Never `for_service_root`, which treats a channel's `store` child as the
/// channel's own and so names a different endpoint (D41).
pub fn agent_endpoint(root: &Root) -> Result<koru_ipc::Endpoint, koru_ipc::IpcError> {
    let segment = koru_channel::segment();
    match root.explicit_path() {
        Some(path) => koru_ipc::Endpoint::for_service_channel_root(koru_ipc::AGENT, segment, path),
        None => koru_ipc::Endpoint::for_service(koru_ipc::AGENT, segment),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no Agent contacted: the names the helper computes for the
    /// channel's own root, its `store` child and an unrelated root equal the
    /// names the Agent's `endpoint()` computes for the same paths.
    #[test]
    fn the_agent_endpoint_is_the_agents_own_for_every_root() {
        let channel = koru_channel::channel_root().expect("this machine has a channel root");
        let unrelated = tempfile::tempdir().expect("temp root");
        for (path, explicit) in [
            (channel.clone(), false),
            (channel.clone(), true),
            (koru_channel::store_root_under(&channel), true),
            (unrelated.path().to_path_buf(), true),
        ] {
            let ours = agent_endpoint(&Root {
                path: path.clone(),
                explicit,
            })
            .unwrap();
            let paths = if explicit {
                koru_agent::Paths::for_root(path.clone())
            } else {
                koru_agent::Paths::for_channel(path.clone())
            };
            let agents = koru_agent::endpoint(&paths).unwrap();
            assert_eq!(
                ours.name(),
                agents.name(),
                "{} explicit={explicit}",
                path.display()
            );
        }
    }

    #[test]
    fn a_missing_or_relative_root_is_no_root() {
        assert_eq!(Root::resolve(Some("relative/root".into())), None);
        let gone = tempfile::tempdir().unwrap().path().join("not-there");
        assert_eq!(Root::resolve(Some(gone.into_os_string())), None);
        let here = tempfile::tempdir().unwrap();
        assert_eq!(
            Root::resolve(Some(here.path().as_os_str().to_owned())),
            Some(Root {
                path: here.path().to_path_buf(),
                explicit: true
            })
        );
    }
}
