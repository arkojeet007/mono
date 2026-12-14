// SPDX-License-Identifier: MPL-2.0
//! The immutable trigger and optional background documents captured at Assign.
//! Neither carries an access grant. All identifiers are checked by the gateway.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EntityOrigin {
    pub entity_kind: String,
    pub workspace_id: Uuid,
    pub document_id: Uuid,
    pub node_id: Option<Uuid>,
    pub title_snapshot: String,
    pub excerpt_snapshot: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SuppliedContextRef {
    pub workspace_id: Uuid,
    pub document_id: Uuid,
    pub title: String,
}

/// Keyset order for authoritative discovery, including missing inline objects.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(rename = "BotAssignmentOriginCursor"))]
pub struct OriginCursor {
    pub node_id: Option<Uuid>,
    pub thread: Uuid,
}
