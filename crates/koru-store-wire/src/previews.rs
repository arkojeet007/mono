// SPDX-License-Identifier: MPL-2.0

//! `POST /v1/previews` and `POST /v1/previews/times` — what a Library card
//! draws and what the Library sorts by (Library PLAN.final §5.4–§5.5).
//!
//! Both answer from the projection's read model and open no document. The
//! first is asked for the cards in view; the second once per workspace, so a
//! grid can sort by *last changed* before it knows which cards are in view.

use koru_store_core::ids::{DocumentId, WorkspaceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most documents one previews request may name — a screenful of cards
/// and the next one, not a workspace.
pub const MAX_DOCUMENTS: usize = 120;

/// `POST /v1/previews`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewQuery {
    /// The documents whose cards are in view, at most [`MAX_DOCUMENTS`].
    pub documents: Vec<DocumentId>,
    /// The most nodes each preview carries. Clamped by the store.
    pub nodes: usize,
}

/// The answer to [`PreviewQuery`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewResponse {
    /// One per document the read model holds, in the order asked. A document
    /// it has not reached yet is absent, and its card keeps showing its title.
    pub previews: Vec<DocumentPreview>,
    /// `false` when this store has no read model at all: nothing will arrive,
    /// and a card should not wait for it.
    pub projected: bool,
}

/// One document as a card draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentPreview {
    pub document: DocumentId,
    /// The read model's revision of the document, hex-encoded: what a cache
    /// keys on, so a card is laid out again only when the document moved.
    pub revision: String,
    /// When its content last changed, in milliseconds since the epoch.
    pub modified_at: i64,
    pub nodes: Vec<PreviewNode>,
}

/// One node of a preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PreviewNode {
    pub depth: usize,
    /// The node kind's stored token: `paragraph`, `image`, `table`, …
    pub kind: String,
    /// The node's text, cut to a card's worth of characters.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_style: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
    /// The content hash an image's (or a file's) bytes live at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Where a canvas puts the node; absent on a page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<NodePlace>,
}

/// A node's place on a canvas, in canvas units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NodePlace {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<i32>,
}

/// `POST /v1/previews/times`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModifiedTimesQuery {
    pub workspace: WorkspaceId,
}

/// The answer to [`ModifiedTimesQuery`]: every document the read model holds
/// in the workspace, with when its content last changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModifiedTimesResponse {
    pub times: Vec<ModifiedTime>,
    pub projected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModifiedTime {
    pub document: DocumentId,
    pub modified_at: i64,
}
