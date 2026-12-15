// SPDX-License-Identifier: MPL-2.0
//! Placement hints for the Windows preview. The operator owns the association
//! between a Bot, its computer and its one-use viewer endpoint. Never select
//! an arbitrary ticket from the directory or carry its credentials into UI state.

use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    revision: blake3::Hash,
    listener: blake3::Hash,
    owner: Uuid,
    thread: Uuid,
    paired: bool,
    treg: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    // A successful setup acknowledgement can precede the directory event.
    // Setup still rescans before any viewer or return helper is invoked.
    Acknowledged,
    Held,
    Active(Stamp),
}

#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Routes {
    bots: BTreeMap<Uuid, State>,
}

impl Routes {
    fn observe(&mut self, bot: Uuid, bytes: &[u8]) {
        if let Some(existing) = self.bots.get_mut(&bot) {
            // A case-sensitive directory can contain aliases of the same
            // UUID. Neither one is authoritative, regardless of scan order.
            *existing = State::Held;
            return;
        }
        #[derive(serde::Deserialize)]
        struct Ticket<'a> {
            bot: Uuid,
            owner: Uuid,
            thread: Uuid,
            key: &'a str,
            port: u16,
            #[serde(default)]
            treg: bool,
        }
        let stamp = serde_json::from_slice::<Ticket>(bytes)
            .ok()
            .filter(|t| {
                bytes.len() <= 2048
                    && t.bot == bot
                    && !bot.is_nil()
                    && !t.owner.is_nil()
                    && !t.thread.is_nil()
                    && t.port != 0
                    && t.key.len() == 64
                    && t.key
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .map(|t| Stamp {
                revision: blake3::hash(bytes),
                listener: blake3::hash(t.key.as_bytes()),
                owner: t.owner,
                thread: t.thread,
                paired: t.key.starts_with("b11a0001"),
                treg: t.treg,
            });
        self.bots
            .insert(bot, stamp.map_or(State::Held, State::Active));
    }

    // Called from the directory watcher, the setup worker and the standalone
    // viewer's startup, never on a live window's event thread.
    pub(crate) fn read() -> std::io::Result<Self> {
        use std::{fs, io::Read};
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or(std::io::ErrorKind::NotFound)?;
        let mut routes = Self::default();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(bot) = name.to_str().and_then(ticket_id) else {
                continue;
            };
            let mut bytes = Vec::new();
            if fs::File::open(entry.path())
                .and_then(|f| f.take(2049).read_to_end(&mut bytes))
                .is_err()
            {
                bytes.clear();
            }
            routes.observe(bot, &bytes);
        }
        Ok(routes)
    }

    pub(crate) fn changed(&self, next: &Self) -> BTreeSet<Uuid> {
        self.bots
            .keys()
            .chain(next.bots.keys())
            .filter(|id| self.bots.get(id) != next.bots.get(id))
            .copied()
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bots.is_empty()
    }
    pub(crate) fn ids(&self) -> impl Iterator<Item = Uuid> + Clone + '_ {
        self.bots.keys().copied()
    }
    pub(crate) fn contains(&self, bot: Uuid) -> bool {
        self.bots.contains_key(&bot)
    }
    pub(crate) fn treg(&self, bot: Uuid) -> bool {
        matches!(self.bots.get(&bot), Some(State::Active(s)) if s.treg)
    }

    pub(crate) fn needs_retry(&self) -> bool {
        self.bots.values().any(|s| matches!(s, State::Held))
    }

    pub(crate) fn mark(&mut self, bot: Uuid, placed: bool) {
        if placed {
            self.bots.entry(bot).or_insert(State::Acknowledged);
        } else {
            self.bots.remove(&bot);
        }
    }

    pub(crate) fn can_view(&self, bot: Uuid) -> bool {
        let selected = match self.bots.get(&bot) {
            Some(State::Active(selected)) => selected,
            Some(State::Acknowledged) => return true,
            _ => return false,
        };
        self.bots.iter().all(|(id, other)| {
            *id == bot
                || matches!(other, State::Active(s) if s.paired
                        && selected.paired
                        && s.owner == selected.owner
                        && s.listener != selected.listener
                        && s.thread != selected.thread)
        })
    }

    // The offline paired computer is retired by its operator as a unit.
    // Never hand either Bot to a legacy singleton return helper.
    pub(crate) fn can_return(&self, bot: Uuid) -> bool {
        self.bots.len() == 1
            && matches!(
                self.bots.get(&bot),
                Some(State::Acknowledged | State::Active(Stamp { paired: false, .. }))
            )
    }

    pub(crate) fn legacy_viewer_allowed(&self) -> bool {
        self.bots.len() <= 1
            && self
                .bots
                .values()
                .all(|s| matches!(s, State::Active(t) if !t.paired))
    }
}

fn ticket_id(name: &str) -> Option<Uuid> {
    if name.len() != 40
        || !name.is_ascii()
        || !name[..3].eq_ignore_ascii_case("vm-")
        || !name[35..].eq_ignore_ascii_case(".json")
    {
        return None;
    }
    Uuid::parse_str(&name[3..35]).ok()
}

#[cfg(test)]
mod tests;
