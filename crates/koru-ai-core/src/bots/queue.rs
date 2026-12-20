// SPDX-License-Identifier: MPL-2.0
//! The waiting set has two projections. A room owns a row in the list,
//! while each card counts towards at most one Bot's bubble.
use crate::WorkspaceId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod history;
pub use history::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueCardSource"))]
pub struct CardSource {
    pub workspace: WorkspaceId,
    pub occurrence: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueStamp"))]
pub struct Stamp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub membership: Option<uuid::Uuid>,
    pub engine_boot: Uuid,
    pub assign_summary_rev: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueCardId"))]
pub enum CardId {
    Question(Uuid),
    FailedStart { turn: Uuid, generation: u64 },
    Pause { target: Uuid, thread: Uuid },
    Result(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueFilter"))]
pub enum Filter {
    /// All cards that count for this Bot, including room cards.
    Bot(Uuid),
    /// Only those listed under the Bot in the workspace pass.
    ListedBot(Uuid),
    /// The non-Routine chip within a Bot's pass.
    Chats(Uuid),
    Room(Uuid),
    Routine(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueLevel"))]
#[derive(Default)]
pub enum Level {
    High,
    #[default]
    Normal,
    Low,
}

impl Level {
    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Normal => "normal",
            Self::Low => "low",
        }
    }
}

/// The order of these fields is the order across all four kinds of card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueOrder"))]
pub struct Order {
    pub level: Level,
    pub to_read: bool,
    pub at_ms: i64,
    pub id: CardId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueCursor"))]
pub struct Cursor {
    pub stamp: Stamp,
    pub after: Order,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueWaiting"))]
pub struct Waiting {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    pub filter: Option<Filter>,
    pub cursor: Option<Cursor>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueWaitingCards"))]
pub struct WaitingCards {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    pub filter: Option<Filter>,
    pub cursor: Option<Cursor>,
    pub start: Option<CardId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueCount"))]
pub struct Count {
    pub to_answer: u64,
    pub to_read: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueGroup"))]
pub struct Group {
    /// None is the workspace's group for pauses with no usable lead.
    pub bot: Option<Uuid>,
    pub count: Count,
    /// Highest pending result card sequence in this Bot's main chat.
    /// This freezes the clear boundary even across ties and clock changes.
    pub through_sequence: Option<u64>,
    pub cards_digest: String,
    pub replies_digest: String,
}

impl Group {
    /// Compute the counts and both wire digests in canonical mark order.
    /// Callers use BLAKE3. Keeping the fixed-width encoding here lets the
    /// client verify all pages before publishing, without a crypto dependency
    /// in this contract crate.
    pub fn summarize<H: Default>(
        bot: Option<Uuid>,
        marks: impl IntoIterator<Item = Mark>,
        through_sequence: Option<u64>,
        update: impl Fn(&mut H, &[u8]),
        finish: impl Fn(H) -> String,
    ) -> Self {
        let mut count = Count::default();
        let mut cards = H::default();
        let mut replies = H::default();
        for mark in marks {
            match mark {
                Mark::Card(card) => {
                    if matches!(card, CardId::Result(_)) {
                        count.to_read += 1;
                    } else {
                        count.to_answer += 1;
                    }
                    // Each kind has a fixed-width encoding. The order is by
                    // identity, independent of the display order or service.
                    match card {
                        CardId::Question(id) => {
                            update(&mut cards, &[0]);
                            update(&mut cards, id.as_bytes());
                        }
                        CardId::FailedStart { turn, generation } => {
                            update(&mut cards, &[1]);
                            update(&mut cards, turn.as_bytes());
                            update(&mut cards, &generation.to_le_bytes());
                        }
                        CardId::Pause { thread, target } => {
                            update(&mut cards, &[2]);
                            update(&mut cards, thread.as_bytes());
                            update(&mut cards, target.as_bytes());
                        }
                        CardId::Result(id) => {
                            update(&mut cards, &[3]);
                            update(&mut cards, id.as_bytes());
                        }
                    }
                }
                Mark::Reply { thread, position } => {
                    update(&mut replies, thread.as_bytes());
                    update(&mut replies, &position.to_le_bytes());
                }
            }
        }
        Group {
            bot,
            count,
            through_sequence,
            cards_digest: finish(cards),
            replies_digest: finish(replies),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueListed"))]
pub struct Listed {
    /// Exactly one of these is present. Rooms have their own chip.
    pub bot: Option<Uuid>,
    pub room: Option<Uuid>,
    pub count: Count,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueAddress"))]
pub struct Address {
    pub order: Order,
    pub thread: Uuid,
    pub bot: Option<Uuid>,
    pub routine: Option<Uuid>,
    pub room: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_sequence: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueRow"))]
pub struct Row {
    pub first: Address,
    pub title: String,
    pub preview: String,
    pub count: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueRows"))]
pub struct Rows {
    pub stamp: Stamp,
    pub total: Count,
    pub groups: Vec<Group>,
    pub listed: Vec<Listed>,
    /// One share per Routine represented on this page. Counts cover
    /// the whole selection, including cards on other pages.
    pub routines: Vec<RoutineCount>,
    pub rows: Vec<Row>,
    pub next: Option<Cursor>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueRoutineCount"))]
pub struct RoutineCount {
    pub share: RoutineShare,
    pub bot: Uuid,
    pub deleted: bool,
    pub through_sequence: Option<u64>,
}

/// One Routine's waiting results and questions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotRoutineQueueShare"))]
pub struct RoutineShare {
    pub routine: Uuid,
    pub name: String,
    /// Its revision now, to pause it from the queue.
    pub revision: u32,
    pub enabled: bool,
    /// Results that can be cleared.
    pub results: u64,
    /// Questions a run waits on: they stay until answered.
    pub questions: u64,
    /// Newest result time for legacy Reviews callers. The queue's clear
    /// boundary uses a sequence because times may tie or run backwards.
    #[serde(default)]
    pub newest_ms: i64,
    /// When it runs next, while it is on (2026-11-25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_due_ms: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueCard"))]
pub struct Card<T> {
    pub address: Address,
    pub item: T,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueCards"))]
pub struct Cards<T> {
    pub stamp: Stamp,
    pub cards: Vec<Card<T>>,
    pub gone: bool,
    pub next: Option<Cursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueMark"))]
pub enum Mark {
    Card(CardId),
    Reply { thread: Uuid, position: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueGroupMark"))]
pub struct GroupMark {
    pub bot: Option<Uuid>,
    pub mark: Mark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueMarksCursor"))]
pub struct MarksCursor {
    pub stamp: Stamp,
    pub after: GroupMark,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueMarks"))]
pub struct Marks {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    pub groups: Vec<Option<Uuid>>,
    pub cursor: Option<MarksCursor>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotQueueMarksPage"))]
pub struct MarksPage {
    pub stamp: Stamp,
    pub marks: Vec<GroupMark>,
    pub next: Option<MarksCursor>,
}
