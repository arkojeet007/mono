// SPDX-License-Identifier: MPL-2.0

//! **The Bot service, on a thread of its own.**
//!
//! The roster's one way to the AI service's `/v1/ai/bots`. A command is
//! queued on a bounded channel and answered on another; the window thread
//! only ever `try_send`s and `try_recv`s, so a service that is slow or gone
//! costs it nothing.
//!
//! **First-party, and asking for exactly two scopes.** Bot reads need
//! `bots.manage`, which the gateway grants only to a caller the Agent vouches
//! for (`Client::connect_first_party`); `ai.chat` is the AI service's own.
//! Naming scopes filters rather than adds, so nothing else is held.
//!
//! **Never under test.** [`BotsLink::start`] answers `None` in this crate's
//! suite, so no test can dial the gateway of a Koru that is running on the
//! developer's machine; a test drives [`BotsLink::test_pair`] instead.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use koru_ai_core::ChatId;
use koru_ai_core::bots::{
    BOT_CHAT_PAGE_LIMIT, BOT_CREATION_PAGE_LIMIT, Bot, BotActivityPage, BotChatCursor,
    BotChatLabel, BotChatPage, BotCommand, BotCreation, BotCreationCursor, BotId, BotLifecycle,
    BotRequestId, BotResponse, BotTrashedChat, BotTrashedChatCursor,
};
use koru_store_core::ids::WorkspaceId;

/// Commands waiting for the thread. A roster asks one list at a time, so
/// this only has to absorb a refresh or two.
const COMMAND_CAPACITY: usize = 4;
/// Answers waiting for the window's next pass.
const ANSWER_CAPACITY: usize = 8;

/// The scopes the link asks for — and, because naming scopes filters rather
/// than adds, the only ones it holds.
pub(crate) const SCOPES: &[&str] = &["ai.chat", "bots.manage"];

#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(crate) mod profile;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct BotRoutineCounts {
    pub active: usize,
    pub paused: usize,
}

/// Active routine schedule snapshot used by the pure-local Pod overlap detector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PodRoutineRecord {
    pub schedule_id: koru_delegate_core::ScheduleId,
    pub name: String,
    pub recurrence: koru_recurrence::RecurrenceRule,
}

#[derive(Default)]
pub(crate) struct TabAppearances {
    pub rows: Vec<(ChatId, koru_workspace_host::settings::BotTabAppearance)>,
    pub failure: Option<Failure>,
}

pub(crate) enum Command {
    /// One metadata read for an older saved strip that only stored IDs.
    TabAppearances {
        workspace: WorkspaceId,
        tabs: Vec<(BotId, ChatId)>,
        reply: SyncSender<TabAppearances>,
    },
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    Profile {
        bot: BotId,
        reply: SyncSender<Option<profile::Details>>,
    },
    /// The requesting roster owns the receiver. Closing a workspace retires it.
    Room {
        command: Box<koru_api_client::bot_threads::Command>,
        reply: SyncSender<Result<ChatId, Failure>>,
    },
    /// **A seen-list call** (2026-11-25): the Bot's lists, one list's items,
    /// or the person's edit of one. Answered by `seq` with the owner's reply.
    Seen {
        seq: u64,
        bot: BotId,
        command: Box<koru_api_client::bot_routines::Command>,
    },
    CreateRoutine {
        bot: BotId,
        request: uuid::Uuid,
        command: Box<koru_api_client::bot_routines::Command>,
    },
    RoutineImportanceSupport {
        bot: BotId,
        reply: SyncSender<bool>,
    },
    RoutineStartup {
        bot: BotId,
        request: uuid::Uuid,
    },
    NativeRoutineControl {
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        command: koru_api_client::bot_routines::Command,
    },
    /// One native adapter control: `EditRoutine` or `UpdateRoutineAccess`, carrying
    /// the revision the pane read. Answered by `seq`, so an answer can only
    /// settle the control it is about.
    RoutineControl {
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        command: Box<BotCommand>,
    },
    ReadRoutineDetail {
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        native_before: Option<koru_api_client::bot_routines::Cursor>,
    },
    ReadRoutines {
        seq: u64,
        bot: BotId,
        after: Option<koru_delegate_core::ScheduleId>,
    },
    RoutineLabel {
        seq: u64,
        bot: BotId,
        chat: ChatId,
    },
    /// The Bots whose home is `workspace`, as the service lists them — and,
    /// as a second answer, its unfinished creations (S8).
    List {
        seq: u64,
        workspace: WorkspaceId,
    },
    /// One Bot, as the service holds it now: what a Bot tab's header says.
    Read {
        seq: u64,
        bot: BotId,
    },
    ReadLibrary {
        seq: u64,
        bot: BotId,
    },
    /// **A change a person asked for in a Bot's settings** (Bots P1.8 S5):
    /// an `Update`, `UpdateAccess`, `Pause` or `Resume` carrying the
    /// revision it read, or the `ReadOperation` that follows one until the
    /// owner says it is effective. Answered by its request's id, so a reply
    /// can only settle the change it is about. A creation rides it too (S8):
    /// `CreateBotWithRole`, `ReadBotCreation`, `RetryBotCreation` and
    /// `AbandonBotCreation`, each by the creation's request id and its
    /// reserved BotId, each answered with the creation's progress.
    Write {
        bot: BotId,
        request: BotRequestId,
        command: Box<BotCommand>,
    },
    /// **Whose conversation `chat` is** (Bots P1.8, B1): the owner's own
    /// read of the chat, whose `Chat.bot` labels a Bot's conversation for a
    /// caller that may open it. Only the label is kept.
    Label {
        chat: ChatId,
    },
    /// **One page of a Bot's conversations** (S8): `ListBotChats`, main
    /// first then newest, Trash left out; `cursor` is the previous page's.
    ListChats {
        view: Option<koru_ai_core::bots::threads::View>,
        seq: u64,
        bot: BotId,
        cursor: Option<BotChatCursor>,
        limit: u16,
    },
    /// **What a Bot has made** (2026-11-24): `ListBotArtifacts`, newest
    /// first, for the Bot panel's Artifacts.
    Artifacts {
        seq: u64,
        bot: BotId,
        limit: u16,
    },
    /// **The workspace's running and Needs-you Bot conversations** (S10):
    /// `ListActivity`, at most 200, for the roster's sub-rows.
    Activity {
        seq: u64,
        workspace: WorkspaceId,
    },
    /// **Whether every Bot is paused**: `ReadTeamPause`, for the
    /// roster's control. Answered by `seq`.
    TeamPause {
        seq: u64,
    },
    /// **Pause or resume every Bot**: `PauseTeam` or `ResumeTeam` at
    /// the revision the roster read. Answered by its request.
    SetTeamPause {
        change: super::team_pause::Change,
    },
    /// **The workspace's Bots in one lifecycle** (S14): `ListLifecycle`,
    /// the roster's Archived filter and the Trash's Bot rows. `Active` is
    /// never asked: the owner answers it `invalid_request`.
    Lifecycle {
        seq: u64,
        workspace: WorkspaceId,
        lifecycle: BotLifecycle,
    },
    /// **The workspace's Bot conversations and Rooms in Trash** (`ListTrashedBotChats`,
    /// every page up to four): each with the operation that hid it and which
    /// Restore brings it back — what a conversation's or Room's Restore names,
    /// after a restart too.
    TrashedChats {
        seq: u64,
        workspace: WorkspaceId,
    },
    /// A Room lifecycle write (`RestoreRoom` / `PurgeRoom`) sent from Trash,
    /// answered through [`Answer::RoomWrote`].
    WriteRoom {
        request: uuid::Uuid,
        command: Box<koru_api_client::bot_threads::Command>,
    },
    /// Read active and paused routine counts across multiple selected Bots.
    ReadBulkRoutines {
        seq: u64,
        bots: Vec<BotId>,
    },
    /// Enable or pause all switchable routines across multiple selected Bots.
    SetBotsRoutinesEnabled {
        seq: u64,
        bots: Vec<BotId>,
        enabled: bool,
    },
    /// Read enabled routine schedules across cloud-hosted Bots for local overlap detection.
    ReadPodRoutines {
        seq: u64,
        bots: Vec<BotId>,
    },
}

#[derive(Debug)]
pub(crate) enum Answer {
    Seen {
        seq: u64,
        bot: BotId,
        result: Result<koru_api_client::bot_routines::Response, super::routines::control::Refusal>,
    },
    CreatedRoutine {
        bot: BotId,
        request: uuid::Uuid,
        result: Result<koru_api_client::bot_routines::Response, super::routines::control::Refusal>,
    },
    RoutineStartup {
        bot: BotId,
        request: uuid::Uuid,
        result: Result<koru_api_client::bot_routines::Response, super::routines::control::Refusal>,
    },
    NativeRoutineControl {
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        result: Result<koru_api_client::bot_routines::Response, super::routines::control::Refusal>,
    },
    NativeRoutineDetail {
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        result: Result<koru_api_client::bot_routines::Snapshot, super::routines::ReadFailure>,
    },
    /// What the owner said to a [`Command::RoutineControl`]: its reply, or
    /// the refusal with the reasons it named (`details.reasons`).
    RoutineControl {
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        result: Result<BotResponse, super::routines::control::Refusal>,
    },
    Routines {
        seq: u64,
        bot: BotId,
        result:
            Result<koru_ai_core::bots::routines::BotRoutineListPage, super::routines::ReadFailure>,
    },
    RoutineLabel {
        seq: u64,
        bot: BotId,
        chat: ChatId,
        result: Result<Option<BotChatLabel>, Failure>,
    },
    Library {
        seq: u64,
        bot: BotId,
        result: Result<koru_ai_core::bots::library::BotLibraryView, Failure>,
    },
    Listed {
        seq: u64,
        workspace: WorkspaceId,
        result: Result<Vec<Bot>, Failure>,
    },
    Read {
        seq: u64,
        bot: BotId,
        result: Result<Bot, Failure>,
    },
    /// **Why the owner refused a [`Command::Write`] for its agent**: the
    /// refusal's `details.reason` (`koru_ai_wire::agent_readiness_reasons`,
    /// beside `agent_models_failed` or `runtime_unavailable`), sent just
    /// before that write's [`Answer::Wrote`] on the same channel, so whoever
    /// folds the refusal already knows why. A surface that does not care
    /// ignores it.
    Reason {
        bot: BotId,
        request: BotRequestId,
        reason: String,
    },
    /// What the owner said to a [`Command::Write`].
    Wrote {
        bot: BotId,
        request: BotRequestId,
        result: Result<BotResponse, Failure>,
    },
    /// What a [`Command::Label`] found: the Bot's label, or `None` for an
    /// ordinary chat.
    Labelled {
        chat: ChatId,
        result: Result<Option<BotChatLabel>, Failure>,
    },
    /// What a [`Command::ListChats`] answered.
    Chats {
        seq: u64,
        bot: BotId,
        result: Result<BotChatPage, Failure>,
    },
    /// What a [`Command::Artifacts`] answered.
    Artifacts {
        seq: u64,
        bot: BotId,
        result: Result<koru_ai_core::bots::BotArtifactPage, Failure>,
    },
    /// What a [`Command::Activity`] answered.
    Activity {
        seq: u64,
        workspace: WorkspaceId,
        result: Result<BotActivityPage, Failure>,
    },
    /// What a [`Command::TeamPause`] answered (`change` is `None`, by
    /// `seq`) or a [`Command::SetTeamPause`] (by its request).
    TeamPause {
        seq: u64,
        change: Option<BotRequestId>,
        result: Result<koru_ai_core::bots::TeamPauseView, Failure>,
    },
    /// What a [`Command::Lifecycle`] answered.
    Lifecycle {
        seq: u64,
        workspace: WorkspaceId,
        lifecycle: BotLifecycle,
        result: Result<Vec<Bot>, Failure>,
    },
    /// What a [`Command::TrashedChats`] answered.
    TrashedChats {
        seq: u64,
        workspace: WorkspaceId,
        result: Result<TrashedListing, Failure>,
    },
    /// What a [`Command::WriteRoom`] answered.
    RoomWrote {
        request: uuid::Uuid,
        result: Result<ChatId, Failure>,
    },
    /// What a [`Command::ReadBulkRoutines`] answered.
    BulkRoutines {
        seq: u64,
        result: Result<Vec<(BotId, BotRoutineCounts)>, Failure>,
    },
    /// What a [`Command::SetBotsRoutinesEnabled`] answered.
    BotsRoutinesToggled {
        seq: u64,
        bots: Vec<BotId>,
        enabled: bool,
        updated: usize,
        failed: usize,
        counts: Vec<(BotId, BotRoutineCounts)>,
    },
    /// What a [`Command::ReadPodRoutines`] answered. Per-bot failures never
    /// discard the rows collected for the remaining bots; `had_errors` asks
    /// the roster to retry after a brief backoff.
    PodRoutines {
        seq: u64,
        rows: Vec<(BotId, Vec<PodRoutineRecord>)>,
        had_errors: bool,
    },
    /// **A [`Command::List`]'s second answer** (S8): the workspace's
    /// unfinished creations (`ListBotCreations`, every page), oldest first.
    Creations {
        seq: u64,
        workspace: WorkspaceId,
        result: Result<Listing<BotCreation>, Failure>,
    },
}

/// Why the owner's answer is not what was asked for. Neither is *no Bots*:
/// the roster keeps what it showed and says the service is not answering.
///
/// **One classification, here** ([`Failure::of`]): every consumer reads a
/// lost answer the same way, so no write whose outcome is unknown can be
/// shown as not applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// **No answer says what happened**: nothing connected, the connection
    /// was lost, the service timed out waiting for its worker, a reply did
    /// not parse. A command may well have run; a read says which.
    Unanswered,
    /// The owner answered with a refusal, by its stable code: it did not do
    /// what was asked (a refusal is a transaction that did not commit).
    Refused(String),
}

/// **What the client said instead of an answer**: the stable code and
/// whether the client or the service marked it retryable
/// (`koru_ai_wire::Failure`, which this crate does not name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Said {
    pub code: String,
    pub retryable: bool,
}

impl Said {
    #[cfg(test)]
    pub(crate) fn new(code: &str, retryable: bool) -> Self {
        Self {
            code: code.to_owned(),
            retryable,
        }
    }
}

/// **Codes that leave the outcome unknown**, whatever their flag, from the
/// client (`koru_api_client`: `gateway_unavailable` for a lost connection or
/// discovery, `ai_unavailable` with no gateway session, `invalid_response`
/// for a reply that did not parse), the gateway (`ai_unavailable` with no AI
/// client or a lost task) and the AI worker (`ai_worker_timeout` when the
/// writer did not answer in time, `ai_unavailable` when it went away after
/// the command was queued, `deadline_exceeded`).
const UNANSWERED: &[&str] = &[
    "gateway_unavailable",
    "ai_unavailable",
    "ai_worker_timeout",
    "deadline_exceeded",
    "invalid_response",
];

/// The client's code for an error status whose body did not parse
/// (`koru_api_client::checked`): retryable for a 5xx, which says nothing of
/// what ran; not for a 4xx, which is a refusal.
const BODYLESS: &str = "gateway_failure";

/// **Refusals the owner marks retryable**: asking again soon may succeed,
/// so a surface waiting on a read keeps asking rather than stopping. From
/// the AI worker (`ai_worker_saturated`: its queue was full and the command
/// was never queued; `bot_failure`'s `workspace_unavailable`,
/// `storage_error` and `bot_operation_pending`; `folder_unavailable`) and
/// the Bot's execution owner (`bot_unavailable`).
const AGAIN: &[&str] = &[
    "ai_worker_saturated",
    "workspace_unavailable",
    "storage_error",
    "bot_operation_pending",
    "bot_unavailable",
    "folder_unavailable",
];

/// **The refusal of a window the Agent has not vouched for (yet)**: the AI
/// worker's `authorize` answers `forbidden` to a caller without the scope a
/// command needs. The link asks for `bots.manage` first-party; a hello with
/// no grant — the Agent refusing, or not ready to vouch, as it is for the
/// first connection after a start (`Refusal::Unverified` in its
/// `routing.log`) — is admitted with the ordinary scopes
/// (`koru_api_client::first_party_identity`), and every Bot command is then
/// answered `forbidden`. The link drops the client after any failure, so the
/// next command connects again and asks for a fresh grant.
const UNVOUCHED: &str = "forbidden";

/// **How long a read refused as unvouched is asked again** before the
/// surface stops and says the window has no access. A starting Koru vouches
/// within milliseconds (the second window run: granted 11 ms after the
/// first refusal); this is the readiness check's own bound
/// ([`super::catalog::CHECKING_LIMIT`]).
pub(crate) const UNVOUCHED_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

impl Failure {
    pub(crate) fn update_required(&self) -> bool {
        matches!(self, Self::Refused(code) if code == "schema_too_new")
    }

    /// **The one classification** of what the client said: an answer that
    /// leaves the outcome unknown is [`Failure::Unanswered`]; a named
    /// refusal keeps its code.
    pub(crate) fn of(said: Said) -> Self {
        let unknown = said.code.is_empty()
            || UNANSWERED.contains(&said.code.as_str())
            || (said.code == BODYLESS && said.retryable);
        if unknown {
            Self::Unanswered
        } else {
            Self::Refused(said.code)
        }
    }

    /// Whether asking again may get another answer: an unanswered one, or
    /// a refusal the owner marks retryable. A surface waiting on a read
    /// asks again on its clock; any other refusal is final.
    pub(crate) fn again(&self) -> bool {
        match self {
            Self::Unanswered => true,
            Self::Refused(code) => AGAIN.contains(&code.as_str()),
        }
    }

    /// **Refused because this window holds no `bots.manage`** ([`UNVOUCHED`]):
    /// a refusal — a write refused so did not run — but one a *read* asks
    /// again for a bounded while ([`Vouching`]), because right after a start
    /// it is the Agent not having vouched for the window yet.
    pub(crate) fn unvouched(&self) -> bool {
        matches!(self, Self::Refused(code) if code == UNVOUCHED)
    }

    /// The failure as the real link gives it for a lost connection, for a
    /// test standing in for the link.
    #[cfg(test)]
    pub(crate) fn lost() -> Self {
        Self::of(Said::new("gateway_unavailable", true))
    }

    /// The failure as the real link gives it for a window the Agent has not
    /// vouched for yet: the AI worker's `authorize` refusing a caller with
    /// no `bots.manage` (`forbidden`, not retryable).
    #[cfg(test)]
    pub(crate) fn unvouched_refusal() -> Self {
        Self::of(Said::new("forbidden", false))
    }

    /// The failure as the real link gives it for a worker that did not
    /// answer in time.
    #[cfg(test)]
    pub(crate) fn timed_out() -> Self {
        Self::of(Said::new("ai_worker_timeout", true))
    }

    /// The failure as the real link gives it for a command **turned away
    /// for now**: the AI worker's queue was full and it was never queued
    /// (`queue_failure` in `apps/koru-ai-server/src/worker.rs`, retryable).
    #[cfg(test)]
    pub(crate) fn turned_away() -> Self {
        Self::of(Said::new("ai_worker_saturated", true))
    }
}

/// **What a surface does with a failed read**, from [`Vouching::read_failed`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reread {
    /// Asking again may answer ([`Failure::again`]): on the surface's clock.
    Again,
    /// Refused as unvouched, within [`UNVOUCHED_LIMIT`]: asked again on the
    /// clock, and said as still loading — Koru AI *is* answering.
    Unvouched,
    /// Refused as unvouched past the limit: no more asking; the surface says
    /// this window was not given access, never that Koru AI is silent.
    Denied,
    /// A refusal that would only repeat.
    Final,
}

/// **Since when a surface's reads are refused as unvouched**: the bounded
/// time it asks again for ([`UNVOUCHED_LIMIT`]). Cleared by an answer, and
/// by the surface being hidden — shown again, it has the whole while again.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Vouching {
    since: Option<std::time::Instant>,
}

impl Vouching {
    /// **A read failed at `now`**: what the surface does next. The bound
    /// runs from the first unvouched refusal and is not reset by another
    /// failure in between — a lost connection while the Agent still has not
    /// vouched is the same wait.
    pub(crate) fn read_failed(&mut self, failure: &Failure, now: std::time::Instant) -> Reread {
        if !failure.unvouched() {
            return if failure.again() {
                Reread::Again
            } else {
                Reread::Final
            };
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) >= UNVOUCHED_LIMIT {
            Reread::Denied
        } else {
            Reread::Unvouched
        }
    }

    /// A read answered, or the surface was hidden: the next refusal starts
    /// a new while.
    pub(crate) fn reset(&mut self) {
        self.since = None;
    }

    /// The while began `ago`: a test standing in for the time passing.
    #[cfg(test)]
    pub(crate) fn age_for_test(&mut self, ago: std::time::Duration) {
        if let Some(since) = &mut self.since {
            *since = since.checked_sub(ago).unwrap_or(*since);
        }
    }
}

/// What the client said, as [`Said`].
fn said(code: String, retryable: bool) -> Said {
    Said { code, retryable }
}

pub(crate) struct BotsLink {
    commands: SyncSender<Command>,
    answers: Receiver<Answer>,
}

impl BotsLink {
    /// The link, with its thread dialling `root`'s gateway when the window
    /// was given `--root`. `None` under test, and when the thread cannot be
    /// spawned.
    pub(crate) fn start(root: Option<PathBuf>) -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let (commands, command_rx) = sync_channel(COMMAND_CAPACITY);
        let (answer_tx, answers) = sync_channel(ANSWER_CAPACITY);
        std::thread::Builder::new()
            .name("koru-bots-ui-client".into())
            .spawn(move || run(root, command_rx, answer_tx))
            .ok()?;
        Some(Self { commands, answers })
    }

    /// Queue `command`. `false` when the queue is full or the thread is
    /// gone; the caller keeps what it shows and may ask again later.
    pub(crate) fn send(&self, command: Command) -> bool {
        self.commands.try_send(command).is_ok()
    }

    /// Every answer that has arrived, oldest first. Never blocks.
    pub(crate) fn drain(&self) -> Vec<Answer> {
        let mut out = Vec::new();
        loop {
            match self.answers.try_recv() {
                Ok(answer) => out.push(answer),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return out,
            }
        }
    }

    /// A link with no thread behind it: the test holds the other ends.
    #[cfg(test)]
    pub(crate) fn test_pair() -> (Self, Receiver<Command>, SyncSender<Answer>) {
        let (commands, command_rx) = sync_channel(COMMAND_CAPACITY);
        let (answer_tx, answers) = sync_channel(ANSWER_CAPACITY);
        (Self { commands, answers }, command_rx, answer_tx)
    }
}

fn room_receipt(
    command: &koru_api_client::bot_threads::Command,
    response: koru_api_client::bot_threads::Response,
) -> Result<ChatId, Failure> {
    use koru_api_client::bot_threads::{Command, Response};
    if let Response::RoomChanged { request, room, .. } = &response {
        let expected = match command {
            Command::ArchiveRoom { id, thread, .. } => Some((id, thread, "archived")),
            Command::RestoreRoom { id, thread, .. } => Some((id, thread, "active")),
            Command::TrashRoom { id, thread, .. } => Some((id, thread, "trashed")),
            _ => None,
        };
        if let Some((id, thread, lifecycle)) = expected {
            return (id == request
                && thread.as_uuid() == room.thread
                && room.lifecycle == lifecycle)
                .then_some(*thread)
                .ok_or(Failure::Unanswered);
        }
    }
    match (command, response) {
        (
            Command::PurgeRoom { id, thread, .. },
            Response::RoomPurged {
                request,
                thread: purged,
                ..
            },
        ) if *id == request && *thread == purged => Ok(*thread),
        (
            Command::AddParticipant { id, thread, .. }
            | Command::Rename { id, thread, .. }
            | Command::RemoveRoomMember { id, thread, .. }
            | Command::SetRoomLead { id, thread, .. },
            Response::Changed { request, .. },
        ) if *id == request => Ok(*thread),
        (
            Command::CreateRoom {
                id,
                workspace,
                bots,
                lead,
                ..
            },
            Response::RoomChanged { request, room, .. },
        ) if *id == request
            && room.room.workspace_id == *workspace
            && room.lifecycle == "active"
            && !room.thread.is_nil()
            && room.room.lead_bot
                == lead.or_else(|| bots.first().copied()).map(|b| b.as_uuid())
            && room.room.participants.len() == bots.len()
            && bots.iter().all(|b| {
                room.room
                    .participants
                    .iter()
                    .any(|p| p.bot_id == b.as_uuid())
            }) =>
        {
            Ok(ChatId::from_uuid(room.thread))
        }
        _ => Err(Failure::Unanswered),
    }
}

/// The thread: connect when first asked, answer each command, drop the
/// client after a failure so the next command connects again.
fn run(root: Option<PathBuf>, commands: Receiver<Command>, answers: SyncSender<Answer>) {
    let mut client: Option<koru_api_client::Client> = None;
    while let Ok(command) = commands.recv() {
        match command {
            Command::TabAppearances {
                workspace,
                tabs,
                reply,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let appearances = client
                    .as_ref()
                    .map(|client| tab_appearances(client, workspace, tabs))
                    .unwrap_or_else(|| TabAppearances {
                        failure: Some(Failure::Unanswered),
                        ..Default::default()
                    });
                if appearances.failure.is_some() {
                    client = None;
                }
                let _ = reply.try_send(appearances);
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Command::Profile { bot, reply } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let details = client
                    .as_ref()
                    .and_then(|client| profile::details(client, root.as_deref(), bot));
                let _ = reply.send(details);
            }
            Command::Room { command, reply } => {
                if client.is_none() {
                    match connect_checked(root.as_deref()) {
                        Ok(connected) => client = Some(connected),
                        Err(error) => {
                            use koru_store_core::Code;
                            let reason = match error.code {
                                Code::Forbidden | Code::Unauthenticated => {
                                    Failure::Refused("forbidden".into())
                                }
                                Code::SchemaTooNew => Failure::Refused("schema_too_new".into()),
                                _ => Failure::Unanswered,
                            };
                            let _ = reply.try_send(Err(reason));
                            continue;
                        }
                    }
                }
                let result = match &client {
                    Some(connected) => connected
                        .ai()
                        .bot_thread(&command)
                        .map_err(|failure| Failure::of(said(failure.code, failure.retryable)))
                        .and_then(|response| room_receipt(&command, response)),
                    None => Err(Failure::Unanswered),
                };
                if result == Err(Failure::Unanswered) {
                    client = None;
                }
                let _ = reply.try_send(result);
            }
            Command::Seen { seq, bot, command } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => connected.ai().bot_routine(&command).map_err(|failure| {
                        super::routines::control::Refusal {
                            reasons: refusal_reasons(&failure.details),
                            failure: Failure::of(said(failure.code, failure.retryable)),
                        }
                    }),
                    None => Err(super::routines::control::Refusal::unanswered()),
                };
                if result
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.failure == Failure::Unanswered)
                {
                    client = None;
                }
                if answers.send(Answer::Seen { seq, bot, result }).is_err() {
                    return;
                }
            }
            Command::RoutineImportanceSupport { bot, reply } => {
                use koru_api_client::bot_routines as wire;
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let supported = client.as_ref().is_some_and(|c| {
                    matches!(
                        c.ai()
                            .bot_routine(&wire::Command::ImportanceSupport { bot }),
                        Ok(wire::Response::ImportanceSupport { supported: true })
                    )
                });
                let _ = reply.try_send(supported);
            }
            Command::RoutineStartup { bot, request } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => connected
                        .ai()
                        .bot_routine(&koru_api_client::bot_routines::Command::ClaimStartup {
                            id: request,
                            bot,
                        })
                        .map_err(|failure| super::routines::control::Refusal {
                            reasons: refusal_reasons(&failure.details),
                            failure: Failure::of(said(failure.code, failure.retryable)),
                        }),
                    None => Err(super::routines::control::Refusal::unanswered()),
                };
                if result
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.failure == Failure::Unanswered)
                {
                    client = None;
                }
                if answers
                    .send(Answer::RoutineStartup {
                        bot,
                        request,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::CreateRoutine {
                bot,
                request,
                command,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => connected.ai().bot_routine(&command).map_err(|failure| {
                        if let koru_api_client::bot_routines::Command::SetImportance { routine, .. } = command.as_ref() {
                            tracing::warn!(target: "koru_bots::queue", bot = %bot.as_uuid(),
                                %routine, %request, code = %failure.code, retryable = failure.retryable,
                                "routine owner refused priority change");
                        }
                        super::routines::control::Refusal {
                            reasons: refusal_reasons(&failure.details),
                            failure: Failure::of(said(failure.code, failure.retryable)),
                        }
                    }),
                    None => Err(super::routines::control::Refusal::unanswered()),
                };
                if result
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.failure == Failure::Unanswered)
                {
                    client = None;
                }
                if answers
                    .send(Answer::CreatedRoutine {
                        bot,
                        request,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::NativeRoutineControl {
                seq,
                bot,
                schedule,
                command,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => connected.ai().bot_routine(&command).map_err(|failure| {
                        super::routines::control::Refusal {
                            reasons: refusal_reasons(&failure.details),
                            failure: Failure::of(said(failure.code, failure.retryable)),
                        }
                    }),
                    None => Err(super::routines::control::Refusal::unanswered()),
                };
                if result
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.failure == Failure::Unanswered)
                {
                    client = None;
                }
                if answers
                    .send(Answer::NativeRoutineControl {
                        seq,
                        bot,
                        schedule,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::RoutineControl {
                seq,
                bot,
                schedule,
                command,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => connected.ai().bots(&command).map_err(|failure| {
                        super::routines::control::Refusal {
                            reasons: refusal_reasons(&failure.details),
                            failure: Failure::of(said(failure.code, failure.retryable)),
                        }
                    }),
                    None => Err(super::routines::control::Refusal::unanswered()),
                };
                if let Err(refusal) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(&refusal.failure),
                        "A Routine control was not applied"
                    );
                    // A refusal is an answer: only a lost one drops the client.
                    if refusal.failure == Failure::Unanswered {
                        client = None;
                    }
                }
                if answers
                    .send(Answer::RoutineControl {
                        seq,
                        bot,
                        schedule,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::ReadRoutineDetail {
                seq,
                bot,
                schedule,
                native_before,
            } => {
                let connection_failure = if client.is_none() {
                    match connect_checked(root.as_deref()) {
                        Ok(connected) => {
                            client = Some(connected);
                            None
                        }
                        Err(error) => Some(super::routines::connection_failure(error.code())),
                    }
                } else {
                    None
                };

                let result = if let Some(failure) = connection_failure {
                    Err(failure)
                } else {
                    client
                        .as_ref()
                        .ok_or(super::routines::ReadFailure::Other(Failure::Unanswered))
                        .and_then(|connected| {
                            connected
                                .ai()
                                .bot_routine(&koru_api_client::bot_routines::Command::History {
                                    bot,
                                    routine: schedule.as_uuid(),
                                    before: native_before,
                                })
                                .map_err(|e| {
                                    super::routines::ReadFailure::Other(Failure::of(said(
                                        e.code,
                                        e.retryable,
                                    )))
                                })
                                .and_then(|response| match response {
                                    koru_api_client::bot_routines::Response::History {
                                        snapshot,
                                    } => Ok(snapshot),
                                    _ => Err(super::routines::ReadFailure::Other(
                                        Failure::Unanswered,
                                    )),
                                })
                        })
                };
                if result.is_err() {
                    client = None;
                }
                if answers
                    .send(Answer::NativeRoutineDetail {
                        seq,
                        bot,
                        schedule,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
                continue;
            }
            Command::ReadRoutines { seq, bot, after } => {
                let connection_failure = if client.is_none() {
                    match connect_checked(root.as_deref()) {
                        Ok(connected) => {
                            client = Some(connected);
                            None
                        }
                        Err(error) => Some(super::routines::connection_failure(error.code())),
                    }
                } else {
                    None
                };
                let result = if let Some(failure) = connection_failure {
                    Err(failure)
                } else {
                    match &client {
                        Some(connected) => {
                            let asked = std::time::Instant::now();
                            let reply = connected.ai().bots(&BotCommand::ReadRoutines {
                                bot_id: bot,
                                after_schedule: after,
                                limit: 16,
                            });
                            // The service's own words before they are
                            // classified (2026-11-26): "unanswered" alone
                            // could not say which.
                            let elapsed_ms = asked.elapsed().as_millis() as u64;
                            match &reply {
                                Err(error) => tracing::warn!(
                                    target: "koru::bots",
                                    event = "routines.read_error",
                                    %bot,
                                    code = %error.code,
                                    message = %error.message,
                                    elapsed_ms,
                                ),
                                Ok(BotResponse::Routines { page }) => tracing::info!(
                                    target: "koru::bots",
                                    event = "routines.read",
                                    %bot,
                                    items = page.items.len(),
                                    elapsed_ms,
                                ),
                                Ok(_) => tracing::warn!(
                                    target: "koru::bots",
                                    event = "routines.read_other_reply",
                                    %bot,
                                    elapsed_ms,
                                ),
                            }
                            super::routines::listed(reply.map_err(|e| said(e.code, e.retryable)))
                        }
                        None => Err(super::routines::ReadFailure::Other(Failure::Unanswered)),
                    }
                };
                if let Err(failure) = &result {
                    // What a person sees as "Routines could not be read"
                    // (2026-11-26): the reason, so the log can say it.
                    tracing::warn!(
                        target: "koru::bots",
                        event = "routines.read_failed",
                        %bot,
                        failure = match failure {
                            super::routines::ReadFailure::TransportOnly => "transport_only",
                            super::routines::ReadFailure::Other(failure) => failure_code(failure),
                        },
                    );
                    client = None;
                }
                if answers.send(Answer::Routines { seq, bot, result }).is_err() {
                    return;
                }
            }
            Command::RoutineLabel { seq, bot, chat } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => labelled(
                        connected
                            .ai()
                            .read_chat(chat)
                            .map(|t| t.chat.bot)
                            .map_err(|e| said(e.code, e.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if result.is_err() {
                    client = None;
                }
                if answers
                    .send(Answer::RoutineLabel {
                        seq,
                        bot,
                        chat,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::List { seq, workspace } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    // The refusal's stable code is all that is kept of it.
                    Some(connected) => roster(connected, workspace, supports_scope(connected)),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "The Bot roster could not be listed"
                    );
                    client = None;
                }
                if answers
                    .send(Answer::Listed {
                        seq,
                        workspace,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
                // **Beside every list, its unfinished creations** (S8), so a
                // creation a restart interrupted is never invisible: the
                // same request's second answer.
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => creations(connected, workspace),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A workspace's unfinished Bot creations could not be listed"
                    );
                    client = None;
                }
                if answers
                    .send(Answer::Creations {
                        seq,
                        workspace,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::Read { seq, bot } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => read(
                        connected
                            .ai()
                            .bots(&BotCommand::Read { bot_id: bot })
                            .map_err(|failure| said(failure.code, failure.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A Bot could not be read"
                    );
                    client = None;
                }
                if answers.send(Answer::Read { seq, bot, result }).is_err() {
                    return;
                }
            }
            Command::ReadLibrary { seq, bot } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => match connected
                        .ai()
                        .bots(&BotCommand::ReadLibrary { bot_id: bot })
                    {
                        Ok(BotResponse::Library { library }) if library.bot_id == bot => {
                            Ok(library)
                        }
                        Ok(_) => Err(Failure::Unanswered),
                        Err(failure) => Err(Failure::of(said(failure.code, failure.retryable))),
                    },
                    None => Err(Failure::Unanswered),
                };
                if result.is_err() {
                    client = None;
                }
                if answers.send(Answer::Library { seq, bot, result }).is_err() {
                    return;
                }
            }
            Command::Write {
                bot,
                request,
                command,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let mut reason = None;
                let result = match &client {
                    Some(connected) => wrote(connected.ai().bots(&command).map_err(|failure| {
                        reason = refusal_reason(&failure.details);
                        said(failure.code, failure.retryable)
                    })),
                    None => Err(Failure::Unanswered),
                };
                if let (Some(reason), Err(Failure::Refused(_))) = (reason, &result)
                    && answers
                        .send(Answer::Reason {
                            bot,
                            request,
                            reason,
                        })
                        .is_err()
                {
                    return;
                }
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A Bot's settings change was not answered"
                    );
                    client = None;
                }
                if answers
                    .send(Answer::Wrote {
                        bot,
                        request,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::Label { chat } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    // The transcript is read and dropped here, on this
                    // thread: only its label reaches the window.
                    Some(connected) => labelled(
                        connected
                            .ai()
                            .read_chat(chat)
                            .map(|transcript| transcript.chat.bot)
                            .map_err(|failure| said(failure.code, failure.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A conversation's Bot label could not be read"
                    );
                    // A conversation that is not found is an answer, not a
                    // broken connection.
                    if !matches!(failure, Failure::Refused(code) if code == "not_found") {
                        client = None;
                    }
                }
                if answers.send(Answer::Labelled { chat, result }).is_err() {
                    return;
                }
            }
            Command::ListChats {
                view,
                seq,
                bot,
                cursor,
                limit,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => chats(
                        connected
                            .ai()
                            .bots(&BotCommand::ListBotChats {
                                view,
                                bot_id: bot,
                                cursor,
                                limit,
                            })
                            .map_err(|failure| said(failure.code, failure.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A Bot's conversations could not be listed"
                    );
                    client = None;
                }
                if answers.send(Answer::Chats { seq, bot, result }).is_err() {
                    return;
                }
            }
            Command::Artifacts { seq, bot, limit } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => match connected.ai().bots(&BotCommand::ListBotArtifacts {
                        bot_id: bot,
                        cursor: None,
                        limit,
                    }) {
                        Ok(BotResponse::Artifacts { page }) => Ok(page),
                        Ok(_) => Err(Failure::Unanswered),
                        Err(failure) => Err(Failure::of(said(failure.code, failure.retryable))),
                    },
                    None => Err(Failure::Unanswered),
                };
                if result.is_err() {
                    client = None;
                }
                if answers
                    .send(Answer::Artifacts { seq, bot, result })
                    .is_err()
                {
                    return;
                }
            }
            Command::Activity { seq, workspace } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => activities(connected, workspace, supports_scope(connected)),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "The Bots' activity could not be read"
                    );
                    client = None;
                }
                if answers
                    .send(Answer::Activity {
                        seq,
                        workspace,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::TeamPause { seq } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => team_pause(
                        connected
                            .ai()
                            .bots(&BotCommand::ReadTeamPause {})
                            .map_err(|failure| said(failure.code, failure.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if matches!(&result, Err(Failure::Unanswered)) {
                    client = None;
                }
                if answers
                    .send(Answer::TeamPause {
                        seq,
                        change: None,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::SetTeamPause { change } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let command = if change.paused {
                    BotCommand::PauseTeam {
                        request_id: change.request,
                        expected_team_revision: change.expected,
                    }
                } else {
                    BotCommand::ResumeTeam {
                        request_id: change.request,
                        expected_team_revision: change.expected,
                    }
                };
                let result = match &client {
                    Some(connected) => team_pause(
                        connected
                            .ai()
                            .bots(&command)
                            .map_err(|failure| said(failure.code, failure.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    // The code only: a team change names no Bot and no page.
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "Pausing or resuming all Bots was not answered as done"
                    );
                    if matches!(failure, Failure::Unanswered) {
                        client = None;
                    }
                }
                if answers
                    .send(Answer::TeamPause {
                        seq: 0,
                        change: Some(change.request),
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::Lifecycle {
                seq,
                workspace,
                lifecycle,
            } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    // The same reply shape as `List`: a list of Bots.
                    Some(connected) => listed(
                        connected
                            .ai()
                            .bots(&BotCommand::ListLifecycle {
                                include_global: supports_scope(connected),
                                workspace,
                                lifecycle,
                            })
                            .map_err(|failure| said(failure.code, failure.retryable)),
                    ),
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A Bot lifecycle filter could not be listed"
                    );
                    client = None;
                }
                if answers
                    .send(Answer::Lifecycle {
                        seq,
                        workspace,
                        lifecycle,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::TrashedChats { seq, workspace } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => {
                        let include_global = supports_scope(connected);
                        trashed_chats(|cursor| {
                            connected
                                .ai()
                                .bots(&BotCommand::ListTrashedBotChats {
                                    include_global,
                                    workspace,
                                    cursor,
                                    limit: BOT_CHAT_PAGE_LIMIT,
                                })
                                .map_err(|failure| said(failure.code, failure.retryable))
                        })
                    }
                    None => Err(Failure::Unanswered),
                };
                if let Err(failure) = &result {
                    tracing::info!(
                        target: "koru::bots",
                        failure = failure_code(failure),
                        "A workspace's Bot conversations in Trash could not be listed"
                    );
                    client = None;
                }
                if answers
                    .send(Answer::TrashedChats {
                        seq,
                        workspace,
                        result,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::WriteRoom { request, command } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => connected
                        .ai()
                        .bot_thread(&command)
                        .map_err(|failure| Failure::of(said(failure.code, failure.retryable)))
                        .and_then(|response| room_receipt(&command, response)),
                    None => Err(Failure::Unanswered),
                };
                if result == Err(Failure::Unanswered) {
                    client = None;
                }
                if answers.send(Answer::RoomWrote { request, result }).is_err() {
                    return;
                }
            }
            Command::ReadBulkRoutines { seq, bots } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let result = match &client {
                    Some(connected) => {
                        let mut counts = Vec::with_capacity(bots.len());
                        let mut failure = None;
                        for bot in bots {
                            match list_bot_routine_states(connected, bot) {
                                Ok(rows) => {
                                    let mut c = BotRoutineCounts::default();
                                    for (_, _, active) in rows {
                                        if active {
                                            c.active += 1;
                                        } else {
                                            c.paused += 1;
                                        }
                                    }
                                    counts.push((bot, c));
                                }
                                Err(Failure::Unanswered) => {
                                    failure = Some(Failure::Unanswered);
                                    break;
                                }
                                Err(Failure::Refused(_)) => {
                                    counts.push((bot, BotRoutineCounts::default()));
                                }
                            }
                        }
                        match failure {
                            Some(err) => Err(err),
                            None => Ok(counts),
                        }
                    }
                    None => Err(Failure::Unanswered),
                };
                if matches!(&result, Err(Failure::Unanswered)) {
                    client = None;
                }
                if answers.send(Answer::BulkRoutines { seq, result }).is_err() {
                    return;
                }
            }
            Command::SetBotsRoutinesEnabled { seq, bots, enabled } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let (mut updated, mut failed, mut counts) = (0usize, 0usize, Vec::new());
                match &client {
                    Some(connected) => {
                        let mut lost = false;
                        for &bot in &bots {
                            let rows = match list_bot_routine_states(connected, bot) {
                                Ok(rows) => rows,
                                Err(err) => {
                                    failed += 1;
                                    if err == Failure::Unanswered {
                                        lost = true;
                                        break;
                                    }
                                    continue;
                                }
                            };
                            let mut c = BotRoutineCounts::default();
                            for (schedule, revision, is_active) in rows {
                                if is_active == enabled {
                                    if is_active {
                                        c.active += 1;
                                    } else {
                                        c.paused += 1;
                                    }
                                    continue;
                                }
                                let command = koru_api_client::bot_routines::Command::Enable {
                                    id: uuid::Uuid::new_v4(),
                                    bot,
                                    routine: schedule.as_uuid(),
                                    revision,
                                    enabled,
                                };
                                match connected.ai().bot_routine(&command) {
                                    Ok(_) => {
                                        updated += 1;
                                        if enabled {
                                            c.active += 1;
                                        } else {
                                            c.paused += 1;
                                        }
                                    }
                                    Err(err) => {
                                        failed += 1;
                                        if is_active {
                                            c.active += 1;
                                        } else {
                                            c.paused += 1;
                                        }
                                        if Failure::of(said(err.code, err.retryable))
                                            == Failure::Unanswered
                                        {
                                            lost = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            counts.push((bot, c));
                            if lost {
                                break;
                            }
                        }
                        if lost {
                            client = None;
                        }
                    }
                    None => {
                        failed = 1;
                    }
                }
                if answers
                    .send(Answer::BotsRoutinesToggled {
                        seq,
                        bots,
                        enabled,
                        updated,
                        failed,
                        counts,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Command::ReadPodRoutines { seq, bots } => {
                if client.is_none() {
                    client = connect(root.as_deref());
                }
                let mut rows = Vec::with_capacity(bots.len());
                let mut had_errors = false;
                let mut reconnected = false;
                for bot in bots {
                    let Some(connected) = client.as_ref() else {
                        had_errors = true;
                        break;
                    };
                    match list_active_pod_routines(connected, bot) {
                        Ok(entries) => rows.push((bot, entries)),
                        Err(Failure::Refused(_)) => rows.push((bot, Vec::new())),
                        Err(Failure::Unanswered) => {
                            if !reconnected {
                                reconnected = true;
                                client = connect(root.as_deref());
                                if let Some(fresh) = client.as_ref() {
                                    match list_active_pod_routines(fresh, bot) {
                                        Ok(entries) => {
                                            rows.push((bot, entries));
                                            continue;
                                        }
                                        Err(Failure::Refused(_)) => {
                                            rows.push((bot, Vec::new()));
                                            continue;
                                        }
                                        Err(Failure::Unanswered) => {}
                                    }
                                }
                            }
                            had_errors = true;
                            if client.is_none() {
                                break;
                            }
                        }
                    }
                }
                if answers
                    .send(Answer::PodRoutines {
                        seq,
                        rows,
                        had_errors,
                    })
                    .is_err()
                {
                    return;
                }
            }
        }
    }
}

fn list_active_pod_routines(
    client: &koru_api_client::Client,
    bot_id: BotId,
) -> Result<Vec<PodRoutineRecord>, Failure> {
    use koru_ai_core::bots::routines::BotRoutineLiveObservation;
    use koru_delegate_schedule::ScheduleState;
    let mut after = None;
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for _ in 0..8 {
        let reply = client
            .ai()
            .bots(&BotCommand::ReadRoutines {
                bot_id,
                after_schedule: after,
                limit: 16,
            })
            .map_err(|failure| Failure::of(said(failure.code, failure.retryable)))?;
        let BotResponse::Routines { page } = reply else {
            return Err(Failure::Unanswered);
        };
        for item in page.items {
            if !seen.insert(item.schedule_id) {
                continue;
            }
            if let BotRoutineLiveObservation::Current {
                name,
                recurrence: Some(recurrence),
                state: ScheduleState::Active { .. },
                ..
            } = item.live
            {
                rows.push(PodRoutineRecord {
                    schedule_id: item.schedule_id,
                    name: name.as_str().to_owned(),
                    recurrence,
                });
            }
        }
        after = page.next_schedule;
        if after.is_none() {
            break;
        }
    }
    Ok(rows)
}

fn list_bot_routine_states(
    client: &koru_api_client::Client,
    bot_id: BotId,
) -> Result<Vec<(koru_delegate_core::ScheduleId, u32, bool)>, Failure> {
    use koru_ai_core::bots::routines::BotRoutineLiveObservation;
    use koru_delegate_schedule::ScheduleState;
    let mut after = None;
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for _ in 0..8 {
        let reply = client
            .ai()
            .bots(&BotCommand::ReadRoutines {
                bot_id,
                after_schedule: after,
                limit: 16,
            })
            .map_err(|failure| Failure::of(said(failure.code, failure.retryable)))?;
        let BotResponse::Routines { page } = reply else {
            return Err(Failure::Unanswered);
        };
        for item in page.items {
            if !seen.insert(item.schedule_id) {
                continue;
            }
            if let BotRoutineLiveObservation::Current {
                definition_revision,
                state,
                ..
            } = item.live
            {
                match state {
                    ScheduleState::Active { .. } => {
                        rows.push((item.schedule_id, definition_revision, true));
                    }
                    ScheduleState::Paused { .. } => {
                        rows.push((item.schedule_id, definition_revision, false));
                    }
                    _ => {}
                }
            }
        }
        after = page.next_schedule;
        if after.is_none() {
            break;
        }
    }
    Ok(rows)
}

pub(crate) fn chats(reply: Result<BotResponse, Said>) -> Result<BotChatPage, Failure> {
    match reply {
        Ok(BotResponse::Chats { page }) => Ok(page),
        Ok(_) => Err(Failure::Unanswered),
        Err(said) => Err(Failure::of(said)),
    }
}

/// The most pages of unfinished creations one listing reads: a person's
/// unfinished creations are a handful, and a page holds a hundred.
const CREATION_PAGES: usize = 4;

/// **What one bounded listing read**: the entries, and whether the owner
/// still had pages after the last one read — never a silent cut. A surface
/// that shows `items` says so when `more` is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listing<T> {
    pub items: Vec<T>,
    pub more: bool,
}

impl<T> Listing<T> {
    /// Everything the owner holds: nothing left unread.
    pub(crate) fn all(items: Vec<T>) -> Self {
        Self { items, more: false }
    }
}

/// **Every unfinished creation of a workspace**, oldest first, page after
/// page through `ask`, at most [`CREATION_PAGES`] of them: the list and
/// whether pages were left unread, or why not — never a list made up from
/// an answer to some other question.
pub(crate) fn unfinished(
    mut ask: impl FnMut(Option<BotCreationCursor>) -> Result<BotResponse, Said>,
) -> Result<Listing<BotCreation>, Failure> {
    let mut listing = Listing::all(Vec::new());
    let mut cursor = None;
    for page_read in 1..=CREATION_PAGES {
        match ask(cursor.take()) {
            Ok(BotResponse::Creations { page }) => {
                listing.items.extend(page.creations);
                match page.next_cursor {
                    Some(next) if page_read < CREATION_PAGES => cursor = Some(next),
                    Some(_) => listing.more = true,
                    None => break,
                }
            }
            Ok(_) => return Err(Failure::Unanswered),
            Err(said) => return Err(Failure::of(said)),
        }
    }
    Ok(listing)
}

/// **What one bounded Trash listing read**: trashed Bot conversations,
/// trashed Rooms in the same workspace, and whether more pages remain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrashedListing {
    pub items: Vec<BotTrashedChat>,
    pub rooms: Vec<koru_ai_core::bots::references::RoomThread>,
    pub more: bool,
}

impl TrashedListing {
    pub(crate) fn all(items: Vec<BotTrashedChat>) -> Self {
        Self {
            items,
            rooms: Vec::new(),
            more: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_rooms(
        items: Vec<BotTrashedChat>,
        rooms: Vec<koru_ai_core::bots::references::RoomThread>,
    ) -> Self {
        Self {
            items,
            rooms,
            more: false,
        }
    }
}

/// **Every Bot conversation and Room of a workspace in Trash**, page after page
/// through `ask`, at most [`CREATION_PAGES`] of them: the list and whether
/// pages were left unread, or why not.
pub(crate) fn trashed_chats(
    mut ask: impl FnMut(Option<BotTrashedChatCursor>) -> Result<BotResponse, Said>,
) -> Result<TrashedListing, Failure> {
    let mut listing = TrashedListing::all(Vec::new());
    let mut cursor = None;
    for page_read in 1..=CREATION_PAGES {
        match ask(cursor.take()) {
            Ok(BotResponse::TrashedChats { page }) => {
                listing.items.extend(page.chats);
                listing.rooms.extend(page.rooms);
                match page.next_cursor {
                    Some(next) if page_read < CREATION_PAGES => cursor = Some(next),
                    Some(_) => listing.more = true,
                    None => break,
                }
            }
            Ok(_) => return Err(Failure::Unanswered),
            Err(said) => return Err(Failure::of(said)),
        }
    }
    Ok(listing)
}

/// A `ListActivity` reply: the page, or why not.
pub(crate) fn activity(reply: Result<BotResponse, Said>) -> Result<BotActivityPage, Failure> {
    match reply {
        Ok(BotResponse::Activity { activity }) => Ok(activity),
        Ok(_) => Err(Failure::Unanswered),
        Err(said) => Err(Failure::of(said)),
    }
}

/// Fetch bounded transport pages on the reader. The tab must not silently lose
/// a request because it sorts after the first 200 activity targets.
fn activity_pages(
    mut ask: impl FnMut(
        Option<koru_ai_core::bots::BotActivityCursor>,
    ) -> Result<BotActivityPage, Failure>,
) -> Result<BotActivityPage, Failure> {
    let mut cursor = None;
    let mut entries = Vec::new();
    let mut rooms = Vec::new();
    loop {
        let page = ask(cursor)?;
        entries.extend(page.entries);
        rooms.extend(page.rooms);
        match page.next_cursor {
            Some(next) => {
                if cursor.is_some_and(|old: koru_ai_core::bots::BotActivityCursor| {
                    (next.bot, next.thread) <= (old.bot, old.thread)
                }) {
                    return Err(Failure::Unanswered);
                }
                cursor = Some(next);
            }
            None => {
                return Ok(BotActivityPage {
                    rooms,
                    entries,
                    truncated: page.truncated,
                    next_cursor: None,
                });
            }
        }
    }
}

/// A `ReadTeamPause`, `PauseTeam` or `ResumeTeam` reply: the team's state,
/// or why not. Never a state made up from another answer.
pub(crate) fn team_pause(
    reply: Result<BotResponse, Said>,
) -> Result<koru_ai_core::bots::TeamPauseView, Failure> {
    match reply {
        Ok(BotResponse::TeamPause { team }) => Ok(team),
        Ok(_) => Err(Failure::Unanswered),
        Err(said) => Err(Failure::of(said)),
    }
}

/// A `Label` reply: the label, `None` for an ordinary chat, or why not.
pub(crate) fn labelled(
    reply: Result<Option<BotChatLabel>, Said>,
) -> Result<Option<BotChatLabel>, Failure> {
    reply.map_err(Failure::of)
}

/// A settings change's reply, classified ([`Failure::of`]). What the reply
/// means is the settings' to read ([`super::settings`]).
pub(crate) fn wrote(reply: Result<BotResponse, Said>) -> Result<BotResponse, Failure> {
    reply.map_err(Failure::of)
}

/// A `Read` reply as a Bot tab reads it: the Bot, or why not — never a Bot
/// made up from an answer to some other question.
pub(crate) fn read(reply: Result<BotResponse, Said>) -> Result<Bot, Failure> {
    match reply {
        Ok(BotResponse::Bot { bot }) => Ok(bot),
        Ok(_) => Err(Failure::Unanswered),
        Err(said) => Err(Failure::of(said)),
    }
}

pub(crate) fn supports_scope(connected: &koru_api_client::Client) -> bool {
    connected.assignment_gateway_status().is_ok_and(|s| {
        s.capabilities
            .iter()
            .any(|c| c == koru_api_client::SCOPE_CAPABILITY)
    })
}

fn tab_appearances(
    client: &koru_api_client::Client,
    workspace: WorkspaceId,
    tabs: Vec<(BotId, ChatId)>,
) -> TabAppearances {
    use koru_ai_core::bots::references::{MAX_REFERENCE_TARGETS, ReferenceTarget};
    use koru_api_client::bot_threads::{Command, Response};
    use koru_workspace_host::settings::BotTabAppearance;

    let include_global = supports_scope(client);
    let bots = match roster(client, workspace, include_global) {
        Ok(bots) => bots,
        Err(failure) => {
            return TabAppearances {
                failure: Some(failure),
                ..Default::default()
            };
        }
    };
    let mut appearances = TabAppearances::default();
    let mut threads = Vec::new();
    for (id, chat) in tabs {
        let Some(bot) = bots.iter().find(|bot| bot.id == id) else {
            continue;
        };
        if chat == bot.main_chat {
            appearances.rows.push((
                chat,
                BotTabAppearance {
                    bot: id.as_uuid(),
                    avatar: bot.avatar(),
                    name: bot.config.name.clone(),
                    thread: None,
                },
            ));
        } else {
            threads.push((chat, bot));
        }
    }
    for batch in threads.chunks(MAX_REFERENCE_TARGETS) {
        let targets = batch
            .iter()
            .map(|(thread, _)| ReferenceTarget::Conversation { thread: *thread })
            .collect();
        let items = match client.ai().bot_thread(&Command::ReferenceSummaries {
            include_global,
            workspace: Some(workspace),
            targets,
        }) {
            Ok(Response::ReferenceSummaries { items, .. }) => items,
            Err(error) => {
                appearances.failure = Some(Failure::of(said(error.code, error.retryable)));
                break;
            }
            _ => break,
        };
        for &(chat, bot) in batch {
            let Some(thread) = items
                .iter()
                .find(|row| row.target.thread() == chat)
                .map(|row| row.title.as_str())
                .filter(|title| !title.trim().is_empty())
            else {
                continue;
            };
            appearances.rows.push((
                chat,
                BotTabAppearance {
                    bot: bot.id.as_uuid(),
                    name: bot.config.name.clone(),
                    avatar: bot.avatar(),
                    thread: Some(thread.to_owned()),
                },
            ));
        }
    }
    appearances
}

pub(crate) fn roster(
    connected: &koru_api_client::Client,
    workspace: WorkspaceId,
    include_global: bool,
) -> Result<Vec<Bot>, Failure> {
    listed(
        connected
            .ai()
            .bots(&BotCommand::List {
                include_global,
                workspace,
            })
            .map_err(|failure| said(failure.code, failure.retryable)),
    )
}

pub(crate) fn creations(
    connected: &koru_api_client::Client,
    workspace: WorkspaceId,
) -> Result<Listing<BotCreation>, Failure> {
    unfinished(|cursor| {
        connected
            .ai()
            .bots(&BotCommand::ListBotCreations {
                workspace,
                cursor,
                limit: BOT_CREATION_PAGE_LIMIT,
            })
            .map_err(|failure| said(failure.code, failure.retryable))
    })
}

pub(crate) fn activities(
    connected: &koru_api_client::Client,
    workspace: WorkspaceId,
    include_global: bool,
) -> Result<BotActivityPage, Failure> {
    activity_pages(|cursor| {
        activity(
            connected
                .ai()
                .bots(&BotCommand::ListActivity {
                    include_global,
                    workspace,
                    cursor,
                })
                .map_err(|failure| said(failure.code, failure.retryable)),
        )
    })
}

pub(crate) fn connect(root: Option<&std::path::Path>) -> Option<koru_api_client::Client> {
    connect_checked(root).ok()
}
pub(crate) fn connect_checked(
    root: Option<&std::path::Path>,
) -> Result<koru_api_client::Client, koru_store_core::Error> {
    let segment = koru_channel::segment();
    match root {
        Some(root) => koru_api_client::Client::connect_at_first_party(segment, root, SCOPES),
        None => koru_api_client::Client::connect_first_party(segment, SCOPES),
    }
}

/// A `List` reply as the roster reads it, the refusal reduced to its
/// stable code. Any other answer to a `List` is the service misbehaving,
/// which is not an empty roster either; nor is a refusal with no code.
pub(crate) fn listed(reply: Result<BotResponse, Said>) -> Result<Vec<Bot>, Failure> {
    match reply {
        Ok(BotResponse::List { bots }) => Ok(bots),
        Ok(_) => Err(Failure::Unanswered),
        Err(said) => Err(Failure::of(said)),
    }
}

/// **A refusal's `details.reason`**, when it carries one: the stable word
/// for why an agent cannot run (`koru_ai_wire::agent_readiness_reasons`).
pub(crate) fn refusal_reason(
    details: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Option<String> {
    details
        .get("reason")
        .and_then(serde_json::Value::as_str)
        .filter(|reason| !reason.is_empty())
        .map(str::to_owned)
}

/// Bounded readiness reasons returned alongside a refusal.
pub(crate) fn refusal_reasons(
    details: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<String> {
    details
        .get("reasons")
        .and_then(serde_json::Value::as_array)
        .map(|reasons| {
            reasons
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A content-free word for the log: the code, never the message.
fn failure_code(failure: &Failure) -> &str {
    match failure {
        Failure::Unanswered => "unanswered",
        Failure::Refused(code) => code,
    }
}

#[cfg(test)]
mod tests;
