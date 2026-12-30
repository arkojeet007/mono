// SPDX-License-Identifier: MPL-2.0
//! Admission shared by the Windows preview's Bot worker and desktop.
//! Discovery hints never substitute for the operator's authenticated proof.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const SHARED_BOTS: usize = 5;
pub const SHARED_DESKTOPS: usize = 3;
pub const MAX_ROUTES: usize = SHARED_BOTS + 1; // One independent local VM.

/// Directory holding cloud Bot placement tickets (`vm-<bot>.json`), per-bot
/// locks (`vm-<bot>.lock`, `vm-<bot>.operator`), and `placement.lock`.
pub fn state_dir(root: &Path) -> PathBuf {
    root.join("bots").join("cloud")
}

/// Directory holding durable Routine handoff records (`<bot_uuid>.json` and
/// `<bot_uuid>.pending`).
pub fn handoffs_dir(root: &Path) -> PathBuf {
    root.join("bots").join("handoffs")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
    #[default]
    Absent,
    Single,
    Shared,
    /// Account grants are capacity-checked per Pod by Compute.
    Pool,
    Invalid,
}

impl Host {
    pub fn read(dir: &Path) -> io::Result<Self> {
        fn marker(path: &Path) -> io::Result<Option<Vec<u8>>> {
            match fs::symlink_metadata(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
                Ok(m) if !m.is_file() => return Ok(Some(Vec::new())),
                Ok(_) => {}
            }
            let mut bytes = Vec::new();
            fs::File::open(path)?.take(65).read_to_end(&mut bytes)?;
            Ok(Some(bytes))
        }
        let host = marker(&dir.join("agent37.host"))?;
        let shared = marker(&dir.join("agent37.shared"))?;
        let mode = Self::from_markers(host.as_deref(), shared.as_deref());
        if let Some(pool) = marker(&dir.join("agent37.pool"))? {
            return Ok(
                if mode == Self::Shared
                    && host.as_ref() == Some(&pool)
                    && marker(&dir.join("agent37.light"))?.as_ref() == Some(&pool)
                    && !dir.join("agent37-host.json").try_exists()?
                    && !dir.join("agent37-pilot.json").try_exists()?
                    && !dir.join("agent37.independent").try_exists()?
                {
                    Self::Pool
                } else {
                    Self::Invalid
                },
            );
        }
        Ok(mode)
    }

    /// Native Pool mode requires no `agent37.*` markers on disk. Returns
    /// `Host::Pool` when `Host::read(dir)?` finds no legacy markers, while
    /// still reporting `Host::Invalid` if corrupted or conflicting legacy
    /// markers are present.
    pub fn read_or_pool(dir: &Path) -> io::Result<Self> {
        Ok(match Self::read(dir)? {
            Self::Absent => Self::Pool,
            other => other,
        })
    }

    fn from_markers(host: Option<&[u8]>, shared: Option<&[u8]>) -> Self {
        match (host, shared) {
            (None, None) => Self::Absent,
            (Some(pin), mode)
                if pin.len() == 64
                    && pin
                        .iter()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) =>
            {
                match mode {
                    None => Self::Single,
                    Some(other) if other == pin => Self::Shared,
                    _ => Self::Invalid,
                }
            }
            _ => Self::Invalid,
        }
    }

    pub fn remote_limit(self) -> usize {
        match self {
            Self::Shared => SHARED_BOTS,
            Self::Pool => usize::MAX,
            Self::Single => 1,
            Self::Absent | Self::Invalid => 0,
        }
    }
}

/// Only a digest of the per-Bot key crosses into the UI's routing state.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub bot: Uuid,
    pub owner: Uuid,
    pub thread: Uuid,
    pub listener: [u8; 32],
    pub port: u16,
    pub remote: bool,
    pub paired: bool,
}

impl Route {
    /// An in-flight shared move counts toward admission but has no listener.
    /// Only sibling checks may use this hint. A worker still needs a full
    /// ticket and a successful handshake for its own Bot.
    pub fn starting(bot: Uuid, bytes: &[u8]) -> Option<Self> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Starting<'a> {
            state: &'a str,
            remote: bool,
            owner: Uuid,
            bot: Uuid,
            thread: Uuid,
        }
        if bytes.len() > 2048 {
            return None;
        }
        let s: Starting = serde_json::from_slice(bytes).ok()?;
        (s.state == "starting"
            && s.remote
            && bot == s.bot
            && !bot.is_nil()
            && !s.owner.is_nil()
            && !s.thread.is_nil())
        .then_some(Self {
            bot,
            owner: s.owner,
            thread: s.thread,
            remote: true,
            paired: false,
            port: 0,
            listener: [0; 32],
        })
    }
}

/// The paired offline fixture is a separate computer with no live siblings.
/// Compare every pair, including siblings other than the requested Bot.
pub fn compatible(routes: &[Route], remote_limit: usize) -> bool {
    let Some(first) = routes.first() else {
        return true;
    };
    if remote_limit != Host::Pool.remote_limit() && routes.len() > MAX_ROUTES {
        return false;
    }
    let remotes = routes.iter().filter(|r| r.remote).count();
    if first.paired {
        if routes.len() > 2 || remotes != 0 {
            return false;
        }
    } else if remotes > remote_limit || routes.len() - remotes > 1 {
        return false;
    }
    let mut bots = std::collections::HashSet::new();
    let mut threads = std::collections::HashSet::new();
    let mut ports = std::collections::HashSet::new();
    let mut listeners = std::collections::HashSet::new();
    routes.iter().all(|r| {
        r.paired == first.paired
            && (r.port != 0
                || (remote_limit >= SHARED_BOTS && r.remote && !r.paired && r.listener == [0; 32]))
            && r.owner == first.owner
            && bots.insert(r.bot)
            && threads.insert(r.thread)
            && (r.port == 0 || (ports.insert(r.port) && listeners.insert(r.listener)))
    })
}

#[cfg(test)]
mod tests;
