// SPDX-License-Identifier: MPL-2.0
//! Bounded owner observations. None of these values is execution authority.
use super::*;
use crate::AiProviderId;
use crate::bots::BotAccess;
use koru_delegate_schedule::ScheduleState;

pub const BOT_ROUTINE_LIST_BYTES: usize = 4 * 1024 * 1024;

pub fn validate_routine_list_request(
    bot: BotId,
    after: Option<ScheduleId>,
    limit: u8,
) -> Result<(), BotError> {
    if !(1..=16).contains(&limit)
        || bot.to_storage().parse::<BotId>().ok() != Some(bot)
        || after.is_some_and(|id| id.to_storage().parse::<ScheduleId>().ok() != Some(id))
    {
        return Err(BotError::Invalid);
    }
    Ok(())
}

/// Includes the command/response enum wrapper; counts before output allocation.
pub fn validate_routine_list_bytes<T: Serialize>(value: &T) -> Result<(), BotError> {
    bounded(value, BOT_ROUTINE_LIST_BYTES).map_err(|_| BotError::ContextTooLarge)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BotRoutineListPage {
    pub bot_id: BotId,
    pub bot_revision: u64,
    pub effective_model: BotRoutineModelObservation,
    #[cfg_attr(feature = "schema", schemars(length(max = 16)))]
    pub items: Vec<BotRoutineListItem>,
    pub next_schedule: Option<ScheduleId>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum BotRoutineModelObservation {
    Configured {
        provider: AiProviderId,
        /// Runtime validation limits this to 512 UTF-8 bytes. JSON Schema's
        /// maxLength counts scalars and is only a necessary upper bound.
        #[cfg_attr(feature = "schema", schemars(length(max = 512)))]
        requested_model: String,
    },
    Unavailable {},
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BotRoutineListItem {
    #[serde(default, skip_serializing_if = "crate::bots::queue::Level::is_normal")]
    pub importance: crate::bots::queue::Level,
    pub schedule_id: ScheduleId,
    pub creation: BotRoutineCreationObservation,
    pub grant: BotRoutineGrantSummary,
    pub live: BotRoutineLiveObservation,
    pub local_conversations: BotRoutineLocalConversations,
    /// The model and effort it runs as (2026-11-26). Absent: the agent's
    /// defaults.
    #[serde(default, skip_serializing_if = "RoutineRun::is_default")]
    pub run: RoutineRun,
}

/// **What a Routine runs as** (Steven, 2026-11-26: "The user and the bot
/// should be able to select the model and the effort the routine runs
/// as"): one of its Bot's agent's models, by the name the agent uses, and an
/// effort (`low`, `medium`, `high`, `xhigh`, `max`, `minimal`, `on`, `off`).
/// `None` is the agent's own default for each. The Bot's agent itself is
/// never chosen here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RoutineRun {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// **What one Routine run took and spent** (Steven, 2026-11-26: "show the
/// time it took for a routine to complete and the tokens used … and also
/// show where the tool time spend went"; "capture what is used to calculate
/// the cost"): its time, from its start to its answer and while its agent
/// worked; the agent's own token counts, each `None` when it did not say;
/// and each tool call it made. A cost is not kept: it is a reading of these.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RoutineRunReport {
    /// From the run's turn starting to its answer arriving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// While the agent worked on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<RunTokens>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<RunToolTime>,
    /// Calls past the listed ones.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tools_more: u32,
    /// **When the run started and answered** (2026-12-03), for the run's
    /// details: *Dec 2, 09:27 → 09:31*.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at_ms: Option<i64>,
    /// The model the run asked for, when it asked for one; the model that
    /// answered is [`RunTokens::model`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// The agent's token counts for a run, as it reported them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunTokens {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    /// Input read from the cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    /// Whether `input` already counts `cache_read` (`Some(true)`), counts
    /// it beside (`Some(false)`), or the agent did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_in_input: Option<bool>,
    /// Input written to the cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    /// Output spent thinking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_calls: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_ms: Option<u64>,
    /// The model the agent reported for the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct CanonicalTokens {
    pub total: u64,
    pub uncached_input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output_non_reasoning: u64,
    pub reasoning: u64,
    pub unsplit_input: u64,
    pub unsplit_output: u64,
    pub cache_split_known: bool,
    pub reasoning_split_known: bool,
}

/// All seven disjoint segments sum to the Routine report total. Preserve an
/// unsplit side if the agent didn't explain the relationship of its counters.
pub fn canonical_token_accounting(t: &RunTokens) -> Option<CanonicalTokens> {
    t.input.or(t.output)?;
    let read = t.cache_read.unwrap_or_default();
    let write = t.cache_write.unwrap_or_default();
    let cache = read.saturating_add(write);
    let separate = t.cache_read_in_input == Some(false);
    let input = t
        .input
        .unwrap_or_default()
        .saturating_add(if separate { cache } else { 0 });
    let out = t.output.unwrap_or_default();
    let mut n = CanonicalTokens {
        total: input.saturating_add(out),
        ..Default::default()
    };
    let input = n.total - out;
    if t.cache_read.is_some()
        && read.checked_add(write).is_some_and(|c| c <= input)
        && (t.cache_read_in_input == Some(true) || separate && (t.input.is_some() || input == 0))
    {
        n.cache_split_known = true;
        n.cache_read = read;
        n.cache_write = write;
        n.uncached_input = input - cache;
    } else {
        n.unsplit_input = input;
    }
    if let Some(r) = t.reasoning.filter(|r| *r <= out) {
        n.reasoning_split_known = true;
        n.reasoning = r;
        n.output_non_reasoning = out - r;
    } else {
        n.unsplit_output = out;
    }
    Some(n)
}
/// One tool call of a run: the agent's words for it, its kind, how long it
/// ran and whether it worked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunToolTime {
    pub label: String,
    pub kind: String,
    pub ms: u64,
    pub succeeded: bool,
}

impl RoutineRun {
    /// Both the agent's defaults.
    pub fn is_default(&self) -> bool {
        self.model.is_none() && self.effort.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BotRoutineCreationObservation {
    pub request_id: BotRequestId,
    pub state: BotRoutineCreationState,
    pub refusal: Option<BotRoutineCreationRefusal>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BotRoutineGrantSummary {
    pub source_bot_policy_revision: u64,
    pub grant_revision: u64,
    pub access: BotAccess,
    pub selected_page_count: u16,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "observation", rename_all = "snake_case", deny_unknown_fields)]
pub enum BotRoutineLiveObservation {
    Current {
        name: ScheduleName,
        definition_revision: u32,
        #[serde(with = "state")]
        #[cfg_attr(feature = "schema", schemars(with = "state::StrictState"))]
        state: ScheduleState,
        /// The next time the Routine is due, computed as the detail computes
        /// it. `inactive` while it is paused.
        next: RoutineNextObservation,
        /// **When it runs**, so the row can say it in words ("Every day at
        /// 8:00 AM"; 2026-11-24). Absent from an owner that does not say.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recurrence: Option<RoutineRecurrenceRule>,
    },
    NotLive {},
    Unavailable {},
}
impl BotRoutineLiveObservation {
    /// One row's observation. No history is read for a row.
    pub fn observed(
        value: RoutineOverviewObservation,
        observed_at_ms: i64,
        this: Option<&RoutineThisComputer>,
    ) -> Self {
        match value {
            RoutineOverviewObservation::Current {
                name,
                definition_revision,
                state,
                effective_at_ms,
                recurrence,
            } => {
                let (_, next) = routine_zone_and_next(
                    &recurrence,
                    &state,
                    effective_at_ms,
                    observed_at_ms,
                    this,
                );
                Self::Current {
                    name,
                    definition_revision,
                    state,
                    next,
                    recurrence: Some(recurrence),
                }
            }
            RoutineOverviewObservation::NotLive => Self::NotLive {},
            RoutineOverviewObservation::Unavailable => Self::Unavailable {},
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum BotRoutineLocalConversations {
    Available {
        #[cfg_attr(feature = "schema", schemars(length(max = 4)))]
        items: Vec<BotRoutineLocalConversation>,
        more: bool,
    },
    Unavailable {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BotRoutineLocalConversation {
    pub occurrence_ms: i64,
    pub run_id: RunId,
    pub chat_id: uuid::Uuid,
    pub attempt_id: uuid::Uuid,
    pub conversation: BotRoutineConversationVisibility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BotRoutineConversationVisibility {
    Available,
    Unavailable,
}

macro_rules! redacted {
    ($($ty:ty),*) => {$(impl std::fmt::Debug for $ty {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(concat!(stringify!($ty), "([REDACTED])"))
        }
    })*};
}
redacted!(
    BotRoutineListPage,
    BotRoutineListItem,
    BotRoutineModelObservation,
    BotRoutineLiveObservation
);
#[cfg(test)]
mod tests;

// The neutral state remains the field's owning type. Close only this public
// observation's wire representation, without changing ordinary Schedule APIs.
// Serde's internally tagged unit variants accept extra fields even with the
// enum's deny_unknown_fields. Empty struct variants close that hole while
// preserving the exact JSON spelling (including nested pause reasons).
pub(super) mod state {
    use super::*;
    #[derive(Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
    pub(in crate::bots::routines) enum StrictState {
        Active {
            #[cfg_attr(feature = "schema", schemars(with = "String"))]
            owner: DeviceId,
        },
        Paused {
            #[cfg_attr(feature = "schema", schemars(with = "String"))]
            owner: DeviceId,
            reason: StrictReason,
        },
        HandoffPending {
            #[cfg_attr(feature = "schema", schemars(with = "String"))]
            owner: DeviceId,
            #[cfg_attr(feature = "schema", schemars(with = "Vec<String>", length(max = 256)))]
            requests: Vec<HandoffId>,
        },
        Retired {},
    }
    #[derive(Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    #[serde(tag = "reason", rename_all = "snake_case", deny_unknown_fields)]
    pub(in crate::bots::routines) enum StrictReason {
        Manual {},
        ProviderNotDelegatable {},
        ScopeUnavailable {},
        ContextUnavailable {
            item: u32,
            stage: koru_delegate_core::ScheduleContextFailureStage,
        },
    }
    impl From<StrictReason> for SchedulePauseReason {
        fn from(value: StrictReason) -> Self {
            match value {
                StrictReason::Manual {} => Self::Manual,
                StrictReason::ProviderNotDelegatable {} => Self::ProviderNotDelegatable,
                StrictReason::ScopeUnavailable {} => Self::ScopeUnavailable,
                StrictReason::ContextUnavailable { item, stage } => {
                    Self::ContextUnavailable { item, stage }
                }
            }
        }
    }
    pub fn serialize<S: serde::Serializer>(value: &ScheduleState, s: S) -> Result<S::Ok, S::Error> {
        value.serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ScheduleState, D::Error> {
        Ok(match StrictState::deserialize(d)? {
            StrictState::Active { owner } => ScheduleState::Active { owner },
            StrictState::Paused { owner, reason } => ScheduleState::Paused {
                owner,
                reason: reason.into(),
            },
            StrictState::HandoffPending { owner, requests } => {
                ScheduleState::HandoffPending { owner, requests }
            }
            StrictState::Retired {} => ScheduleState::Retired,
        })
    }
}
