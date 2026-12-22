// SPDX-License-Identifier: MPL-2.0
//! The shared chat surface's engine carrier. Accepted input is not an AI
//! inference attempt: a live turn and its reserved reply arrive separately.
pub use koru_ai_core::bots::{
    assignment::{EntityOrigin, OriginCursor, SuppliedContextRef},
    references::{
        ArtifactCursor, ArtifactKind, LinkState, ReferenceParticipant, ReferenceSummary,
        ReferenceTarget, RoomInfo, RoomThread, ThreadArtifact,
    },
};
use koru_ai_core::{
    ChatId, ModelSelection,
    bots::{BotConversation, BotId},
};
pub use koru_session_protocol::{
    AgentEvent, ApprovalDecision, ApprovalIntent, QuestionAnswer, QuestionAnswerValue,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Which account the Bot runs on once a handoff commits: the person's own CLI
/// login (`SystemDefault`) or one named account (`Account`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "BotThreadHandoffAccount")]
pub enum HandoffAccount {
    /// The person's own CLI login (System default).
    SystemDefault,
    /// A managed account, by its id.
    Account { id: String },
}

/// **A handoff to another agent or account** (2026-12-01), as
/// [`Command::Settings`] carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "BotThreadHandoff")]
pub struct Handoff {
    /// The agent and model (or account) the conversation is on, as the chat
    /// names them.
    pub from: String,
    /// The agent and model (or account) it moves to.
    pub to: String,
    /// Switch without asking the old agent for its note.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_note: bool,
    /// Account to pin the Bot to when the handoff commits (after any handoff
    /// note finishes on the previous account). `None` keeps the Bot's current
    /// account for the target agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<HandoffAccount>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "BotThreadCommand")]
pub enum Command {
    /// Create a room without sending a message. Requires `bots.create_room`.
    CreateRoom {
        id: Uuid,
        workspace: Uuid,
        title: String,
        /// Two to eight distinct Bots, in selection order.
        bots: Vec<BotId>,
        /// Defaults to the first selection. The lead answers first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lead: Option<BotId>,
    },
    AddParticipant {
        id: Uuid,
        thread: ChatId,
        bot: BotId,
    },
    RemoveRoomMember {
        id: Uuid,
        thread: ChatId,
        bot: BotId,
    },
    SetRoomLead {
        id: Uuid,
        thread: ChatId,
        bot: BotId,
    },
    ContinueRoom {
        id: Uuid,
        thread: ChatId,
        /// Exact head obligation of the pause the person reviewed.
        target: Uuid,
    },
    StopRoom {
        id: Uuid,
        thread: ChatId,
        /// Active turn, or front autonomous obligation when no turn is live.
        target: Uuid,
    },
    AssignmentOrigins {
        workspace_id: Uuid,
        document_id: Uuid,
        after: Option<OriginCursor>,
    },
    PrepareAssignment {
        id: Uuid,
        assignees: Vec<BotId>,
        entity: EntityOrigin,
    },
    CancelPreparedAssignment {
        thread: ChatId,
    },
    Assign {
        id: Uuid,
        thread: Option<ChatId>,
        assignees: Vec<BotId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<BotId>,
        entity: EntityOrigin,
        instructions: String,
        supplied_context: Vec<SuppliedContextRef>,
        attachments: Vec<Uuid>,
    },
    ReconcileOriginLink {
        thread: ChatId,
        observed_present: bool,
        store_doc_rev: u64,
    },
    Threads(koru_ai_core::bots::threads::Threads),
    ReferenceSummaries {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        include_global: bool,
        /// Opt in to a stamped read scoped to this workspace.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace: Option<koru_ai_core::WorkspaceId>,
        targets: Vec<ReferenceTarget>,
    },
    WorkspaceRooms {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        include_global: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        membership: Option<Uuid>,
        workspace: Uuid,
        after: Option<Uuid>,
        limit: u16,
    },
    ArchiveRoom {
        id: Uuid,
        thread: ChatId,
        revision: u64,
    },
    TrashRoom {
        id: Uuid,
        thread: ChatId,
        revision: u64,
    },
    RestoreRoom {
        id: Uuid,
        thread: ChatId,
        revision: u64,
        source: Uuid,
    },
    PurgeRoom {
        id: Uuid,
        thread: ChatId,
        revision: u64,
        /// Exact Trash operation shown in the deletion confirmation.
        source: Uuid,
    },
    ThreadArtifacts {
        thread: ChatId,
        before: Option<ArtifactCursor>,
        /// 1 to 32 items, primary document first.
        limit: u32,
    },
    Cards {
        thread: ChatId,
        after: Option<Uuid>,
    },
    Join {
        id: Uuid,
        thread: ChatId,
    },
    Rename {
        id: Uuid,
        thread: ChatId,
        revision: u64,
        title: String,
    },
    Branch {
        id: Uuid,
        thread: ChatId,
        branch: ChatId,
        through: Uuid,
        title: String,
    },
    Attention {
        thread: ChatId,
        after: Option<OperationRef>,
    },
    Continue {
        id: Uuid,
        thread: ChatId,
        operations: Vec<OperationRef>,
    },
    Read {
        thread: ChatId,
    },
    History {
        thread: ChatId,
        before: Option<u64>,
    },
    Since {
        thread: ChatId,
        after: u64,
    },
    Send {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace: Option<koru_ai_core::WorkspaceId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_card: Option<koru_ai_core::bots::queue::CardSource>,
        id: Uuid,
        bot: BotId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<BotId>,
        thread: ChatId,
        body: String,
        in_reply_to: Option<Uuid>,
        attachments: Vec<Value>,
        references: Vec<Value>,
    },
    Stop {
        id: Uuid,
        turn: Turn,
    },
    Observe {
        thread: ChatId,
        boot: Option<Uuid>,
        after: u64,
    },
    Settings {
        id: Uuid,
        bot: BotId,
        thread: ChatId,
        revision: u64,
        model: ModelSelection,
        mode: Option<String>,
        fast: Option<bool>,
        /// **Moving the conversation to another agent** (2026-12-01): how
        /// the chat names the two, and whether to skip the old agent's
        /// note. Required for another agent's model; the answer is
        /// [`Response::HandoffWriting`] while the old agent writes its
        /// note, and a `turn_running` refusal while the conversation
        /// works — the same command, sent again, carries on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        handoff: Option<Handoff>,
    },
    Questions {
        thread: ChatId,
    },
    Answer {
        id: Uuid,
        question: Uuid,
        answer: Answer,
    },
    Reask {
        id: Uuid,
        thread: ChatId,
        question: Uuid,
    },
    Retry {
        id: Uuid,
        thread: ChatId,
        turn: Uuid,
        /// A failed-start card can retry only the exact waiting attempt.
        /// Omitted for legacy conversation and stopped-assignment retries.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_generation: Option<u64>,
        /// **Start new** (2026-11-23): the next attempt opens a fresh agent
        /// session instead of resuming the one that failed to start.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    /// Save one published Bot reply as a document in the Bot's home
    /// workspace. `id` is the save request and `document` the page it makes:
    /// both are chosen once and resent unchanged after an uncertain answer,
    /// so a retry finds the page instead of making another. `sequence` is
    /// where the reply sits in its thread; the engine's copy is what is
    /// saved, never text the window sends.
    SaveReply {
        id: Uuid,
        thread: ChatId,
        message: Uuid,
        sequence: u64,
        title: String,
        document: Uuid,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "BotThreadTurn")]
pub struct Turn {
    pub id: Uuid,
    pub generation: u64,
    pub worker: Uuid,
    pub session: Uuid,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadActiveTurn")]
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
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadSnapshot")]
pub struct Snapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_workspace: Option<koru_ai_core::bots::SendWorkspace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomInfo>,
    pub conversation: BotConversation,
    /// Thread metadata revision, independent of model/settings changes.
    pub revision: u64,
    pub settings_revision: u64,
    pub paused: bool,
    pub team_paused: bool,
    pub waiting_messages: u64,
    pub head_sequence: u64,
    pub turns: Vec<ActiveTurn>,
    #[serde(default)]
    pub joined: bool,
    #[serde(default)]
    pub participants: Vec<Participant>,
    #[serde(default)]
    pub origin: Option<Origin>,
    /// Last reported context window occupancy for this thread, when the agent
    /// reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<crate::ReportedContextUsage>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadOrigin")]
pub struct Origin {
    pub thread: ChatId,
    pub bot: Uuid,
    pub name: String,
    pub title: String,
    pub main: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadParticipant")]
pub struct Participant {
    pub bot: Uuid,
    pub name: String,
    /// A former participant whose messages remain. Rooms retain the
    /// speaker's last name and avatar after permanent Bot deletion.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadCard")]
pub struct Card {
    pub id: Uuid,
    pub sequence: u64,
    pub message: Uuid,
    pub kind: String,
    pub title: String,
    pub thread: Option<ChatId>,
    pub bot: Option<BotId>,
    pub bot_name: String,
    pub workspace: Option<koru_ai_core::WorkspaceId>,
    pub document: Option<koru_ai_core::DocumentId>,
    pub messages: u64,
    pub outputs: u64,
    pub state: String,
    /// Collaboration facts projected from dispatches and obligations, not
    /// inferred from the number of words messages in a thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dispatches: Vec<Dispatch>,
    /// A single completed firing. Several cards may share one Routine thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<RoutineResult>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadRoutineResult")]
pub struct RoutineResult {
    pub routine: Uuid,
    pub occurrence: Uuid,
    pub at_ms: i64,
    pub manual: bool,
    pub reply: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<koru_ai_core::bots::BotReplyPreview>,
    /// What the run took and spent (2026-11-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<koru_ai_core::bots::routines::RoutineRunReport>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadDispatch")]
pub struct Dispatch {
    pub group: Uuid,
    /// Reserved response of the exact originating turn, including while live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_reply: Option<Uuid>,
    pub message: Uuid,
    pub recipient: BotId,
    pub name: String,
    pub state: String,
    pub reply: Option<Uuid>,
    /// **The recipient's turn that could not start** and waits for the
    /// person (2026-11-23), while the message is still unanswered: the
    /// exchange row offers *Retry* for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stalled: Option<Uuid>,
    /// Exact answered-by message, bounded for the origin's read-only preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<koru_ai_core::bots::BotReplyPreview>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadContent")]
pub struct Content {
    pub body: String,
    pub attachments: Vec<Value>,
    pub references: Vec<Value>,
    pub in_reply_to: Option<Uuid>,
    pub deadline_ms: Option<i64>,
    pub reply_to: String,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadMessage")]
pub struct Message {
    /// The service classified this message as a published Bot reply.
    /// Absent on older services and for handovers, notes or stopped output.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub published_reply: bool,
    /// Recorded request origin for the person looking at the transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<koru_ai_core::WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_info: Option<ReferenceParticipant>,
    pub id: Uuid,
    pub sequence: u64,
    pub sender: String,
    pub kind: String,
    pub content: Content,
    pub created_at_ms: i64,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadObservation")]
pub struct Observation {
    pub thread: Uuid,
    pub bot: Uuid,
    pub turn: Turn,
    pub event: AgentEvent,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadEvent")]
pub struct Event {
    pub cursor: u64,
    pub observation: Observation,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "BotThreadPrompt")]
pub enum Prompt {
    Approval {
        summary: String,
        choices: Vec<koru_session_protocol::ApprovalChoice>,
        /// What exactly is asked: the command line (2026-12-01).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Questions {
        questions: Vec<koru_session_protocol::AgentQuestion>,
        blocking: bool,
        delivery: koru_session_protocol::QuestionsDelivery,
    },
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "BotThreadAnswer")]
pub enum Answer {
    Approval {
        decision: koru_session_protocol::ApprovalDecision,
        choice: Option<koru_session_protocol::ApprovalChoiceId>,
    },
    Questions {
        answers: Option<Vec<koru_session_protocol::QuestionAnswer>>,
    },
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadQuestion")]
pub struct Question {
    pub id: Uuid,
    pub turn: Uuid,
    pub prompt: Prompt,
    pub answer: Option<Answer>,
    pub state: String,
    pub delivery_state: String,
    pub provider_available: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(rename = "BotThreadResponse")]
pub enum Response {
    AssignmentOrigins {
        items: Vec<OriginCursor>,
        next: Option<OriginCursor>,
    },
    PreparedAssignment {
        thread: ChatId,
    },
    CancelledPreparedAssignment {
        thread: ChatId,
    },
    OriginLink {
        thread: ChatId,
        link_state: LinkState,
        link_seq: u64,
        link_doc_rev: u64,
    },
    Threads {
        page: koru_ai_core::bots::threads::Page,
    },
    ReferenceSummaries {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stamp: Option<koru_ai_core::bots::queue::Stamp>,
        items: Vec<ReferenceSummary>,
    },
    WorkspaceRooms {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        membership: Option<Uuid>,
        items: Vec<RoomThread>,
        next: Option<Uuid>,
    },
    Room {
        room: RoomThread,
    },
    RoomChanged {
        request: Uuid,
        room: RoomThread,
        replayed: bool,
    },
    RoomPurged {
        request: Uuid,
        thread: ChatId,
        replayed: bool,
    },
    ThreadArtifacts {
        items: Vec<ThreadArtifact>,
        next: Option<ArtifactCursor>,
    },
    Cards {
        items: Vec<Card>,
        next: Option<Uuid>,
    },
    Branched {
        request: Uuid,
        thread: ChatId,
        replayed: bool,
    },
    Attention {
        items: Vec<OperationAttention>,
        next: Option<OperationRef>,
    },
    Continued {
        request: Uuid,
        messages: Vec<Uuid>,
        replayed: bool,
    },
    Read {
        snapshot: Snapshot,
    },
    History {
        messages: Vec<Message>,
        before: Option<u64>,
        after: u64,
    },
    Accepted {
        request: Uuid,
        message: Uuid,
        thread: Uuid,
        sequence: u64,
        replayed: bool,
    },
    Stopped {
        request: Uuid,
        cancelled: u64,
        replayed: bool,
    },
    Observed {
        boot: Uuid,
        #[serde(default)]
        assign_summary_rev: u64,
        cursor: u64,
        gap: bool,
        entries: Vec<Event>,
    },
    Settings {
        request: Uuid,
        revision: u64,
        model: ModelSelection,
        mode: Option<String>,
        fast: Option<bool>,
        replayed: bool,
    },
    /// **The old agent is writing its handoff note** (2026-12-01): the
    /// conversation moves once it is done; send the same command again.
    HandoffWriting {
        request: Uuid,
    },
    Questions {
        questions: Vec<Question>,
    },
    Answered {
        request: Uuid,
        question: Uuid,
        continued: bool,
        replayed: bool,
    },
    Changed {
        request: Uuid,
        replayed: bool,
    },
    Saved {
        request: Uuid,
        document: Uuid,
        workspace: Uuid,
        title: String,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "BotThreadOperationRef")]
pub struct OperationRef {
    pub bot: Uuid,
    pub operation: Uuid,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotThreadOperationAttention")]
pub struct OperationAttention {
    pub key: OperationRef,
    pub workspace: koru_ai_core::WorkspaceId,
    pub document: koru_ai_core::DocumentId,
    pub kind: String,
    pub unresolved: bool,
    pub drained: bool,
}

// Prompts, answers and event text are never debug diagnostics.
impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BotThreadCommand(<redacted>)")
    }
}
impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BotThreadResponse(<redacted>)")
    }
}

#[cfg(test)]
mod tests;
