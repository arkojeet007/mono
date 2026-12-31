// SPDX-License-Identifier: MPL-2.0

//! The one lookup rule (TECHNICAL §10, D42): **every row against a Store
//! fake holding that state** (PLAN, Increment 4). `D` is the destination,
//! `W` the workspace the catalog names.

use std::time::{Duration, Instant};

use koru_core::ids::{DocumentId, WorkspaceId};

use super::fake::{FakeStore, State};
use crate::lookup::{Destination, Lookup, Row};

struct World {
    d: WorkspaceId,
    w: WorkspaceId,
    elsewhere: WorkspaceId,
    clip: DocumentId,
    store: FakeStore,
}

/// Three workspaces of one Profile, and a clip nobody has seen.
fn world() -> World {
    let (d, w, elsewhere) = (WorkspaceId::new(), WorkspaceId::new(), WorkspaceId::new());
    World {
        d,
        w,
        elsewhere,
        clip: DocumentId::new(),
        store: FakeStore::new(State::with_workspaces(&[d, w, elsewhere])),
    }
}

impl World {
    fn edit(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.store.state.borrow_mut());
    }

    fn row(&self) -> Row {
        self.row_for(Destination::Known(self.d), true)
    }

    fn row_for(&self, destination: Destination, bound_here: bool) -> Row {
        Lookup::new(&self.store, far()).row(self.clip, destination, bound_here)
    }
}

fn far() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

#[test]
fn row_1_d_lists_it_outside_trash() {
    let world = world();
    world.edit(|s| s.publish(world.d, world.clip, None));
    let lookup = Lookup::new(&world.store, far());
    let row = lookup.row(world.clip, Destination::Known(world.d), true);
    assert_eq!(row, Row::Held { workspace: world.d });
    assert_eq!(row.number(Destination::Known(world.d)), 1);
    // `D`'s list alone settles it: nothing else is read.
    assert_eq!((lookup.list_reads(), lookup.locates()), (1, 0));
}

#[test]
fn row_1_holds_with_no_location_after_a_restart() {
    // TECHNICAL §20, *Listed, restarted, no location*: the manifest was
    // committed and the location never recorded.
    let world = world();
    world.edit(|s| s.list(world.d).hold(world.clip, None));
    assert_eq!(world.row(), Row::Held { workspace: world.d });
}

#[test]
fn row_2_a_moved_clip_is_found_where_w_lists_it() {
    let world = world();
    world.edit(|s| {
        s.list(world.d).hold(world.clip, None);
        s.list(world.d).remove(world.clip);
        s.publish(world.w, world.clip, None);
    });
    let row = world.row();
    assert_eq!(row, Row::Held { workspace: world.w });
    assert_eq!(row.number(Destination::Known(world.d)), 2);
}

/// **L2 against L6** (PLAN, Increment 4): located in `W` *with* `W` listing it
/// is saved; located in `W` *without* `W` listing it is unconfirmed. The
/// provisioned body of the plan's section 3 never becomes **Saved**.
#[test]
fn row_2_against_row_6_a_location_alone_never_saves() {
    let listed = world();
    listed.edit(|s| s.publish(listed.w, listed.clip, None));
    assert_eq!(
        listed.row(),
        Row::Held {
            workspace: listed.w
        }
    );

    let provisioned = world();
    provisioned.edit(|s| {
        s.locations.insert(provisioned.clip, provisioned.w);
    });
    assert_eq!(provisioned.row(), Row::LocatedNotHeld);
    assert_eq!(
        provisioned.row().number(Destination::Known(provisioned.d)),
        6
    );

    // The same body provisioned in `D` itself.
    let in_d = world();
    in_d.edit(|s| {
        s.locations.insert(in_d.clip, in_d.d);
    });
    assert_eq!(in_d.row(), Row::LocatedNotHeld);
}

#[test]
fn row_3_in_trash_by_its_own_stamp_or_an_ancestors_in_d_or_w() {
    let own = world();
    own.edit(|s| {
        s.publish(own.d, own.clip, None);
        s.list(own.d).trash(own.clip);
    });
    assert_eq!(own.row(), Row::InTrash);

    let ancestor = world();
    let parent = DocumentId::new();
    ancestor.edit(|s| {
        s.publish(ancestor.d, parent, None);
        s.publish(ancestor.d, ancestor.clip, Some(parent));
        s.list(ancestor.d).trash(parent);
    });
    assert_eq!(ancestor.row(), Row::InTrash);

    let in_w = world();
    in_w.edit(|s| {
        s.publish(in_w.w, in_w.clip, None);
        s.list(in_w.w).trash(in_w.clip);
    });
    assert_eq!(in_w.row(), Row::InTrash);
}

#[test]
fn row_4_removed_for_good_in_d_in_w_or_elsewhere_in_the_profile() {
    let in_d = world();
    in_d.edit(|s| {
        s.list(in_d.d).remove(in_d.clip);
        s.list(in_d.d).purged.insert(in_d.clip);
    });
    assert_eq!(in_d.row(), Row::RemovedForGood);

    let in_w = world();
    in_w.edit(|s| {
        s.locations.insert(in_w.clip, in_w.w);
        s.list(in_w.w).purged.insert(in_w.clip);
    });
    assert_eq!(in_w.row(), Row::RemovedForGood);

    // Moved out of `D`, then removed for good in a third workspace of the
    // Profile, its location gone: without the wider read it would be row 7.
    let elsewhere = world();
    elsewhere.edit(|s| {
        s.list(elsewhere.d).hold(elsewhere.clip, None);
        s.list(elsewhere.d).remove(elsewhere.clip);
        s.list(elsewhere.elsewhere).purged.insert(elsewhere.clip);
    });
    assert_eq!(elsewhere.row(), Row::RemovedForGood);

    // A purge in a workspace of another Profile is not this clip's.
    let other_profile = world();
    other_profile.edit(|s| {
        s.list(other_profile.d).hold(other_profile.clip, None);
        s.list(other_profile.d).remove(other_profile.clip);
        s.list(other_profile.elsewhere)
            .purged
            .insert(other_profile.clip);
        s.profiles.insert(other_profile.elsewhere, 2);
    });
    assert_eq!(other_profile.row(), Row::OnceHeld);
}

#[test]
fn row_5_bound_to_another_store_only_after_rows_1_to_4() {
    let absent = world();
    assert_eq!(
        absent.row_for(Destination::Known(absent.d), false),
        Row::OtherStore
    );
    // Q10 (TECHNICAL §19 item 25): a save that reached Koru before an
    // identity reset is found by where it is.
    let listed = world();
    listed.edit(|s| s.publish(listed.d, listed.clip, None));
    assert_eq!(
        listed.row_for(Destination::Known(listed.d), false),
        Row::Held {
            workspace: listed.d
        }
    );
}

#[test]
fn row_6_w_named_without_its_list_holding_it() {
    let world = world();
    world.edit(|s| {
        s.locations.insert(world.clip, world.w);
        // Even with `D`'s history saying it once held it: row 6 comes first.
        s.list(world.d).removed.insert(world.clip);
    });
    assert_eq!(world.row(), Row::LocatedNotHeld);
}

#[test]
fn row_7_d_once_held_it_and_does_not_now() {
    let world = world();
    world.edit(|s| {
        s.list(world.d).hold(world.clip, None);
        s.list(world.d).remove(world.clip);
    });
    let row = world.row();
    assert_eq!(
        (row, row.number(Destination::Known(world.d))),
        (Row::OnceHeld, 7)
    );
}

#[test]
fn row_8_history_unknown_including_a_destination_this_store_lacks() {
    let trimmed = world();
    trimmed.edit(|s| s.list(trimmed.d).trimmed = true);
    assert_eq!(trimmed.row(), Row::HistoryUnknown);

    let gone = world();
    assert_eq!(
        gone.row_for(Destination::Unknown, true),
        Row::HistoryUnknown
    );
}

#[test]
fn row_9_any_failed_read_before_a_row_matches() {
    let d_unreadable = world();
    d_unreadable.edit(|s| {
        s.publish(d_unreadable.d, d_unreadable.clip, None);
        s.unreadable.insert(d_unreadable.d);
    });
    assert_eq!(d_unreadable.row(), Row::NotAFact);

    let locate_fails = world();
    locate_fails.edit(|s| s.locate_fails = true);
    assert_eq!(locate_fails.row(), Row::NotAFact);

    let w_unreadable = world();
    w_unreadable.edit(|s| {
        s.publish(w_unreadable.w, w_unreadable.clip, None);
        s.unreadable.insert(w_unreadable.w);
    });
    assert_eq!(w_unreadable.row(), Row::NotAFact);

    // The wider read of row 4 fails: not a fact either.
    let profile_unreadable = world();
    profile_unreadable.edit(|s| {
        s.list(profile_unreadable.d)
            .hold(profile_unreadable.clip, None);
        s.list(profile_unreadable.d).remove(profile_unreadable.clip);
        s.unreadable.insert(profile_unreadable.elsewhere);
    });
    assert_eq!(profile_unreadable.row(), Row::NotAFact);

    // The budget ran out.
    let late = world();
    late.edit(|s| s.publish(late.d, late.clip, None));
    let spent = Lookup::new(&late.store, Instant::now());
    assert_eq!(
        spent.row(late.clip, Destination::Known(late.d), true),
        Row::NotAFact
    );
}

#[test]
fn row_10_not_found_reads_one_list_and_one_location() {
    let world = world();
    let lookup = Lookup::new(&world.store, far());
    let row = lookup.row(world.clip, Destination::Known(world.d), true);
    assert_eq!(
        (row, row.number(Destination::Known(world.d))),
        (Row::NotFound, 10)
    );
    assert_eq!((lookup.list_reads(), lookup.locates()), (1, 1));
}

/// PLAN, final review check 2: a list edit still queued cannot settle
/// anything, and once flushed the same edit settles it. A queued edit is a
/// list the Store cannot verify as stored, so its read is not a fact.
#[test]
fn a_queued_list_edit_settles_nothing_until_it_is_flushed() {
    // A Trash still queued.
    let trash = world();
    trash.edit(|s| {
        s.publish(trash.d, trash.clip, None);
        s.list(trash.d).trash(trash.clip);
        s.unreadable.insert(trash.d);
    });
    assert_eq!(trash.row(), Row::NotAFact);
    trash.edit(|s| {
        s.unreadable.remove(&trash.d);
    });
    assert_eq!(trash.row(), Row::InTrash);

    // A listing still queued.
    let listing = world();
    listing.edit(|s| {
        s.publish(listing.d, listing.clip, None);
        s.unreadable.insert(listing.d);
    });
    assert_eq!(listing.row(), Row::NotAFact);
    listing.edit(|s| {
        s.unreadable.remove(&listing.d);
    });
    assert_eq!(
        listing.row(),
        Row::Held {
            workspace: listing.d
        }
    );
}

/// TECHNICAL §10, *the cost*: one list per list consulted, at most two an
/// attempt; a contact reads each list once, whatever it asks.
#[test]
fn a_lookup_reads_at_most_two_lists_and_a_contact_reads_each_once() {
    let world = world();
    world.edit(|s| s.publish(world.w, world.clip, None));
    let lookup = Lookup::new(&world.store, far());
    assert_eq!(
        lookup.row(world.clip, Destination::Known(world.d), true),
        Row::Held { workspace: world.w }
    );
    assert_eq!(lookup.list_reads(), 2);
    for _ in 0..5 {
        lookup.row(DocumentId::new(), Destination::Known(world.d), true);
    }
    assert_eq!(lookup.list_reads(), 2, "D's list was read again");
}
