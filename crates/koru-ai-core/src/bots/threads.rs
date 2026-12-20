// SPDX-License-Identifier: MPL-2.0
//! Ranked views of a Bot's chats and the workspace's thread list.
use super::{queue::Stamp, references::ReferenceOrigin};
use crate::WorkspaceId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const PAGE_LIMIT: u16 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsState"))]
#[serde(rename_all = "snake_case")]
pub enum State {
    NeedsYou,
    Working,
    Quiet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsFilter"))]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    All,
    Assigned,
    Routines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsTab"))]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    All,
    InProgress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsReplyPosition"))]
pub struct ReplyPosition {
    pub id: Uuid,
    pub position: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsRank"))]
#[serde(deny_unknown_fields)]
pub struct Rank {
    pub main: bool,
    pub state: State,
    pub activity_ms: i64,
    pub thread: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsRankCursor"))]
#[serde(deny_unknown_fields)]
pub struct RankCursor {
    pub stamp: Stamp,
    pub after: Rank,
    /// Identifies the scope, filter and search. A different selection starts at the top.
    pub selection: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsView"))]
#[serde(deny_unknown_fields)]
pub struct View {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    pub filter: Filter,
    pub search: String,
    pub cursor: Option<RankCursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsCursor"))]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub stamp: Stamp,
    pub activity_ms: i64,
    pub thread: Uuid,
    pub selection: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsThreads"))]
#[serde(deny_unknown_fields)]
pub struct Threads {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    pub tab: Tab,
    pub search: String,
    pub cursor: Option<Cursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsRow"))]
pub struct Row {
    pub thread: Uuid,
    /// The selected Bot in a ranked list. A room has its own identity in the workspace list.
    pub bot: Option<Uuid>,
    pub room: bool,
    pub kind: String,
    pub title: String,
    pub state: State,
    pub activity_ms: i64,
    pub result_count: u64,
    pub origin: Option<ReferenceOrigin>,
    /// Current, readable page title. Otherwise use origin.title_snapshot.
    pub page_name: Option<String>,
    pub newest_reply: Option<ReplyPosition>,
}

impl Row {
    pub fn rank(&self) -> Rank {
        Rank {
            main: self.kind == "main",
            state: self.state,
            activity_ms: self.activity_ms,
            thread: self.thread,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsRankedPage"))]
pub struct RankedPage {
    pub selection: Uuid,
    pub stamp: Stamp,
    pub total: u64,
    pub next: Option<RankCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotThreadsPage"))]
pub struct Page {
    pub selection: Uuid,
    pub stamp: Stamp,
    pub total: u64,
    pub in_progress: u64,
    pub items: Vec<Row>,
    pub next: Option<Cursor>,
}
