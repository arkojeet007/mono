// SPDX-License-Identifier: MPL-2.0

//! Durable message life. Identity arrives from a trusted carrier, never from
//! the envelope. The engine actor serializes these transactions; no provider,
//! Store, clock, process or network is opened by this core.

mod accept;
pub mod assignment;
pub(crate) mod collaboration;
mod history;
mod publish;
pub(crate) mod receipts;
mod refusal;
pub(crate) mod room;
pub(crate) mod routine_context;
pub use routine_context::Context as RoutineContext;
mod skills;
pub(crate) use skills::work_skills;
mod steering;
pub(crate) mod turns;

use crate::{Database, Error};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const DELIVERY_LIMIT: usize = 32;
pub const HISTORY_LIMIT: usize = 200;
pub const PAGE_LIMIT: usize = crate::limits::MAX_PAGE_ENTRIES;
pub const RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Only a carrier that has authenticated/vouched the caller may construct this
/// value. It deliberately has no Deserialize implementation.
pub struct Person {
    pub sender: String,
    pub owner: String,
}
impl Person {
    pub(crate) fn receipt_subject(&self) -> String {
        format!("person:{}:{}:{}", self.owner.len(), self.owner, self.sender)
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Envelope {
    pub id: Uuid,
    pub to: Uuid,
    /// Explicit Room recipients in person-selected order. Prose is never parsed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Uuid>,
    pub thread: Option<Uuid>,
    pub in_reply_to: Option<Uuid>,
    pub body: String,
    pub attachments: Vec<serde_json::Value>,
    pub references: Vec<serde_json::Value>,
    pub deadline_ms: Option<i64>,
    #[serde(default)]
    pub reply_to: ReplyTo,
}

/// Stored content has no Debug: messages and references are never diagnostics.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub body: String,
    pub attachments: Vec<serde_json::Value>,
    pub references: Vec<serde_json::Value>,
    pub in_reply_to: Option<Uuid>,
    pub deadline_ms: Option<i64>,
    #[serde(default)]
    pub reply_to: ReplyTo,
}

/// Rung 1 answers in its thread. Place delivery is added with Routines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ReplyTo {
    #[default]
    Thread,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub message: Uuid,
    pub thread: Uuid,
    pub sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt<T> {
    pub answer: T,
    pub replayed: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// The service classified this message as a published Bot reply.
    /// Absent on older services and for handovers, notes or stopped output.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub published_reply: bool,
    pub id: Uuid,
    pub sequence: u64,
    pub sender: String,
    pub kind: String,
    pub content: Content,
    pub created_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Turn {
    pub id: Uuid,
    pub generation: u64,
    pub worker: Uuid,
    pub session: Uuid,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct InputMessage {
    pub id: Uuid,
    pub sequence: u64,
    pub sender: String,
    /// Only body text may be cut. Attachments and references stay structured;
    /// an input too small for them is refused without accepting a delivery.
    pub content: Content,
    pub truncated: bool,
    /// Resolved by the engine from the retained reply link, never client prose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine_context: Option<RoutineContext>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    pub id: Uuid,
    pub turn: Turn,
    pub history_boundary: u64,
    pub context: Vec<InputMessage>,
    pub work: Vec<InputMessage>,
    pub older_history_available: bool,
    pub continuation: bool,
    pub uncertain: bool,
    /// Delivery ids proven present in resumed history. Their obligations are
    /// still work to finish, but their content must not be sent again.
    pub resume_accepted: Vec<Uuid>,
}

#[derive(Serialize, Deserialize)]
pub enum Resume {
    Rebuilt,
    /// This is supplied only by an adapter qualified to read exact delivery ids.
    Resumed {
        found_deliveries: Vec<Uuid>,
    },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub id: Uuid,
    pub operation: Uuid,
    pub kind: OutputKind,
    pub reference: serde_json::Value,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    Page,
    Table,
    Task,
}
impl OutputKind {
    pub fn token(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Table => "table",
            Self::Task => "task",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Publish {
    pub command: Uuid,
    pub turn: Turn,
    pub body: String,
    pub outputs: Vec<Output>,
    /// What the turn took and spent, as its worker measured it (2026-11-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<RunStats>,
}

/// **What a Bot's turn took and spent** (Steven, 2026-11-26: "show the time
/// it took for a routine to complete and the tokens used … and also show
/// where the tool time spend went"; "capture what is used to calculate the
/// cost"). Measured by the Bot's worker: the time from the turn's start to
/// its answer, the agent's own usage report with every counter it gave, and
/// each tool call with how long it ran. The base facts, kept as reported:
/// what they would cost is a later reading of them, never stored here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStats {
    /// From the turn's start in the worker to its answer.
    pub active_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<koru_session_protocol::AgentUsage>,
    /// Each tool call, in the order they ended; at most [`MAX_TOOL_TIMES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolTime>,
    /// Calls past the kept ones, counted but not listed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tools_more: u32,
    /// **The model the run asked for** (Steven, 2026-12-03, the run's
    /// details: "answered · asked for …"), as its session was launched;
    /// `None` when it asked for none and took the agent's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    /// Reported context window occupancy `(used, size)` from the agent, when
    /// it emitted `AgentEvent::ContextUsage` during the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<(u64, u64)>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// The most tool calls one turn's stats list.
pub const MAX_TOOL_TIMES: usize = 256;

/// One tool call: what the agent called it, its kind, how long it ran and
/// whether it worked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolTime {
    pub label: String,
    pub kind: String,
    pub ms: u64,
    pub succeeded: bool,
    /// UTF-8 sizes before the provider adapter shortens text for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    pub message: Uuid,
    pub answered: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    pub cancelled: u64,
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::InvalidRequest)
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|_| Error::StorageUnavailable)
}
fn id(value: String) -> Result<Uuid, Error> {
    Uuid::parse_str(&value).map_err(|_| Error::StorageUnavailable)
}

pub(crate) fn authorize_bot(
    connection: &rusqlite::Connection,
    person: &Person,
    bot: Uuid,
) -> Result<(), Error> {
    if person.sender.is_empty() || person.owner.is_empty() || bot.is_nil() {
        return Err(Error::Unauthenticated);
    }
    let allowed: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND owner=?2 AND lifecycle='active')",
        rusqlite::params![bot.to_string(), person.owner],
        |r| r.get(0),
    )?;
    if allowed {
        Ok(())
    } else {
        Err(Error::NotAllowed)
    }
}
pub(crate) fn authorize_thread(
    connection: &rusqlite::Connection,
    person: &Person,
    thread: Uuid,
) -> Result<(), Error> {
    thread_access(connection, person, thread, false)
}

/// A reserved conversation can accept staged files, but cannot receive ordinary
/// messages, be joined, or be changed before Assign commits.
pub(crate) fn authorize_including_drafts(
    connection: &rusqlite::Connection,
    person: &Person,
    thread: Uuid,
) -> Result<(), Error> {
    thread_access(connection, person, thread, true)
}

fn thread_access(
    connection: &rusqlite::Connection,
    person: &Person,
    thread: Uuid,
    include_drafts: bool,
) -> Result<(), Error> {
    if person.owner.is_empty() || person.sender.is_empty() {
        return Err(Error::Unauthenticated);
    }
    let allowed:bool=connection.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM threads t LEFT JOIN bots b ON b.id=t.bot
         LEFT JOIN room_floor rf ON rf.thread=t.id
         WHERE t.id=?1 AND COALESCE(b.owner,rf.owner)=?2
           AND (t.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p
                WHERE p.thread=t.id AND p.participant=?3 AND p.kind='person'))
           AND (?4 OR NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id AND a.draft=1)))"
    )?.query_row(rusqlite::params![thread.to_string(),person.owner,person.sender,include_drafts],|r|r.get(0))?;
    if allowed {
        Ok(())
    } else {
        Err(Error::NotAllowed)
    }
}
pub(crate) fn next_sequence(connection: &rusqlite::Connection, thread: Uuid) -> Result<u64, Error> {
    Ok(connection.query_row(
        "SELECT COALESCE(MAX(sequence),0)+1 FROM messages WHERE thread=?1",
        [thread.to_string()],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
pub(crate) mod tests;
