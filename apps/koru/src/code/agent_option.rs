// SPDX-License-Identifier: MPL-2.0

//! One coding agent, as the Code forms offer it.

/// One selectable coding agent offered by the Code project / worktree / session forms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOption {
    pub id: String,
    pub label: String,
    pub model: String,
    pub mode: String,
    pub ready: bool,
    pub readiness: koru_ai_ui::agent_catalog::config::picker::Readiness,
    pub reasoning: koru_ai_core::ReasoningChoice,
    pub fast: Option<bool>,
}
