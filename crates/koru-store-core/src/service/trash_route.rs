// SPDX-License-Identifier: MPL-2.0
//! Putting one listed page in Trash, as a public route asks it.
//!
//! `POST /v1/workspaces/{id}/documents/{document}/trash` is what the web
//! clipper's Undo calls (`docs/features/web-clipper/TECHNICAL.final.md` §10
//! "Trash", D39). It does what deleting a page in Koru does, and answers in
//! its own words when there is nothing to do:
//!
//! - **already in Trash**, by its own stamp or an ancestor's:
//!   `document_in_trash`. A repeated Undo is told the work is done, and the
//!   page is not stamped a second time.
//! - **removed**: this workspace's list once held it and no longer does, or
//!   a purge event names it: `document_removed`.
//! - **never this workspace's**: `document_not_found`.
//!
//! Every answer is read from the list **after** its earlier changes are
//! written (row S0), so a change that was accepted and is still waiting
//! can neither make the page look already in Trash nor be left out of what
//! this one is stored against.

use super::*;
use crate::manifest::HeldBefore;

/// What [`Store::trash_listed_document`] did once the list's earlier changes
/// were written.
#[derive(Debug)]
pub struct TrashAnswer {
    /// Done, or why not: `document_in_trash`, `document_removed`,
    /// `document_not_found`, or the error that stopped Undo's own change.
    pub outcome: Result<()>,
    /// The bytes for the list's room, from its durable version before the
    /// first write: the earlier changes that write drained, and this change
    /// when it was made. **Sent whatever the outcome**, since a window never
    /// told of a drained change would otherwise not learn it from any later
    /// message, each of which starts after it. Empty when there is nothing.
    pub room: Vec<u8>,
}

impl<C: Catalog, B: Backend> Store<C, B> {
    /// Put `document` in Trash in `workspace`, if this workspace lists it
    /// outside Trash now.
    ///
    /// Earlier changes to the list are written first; if that fails, nothing
    /// changes and the call answers `storage_failed`. Then the list decides:
    /// `document_in_trash`, `document_removed` or `document_not_found` change
    /// nothing. Otherwise this is [`Self::trash_document_entry`]: if its own
    /// change cannot be stored, the list in memory is put back as it was, and
    /// once it is stored the call succeeds even if the listing cannot be
    /// rewritten.
    pub fn trash_listed_document(
        &mut self,
        workspace: WorkspaceId,
        document: DocumentId,
        at: Timestamp,
        by: Option<&str>,
    ) -> Result<TrashAnswer> {
        self.ensure_open(workspace)?;
        let durable_before = self.durable_manifest_version(workspace);
        self.flush_workspace_manifest(workspace, at)
            .map_err(batch_import::earlier_list_changes_failed)?;
        self.ensure_open(workspace)?;
        let (listed, trashed, history, drained) = {
            let manifest = &self.open[&workspace].manifest;
            let drained = match &durable_before {
                Some(base) if *base != manifest.version() => {
                    manifest.export_updates_since(base).unwrap_or_default()
                }
                _ => Vec::new(),
            };
            (
                manifest.contains(document),
                manifest.is_trashed(document),
                manifest.history(),
                drained,
            )
        };
        let refused = |outcome: Error| TrashAnswer {
            outcome: Err(outcome),
            room: drained.clone(),
        };
        if listed && trashed {
            return Ok(refused(Error::new(
                Code::DocumentInTrash,
                "the page is already in Trash",
            )));
        }
        if !listed {
            let removed = history.held_before(document) == HeldBefore::Yes
                || match self.purge_events(workspace) {
                    Ok(purged) => purged.contains(&document),
                    Err(error) => return Ok(refused(error)),
                };
            return Ok(refused(if removed {
                Error::new(
                    Code::DocumentRemoved,
                    "this workspace's list no longer holds the page",
                )
            } else {
                Error::new(
                    Code::DocumentNotFound,
                    "this workspace's list has never held the page",
                )
            }));
        }
        Ok(
            match self.trash_flushed(workspace, document, at, by, durable_before) {
                Ok(room) => TrashAnswer {
                    outcome: Ok(()),
                    room,
                },
                Err(error) => refused(error),
            },
        )
    }
}
