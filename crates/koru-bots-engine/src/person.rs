// SPDX-License-Identifier: MPL-2.0
//! Person commands after gateway authentication. This core owns no Store,
//! process or network. The gateway vouches current owner and page placement;
//! neither identity nor workspace authority is read from a public body.
mod branches;
mod cards;
pub(crate) mod change;
mod lifecycle_ops;
mod lists;
pub use lists::{Artifact, ArtifactCursor, ArtifactPage};
pub(crate) mod purge;
pub use purge::{Purge, Purged};

/// The exact state the person confirmed. Restoring and trashing the
/// same Room again always invalidates the previous confirmation.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RoomConfirmation {
    pub revision: u64,
    pub source: Uuid,
}
pub(crate) mod queue;
mod read;
mod summary;
mod threads;
pub use crate::membership::ProfileWorkspaces;
pub use threads::RankedConversations;

use crate::{
    Database, Error,
    configuration::Configuration,
    messages::{self, Person, Receipt},
};
use koru_delegate_core::CapturedBotPolicy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub const MAX_COMMAND_BYTES: usize = crate::limits::MAX_PAYLOAD_BYTES / 2;

#[derive(Clone, Serialize, Deserialize)]
pub struct Request {
    /// Supplied only by the authenticated gateway on opted-in reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileWorkspaces>,
    pub owner: String,
    pub sender: String,
    pub command: Command,
}
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PersonRequest(<redacted>)")
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Reply(pub Value);
impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PersonReply(<redacted>)")
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Command {
    AddParticipant {
        id: Uuid,
        thread: Uuid,
        bot: Uuid,
    },
    RemoveRoomMember {
        id: Uuid,
        thread: Uuid,
        bot: Uuid,
    },
    SetRoomLead {
        id: Uuid,
        thread: Uuid,
        bot: Uuid,
    },
    ContinueRoom {
        id: Uuid,
        thread: Uuid,
        /// Exact head obligation of the pause the person reviewed.
        target: Uuid,
    },
    StopRoom {
        id: Uuid,
        thread: Uuid,
        /// Active turn, or front autonomous obligation when no turn is live.
        target: Uuid,
    },
    PrepareAssignment {
        id: Uuid,
        assignees: Vec<Uuid>,
        entity: koru_ai_core::bots::assignment::EntityOrigin,
    },
    CancelPreparedAssignment {
        thread: Uuid,
    },
    Assign {
        request: messages::assignment::Assignment,
    },
    ReconcileOriginLink {
        thread: Uuid,
        observed_present: bool,
        store_doc_rev: u64,
    },
    SkipRoutineReview {
        id: Uuid,
        bot: Uuid,
        occurrence: Uuid,
        /// OK rather than Skip: handled, nothing to do.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        done: bool,
    },
    /// Only legacy calls use a timestamp. A sequence names the latest
    /// main-chat reference counted when the menu opened.
    ClearRoutineReviews {
        id: Uuid,
        bot: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        through_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        through_sequence: Option<u64>,
    },
    /// **Delete a Bot in Trash forever** (2026-11-24): see `purge`.
    PurgeBot {
        id: Uuid,
        bot: Uuid,
    },
    /// **The person's edit of a seen list** (2026-11-25): what they removed
    /// goes, what they added counts as seen.
    EditSeen {
        id: Uuid,
        bot: Uuid,
        list: String,
        #[serde(default)]
        add: Vec<String>,
        #[serde(default)]
        remove: Vec<String>,
    },
    /// Delete one of a Bot's conversations in Trash forever.
    PurgeThread {
        id: Uuid,
        bot: Option<Uuid>,
        thread: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<RoomConfirmation>,
    },
    ClaimRoutineStartup {
        id: Uuid,
        bot: Uuid,
    },
    Routine {
        id: Uuid,
        action: crate::routines::Change,
    },
    Read {
        query: Query,
    },
    Change {
        id: Uuid,
        action: Change,
    },
    Send {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_card: Option<koru_ai_core::bots::queue::CardSource>,
        envelope: messages::Envelope,
    },
    Answer {
        id: Uuid,
        question: Uuid,
        answer: crate::questions::Answer,
    },
    Stop {
        id: Uuid,
        turn: messages::Turn,
    },
    Continue {
        id: Uuid,
        thread: Uuid,
        operations: Vec<crate::operations::Key>,
    },
    Observe {
        thread: Uuid,
        boot: Option<Uuid>,
        after: u64,
    },
}
impl Command {
    pub fn purge(&self) -> Option<Purge> {
        match *self {
            Self::PurgeBot { id, bot } => Some(Purge::Bot { id, bot }),
            Self::PurgeThread {
                id,
                bot,
                thread,
                room,
            } => Some(Purge::Thread {
                id,
                bot,
                thread,
                room,
            }),
            _ => None,
        }
    }

    pub fn changes(&self) -> bool {
        !matches!(self, Self::Read { .. } | Self::Observe { .. })
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Query {
    Waiting(koru_ai_core::bots::queue::Waiting),
    WaitingCards(koru_ai_core::bots::queue::WaitingCards),
    Marks(koru_ai_core::bots::queue::Marks),
    Handled(koru_ai_core::bots::queue::Handled),
    HistoryDays(koru_ai_core::bots::queue::HistoryDays),
    MetricsOverview(koru_ai_core::bots::MetricsRequest),
    MetricsBotsPage(koru_ai_core::bots::MetricsPageRequest),
    MetricsRoutinesPage(koru_ai_core::bots::MetricsPageRequest),
    MetricsLive(koru_ai_core::bots::MetricsLiveRequest),
    AssignmentOrigins {
        workspace_id: Uuid,
        document_id: Uuid,
        after: Option<koru_ai_core::bots::assignment::OriginCursor>,
    },
    AssignmentReceipt {
        request: messages::assignment::Assignment,
    },
    WorkspaceThreads(koru_ai_core::bots::threads::Threads),
    RankedConversations {
        bot: Uuid,
        limit: u16,
        view: koru_ai_core::bots::threads::View,
    },
    ThreadSummaries {
        workspace: koru_ai_core::WorkspaceId,
        targets: Vec<crate::references::ReferenceTarget>,
    },
    ReferenceSummaries {
        targets: Vec<crate::references::ReferenceTarget>,
    },
    ThreadArtifacts {
        thread: Uuid,
        before: Option<crate::references::ArtifactCursor>,
        limit: u32,
    },
    /// The Bot's seen lists, with their counts (2026-11-25).
    SeenLists {
        bot: Uuid,
    },
    /// Every item of one of the Bot's seen lists, oldest first.
    SeenItems {
        bot: Uuid,
        list: String,
    },
    /// Bounded lexicographic page of one seen list with optional literal prefix
    /// and `after` cursor, matching the Bot `list_seen` contract.
    SeenPage {
        bot: Uuid,
        list: String,
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        after: Option<String>,
    },
    /// What the Bot has made, newest first (2026-11-24).
    Artifacts {
        bot: Uuid,
        before: Option<ArtifactCursor>,
        limit: u16,
    },
    RoutineReviews {
        bot: Uuid,
        before: Option<crate::routines::review::Cursor>,
        /// Only what this Routine left (2026-11-24).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine: Option<Uuid>,
        /// Only this assignment's blocked items, before the queue page limit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<Uuid>,
    },
    RoutineReview {
        bot: Uuid,
        occurrence: Uuid,
        offset: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_card: bool,
    },
    RoutineCreation {
        bot: Uuid,
        request: Uuid,
    },
    RoutineReceipt {
        id: Uuid,
        action: crate::routines::Change,
    },
    Routines {
        bot: Uuid,
        after: Option<Uuid>,
        limit: u8,
    },
    Routine {
        bot: Uuid,
        routine: Uuid,
        before: Option<crate::routines::Cursor>,
        limit: u8,
    },
    Cards {
        thread: Uuid,
        after: Option<Uuid>,
    },
    OperationAttention {
        thread: Uuid,
        after: Option<crate::operations::AttentionCursor>,
    },
    RecentHistory {
        thread: Uuid,
        before: Option<u64>,
    },
    ConversationSettings {
        bot: Uuid,
        thread: Uuid,
    },
    /// Where a conversation stands for a handoff to another agent
    /// (2026-12-01).
    Handoff {
        bot: Uuid,
        thread: Uuid,
    },
    /// The conversation so far, for a handoff's file (2026-12-01).
    HandoffTranscript {
        bot: Uuid,
        thread: Uuid,
    },
    ChangeReceipt {
        id: Uuid,
        action: Change,
    },
    /// Recover a lost reply without submitting a second deletion.
    PurgeReceipt {
        purge: Purge,
    },
    ControlReceipt {
        bot: Uuid,
        request: Uuid,
    },
    Bot {
        bot: Uuid,
    },
    Bots {
        workspace: Uuid,
        after: Option<Uuid>,
        lifecycle: Lifecycle,
    },
    Threads {
        bot: Uuid,
        after: Option<Uuid>,
        lifecycle: Lifecycle,
    },
    Conversations {
        bot: Uuid,
        after: Option<ConversationCursor>,
        limit: u16,
    },
    WorkspaceRooms {
        workspace: Uuid,
        after: Option<Uuid>,
        limit: u16,
    },
    TrashedConversations {
        workspace: Uuid,
        after: Option<Uuid>,
        limit: u16,
    },
    Activity {
        workspace: Uuid,
        #[serde(default)]
        after: Option<koru_ai_core::bots::BotActivityCursor>,
    },
    Thread {
        thread: Uuid,
    },
    History {
        thread: Uuid,
        after: u64,
    },
    Questions {
        thread: Uuid,
    },
    Outputs {
        thread: Uuid,
        after: Option<Uuid>,
    },
    Team,
    LifecycleOperation {
        bot: Uuid,
        request: Uuid,
    },
}
impl Query {
    /// The gateway and the worker must recognize the same off-actor reads.
    /// Only the public selection travels with these typed reads. Proof of
    /// placement comes separately from the authenticated gateway.
    pub fn global_workspace(&self) -> Option<koru_ai_core::WorkspaceId> {
        match self {
            Self::Waiting(r) if r.include_global => Some(r.workspace),
            Self::WaitingCards(r) if r.include_global => Some(r.workspace),
            Self::Marks(r) if r.include_global => Some(r.workspace),
            Self::Handled(r) if r.include_global => Some(r.workspace),
            Self::HistoryDays(r) if r.include_global => Some(r.workspace),
            Self::WorkspaceThreads(r) if r.include_global => Some(r.workspace),
            Self::RankedConversations { view, .. } if view.include_global => Some(view.workspace),
            _ => None,
        }
    }

    pub fn metrics_workspace(&self) -> Option<koru_ai_core::WorkspaceId> {
        match self {
            Self::MetricsOverview(r) => Some(r.workspace),
            Self::MetricsLive(r) => Some(r.workspace),
            Self::MetricsBotsPage(p) | Self::MetricsRoutinesPage(p) => Some(p.request.workspace),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Lifecycle {
    Active,
    Archived,
    Trashed,
}
impl Lifecycle {
    fn token(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
            Self::Trashed => "trashed",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Definition {
    pub name: String,
    #[serde(default)]
    pub avatar: Option<u8>,
    pub configuration: Configuration,
    pub access: CapturedBotPolicy,
    pub role: Option<Uuid>,
    pub knowledge: Vec<Uuid>,
    pub memory: Option<Uuid>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Change {
    SetScope {
        bot: Uuid,
        workspace: Uuid,
        profile: Uuid,
        revision: u64,
        scope: koru_ai_core::bots::BotScope,
    },
    Join {
        thread: Uuid,
    },
    Branch {
        thread: Uuid,
        branch: Uuid,
        through: Uuid,
        title: String,
    },
    ConversationSettings {
        bot: Uuid,
        thread: Uuid,
        revision: u64,
        provider: koru_session_protocol::ProviderKind,
        selection: koru_session_protocol::LaunchSelection,
    },
    /// **Ask the conversation's agent for a handoff note** (2026-12-01):
    /// one more turn before it moves to `to`. `from` and `to` are how the
    /// chat names the agents and models.
    HandoffNote {
        bot: Uuid,
        thread: Uuid,
        revision: u64,
        from: String,
        to: String,
    },
    /// **Move the conversation to another agent** (2026-12-01), once it is
    /// not working. `handoff` is the file the gateway wrote in the Bot's
    /// folder, by its full path; `note` whether it holds the old agent's
    /// note.
    SwitchAgent {
        bot: Uuid,
        thread: Uuid,
        revision: u64,
        provider: koru_session_protocol::ProviderKind,
        selection: koru_session_protocol::LaunchSelection,
        from: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handoff: Option<String>,
        #[serde(default)]
        note: bool,
        /// Allow a same-provider handoff when switching accounts: writes the
        /// handoff notice and resets the saved session without changing the
        /// provider kind.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        account_switch: bool,
    },
    Create {
        bot: Uuid,
        definition: Definition,
    },
    Configure {
        bot: Uuid,
        revision: u64,
        name: String,
        #[serde(default)]
        avatar: Option<u8>,
        configuration: Configuration,
        /// When present, save the Role with the other settings atomically.
        #[serde(default)]
        role: Option<Uuid>,
    },
    /// **Move the Bot to another folder** (2026-12-01): its files were
    /// already moved by the gateway; this records the folder, only while the
    /// Bot is not working, and tells each of its conversations. `None` is
    /// the folder Koru keeps for it.
    MoveFolder {
        bot: Uuid,
        revision: u64,
        folder: Option<String>,
    },
    Knowledge {
        bot: Uuid,
        revision: u64,
        knowledge: Vec<Uuid>,
    },
    Memory {
        bot: Uuid,
        revision: u64,
        memory: Option<Uuid>,
    },
    Library {
        bot: Uuid,
        revision: u64,
        role: Option<Uuid>,
        knowledge: Vec<Uuid>,
        memory: Option<Uuid>,
    },
    Access {
        bot: Uuid,
        revision: u64,
        access: CapturedBotPolicy,
    },
    Permissions {
        bot: Uuid,
        revision: u64,
        policy_revision: u64,
        access: koru_delegate_core::BotAccess,
        selected_pages: Vec<Uuid>,
        connections: Option<std::collections::BTreeSet<koru_delegate_core::ConnectionGrantRef>>,
        may_ask: Option<bool>,
    },
    Pause {
        bot: Uuid,
        revision: u64,
        paused: bool,
    },
    Team {
        revision: u64,
        paused: bool,
    },
    BotLifecycle {
        bot: Uuid,
        revision: u64,
        lifecycle: Lifecycle,
        #[serde(default)]
        source: Option<Uuid>,
    },
    Conversation {
        bot: Uuid,
        title: String,
    },
    CreateRoom {
        workspace: Uuid,
        title: String,
        bots: Vec<Uuid>,
        lead: Uuid,
    },
    ThreadLifecycle {
        thread: Uuid,
        revision: u64,
        lifecycle: Lifecycle,
        #[serde(default)]
        source: Option<Uuid>,
    },
    /// Existing window controls are checked against the Bot revision they read.
    ConversationLifecycle {
        bot: Uuid,
        revision: u64,
        thread: Uuid,
        lifecycle: Lifecycle,
        source: Option<Uuid>,
    },
    RenameThread {
        thread: Uuid,
        revision: u64,
        title: String,
    },
    RetrySetup {
        thread: Uuid,
        turn: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_generation: Option<u64>,
        /// Start new: the attempt ignores the saved agent session.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    Reask {
        thread: Uuid,
        question: Uuid,
    },
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Bot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<koru_ai_core::bots::BotSummary>,
    pub id: Uuid,
    pub revision: u64,
    pub policy_revision: u64,
    pub definition: Definition,
    pub paused: bool,
    pub may_ask: bool,
    pub lifecycle: Lifecycle,
    pub held_by: Option<LifecycleHolder>,
    pub main_thread: Uuid,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub folder_frozen_at_ms: Option<i64>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: Uuid,
    pub bot: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<crate::references::RoomInfo>,
    pub title: String,
    pub kind: String,
    pub lifecycle: Lifecycle,
    pub held_by: Option<LifecycleHolder>,
    pub revision: u64,
    pub origin_thread: Option<Uuid>,
    pub origin_message: Option<Uuid>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub settings: Option<crate::configuration::ConversationSettings>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ActiveTurn {
    pub id: Uuid,
    pub bot: Uuid,
    pub state: String,
    pub generation: u64,
    pub session: Option<Uuid>,
    pub worker: Option<Uuid>,
    pub reply_message: Option<Uuid>,
    pub created_at_ms: i64,
    pub details: Value,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ThreadView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_workspace: Option<koru_ai_core::bots::SendWorkspace>,
    pub thread: Thread,
    pub turns: Vec<ActiveTurn>,
    pub waiting_messages: u64,
    pub head_sequence: u64,
    pub joined: bool,
    pub participants: Vec<Participant>,
    pub origin: Option<Origin>,
    /// Last reported context window occupancy `(used, size)` on this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<(u64, u64)>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Origin {
    pub thread: Uuid,
    pub bot: Uuid,
    pub name: String,
    pub title: String,
    pub main: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Participant {
    pub bot: Uuid,
    pub name: String,
    /// A former participant whose messages remain. Rooms retain the
    /// speaker's last name and avatar after permanent Bot deletion.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConversationCursor {
    pub main: bool,
    pub updated_at_ms: i64,
    pub thread: Uuid,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct LifecycleHolder {
    pub request: Uuid,
    pub lifecycle: Lifecycle,
    pub completed_at_ms: i64,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct LifecycleOperation {
    pub request: Uuid,
    pub bot: Uuid,
    pub thread: Option<Uuid>,
    pub prior: Lifecycle,
    pub lifecycle: Lifecycle,
    pub prior_holder: Option<LifecycleHolder>,
    pub source: Option<Uuid>,
    pub reversed_by: Option<Uuid>,
    pub completed_at_ms: i64,
}
#[derive(Serialize, Deserialize)]
pub struct Team {
    pub paused: bool,
    pub revision: u64,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlKind {
    Pause,
    Resume,
    Access,
}
impl ControlKind {
    fn token(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Access => "access",
        }
    }
}
#[derive(Serialize, Deserialize)]
pub struct ControlReceipt {
    pub request: Uuid,
    pub bot: Uuid,
    pub kind: ControlKind,
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::InvalidRequest)
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|_| Error::StorageUnavailable)
}
fn value(value: impl Serialize) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|_| Error::InvalidRequest)
}
fn id(value: String) -> Result<Uuid, Error> {
    Uuid::parse_str(&value).map_err(|_| Error::StorageUnavailable)
}
fn lifecycle(value: String) -> Result<Lifecycle, Error> {
    match value.as_str() {
        "active" => Ok(Lifecycle::Active),
        "archived" => Ok(Lifecycle::Archived),
        "trashed" => Ok(Lifecycle::Trashed),
        _ => Err(Error::StorageUnavailable),
    }
}
fn owner(connection: &rusqlite::Connection, who: &Person, bot: Uuid) -> Result<(), Error> {
    let allowed: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND owner=?2)",
        rusqlite::params![bot.to_string(), who.owner],
        |r| r.get(0),
    )?;
    if allowed {
        Ok(())
    } else {
        Err(Error::NotAllowed)
    }
}
impl Request {
    /// A cloud placement names the Bot's main chat. An empty additional
    /// conversation stays in the owner's journal and gets its own history.
    #[cfg(any(test, all(windows, feature = "cloud-bot-preview")))]
    pub(crate) fn check_placed_conversation(
        &self,
        db: &Database,
        placed: Uuid,
        owner: Uuid,
        main: Uuid,
        provider: &str,
    ) -> Result<(), Error> {
        let Command::Change {
            action: Change::Conversation { bot, .. },
            ..
        } = &self.command
        else {
            return Err(Error::NotAllowed);
        };
        if *bot != placed
            || owner.is_nil()
            || self.owner != owner.to_string()
            || self.sender != format!("person:{owner}")
        {
            return Err(Error::Unauthenticated);
        }
        let who = Person {
            owner: self.owner.clone(),
            sender: self.sender.clone(),
        };
        let current = read::bot(&db.connection, &who, *bot)?;
        if current.main_thread != main
            || current.definition.configuration.provider.as_str() != provider
        {
            return Err(Error::NotAllowed);
        }
        Ok(())
    }

    /// Only the owner can select a model for an active cloud main chat.
    /// The normal change path still checks membership, revision and receipts.
    #[cfg(any(test, all(windows, feature = "cloud-bot-preview")))]
    pub(crate) fn check_placed_model(
        &self,
        db: &Database,
        placed: Uuid,
        owner: Uuid,
        main: Uuid,
        runtime: &str,
    ) -> Result<(), Error> {
        let Command::Change {
            action:
                Change::ConversationSettings {
                    bot,
                    thread,
                    provider,
                    selection,
                    ..
                },
            ..
        } = &self.command
        else {
            return Err(Error::NotAllowed);
        };
        if *bot != placed
            || owner.is_nil()
            || self.owner != owner.to_string()
            || self.sender != format!("person:{owner}")
        {
            return Err(Error::Unauthenticated);
        }
        if *thread != main || provider.as_str() != runtime {
            return Err(Error::NotAllowed);
        }
        let current =
            crate::configuration::conversation(&db.connection, *bot, *thread)?.configuration;
        if current.provider != *provider || current.selection.mode != selection.mode {
            return Err(Error::NotAllowed);
        }
        if let Some(id) = &selection.model {
            let id = id.as_str();
            let base = if runtime == "claude" {
                id.strip_suffix("[1m]").unwrap_or(id)
            } else {
                id
            };
            if base.is_empty()
                || id.len() > 230
                || base.starts_with('-')
                || !base
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./:+@".contains(&b))
            {
                return Err(Error::InvalidRequest);
            }
        }
        Ok(())
    }

    /// A remote Bot keeps its Windows identity. Settings submits the entire
    /// form even for a rename. Check every other field against the owned Bot
    /// while the actor holds placement, then use the normal revision and
    /// receipt checks for the write.
    #[cfg(any(test, all(windows, feature = "cloud-bot-preview")))]
    pub(crate) fn check_placed_rename(
        &self,
        db: &Database,
        placed: Uuid,
        owner: Uuid,
    ) -> Result<(), Error> {
        let Command::Change {
            action:
                Change::Configure {
                    bot,
                    avatar,
                    configuration,
                    role,
                    ..
                },
            ..
        } = &self.command
        else {
            return Err(Error::NotAllowed);
        };
        if *bot != placed
            || owner.is_nil()
            || self.owner != owner.to_string()
            || self.sender != format!("person:{owner}")
        {
            return Err(Error::Unauthenticated);
        }
        let who = Person {
            owner: self.owner.clone(),
            sender: self.sender.clone(),
        };
        let current = read::bot(&db.connection, &who, *bot)?.definition;
        if *avatar != current.avatar
            || *configuration != current.configuration
            || role.is_some() && *role != current.role
        {
            return Err(Error::NotAllowed);
        }
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        if let Some(proof) = &self.profile {
            proof.selection(&self.owner)?;
            if !matches!(
                self.command,
                Command::Read { .. }
                    | Command::Send { .. }
                    | Command::PrepareAssignment { .. }
                    | Command::Assign { .. }
                    | Command::AddParticipant { .. }
                    | Command::SetRoomLead { .. }
                    | Command::RemoveRoomMember { .. }
                    | Command::Change {
                        action: Change::CreateRoom { .. } | Change::SetScope { .. },
                        ..
                    }
            ) {
                return Err(Error::NotAllowed);
            }
        }
        if self.owner.is_empty()
            || self.sender.is_empty()
            || self.owner.len() > 256
            || self.sender.len() > 256
            || encode(self)?.len() > MAX_COMMAND_BYTES
        {
            return Err(Error::InvalidRequest);
        }
        Ok(())
    }
}

impl Reply {
    pub(crate) fn checked(result: Value) -> Result<Self, Error> {
        if encode(&result)?.len() > crate::limits::MAX_PAYLOAD_BYTES {
            return Err(Error::InputTooSmall);
        }
        Ok(Self(result))
    }
}

/// Execute a request already vouched by the gateway/Agent carrier. Embedders
/// must authenticate before constructing its identity, as the IPC owner does.
pub fn handle(
    db: &mut Database,
    events: &crate::observations::LiveEvents,
    answers: &mut crate::questions::Transient,
    request: Request,
    now: i64,
) -> Result<Reply, Error> {
    request.validate()?;
    let who = Person {
        owner: request.owner,
        sender: request.sender,
    };
    let profile = request.profile.as_ref();
    let result = match request.command {
        Command::AddParticipant { id, thread, bot } => value(messages::room::change(
            db,
            &who,
            id,
            thread,
            messages::room::Change::AddParticipant(bot),
            now,
            profile,
        )?),
        Command::RemoveRoomMember { id, thread, bot } => value(messages::room::change(
            db,
            &who,
            id,
            thread,
            messages::room::Change::RemoveRoomMember(bot),
            now,
            profile,
        )?),
        Command::SetRoomLead { id, thread, bot } => value(messages::room::change(
            db,
            &who,
            id,
            thread,
            messages::room::Change::SetRoomLead(bot),
            now,
            profile,
        )?),
        Command::ContinueRoom { id, thread, target } => {
            value(db.continue_room(&who, id, thread, target, now)?)
        }
        Command::StopRoom { id, thread, target } => {
            value(db.stop_room(&who, id, thread, target, now)?)
        }
        Command::PrepareAssignment {
            id,
            assignees,
            entity,
        } => value(messages::assignment::prepare_scoped(
            db, &who, id, &assignees, &entity, now, profile,
        )?),
        Command::CancelPreparedAssignment { thread } => {
            value(messages::assignment::cancel(db, &who, thread)?)
        }
        Command::Assign { request } => value(messages::assignment::assign_scoped(
            db, &who, &request, now, profile,
        )?),
        Command::ReconcileOriginLink {
            thread,
            observed_present,
            store_doc_rev,
        } => value(messages::assignment::reconcile(
            db,
            &who,
            thread,
            observed_present,
            store_doc_rev,
            now,
        )?),
        Command::SkipRoutineReview {
            id,
            bot,
            occurrence,
            done,
        } => value(db.settle_routine_review(&who, id, bot, occurrence, done, now)?),
        Command::ClearRoutineReviews {
            id,
            bot,
            routine,
            through_ms,
            through_sequence,
        } => match (through_sequence, through_ms) {
            (Some(sequence), None) => {
                value(queue::clear(db, &who, id, bot, routine, sequence, now)?)
            }
            (None, Some(time)) => {
                value(db.clear_routine_reviews(&who, id, bot, routine, time, now)?)
            }
            _ => Err(Error::InvalidRequest),
        },
        Command::ClaimRoutineStartup { id, bot } => {
            value(crate::routines::claim_startup(db, &who, id, bot, now)?)
        }
        Command::PurgeBot { id, bot } => value(purge::bot(db, &who, id, bot, now)?),
        Command::EditSeen {
            id,
            bot,
            list,
            add,
            remove,
        } => value(db.edit_seen(&who, id, bot, &list, &add, &remove, now)?),
        Command::PurgeThread {
            id,
            bot,
            thread,
            room,
        } => value(purge::thread(db, &who, id, bot, thread, room, now)?),
        Command::Routine { id, action } => {
            value(crate::routines::change(db, &who, id, &action, now)?)
        }
        Command::Read { query } => {
            read::query_at(db, &who, query, events.boot(), request.profile.as_ref())
        }
        Command::Change { id, action } => {
            value(change::apply_scoped(db, &who, id, &action, now, profile)?)
        }
        Command::Send {
            workspace,
            envelope,
            from_card,
        } => {
            let receipt = db.accept_at(&who, &envelope, from_card, now, workspace, profile)?;
            #[cfg(all(windows, feature = "cloud-bot-preview", not(test)))]
            if !receipt.replayed
                && envelope.thread.is_some()
                && let Some(root) = db.root.as_deref()
                && let Ok(guard) = crate::bot_worker::runtime::preview::placement(root, envelope.to)
                && let Some(ticket) = &guard.ticket
                && ticket.bot == envelope.to
                && ticket.owner.to_string() == who.owner
                && who.sender == format!("person:{}", ticket.owner)
                && ticket.thread == receipt.answer.thread
            {
                // The Send is already durable. If interruption loses a race,
                // leave the follow-up queued and return its original receipt.
                if db
                    .interrupt_cloud_chat(&who, &envelope, &receipt.answer, now)
                    .is_err()
                {
                    tracing::warn!("Cloud chat correction queued after interruption failed");
                }
            }
            value(receipt)
        }
        Command::Answer {
            id,
            question,
            answer,
        } => value(db.answer_question(&who, id, question, &answer, answers, now)?),
        Command::Stop { id, turn } => value(db.stop_turn(&who, id, turn, now)?),
        Command::Continue {
            id,
            thread,
            operations,
        } => value(db.continue_operations(&who, id, thread, &operations, now)?),
        Command::Observe {
            thread,
            boot,
            after,
        } => value(events.read(db, &who, thread, boot, after)?),
    }?;
    Reply::checked(result)
}

#[cfg(test)]
pub(crate) mod tests;
