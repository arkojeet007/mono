// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_api_client::directory_roots::DirectoryRootId;

fn target(root: DirectoryRootId, name: &str) -> DirectoryTarget {
    DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(std::path::Path::new(name)),
    }
}
fn view() -> NotepadView {
    NotepadView::new(
        target(DirectoryRootId::new(), "before.txt"),
        DirectoryFile {
            bytes: b"original\r\n".to_vec(),
            fingerprint: "baseline".into(),
        },
        "before.txt".into(),
    )
    .unwrap()
}

#[test]
fn queued_save_keeps_its_authored_snapshot_and_uses_the_acknowledged_target() {
    let mut view = view();
    assert!(view.begin_rename(7));
    assert!(view.paste_text("submitted "));
    let submitted = view.raw_text().unwrap().to_owned();
    view.request_save();
    assert!(view.is_saving());
    assert!(view.take_requests().is_empty());
    assert!(view.paste_text("later "));
    let latest = view.raw_text().unwrap().to_owned();
    let destination = target(view.target.root, "after.txt");
    assert!(view.finish_rename(7, RenameOutcome::Moved(destination.clone())));
    assert_eq!(view.name(), "after.txt");
    let request = view.take_requests().pop().unwrap();
    let NotepadRequest::Save {
        request_id,
        target,
        bytes,
        expected_fingerprint,
    } = request
    else {
        panic!("expected queued Save")
    };
    assert_eq!(target, destination);
    assert_eq!(bytes, submitted.as_bytes());
    assert_eq!(expected_fingerprint, "baseline");
    assert!(view.apply_saved(request_id, "new baseline".into(), vec![]));
    assert_eq!(view.raw_text(), Some(latest.as_str()));
    assert!(view.is_dirty(), "typing after Ctrl+S must remain unsaved");
}

#[test]
fn active_save_and_foreign_rename_cannot_be_taken_over() {
    let mut view = view();
    view.paste_text("edit");
    view.request_save();
    assert!(!view.begin_rename(1));
    let NotepadRequest::Save { request_id, .. } = view.take_requests().pop().unwrap() else {
        panic!()
    };
    view.apply_save_error(request_id, FileFailure::Other("failed".into()), vec![]);
    assert!(view.begin_rename(2));
    assert!(view.begin_rename(2));
    assert!(!view.begin_rename(3));
    assert!(!view.finish_rename(1, RenameOutcome::Unchanged));
    assert_eq!(view.rename_operation(), Some(2));
}

#[test]
fn unconfirmed_and_late_tabs_keep_text_and_never_release_old_path_saves() {
    for outcome in [RenameOutcome::Unconfirmed, RenameOutcome::Detached] {
        let mut view = view();
        view.begin_rename(4);
        view.paste_text("held text");
        view.request_save();
        let text = view.raw_text().unwrap().to_owned();
        view.finish_rename(4, outcome);
        assert_eq!(view.raw_text(), Some(text.as_str()));
        assert!(view.is_dirty());
        assert!(!view.is_saving());
        assert_eq!(view.status(), FileStatus::Unavailable);
        view.request_check();
        view.request_save();
        assert!(view.take_requests().is_empty());
        assert!(!view.enabled(Action::OpenInApp));
        assert!(view.enabled(Action::Reload));
        view.request_reload(false);
        assert!(matches!(
            view.take_requests().as_slice(),
            [NotepadRequest::ConfirmReload]
        ));
        view.request_save_copy();
        assert!(matches!(
            view.take_requests().as_slice(),
            [NotepadRequest::SaveCopy { .. }]
        ));
    }
}

#[test]
fn explicit_reload_can_recover_an_unconfirmed_old_address() {
    let mut view = view();
    view.begin_rename(5);
    view.paste_text("retained");
    view.request_save();
    view.finish_rename(5, RenameOutcome::Unconfirmed);
    view.request_reload(true);
    let NotepadRequest::Read { ticket, .. } = view.take_requests().pop().unwrap() else {
        panic!()
    };
    assert!(view.apply_read(
        ticket,
        DirectoryFile {
            bytes: b"current disk".to_vec(),
            fingerprint: "current".into()
        }
    ));
    assert!(!view.target_unconfirmed);
    assert_eq!(view.raw_text(), Some("current disk"));
    view.paste_text("new edit");
    view.request_save();
    assert!(matches!(
        view.take_requests().as_slice(),
        [NotepadRequest::Save { .. }]
    ));
}

#[test]
fn rename_retires_old_reads_and_restarts_a_loading_pane_at_its_new_address() {
    let root = DirectoryRootId::new();
    let mut view = NotepadView::loading(target(root, "before.txt"), "before.txt".into());
    let NotepadRequest::Read { ticket: old, .. } = view.take_requests().pop().unwrap() else {
        panic!()
    };
    assert!(view.begin_rename(6));
    assert!(!view.enabled(Action::Reload));
    view.finish_rename(6, RenameOutcome::Moved(target(root, "after.txt")));
    assert!(!view.apply_read(
        old,
        DirectoryFile {
            bytes: b"stale".to_vec(),
            fingerprint: "old".into()
        }
    ));
    let NotepadRequest::Read { target, ticket } = view.take_requests().pop().unwrap() else {
        panic!()
    };
    assert_eq!(ticket.intent, ReadIntent::Check);
    assert_eq!(
        target.relative,
        DirectoryPath::from_path(std::path::Path::new("after.txt"))
    );
    assert!(view.apply_read(
        ticket,
        DirectoryFile {
            bytes: b"fresh".to_vec(),
            fingerprint: "fresh".into()
        }
    ));
    assert_eq!(view.raw_text(), Some("fresh"));
}

#[test]
fn rename_preserves_an_explicit_open_without_upgrading_background_intent() {
    for explicit in [false, true] {
        let root = DirectoryRootId::new();
        let mut view = NotepadView::loading(target(root, "before.txt"), "before.txt".into());
        if explicit {
            view.request_reload(false);
        }
        let prior = view.pending_read.unwrap().intent;
        view.take_requests();
        assert!(view.begin_rename(17));
        assert!(view.finish_rename(17, RenameOutcome::Moved(target(root, "after.txt"))));
        let NotepadRequest::Read { ticket, .. } = view.take_requests().pop().unwrap() else {
            panic!()
        };
        assert_eq!(ticket.intent, prior);
    }
}

#[test]
fn refused_rename_releases_the_original_save_but_root_removal_cancels_it() {
    let mut view = view();
    let original = view.target.clone();
    view.begin_rename(8);
    view.paste_text("edit");
    view.request_save();
    view.finish_rename(8, RenameOutcome::Unchanged);
    let NotepadRequest::Save {
        target, request_id, ..
    } = view.take_requests().pop().unwrap()
    else {
        panic!()
    };
    assert_eq!(target, original);
    view.apply_save_error(request_id, FileFailure::Other("failed".into()), vec![]);
    assert!(view.begin_rename(9));
    view.request_save();
    view.root_removed();
    assert!(!view.is_renaming());
    assert!(!view.is_saving());
    assert!(view.take_requests().is_empty());
    assert!(!view.finish_rename(
        9,
        RenameOutcome::Moved(super::tests::target(original.root, "after.txt"))
    ));
}
