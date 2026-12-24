// SPDX-License-Identifier: MPL-2.0

use super::state::{ReadDecision, ReadIntent, ReadTicket, SaveState};

fn ticket(state: &SaveState, request_id: u64, intent: ReadIntent) -> ReadTicket {
    ReadTicket {
        request_id,
        baseline: Some(state.baseline()),
        intent,
    }
}

#[test]
fn acknowledgement_does_not_mark_later_typing_saved() {
    let mut state = SaveState::new("before", "old".into());
    assert!(state.begin_save(1, "submitted"));
    state.observe("typed while saving");
    assert!(state.acknowledged(1, "new".into()));
    assert!(!state.dirty("submitted"));
    assert!(state.dirty("typed while saving"));
    assert_eq!(state.fingerprint, "new");
}

#[test]
fn an_old_acknowledgement_cannot_finish_a_newer_save() {
    let mut state = SaveState::new("before", "old".into());
    assert!(state.begin_save(1, "first"));
    assert!(state.failed(1));
    assert!(state.begin_save(2, "second"));
    assert!(!state.acknowledged(1, "unexpected".into()));
    assert!(!state.failed(1));
    assert_eq!(state.text, "before");
    assert_eq!(state.fingerprint, "old");
    assert_eq!(state.pending.as_ref().unwrap().request_id, 2);
    assert!(state.acknowledged(2, "second version".into()));
    assert_eq!(state.text, "second");
}

#[test]
fn undo_to_the_old_baseline_during_save_needs_a_close_guard_until_ack() {
    let mut state = SaveState::new("before", "old".into());
    assert!(state.begin_save(1, "submitted"));
    state.observe("before");
    assert!(!state.dirty("before"));
    assert!(state.pending.is_some());
    assert!(state.acknowledged(1, "new".into()));
    assert!(state.dirty("before"));
}

#[test]
fn slow_focus_check_leaves_typing_live_and_returns_conflict() {
    let mut state = SaveState::new("before", "old".into());
    let check = ticket(&state, 1, ReadIntent::Check);
    // A captured ticket does not lock a buffer. This models the worker waiting
    // while multiple authored input events arrive on the window thread.
    for current in ["b", "be", "between"] {
        state.observe(current);
    }
    assert_eq!(state.revision, 3);
    assert_eq!(
        state.decide_read(check, "external", "between"),
        ReadDecision::Changed
    );
    assert_eq!(state.text, "before");
    assert_eq!(state.fingerprint, "old");
    assert!(state.dirty("between"));
}

#[test]
fn late_focus_check_cannot_roll_back_a_successful_save_even_with_same_fingerprint() {
    let mut state = SaveState::new("before", "same fingerprint".into());
    let check = ticket(&state, 1, ReadIntent::Check);
    assert!(state.begin_save(2, "after"));
    assert_eq!(
        state.decide_read(check, "external", "after"),
        ReadDecision::Stale
    );
    assert!(state.acknowledged(2, "same fingerprint".into()));
    assert_eq!(
        state.decide_read(check, "external", "after"),
        ReadDecision::Stale
    );
}

#[test]
fn same_disk_version_does_not_replace_a_dirty_buffer() {
    let mut state = SaveState::new("before", "old".into());
    let check = ticket(&state, 1, ReadIntent::Check);
    state.observe("dirty");
    assert_eq!(state.decide_read(check, "old", "dirty"), ReadDecision::Same);
    assert!(state.dirty("dirty"));
}

#[test]
fn reload_discard_permission_applies_only_to_the_captured_edit_generation() {
    let mut state = SaveState::new("before", "old".into());
    state.observe("dirty");
    let denied = ticket(
        &state,
        1,
        ReadIntent::Reload {
            discard_changes: false,
        },
    );
    let approved = ticket(
        &state,
        2,
        ReadIntent::Reload {
            discard_changes: true,
        },
    );
    assert_eq!(
        state.decide_read(denied, "new", "dirty"),
        ReadDecision::Changed
    );
    assert_eq!(
        state.decide_read(approved, "new", "dirty"),
        ReadDecision::Replace
    );
    state.observe("more typing");
    assert_eq!(
        state.decide_read(approved, "new", "more typing"),
        ReadDecision::Changed
    );
}

#[test]
fn typing_and_undo_while_checking_still_counts_as_a_new_edit_generation() {
    let mut state = SaveState::new("before", "old".into());
    let check = ticket(&state, 1, ReadIntent::Check);
    state.observe("typed");
    state.observe("before");
    assert!(!state.dirty("before"));
    assert_eq!(
        state.decide_read(check, "external", "before"),
        ReadDecision::Changed
    );
}

#[test]
fn reload_retires_all_older_read_generations() {
    let mut state = SaveState::new("before", "old".into());
    let check = ticket(&state, 1, ReadIntent::Check);
    assert_eq!(
        state.decide_read(check, "external", "before"),
        ReadDecision::Replace
    );
    state.reloaded("external bytes", "external".into());
    assert_eq!(
        state.decide_read(check, "external", "external bytes"),
        ReadDecision::Stale
    );
    assert!(!state.dirty("external bytes"));
}

#[test]
fn root_removal_retires_reads_but_retains_save_ack_copy_and_later_edits() {
    use super::*;
    use koru_api_client::directory_roots::{
        DirectoryFile, DirectoryPath, DirectoryRootId, DirectoryTarget,
    };
    let mut view = NotepadView::new(
        DirectoryTarget {
            root: DirectoryRootId::new(),
            relative: DirectoryPath::UnixBytes(b"file.txt".to_vec()),
        },
        DirectoryFile {
            bytes: b"before".to_vec(),
            fingerprint: "old".into(),
        },
        "file.txt".into(),
    )
    .unwrap();
    view.request_check();
    let check = view
        .take_requests()
        .into_iter()
        .find_map(|r| {
            if let NotepadRequest::Read { ticket, .. } = r {
                Some(ticket)
            } else {
                None
            }
        })
        .unwrap();
    view.paste_text("save");
    view.request_save();
    let save = view
        .take_requests()
        .into_iter()
        .find_map(|r| {
            if let NotepadRequest::Save { request_id, .. } = r {
                Some(request_id)
            } else {
                None
            }
        })
        .unwrap();
    view.paste_text("later");
    let text = view.raw_text().unwrap().to_string();
    view.root_removed();
    assert!(!view.enabled(Action::Reload));
    assert!(!view.enabled(Action::OpenInApp));
    assert!(!view.apply_read(
        check,
        DirectoryFile {
            bytes: b"stale".to_vec(),
            fingerprint: "stale".into()
        }
    ));
    assert!(view.apply_saved(save, "saved".into(), vec![]));
    assert_eq!(view.status(), FileStatus::Unavailable);
    assert_eq!(view.raw_text(), Some(text.as_str()));
    assert!(view.is_dirty());
    view.request_check();
    assert!(view.take_requests().is_empty());
    view.request_save_copy();
    assert!(matches!(
        view.take_requests().as_slice(),
        [NotepadRequest::SaveCopy { .. }]
    ));
}
