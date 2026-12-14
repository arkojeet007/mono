// SPDX-License-Identifier: MPL-2.0
//! Local Bot usage. No conversation text, launch environment or plan credentials.
use super::{BotId, RoutineRecurrenceRule};
use crate::{ChatId, WorkspaceId};
use koru_delegate_core::ScheduleId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MetricsScope {
    Workspace,
    Bot(BotId),
    Thread(ChatId),
    Routine(ScheduleId),
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MetricsRange {
    Day,
    Week,
    Month,
    AllTime,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MetricsSort {
    Tokens,
    Turns,
    ActiveTime,
    Pages,
    Name,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MetricsTable {
    Bots,
    Routines,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsRequest {
    pub workspace: WorkspaceId,
    pub scope: MetricsScope,
    pub range: MetricsRange,
    /// UTC sample shared by sibling requests. Calendar boundaries are resolved locally.
    pub window: i64,
    pub requester_id: Uuid,
    pub request_seq: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsPageRequest {
    pub request: MetricsRequest,
    pub sort: MetricsSort,
    pub descending: bool,
    pub cursor: Option<MetricsCursor>,
    pub expected_snapshot: Option<MetricsSnapshotIdentity>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsCursor {
    pub snapshot: MetricsSnapshotIdentity,
    pub table: MetricsTable,
    pub sort: MetricsSort,
    pub descending: bool,
    pub after: u32,
    pub last_row_key: Uuid,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsLiveRequest {
    pub workspace: WorkspaceId,
    pub scope: MetricsScope,
    pub visible_bots: Vec<BotId>,
    pub requester_id: Uuid,
    pub live_seq: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct ResolvedTimeWindow {
    pub sample_ms: i64,
    pub edges: Vec<i64>,
    pub displayed_days: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsSnapshotIdentity {
    pub engine_boot: Uuid,
    pub metrics_rev: u64,
    pub workspace: WorkspaceId,
    pub scope: MetricsScope,
    pub range: MetricsRange,
    pub window: ResolvedTimeWindow,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[serde(tag = "outcome", content = "data")]
pub enum MetricsOutcome<T> {
    Ready(T),
    StaleSnapshot { engine_boot: Uuid, metrics_rev: u64 },
    Superseded,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsTotals {
    pub turns: u64,
    pub answered: u64,
    pub stopped: u64,
    pub failed: u64,
    pub tokens: u64,
    pub usage_reported_turns: u64,
    pub active_ms: u64,
    pub measured_turns: u64,
    pub pages: u64,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsMix {
    pub uncached_input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output_non_reasoning: u64,
    pub reasoning: u64,
    pub unsplit_input: u64,
    pub unsplit_output: u64,
    pub cache_split_reported_turns: u64,
    pub reasoning_split_reported_turns: u64,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsFiringCounts {
    pub answered: u64,
    pub failed: u64,
    pub missed: u64,
    pub skipped: u64,
    pub cancelled: u64,
    pub manual: u64,
}
impl MetricsFiringCounts {
    pub fn total(&self) -> u64 {
        self.answered + self.failed + self.missed + self.skipped + self.cancelled
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsActivity {
    pub turns: u64,
    pub tokens: u64,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsToolSamples {
    pub total: u64,
    /// Only calls with a reported value contribute to this average.
    pub calls: u64,
}
impl MetricsToolSamples {
    pub fn record(&mut self, total: u64, calls: u64) {
        self.total = self.total.saturating_add(total);
        self.calls += calls;
    }
    fn is_empty(&self) -> bool {
        self.calls == 0
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsTools {
    pub calls: u64,
    pub succeeded: u64,
    pub duration_ms: u64,
    /// Sum of equal shares of reported turn tokens, including cached input.
    #[serde(default, skip_serializing_if = "MetricsToolSamples::is_empty")]
    pub estimated_tokens: MetricsToolSamples,
    /// Portion of the estimate attributable to cache reads when reported.
    #[serde(default, skip_serializing_if = "MetricsToolSamples::is_empty")]
    pub estimated_cache_reads: MetricsToolSamples,
    /// Measured UTF-8 text sizes before shortening for display.
    #[serde(default, skip_serializing_if = "MetricsToolSamples::is_empty")]
    pub request_bytes: MetricsToolSamples,
    #[serde(default, skip_serializing_if = "MetricsToolSamples::is_empty")]
    pub result_bytes: MetricsToolSamples,
}
impl MetricsTools {
    pub fn merge(&mut self, other: &Self) {
        self.calls += other.calls;
        self.succeeded += other.succeeded;
        self.duration_ms = self.duration_ms.saturating_add(other.duration_ms);
        for (dest, src) in self.samples(other) {
            dest.record(src.total, src.calls);
        }
    }
    pub fn subtract(&mut self, other: &Self) {
        self.calls = self.calls.saturating_sub(other.calls);
        self.succeeded = self.succeeded.saturating_sub(other.succeeded);
        self.duration_ms = self.duration_ms.saturating_sub(other.duration_ms);
        for (dest, src) in self.samples(other) {
            dest.total = dest.total.saturating_sub(src.total);
            dest.calls = dest.calls.saturating_sub(src.calls);
        }
    }
    fn samples<'a>(
        &'a mut self,
        other: &'a Self,
    ) -> [(&'a mut MetricsToolSamples, &'a MetricsToolSamples); 4] {
        [
            (&mut self.estimated_tokens, &other.estimated_tokens),
            (
                &mut self.estimated_cache_reads,
                &other.estimated_cache_reads,
            ),
            (&mut self.request_bytes, &other.request_bytes),
            (&mut self.result_bytes, &other.result_bytes),
        ]
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsAccount {
    pub provider: Option<String>,
    pub account_id: Option<String>,
    pub active_in_range_bots: u64,
    pub totals: MetricsTotals,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsOverview {
    pub snapshot: MetricsSnapshotIdentity,
    pub scope_title: Option<String>,
    pub bot_count: u64,
    pub next_window_expiry_ms: Option<i64>,
    pub totals: MetricsTotals,
    pub mix: MetricsMix,
    pub activity: Vec<MetricsActivity>,
    pub active_days: u32,
    pub api_ms: u64,
    pub api_measured_turns: u64,
    pub model_calls: u64,
    pub sources: [u64; 6],
    pub tools: [MetricsTools; 7],
    /// Live, identified calls only, in the same category order as tools.
    /// Keys are canonical operation identifiers, never provider display text.
    #[serde(default)]
    pub tool_details: [std::collections::BTreeMap<String, MetricsTools>; 7],
    pub tools_more: u64,
    pub questions_answered: u64,
    pub questions_cancelled: u64,
    pub operations_applied: u64,
    pub operations_refused: u64,
    pub operations_unresolved: u64,
    pub firings: MetricsFiringCounts,
    pub show_routines: bool,
    pub by_provider_account: Vec<MetricsAccount>,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MetricsSubtotal {
    Inactive,
    Deleted,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsBotRow {
    pub bot_id: Option<BotId>,
    pub name: Option<String>,
    pub avatar: Option<u8>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub subtotal: Option<MetricsSubtotal>,
    pub totals: MetricsTotals,
    pub last_context: Option<(u64, u64)>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsRoutineRow {
    pub routine_id: Option<ScheduleId>,
    pub thread_id: Option<ChatId>,
    pub bot_id: Option<BotId>,
    pub name: Option<String>,
    pub bot_name: Option<String>,
    pub bot_avatar: Option<u8>,
    pub recurrence: Option<RoutineRecurrenceRule>,
    pub enabled: bool,
    pub next_due_ms: Option<i64>,
    pub subtotal: Option<MetricsSubtotal>,
    pub totals: MetricsTotals,
    pub firings: MetricsFiringCounts,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsBotsPage {
    pub snapshot: MetricsSnapshotIdentity,
    pub rows: Vec<MetricsBotRow>,
    pub next: Option<MetricsCursor>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsRoutinesPage {
    pub snapshot: MetricsSnapshotIdentity,
    pub rows: Vec<MetricsRoutineRow>,
    pub next: Option<MetricsCursor>,
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsLiveCounts {
    pub running: u32,
    pub queued: u32,
    pub needs_you: u32,
    pub failed_start: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct MetricsLiveSnapshot {
    pub engine_boot: Uuid,
    pub metrics_live_rev: u64,
    pub live_seq: u64,
    pub next_expiry_ms: Option<i64>,
    pub workspace: MetricsLiveCounts,
    pub scoped: MetricsLiveCounts,
    pub device_slots: u32,
    pub occupied: u32,
    pub awake_workers: u32,
    pub next_due_ms: Option<i64>,
    pub visible: Vec<(BotId, MetricsLiveCounts)>,
}
