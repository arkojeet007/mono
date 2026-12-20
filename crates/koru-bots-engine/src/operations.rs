// SPDX-License-Identifier: MPL-2.0

//! Engine-owned native intent and one execution lease. Document semantics and
//! permanent fences remain with the existing native MCP and Store owners.
pub mod control;
#[cfg(feature = "memory-fixture")]
#[doc(hidden)]
pub mod fixture;
mod ledger;
mod outcomes;
pub(crate) mod outputs;
mod recovery;
use crate::{Error, authority::Binding};
use koru_delegate_core::NativeResultReference;
use koru_store_core::{
    DocumentId, NativeEffectBinding, NativeEffectDrainReceipt, NativeEffectKind, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Key {
    pub scope: String,
    pub bot: Uuid,
    pub thread: Uuid,
    pub operation: Uuid,
}

/// A proof left by a single-page edit. Older workers reject the added
/// intent field before recovery, even if the Bot has since lost profile scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageEdit {
    Restore,
    AddImage,
    ReplaceImage,
    SaveVersion,
    FileNote(DocumentId),
    FullPage,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectedEdit {
    pub edit: PageEdit,
    pub profile: koru_store_core::ProfileId,
    pub home: WorkspaceId,
    pub request: WorkspaceId,
}

impl Key {
    /// Keep marker and block namespaces separate, including across rooms.
    pub fn mark(&self, edit: PageEdit) -> Uuid {
        let mut h = blake3::Hasher::new_derive_key("Koru Bots page proof v1");
        h.update(self.scope.as_bytes());
        h.update(&[0]);
        h.update(self.bot.as_bytes());
        h.update(self.thread.as_bytes());
        h.update(self.operation.as_bytes());
        h.update(match edit {
            PageEdit::Restore => b"restore",
            PageEdit::AddImage => b"image",
            PageEdit::ReplaceImage => b"replace",
            PageEdit::SaveVersion => b"manual",
            PageEdit::FileNote(_) => b"file-note",
            PageEdit::FullPage => b"full-page",
        });
        let mut id = [0u8; 16];
        id.copy_from_slice(&h.finalize().as_bytes()[..16]);
        id[6] = (id[6] & 15) | 0x40;
        id[8] = (id[8] & 63) | 0x80;
        Uuid::from_bytes(id)
    }
}

/// Supplied by the gateway's existing semantic builder, before dispatch.
/// fingerprint is that builder's semantic fingerprint, not a transport hash.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prepared {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directed: Option<DirectedEdit>,
    /// Resolved in operation order. Identity remains the original argument
    /// fingerprint, so a rename can never reinterpret a retained request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Uuid>,
    pub kind: NativeEffectKind,
    pub workspace: WorkspaceId,
    pub document: Option<DocumentId>,
    pub fingerprint: [u8; 32],
    pub expected_revision: Option<Vec<u8>>,
    pub title: String,
}
impl Prepared {
    fn validate(&self) -> Result<(), Error> {
        if self.workspace.as_uuid().is_nil() || self.title.len() > 256 {
            return Err(Error::InvalidRequest);
        }
        if !self.tags.is_empty()
            && (!matches!(self.directed.map(|d| d.edit), Some(PageEdit::FullPage))
                || self.tags.iter().any(Uuid::is_nil))
        {
            return Err(Error::InvalidRequest);
        }
        match self.kind {
            NativeEffectKind::CreateDocument
                if self.directed.is_none_or(|d| {
                    d.edit == PageEdit::FullPage
                        || matches!(d.edit,PageEdit::FileNote(file) if !file.as_uuid().is_nil())
                }) && self.document.is_none()
                    && self.expected_revision.is_none() =>
            {
                Ok(())
            }
            NativeEffectKind::EditDocument
                if self.document.is_some_and(|id| !id.as_uuid().is_nil()) =>
            {
                if let Some(d) = self.directed {
                    match d.edit {
                        PageEdit::SaveVersion => {
                            return if self.expected_revision.is_none() {
                                Ok(())
                            } else {
                                Err(Error::InvalidRequest)
                            };
                        }
                        PageEdit::FileNote(_) => return Err(Error::InvalidRequest),
                        _ => {}
                    }
                }
                let revision = self
                    .expected_revision
                    .as_ref()
                    .ok_or(Error::InvalidRequest)?;
                koru_store_core::native_effect::same_native_edit_revision(revision, revision)
                    .map_err(|_| Error::InvalidRequest)?;
                Ok(())
            }
            _ => Err(Error::InvalidRequest),
        }
    }
    /// Compare semantic intent, decoding revision vectors rather than their
    /// incidental serialized map ordering.
    pub fn same(&self, other: &Self) -> bool {
        let mut normalized = other.clone();
        normalized.expected_revision = self.expected_revision.clone();
        self == &normalized
            && match (&self.expected_revision, &other.expected_revision) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    koru_store_core::native_effect::same_native_edit_revision(a, b).unwrap_or(false)
                }
                _ => false,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Recorded,
    Leased,
    Applied,
    Refused,
    Unresolved,
}
impl State {
    fn parse(token: &str) -> Result<Self, Error> {
        match token {
            "recorded" => Ok(Self::Recorded),
            "leased" => Ok(Self::Leased),
            "applied" => Ok(Self::Applied),
            "refused" => Ok(Self::Refused),
            "unresolved" => Ok(Self::Unresolved),
            _ => Err(Error::StorageUnavailable),
        }
    }
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub id: Uuid,
    pub boundary: Uuid,
    pub acquire_command: Uuid,
    pub binding: Binding,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Applied {
        evidence: NativeResultReference,
        result: Value,
    },
    /// Only the trusted lease holder can attest a refusal before dispatch.
    Refused { stable_code: String },
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Recovery {
    pub drain: Option<NativeEffectDrainReceipt>,
    pub continued_by: Option<Uuid>,
    #[serde(default)]
    pub observations: Vec<Outcome>,
    #[serde(default)]
    pub requested: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub key: Key,
    pub prepared: Prepared,
    pub store: NativeEffectBinding,
    pub output: Uuid,
    pub recorded_call: Binding,
    pub state: State,
    pub lease: Option<Lease>,
    pub outcome: Option<Outcome>,
    pub recovery: Recovery,
}

/// Execute is returned only on the transaction that consumes the sole lease.
/// Receipts retain consumption; no retry replays this capability.
#[derive(Clone, Serialize, Deserialize)]
pub enum Admission {
    Execute(Record),
    Pending(Record),
    Terminal(Record),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Continued {
    pub messages: Vec<Uuid>,
}

/// Stable page cursor and exact identity of an uncertain write. Authority is
/// supplied by the carrier, not read from a public operation reference.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AttentionCursor {
    pub bot: Uuid,
    pub operation: Uuid,
}
#[derive(Serialize, Deserialize)]
pub struct Attention {
    pub key: AttentionCursor,
    pub workspace: WorkspaceId,
    pub document: DocumentId,
    pub kind: NativeEffectKind,
    pub unresolved: bool,
    pub drained: bool,
}
#[derive(Serialize, Deserialize)]
pub struct AttentionPage {
    pub items: Vec<Attention>,
    pub next: Option<AttentionCursor>,
}

#[derive(Serialize, Deserialize)]
struct Immutable {
    prepared: Prepared,
    store: NativeEffectBinding,
    output: Uuid,
    recorded_call: Binding,
}

pub(crate) fn understands_intent(bytes: &[u8]) -> bool {
    decode::<Immutable>(bytes).is_ok_and(|intent| {
        intent.prepared.validate().is_ok()
            && intent.prepared.kind == intent.store.kind
            && matches!(
                intent.prepared.kind,
                NativeEffectKind::CreateDocument | NativeEffectKind::EditDocument
            )
    })
}

fn v4(id: Uuid) -> bool {
    id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122
}
fn encode(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(value).map_err(|_| Error::InvalidRequest)
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|_| Error::StorageUnavailable)
}

#[cfg(test)]
pub(crate) mod tests;
