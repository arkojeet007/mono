// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::notepad_view::{FileStatus, NotepadRequest, NotepadView};
fn target(root: DirectoryRootId, path: &str) -> DirectoryTarget {
    DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(std::path::Path::new(path)),
    }
}
fn file(view: &mut MainView, target: DirectoryTarget) -> u64 {
    let mut tab = Tab::notepad(
        NotepadView::new(
            target,
            DirectoryFile {
                bytes: b"original".to_vec(),
                fingerprint: "baseline".into(),
            },
            "note.txt".into(),
        )
        .unwrap(),
    );
    view.join_directory_rename(&mut tab);
    let id = tab.id;
    view.tabs_mut().push(tab);
    id
}
fn request(
    workspace: WorkspaceId,
    source: DirectoryTarget,
    destination: DirectoryTarget,
) -> MutationRequest {
    MutationRequest {
        origin: uuid::Uuid::new_v4(),
        request: 1,
        workspace,
        mutation: Mutation::Rename {
            entry: RenameDirectoryEntry {
                source,
                destination,
                expected_identity: "identity".into(),
            },
            subtree: true,
        },
    }
}
fn renamed(
    source: DirectoryTarget,
    destination: DirectoryTarget,
) -> Result<MutationResult, MutationFailure> {
    Ok(MutationResult::Renamed(DirectoryRenameResult {
        source,
        entry: DirectoryEntryInfo {
            entry: DirectoryEntry {
                relative: destination.relative,
                name: "new".into(),
                kind: DirectoryEntryKind::Directory,
                bytes: 0,
                locally_available: true,
                modified_ms: None,
            },
            identity: "identity".into(),
        },
    }))
}
#[test]
fn rename_receipt_preserves_late_typing_and_dispatches_only_captured_save_snapshot() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "old");
    let destination = target(root, "new");
    let tab = file(&mut view, target(root, "old/note.txt"));
    assert!(view.prepare_entry_rename(7, &source, true, true));
    let pane = view.file_view_mut(tab).unwrap();
    pane.paste_text("saved");
    pane.request_save();
    let captured = pane.raw_text().unwrap().to_owned();
    pane.paste_text("later");
    let current = pane.raw_text().unwrap().to_owned();
    let request = request(
        view.current_workspace().unwrap(),
        source.clone(),
        destination.clone(),
    );
    view.finish_entry_mutation(7, &request, &renamed(source, destination));
    let pane = view.file_view_mut(tab).unwrap();
    assert_eq!(pane.raw_text(), Some(current.as_str()));
    assert_eq!(pane.target(), &target(root, "new/note.txt"));
    let requests = pane.take_requests();
    assert!(requests.iter().any(|r|matches!(r,NotepadRequest::Save{target:to,bytes,..} if *to==target(root,"new/note.txt") && bytes==captured.as_bytes())));
    assert!(pane.is_dirty());
}
#[test]
fn late_pane_is_barred_but_not_retargeted_or_saved_after_success() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "old");
    let destination = target(root, "new");
    assert!(view.prepare_entry_rename(9, &source, true, true));
    let late = file(&mut view, target(root, "old/note.txt"));
    let pane = view.file_view_mut(late).unwrap();
    assert!(pane.is_renaming());
    pane.paste_text("late");
    pane.request_save();
    let request = request(
        view.current_workspace().unwrap(),
        source.clone(),
        destination.clone(),
    );
    view.finish_entry_mutation(9, &request, &renamed(source, destination));
    let pane = view.file_view_mut(late).unwrap();
    assert_eq!(pane.target(), &target(root, "old/note.txt"));
    assert_eq!(pane.status(), FileStatus::Unavailable);
    assert!(pane.is_dirty());
    assert!(!pane.can_restore_target());
    assert!(
        !pane
            .take_requests()
            .iter()
            .any(|r| matches!(r, NotepadRequest::Save { .. }))
    );
    let mut settings = koru_workspace_host::settings::Settings::default();
    view.capture_session(&mut settings);
    assert!(!settings.tabs.iter().any(|(tab, _)| matches!(
        tab,
        koru_workspace_host::settings::TabRef::DirectoryFile { .. }
    )));
}
#[test]
fn unchanged_refusal_releases_barrier_while_stale_reply_cannot_release_new_operation() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "old");
    let destination = target(root, "new");
    let tab = file(&mut view, target(root, "old/note.txt"));
    assert!(view.prepare_entry_rename(11, &source, true, true));
    let request = request(view.current_workspace().unwrap(), source, destination);
    let failure = Err(MutationFailure {
        message: "collision".into(),
        unconfirmed: false,
    });
    view.finish_entry_mutation(10, &request, &failure);
    assert!(view.file_view_mut(tab).unwrap().is_renaming());
    view.finish_entry_mutation(11, &request, &failure);
    assert!(!view.file_view_mut(tab).unwrap().is_renaming());
    assert_eq!(view.file_view_mut(tab).unwrap().status(), FileStatus::Ready);
}
#[test]
fn unsafe_names_cannot_become_create_or_rename_paths() {
    let parent = target(DirectoryRootId::new(), "folder");
    for name in ["", ".", "..", "../outside", "a/b", "a\\b", "nul\0name"] {
        assert!(destination(&parent, name, false).is_none());
        assert!(destination(&parent, name, true).is_none());
    }
    assert_eq!(
        destination(&parent, "新しい.txt", false).unwrap().relative,
        DirectoryPath::from_path(&std::path::Path::new("folder").join("新しい.txt"))
    );
}
#[test]
fn cancelled_name_prompt_does_not_consume_a_later_prompt_or_open_a_created_file() {
    let (mut view, _) = super::super::harness::container();
    view.directory_mutations.supported = Some(true);
    let root = DirectoryRootId::new();
    view.start_directory_entry_prompt(target(root, ""), EntryAction::NewFile);
    view.submit_directory_entry_name("first.txt".into());
    let Some(PaneRequest::MutateDirectoryEntry(request)) = view.pane_requests.pop_back() else {
        panic!("typed mutation");
    };
    view.cancel_directory_entry_prompt();
    view.new_document = None;
    view.start_directory_entry_prompt(target(root, ""), EntryAction::NewFile);
    let successor = view.directory_mutations.draft.as_ref().unwrap().request;
    view.finish_entry_mutation(
        1,
        &request,
        &Err(MutationFailure {
            message: "old failure".into(),
            unconfirmed: false,
        }),
    );
    assert_eq!(
        view.directory_mutations.draft.as_ref().unwrap().request,
        successor
    );
    assert!(view.new_document.is_some());
}

#[test]
fn directory_name_field_has_real_value_focus_and_retires_on_cancel() {
    use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
    let (mut view, mut workspace) = super::super::harness::container();
    view.directory_mutations.supported = Some(true);
    view.seat_accessibility(WindowSlot::from_raw(1));
    view.start_directory_entry_prompt(target(DirectoryRootId::new(), ""), EntryAction::NewFile);
    let cx = super::super::accessibility::Shell {
        window: WindowSlot::from_raw(1),
        view: ViewSlot::from_raw(1),
        viewport: view.viewport,
        lang: koru_i18n::Lang::En,
    };
    let node = view.directory_name_semantics(&cx).unwrap();
    assert_eq!(node.children[0].role, accesskit::Role::TextInput);
    let field = node.children[0].occurrence;
    assert!(view.accessibility_action(&mut workspace.ws, field, accesskit::Action::Focus, None));
    assert!(view.new_document_key(
        &mut workspace.ws,
        &Key::Character("n".into()),
        Some("new.txt"),
        ModifiersState::empty()
    ));
    let named = view.directory_name_semantics(&cx).unwrap();
    assert_eq!(named.children[0].value.as_deref(), Some("new.txt"));
    view.new_document_key(
        &mut workspace.ws,
        &Key::Named(winit::keyboard::NamedKey::Escape),
        None,
        ModifiersState::empty(),
    );
    view.start_directory_entry_prompt(target(DirectoryRootId::new(), ""), EntryAction::NewFile);
    assert!(!view.accessibility_action(&mut workspace.ws, field, accesskit::Action::Focus, None));
}

#[test]
fn unchanged_lossy_display_name_never_reencodes_the_native_source() {
    let (mut view, mut workspace) = super::super::harness::container();
    let display = " \u{fffd} ";
    let root = DirectoryRootId::new();
    view.directory_mutations.origin = Some(uuid::Uuid::new_v4());
    view.directory_mutations.draft = Some(Draft {
        workspace: view.current_workspace().unwrap(),
        request: 1,
        target: DirectoryTarget {
            root,
            relative: DirectoryPath::WindowsWide(vec![0xd800]),
        },
        action: EntryAction::Rename,
        identity: Some("identity".into()),
        subtree: false,
        original_name: display.into(),
        submitted_name: None,
        failed: false,
        then_rename: false,
    });
    view.show_directory_name_prompt(display);
    view.new_document_key(
        &mut workspace.ws,
        &Key::Named(winit::keyboard::NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    assert!(view.new_document.is_none());
    assert!(view.pane_requests.is_empty());
}

#[test]
fn delayed_inspect_does_not_replace_a_newer_modal() {
    let (mut view, _) = super::super::harness::container();
    let workspace = view.current_workspace().unwrap();
    let source = target(DirectoryRootId::new(), "note.txt");
    let (send, receive) = mpsc::channel();
    view.directory_mutations.next = 2;
    view.directory_mutations.inspect = Some(Inspect {
        workspace,
        request: 2,
        target: source.clone(),
        action: EntryAction::Rename,
        receive,
        retry_name: None,
    });
    view.error = Some(super::super::error_dialog::ErrorDialog::new(
        koru_workspace_host::ErrorReport::new("Newer dialog", "Keep this open"),
    ));
    send.send(Ok(DirectoryEntryInfo {
        entry: DirectoryEntry {
            relative: source.relative,
            name: "note.txt".into(),
            kind: DirectoryEntryKind::File,
            bytes: 0,
            locally_available: true,
            modified_ms: None,
        },
        identity: "identity".into(),
    }))
    .unwrap();
    assert!(view.maintain_directory_mutations());
    assert!(view.error.is_some());
    assert!(view.new_document.is_none());
    assert!(view.directory_mutations.draft.is_none());
}

#[test]
fn submitting_rename_dismisses_prompt_and_receipt_keeps_intervening_edits() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "old.txt");
    let destination = target(root, "new.txt");
    let tab = file(&mut view, source.clone());
    view.directory_mutations.origin = Some(uuid::Uuid::new_v4());
    view.directory_mutations.draft = Some(Draft {
        workspace: view.current_workspace().unwrap(),
        request: 3,
        target: source.clone(),
        action: EntryAction::Rename,
        identity: Some("identity".into()),
        subtree: false,
        original_name: "old.txt".into(),
        submitted_name: None,
        failed: false,
        then_rename: false,
    });
    view.show_directory_name_prompt("old.txt");
    view.submit_directory_entry_name("new.txt".into());
    assert!(view.new_document.is_none());
    let Some(PaneRequest::MutateDirectoryEntry(request)) = view.pane_requests.pop_back() else {
        panic!("typed rename");
    };
    assert!(view.prepare_entry_rename(8, &source, false, true));
    let pane = view.file_view_mut(tab).unwrap();
    assert!(pane.paste_text("while waiting"));
    let edited = pane.raw_text().unwrap().to_owned();
    view.finish_entry_mutation(8, &request, &renamed(source, destination.clone()));
    let pane = view.file_view_mut(tab).unwrap();
    assert_eq!(pane.target(), &destination);
    assert_eq!(pane.raw_text(), Some(edited.as_str()));
    assert!(pane.is_dirty());
    assert!(view.new_document.is_none());
}

#[test]
fn failed_mutation_retains_name_for_explicit_retry_without_replacing_newer_modal() {
    let (mut view, _) = super::super::harness::container();
    view.directory_mutations.supported = Some(true);
    view.directory_mutations.probed = true;
    let parent = target(DirectoryRootId::new(), "");
    view.start_directory_entry_prompt(parent.clone(), EntryAction::NewFile);
    view.submit_directory_entry_name("kept.txt".into());
    assert!(view.new_document.is_none());
    let Some(PaneRequest::MutateDirectoryEntry(request)) = view.pane_requests.pop_back() else {
        panic!("typed create");
    };
    view.new_document = Some(new_document::NewDocument::new(&mut view.engine));
    view.finish_entry_mutation(
        1,
        &request,
        &Err(MutationFailure {
            message: "collision".into(),
            unconfirmed: false,
        }),
    );
    view.maintain_directory_mutations();
    assert_eq!(
        view.new_document.as_ref().unwrap().purpose(),
        new_document::Purpose::Document
    );
    assert!(view.error.is_none());
    assert!(view.pane_requests.is_empty());
    view.new_document = None;
    view.maintain_directory_mutations();
    assert!(view.error.is_some());
    assert!(view.new_document.is_none());
    view.error = None;
    view.start_directory_entry_prompt(parent, EntryAction::NewFile);
    let (_, name, _, _) = view
        .new_document
        .as_ref()
        .unwrap()
        .directory_name_access(view.viewport)
        .unwrap();
    assert_eq!(name, "kept.txt");
    assert!(view.pane_requests.is_empty());
}

/// A new folder takes the first name nothing beside it has — the file
/// system's own comparison, without case.
#[test]
fn a_new_folder_takes_the_first_free_name() {
    assert_eq!(free_name("New folder", &[]), "New folder");
    let taken = ["new folder".to_owned(), "New folder (2)".to_owned()];
    assert_eq!(free_name("New folder", &taken), "New folder (3)");
}

/// **New folder makes the folder at once** and its name is then typed in its
/// row of the tree, as a Koru folder's is (the user's 2026-12-03 note) — no
/// name prompt in between.
#[test]
fn new_folder_is_made_at_once_then_named_in_its_row() {
    let (mut view, _) = super::super::harness::container();
    view.directory_mutations.supported = Some(true);
    let root = DirectoryRootId::new();
    view.start_directory_entry_prompt(target(root, ""), EntryAction::NewFolder);
    assert!(view.new_document.is_none(), "no prompt");
    let Some(PaneRequest::MutateDirectoryEntry(request)) = view.pane_requests.pop_back() else {
        panic!("made at once");
    };
    let made = target(root, "New folder");
    assert!(matches!(&request.mutation, Mutation::Create(entry) if entry.target == made));
    view.finish_entry_mutation(
        1,
        &request,
        &Ok(MutationResult::Created(DirectoryEntryInfo {
            entry: DirectoryEntry {
                relative: made.relative.clone(),
                name: "New folder".into(),
                kind: DirectoryEntryKind::Directory,
                bytes: 0,
                locally_available: true,
                modified_ms: None,
            },
            identity: "identity".into(),
        })),
    );
    assert_eq!(
        view.directory_mutations.rename_when_shown,
        Some(made.clone())
    );
    // The entry is inspected (a worker), and the folder listed; once both are
    // here its row is a rename field.
    view.directory_mutations.draft = Some(Draft {
        workspace: view.current_workspace().unwrap(),
        request: view.directory_mutations.next,
        target: made.clone(),
        action: EntryAction::Rename,
        identity: Some("identity".into()),
        subtree: true,
        original_name: "New folder".into(),
        submitted_name: None,
        failed: false,
        then_rename: false,
    });
    view.directory_rows_shown();
    assert!(
        view.workspace_rename.is_none(),
        "not until its row is there"
    );
    view.explore
        .set_directory_rows(vec![crate::panes::directory_tree::Row {
            target: made.clone(),
            name: "New folder".into(),
            depth: 1,
            kind: DirectoryEntryKind::Directory,
            expanded: false,
            available: true,
        }]);
    view.directory_rows_shown();
    assert!(matches!(
        view.workspace_rename.as_ref().map(|field| field.target),
        Some(super::super::RenameTarget::External(node)) if node == external_node(&made)
    ));
    assert!(view.directory_mutations.rename_when_shown.is_none());
}

/// The menu's *Move to Recycle Bin* was chosen over `source` and its
/// inspection has come back: the entry is there, and is a `kind`.
fn inspected_for_recycling(
    view: &mut MainView,
    source: &DirectoryTarget,
    kind: DirectoryEntryKind,
) {
    let workspace = view.current_workspace().unwrap();
    let (send, receive) = mpsc::channel();
    view.directory_mutations.next += 1;
    view.directory_mutations.inspect = Some(Inspect {
        workspace,
        request: view.directory_mutations.next,
        target: source.clone(),
        action: EntryAction::Recycle,
        receive,
        retry_name: None,
    });
    send.send(Ok(DirectoryEntryInfo {
        entry: DirectoryEntry {
            relative: source.relative.clone(),
            name: "docs".into(),
            kind,
            bytes: 0,
            locally_available: true,
            modified_ms: None,
        },
        identity: "identity".into(),
    }))
    .unwrap();
    assert!(view.maintain_directory_mutations());
}
fn recycle_sent(view: &mut MainView) -> Option<MutationRequest> {
    match view.pane_requests.pop_back() {
        Some(PaneRequest::MutateDirectoryEntry(request)) => Some(request),
        Some(other) => {
            view.pane_requests.push_back(other);
            None
        }
        None => None,
    }
}
fn recycled(
    target: &DirectoryTarget,
    kind: DirectoryEntryKind,
) -> Result<MutationResult, MutationFailure> {
    Ok(MutationResult::Recycled(DirectoryRecycleResult {
        target: target.clone(),
        kind,
    }))
}

/// **A file goes to the Recycle Bin at once** (the user, 2026-12-20: "I
/// should be able to delete files too"): no question, since it can be
/// restored; the object asked for is the one that was inspected; and the tab
/// showing it closes, while another file's stays.
#[test]
fn a_file_goes_to_the_recycle_bin_at_once_and_its_tab_closes() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "note.txt");
    let shown = file(&mut view, source.clone());
    let other = file(&mut view, target(root, "other.txt"));
    inspected_for_recycling(&mut view, &source, DirectoryEntryKind::File);
    assert!(!view.directory_modal_open(), "a file does not ask");
    let request = recycle_sent(&mut view).expect("sent at once");
    assert!(matches!(
        &request.mutation,
        Mutation::Recycle { entry, subtree: false }
            if entry.target == source && entry.expected_identity == "identity"
    ));
    view.finish_entry_mutation(1, &request, &recycled(&source, DirectoryEntryKind::File));
    assert!(view.file_view_mut(shown).is_none(), "its tab closes");
    assert!(view.file_view_mut(other).is_some(), "another file's stays");
    assert!(view.directory_mutations.draft.is_none());
    assert!(view.directory_mutations.pending_error.is_none());
}

/// **A folder asks first**, and says what goes with it. Enter is Cancel, so
/// a stray key deletes nothing; the other answer sends it, and the files
/// inside it close with it.
#[test]
fn a_folder_asks_before_it_goes_to_the_recycle_bin() {
    use winit::keyboard::NamedKey;
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let docs = target(root, "docs");
    let inside = file(&mut view, target(root, "docs/note.txt"));
    let beside = file(&mut view, target(root, "docs.txt"));

    inspected_for_recycling(&mut view, &docs, DirectoryEntryKind::Directory);
    assert!(view.directory_modal_open(), "the folder's question");
    assert!(
        recycle_sent(&mut view).is_none(),
        "nothing before an answer"
    );
    view.file_close_key(&Key::Named(NamedKey::Enter));
    assert!(!view.directory_modal_open());
    assert!(recycle_sent(&mut view).is_none(), "Cancel is the default");
    assert!(view.directory_mutations.draft.is_none());

    inspected_for_recycling(&mut view, &docs, DirectoryEntryKind::Directory);
    view.file_close_key(&Key::Named(NamedKey::ArrowUp));
    view.file_close_key(&Key::Named(NamedKey::Enter));
    assert!(!view.directory_modal_open());
    let request = recycle_sent(&mut view).expect("sent on yes");
    assert!(matches!(
        &request.mutation,
        Mutation::Recycle { entry, subtree: true } if entry.target == docs
    ));
    view.finish_entry_mutation(1, &request, &recycled(&docs, DirectoryEntryKind::Directory));
    assert!(view.file_view_mut(inside).is_none(), "a file inside closes");
    assert!(
        view.file_view_mut(beside).is_some(),
        "a name that only starts the same is another entry"
    );
}

/// **Edits a file never got are not thrown away with it**: the tab stays, as
/// it does when its file is removed outside Koru, and what it holds can
/// still be saved as a copy.
#[test]
fn a_tab_with_unsaved_edits_outlives_its_recycled_file() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "note.txt");
    let tab = file(&mut view, source.clone());
    view.file_view_mut(tab).unwrap().paste_text("not saved yet");
    inspected_for_recycling(&mut view, &source, DirectoryEntryKind::File);
    let request = recycle_sent(&mut view).expect("sent");
    view.finish_entry_mutation(1, &request, &recycled(&source, DirectoryEntryKind::File));
    let pane = view.file_view_mut(tab).expect("the tab is kept");
    assert!(pane.is_dirty());
    assert!(pane.raw_text().unwrap().contains("not saved yet"));
}

/// **A refusal says why and changes nothing**: an item that cannot be
/// recycled is not deleted, so its tab and its row stay.
#[test]
fn a_refused_recycle_says_why_and_closes_nothing() {
    let (mut view, _) = super::super::harness::container();
    let root = DirectoryRootId::new();
    let source = target(root, "note.txt");
    let tab = file(&mut view, source.clone());
    inspected_for_recycling(&mut view, &source, DirectoryEntryKind::File);
    let request = recycle_sent(&mut view).expect("sent");
    view.finish_entry_mutation(
        1,
        &request,
        &Err(MutationFailure {
            message: "recycle_unavailable: It was not deleted.".into(),
            unconfirmed: false,
        }),
    );
    assert!(view.file_view_mut(tab).is_some());
    assert_eq!(
        view.directory_mutations.pending_error.as_deref(),
        Some("recycle_unavailable: It was not deleted.")
    );
    assert!(!view.directory_ui.refresh_requested.get());
}
