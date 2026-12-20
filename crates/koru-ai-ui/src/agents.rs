// SPDX-License-Identifier: MPL-2.0

//! What the chat surface knows about local agents: how a picker row, a
//! Settings row, the composer chip and an activity row read when the
//! provider is a coding agent on this computer.
//!
//! Nothing here speaks to the session host or knows a protocol. The agent
//! list comes from the AI service's settings; readiness comes from the same
//! validation answer every provider gives; the words come from `koru-i18n`.

use koru_ai_core::{
    AGENT_DEFAULT_MODEL, AgentToolKind, AiProviderId, ToolActivity, ToolActivityStatus,
    ToolApproval,
};
use koru_ai_wire::{
    AgentModelView, AgentProviderView, ChatTranscript, ProviderValidationResponse,
    ProviderValidationStatus,
};
use koru_i18n::{Key, Lang, t};

/// **Where a new chat starts**, as the person set it on *Agent providers*:
/// the agent it starts with, the permission a chat with a supported agent
/// (one with an auto mode) starts in, and the one any other agent's starts
/// in. The host hands it over; a new chat reads it and an existing chat
/// never does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentDefaults {
    pub permission: crate::approval_modes::NewChatPermission,
    pub permission_other: crate::approval_modes::NewChatPermission,
    /// The agent a new chat starts with, by key (`claude`, `codex`, …);
    /// `None` is *Auto*: the last agent used.
    pub agent: Option<String>,
}

/// How ready one agent is for a chat, as the picker and the card say it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentStatus {
    Checking,
    Ready,
    NotInstalled,
    /// The agent is installed but the program its chats run through is
    /// not — Claude's `claude-agent-acp`. Settings names the program.
    AdapterMissing,
    SignedOut,
    UnsupportedVersion,
    CheckFailed,
    Unavailable,
}

impl AgentStatus {
    pub(crate) fn from_validation(validation: &ProviderValidationResponse) -> Self {
        match validation.status {
            ProviderValidationStatus::Ready => Self::Ready,
            ProviderValidationStatus::Failed => Self::CheckFailed,
            ProviderValidationStatus::Unconfigured
            | ProviderValidationStatus::NoModels
            | ProviderValidationStatus::Unavailable => {
                match validation
                    .failure
                    .as_ref()
                    .map(|failure| failure.code.as_str())
                {
                    Some("agent_checking") => Self::Checking,
                    Some("agent_not_installed") => Self::NotInstalled,
                    Some("agent_adapter_missing") => Self::AdapterMissing,
                    Some("agent_signed_out") => Self::SignedOut,
                    Some("agent_unsupported_version") => Self::UnsupportedVersion,
                    Some("agent_check_failed") => Self::CheckFailed,
                    _ => Self::Unavailable,
                }
            }
        }
    }

    /// The word beside an agent that is not simply ready; `None` when it is
    /// — the agent-configuration control's words for it ([`readiness`]).
    pub(crate) fn word(self, lang: Lang) -> Option<String> {
        readiness(self).word(lang)
    }

    pub(crate) fn selectable(self) -> bool {
        self == Self::Ready
    }
}

/// How ready one agent is, in the agent-configuration control's words, one
/// for one.
pub(crate) fn readiness(status: AgentStatus) -> koru_agent_config_ui::picker::Readiness {
    use koru_agent_config_ui::picker::Readiness;
    match status {
        AgentStatus::Checking => Readiness::Checking,
        AgentStatus::Ready => Readiness::Ready,
        AgentStatus::NotInstalled => Readiness::NotInstalled,
        // Settings' own headline for the same row, where the detail names
        // the missing program; the picker has room for the word.
        AgentStatus::AdapterMissing => Readiness::AdapterMissing,
        AgentStatus::SignedOut => Readiness::SignedOut,
        AgentStatus::UnsupportedVersion => Readiness::UnsupportedVersion,
        AgentStatus::CheckFailed => Readiness::CheckFailed,
        AgentStatus::Unavailable => Readiness::Unavailable,
    }
}

/// The service's agents in the person's order: by `order`, by key; an agent
/// it does not name follows the ones it does, in the service's order.
pub(crate) fn ordered_views<'a>(
    settings: Option<&'a koru_ai_wire::ProviderSettingsResponse>,
    order: &[String],
) -> Vec<&'a AgentProviderView> {
    let mut agents: Vec<&AgentProviderView> = settings
        .map(|settings| settings.agents.iter().collect())
        .unwrap_or_default();
    agents.sort_by_key(|agent| {
        agent_key(&agent.id)
            .and_then(|key| order.iter().position(|known| known == key))
            .unwrap_or(usize::MAX)
    });
    agents
}

/// What the picker knows about one agent's models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AgentModels {
    Loading,
    Listed(Vec<AgentModelView>),
    Failed,
}

/// The groups an agent's models fall into, in the order first seen. The
/// agent's own `default` entry is the *Default* row, in no group.
#[cfg(test)]
pub(crate) fn model_groups(models: &[AgentModelView]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for model in listed_models(models) {
        if !groups.contains(&model.group) {
            groups.push(model.group.clone());
        }
    }
    groups
}

/// An agent's models other than its own `default` entry, which is drawn as
/// the *Default* row at the top instead of a second time in the list.
#[cfg(test)]
pub(crate) fn listed_models(models: &[AgentModelView]) -> impl Iterator<Item = &AgentModelView> {
    models
        .iter()
        .filter(|model| model.id != AGENT_DEFAULT_MODEL)
}

/// **The listed model a chat's model id names**, and whether the id is
/// that model's longer context (koru-ai D10): a chat on `opus[1m]` is on
/// *Opus*, with its 1M context.
pub(crate) fn find_listed<'a>(
    models: &'a [AgentModelView],
    id: &str,
) -> Option<(&'a AgentModelView, bool)> {
    models.iter().find_map(|model| {
        if model.id == id {
            Some((model, false))
        } else if model
            .context
            .as_ref()
            .is_some_and(|context| context.id == id)
        {
            Some((model, true))
        } else {
            None
        }
    })
}

/// A model's label: the agent's own name for it, or the id formatted.
pub(crate) fn model_label(model: &AgentModelView) -> String {
    model
        .name
        .clone()
        .unwrap_or_else(|| fallback_label(&model.id, &model.group))
}

/// A group's heading: the agent's own name for it, or the id formatted.
#[cfg(test)]
pub(crate) fn group_label(models: &[AgentModelView], group: &str) -> String {
    models
        .iter()
        .filter(|model| model.group == group)
        .find_map(|model| model.group_name.clone())
        .unwrap_or_else(|| fallback_label(group, ""))
}

/// The *Default* row's label: the agent's own `default` entry's name when
/// it lists one (Claude does), otherwise Koru's word.
pub(crate) fn default_model_label(models: &[AgentModelView], lang: Lang) -> String {
    models
        .iter()
        .find(|model| model.id == AGENT_DEFAULT_MODEL)
        .and_then(|model| model.name.clone())
        .unwrap_or_else(|| t(lang, Key::AiModelAgentDefault).to_owned())
}

/// A model id as a person would write it, when the agent sends no name: the
/// agent-configuration control's rule, which the chip and a row share.
pub(crate) use koru_agent_config_ui::picker::inputs::fallback_label;

pub(crate) fn is_agent_provider(provider: &AiProviderId) -> bool {
    provider.as_str().starts_with("agent-")
}

/// A chat with no message yet may still change who answers it; after the
/// first turn, the conversation belongs to that provider (AGENTUX D1-2).
pub(crate) fn chat_is_empty(transcript: Option<&ChatTranscript>) -> bool {
    transcript.is_some_and(|transcript| transcript.messages.is_empty())
}

/// The chip's text for an agent chat: the agent's name, then its model's
/// label when one was chosen rather than the agent's own default. A model
/// no longer listed reads as its id formatted. When the label already
/// starts with the agent's brand (*Claude Opus 4.7* under *Claude Code*),
/// the brand is not said twice.
pub(crate) fn agent_chip_label(
    agents: &[AgentProviderView],
    provider: &AiProviderId,
    requested_model: &str,
    models: &[AgentModelView],
) -> String {
    let name = agents
        .iter()
        .find(|agent| &agent.id == provider)
        .map(|agent| agent.label.as_str())
        .unwrap_or(provider.as_str());
    if requested_model == AGENT_DEFAULT_MODEL || requested_model.is_empty() {
        return name.to_owned();
    }
    let label = find_listed(models, requested_model)
        .map(|(model, _)| model_label(model))
        .unwrap_or_else(|| fallback_label(requested_model, ""));
    let first_word = |text: &str| text.split_whitespace().next().map(str::to_lowercase);
    if first_word(&label).is_some() && first_word(&label) == first_word(name) {
        label
    } else {
        format!("{name} · {label}")
    }
}

pub(crate) fn agent_label(agents: &[AgentProviderView], provider: &AiProviderId) -> String {
    agents
        .iter()
        .find(|agent| &agent.id == provider)
        .map(|agent| agent.label.clone())
        .unwrap_or_else(|| provider.as_str().to_owned())
}

/// Whether a durable row is a local agent's, and so reads by kind and
/// outcome rather than by a workspace tool's name.
pub(crate) fn is_agent_row(activity: &ToolActivity) -> bool {
    AgentToolKind::is_agent_token(&activity.tool_name)
}

/// The row's title: the agent's own wording when it gave any (stored with
/// the row since schema 8), the kind's localized name otherwise — never the
/// token.
pub(crate) fn agent_row_title(activity: &ToolActivity, lang: Lang) -> String {
    let kind = AgentToolKind::parse(&activity.tool_name).unwrap_or(AgentToolKind::Other);
    if let Some(summary) = activity.agent_summary.as_deref() {
        return format!(
            "{} — {}",
            t(lang, Key::AiAgentAsks),
            summary_words(lang, summary)
        );
    }
    if let Some(label) = activity.agent_label.as_deref() {
        if activity.status == ToolActivityStatus::Running {
            return format!("{} — {label}", t(lang, Key::AiAgentWorking));
        }
        return label.to_owned();
    }
    let key = match kind {
        AgentToolKind::Tool | AgentToolKind::Other | AgentToolKind::Mcp => Key::AiAgentUsedTool,
        AgentToolKind::Command => Key::AiAgentRanCommand,
        AgentToolKind::FileChange => Key::AiAgentChangedFile,
        AgentToolKind::Search => Key::AiAgentSearched,
        AgentToolKind::Read => Key::AiStepReadOne,
        AgentToolKind::Approval => Key::AiAgentAskedPermission,
    };
    t(lang, key).to_owned()
}

/// **A permission's summary in words**: an agent adapter may summarize a
/// request by its kind's token alone (`command_execution`, the Codex
/// adapter's approvals); a token Koru knows is said in the person's
/// language, anything else is the agent's own wording, shown as it is.
pub(crate) fn summary_words(lang: Lang, summary: &str) -> String {
    if let Some(readable) = crate::bot_presentation::activity::koru_approval_summary(lang, summary)
    {
        return readable;
    }
    let key = match summary.trim() {
        "command_execution" => Key::AiAgentAsksRunCommand,
        "file_change" => Key::AiAgentAsksChangeFiles,
        "mcp_tool" | "dynamic_tool" => Key::AiAgentAsksUseTool,
        "web_search" => Key::AiAgentAsksWebSearch,
        _ => return summary.to_owned(),
    };
    t(lang, key).to_owned()
}

/// **What an offered choice says**: the agent's own words, or — when its
/// label is empty, which by the adapters' contract asks the surface for
/// its intent's words (the Codex adapter's one-time approval choices) — its
/// intent's, in the person's language. Never a button with no words.
pub(crate) fn choice_words(lang: Lang, choice: &koru_ai_core::OfferedChoice) -> String {
    let label = choice.label.trim();
    if !label.is_empty() {
        return label.to_owned();
    }
    let key = match choice.intent {
        koru_ai_core::ChoiceIntent::AllowOnce => Key::AiAgentAllowOnce,
        koru_ai_core::ChoiceIntent::AllowAlways => Key::AiAgentAllowAlways,
        koru_ai_core::ChoiceIntent::RejectOnce => Key::AiAgentReject,
        koru_ai_core::ChoiceIntent::RejectAlways => Key::AiAgentRejectAlways,
        koru_ai_core::ChoiceIntent::Unknown => Key::AiAgentChoiceOther,
    };
    t(lang, key).to_owned()
}

/// **The buttons a permission request offers**, in order: each choice's
/// words and whether it allows — the agent's choices, or the legacy Allow
/// and Reject when it offered none. What the card draws, and the words an
/// assistive technology is given for each.
pub(crate) fn agent_choice_labels(lang: Lang, activity: &ToolActivity) -> Vec<(String, bool)> {
    match activity.live.as_ref() {
        Some(live) if !live.choices.is_empty() => live
            .choices
            .iter()
            .map(|choice| {
                (
                    choice_words(lang, choice),
                    matches!(
                        choice.intent,
                        koru_ai_core::ChoiceIntent::AllowOnce
                            | koru_ai_core::ChoiceIntent::AllowAlways
                    ),
                )
            })
            .collect(),
        _ => vec![
            (t(lang, Key::AiAgentAllow).to_owned(), true),
            (t(lang, Key::AiAgentReject).to_owned(), false),
        ],
    }
}

/// The row's detail: its outcome in the person's language, and, for a
/// failure, why — as the host classified it. The tool's own error text
/// never reaches the chat (UC17).
pub(crate) fn agent_row_detail(activity: &ToolActivity, lang: Lang) -> String {
    let outcome = agent_row_outcome(activity, lang);
    match (activity.status, activity.error_code) {
        (ToolActivityStatus::Failed, Some(code)) => {
            let reason = match code {
                koru_ai_core::ToolErrorCode::PermissionDenied => Key::AiToolFailedDenied,
                koru_ai_core::ToolErrorCode::Cancelled => Key::AiToolFailedCancelled,
                koru_ai_core::ToolErrorCode::ExecutionFailed => Key::AiToolFailedErrored,
            };
            format!("{outcome} · {}", t(lang, reason))
        }
        _ => outcome,
    }
}

/// The most lines of a call's input or output the row shows; the rest is
/// an ellipsis. The stored text is bounded in characters, not lines, and a
/// command's output is often a screen of them.
const CONTENT_LINES: usize = 12;

/// The row's body under its title: the outcome, the failure's own words
/// when the tool gave any, when it ran, and — since schema 8 (UC17) — what
/// the call was asked and what it produced, each under its own heading.
pub(crate) fn agent_row_body(activity: &ToolActivity, lang: Lang, now_ms: i64) -> String {
    let mut lines = vec![agent_row_detail(activity, lang)];
    if let Some(message) = activity
        .error_message
        .as_deref()
        .map(str::trim)
        .filter(|message| !message.is_empty())
    {
        lines.push(message.to_owned());
    }
    lines.push(crate::tool_groups::activity_line(activity, lang, now_ms));
    for (key, content) in [
        (Key::AiToolInput, activity.agent_input.as_deref()),
        (Key::AiToolOutput, activity.agent_output.as_deref()),
    ] {
        let Some(content) = content
            .map(str::trim)
            .filter(|content| !crate::tool_output::says_nothing(content))
        else {
            continue;
        };
        lines.push(format!("{}:", t(lang, key)));
        let mut shown = content.lines().take(CONTENT_LINES + 1).collect::<Vec<_>>();
        if shown.len() > CONTENT_LINES {
            shown.truncate(CONTENT_LINES);
            shown.push("…");
        }
        lines.extend(shown.iter().map(|line| line.to_string()));
    }
    lines.join("\n")
}

pub(crate) fn agent_row_outcome(activity: &ToolActivity, lang: Lang) -> String {
    let key = match (activity.status, activity.approval) {
        (ToolActivityStatus::ApprovalRequired, _) => Key::AiAgentOutcomeWaiting,
        (ToolActivityStatus::Running | ToolActivityStatus::Proposed, _) => {
            Key::AiAgentOutcomeRunning
        }
        (ToolActivityStatus::Complete, ToolApproval::Approved) => Key::AiAgentOutcomeAllowed,
        (ToolActivityStatus::Complete, _) => Key::AiAgentOutcomeDone,
        (ToolActivityStatus::Denied, _) => Key::AiAgentOutcomeRejected,
        (ToolActivityStatus::Failed, _) => Key::AiAgentOutcomeFailed,
        (ToolActivityStatus::Cancelled, _) => Key::AiAgentOutcomeCancelled,
    };
    t(lang, key).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use koru_ai_core::{ChatId, InferenceAttemptId, MessageId, Timestamp, ToolInvocationId};
    use koru_ai_wire::Failure;

    /// An agent wears its product's mark, OpenAI wears Codex's, and Koru's
    /// own providers — and an agent this build has no mark for — wear none,
    /// so the caller's own glyph stands (D22).
    #[test]
    fn a_provider_wears_its_agents_mark_or_none() {
        use koru_draw::brand::{self, ProfileMark};
        assert_eq!(
            provider_mark("agent-claude"),
            Some(ProfileMark::Brand(&brand::CLAUDE))
        );
        assert_eq!(
            provider_mark("agent-codex"),
            Some(ProfileMark::Brand(&brand::OPENAI))
        );
        assert_eq!(
            provider_mark(AiProviderId::OPENAI),
            Some(ProfileMark::Brand(&brand::OPENAI))
        );
        assert_eq!(provider_mark(AiProviderId::KORU), None);
        assert_eq!(provider_mark(AiProviderId::OLLAMA), None);
        assert_eq!(provider_mark("agent-someday"), None);
    }

    fn validation(
        status: ProviderValidationStatus,
        code: Option<&str>,
    ) -> ProviderValidationResponse {
        ProviderValidationResponse {
            provider: AiProviderId::parse("agent-codex").unwrap(),
            status,
            models: Vec::new(),
            selected_model: None,
            failure: code.map(|code| Failure {
                code: code.into(),
                message: String::new(),
                retryable: true,
                details: Default::default(),
            }),
        }
    }

    #[test]
    fn readiness_words_follow_the_closed_codes() {
        assert_eq!(
            AgentStatus::from_validation(&validation(ProviderValidationStatus::Ready, None)),
            AgentStatus::Ready
        );
        assert_eq!(
            AgentStatus::from_validation(&validation(
                ProviderValidationStatus::Unavailable,
                Some("agent_signed_out")
            )),
            AgentStatus::SignedOut
        );
        // A missing adapter is not a missing agent: the picker says what
        // Settings says, and the agent still counts as installed.
        let adapter = AgentStatus::from_validation(&validation(
            ProviderValidationStatus::Unavailable,
            Some("agent_adapter_missing"),
        ));
        assert_eq!(adapter, AgentStatus::AdapterMissing);
        assert_ne!(
            adapter.word(Lang::En),
            AgentStatus::NotInstalled.word(Lang::En)
        );
        assert!(!adapter.selectable());
        assert_eq!(
            AgentStatus::from_validation(&validation(ProviderValidationStatus::Failed, None)),
            AgentStatus::CheckFailed
        );
        assert!(AgentStatus::Ready.word(Lang::En).is_none());
        for lang in Lang::ALL {
            assert!(!AgentStatus::NotInstalled.word(lang).unwrap().is_empty());
        }
    }

    fn model(id: &str, group: &str) -> AgentModelView {
        AgentModelView {
            id: id.into(),
            group: group.into(),
            name: None,
            description: None,
            group_name: None,
            legacy: false,
            reasoning: None,
            context: None,
            fast: None,
        }
    }

    fn named(id: &str, group: &str, name: &str) -> AgentModelView {
        AgentModelView {
            name: Some(name.into()),
            ..model(id, group)
        }
    }

    #[test]
    fn models_group_in_first_seen_order_and_read_by_name_or_formatted_id() {
        let mut deepseek = named("deepseek/v4-pro", "deepseek", "DeepSeek V4 Pro");
        deepseek.group_name = Some("DeepSeek".into());
        let models = vec![
            named("default", "claude", "Default (recommended)"),
            deepseek,
            model("anthropic/claude", "anthropic"),
            model("deepseek/v4-flash", "deepseek"),
        ];
        assert_eq!(
            model_groups(&models),
            vec!["deepseek", "anthropic"],
            "the agent's own default is the Default row, in no group"
        );
        assert_eq!(model_label(&models[1]), "DeepSeek V4 Pro");
        assert_eq!(model_label(&models[3]), "V4 Flash");
        assert_eq!(group_label(&models, "deepseek"), "DeepSeek");
        assert_eq!(group_label(&models, "anthropic"), "Anthropic");
        assert_eq!(
            default_model_label(&models, Lang::En),
            "Default (recommended)"
        );
        assert_eq!(default_model_label(&models[1..], Lang::En), "Default");
        assert_eq!(
            listed_models(&models).count(),
            3,
            "an agent-listed default replaces the synthetic row"
        );
    }

    /// TECHNICAL §8's table, and the edges around it.
    #[test]
    fn a_model_id_is_formatted_by_rule_when_the_agent_sends_no_name() {
        for (id, group, label) in [
            ("claude-opus-4-1", "claude", "Claude Opus 4.1"),
            (
                "claude-sonnet-4-5-20250929",
                "claude",
                "Claude Sonnet 4.5 20250929",
            ),
            ("deepseek/v4-pro", "deepseek", "V4 Pro"),
            ("gpt-5.1-codex-mini", "openai", "Gpt 5.1 Codex Mini"),
            ("kimi-k2-0905", "kimi", "Kimi K2 0905"),
            ("o3-mini-2025-01-31", "openai", "O3 Mini 2025-01-31"),
            ("gpt-4o-2024-08-06-1", "openai", "Gpt 4o 2024-08-06 1"),
            ("model-2025-1-31", "g", "Model 2025 1.31"),
            (
                "openrouter/deepseek/deepseek-chat",
                "openrouter",
                "Deepseek/deepseek Chat",
            ),
            ("vendor/model_name", "other", "Model Name"),
            ("v-1-2-3", "", "V 1.2.3"),
            ("--", "g", "--"),
        ] {
            assert_eq!(fallback_label(id, group), label, "{id} under {group}");
        }
        assert_eq!(
            fallback_label("deepseek", ""),
            "Deepseek",
            "a group heading"
        );
    }

    #[test]
    fn the_chip_names_the_agent_and_a_chosen_models_label_once() {
        let agents = vec![
            AgentProviderView {
                id: AiProviderId::parse("agent-opencode").unwrap(),
                label: "OpenCode".into(),
                steers: false,
            },
            AgentProviderView {
                id: AiProviderId::parse("agent-claude").unwrap(),
                label: "Claude Code".into(),
                steers: false,
            },
        ];
        let opencode = AiProviderId::parse("agent-opencode").unwrap();
        let claude = AiProviderId::parse("agent-claude").unwrap();
        let listed = vec![
            named("opencode/beam-free", "opencode", "Beam Free"),
            named("opus", "claude", "Claude Opus 4.7"),
        ];
        assert_eq!(
            agent_chip_label(&agents, &opencode, AGENT_DEFAULT_MODEL, &listed),
            "OpenCode"
        );
        assert_eq!(
            agent_chip_label(&agents, &opencode, "opencode/beam-free", &listed),
            "OpenCode · Beam Free"
        );
        assert_eq!(
            agent_chip_label(&agents, &opencode, "deepseek/v4-pro", &[]),
            "OpenCode · V4 Pro",
            "a model no longer listed reads as its id formatted"
        );
        assert_eq!(
            agent_chip_label(&agents, &claude, "opus", &listed),
            "Claude Opus 4.7",
            "the brand is not said twice"
        );
    }

    /// **A permission card never offers a button with no words** (the
    /// second window run: *Permission — command_execution · waiting for
    /// you*, its action a solid bar with no label). An adapter may send its
    /// choices with empty labels by contract — they ask the surface for the
    /// intent's words (the Codex adapter's `one_time_approval_choices`) —
    /// and summarize the request by its kind's token: each choice is drawn
    /// in its intent's words, in every language, and a known token is said
    /// in words; the agent's own wording is kept as it is.
    #[test]
    fn empty_choice_labels_say_their_intent_and_a_kind_token_is_said_in_words() {
        let mut asks = row(
            "agent.approval",
            ToolActivityStatus::ApprovalRequired,
            ToolApproval::Pending,
        );
        asks.agent_summary = Some("command_execution".into());
        let choice = |intent, label: &str| koru_ai_core::OfferedChoice {
            id: format!("{intent:?}"),
            intent,
            label: label.into(),
        };
        asks.live = Some(koru_ai_core::AgentActivityLive {
            choices: vec![
                choice(koru_ai_core::ChoiceIntent::AllowOnce, ""),
                choice(koru_ai_core::ChoiceIntent::AllowAlways, " "),
                choice(koru_ai_core::ChoiceIntent::RejectOnce, ""),
                choice(koru_ai_core::ChoiceIntent::RejectAlways, ""),
                choice(koru_ai_core::ChoiceIntent::Unknown, ""),
            ],
            ..Default::default()
        });
        for lang in Lang::ALL {
            let labels = agent_choice_labels(lang, &asks);
            assert_eq!(
                labels,
                vec![
                    (t(lang, Key::AiAgentAllowOnce).to_owned(), true),
                    (t(lang, Key::AiAgentAllowAlways).to_owned(), true),
                    (t(lang, Key::AiAgentReject).to_owned(), false),
                    (t(lang, Key::AiAgentRejectAlways).to_owned(), false),
                    (t(lang, Key::AiAgentChoiceOther).to_owned(), false),
                ],
                "{lang:?}"
            );
            assert!(labels.iter().all(|(words, _)| !words.trim().is_empty()));
            assert_eq!(
                agent_row_title(&asks, lang),
                format!(
                    "{} — {}",
                    t(lang, Key::AiAgentAsks),
                    t(lang, Key::AiAgentAsksRunCommand)
                ),
                "{lang:?}"
            );
        }
        // The agent's own words, when it gave them, are drawn as they are.
        asks.live = Some(koru_ai_core::AgentActivityLive {
            choices: vec![choice(koru_ai_core::ChoiceIntent::AllowOnce, "Yes, run it")],
            ..Default::default()
        });
        assert_eq!(agent_choice_labels(Lang::En, &asks)[0].0, "Yes, run it");
        asks.agent_summary = Some("Run git status?".into());
        assert_eq!(
            agent_row_title(&asks, Lang::En),
            "Permission — Run git status?"
        );
    }

    fn row(tool_name: &str, status: ToolActivityStatus, approval: ToolApproval) -> ToolActivity {
        let now = Timestamp::now();
        ToolActivity {
            id: ToolInvocationId::new(),
            attempt_id: InferenceAttemptId::new(),
            chat_id: ChatId::new(),
            assistant_message_id: MessageId::new(),
            tool_name: tool_name.into(),
            read_only: false,
            status,
            approval,
            proposed_at: now,
            started_at: None,
            completed_at: None,
            result_bytes: None,
            error_code: None,
            target_workspace_id: None,
            target_document_id: None,
            error_message: None,
            agent_label: None,
            agent_summary: None,
            agent_input: None,
            agent_output: None,
            text_offset: None,
            display_target: None,
            live: None,
            parent: None,
        }
    }

    #[test]
    fn an_agent_row_reads_by_kind_and_outcome_once_the_wording_is_gone() {
        let done = row(
            "agent.command",
            ToolActivityStatus::Complete,
            ToolApproval::NotRequired,
        );
        assert!(is_agent_row(&done));
        assert_eq!(agent_row_title(&done, Lang::En), "Ran a command");
        assert_eq!(agent_row_detail(&done, Lang::En), "done");
        let mut failed = row(
            "agent.mcp",
            ToolActivityStatus::Failed,
            ToolApproval::NotRequired,
        );
        failed.error_code = Some(koru_ai_core::ToolErrorCode::ExecutionFailed);
        assert_eq!(
            agent_row_detail(&failed, Lang::En),
            "failed · The tool reported an error"
        );
        failed.error_code = Some(koru_ai_core::ToolErrorCode::PermissionDenied);
        assert_eq!(
            agent_row_detail(&failed, Lang::En),
            "failed · It was not allowed to run"
        );
        // The tool's own words sit between the outcome and the times, and
        // an empty message is no line at all.
        failed.error_message = Some("  Tool not found: koru__list_workspaces ".into());
        let body = agent_row_body(&failed, Lang::En, failed.proposed_at.millis());
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "failed · It was not allowed to run");
        assert_eq!(lines[1], "Tool not found: koru__list_workspaces");
        failed.error_message = Some("   ".into());
        assert_eq!(
            agent_row_body(&failed, Lang::En, failed.proposed_at.millis())
                .lines()
                .count(),
            2
        );
        let allowed = row(
            "agent.approval",
            ToolActivityStatus::Complete,
            ToolApproval::Approved,
        );
        assert_eq!(agent_row_title(&allowed, Lang::En), "Asked permission");
        assert_eq!(agent_row_detail(&allowed, Lang::En), "allowed");
        let mut live = row(
            "agent.tool",
            ToolActivityStatus::Running,
            ToolApproval::NotRequired,
        );
        live.agent_label = Some("Read koru.bat".into());
        assert_eq!(agent_row_title(&live, Lang::En), "Working — Read koru.bat");
        // Stored words survive the turn: the same row, ended, keeps its label.
        live.status = ToolActivityStatus::Complete;
        assert_eq!(agent_row_title(&live, Lang::En), "Read koru.bat");
        let mut asks = row(
            "agent.approval",
            ToolActivityStatus::ApprovalRequired,
            ToolApproval::Pending,
        );
        asks.agent_summary = Some("Run git status?".into());
        assert_eq!(
            agent_row_title(&asks, Lang::En),
            "Permission — Run git status?"
        );
        // UC17: the call's input and output, each under a heading, cut to
        // a screen of lines with an ellipsis.
        let mut ran = row(
            "agent.command",
            ToolActivityStatus::Complete,
            ToolApproval::NotRequired,
        );
        ran.agent_input = Some("git status".into());
        ran.agent_output = Some(
            (1..=20)
                .map(|n| format!("line {n}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let body = agent_row_body(&ran, Lang::En, ran.proposed_at.millis());
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines[2], "Input:");
        assert_eq!(lines[3], "git status");
        assert_eq!(lines[4], "Output:");
        assert_eq!(lines[5], "line 1");
        assert_eq!(lines.len(), 5 + 12 + 1);
        assert_eq!(lines.last().copied(), Some("…"));
        assert!(!is_agent_row(&row(
            "workspace_read",
            ToolActivityStatus::Complete,
            ToolApproval::NotRequired
        )));
    }
}

#[cfg(test)]
mod failure_words {
    use koru_i18n::Lang;

    fn failure(code: &str, message: &str) -> koru_ai_wire::Failure {
        koru_ai_wire::Failure {
            code: code.into(),
            message: message.into(),
            retryable: false,
            details: Default::default(),
        }
    }

    /// A code names the sentence in the person's language; the service's
    /// own words follow when they say more; an unknown code is those words.
    #[test]
    fn a_failure_reads_by_its_code_and_keeps_the_services_words() {
        assert_eq!(
            crate::failure_text(
                &failure("ai_provider", "the agent refused that model."),
                Lang::En,
                &[]
            ),
            "The provider reported an error · the agent refused that model"
        );
        assert_eq!(
            crate::failure_text(
                &failure("ai_network", "Koru could not reach the provider."),
                Lang::En,
                &[]
            ),
            "Koru could not reach the provider"
        );
        assert_eq!(
            crate::failure_text(&failure("ai_rate_limit", ""), Lang::De, &[]),
            "Der Anbieter ist ausgelastet. Versuche es gleich noch einmal"
        );
        assert_eq!(
            crate::failure_text(
                &failure("something_new", "Only the service knows."),
                Lang::En,
                &[]
            ),
            "Only the service knows"
        );
    }

    /// **The chat knows no product's refusal codes.** A Bot's lifecycle
    /// holds and its settling change are the host's to word
    /// (`OwnedConversation::refusals`): handed no words, the chat reads
    /// them as any code it does not know — the service's own words — and
    /// handed a host's table, as the host's sentence alone.
    #[test]
    fn a_hosts_codes_read_as_the_hosts_words_and_only_then() {
        const HOST: crate::owned::Refusals = &[
            ("bot_archived", koru_i18n::Key::BotsErrArchived),
            ("bot_lifecycle_pending", koru_i18n::Key::BotsErrPending),
        ];
        for code in ["bot_archived", "bot_lifecycle_pending"] {
            let refused = failure(code, "The owner's English developer text.");
            assert_eq!(
                crate::failure_text(&refused, Lang::En, &[]),
                "The owner's English developer text",
                "{code}: an ordinary chat"
            );
            let key = HOST.iter().find(|(c, _)| *c == code).unwrap().1;
            for lang in Lang::ALL {
                assert_eq!(
                    crate::failure_text(&refused, lang, HOST),
                    koru_i18n::t(lang, key),
                    "{code} {lang:?}"
                );
            }
        }
    }
}

pub(crate) fn is_agent_provider_str(provider: &str) -> bool {
    provider.starts_with("agent-")
}

/// **The mark a provider wears**, by its id: an agent's brand by its kind
/// (`agent-claude` wears Claude's), OpenAI's for OpenAI — Codex's face, one
/// product — and `None` for Koru's own providers and an agent this build has
/// no mark for, where the caller keeps its own glyph.
///
/// The one mapping, so the model picker's rail and a chat tab (D22) cannot
/// give one agent two faces. It is `koru_draw::brand::for_profile` over the
/// session layer's profile key, which an agent's id carries after `agent-`.
/// The agent key a provider id names — `agent-claude` is `claude` — the key
/// the host's *Agent providers* setting turns agents off by.
pub fn agent_key(provider: &AiProviderId) -> Option<&str> {
    provider.as_str().strip_prefix("agent-")
}

pub fn provider_mark(provider: &str) -> Option<koru_draw::brand::ProfileMark> {
    let key = match provider.strip_prefix("agent-") {
        Some(kind) => kind,
        None if provider == AiProviderId::OPENAI => "codex",
        None => return None,
    };
    koru_draw::brand::for_profile(key)
}

/// How often a running check is asked about while it is in view.
const AGENT_CHECK_FOLLOW_UP: std::time::Duration = std::time::Duration::from_millis(1500);

/// Hit-test parts for offered choices start here; 1–3 are the workspace
/// tool's fixed buttons and 0 is the row itself.
pub(crate) const CHOICE_PART_BASE: u8 = 10;

pub(crate) fn offered_choice_count(activity: &ToolActivity) -> usize {
    activity.live.as_ref().map_or(0, |live| live.choices.len())
}

/// The buttons an agent's permission request offers, stacked so a long
/// label in any language keeps its full width. With no offered choices the
/// legacy pair, allow and reject, stands in.
pub(crate) fn agent_choice_rects(row: crate::Rect, activity: &ToolActivity) -> Vec<crate::Rect> {
    let count = offered_choice_count(activity).max(2);
    let top = row.y + row.h - count as f32 * (crate::BUTTON_H + 6.0) - 2.0;
    (0..count)
        .map(|index| {
            crate::Rect::new(
                row.x + 10.0,
                top + index as f32 * (crate::BUTTON_H + 6.0),
                (row.w - 20.0).max(1.0),
                crate::BUTTON_H,
            )
        })
        .collect()
}

pub(crate) fn agent_choice_at(
    row: crate::Rect,
    activity: &ToolActivity,
    x: f32,
    y: f32,
) -> Option<u8> {
    agent_choice_rects(row, activity)
        .into_iter()
        .position(|rect| rect.contains(x, y))
        .map(|index| CHOICE_PART_BASE + index as u8)
}

impl crate::ChatSurface {
    /// The provider the open setup card is about, for validation answers.
    pub(crate) fn setup_provider_id(&self) -> Option<AiProviderId> {
        match self.setup_provider {
            crate::SetupProvider::OpenAi => AiProviderId::parse(AiProviderId::OPENAI).ok(),
            crate::SetupProvider::Ollama => AiProviderId::parse(AiProviderId::OLLAMA).ok(),
            crate::SetupProvider::Koru => AiProviderId::parse(AiProviderId::KORU).ok(),
            crate::SetupProvider::Agents => self.setup_agent.clone(),
        }
    }

    /// An agent model's levels, as its agent's listing carries them; `None`
    /// for any other provider, and for a model listed with none.
    pub(crate) fn agent_model_control(
        &self,
        model: &koru_ai_core::ModelSelection,
    ) -> Option<&koru_ai_core::ReasoningControl> {
        if !is_agent_provider(&model.provider) {
            return None;
        }
        find_listed(
            self.listed_agent_models(&model.provider),
            &model.requested_model,
        )
        .and_then(|(listed, _)| listed.reasoning.as_ref())
    }

    /// The models listed for `agent`, empty while none are known.
    pub(crate) fn listed_agent_models(&self, agent: &AiProviderId) -> &[AgentModelView] {
        match self.agent_models.get(agent) {
            Some(AgentModels::Listed(models)) => models,
            _ => &[],
        }
    }

    pub(crate) fn close_picker(&mut self) {
        self.chat_model_open = false;
        self.handoff_choice = None;
        self.picker.release_drag();
        self.picker_tooltip.clear();
    }

    /// Ask for every agent's models, so the picker opens on lists already
    /// known (agent-models D8): when settings arrive, and each time the
    /// picker opens. The host answers from memory.
    pub(crate) fn prefetch_agent_models(&mut self) {
        let agents: Vec<AiProviderId> = self
            .settings
            .as_ref()
            .map(|settings| {
                settings
                    .agents
                    .iter()
                    .map(|agent| agent.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for agent in agents {
            self.ask_agent_models(agent);
        }
    }

    /// Ask for one agent's models unless an ask is already out. A list on
    /// screen stays while the answer is on its way; only an agent with no
    /// list reads *Listing models…*.
    pub(crate) fn ask_agent_models(&mut self, agent: AiProviderId) {
        if self.agent_models_asked.contains(&agent) {
            return;
        }
        if !matches!(self.agent_models.get(&agent), Some(AgentModels::Listed(_))) {
            self.agent_models
                .insert(agent.clone(), AgentModels::Loading);
        }
        // Straight to the reader: a background ask is not something the
        // person is waiting on, so it neither marks the surface busy nor
        // clears its status line.
        let sent = self.reader.as_ref().is_some_and(|reader| {
            reader
                .send(crate::reader::Command::DiscoverModels(agent.clone()))
                .is_ok()
        });
        if sent {
            self.agent_models_asked.insert(agent);
        }
    }

    /// Ask the service how ready each agent is; the answers arrive as
    /// validations and fill `agent_status`. Cheap: the service answers from
    /// a cached snapshot.
    pub fn refresh_agent_status(&mut self) {
        self.agent_status_asked = Some(std::time::Instant::now());
        let ids: Vec<AiProviderId> = self
            .settings
            .as_ref()
            .map(|settings| {
                settings
                    .agents
                    .iter()
                    .map(|agent| agent.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            self.agent_status
                .entry(id.clone())
                .or_insert(AgentStatus::Checking);
            // Nobody waits for it, so a full queue is nothing to report: one
            // that did not fit still reads as checking, and is asked again.
            self.send_model_prefetch(id);
        }
    }

    /// While the picker or the *Local agents* card is showing, or words wait to
    /// be sent, and some agent is still being checked, ask again every little while: the service
    /// answers from a cached snapshot, and a re-probe it asked the host for
    /// lands there without anyone pressing anything.
    pub(crate) fn follow_agent_checks(&mut self, now: std::time::Instant) {
        let showing = self.chat_model_open
            || self.waits_to_send()
            || (self.setup_open && self.setup_provider == crate::SetupProvider::Agents);
        if !showing
            || !self
                .agent_status
                .values()
                .any(|status| *status == AgentStatus::Checking)
            || self
                .agent_status_asked
                .is_some_and(|asked| now.duration_since(asked) < AGENT_CHECK_FOLLOW_UP)
        {
            return;
        }
        self.refresh_agent_status();
    }

    /// Make a local agent the one who answers this chat, on the model
    /// named or its own default — or, with no chat yet, the one a new chat
    /// is made with. Only offered on a chat with no message yet, and only
    /// for an agent that is ready. The chat keeps its level when the new
    /// model offers it, and is back on *Default* otherwise (D18).
    ///
    /// **A begun chat keeps its agent**: another of that agent's models
    /// only, from its next message, and only where its host takes one
    /// ([`Self::model_locked`]). While a reply runs, a note over the picker
    /// says the model is the next message's; the reply keeps its own.
    pub(crate) fn choose_agent_model(
        &mut self,
        agent: AiProviderId,
        requested_model: String,
    ) -> bool {
        let begun = self
            .transcript
            .as_ref()
            .is_some_and(|transcript| !chat_is_empty(Some(transcript)));
        // **Another agent (or a staged account switch), where the owner takes
        // handoffs**: chosen, not sent — the picker offers its levels, the
        // note and *Switch*. Back on the chat's own agent without a staged
        // account switch, the choice is let go.
        if begun
            && self
                .owned
                .as_ref()
                .is_some_and(|owned| owned.offers.handoff)
        {
            let on = self
                .transcript
                .as_ref()
                .is_some_and(|transcript| transcript.chat.current_model.provider == agent);
            if !on {
                let (account, account_label, note) = match &self.handoff_choice {
                    Some(existing) if existing.model.provider == agent => (
                        existing.account.clone(),
                        existing.account_label.clone(),
                        existing.note,
                    ),
                    Some(existing) => (None, None, existing.note),
                    None => (None, None, self.handoff_note_default()),
                };
                self.handoff_choice = Some(crate::model_picker::HandoffChoice {
                    model: koru_ai_core::ModelSelection {
                        provider: agent,
                        requested_model,
                        default_reasoning: koru_ai_core::ReasoningChoice::Default,
                    },
                    account,
                    account_label,
                    note,
                });
                return true;
            }
            if let Some(staged) = &mut self.handoff_choice
                && staged.model.provider == agent
                && staged.account.is_some()
            {
                staged.model.requested_model = requested_model;
                return true;
            }
            self.handoff_choice = None;
        }
        // *Default* names no model a live session could be moved to: the
        // agent decides it when a session starts.
        if begun
            && (self.model_locked()
                || requested_model == koru_ai_core::AGENT_DEFAULT_MODEL
                || self.transcript.as_ref().is_some_and(|transcript| {
                    let current = &transcript.chat.current_model;
                    current.provider != agent || current.requested_model == requested_model
                }))
        {
            return true;
        }
        let name = (begun
            && (self.reply_busy() || self.managed.as_ref().is_some_and(|state| state.running())))
        .then(|| self.agent_model_name(&agent, &requested_model));
        let mut model = koru_ai_core::ModelSelection {
            provider: agent,
            requested_model,
            default_reasoning: koru_ai_core::ReasoningChoice::Default,
        };
        let current = self
            .transcript
            .as_ref()
            .map(|transcript| transcript.chat.current_model.default_reasoning);
        if let (Some(current), Some(control)) = (current, self.agent_model_control(&model))
            && crate::effort::stops(control).contains(&current)
        {
            model.default_reasoning = current;
        }
        let chosen = self.start_chat_on(model);
        if chosen && let Some(name) = name {
            self.announce_model_next_message(&name);
        }
        chosen
    }

    /// Answer an agent's permission request by the choice clicked.
    pub(crate) fn decide_agent_choice(
        &mut self,
        tool: koru_ai_core::ToolInvocationId,
        part: u8,
    ) -> bool {
        let Some(activity) = self.transcript.as_ref().and_then(|transcript| {
            transcript
                .tool_activities
                .iter()
                .find(|activity| activity.id == tool)
        }) else {
            return false;
        };
        let index = (part - CHOICE_PART_BASE) as usize;
        let choices = activity
            .live
            .as_ref()
            .map(|live| live.choices.as_slice())
            .unwrap_or_default();
        if choices.is_empty() {
            // The legacy pair: allow, then reject.
            return match index {
                0 => self.send_command(crate::reader::Command::ApproveTool(tool)),
                1 => self.send_command(crate::reader::Command::DenyTool(tool)),
                _ => false,
            };
        }
        let Some(choice) = choices.get(index) else {
            return false;
        };
        let approve = matches!(
            choice.intent,
            koru_ai_core::ChoiceIntent::AllowOnce | koru_ai_core::ChoiceIntent::AllowAlways
        );
        self.send_command(crate::reader::Command::DecideTool(
            tool,
            choice.id.clone(),
            approve,
        ))
    }

    /// **Turn coding agents off on this machine** (Settings → Coding → Agent
    /// providers): the keys of the agents turned off. A hidden agent leaves
    /// the picker's rail and the setup card; a chat already on one keeps it
    /// and keeps working. Answers whether anything moved.
    pub fn set_hidden_agents(&mut self, keys: impl IntoIterator<Item = String>) -> bool {
        let keys: std::collections::HashSet<String> = keys.into_iter().collect();
        let moved = self.hidden_agents != keys;
        self.hidden_agents = keys;
        moved
    }

    /// **Where a new chat starts** (Settings → Coding → Agent providers), as
    /// the host's settings hold it. Only a new chat reads it; a chat that
    /// exists keeps its own mode. Answers whether anything moved.
    pub fn set_agent_defaults(&mut self, defaults: AgentDefaults) -> bool {
        let moved = self.agent_defaults != defaults;
        self.agent_defaults = defaults;
        moved
    }

    /// **The agent a new chat starts with** (D40): the default agent, while
    /// it is listed, turned on and not known to be missing from this
    /// computer. `None` is *Auto* — the last agent used — which is also
    /// where a default that cannot be had falls back.
    pub(crate) fn default_agent_provider(&self) -> Option<AiProviderId> {
        let key = self.agent_defaults.agent.as_deref()?;
        let agent = self
            .settings
            .as_ref()?
            .agents
            .iter()
            .find(|agent| agent_key(&agent.id) == Some(key))?;
        let installed = self.agent_status.get(&agent.id) != Some(&AgentStatus::NotInstalled);
        (self.agent_shown(&agent.id) && installed).then(|| agent.id.clone())
    }

    /// **The order the agents are listed in** (Settings → Coding → Agent
    /// providers), by key: the picker's rail and the setup card follow it.
    /// An agent it does not name follows the ones it does, in the service's
    /// order. Answers whether anything moved.
    pub fn set_agent_order(&mut self, keys: impl IntoIterator<Item = String>) -> bool {
        let keys: Vec<String> = keys.into_iter().collect();
        let moved = self.agent_order != keys;
        self.agent_order = keys;
        moved
    }

    /// The service's agents in the person's order.
    pub(crate) fn ordered_agents(&self) -> Vec<&AgentProviderView> {
        ordered_views(self.settings.as_ref(), &self.agent_order)
    }

    /// Whether `agent` is offered as a choice: not turned off.
    pub(crate) fn agent_shown(&self, agent: &AiProviderId) -> bool {
        agent_key(agent).is_none_or(|key| !self.hidden_agents.contains(key))
    }

    /// The Settings card's agent rows: one per agent, its name and its
    /// readiness word, the picked one tinted.
    pub(crate) fn agent_row_rects(&self, area: crate::Rect) -> Vec<(AiProviderId, crate::Rect)> {
        self.ordered_agents()
            .into_iter()
            .filter(|agent| self.agent_shown(&agent.id))
            .enumerate()
            .map(|(index, agent)| {
                (
                    agent.id.clone(),
                    crate::Rect::new(area.x, area.y + index as f32 * 34.0, area.w, 30.0),
                )
            })
            .collect()
    }

    /// The agent row under the pointer on the *Local agents* card.
    pub(crate) fn agent_row_at(&self, x: f32, y: f32) -> Option<usize> {
        let area = self.field_rects()[0];
        self.agent_row_rects(area)
            .iter()
            .position(|(_, rect)| rect.contains(x, y))
    }

    /// How much taller the card is than the two fields the others show:
    /// the rows, plus a breath before the buttons under them.
    pub(crate) fn agents_gap(&self) -> f32 {
        if self.setup_provider != crate::SetupProvider::Agents {
            return 0.0;
        }
        let rows = self.settings.as_ref().map_or(0, |settings| {
            settings
                .agents
                .iter()
                .filter(|agent| self.agent_shown(&agent.id))
                .count()
        });
        (rows as f32 * 34.0 + 16.0 - 134.0).max(0.0)
    }

    /// *Kimi — Needs a supported version*: the row's own words as the status
    /// line, for a pick or a save the agent's readiness refuses.
    pub(crate) fn agent_not_ready_line(&self, agent: &AiProviderId) -> Option<String> {
        let agents = self
            .settings
            .as_ref()
            .map(|settings| settings.agents.as_slice())
            .unwrap_or_default();
        let word = self
            .agent_status
            .get(agent)
            .copied()
            .unwrap_or(AgentStatus::Checking)
            .word(self.lang)?;
        Some(format!("{} — {word}", agent_label(agents, agent)))
    }

    /// A row that is ready is picked; one that is not says why and is not.
    pub(crate) fn click_agent_row(&mut self, x: f32, y: f32) -> bool {
        let Some(index) = self.agent_row_at(x, y) else {
            return false;
        };
        let area = self.field_rects()[0];
        let Some((agent, _)) = self.agent_row_rects(area).into_iter().nth(index) else {
            return false;
        };
        if self
            .agent_status
            .get(&agent)
            .is_some_and(|status| status.selectable())
        {
            self.setup_agent = Some(agent);
            self.status = None;
        } else {
            self.status = self.agent_not_ready_line(&agent);
        }
        true
    }

    pub(crate) fn draw_agent_rows(
        &mut self,
        canvas: &mut vello::Scene,
        root: vello::kurbo::Affine,
        area: crate::Rect,
    ) {
        let p = crate::theme::p();
        let hint = self.engine.simple_layout_wrapped(
            &t(self.lang, Key::AiAgentsSettingsHint),
            crate::role::meta(),
            area.w,
        );
        crate::scene::draw_layout(canvas, root, &hint, area.x, area.y - 30.0, Some(p.text_dim));
        let rows = self.agent_row_rects(area);
        let agents = self
            .settings
            .as_ref()
            .map(|settings| settings.agents.clone())
            .unwrap_or_default();
        for (agent, rect) in rows {
            let status = self
                .agent_status
                .get(&agent)
                .copied()
                .unwrap_or(AgentStatus::Checking);
            let selected = self.setup_agent.as_ref() == Some(&agent);
            if selected || rect.contains(self.pointer.0, self.pointer.1) {
                crate::scene::fill(
                    canvas,
                    root,
                    if selected {
                        p.row_selected
                    } else {
                        p.hover_tint
                    },
                    &crate::scene::rrect(rect.x, rect.y, rect.w, rect.h, 4.0),
                );
            }
            let line = self
                .engine
                .simple_layout(&agent_label(&agents, &agent), crate::role::row());
            crate::scene::draw_layout_first_line(
                canvas,
                root,
                &line,
                rect.x + 8.0,
                rect.y + (rect.h - line.height()) * 0.5,
                Some(if status.selectable() {
                    p.text
                } else {
                    p.text_dim
                }),
            );
            if let Some(word) = status.word(self.lang) {
                let word = self.engine.simple_layout(&word, crate::role::meta());
                crate::scene::draw_layout_first_line(
                    canvas,
                    root,
                    &word,
                    rect.x + rect.w - word.width() - 8.0,
                    rect.y + (rect.h - word.height()) * 0.5,
                    Some(p.text_dim),
                );
            }
        }
    }
}

/// The choices an agent offered for a pending permission request, as
/// buttons under the row; a rejection reads as the secondary style.
pub(crate) fn draw_agent_choices(
    canvas: &mut vello::Scene,
    root: vello::kurbo::Affine,
    engine: &mut crate::TextEngine,
    lang: Lang,
    pointer: (f32, f32),
    row: crate::Rect,
    activity: &ToolActivity,
) {
    let rects = agent_choice_rects(row, activity);
    let choices = agent_choice_labels(lang, activity);
    for (rect, (label, allows)) in rects.into_iter().zip(choices) {
        crate::draw_surface_button(
            canvas,
            root,
            engine,
            rect,
            &label,
            if allows {
                crate::ButtonRole::Primary
            } else {
                crate::ButtonRole::Secondary
            },
            rect.contains(pointer.0, pointer.1),
            false,
        );
    }
}
