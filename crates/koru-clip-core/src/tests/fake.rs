// SPDX-License-Identifier: MPL-2.0

//! A Store fake **holding a Store's state**: each workspace's list (what it
//! holds, where, in Trash or not, what it once held, whether its history is
//! trimmed, the purge events its system documents name), the catalog's
//! locations, and which reads fail. It is both ports, the lookup's facts and
//! the publication's Store, so a publication changes what the next lookup
//! reads, as it does against a real Store.
//!
//! **It blocks as the real client blocks** when gated: every call holds its
//! caller's thread until the test lets it go, so a caller that ran the Store
//! on a thread meant to answer somebody would hang in a test and not in a
//! browser (TECHNICAL §20).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use koru_core::ids::{DocumentId, WorkspaceId};

use crate::lookup::{Facts, Held, HeldBefore, List, NotAFact};
use crate::publish::{Answer, Entry, Failure, Store};

#[derive(Clone, Copy, Debug)]
pub struct Holding {
    pub parent: Option<DocumentId>,
    pub trashed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FakeList {
    pub held: HashMap<DocumentId, Holding>,
    /// Ids this list once held and let go.
    pub removed: HashSet<DocumentId>,
    /// `is_shallow`, or a removed entry whose id cannot be read.
    pub trimmed: bool,
    /// Ids a purge event in this workspace's system documents names.
    pub purged: HashSet<DocumentId>,
}

impl FakeList {
    pub fn hold(&mut self, id: DocumentId, parent: Option<DocumentId>) {
        self.held.insert(
            id,
            Holding {
                parent,
                trashed: false,
            },
        );
    }

    pub fn trash(&mut self, id: DocumentId) {
        self.held.get_mut(&id).expect("held").trashed = true;
    }

    /// Let go of `id`, as a removal does: the list's history keeps it.
    pub fn remove(&mut self, id: DocumentId) {
        self.held.remove(&id);
        self.removed.insert(id);
    }
}

impl List for FakeList {
    fn held(&self, id: DocumentId) -> Held {
        let Some(mut holding) = self.held.get(&id).copied() else {
            return Held::No;
        };
        // Its own stamp or an ancestor's; bounded, as the real walk is.
        for _ in 0..=self.held.len() {
            if holding.trashed {
                return Held::Yes { in_trash: true };
            }
            match holding.parent.and_then(|parent| self.held.get(&parent)) {
                Some(parent) => holding = *parent,
                None => break,
            }
        }
        Held::Yes { in_trash: false }
    }

    fn held_before(&self, id: DocumentId) -> HeldBefore {
        if self.removed.contains(&id) {
            HeldBefore::Yes
        } else if self.trimmed {
            HeldBefore::Unknown
        } else {
            HeldBefore::No
        }
    }

    fn purged(&self, id: DocumentId) -> bool {
        self.purged.contains(&id)
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub lists: HashMap<WorkspaceId, FakeList>,
    pub locations: HashMap<DocumentId, WorkspaceId>,
    /// Lists whose verified read fails: unreachable, or holding a change
    /// accepted and not yet written (no durable sequence).
    pub unreadable: HashSet<WorkspaceId>,
    pub locate_fails: bool,
    /// Each workspace's Profile.
    pub profiles: HashMap<WorkspaceId, u32>,
    pub together: bool,
}

impl State {
    pub fn with_workspaces(workspaces: &[WorkspaceId]) -> Self {
        Self {
            lists: workspaces
                .iter()
                .map(|w| (*w, FakeList::default()))
                .collect(),
            profiles: workspaces.iter().map(|w| (*w, 1)).collect(),
            together: true,
            ..Self::default()
        }
    }

    pub fn list(&mut self, workspace: WorkspaceId) -> &mut FakeList {
        self.lists
            .get_mut(&workspace)
            .expect("a workspace of this Store")
    }

    /// The clip listed in `workspace` and located there, as a published clip is.
    pub fn publish(&mut self, workspace: WorkspaceId, id: DocumentId, parent: Option<DocumentId>) {
        self.list(workspace).hold(id, parent);
        self.locations.insert(id, workspace);
    }
}

pub type Importer =
    Box<dyn Fn(&mut State, WorkspaceId, &[Entry]) -> Result<Vec<Answer>, Failure> + Send>;

/// What a Store does with a `together` import when nothing is in the way:
/// every entry is listed, and each id located where it was listed.
pub fn stores_everything() -> Importer {
    Box::new(|state, workspace, entries| {
        for entry in entries {
            state.publish(workspace, entry.page.id, entry.parent);
        }
        Ok(vec![Answer::Stored; entries.len()])
    })
}

pub struct FakeStore {
    pub state: RefCell<State>,
    pub importer: Importer,
    /// Every import sent, in order. The port has no other import, so every
    /// one asked for `together`.
    pub sent: RefCell<Vec<(WorkspaceId, Vec<Entry>)>>,
    /// The deadline each import carried.
    pub deadlines: RefCell<Vec<Instant>>,
    pub list_reads: Cell<usize>,
    gate: Option<Mutex<Receiver<()>>>,
}

impl FakeStore {
    pub fn new(state: State) -> Self {
        Self {
            state: RefCell::new(state),
            importer: stores_everything(),
            sent: RefCell::new(Vec::new()),
            deadlines: RefCell::new(Vec::new()),
            list_reads: Cell::new(0),
            gate: None,
        }
    }

    /// The same, blocking every call until the returned sender lets it go.
    pub fn gated(state: State) -> (Self, Sender<()>) {
        let (open, gate) = mpsc::channel();
        let mut store = Self::new(state);
        store.gate = Some(Mutex::new(gate));
        (store, open)
    }

    fn block(&self) {
        if let Some(gate) = &self.gate {
            gate.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .expect("the test never let the call through");
        }
    }

    pub fn sends(&self) -> usize {
        self.sent.borrow().len()
    }
}

impl Facts for FakeStore {
    fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact> {
        self.block();
        let state = self.state.borrow();
        if state.locate_fails {
            return Err(NotAFact);
        }
        Ok(state.locations.get(&id).copied())
    }

    fn list(&self, workspace: WorkspaceId) -> Result<Rc<dyn List>, NotAFact> {
        self.block();
        self.list_reads.set(self.list_reads.get() + 1);
        let state = self.state.borrow();
        if state.unreadable.contains(&workspace) {
            return Err(NotAFact);
        }
        let list = state.lists.get(&workspace).ok_or(NotAFact)?.clone();
        Ok(Rc::new(list))
    }

    fn profile_of(&self, workspace: WorkspaceId) -> Vec<WorkspaceId> {
        let state = self.state.borrow();
        let Some(profile) = state.profiles.get(&workspace) else {
            return Vec::new();
        };
        let mut others: Vec<WorkspaceId> = state
            .profiles
            .iter()
            .filter(|(w, p)| *p == profile && **w != workspace)
            .map(|(w, _)| *w)
            .collect();
        others.sort_by_key(|w| w.as_uuid());
        others
    }
}

impl Store for FakeStore {
    fn imports_together(&self) -> Result<bool, Failure> {
        self.block();
        Ok(self.state.borrow().together)
    }

    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
        deadline: Instant,
    ) -> Result<Vec<Answer>, Failure> {
        self.block();
        let answers = (self.importer)(&mut self.state.borrow_mut(), workspace, &entries);
        self.sent.borrow_mut().push((workspace, entries));
        self.deadlines.borrow_mut().push(deadline);
        answers
    }
}
