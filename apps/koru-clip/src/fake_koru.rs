// SPDX-License-Identifier: MPL-2.0

//! A Koru fake for the helper's tests, **holding real lists**: each
//! workspace's list is a `Manifest`, read back as the bytes a Store would
//! serve, so the facts are decoded exactly as they are from a running Store.
//! A system document carries real purge events. A list can be marked
//! queued: its read then comes without the durable sequence, as the Store
//! serves a list holding a change accepted and not yet written.
//!
//! It is all of the helper's ports: the [`Reader`] the facts read through,
//! the publication's [`Store`], whose import lists what it is sent, and
//! [`Act`] for Open in Koru and Undo.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use clip::act::{self, Act};
use clip::lookup::NotAFact;
use clip::publish::{Answer, Entry, Failure, Store};
use koru_core::ids::{DocumentId, WorkspaceId};
use koru_store_core::manifest::Manifest;
use koru_store_core::model::Timestamp;

use crate::facts::Reader;

fn store_workspace(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

pub fn store_document(id: DocumentId) -> koru_store_core::ids::DocumentId {
    koru_store_core::ids::DocumentId::from_uuid(id.as_uuid())
}

pub type Importer = Box<dyn Fn(&FakeKoru, WorkspaceId, &[Entry]) -> Result<Vec<Answer>, Failure>>;

pub struct FakeKoru {
    pub lists: RefCell<HashMap<WorkspaceId, (DocumentId, Manifest)>>,
    pub systems: RefCell<HashMap<DocumentId, Vec<u8>>>,
    pub locations: RefCell<HashMap<DocumentId, WorkspaceId>>,
    pub queued: RefCell<HashSet<WorkspaceId>>,
    pub importer: RefCell<Option<Importer>>,
    pub sends: Cell<usize>,
    pub list_reads: Cell<usize>,
    /// Open in Koru requests accepted.
    pub opens: Cell<usize>,
    /// Trash calls received.
    pub trashes: Cell<usize>,
    /// When set, every Open and Trash call fails with this, doing nothing.
    pub act_failure: RefCell<Option<act::Failure>>,
}

impl FakeKoru {
    pub fn new(workspaces: &[WorkspaceId]) -> Self {
        let lists = workspaces
            .iter()
            .map(|w| {
                let manifest =
                    Manifest::create(store_workspace(*w), "W", Timestamp::now()).expect("list");
                (*w, (DocumentId::new(), manifest))
            })
            .collect();
        Self {
            lists: RefCell::new(lists),
            systems: RefCell::new(HashMap::new()),
            locations: RefCell::new(HashMap::new()),
            queued: RefCell::new(HashSet::new()),
            importer: RefCell::new(None),
            sends: Cell::new(0),
            list_reads: Cell::new(0),
            opens: Cell::new(0),
            trashes: Cell::new(0),
            act_failure: RefCell::new(None),
        }
    }

    pub fn edit(&self, workspace: WorkspaceId, change: impl FnOnce(&mut Manifest)) {
        let mut lists = self.lists.borrow_mut();
        change(&mut lists.get_mut(&workspace).expect("a workspace").1);
    }

    /// Listed in `workspace` and located there, as a published page is.
    pub fn publish(&self, workspace: WorkspaceId, id: DocumentId, parent: Option<DocumentId>) {
        self.edit(workspace, |list| {
            list.add_document(
                store_document(id),
                "Page",
                "page",
                parent.map(store_document),
            )
            .expect("listed");
        });
        self.locations.borrow_mut().insert(id, workspace);
    }

    pub fn trash(&self, workspace: WorkspaceId, id: DocumentId) {
        self.edit(workspace, |list| {
            list.trash_document(store_document(id), Timestamp::now(), None)
                .expect("trashed");
        });
    }

    pub fn remove(&self, workspace: WorkspaceId, id: DocumentId) {
        self.edit(workspace, |list| {
            list.remove_document(store_document(id)).expect("removed");
        });
        self.locations.borrow_mut().remove(&id);
    }

    /// A purge event for `id` in a system document of `workspace`.
    pub fn purge(&self, workspace: WorkspaceId, id: DocumentId) {
        let system = loro::LoroDoc::new();
        system
            .get_map("pages")
            .ensure_mergeable_map("purged")
            .unwrap()
            .ensure_mergeable_map(&store_document(id).to_storage())
            .unwrap()
            .insert("event", "removed")
            .unwrap();
        system.commit();
        let system_id = DocumentId::new();
        self.edit(workspace, |list| {
            list.add_document(store_document(system_id), "", "koru-system", None)
                .expect("system entry");
        });
        self.systems.borrow_mut().insert(
            system_id,
            system.export(loro::ExportMode::snapshot()).unwrap(),
        );
    }

    pub fn holds(&self, workspace: WorkspaceId, id: DocumentId) -> bool {
        self.lists.borrow()[&workspace]
            .1
            .contains_document(store_document(id))
    }
}

impl Reader for FakeKoru {
    fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact> {
        Ok(self.locations.borrow().get(&id).copied())
    }

    fn manifest_id(&self, workspace: WorkspaceId) -> Result<DocumentId, NotAFact> {
        self.lists
            .borrow()
            .get(&workspace)
            .map(|(id, _)| *id)
            .ok_or(NotAFact)
    }

    fn verified(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
    ) -> Result<Option<Vec<u8>>, NotAFact> {
        let lists = self.lists.borrow();
        if let Some((id, manifest)) = lists.get(&workspace)
            && *id == document
        {
            self.list_reads.set(self.list_reads.get() + 1);
            if self.queued.borrow().contains(&workspace) {
                return Err(NotAFact);
            }
            return Ok(Some(manifest.export_snapshot().expect("snapshot")));
        }
        Ok(self.systems.borrow().get(&document).cloned())
    }
}

/// Open accepts; Trash answers as the Trash route does.
impl Act for FakeKoru {
    fn open(&self, _clip: DocumentId, _deadline: std::time::Instant) -> Result<(), act::Failure> {
        if let Some(failure) = self.act_failure.borrow().clone() {
            return Err(failure);
        }
        self.opens.set(self.opens.get() + 1);
        Ok(())
    }

    fn trash(
        &self,
        workspace: WorkspaceId,
        clip: DocumentId,
        _deadline: std::time::Instant,
    ) -> Result<(), act::Failure> {
        self.trashes.set(self.trashes.get() + 1);
        if let Some(failure) = self.act_failure.borrow().clone() {
            return Err(failure);
        }
        let (listed, trashed) = {
            let lists = self.lists.borrow();
            let list = &lists.get(&workspace).expect("a workspace").1;
            (
                list.contains(store_document(clip)),
                list.is_trashed(store_document(clip)),
            )
        };
        if !listed {
            return Err(act::Failure::Refused("document_not_found".into()));
        }
        if trashed {
            return Err(act::Failure::Refused(act::IN_TRASH.into()));
        }
        self.trash(workspace, clip);
        Ok(())
    }
}

impl Store for FakeKoru {
    fn imports_together(&self) -> Result<bool, Failure> {
        Ok(true)
    }

    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
        _deadline: std::time::Instant,
    ) -> Result<Vec<Answer>, Failure> {
        self.sends.set(self.sends.get() + 1);
        if let Some(importer) = &*self.importer.borrow() {
            return importer(self, workspace, &entries);
        }
        Ok(entries
            .iter()
            .map(|entry| {
                if self.holds(workspace, entry.page.id) {
                    Answer::Refused("document_exists".into())
                } else {
                    self.publish(workspace, entry.page.id, entry.parent);
                    Answer::Stored
                }
            })
            .collect())
    }
}
