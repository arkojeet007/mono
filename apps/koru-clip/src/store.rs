// SPDX-License-Identifier: MPL-2.0

//! The library's Store port, over the gateway's blocking client.

use clip::page::Page;
use clip::publish::{Answer, Entry, Failure, Listing, Store, TOGETHER_CAPABILITY};
use koru_core::ids::{DocumentId, WorkspaceId};
use koru_store_client::RetryPolicy;
use koru_store_client::http::PublicError;
use koru_store_wire::{ImportDocuments, ImportedDocuments, NewDocument};

pub struct ClientStore<'a> {
    pub client: &'a koru_api_client::Client,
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

    /// From the Store's listing. In Trash means the page's own stamp or any
    /// ancestor's. Reading the list itself, never this projection, is the
    /// lookup rule of Increment 4.
    fn listing(&self, workspace: WorkspaceId, document: DocumentId) -> Result<Listing, Failure> {
        let entries = self
            .client
            .store()
            .documents(workspace_id(workspace))
            .map_err(|_| Failure::NotSent)?;
        let by_id: std::collections::HashMap<_, _> =
            entries.iter().map(|entry| (entry.id, entry)).collect();
        let Some(mut entry) = by_id.get(&document_id(document)).copied() else {
            return Ok(Listing::NotListed);
        };
        // Bounded by the listing's size, so a parent cycle cannot hang this.
        for _ in 0..=entries.len() {
            if entry.trashed_at.is_some() {
                return Ok(Listing::InTrash);
            }
            match entry.parent.and_then(|parent| by_id.get(&parent).copied()) {
                Some(parent) => entry = parent,
                None => return Ok(Listing::Listed),
            }
        }
        Ok(Listing::Listed)
    }

    /// One request, `together`, sent once: the client's authentication-only
    /// retry never sends it a second time after a transport error.
    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
    ) -> Result<Vec<Answer>, Failure> {
        let sent = entries.len();
        let body = ImportDocuments {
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
        };
        let path = format!(
            "/v1/workspaces/{}/documents/import",
            workspace_id(workspace).to_storage()
        );
        match self
            .client
            .store()
            .post_public_json::<_, ImportedDocuments>(&path, &body, RetryPolicy::AuthenticationOnly)
        {
            Ok(answer) => Ok(answer
                .documents
                .into_iter()
                .map(|document| match (document.id, document.code) {
                    (Some(_), None) => Answer::Stored,
                    (_, code) => Answer::Refused(code.unwrap_or_else(|| "internal".into())),
                })
                .collect()),
            // The whole request refused with one code: every entry has it.
            Err(PublicError::Failure(failure)) => Ok(vec![Answer::Refused(failure.code); sent]),
            Err(PublicError::Transport(_)) => Err(Failure::MayHaveBeenSent),
        }
    }
}
