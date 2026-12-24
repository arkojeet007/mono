// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::notepad_view::{FileFailure, NotepadRequest, NotepadView, Problem};
use koru_api_client::directory_roots::{DirectoryFile, DirectoryPath, DirectoryTarget};

fn dirty_file(view: &mut MainView) -> u64 {
    let mut file = NotepadView::new(
        DirectoryTarget {
            root: DirectoryRootId::new(),
            relative: DirectoryPath::from_path(std::path::Path::new("note.txt")),
        },
        DirectoryFile {
            bytes: b"original".to_vec(),
            fingerprint: "initial".into(),
        },
        "note.txt".into(),
    )
    .unwrap();
    assert!(file.paste_text("edit"));
    let tab = Tab::notepad(file);
    let id = tab.id;
    view.tabs_mut().push(tab);
    id
}

/// The one write a tab asked for, by id.
fn save_request(file: &mut NotepadView) -> u64 {
    file.take_requests()
        .into_iter()
        .find_map(|r| match r {
            NotepadRequest::Save { request_id, .. } => Some(request_id),
            _ => None,
        })
        .expect("a save was asked for")
}

/// **A tab whose edits cannot be saved**: its write failed, and failed
/// again. Only such a tab makes a close ask; a healthy one saves itself.
fn blocked_file(view: &mut MainView) -> u64 {
    let id = dirty_file(view);
    let file = view.file_view_mut(id).unwrap();
    for _ in 0..2 {
        file.request_save();
        let request = save_request(file);
        assert!(file.apply_save_error(
            request,
            FileFailure::Other("Access is denied. (os error 5)".into()),
            vec![]
        ));
    }
    assert!(matches!(file.problem(), Some(Problem::SaveFailed(_))));
    id
}

#[test]
fn root_removal_reuses_each_windows_guard_and_ignores_unrelated_dirty_files() {
    let (mut first, _) = super::super::harness::container();
    let (mut second, _) = super::super::harness::container();
    let affected = blocked_file(&mut first);
    let unrelated = blocked_file(&mut second);
    let root = first.file_view_mut(affected).unwrap().target().root;
    let transition = RuntimeTransition::RemoveDirectoryRoot {
        operation: 18,
        root,
    };
    assert!(first.file_runtime_transition_veto(transition));
    assert!(!second.file_runtime_transition_veto(transition));
    first.file_close_answer(koru_ui::ChoiceOutcome::Chosen(2));
    assert!(first.file_view_mut(affected).unwrap().is_dirty());
    assert!(first.file_runtime_transition_veto(transition));
    first.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
    assert!(!first.file_runtime_transition_veto(transition));
    assert!(second.file_view_mut(unrelated).unwrap().is_dirty());
    first.file_view_mut(affected).unwrap().paste_text("later");
    assert!(first.file_runtime_transition_veto(transition));
}

#[test]
fn tab_cancel_keeps_every_buffer_and_discard_cannot_accept_a_later_revision() {
    let (mut view, _) = super::super::harness::container();
    let id = blocked_file(&mut view);
    assert!(view.file_close_tabs_veto(|_| true, false));
    view.file_view_mut(id).unwrap().paste_text("late input");
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
    assert!(view.file_close_open(), "new revision needs its own choice");
    assert!(view.file_view_mut(id).unwrap().is_dirty());
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(2));
    assert!(!view.file_close_open());
    assert!(view.file_view_mut(id).is_some());
    assert!(view.file_close_tabs_veto(|_| true, false));
    view.file_view_mut(id)
        .unwrap()
        .paste_text("another late edit");
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(2));
    assert!(!view.file_close_open(), "Cancel needs no revision consent");
}

#[test]
fn bulk_close_does_not_drop_the_first_file_until_every_file_is_approved() {
    let (mut view, _) = super::super::harness::container();
    let first = blocked_file(&mut view);
    let second = blocked_file(&mut view);
    assert!(view.file_close_tabs_veto(|_| true, false));
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
    assert!(view.file_view_mut(first).is_some());
    assert!(view.file_view_mut(second).is_some());
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(2));
    assert!(view.file_view_mut(first).unwrap().is_dirty());
    assert!(view.file_view_mut(second).unwrap().is_dirty());
}

/// **Autosave's close** (the koru-file-status design): a tab whose edits
/// can reach its file writes them and closes without a question — waiting
/// for the exact write, and writing again what was typed while it ran.
#[test]
fn closing_a_tab_that_can_save_writes_it_and_closes_without_asking() {
    let (mut view, _) = super::super::harness::container();
    let id = dirty_file(&mut view);
    assert!(view.file_window_close_veto());
    let file = view.file_view_mut(id).unwrap();
    let first = save_request(file);
    file.paste_text("after submission");
    assert!(file.apply_saved(first, "saved".into(), vec![]));
    view.maintain_directory_file_close();
    assert!(
        matches!(view.directory_file_close.flow.as_ref().unwrap().shown, Some((Next::Wait(found), _, _)) if found == id),
        "the later typing is written too, never asked about"
    );
    let file = view.file_view_mut(id).unwrap();
    let second = save_request(file);
    assert!(file.apply_saved(second, "saved again".into(), vec![]));
    view.maintain_directory_file_close();
    assert!(view.directory_file_close.flow.is_none(), "closed");
    assert!(!view.file_view_mut(id).unwrap().is_dirty());
}

/// Edits that cannot be saved ask, in the design's words, and offer a copy.
#[test]
fn a_tab_that_cannot_save_asks_before_its_edits_are_lost() {
    let (mut view, _) = super::super::harness::container();
    let id = blocked_file(&mut view);
    assert!(view.file_close_tabs_veto(|_| true, false));
    let choice = view
        .directory_file_close
        .flow
        .as_ref()
        .and_then(|flow| flow.choice.as_ref())
        .expect("a question");
    assert_eq!(choice.title(), "Close note.txt without saving?");
    assert!(
        choice.body().contains("Access is denied."),
        "{}",
        choice.body()
    );
    assert_eq!(choice.labels(), ["Save a copy", "Discard edits", "Cancel"]);
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(0));
    assert!(!view.file_close_open(), "the copy is the answer for now");
    assert!(
        view.file_view_mut(id)
            .unwrap()
            .take_requests()
            .iter()
            .any(|r| matches!(r, NotepadRequest::SaveCopy { .. }))
    );
}

#[test]
fn reload_confirmation_cannot_discard_text_added_after_the_prompt() {
    let (mut view, _) = super::super::harness::container();
    let id = dirty_file(&mut view);
    view.confirm_directory_reload(id);
    view.file_view_mut(id).unwrap().paste_text("later");
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(0));
    assert!(view.file_close_open());
    assert!(view.file_view_mut(id).unwrap().take_requests().is_empty());
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(0));
    assert!(matches!(
        view.file_view_mut(id).unwrap().take_requests().as_slice(),
        [NotepadRequest::Read { .. }]
    ));
}

#[test]
fn workspace_approval_is_bound_to_target_and_revision_and_cancel_revokes_it() {
    let (mut view, _) = super::super::harness::container();
    let id = blocked_file(&mut view);
    let destination = RuntimeTransition::Workspace(koru_core::WorkspaceId::new());
    assert!(view.file_runtime_transition_veto(destination));
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
    assert!(!view.file_runtime_transition_veto(destination));
    view.file_view_mut(id).unwrap().paste_text("new revision");
    assert!(view.file_runtime_transition_veto(destination));
    view.cancel_file_runtime_transition();
    assert!(view.file_runtime_transition_veto(destination));
}

#[test]
fn file_accessibility_returns_after_close_modal_and_focus_leaves_chrome() {
    use accesskit::{Action, Role};
    use koru_workspace_host::accessibility::{Occurrence, Scope, SemanticNode, Slots};
    fn editor(nodes: &[SemanticNode]) -> Option<Occurrence> {
        nodes.iter().find_map(|node| {
            (node.role == Role::MultilineTextInput)
                .then_some(node.occurrence)
                .or_else(|| editor(&node.children))
        })
    }
    let (mut view, mut workspace) = super::super::harness::container();
    let id = dirty_file(&mut view);
    let slot = Slots::default().view();
    let target = editor(&view.semantics(slot, Scope::Whole)).unwrap();
    view.chrome_focus = Some(super::super::chrome_focus::ChromeStop::Lane(
        super::super::chrome_focus::LaneControl::Toggle,
    ));
    assert!(view.accessibility_action(&mut workspace.ws, target, Action::Focus, None));
    assert!(view.chrome_focus.is_none());
    assert!(view.file_view_mut(id).unwrap().editor_input_active());
    view.confirm_directory_reload(id);
    assert!(editor(&view.semantics(slot, Scope::Delta)).is_none());
    assert!(!view.accessibility_action(&mut workspace.ws, target, Action::Focus, None));
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
    assert_eq!(editor(&view.semantics(slot, Scope::Delta)), Some(target));
}

#[test]
fn f6_returns_from_chrome_to_file_editor() {
    koru_features::testing::with(koru_features::Features::ALL_OFF, || {
        let (mut view, _) = super::super::harness::container();
        dirty_file(&mut view);
        assert!(view.focus_chrome());
        assert!(view.chrome_focus.is_some());
        assert!(view.focus_chrome());
        assert!(view.chrome_focus.is_none());
        assert!(
            view.tabs()
                .active_tab()
                .notepad_view()
                .unwrap()
                .editor_input_active()
        );
    });
}

#[test]
fn quit_and_relaunch_consent_are_distinct_and_keep_buffers_until_host_exit() {
    let (mut view, _) = super::super::harness::container();
    let id = blocked_file(&mut view);
    assert!(view.file_runtime_transition_veto(RuntimeTransition::Quit));
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
    assert!(view.file_view_mut(id).unwrap().is_dirty());
    assert!(!view.file_runtime_transition_veto(RuntimeTransition::Quit));
    assert!(view.file_runtime_transition_veto(RuntimeTransition::Relaunch));
    view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(2));
    assert!(view.file_view_mut(id).unwrap().is_dirty());
}

#[test]
fn pending_copy_keeps_original_buffer_until_ack_then_still_requires_a_choice() {
    let (mut view, _) = super::super::harness::container();
    let id = blocked_file(&mut view);
    let file = view.file_view_mut(id).unwrap();
    file.request_save_copy();
    let request = file
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            NotepadRequest::SaveCopy { request_id, .. } => Some(request_id),
            _ => None,
        })
        .unwrap();
    assert!(view.file_window_close_veto());
    assert!(
        matches!(view.directory_file_close.flow.as_ref().unwrap().shown, Some((Next::Wait(found), _, _)) if found == id)
    );
    view.file_view_mut(id)
        .unwrap()
        .apply_copy_result(request, Some(Ok(())), vec![]);
    view.maintain_directory_file_close();
    assert!(
        matches!(view.directory_file_close.flow.as_ref().unwrap().shown, Some((Next::Prompt(found), _, _)) if found == id)
    );
    assert!(view.file_view_mut(id).unwrap().is_dirty());
}

#[test]
fn archive_and_delete_resume_the_exact_operation_after_discard() {
    let workspace = koru_core::WorkspaceId::new();
    for target in [
        RuntimeTransition::ArchiveWorkspace {
            workspace,
            archived: true,
        },
        RuntimeTransition::DeleteWorkspace(workspace),
    ] {
        let (mut view, _) = super::super::harness::container();
        let id = blocked_file(&mut view);
        assert!(view.file_runtime_transition_veto(target));
        view.file_close_answer(koru_ui::ChoiceOutcome::Chosen(1));
        assert!(!view.file_runtime_transition_veto(target));
        assert!(
            matches!(View::take_pane_request(&mut view), Some(PaneRequest::ResumeRuntimeTransition(found)) if found == target)
        );
        assert!(
            view.file_view_mut(id).unwrap().is_dirty(),
            "host still owns executing the operation"
        );
        assert!(
            view.file_runtime_transition_veto(RuntimeTransition::Workspace(workspace)),
            "approval does not authorize a different continuation"
        );
    }
}

#[test]
fn a_new_transition_replaces_the_dialog_without_dropping_its_pending_save() {
    use koru_workspace_host::accessibility::{ControlPart, Occurrence, Slots};
    let (mut view, _) = super::super::harness::container();
    let id = dirty_file(&mut view);
    let old = RuntimeTransition::NativeNavigation(1);
    let new = RuntimeTransition::NativeNavigation(2);
    assert!(view.file_runtime_transition_veto(old));
    let old_instance = view.directory_file_close.flow.as_ref().unwrap().instance;
    // The close saved the tab itself; nothing was asked.
    let request = save_request(view.file_view_mut(id).unwrap());
    assert!(view.file_runtime_transition_veto(new));
    assert_ne!(
        view.directory_file_close.flow.as_ref().unwrap().instance,
        old_instance
    );
    let mut slots = Slots::default();
    let stale = Occurrence::instance(
        slots.window(),
        slots.view(),
        "directory-file-close",
        old_instance,
        ControlPart::new("answer-0"),
    );
    assert!(!view.file_close_accessibility_action(stale, accesskit::Action::Click));
    assert!(view.file_view_mut(id).unwrap().is_saving());
    view.file_view_mut(id)
        .unwrap()
        .apply_saved(request, "saved".into(), vec![]);
    view.maintain_directory_file_close();
    assert!(
        matches!(View::take_pane_request(&mut view), Some(PaneRequest::ResumeRuntimeTransition(found)) if found == new)
    );
}
