// SPDX-License-Identifier: MPL-2.0

//! **What a Library card draws, and what the Library sorts by** (Library
//! PLAN.final §5.4–§5.5).
//!
//! Two questions, both answered from rows this database already holds — no
//! document is opened for either:
//!
//! - [`Projections::previews`]: the first nodes of each named document, in
//!   reading order, cut to what a card at thumbnail size can show. A page's
//!   blocks with their heading level, list style and checkbox; a canvas's
//!   cards with their place ([`NodePlace`], schema 9); a file's own blob.
//!   Asked for the cards in view, never for a whole workspace.
//! - [`Projections::modified_times`]: every document's last-changed time in a
//!   workspace, one indexed scan of `documents` with no node walk — what lets a
//!   grid sort by *last changed* before it knows which cards it will draw.
//!
//! **The bin is left out** of a preview: a card shows what a person would
//! see on opening the document, and a node in its own bin is not that.

use koru_store_core::ids::{DocumentId, WorkspaceId};
use rusqlite::{OptionalExtension, params};

use super::{Projections, Result, place_of};
use crate::model::NodePlace;

/// The most nodes one preview carries, whatever is asked: a canvas card is a
/// thumbnail, and a thumbnail of more than this many cards is noise.
pub const MAX_PREVIEW_NODES: usize = 200;
/// The most characters of one node's text a preview carries. A card's line is
/// a few dozen characters wide; this leaves room for wrapping and nothing more.
pub const PREVIEW_TEXT_CHARS: usize = 160;

/// One document as a card draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentPreview {
    pub document: DocumentId,
    /// The projection's revision of the document — what a cache keys on, so a
    /// card is laid out again only when the document moved.
    pub revision: Vec<u8>,
    /// When the document's content last changed, in milliseconds.
    pub modified_at: i64,
    pub nodes: Vec<PreviewNode>,
}

/// One node of a preview: the fields a miniature needs, and no more.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewNode {
    pub depth: usize,
    pub kind: String,
    /// Cut to [`PREVIEW_TEXT_CHARS`] characters — characters, never bytes.
    pub text: String,
    pub heading: Option<u8>,
    pub list_style: Option<String>,
    pub done: bool,
    pub blob: Option<String>,
    pub mime: Option<String>,
    pub place: Option<NodePlace>,
}

impl Projections {
    /// Previews of `documents`, in the order asked, each with at most `limit`
    /// nodes (clamped to [`MAX_PREVIEW_NODES`]). A document the projector has
    /// not reached is simply absent: its card shows its title until it has.
    pub fn previews(&self, documents: &[DocumentId], limit: usize) -> Result<Vec<DocumentPreview>> {
        let limit = limit.clamp(1, MAX_PREVIEW_NODES) as i64;
        let mut head = self.db.prepare_cached(
            "SELECT source_revision, modified_at FROM documents WHERE document_id = ?1",
        )?;
        let mut rows = self.db.prepare_cached(
            "SELECT depth, kind, substr(text, 1, ?2), heading, list_style, done, blob, mime,
                    at_x, at_y, ext_w, ext_h
             FROM nodes WHERE document_id = ?1 AND in_trash = 0
             ORDER BY seq LIMIT ?3",
        )?;
        let mut answer = Vec::with_capacity(documents.len());
        for document in documents {
            let id = document.to_storage();
            let Some((revision, modified_at)) = head
                .query_row(params![id], |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
                })
                .optional()?
            else {
                continue;
            };
            let nodes = rows
                .query_map(params![id, PREVIEW_TEXT_CHARS as i64, limit], |r| {
                    Ok(PreviewNode {
                        depth: r.get::<_, i64>(0)? as usize,
                        kind: r.get(1)?,
                        text: r.get(2)?,
                        heading: r.get::<_, Option<i64>>(3)?.map(|h| h as u8),
                        list_style: r.get(4)?,
                        done: r.get::<_, i64>(5)? != 0,
                        blob: r.get(6)?,
                        mime: r.get(7)?,
                        place: place_of(r, 8)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            answer.push(DocumentPreview {
                document: *document,
                revision,
                modified_at,
                nodes,
            });
        }
        Ok(answer)
    }

    /// Every projected document of `workspace` with when its content last
    /// changed, in milliseconds. One scan of the `documents_workspace` index.
    pub fn modified_times(&self, workspace: WorkspaceId) -> Result<Vec<(DocumentId, i64)>> {
        let mut q = self.db.prepare_cached(
            "SELECT document_id, modified_at FROM documents WHERE workspace_id = ?1",
        )?;
        let rows = q.query_map(params![workspace.to_storage()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut answer = Vec::new();
        for row in rows {
            let (id, at) = row?;
            if let Some(id) = DocumentId::parse(&id) {
                answer.push((id, at));
            }
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests;
