// SPDX-License-Identifier: MPL-2.0

//! The lookup rule's facts (TECHNICAL §10, F1 to F4), read from the Store.
//!
//! **Only verified reads count** (PLAN §5, final review check 2). A list and
//! each system document are read with the client's `snapshot_with_seq`; a
//! response without the durable sequence (a change accepted and not yet
//! written) is not a fact, and the lookup answers row 9. The helper never
//! reads the SQL projection that `documents()` serves.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use clip::lookup::{Facts, Held, HeldBefore, List, NotAFact};
use koru_core::ids::{DocumentId, WorkspaceId};
use koru_store_core::Code;
use koru_store_core::manifest::{self, Manifest, ManifestHistory};

fn store_workspace(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

fn store_document(id: DocumentId) -> koru_store_core::ids::DocumentId {
    koru_store_core::ids::DocumentId::from_uuid(id.as_uuid())
}

fn document(id: koru_store_core::ids::DocumentId) -> DocumentId {
    DocumentId::from_uuid(id.as_uuid())
}

/// The three reads the facts need. Implemented by the Store client, and by a
/// fake in tests that serves real list bytes.
pub trait Reader {
    /// F1. `None` when the catalog names no workspace for the id.
    fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact>;
    /// The id of `workspace`'s list.
    fn manifest_id(&self, workspace: WorkspaceId) -> Result<DocumentId, NotAFact>;
    /// A document's bytes **with the durable sequence**. `Ok(None)` when it
    /// has no body here (a system entry whose body has not arrived holds no
    /// evidence, as the Store's own purge check reads it).
    fn verified(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
    ) -> Result<Option<Vec<u8>>, NotAFact>;
}

impl Reader for koru_store_client::Client {
    fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact> {
        match self.locate_document(store_document(id)) {
            Ok(location) => Ok(Some(WorkspaceId::from_uuid(location.workspace.as_uuid()))),
            Err(error) if error.code() == Code::DocumentNotFound => Ok(None),
            Err(_) => Err(NotAFact),
        }
    }

    fn manifest_id(&self, workspace: WorkspaceId) -> Result<DocumentId, NotAFact> {
        self.manifest(store_workspace(workspace))
            .map(document)
            .map_err(|_| NotAFact)
    }

    fn verified(
        &self,
        workspace: WorkspaceId,
        id: DocumentId,
    ) -> Result<Option<Vec<u8>>, NotAFact> {
        match self.snapshot_with_seq(store_workspace(workspace), store_document(id)) {
            Ok((bytes, _seq)) => Ok(Some(bytes)),
            Err(error) if error.code() == Code::DocumentNotFound => Ok(None),
            // `VersionUnavailable` included: the bytes may hold a change that
            // is accepted and not yet written.
            Err(_) => Err(NotAFact),
        }
    }
}

/// One workspace's list, decoded once.
struct ManifestList {
    manifest: Manifest,
    history: ManifestHistory,
    purged: HashSet<DocumentId>,
}

impl List for ManifestList {
    fn held(&self, id: DocumentId) -> Held {
        let id = store_document(id);
        if self.manifest.contains(id) {
            Held::Yes {
                in_trash: self.manifest.is_trashed(id),
            }
        } else {
            Held::No
        }
    }

    fn held_before(&self, id: DocumentId) -> HeldBefore {
        match self.history.held_before(store_document(id)) {
            manifest::HeldBefore::Yes => HeldBefore::Yes,
            manifest::HeldBefore::No => HeldBefore::No,
            manifest::HeldBefore::Unknown => HeldBefore::Unknown,
        }
    }

    fn purged(&self, id: DocumentId) -> bool {
        self.purged.contains(&id)
    }
}

/// A workspace of this Store and the Profile it is listed under.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub workspace: WorkspaceId,
    pub profile: uuid::Uuid,
}

/// The facts, over a [`Reader`].
pub struct StoreFacts<'a, R: Reader + ?Sized> {
    reader: &'a R,
    workspaces: Vec<Placed>,
    system_reads: Cell<usize>,
}

impl<'a, R: Reader + ?Sized> StoreFacts<'a, R> {
    /// `workspaces`: this Store's workspaces and their Profiles, as the
    /// catalog answered at `hello`.
    pub fn new(reader: &'a R, workspaces: Vec<Placed>) -> Self {
        Self {
            reader,
            workspaces,
            system_reads: Cell::new(0),
        }
    }

    /// How many system documents were read, for the cost the plan measures.
    pub fn system_reads(&self) -> usize {
        self.system_reads.get()
    }
}

impl<R: Reader + ?Sized> Facts for StoreFacts<'_, R> {
    fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact> {
        self.reader.locate(id)
    }

    fn list(&self, workspace: WorkspaceId) -> Result<Rc<dyn List>, NotAFact> {
        let id = self.reader.manifest_id(workspace)?;
        // A list with no body is not a list that holds nothing.
        let bytes = self.reader.verified(workspace, id)?.ok_or(NotAFact)?;
        let manifest = Manifest::from_snapshot(&bytes).map_err(|_| NotAFact)?;
        let history = manifest.history();
        let mut purged = HashSet::new();
        for entry in manifest.entries() {
            if entry.kind != "koru-system" {
                continue;
            }
            self.system_reads.set(self.system_reads.get() + 1);
            let Some(bytes) = self.reader.verified(workspace, document(entry.id))? else {
                continue;
            };
            let named = manifest::purge_events_in(&bytes).map_err(|_| NotAFact)?;
            purged.extend(named.into_iter().map(document));
        }
        Ok(Rc::new(ManifestList {
            manifest,
            history,
            purged,
        }))
    }

    fn profile_of(&self, workspace: WorkspaceId) -> Vec<WorkspaceId> {
        let Some(profile) = self
            .workspaces
            .iter()
            .find(|placed| placed.workspace == workspace)
            .map(|placed| placed.profile)
        else {
            return Vec::new();
        };
        self.workspaces
            .iter()
            .filter(|placed| placed.profile == profile && placed.workspace != workspace)
            .map(|placed| placed.workspace)
            .collect()
    }
}

#[cfg(test)]
mod tests;
