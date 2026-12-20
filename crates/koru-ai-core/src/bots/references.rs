// SPDX-License-Identifier: MPL-2.0
//! Bounded projections shared by inline references and the main chat timeline.

use crate::ChatId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_REFERENCE_TARGETS: usize = 64;
pub const MAX_REFERENCE_BYTES: usize = 2560;

/// The exact autonomous obligation waiting behind a Room's exhausted budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoomHopPause {
    pub thread: Uuid,
    pub target: Uuid,
    pub hop_count: u64,
    pub hop_limit: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReferenceTarget {
    Conversation { thread: ChatId },
    RoutineOccurrence { thread: ChatId, occurrence: Uuid },
}

impl ReferenceTarget {
    pub fn thread(self) -> ChatId {
        match self {
            Self::Conversation { thread } | Self::RoutineOccurrence { thread, .. } => thread,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Pending,
    Linked,
    Unlinked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReferenceStatus {
    Idle,
    Working,
    NeedsYou,
    Replied,
    Stopped,
    Failed,
    Skipped,
    Missed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Document,
    File,
    Image,
}

/// Keyset cursor for the same document-first order as the primary artifact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ArtifactCursor {
    pub document: bool,
    pub updated_at_ms: i64,
    pub id: Uuid,
}

/// On-demand projection. File names are sanitized labels. Opening the
/// original requires a fresh authorization on the owning thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThreadArtifact {
    pub id: Uuid,
    #[serde(default)]
    pub bot: Option<Uuid>,
    #[serde(default)]
    pub bot_name_snapshot: String,
    pub kind: ArtifactKind,
    pub title: String,
    pub workspace_id: Option<Uuid>,
    pub document_id: Option<Uuid>,
    pub attachment_id: Option<Uuid>,
    pub mime_type: Option<String>,
    pub byte_count: Option<u64>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceParticipant {
    pub bot_id: Uuid,
    pub name: String,
    pub avatar: Option<u8>,
    #[serde(default)]
    pub active: bool,
    /// Only permanent deletion removes membership. A temporarily archived
    /// or trashed Bot is inactive and retains its identity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

/// A Room remains workspace-owned even when no Bot remains to run it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoomInfo {
    pub workspace_id: Uuid,
    pub lead_bot: Option<Uuid>,
    pub last_active_bot: Option<Uuid>,
    pub hop_count: u32,
    pub hop_limit: u32,
    pub paused_reason: Option<String>,
    pub pause_target: Option<Uuid>,
    pub queue_target: Option<Uuid>,
    pub participants: Vec<ReferenceParticipant>,
}

/// A durable thread without requiring a Bot configuration or live model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoomThread {
    pub thread: Uuid,
    pub bot: Option<Uuid>,
    pub settings_revision: Option<u64>,
    pub title: String,
    pub revision: u64,
    pub lifecycle: String,
    pub held_by: Option<Uuid>,
    pub updated_at_ms: i64,
    pub room: RoomInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceOrigin {
    pub entity_kind: String,
    pub workspace_id: Uuid,
    pub document_id: Option<Uuid>,
    pub node_id: Option<Uuid>,
    pub title_snapshot: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceArtifact {
    pub id: Uuid,
    pub kind: ArtifactKind,
    pub title: String,
    pub workspace_id: Option<Uuid>,
    pub document_id: Option<Uuid>,
    pub attachment_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceSummary {
    pub target: ReferenceTarget,
    pub status: ReferenceStatus,
    pub duration_ms: Option<u64>,
    pub reply: Option<Uuid>,
    /// The newest published Bot reply in the whole conversation. The task
    /// being summarized has its own separate reply above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest_reply: Option<super::threads::ReplyPosition>,
    pub artifact_count: u64,
    pub primary_artifact: Option<ReferenceArtifact>,
    pub title: String,
    pub participants: Vec<ReferenceParticipant>,
    pub origin: Option<ReferenceOrigin>,
    pub link_state: Option<LinkState>,
    pub updated_at_ms: i64,
}
