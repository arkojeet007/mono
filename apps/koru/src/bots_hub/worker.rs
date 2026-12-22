// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::bots::link;
use koru_ai_core::{
    ChatId,
    bots::references::{MAX_REFERENCE_TARGETS, ReferenceSummary, ReferenceTarget, RoomThread},
};
use koru_api_client::{Client, QUEUE_CAPABILITY, THREADS_CAPABILITY, bot_routines};

pub(super) fn start() -> Option<mpsc::Sender<Command>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("bots-hub".into())
        .spawn(move || {
            run(rx, Gateway::default());
        })
        .ok()?;
    Some(tx)
}

pub(super) fn run(rx: mpsc::Receiver<Command>, mut reader: impl Reader) {
    let mut hub = BotsHub::default();
    let mut next = Instant::now();
    loop {
        let first = if !hub.awake() {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        } else {
            match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        };
        let mut due = first.is_none();
        for command in first.into_iter().chain(rx.try_iter()) {
            due |= hub.command(command);
        }
        if due || Instant::now() >= next {
            hub.tick(&mut reader);
            next = Instant::now() + Duration::from_secs(1);
        }
    }
}

#[derive(Default)]
struct Gateway {
    client: Option<Client>,
}

fn refused(code: &str) -> Problem {
    match code {
        "forbidden"
        | "unauthenticated"
        | "wrong_owner"
        | "not_allowed"
        | "access_denied"
        | "workspace_not_found"
        | "profile_not_found" => Problem::Denied,
        _ => Problem::Offline,
    }
}

impl From<link::Failure> for Problem {
    fn from(error: link::Failure) -> Self {
        match error {
            error if error.update_required() => Self::Update,
            link::Failure::Unanswered => Self::Offline,
            link::Failure::Refused(code) => refused(&code),
        }
    }
}

impl From<koru_store_core::Error> for Problem {
    fn from(error: koru_store_core::Error) -> Self {
        use koru_store_core::Code;
        match error.code {
            Code::SchemaTooNew => Self::Update,
            Code::Forbidden
            | Code::Unauthenticated
            | Code::WorkspaceNotFound
            | Code::ProfileNotFound => Self::Denied,
            _ => Self::Offline,
        }
    }
}

impl Gateway {
    fn with<T>(&mut self, read: impl FnOnce(&Client) -> Result<T, Problem>) -> Result<T, Problem> {
        let client = match self.client.take() {
            Some(client) => client,
            None => link::connect_checked(crate::search::gateway_root().as_deref())?,
        };
        let result = read(&client)?;
        self.client = Some(client);
        Ok(result)
    }
}

impl Clock {
    /// The service signal is workspace independent. The first Waiting page
    /// pins the membership tag for all pages and readers of this snapshot.
    pub(super) fn matches(&self, snapshot: &Snapshot, directory: bool) -> bool {
        let stamp = snapshot.waiting.as_ref().map(|p| p.stamp);
        self.features == snapshot.features
            && stamp.and_then(|s| s.membership).is_some() == self.features.scope
            && stamp.map(|s| Stamp {
                membership: None,
                ..s
            }) == self.stamp.filter(|_| self.supports_queue)
            && snapshot.progress.as_ref().map(|p| p.stamp) == stamp.filter(|_| directory)
    }
    pub(super) fn decode(
        boot: Option<&str>,
        revision: Option<u64>,
        capabilities: &[String],
    ) -> Result<Self, Problem> {
        let stamp = boot
            .and_then(|id| Uuid::parse_str(id).ok())
            .zip(revision)
            .map(|(engine_boot, assign_summary_rev)| Stamp {
                membership: None,
                engine_boot,
                assign_summary_rev,
            });
        let supports_queue = capabilities.iter().any(|name| name == QUEUE_CAPABILITY);
        if supports_queue && stamp.is_none() {
            // Never install an unstamped page from a service claiming paging support.
            return Err(Problem::Offline);
        }
        // Older services may omit both fields. The roster still makes its
        // ordinary read, which distinguishes old service from a lost worker.
        Ok(Self {
            stamp,
            supports_queue,
            supports_threads: capabilities.iter().any(|name| name == THREADS_CAPABILITY),
            features: Features {
                scope: supports_queue
                    && capabilities
                        .iter()
                        .any(|v| v == koru_api_client::SCOPE_CAPABILITY),
                create_room: capabilities
                    .iter()
                    .any(|name| name == koru_api_client::CREATE_ROOM_CAPABILITY),
                importance: capabilities
                    .iter()
                    .any(|name| name == koru_ai_core::bots::IMPORTANCE_CAPABILITY),
                history: capabilities
                    .iter()
                    .any(|name| name == koru_ai_core::bots::HISTORY_CAPABILITY),
            },
        })
    }
}

// Activity names idle Rooms only. A working Room can have one entry per
// member and no RoomActivity at all. Read the authorized workspace directory
// once per changed snapshot. RoomAvatar handles the lead-first ordering.
fn room_directory(
    client: &Client,
    workspace: Uuid,
    membership: Option<Uuid>,
) -> Result<Vec<koru_ai_core::bots::references::RoomThread>, Problem> {
    use koru_api_client::bot_threads::{Command, Response};
    room_pages(workspace, |after| {
        let Response::WorkspaceRooms {
            items,
            next,
            membership: actual,
        } = client
            .ai()
            .bot_thread(&Command::WorkspaceRooms {
                include_global: membership.is_some(),
                membership,
                workspace,
                after,
                limit: 100,
            })
            .map_err(|e| Problem::from(link::Failure::Refused(e.code)))?
        else {
            return Err(Problem::Offline);
        };
        if actual != membership {
            return Err(Problem::Offline);
        }
        Ok((items, next))
    })
}

// Ask only for Rooms, not every other thread in the workspace. Reuse the
// same stamped projection as thread lists, once per changed Hub snapshot.
// An old gateway without reply positions leaves the read filter neutral.
pub(super) fn room_replies(
    clock: Clock,
    rooms: &[RoomThread],
    mut read: impl FnMut(
        Vec<ReferenceTarget>,
    ) -> Result<(Option<Stamp>, Vec<ReferenceSummary>), Problem>,
) -> Result<Vec<(ChatId, u64)>, Problem> {
    if !clock.supports_threads || clock.stamp.is_none() {
        return Ok(vec![]);
    }
    let mut replies = Vec::with_capacity(rooms.len());
    for batch in rooms.chunks(MAX_REFERENCE_TARGETS) {
        let target = |r: &RoomThread| ReferenceTarget::Conversation {
            thread: ChatId::from_uuid(r.thread),
        };
        let (stamp, items) = read(batch.iter().map(target).collect())?;
        if stamp != clock.stamp || items.len() != batch.len() {
            return Err(Problem::Offline);
        }
        for (item, room) in items.into_iter().zip(batch) {
            if item.target != target(room) {
                return Err(Problem::Offline);
            }
            replies.push((
                item.target.thread(),
                item.newest_reply.map_or(0, |p| p.position),
            ));
        }
    }
    Ok(replies)
}

pub(super) fn room_pages(
    workspace: Uuid,
    mut read: impl FnMut(Option<Uuid>) -> Result<(Vec<RoomThread>, Option<Uuid>), Problem>,
) -> Result<Vec<RoomThread>, Problem> {
    let mut rooms = vec![];
    let mut after = None;
    loop {
        let (items, next) = read(after)?;
        let mut previous = after;
        for room in items {
            if room.room.workspace_id != workspace {
                return Err(Problem::Denied);
            }
            if Some(room.thread) <= previous {
                return Err(Problem::Offline);
            }
            previous = Some(room.thread);
            if matches!(room.lifecycle.as_str(), "active" | "archived") {
                rooms.push(room);
            }
        }
        if next.is_none() {
            return Ok(rooms);
        }
        if next != previous || next <= after {
            return Err(Problem::Offline);
        }
        after = next;
    }
}

impl Reader for Gateway {
    fn instruction_pages(
        &mut self,
        scope: Scope,
    ) -> Result<std::collections::HashSet<Uuid>, Problem> {
        self.with(|client| {
            Ok(instruction_pages(
                scope,
                &link::roster(client, scope.workspace, false)?,
            ))
        })
    }

    fn signal(&mut self) -> Result<Clock, Problem> {
        self.with(|client| {
            let status = client.assignment_gateway_status()?;
            Clock::decode(
                status.engine_boot.as_deref(),
                status.assign_summary_rev,
                &status.capabilities,
            )
        })
    }

    fn summary(
        &mut self,
        scope: Scope,
        clock: Clock,
        directory: bool,
    ) -> Result<Snapshot, Problem> {
        self.with(|client| {
            let workspace = scope.workspace;
            let include_global = clock.features.scope;
            let waiting = if clock.supports_queue {
                let request = queue::Waiting {
                    include_global,
                    workspace,
                    filter: None,
                    cursor: None,
                };
                let bot_routines::Response::Waiting { page } = client
                    .ai()
                    .bot_routine(&bot_routines::Command::Waiting(request))
                    .map_err(|e| Problem::from(link::Failure::Refused(e.code)))?
                else {
                    return Err(Problem::Offline);
                };
                Some(page)
            } else {
                None
            };
            let mut clock = clock;
            if let Some(page) = &waiting {
                clock.stamp = Some(page.stamp);
            }
            let bots = link::roster(client, workspace, include_global)?;
            let creations = link::creations(client, workspace)?;
            let activity = link::activities(client, workspace, include_global)?;
            // A pre-queue gateway may not know WorkspaceRooms. Never
            // reject a usable Bot list just because it has work in flight.
            // A newly created Room can have neither a message nor activity.
            let rooms = if !clock.features.create_room
                && activity.rooms.is_empty()
                && (!clock.supports_queue || activity.entries.is_empty())
            {
                vec![]
            } else {
                room_directory(
                    client,
                    workspace.as_uuid(),
                    clock.stamp.and_then(|s| s.membership),
                )?
            };
            // Archived rooms remain discoverable without contributing unread replies.
            let (rooms, archived_rooms): (Vec<_>, Vec<_>) =
                rooms.into_iter().partition(|r| r.lifecycle == "active");
            let room_replies = room_replies(clock, &rooms, |targets| {
                use koru_api_client::bot_threads::{Command, Response};
                let Response::ReferenceSummaries { stamp, items } = client
                    .ai()
                    .bot_thread(&Command::ReferenceSummaries {
                        include_global,
                        workspace: Some(workspace),
                        targets,
                    })
                    .map_err(|e| Problem::from(link::Failure::Refused(e.code)))?
                else {
                    return Err(Problem::Offline);
                };
                Ok((stamp, items))
            })?;
            let progress = if directory {
                use koru_ai_core::bots::threads::{Tab, Threads};
                use koru_api_client::bot_threads::{Command, Response};
                let Response::Threads { page } = client
                    .ai()
                    .bot_thread(&Command::Threads(Threads {
                        workspace,
                        include_global,
                        tab: Tab::InProgress,
                        search: String::new(),
                        cursor: None,
                    }))
                    .map_err(|e| Problem::from(link::Failure::Refused(e.code)))?
                else {
                    return Err(Problem::Offline);
                };
                Some(page)
            } else {
                None
            };
            Ok(Snapshot {
                progress,
                features: clock.features,
                bots,
                activity,
                rooms,
                archived_rooms,
                room_replies,
                creations,
                waiting,
            })
        })
    }

    fn marks(&mut self, ask: queue::Marks) -> Result<queue::MarksPage, Problem> {
        self.with(|client| {
            match client
                .ai()
                .bot_routine(&bot_routines::Command::Marks(ask))
                .map_err(|e| Problem::from(link::Failure::Refused(e.code)))?
            {
                bot_routines::Response::Marks { page } => Ok(page),
                _ => Err(Problem::Offline),
            }
        })
    }
}
