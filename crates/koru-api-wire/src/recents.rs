// SPDX-License-Identifier: MPL-2.0

//! What this device opened lately: the launcher's Recent list.

use koru_ai_core::{ProfileId, WorkspaceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The nine kinds of tab that are worth coming back to. Views one click away
/// in the sidebar are not recorded.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecentKind {
    Document,
    Canvas,
    TaskList,
    Task,
    Chat,
    Bot,
    Shell,
    AgentTerminal,
    Settings,
}

impl RecentKind {
    pub const ALL: [Self; 9] = [
        Self::Document,
        Self::Canvas,
        Self::TaskList,
        Self::Task,
        Self::Chat,
        Self::Bot,
        Self::Shell,
        Self::AgentTerminal,
        Self::Settings,
    ];

    /// The stored and wire spelling.
    pub fn token(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Canvas => "canvas",
            Self::TaskList => "task_list",
            Self::Task => "task",
            Self::Chat => "chat",
            Self::Bot => "bot",
            Self::Shell => "shell",
            Self::AgentTerminal => "agent_terminal",
            Self::Settings => "settings",
        }
    }

    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.token() == token)
    }
}

/// One thing opened on this device, newest first in an answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecentItem {
    pub kind: RecentKind,
    pub profile_id: ProfileId,
    /// Absent for what belongs to the profile and not to one workspace: an AI
    /// chat, a settings page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    /// A document, list, chat or Bot id, a terminal profile's key, or a
    /// settings page's token.
    pub target_id: String,
    /// The task's node id, or a terminal's working folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_id: Option<String>,
    /// For showing "5 min ago". The list's order is the answer's order.
    pub opened_at_ms: i64,
    /// Its name right now, for what the gateway can ask about. Absent for
    /// settings and terminals, whose names the host has, and for anything
    /// whose owner did not answer in time. An untitled thing is `Some("")`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// `POST /v1/recents`: the person just opened this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordRecent {
    pub kind: RecentKind,
    pub profile_id: ProfileId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    pub target_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_id: Option<String>,
}

/// The answer to [`RecordRecent`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedRecent {
    pub opened_at_ms: i64,
}

/// `DELETE /v1/recents`: forget everything this profile opened, in every one
/// of its workspaces. Other profiles keep theirs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClearRecents {
    pub profile_id: ProfileId,
}

/// The answer to [`ClearRecents`]. `cleared_at_ms` is a token to compare for
/// difference, never for order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClearedRecents {
    pub cleared_at_ms: i64,
}
