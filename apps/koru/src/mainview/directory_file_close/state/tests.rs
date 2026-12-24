// SPDX-License-Identifier: MPL-2.0

use super::*;
fn dirty(tab: u64, revision: u64) -> Snapshot {
    Snapshot {
        tab,
        revision,
        dirty: true,
        saving: false,
    }
}

#[test]
fn discard_only_covers_the_revision_the_person_saw() {
    let mut guard = Guard::new(vec![1]);
    guard.discard(1, 3);
    assert_eq!(guard.next(&[dirty(1, 3)]), Next::Ready);
    assert_eq!(guard.next(&[dirty(1, 4)]), Next::Prompt(1));
}

#[test]
fn bulk_close_waits_for_every_file_before_dropping_any() {
    let mut guard = Guard::new(vec![1, 2]);
    let snapshots = [dirty(1, 2), dirty(2, 9)];
    assert_eq!(guard.next(&snapshots), Next::Prompt(1));
    guard.discard(1, 2);
    assert_eq!(guard.next(&snapshots), Next::Prompt(2));
    guard.discard(2, 9);
    assert_eq!(guard.next(&snapshots), Next::Ready);
}

#[test]
fn pending_save_cannot_be_bypassed_by_undo_or_discard() {
    let mut guard = Guard::new(vec![1]);
    guard.discard(1, 2);
    let mut snapshot = dirty(1, 2);
    snapshot.saving = true;
    snapshot.dirty = false;
    assert_eq!(guard.next(&[snapshot]), Next::Wait(1));
    snapshot.saving = false;
    assert_eq!(guard.next(&[snapshot]), Next::Ready);
}

#[test]
fn failed_save_or_typing_after_the_submission_returns_to_the_choice() {
    let guard = Guard::new(vec![1]);
    let mut snapshot = dirty(1, 2);
    snapshot.saving = true;
    assert_eq!(guard.next(&[snapshot]), Next::Wait(1));
    snapshot.saving = false;
    snapshot.revision = 3;
    assert_eq!(guard.next(&[snapshot]), Next::Prompt(1));
    snapshot.dirty = false;
    assert_eq!(guard.next(&[snapshot]), Next::Ready);
}

#[test]
fn replacement_approval_does_not_cover_new_dirty_tabs() {
    let mut guard = Guard::new(vec![1]);
    guard.discard(1, 1);
    assert!(guard.covers(&[dirty(1, 1)]));
    assert!(!guard.covers(&[dirty(1, 1), dirty(2, 1)]));
    assert!(
        !Guard::default().covers(&[dirty(1, 1)]),
        "cancelled consent is empty"
    );
}
