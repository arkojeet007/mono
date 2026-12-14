// SPDX-License-Identifier: MPL-2.0

//! **The crumb a delegation leaves behind** (delegation roadmap D7, D8).
//!
//! Delegating leaves a pill in the document the gesture came from, and it
//! stays after the run is over as durable provenance. This module is that one
//! write: what it needs to know, and how it reaches a document that may not be
//! the one on screen by the time the run id comes back.
//!
//! **Why it is here and not in the view.** A view is handed the document it is
//! showing; the document a delegation came from is the one the *gesture* named,
//! and a person who switched tabs while the request was out is an ordinary
//! case rather than a lost pill. So the surface raises a [`RunPill`] and the
//! shell serves it through [`koru_workspace::Workspace::edit_document`],
//! exactly as the Tasks surfaces' commands reach a task in a document nobody
//! is looking at.
//!
//! **What is written is the approved shape in `docs/architecture/DATAMODEL.md`:**
//! one attribute record under
//! the open role `koru.run`, carrying an `AttrValue::Document` naming the Run
//! document, with a short localized label. It rides the existing `"ref"`
//! storage token, so `koru_core::schema::SCHEMA_VERSION` is untouched and an
//! older build preserves the record and re-exports it byte for byte.

use koru_core::node::{Attr, AttrValue};
use koru_core::{DocumentId, DocumentReference, NodeId};
use koru_workspace::tasks::Landed;

/// One pill to write: which run, and where the gesture that started it was.
///
/// **No status, no device, no objective.** The record carries an id and a
/// label; everything a person reads about the run's state is projected from
/// the Run document by that id, so a pill can never disagree with the run it
/// names.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RunPill {
    /// The document the gesture happened in.
    pub document: DocumentId,
    /// The row it happened on — where the pill goes.
    pub node: NodeId,
    /// The Run document the pill points at.
    pub run: DocumentId,
    /// What an older build draws, and what this one draws until the run's own
    /// header has been read. Localized by the caller; short by design.
    pub label: String,
}

impl RunPill {
    /// The attribute this pill is, exactly as it is stored.
    pub fn attr(&self) -> Attr {
        Attr::labelled(
            koru_core::attributes::ROLE_RUN,
            AttrValue::Document(DocumentReference::new(self.run)),
            self.label.clone(),
        )
    }
}

/// The final selected paragraph (or the whole selected blob) captured by the
/// gesture. Switching tabs while Assign completes cannot retarget the write.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AssignmentPill {
    /// Only a projected Tasks row uses this path to remove an existing
    /// reference. An open editor deletes locally through its undo stack.
    pub remove: Option<koru_core::AttrId>,
    pub workspace: koru_core::WorkspaceId,
    pub document: DocumentId,
    pub node: NodeId,
    pub thread: uuid::Uuid,
    pub label: String,
}

/// Check the manifest on the worker before touching a source. A missing
/// catalog entry is not proof of a deletion. Trash is inherited from a parent.
pub fn assignment_document(
    client: &koru_api_client::Client,
    workspace: koru_core::WorkspaceId,
    document: DocumentId,
) -> Result<bool, koru_store_core::Error> {
    use koru_store_core::ids::{DocumentId, WorkspaceId};
    let entries = client
        .store()
        .documents(WorkspaceId::from_uuid(workspace.as_uuid()))?;
    assignment_live(&entries, DocumentId::from_uuid(document.as_uuid()))
}

fn assignment_live(
    entries: &[koru_store_core::model::DocumentEntry],
    mut document: koru_store_core::ids::DocumentId,
) -> Result<bool, koru_store_core::Error> {
    let rows: std::collections::HashMap<_, _> = entries.iter().map(|e| (e.id, e)).collect();
    for _ in 0..rows.len() {
        let Some(row) = rows.get(&document) else {
            break;
        };
        if row.trashed_at.is_some() {
            return Ok(false);
        }
        let Some(parent) = row.parent else {
            return Ok(true);
        };
        document = parent;
    }
    Err(koru_store_core::Error::new(
        koru_store_core::Code::DocumentNotFound,
        "assignment document unavailable",
    ))
}

impl AssignmentPill {
    /// Keep the write on its own replica. The only success signal is a durable
    /// Store acknowledgement (or a snapshot already containing the anchor).
    pub(crate) fn publish(
        &self,
        factory: koru_workspace::store::ClientFactory,
    ) -> Result<(), koru_store_core::Error> {
        if !assignment_document(&factory()?, self.workspace, self.document)? {
            return Err(koru_store_core::Error::new(
                koru_store_core::Code::DocumentNotFound,
                "assignment origin in trash",
            ));
        }
        koru_workspace::edit_foreign_document(factory, self.workspace, self.document, |doc| {
            self.apply(doc).map_err(|_| {
                koru_store_core::Error::new(
                    koru_store_core::Code::CrdtRejected,
                    "assignment origin unavailable",
                )
            })
        })
    }

    fn apply(&self, doc: &mut koru_core::WorkspaceDoc) -> Result<(), koru_core::StoreError> {
        if let Some(attr) = self.remove {
            return doc.remove_assignment(self.node, attr, self.thread);
        }
        self.insert(doc)
    }

    fn insert(&self, doc: &mut koru_core::WorkspaceDoc) -> Result<(), koru_core::StoreError> {
        if !doc.compatibility().writable() || doc.in_trash(self.node) {
            return Err(koru_core::StoreError::Malformed(
                "assignment origin is not writable",
            ));
        }
        append(
            doc,
            self.node,
            koru_core::attributes::bot_assignment(self.thread, &self.label),
            |attr| koru_core::attributes::assignment_thread(attr) == Some(self.thread),
        )
    }
}

/// Write the pill, wherever its document is, and publish.
///
/// The row's own text decides how: a paragraph, a heading or a task gets an
/// **inline pill at the end of what is written there**, separated by one space
/// when there is text to separate it from — the crumb follows the origin
/// rather than replacing anything somebody typed. A row with no text at all —
/// a file, an image — gets the same record as a **whole-node attribute**,
/// which is the shape P1.0 measured for a delegated file.
///
/// **Writing twice is not an error and does not write twice.** A row that
/// already carries this run's pill is left exactly as it is, so a retry, a
/// replayed answer or two windows racing produce one mark.
pub fn serve(workspace: &mut koru_workspace::Workspace, pill: &RunPill) -> Result<Landed, String> {
    workspace
        .edit_document(pill.document, |doc| {
            append(doc, pill.node, pill.attr(), |attr| {
                attr.role == koru_core::attributes::ROLE_RUN
                    && attr
                        .as_document_reference()
                        .is_some_and(|reference| reference.document == pill.run)
            })
        })
        .map(|(_, landed)| landed)
        .map_err(|error| error.to_string())
}

fn append(
    doc: &mut koru_core::WorkspaceDoc,
    node: NodeId,
    attr: Attr,
    matches: impl Fn(&Attr) -> bool,
) -> Result<(), koru_core::StoreError> {
    let read = doc.read(node)?;
    let runs = doc.runs(node)?;
    if read.content.attrs().iter().any(|attr| {
        matches(attr)
            && (read.content.as_text().is_none()
                || runs.iter().any(|run| run.pill == Some(attr.id)))
    }) {
        return Ok(());
    }
    let Some(text) = read.content.as_text().map(str::to_owned) else {
        // No text to anchor in: the record goes on the node itself.
        doc.set_attr(node, &attr)?;
        return Ok(());
    };
    let mut at = text.len();
    if !text.is_empty() && !text.ends_with(char::is_whitespace) {
        doc.insert_text(node, at, " ")?;
        at += 1;
    }
    doc.insert_pill(node, at, &attr)?;
    Ok(())
}

#[cfg(test)]
mod tests;
