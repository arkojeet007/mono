// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_mcp_server::native::{NativeReconciliation, NativeWriteDescription, NativeWriteKind};
use koru_store_core::{NativeEffectKind, Timestamp};

impl Boundary {
    pub(super) fn recover(
        &self,
        request: workspace::RecoveryRequest,
    ) -> Result<workspace::RecoveryReply, Error> {
        match request {
            workspace::RecoveryRequest::Fence { record, force } => {
                let lease = record.lease.as_ref().ok_or(Error::LeaseMismatch)?;
                // A live boundary may still be executing. Only the engine's
                // interrupted/requested state or a changed incarnation starts
                // its permanent drain. A timer alone is never absence proof.
                if !force && lease.boundary == self.incarnation {
                    return Ok(workspace::RecoveryReply::Pending);
                }
                let binding = record.store;
                let drain = self
                    .store
                    .with_store(move |store| store.drain_native_effect(&binding, Timestamp::now()))
                    .map_err(|_| Error::StorageUnavailable)?
                    .map_err(|_| Error::StorageUnavailable)?;
                Ok(workspace::RecoveryReply::Drained(drain))
            }
            workspace::RecoveryRequest::Lookup { record } => {
                if !record
                    .recovery
                    .drain
                    .as_ref()
                    .is_some_and(|d| d.binding == record.store)
                {
                    return Err(Error::RecoveryPending);
                }
                if let Some(directed) = record
                    .prepared
                    .directed
                    .filter(|d| d.edit != koru_bots_engine::operations::PageEdit::FullPage)
                {
                    let grant = koru_ai_server::NativeStoreAuthority {
                        workspace: record.store.workspace,
                        owner_scope: record.store.user_scope,
                        expected_profile: directed.profile,
                        directed: Some((directed.home, directed.request)),
                    };
                    use koru_ai_server::PageProof;
                    use koru_bots_engine::operations::PageEdit;
                    let proof = match directed.edit {
                        PageEdit::AddImage => PageProof::Image,
                        PageEdit::Restore => PageProof::Restore,
                        PageEdit::SaveVersion => PageProof::Version,
                        PageEdit::FileNote(file) => PageProof::Note(file),
                        // No durable Store receipt identifies this replacement.
                        // Even a matching image may predate the operation.
                        PageEdit::FullPage => unreachable!(),
                        PageEdit::ReplaceImage => {
                            return Ok(workspace::RecoveryReply::Evidence(None));
                        }
                    };
                    let result = koru_ai_server::prove_page_edit(
                        self.store.clone(),
                        grant,
                        record.store.document,
                        record.key.mark(directed.edit),
                        proof,
                    );
                    let proof = match result {
                        Ok(evidence) => evidence,
                        Err(e)
                            if matches!(
                                e.code.as_str(),
                                "permission_denied" | "document_not_found" | "not_found"
                            ) =>
                        {
                            None
                        }
                        Err(e) => return Err(native_error(e)),
                    };
                    return Ok(workspace::RecoveryReply::Evidence(
                        proof.map(|e| writes::outcome(&record, e)),
                    ));
                }
                let authority = koru_ai_server::NativeStoreAuthority {
                    owner_scope: record.store.user_scope,
                    workspace: record.store.workspace,
                    directed: record.prepared.directed.map(|d| (d.home, d.request)),
                    expected_profile: if let Some(d) = record.prepared.directed {
                        d.profile
                    } else {
                        self.store_authority(ReadAuthority {
                            owner: record.store.user_scope,
                            directed: None,
                            workspace: record.store.workspace,
                        })?
                        .expected_profile
                    },
                };
                let backend = koru_ai_server::native_store_backend(self.store.clone(), authority);
                let description = NativeWriteDescription {
                    kind: match record.prepared.kind {
                        NativeEffectKind::CreateDocument => NativeWriteKind::Created,
                        NativeEffectKind::EditDocument => NativeWriteKind::Edited,
                    },
                    workspace: record.prepared.workspace,
                    document: record.prepared.document,
                    fingerprint: record
                        .prepared
                        .fingerprint
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect(),
                    expected_revision: record.prepared.expected_revision.clone(),
                    title: record.prepared.title.clone(),
                };
                match backend
                    .reconcile_native_description(&description, writes::identity(&record))
                    .map_err(native_error)?
                {
                    NativeReconciliation::Verified(evidence) => {
                        Ok(workspace::RecoveryReply::Evidence(Some(writes::outcome(
                            &record, evidence,
                        ))))
                    }
                    NativeReconciliation::Unconfirmed => {
                        Ok(workspace::RecoveryReply::Evidence(None))
                    }
                }
            }
        }
    }
}
