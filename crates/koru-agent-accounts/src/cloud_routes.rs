// SPDX-License-Identifier: MPL-2.0
//! Admission shared by the Windows preview's Bot worker and desktop.
//! Discovery hints never substitute for the operator's authenticated proof.

use std::{
    fs,
    io::{self, Read},
    path::Path,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
    #[default]
    Absent,
    Single,
    Shared,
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
        Ok(Self::from_markers(host.as_deref(), shared.as_deref()))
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
            Self::Shared => 3,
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

/// The paired offline fixture is a separate computer with no live siblings.
/// Compare every pair, including siblings other than the requested Bot.
pub fn compatible(routes: &[Route], remote_limit: usize) -> bool {
    let Some(first) = routes.first() else {
        return true;
    };
    if routes.len() > 4 {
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
    routes.iter().enumerate().all(|(i, r)| {
        r.paired == first.paired
            && r.owner == first.owner
            && routes[..i].iter().all(|other| {
                r.bot != other.bot
                    && r.thread != other.thread
                    && r.port != other.port
                    && r.listener != other.listener
            })
    })
}

#[cfg(test)]
mod tests;
