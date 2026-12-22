// SPDX-License-Identifier: MPL-2.0
//! Native Routine occurrences retain their own identities, never Run IDs.
pub use koru_ai_core::bots::references::ReferenceOrigin as AssignmentOrigin;
use koru_ai_core::{
    ChatId,
    bots::{BotId, BotPage, BotRoutineControl, BotRoutineDetail},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg(test)]
mod tests;

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "BotRoutineCommand")]
pub enum Command {
    Waiting(koru_ai_core::bots::queue::Waiting),
    WaitingCards(koru_ai_core::bots::queue::WaitingCards),
    Marks(koru_ai_core::bots::queue::Marks),
    Handled(koru_ai_core::bots::queue::Handled),
    HistoryDays(koru_ai_core::bots::queue::HistoryDays),
    ImportanceSupport {
        bot: BotId,
    },
    SetImportance {
        id: Uuid,
        bot: BotId,
        routine: Uuid,
        level: koru_ai_core::bots::queue::Level,
    },
    Create {
        #[serde(
            default,
            skip_serializing_if = "koru_ai_core::bots::queue::Level::is_normal"
        )]
        importance: koru_ai_core::bots::queue::Level,
        id: Uuid,
        bot: BotId,
        expected_bot_revision: u64,
        name: String,
        objective: String,
        recurrence: koru_ai_core::bots::RoutineRecurrenceRule,
        /// The model and effort it runs as (2026-11-26); absent, the
        /// agent's defaults.
        #[serde(
            default,
            skip_serializing_if = "koru_ai_core::bots::routines::RoutineRun::is_default"
        )]
        run: koru_ai_core::bots::routines::RoutineRun,
    },
    /// **Change what a Routine runs as** (2026-11-26): its model and
    /// effort, at its revision. Its name, task and timing stay.
    SetRun {
        id: Uuid,
        bot: BotId,
        routine: Uuid,
        revision: u32,
        run: koru_ai_core::bots::routines::RoutineRun,
    },
    Reviews {
        bot: BotId,
        before: Option<Cursor>,
        /// Only what this Routine left in the queue (2026-11-24).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine: Option<Uuid>,
        /// Only this assignment's blocked items. Cannot be combined with a
        /// Routine filter or a result cursor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ChatId>,
    },
    /// Clear pending results through the captured main-chat reference
    /// sequence. Older callers use the reply time in milliseconds. Supply
    /// exactly one boundary. Omitting the time makes older services refuse
    /// a sequence request even when they ignore unknown fields.
    ClearReviews {
        id: Uuid,
        bot: BotId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine: Option<Uuid>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        through_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        through_sequence: Option<u64>,
    },
    Review {
        bot: BotId,
        occurrence: Uuid,
        offset: usize,
    },
    SkipReview {
        id: Uuid,
        bot: BotId,
        occurrence: Uuid,
        /// **OK** (2026-11-23): the person saw it and there is nothing to
        /// do — it is handled, not skipped.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        done: bool,
    },
    /// Save one Routine result as a document in the Bot's home workspace,
    /// as a chat reply is saved: `id` and `document` are chosen once and
    /// resent unchanged after an uncertain answer. The whole retained
    /// result is saved, read by the engine, never text the window sends.
    SaveReview {
        id: Uuid,
        bot: BotId,
        occurrence: Uuid,
        /// Queue saves require a pending result on the last authorized read.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_card: bool,
        title: String,
        document: Uuid,
    },
    ClaimStartup {
        id: Uuid,
        bot: BotId,
    },
    History {
        bot: BotId,
        routine: Uuid,
        before: Option<Cursor>,
    },
    RunNow {
        id: Uuid,
        bot: BotId,
        routine: Uuid,
        revision: u32,
    },
    Enable {
        id: Uuid,
        bot: BotId,
        routine: Uuid,
        revision: u32,
        enabled: bool,
    },
    /// **Delete the Routine for good** (2026-11-24): it stops and leaves
    /// the list; what it made stays.
    Delete {
        id: Uuid,
        bot: BotId,
        routine: Uuid,
        revision: u32,
    },
    /// **The Bot's seen lists** (2026-11-25): what its Routines have
    /// already reported, by list, with how many items each holds.
    SeenLists {
        bot: BotId,
    },
    /// Every item of one seen list, oldest first.
    SeenItems {
        bot: BotId,
        list: String,
    },
    /// The person's edit of a seen list: what they removed goes, what they
    /// added counts as seen. Items the Bot added meanwhile stay.
    EditSeen {
        id: Uuid,
        bot: BotId,
        list: String,
        #[serde(default)]
        add: Vec<String>,
        #[serde(default)]
        remove: Vec<String>,
    },
}

/// One of a Bot's seen lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotSeenList")]
pub struct SeenList {
    pub name: String,
    pub count: u64,
    pub updated_at_ms: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineOccurrenceCursor")]
pub struct Cursor {
    pub at_ms: i64,
    pub id: Uuid,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineOccurrence")]
pub struct Occurrence {
    pub id: Uuid,
    pub routine: Uuid,
    pub definition_revision: u32,
    pub occurrence_ms: i64,
    pub manual: bool,
    pub state: String,
    pub reason: Option<String>,
    pub message: Option<Uuid>,
    pub reply: Option<Uuid>,
    pub card: Option<Uuid>,
    pub recorded_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<koru_ai_core::bots::BotReplyPreview>,
    #[serde(default)]
    pub review: Option<String>,
    /// What the run took and spent (2026-11-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<koru_ai_core::bots::routines::RoutineRunReport>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineSnapshot")]
pub struct Snapshot {
    pub detail: BotRoutineDetail,
    pub thread: ChatId,
    pub selected_pages: Vec<BotPage>,
    pub occurrences: Vec<Occurrence>,
    pub next: Option<Cursor>,
}
impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RoutineSnapshot(<redacted>)")
    }
}
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(rename = "BotRoutineResponse")]
pub enum Response {
    Waiting {
        page: koru_ai_core::bots::queue::Rows,
    },
    WaitingCards {
        page: koru_ai_core::bots::queue::Cards<ReviewItem>,
    },
    Marks {
        page: koru_ai_core::bots::queue::MarksPage,
    },
    ImportanceSet {
        request: Uuid,
        item: koru_ai_core::bots::BotRoutineListItem,
        replayed: bool,
    },
    ImportanceSupport {
        supported: bool,
    },
    Handled {
        page: koru_ai_core::bots::queue::HistoryPage<crate::bot_threads::Question>,
    },
    HistoryDays {
        month: koru_ai_core::bots::queue::HistoryMonth,
    },
    Created {
        request: Uuid,
        item: koru_ai_core::bots::BotRoutineListItem,
        first_enabled: bool,
        replayed: bool,
    },
    Reviews {
        page: ReviewPage,
    },
    Review {
        detail: ReviewDetail,
    },
    SkippedReview {
        request: Uuid,
        item: ReviewItem,
        replayed: bool,
    },
    ClearedReviews {
        request: Uuid,
        cleared: u64,
        replayed: bool,
    },
    SavedReview {
        request: Uuid,
        document: Uuid,
        workspace: Uuid,
        title: String,
    },
    Startup {
        request: Uuid,
        first_enabled: bool,
        replayed: bool,
    },
    History {
        snapshot: Snapshot,
    },
    Started {
        request: Uuid,
        occurrence: Occurrence,
        replayed: bool,
    },
    Enabled {
        request: Uuid,
        control: BotRoutineControl,
        first_enabled: bool,
        replayed: bool,
    },
    Deleted {
        request: Uuid,
        routine: Uuid,
        replayed: bool,
    },
    /// What the Routine runs as now, with the rest of its row.
    RunSet {
        request: Uuid,
        item: koru_ai_core::bots::BotRoutineListItem,
        replayed: bool,
    },
    SeenLists {
        lists: Vec<SeenList>,
    },
    SeenItems {
        list: String,
        items: Vec<String>,
    },
    EditedSeen {
        request: Uuid,
        added: u64,
        removed: u64,
        replayed: bool,
    },
}
impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RoutineResponse(<redacted>)")
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineReviewItem")]
pub struct ReviewItem {
    pub occurrence: Uuid,
    pub routine: Uuid,
    pub name: String,
    pub card: Uuid,
    pub reply: Uuid,
    pub published_at_ms: i64,
    pub review: Option<String>,
    pub preview: String,
    pub truncated: bool,
    /// The Routine's revision now, for the card's *Run again*; `0` from an
    /// owner that does not say it.
    #[serde(default)]
    pub revision: u32,
    /// The card the Bot showed with this result (2026-11-24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_card: Option<koru_ai_core::bots::ResultCard>,
    /// A question the Bot asked during a Routine run or in another
    /// conversation, waiting on the person. Such an item's `occurrence` is
    /// the question's id and `review` is `"question"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<WaitingQuestion>,
    /// A non-main conversation turn that could not start (`setup_failure`),
    /// surfaced in the Bot's review queue so the person can retry, stop, or
    /// open that conversation. `occurrence` is the turn's id and `review` is
    /// `"failed_start"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_start: Option<FailedStart>,
    /// The same source pointer as the assignment pill, when this conversation
    /// question or failed start belongs to a submitted assignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment_origin: Option<AssignmentOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_hop_pause: Option<koru_ai_core::bots::references::RoomHopPause>,
}

/// An open question or approval in a Routine run or another conversation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineWaitingQuestion")]
pub struct WaitingQuestion {
    pub id: Uuid,
    /// The conversation where it was asked.
    pub thread: ChatId,
    pub prompt: crate::bot_threads::Prompt,
    /// The Bot's session still listens for the answer.
    pub provider_available: bool,
    /// The other Bot's name when this question waits in a Bot-to-Bot
    /// conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// The conversation's kind (`"routine"`, `"between_bots"`, `"conversation"`, `"branch"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_kind: Option<String>,
}

/// A non-main conversation turn that could not start (`setup_failure`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotReviewFailedStart")]
pub struct FailedStart {
    pub turn: Uuid,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Uuid>,
    pub thread: ChatId,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_kind: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineReviewPage")]
pub struct ReviewPage {
    pub bot: Uuid,
    pub count: u64,
    pub items: Vec<ReviewItem>,
    pub next: Option<Cursor>,
    /// Each Routine's share of the whole queue, on a first page
    /// (2026-11-24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<RoutineShare>,
}

pub use koru_ai_core::bots::queue::RoutineShare;

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "BotRoutineReviewDetail")]
pub struct ReviewDetail {
    pub bot: Uuid,
    pub item: ReviewItem,
    pub text: String,
    pub offset: usize,
    pub next: Option<usize>,
    /// What the person replied to this result, when they did (2026-11-24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replied: Option<String>,
    /// What the run took and spent, with the last chunk (2026-12-03).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<koru_ai_core::bots::routines::RoutineRunReport>,
}
