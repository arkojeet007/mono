// SPDX-License-Identifier: MPL-2.0

//! The library's Store port, over the gateway's blocking client.

use std::time::Instant;

use clip::page::Page;
use clip::publish::{Answer, Entry, Failure, Store, TOGETHER_CAPABILITY};
use koru_core::ids::{DocumentId, WorkspaceId};
use koru_store_client::{OnceError, Pin};
use koru_store_wire::{ImportDocuments, ImportedDocuments, NewDocument};

pub struct ClientStore<'a> {
    pub client: &'a koru_api_client::Client,
    /// The Store endpoint found at `hello`: the publication goes there or
    /// nowhere (TECHNICAL §10, *One publication a helper, to one Store*).
    pub pinned_port: u16,
}

fn workspace_id(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

fn document_id(id: DocumentId) -> koru_store_core::ids::DocumentId {
    koru_store_core::ids::DocumentId::from_uuid(id.as_uuid())
}

impl Store for ClientStore<'_> {
    fn imports_together(&self) -> Result<bool, Failure> {
        self.client
            .store()
            .status()
            .map(|status| {
                status
                    .capabilities
                    .iter()
                    .any(|capability| capability == TOGETHER_CAPABILITY)
            })
            .map_err(|_| Failure::NotSent)
    }

    /// One request, `together`, **sent at most once, to the pinned
    /// endpoint, by `deadline`**: the endpoint is compared at each actual
    /// send, and a credential is renewed only within the same deadline.
    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
        deadline: Instant,
    ) -> Result<Vec<Answer>, Failure> {
        let sent = entries.len();
        let body = request(entries);
        let pin = Pin {
            port: self.pinned_port,
            deadline,
        };
        answers(
            self.client
                .import_documents_once(workspace_id(workspace), &body, pin),
            sent,
        )
    }
}

/// The import's body: every entry, `together`.
pub(crate) fn request(entries: Vec<Entry>) -> ImportDocuments {
    ImportDocuments {
        documents: entries
            .into_iter()
            .map(|entry| {
                let Page {
                    id,
                    title,
                    snapshot,
                } = entry.page;
                NewDocument {
                    id: Some(document_id(id)),
                    title,
                    kind: entry.kind.to_owned(),
                    mime: None,
                    parent: entry.parent.map(document_id),
                    index: entry.index,
                    trashed_at: None,
                    snapshot: Some(snapshot),
                }
            })
            .collect(),
        together: true,
    }
}

/// The one send's result, as the publication reads it: one answer for each
/// of the `sent` entries, or how the call failed.
pub(crate) fn answers(
    result: Result<ImportedDocuments, OnceError>,
    sent: usize,
) -> Result<Vec<Answer>, Failure> {
    match result {
        Ok(answer) => Ok(answer
            .documents
            .into_iter()
            .map(|document| match (document.id, document.code) {
                (Some(_), None) => Answer::Stored,
                (_, code) => Answer::Refused(code.unwrap_or_else(|| "internal".into())),
            })
            .collect()),
        // The whole request refused with one code: every entry has it.
        Err(OnceError::Refused(failure)) => Ok(vec![Answer::Refused(failure.code.clone()); sent]),
        Err(OnceError::Unsent(why)) => {
            tracing::warn!(?why, "the publication was not sent");
            Err(Failure::NotSent)
        }
        Err(OnceError::MayHaveBeenSent(_)) => Err(Failure::MayHaveBeenSent),
    }
}
