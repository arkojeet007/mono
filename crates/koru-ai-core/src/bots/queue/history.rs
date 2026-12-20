// SPDX-License-Identifier: MPL-2.0
//! A day is a half-open range supplied by the window. Its duration is
//! deliberately absent from these contracts.
use super::{CardId, Row, Stamp, WorkspaceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistorySection"))]
pub enum HistorySection {
    Handled,
    Cleared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryOutcome"))]
pub enum HistoryOutcome {
    Answered,
    Approved,
    Declined,
    Done,
    Replied,
    Cleared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryCounts"))]
pub struct HistoryCounts {
    pub answered: u64,
    pub approved: u64,
    pub declined: u64,
    pub done: u64,
    pub replied: u64,
    pub cleared: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryCursor"))]
pub struct HistoryCursor {
    pub stamp: Stamp,
    pub at_ms: i64,
    pub id: CardId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHandled"))]
pub struct Handled {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    pub start_ms: i64,
    pub end_ms: i64,
    pub section: HistorySection,
    pub cursor: Option<HistoryCursor>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryRow"))]
pub struct HistoryRow<Q> {
    pub at_ms: i64,
    pub outcome: HistoryOutcome,
    pub row: Row,
    /// Only the durable, redacted answer. Results open via Review.
    pub question: Option<Q>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryPage"))]
pub struct HistoryPage<Q> {
    pub stamp: Stamp,
    pub counts: HistoryCounts,
    pub rows: Vec<HistoryRow<Q>>,
    pub next: Option<HistoryCursor>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryDays"))]
pub struct HistoryDays {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_global: bool,
    pub workspace: WorkspaceId,
    /// Midnight at the start of the month and each next midnight, up to
    /// and including the first boundary of the following month.
    pub boundaries_ms: Vec<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "BotHistoryMonth"))]
pub struct HistoryMonth {
    pub stamp: Stamp,
    /// One answer per adjacent pair of boundaries.
    pub days: Vec<bool>,
    pub before_ms: Option<i64>,
    pub after_ms: Option<i64>,
    pub any: bool,
}
