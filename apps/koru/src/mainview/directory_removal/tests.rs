// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::notepad_view::{FileStatus, NotepadView};
use koru_api_client::directory_roots::{DirectoryFile, DirectoryPath, DirectoryTarget};

fn file(view: &mut MainView, root: DirectoryRootId) -> u64 {
    let file = NotepadView::new(
        DirectoryTarget {
            root,
            relative: DirectoryPath::from_path(std::path::Path::new("note.txt")),
        },
        DirectoryFile {
            bytes: b"original".to_vec(),
            fingerprint: "initial".into(),
        },
        "note.txt".into(),
    )
    .unwrap();
    let tab = tab::Tab::notepad(file);
    let id = tab.id;
    view.tabs_mut().push(tab);
    id
}
fn removed() -> DirectoryRootsSnapshot {
    DirectoryRootsSnapshot {
        revision: 2,
        roots: vec![],
    }
}

#[test]
fn success_prunes_only_the_removed_root_and_keeps_other_file_tabs() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let other = DirectoryRootId::new();
    let removed_tab = file(&mut view, root);
    let kept_tab = file(&mut view, other);
    for root in [root, other] {
        view.directory_files.recents.record(
            koru_workspace_host::directory_roots::session::FileTabRef::new(
                root,
                DirectoryPath::from_path(std::path::Path::new("note.txt")),
            )
            .unwrap(),
        );
    }
    view.prepare_root_removal(1, root);
    view.finish_root_removal(1, root, Some(removed()));
    assert!(view.file_view_mut(removed_tab).is_none());
    assert!(view.file_view_mut(kept_tab).is_some());
    assert_eq!(view.directory_files.recents.as_slice().len(), 1);
    assert_eq!(view.directory_files.recents.as_slice()[0].root(), other);
}

#[test]
fn late_edits_remain_unavailable_and_do_not_return_as_session_tokens() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let tab = file(&mut view, root);
    view.prepare_root_removal(3, root);
    view.file_view_mut(tab).unwrap().paste_text("late");
    let text = view
        .file_view_mut(tab)
        .unwrap()
        .raw_text()
        .unwrap()
        .to_string();
    view.finish_root_removal(3, root, Some(removed()));
    let file = view.file_view_mut(tab).unwrap();
    assert_eq!(file.raw_text(), Some(text.as_str()));
    assert_eq!(file.status(), FileStatus::Unavailable);
    file.request_save_copy();
    assert!(
        file.take_requests()
            .iter()
            .any(|r| matches!(r, crate::notepad_view::NotepadRequest::SaveCopy { .. }))
    );
    let mut settings = koru_workspace_host::settings::Settings::default();
    view.capture_session(&mut settings);
    assert!(!settings.tabs.iter().any(|(tab, _)| matches!(
        tab,
        koru_workspace_host::settings::TabRef::DirectoryFile { .. }
    )));
}

#[test]
fn failed_registry_mutation_preserves_every_buffer_and_session_reference() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let tab = file(&mut view, root);
    view.prepare_root_removal(4, root);
    view.finish_root_removal(4, root, None);
    assert_eq!(view.file_view_mut(tab).unwrap().status(), FileStatus::Ready);
    assert!(!view.directory_root_was_removed(root));
}

#[test]
fn stale_failure_cannot_retire_a_newer_removal_receipt() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let tab = file(&mut view, root);
    view.prepare_root_removal(9, root);
    view.finish_root_removal(8, root, None);
    view.finish_root_removal(9, root, Some(removed()));
    assert!(view.file_view_mut(tab).is_none());
}

#[test]
fn removed_root_in_an_old_saved_session_drops_after_authoritative_catalog_arrives() {
    use koru_workspace_host::View;
    let (mut original, workspace) = super::super::harness::container();
    let root = DirectoryRootId::new();
    file(&mut original, root);
    let mut settings = koru_workspace_host::settings::Settings::default();
    original.capture_session(&mut settings);
    let (mut restored, _) = super::super::harness::container();
    View::restore(&mut restored, &workspace, &settings);
    restored.apply_removed_root_snapshot(root, removed());
    restored.maintain_directory_files();
    assert!(
        !restored
            .panes
            .iter_groups()
            .flat_map(|(_, group)| group.tabs().iter())
            .any(|tab| tab.notepad_view().is_some())
    );
    let mut saved_again = koru_workspace_host::settings::Settings::default();
    restored.capture_session(&mut saved_again);
    assert!(!saved_again.tabs.iter().any(|(tab, _)| matches!(
        tab,
        koru_workspace_host::settings::TabRef::DirectoryFile { .. }
    )));
}
