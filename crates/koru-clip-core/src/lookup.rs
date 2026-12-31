// SPDX-License-Identifier: MPL-2.0

//! **The one lookup rule** (TECHNICAL §10, D42): where a clip is, for a save
//! or a retry at `hello`, the read-back after `document_exists`, and each
//! `recheck`. Open in Koru and Undo use it too (Increment 6).
//!
//! The table is implemented as written: **the first matching row wins**, and
//! a fact the rows need that cannot be read stops the walk at row 9. Rows 1
//! to 4 come first, so a list that proves a clip saved or gone is believed
//! whichever Store the record was bound to.
//!
//! | # | State |
//! | --- | --- |
//! | 1 | `D`'s list holds it, not in Trash |
//! | 2 | `W ≠ D`, and `W`'s list holds it, not in Trash |
//! | 3 | `D`'s or `W`'s list holds it, in Trash |
//! | 4 | F4: removed for good |
//! | 5 | F5: bound to another Store |
//! | 6 | `W` named, but `W`'s list does not hold it |
//! | 7 | `D`'s list once held it and does not now |
//! | 8 | F3 is unknown |
//! | 9 | A read failed, or the budget ran out |
//! | 10 | Not located, not held, history complete and never held, no purge |
//!
//! **Facts come only from verified reads** (PLAN §5, final review check 2):
//! the port reads each list and system document with the Store client's
//! `snapshot_with_seq`, and a read the Store cannot verify as stored is a
//! failed read. The freeze is a private catalog key the helper cannot read;
//! the Store checks it under its lock (row S5).
//!
//! **F4, removed for good, is read from the lists the lookup already reads**
//! (`D`'s and `W`'s system documents), and from the rest of the Profile only
//! where it can still change the answer: rows 6 to 8. Reading every
//! workspace of the Profile for every lookup would make a first save cost a
//! list per workspace, against the spec's "at most two an attempt". Row 10
//! needs no wider read: an id `D`'s complete history never held, and that is
//! located nowhere, never reached another workspace from `D`, and the Store
//! refuses a purged id in `D` itself (S5).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use koru_core::ids::{DocumentId, WorkspaceId};

/// Whether a list holds an id now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    No,
    /// Held; `in_trash` by its own stamp or an ancestor's, by the logical
    /// parent of D37.
    Yes {
        in_trash: bool,
    },
}

/// Whether a list once held an id (F3, D43): three answers, never two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldBefore {
    Yes,
    No,
    /// The history is trimmed, or a removed entry's id cannot be read.
    Unknown,
}

/// One workspace's list, read once through a verified read, with the purge
/// events its system documents name.
pub trait List {
    /// F2.
    fn held(&self, id: DocumentId) -> Held;
    /// F3.
    fn held_before(&self, id: DocumentId) -> HeldBefore;
    /// F4, for this workspace.
    fn purged(&self, id: DocumentId) -> bool;
}

/// A read that is not a fact: it failed, the Store could not verify it as
/// stored, or the budget ended first. Row 9.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAFact;

/// The Store as the lookup reads it. **Blocking**, called on the helper's
/// own thread.
pub trait Facts {
    /// F1: the workspace the catalog names for the id, or none.
    fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact>;
    /// F2 to F4 for one workspace: its list and its system documents, each
    /// through a verified read.
    fn list(&self, workspace: WorkspaceId) -> Result<Rc<dyn List>, NotAFact>;
    /// The other workspaces of `workspace`'s Profile.
    fn profile_of(&self, workspace: WorkspaceId) -> Vec<WorkspaceId>;
}

/// The clip's destination, as this Store knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// `D`, a workspace of this Store.
    Known(WorkspaceId),
    /// The record names a workspace this Store does not have: it has no list
    /// here to hold the clip, and nothing says what it once held.
    Unknown,
}

/// The row that matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Rows 1 and 2: the list of `workspace` holds the clip, not in Trash.
    Held { workspace: WorkspaceId },
    /// Row 3.
    InTrash,
    /// Row 4.
    RemovedForGood,
    /// Row 5.
    OtherStore,
    /// Row 6.
    LocatedNotHeld,
    /// Row 7.
    OnceHeld,
    /// Row 8.
    HistoryUnknown,
    /// Row 9.
    NotAFact,
    /// Row 10.
    NotFound,
}

impl Row {
    /// The row's number in the spec's table, for `D`.
    pub fn number(self, destination: Destination) -> u8 {
        match self {
            Row::Held { workspace } if destination == Destination::Known(workspace) => 1,
            Row::Held { .. } => 2,
            Row::InTrash => 3,
            Row::RemovedForGood => 4,
            Row::OtherStore => 5,
            Row::LocatedNotHeld => 6,
            Row::OnceHeld => 7,
            Row::HistoryUnknown => 8,
            Row::NotAFact => 9,
            Row::NotFound => 10,
        }
    }
}

/// Each list read for a contact, by workspace: a read that was not a fact
/// is kept too, so it is not tried again within the contact.
type Lists = RefCell<HashMap<WorkspaceId, Result<Rc<dyn List>, NotAFact>>>;

/// One contact's lookups: every list is read at most once, so a `hello`
/// carrying rechecks in the destination's workspace reads that list once.
/// A list read after the deadline is not a fact.
pub struct Lookup<'a, F: Facts + ?Sized> {
    facts: &'a F,
    deadline: Instant,
    lists: Lists,
    list_reads: Cell<usize>,
    locates: Cell<usize>,
}

impl<'a, F: Facts + ?Sized> Lookup<'a, F> {
    pub fn new(facts: &'a F, deadline: Instant) -> Self {
        Self {
            facts,
            deadline,
            lists: RefCell::new(HashMap::new()),
            list_reads: Cell::new(0),
            locates: Cell::new(0),
        }
    }

    /// How many lists were read, for the cost the plan measures.
    pub fn list_reads(&self) -> usize {
        self.list_reads.get()
    }

    /// How many locations were asked.
    pub fn locates(&self) -> usize {
        self.locates.get()
    }

    fn in_time(&self) -> Result<(), NotAFact> {
        if Instant::now() < self.deadline {
            Ok(())
        } else {
            Err(NotAFact)
        }
    }

    /// `workspace`'s list, read once for this contact.
    pub fn list(&self, workspace: WorkspaceId) -> Result<Rc<dyn List>, NotAFact> {
        if let Some(read) = self.lists.borrow().get(&workspace) {
            return read.clone();
        }
        let read = self.in_time().and_then(|()| {
            self.list_reads.set(self.list_reads.get() + 1);
            self.facts.list(workspace)
        });
        let read = read.and_then(|list| self.in_time().map(|()| list));
        self.lists.borrow_mut().insert(workspace, read.clone());
        read
    }

    /// F1, within the contact's budget.
    pub fn locate(&self, id: DocumentId) -> Result<Option<WorkspaceId>, NotAFact> {
        self.in_time()?;
        self.locates.set(self.locates.get() + 1);
        let located = self.facts.locate(id)?;
        self.in_time()?;
        Ok(located)
    }

    /// The first row of the table that matches `clip`, destined for `D`.
    /// `bound_here`: whether the record's `koru_store` is this Store's (F5).
    pub fn row(&self, clip: DocumentId, destination: Destination, bound_here: bool) -> Row {
        self.walk(clip, destination, bound_here)
            .unwrap_or(Row::NotAFact)
    }

    fn walk(
        &self,
        clip: DocumentId,
        destination: Destination,
        bound_here: bool,
    ) -> Result<Row, NotAFact> {
        let d = match destination {
            Destination::Known(d) => Some((d, self.list(d)?)),
            Destination::Unknown => None,
        };
        let d_held = d.as_ref().map_or(Held::No, |(_, list)| list.held(clip));
        // Row 1: `D`'s list alone settles it.
        if let (Some((d, _)), Held::Yes { in_trash: false }) = (&d, d_held) {
            return Ok(Row::Held { workspace: *d });
        }
        let located = self.locate(clip)?;
        let d_id = d.as_ref().map(|(d, _)| *d);
        let w = match located.filter(|w| Some(*w) != d_id) {
            Some(w) => Some((w, self.list(w)?)),
            None => None,
        };
        let w_held = w.as_ref().map_or(Held::No, |(_, list)| list.held(clip));
        // Row 2.
        if let (Some((w, _)), Held::Yes { in_trash: false }) = (&w, w_held) {
            return Ok(Row::Held { workspace: *w });
        }
        // Row 3.
        if matches!(d_held, Held::Yes { in_trash: true })
            || matches!(w_held, Held::Yes { in_trash: true })
        {
            return Ok(Row::InTrash);
        }
        // Row 4, from the lists already read.
        let read: Vec<&Rc<dyn List>> = d.iter().chain(w.iter()).map(|(_, list)| list).collect();
        if read.iter().any(|list| list.purged(clip)) {
            return Ok(Row::RemovedForGood);
        }
        // Row 5.
        if !bound_here {
            return Ok(Row::OtherStore);
        }
        let history = d
            .as_ref()
            .map_or(HeldBefore::Unknown, |(_, list)| list.held_before(clip));
        let unclear = if located.is_some() {
            Some(Row::LocatedNotHeld)
        } else if history == HeldBefore::Yes {
            Some(Row::OnceHeld)
        } else if history == HeldBefore::Unknown {
            Some(Row::HistoryUnknown)
        } else {
            None
        };
        let Some(unclear) = unclear else {
            return Ok(Row::NotFound);
        };
        // Row 4 again, across the rest of the Profile: only here can a purge
        // elsewhere still change the answer.
        let profile = d_id.or(located);
        if let Some(anchor) = profile {
            let read: Vec<WorkspaceId> = d_id
                .iter()
                .chain(w.iter().map(|(w, _)| w))
                .copied()
                .collect();
            for other in self.facts.profile_of(anchor) {
                if read.contains(&other) {
                    continue;
                }
                if self.list(other)?.purged(clip) {
                    return Ok(Row::RemovedForGood);
                }
            }
        }
        Ok(unclear)
    }
}
