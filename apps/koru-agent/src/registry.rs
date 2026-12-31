// SPDX-License-Identifier: MPL-2.0

//! Which shell is showing what, and which one an `Open` should go to.
//!
//! ## One entry per connection
//!
//! Not per process, and not per window. One `koru.exe` may hold several windows
//! and route between them internally — `View::open_search_target` already does
//! — and one machine may run several. **A connection is the only thing that is
//! exactly one shell's claim**, which is also why nothing here is keyed on a
//! pid: the pid is a capability for foregrounding, and on a platform that will
//! not report one it is simply absent.
//!
//! ## The agent owns the ordering
//!
//! A shell sends a bare `Active` and no time at all. The order is stamped here,
//! from one monotonic counter, on receipt.
//!
//! A shell-supplied timestamp would be several machines' clocks: they drift, a
//! laptop resumes with the wrong one, and a shell paused in a debugger reports a
//! time from before it was paused. The only order that can be trusted is the
//! order one process observed the messages in — which is this one.
//!
//! ## Disconnect is EOF, and nothing else
//!
//! No heartbeat and no liveness poll. A reader thread ending — clean close,
//! crash, or kill — removes the entry, which is the same argument the
//! rendezvous makes about liveness: you cannot read from a socket nobody is
//! holding. A stale entry would send an `Open` into a closed socket and lose it
//! silently, so a failed write removes the entry too and the routing decision is
//! made again.
//!
//! In memory only. Nothing that describes what is *running* belongs on a disk.

use std::collections::HashMap;
use std::time::Duration;

use koru_store_core::ids::{ProfileId, WorkspaceId};

/// Which connection an entry belongs to. Minted by the listener, one per
/// accepted socket, and never reused within a run.
#[derive(Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ConnectionId(pub u64);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Shell {
    pub connection: ConnectionId,
    /// What the operating system said, never what the message claimed. `None`
    /// where the platform will not say — the connection is still the identity,
    /// and only foregrounding degrades.
    pub pid: Option<u32>,
    pub profile: ProfileId,
    pub workspace: WorkspaceId,
    pub profile_name: String,
    pub workspace_name: String,
    /// When this connection was accepted, in the agent's own sequence.
    pub connected_seq: u64,
    /// When it last said `Active`. Zero means never.
    pub active_seq: u64,
    pub pinned: Vec<koru_agent_wire::SearchPin>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkspacePidMatch {
    None,
    Unique(ConnectionId),
    Ambiguous,
}

/// One unique open workspace as the agent tray presents it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OpenWorkspace {
    pub connection: ConnectionId,
    pub label: String,
}

pub struct Registry {
    entries: HashMap<ConnectionId, Shell>,
    /// One counter for both stamps, so an `Active` and a connection can always
    /// be ordered against each other.
    seq: u64,
    /// The workspace last in front, and the computer's since-start reading
    /// when it became so: what [`Self::clip_target`] answers. Refreshed after
    /// every change below, and **kept when the last window closes**: it is
    /// what was last in front, not what is running.
    front: Option<Front>,
    /// Whether `front` changed since [`Self::take_changed`] last asked.
    changed: bool,
    /// The since-start clock ([`crate::clip_record::since_start`]); a fake in
    /// tests.
    clock: fn() -> Option<Duration>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            seq: 0,
            front: None,
            changed: false,
            clock: crate::clip_record::since_start,
        }
    }
}

/// The workspace last brought to the front (web clipper TECHNICAL §10,
/// "Which workspace").
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Front {
    pub profile: ProfileId,
    pub workspace: WorkspaceId,
    pub workspace_name: String,
    /// The computer's time since it started, when this became the front.
    /// `None` when the clock could not be read, or a record had no reading.
    pub since_start: Option<Duration>,
}

/// The web clipper's answer: the workspace last brought to the front, and
/// how long it has been (web clipper TECHNICAL §10; D14).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ClipTarget {
    pub profile: ProfileId,
    pub workspace: WorkspaceId,
    pub workspace_name: String,
    pub settled_for: Duration,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry reading `clock` for the since-start time: for tests.
    pub fn with_clock(clock: fn() -> Option<Duration>) -> Self {
        Self {
            clock,
            ..Self::default()
        }
    }

    /// What was last in front before this Agent started, from its record.
    /// Any window that says what it shows takes over from it.
    pub fn remember(&mut self, front: Front) {
        if self.front.is_none() {
            self.front = Some(front);
        }
    }

    /// The front, once each time it changes: for the Agent to write down,
    /// off its loop.
    pub fn take_changed(&mut self) -> Option<Front> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        self.front.clone()
    }

    fn tick(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// A shell said `Hello`. Adds an entry, or **updates** the one this
    /// connection already has.
    ///
    /// A second `Hello` on one connection is not an error and not a second
    /// shell: a client that re-introduces itself has changed its mind about
    /// what it is showing, which is what `WorkspaceChanged` is for and what a
    /// repeated `Hello` amounts to.
    pub fn hello(
        &mut self,
        connection: ConnectionId,
        pid: Option<u32>,
        profile: ProfileId,
        workspace: WorkspaceId,
    ) {
        self.hello_named(connection, pid, profile, workspace, "", "");
    }

    pub fn hello_named(
        &mut self,
        connection: ConnectionId,
        pid: Option<u32>,
        profile: ProfileId,
        workspace: WorkspaceId,
        profile_name: &str,
        workspace_name: &str,
    ) {
        let connected_seq = match self.entries.get(&connection) {
            Some(existing) => existing.connected_seq,
            None => self.tick(),
        };
        let active_seq = self
            .entries
            .get(&connection)
            .map(|existing| existing.active_seq)
            .unwrap_or(0);
        let pinned = match self.entries.get(&connection) {
            Some(shell) => shell.pinned.clone(),
            None => Vec::new(),
        };
        self.entries.insert(
            connection,
            Shell {
                connection,
                pid,
                profile,
                workspace,
                profile_name: profile_name.to_owned(),
                workspace_name: workspace_name.to_owned(),
                connected_seq,
                active_seq,
                pinned,
            },
        );
        self.refresh_front();
    }

    pub fn set_pinned(
        &mut self,
        connection: ConnectionId,
        pinned: Vec<koru_agent_wire::SearchPin>,
    ) {
        if let Some(shell) = self.entries.get_mut(&connection) {
            shell.pinned = pinned;
        }
    }

    pub fn pinned_rows(
        &self,
    ) -> Vec<(
        String,
        koru_store_core::ids::DocumentId,
        koru_store_core::ids::WorkspaceId,
        bool,
    )> {
        let mut out = Vec::new();
        for shell in self.entries.values() {
            for pin in &shell.pinned {
                let Some(document) = koru_store_core::ids::DocumentId::parse(&pin.document) else {
                    continue;
                };
                let Some(workspace) = koru_store_core::ids::WorkspaceId::parse(&pin.workspace)
                else {
                    continue;
                };
                if out.iter().any(|(_, id, _, _)| *id == document) {
                    continue;
                }
                out.push((pin.title.clone(), document, workspace, pin.show_title));
            }
        }
        out
    }

    /// It is showing something else now. Silently ignored for a connection that
    /// never said `Hello` — a shell that skipped the introduction has told us
    /// nothing we can route on.
    pub fn workspace_changed(
        &mut self,
        connection: ConnectionId,
        profile: ProfileId,
        workspace: WorkspaceId,
    ) {
        self.workspace_changed_named(connection, profile, workspace, "", "");
    }

    pub fn workspace_changed_named(
        &mut self,
        connection: ConnectionId,
        profile: ProfileId,
        workspace: WorkspaceId,
        profile_name: &str,
        workspace_name: &str,
    ) {
        if let Some(shell) = self.entries.get_mut(&connection) {
            shell.profile = profile;
            shell.workspace = workspace;
            shell.profile_name = profile_name.to_owned();
            shell.workspace_name = workspace_name.to_owned();
        }
        self.refresh_front();
    }

    /// Attach the transport-authenticated pid when its accept event arrives.
    ///
    /// Ordinarily this precedes `Hello`; accepting either order makes the
    /// foreground capability robust to the rendezvous and reader threads
    /// reaching the event loop in the same scheduling slice.
    pub fn pid_arrived(&mut self, connection: ConnectionId, pid: Option<u32>) {
        if let Some(shell) = self.entries.get_mut(&connection) {
            shell.pid = pid;
        }
    }

    /// It was just brought to the front.
    pub fn active(&mut self, connection: ConnectionId) {
        let seq = self.tick();
        if let Some(shell) = self.entries.get_mut(&connection) {
            shell.active_seq = seq;
        }
        self.refresh_front();
    }

    /// The socket ended. Clean close, crash or kill — all the same.
    pub fn gone(&mut self, connection: ConnectionId) -> bool {
        let gone = self.entries.remove(&connection).is_some();
        self.refresh_front();
        gone
    }

    /// Take a new reading only when the workspace in front is a different
    /// one. Another window on the same workspace coming forward is not a
    /// change of destination, and a renamed workspace is the same one. With
    /// no window left, the last front stays.
    fn refresh_front(&mut self) {
        let Some((profile, workspace, name)) = self
            .most_recent()
            .map(|shell| (shell.profile, shell.workspace, shell.workspace_name.clone()))
        else {
            return;
        };
        match &mut self.front {
            Some(front) if (front.profile, front.workspace) == (profile, workspace) => {
                if !name.is_empty() && front.workspace_name != name {
                    front.workspace_name = name;
                    self.changed = true;
                }
            }
            _ => {
                self.front = Some(Front {
                    profile,
                    workspace,
                    workspace_name: name,
                    since_start: (self.clock)(),
                });
                self.changed = true;
            }
        }
    }

    /// Where a web clip would go: the workspace last in front, and for how
    /// long (TECHNICAL §10's table). From memory alone, so it is safe on the
    /// event loop. `None` when nothing has ever been in front.
    ///
    /// **Never longer than the truth:** a reading later than the clock now
    /// means the computer restarted since, and then the change is older than
    /// the computer's whole running time, which is the answer. No reading,
    /// or no clock, answers 0.
    pub fn clip_target(&self) -> Option<ClipTarget> {
        let front = self.front.as_ref()?;
        let settled_for = match (front.since_start, (self.clock)()) {
            (Some(then), Some(now)) if then <= now => now - then,
            (Some(_), Some(now)) => now,
            _ => Duration::ZERO,
        };
        Some(ClipTarget {
            profile: front.profile,
            workspace: front.workspace,
            workspace_name: front.workspace_name.clone(),
            settled_for,
        })
    }

    /// Registered workspace windows — the `Status.shells` count.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The shell that should be given a result in this workspace.
    ///
    /// **Highest `active_seq`, then highest `connected_seq`.** "The window I was
    /// just in" wins, which is the answer a person expects; the second key
    /// settles two windows that have never been focused, and ordering by pid
    /// would get it wrong after a restart because pids are reused.
    pub fn route(&self, profile: ProfileId, workspace: WorkspaceId) -> Option<&Shell> {
        self.entries
            .values()
            .filter(|shell| shell.profile == profile && shell.workspace == workspace)
            .max_by_key(|shell| (shell.active_seq, shell.connected_seq))
    }

    /// The most recently active shell holding any workspace of this profile.
    ///
    /// Used when a search result wants to *reuse* a window rather than open a
    /// second one: the shell switches workspace in place. Exact-workspace
    /// routing still wins when something already shows the target.
    pub fn route_profile(&self, profile: ProfileId) -> Option<&Shell> {
        self.entries
            .values()
            .filter(|shell| shell.profile == profile)
            .max_by_key(|shell| (shell.active_seq, shell.connected_seq))
    }

    pub fn shell(&self, connection: ConnectionId) -> Option<&Shell> {
        self.entries.get(&connection)
    }

    /// The authenticated Workspace process matching an OS foreground pid.
    /// Multiple windows claiming the same process fail closed.
    pub fn workspace_for_pid(&self, pid: u32) -> WorkspacePidMatch {
        let mut matching = self
            .entries
            .values()
            .filter(|shell| shell.pid == Some(pid))
            .map(|shell| shell.connection);
        let Some(first) = matching.next() else {
            return WorkspacePidMatch::None;
        };
        if matching.next().is_some() {
            WorkspacePidMatch::Ambiguous
        } else {
            WorkspacePidMatch::Unique(first)
        }
    }

    /// The Koru window the person used most recently, independent of profile
    /// or workspace. Used for an ask that names no destination of its own: a
    /// tray Agents row, or a chat to open as a tab.
    pub fn most_recent(&self) -> Option<&Shell> {
        self.shells()
            .into_iter()
            .max_by_key(|shell| (shell.active_seq, shell.connected_seq))
    }

    /// The open workspace rows for the agent tray, with duplicate windows on
    /// one workspace collapsed to the same winner used by result routing.
    pub fn open_workspaces(&self) -> Vec<OpenWorkspace> {
        let mut unique: HashMap<(ProfileId, WorkspaceId), &Shell> = HashMap::new();
        for shell in self.entries.values() {
            unique
                .entry((shell.profile, shell.workspace))
                .and_modify(|current| {
                    if (shell.active_seq, shell.connected_seq)
                        > (current.active_seq, current.connected_seq)
                    {
                        *current = shell;
                    }
                })
                .or_insert(shell);
        }
        let mut rows: Vec<_> = unique
            .into_values()
            .map(|shell| {
                let workspace = display_name(&shell.workspace_name, "Untitled workspace");
                let profile = display_name(&shell.profile_name, "Untitled profile");
                OpenWorkspace {
                    connection: shell.connection,
                    // The profile says which of two workspaces with one name
                    // this is. Where they are called the same it says nothing.
                    label: if workspace.to_lowercase() == profile.to_lowercase() {
                        workspace.to_owned()
                    } else {
                        format!("{workspace} · {profile}")
                    },
                }
            })
            .collect();
        rows.sort_by(|left, right| {
            left.label
                .to_lowercase()
                .cmp(&right.label.to_lowercase())
                .then_with(|| left.connection.cmp(&right.connection))
        });
        rows
    }

    /// Every shell, for a diagnostic. Ordered, so a log is comparable between
    /// runs rather than being whatever the hash map felt like.
    pub fn shells(&self) -> Vec<&Shell> {
        let mut all: Vec<&Shell> = self.entries.values().collect();
        all.sort_by_key(|shell| shell.connection);
        all
    }
}

fn display_name<'a>(name: &'a str, fallback: &'a str) -> &'a str {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests;
