// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::harness::container;
use crate::notepad_view::{FileStatus, ReadIntent};
use koru_workspace_host::settings::TabRef;

fn target() -> DirectoryTarget {
    DirectoryTarget {
        root: DirectoryRootId::new(),
        relative: DirectoryPath::from_path(std::path::Path::new("notes.txt")),
    }
}
fn loaded(target: DirectoryTarget, text: &str) -> Tab {
    Tab::notepad(
        NotepadView::new(
            target,
            DirectoryFile {
                bytes: text.as_bytes().to_vec(),
                fingerprint: "initial".into(),
            },
            "notes.txt".into(),
        )
        .unwrap(),
    )
}
fn snapshot(target: &DirectoryTarget, status: DirectoryRootStatus) -> DirectoryRootsSnapshot {
    use koru_store_core::directory_roots::{DirectoryRoot, DirectoryRootIdentity};
    DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![DirectoryRootState {
            status,
            root: DirectoryRoot {
                id: target.root,
                workspace: koru_store_core::ids::WorkspaceId::new(),
                path: DirectoryPath::from_path(std::path::Path::new("C:/fixture")),
                identity: DirectoryRootIdentity {
                    object_key: "fixture".into(),
                    ancestor_keys: vec![],
                },
                position: 0,
                blocked_by: None,
                mcp_access: Default::default(),
            },
        }],
    }
}

#[test]
fn restored_unknown_root_waits_for_authoritative_catalog_before_dropping() {
    let (mut view, _) = container();
    let target = target();
    let tab = view.restored_directory_file(target.root, target.relative.clone());
    let id = tab.id;
    view.tabs_mut().push(tab);
    view.maintain_directory_files();
    assert!(
        view.file_view_mut(id).is_some(),
        "missing catalog is not absence"
    );
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 0,
        roots: vec![],
    });
    view.maintain_directory_files();
    assert!(view.file_view_mut(id).is_none());
}

#[test]
fn known_unavailable_root_keeps_typed_placeholder_and_session_token() {
    let (mut view, _) = container();
    let target = target();
    let tab = view.restored_directory_file(target.root, target.relative.clone());
    let id = tab.id;
    view.tabs_mut().push(tab);
    view.directory_ui.snapshot = Some(snapshot(&target, DirectoryRootStatus::Unavailable));
    view.maintain_directory_files();
    assert_eq!(
        view.file_view_mut(id).unwrap().status(),
        FileStatus::Unavailable
    );
    let mut saved = koru_workspace_host::settings::Settings::default();
    view.capture_session(&mut saved);
    assert!(saved.tabs.iter().any(|(tab, _)| matches!(tab, TabRef::DirectoryFile { root, relative_path } if *root == target.root && relative_path == &target.relative)));
}

#[test]
fn late_read_reply_cannot_repopulate_a_closed_tab_or_replace_successor() {
    let (mut view, _) = container();
    let tab = loaded(target(), "old");
    let retired = tab.id;
    view.tabs_mut().push(tab);
    let mut replacement = loaded(target(), "keep");
    let replacement_id = replacement.id;
    replacement.notepad_view_mut().unwrap().request_check();
    view.tabs_mut().close_all_unpinned();
    view.tabs_mut().push(replacement);
    let (sender, receiver) = mpsc::channel();
    let ticket = ReadTicket {
        request_id: 1,
        baseline: None,
        intent: ReadIntent::Check,
    };
    assert!(
        sender
            .send(Reply::Read(
                ticket,
                Ok(DirectoryFile {
                    bytes: b"stale".to_vec(),
                    fingerprint: "late".into(),
                }),
            ))
            .is_ok()
    );
    view.directory_files.jobs.push(Job {
        tab: retired,
        operation: Operation::Read(ticket),
        receiver,
    });
    view.maintain_directory_files();
    assert_eq!(
        view.file_view_mut(replacement_id).unwrap().raw_text(),
        Some("keep")
    );
}

#[test]
fn disconnected_read_worker_finishes_as_unavailable_not_an_endless_spinner() {
    let (mut view, _) = container();
    let mut tab = Tab::notepad(NotepadView::loading(target(), "notes.txt".into()));
    let id = tab.id;
    let request = tab
        .notepad_view_mut()
        .unwrap()
        .take_requests()
        .pop()
        .unwrap();
    let NotepadRequest::Read { ticket, .. } = request else {
        unreachable!()
    };
    view.tabs_mut().push(tab);
    let (sender, receiver) = mpsc::channel();
    drop(sender);
    view.directory_files.jobs.push(Job {
        tab: id,
        operation: Operation::Read(ticket),
        receiver,
    });
    view.maintain_directory_files();
    assert_eq!(
        view.file_view_mut(id).unwrap().status(),
        FileStatus::Unavailable
    );
    assert!(view.directory_files.jobs.is_empty());
}

/// A file on disk opened lately is remembered apart from the native recents
/// (it is shown in the Launcher's Recent, fed by the window), and clearing
/// Recent forgets it too.
#[test]
fn directory_recents_do_not_enter_native_recent_ids_and_clear_with_recent() {
    let (mut view, _) = container();
    let native_before = view.recents.clone();
    let target = target();
    view.open_directory_file(target.clone());
    assert_eq!(view.recents, native_before);
    assert_eq!(view.directory_files.recents.as_slice().len(), 1);
    assert!(
        view.recent_directory_files().is_empty(),
        "a file whose folder the registry does not list is not offered"
    );
    assert!(view.clear_recents());
    assert!(view.directory_files.recents.as_slice().is_empty());
}

#[test]
fn focus_signals_coalesce_without_rechecking_during_typing() {
    let (mut view, _) = container();
    let mut tab = loaded(target(), "text");
    let id = tab.id;
    tab.notepad_view_mut().unwrap().request_check();
    let initial = tab.notepad_view_mut().unwrap().take_requests();
    assert_eq!(initial.len(), 1);
    view.tabs_mut().push(tab);
    for _ in 0..5 {
        View::set_window_focused(&mut view, true);
    }
    view.maintain_directory_files();
    assert!(
        view.file_view_mut(id).unwrap().take_requests().is_empty(),
        "the outstanding ticket coalesces return checks"
    );
    assert!(!view.directory_files.reactivated.get());
}

#[test]
fn native_ime_commits_only_to_its_original_file_owner() {
    use winit::event::Ime;
    let (mut view, mut workspace) = container();
    let original = loaded(target(), "original");
    let original_id = original.id;
    view.tabs_mut().push(original);
    View::set_window_focused(&mut view, true);
    let original_target = View::ime_target(&view).unwrap().id;
    assert_eq!(original_target.owner, original_id);
    assert!(View::ime(
        &mut view,
        &mut workspace.ws,
        original_target,
        &Ime::Preedit("漢".into(), Some((3, 3))),
    ));
    assert_eq!(
        view.file_view_mut(original_id).unwrap().raw_text(),
        Some("original")
    );
    assert!(!view.file_view_mut(original_id).unwrap().is_dirty());
    let next = loaded(target(), "keep");
    let next_id = next.id;
    view.tabs_mut().push(next);
    assert!(
        !View::ime(
            &mut view,
            &mut workspace.ws,
            original_target,
            &Ime::Commit("漢".into()),
        ),
        "old composition cannot follow tab focus"
    );
    assert_eq!(
        view.file_view_mut(next_id).unwrap().raw_text(),
        Some("keep")
    );
    View::ime(
        &mut view,
        &mut workspace.ws,
        original_target,
        &Ime::Disabled,
    );
    assert!(!view.file_view_mut(original_id).unwrap().is_composing());
    let next_target = View::ime_target(&view).unwrap().id;
    assert_eq!(next_target.owner, next_id);
    assert!(View::ime(
        &mut view,
        &mut workspace.ws,
        next_target,
        &Ime::Commit("字".into()),
    ));
    assert!(
        view.file_view_mut(next_id)
            .unwrap()
            .raw_text()
            .unwrap()
            .contains('字')
    );
}

#[test]
fn native_ime_is_disabled_by_the_close_confirmation() {
    let (mut view, _workspace) = container();
    let tab = loaded(target(), "text");
    let id = tab.id;
    view.tabs_mut().push(tab);
    View::set_window_focused(&mut view, true);
    assert_eq!(View::ime_target(&view).unwrap().id.owner, id);
    view.confirm_directory_reload(id);
    assert_eq!(View::ime_target(&view), None);
}

/// **A file's actions are its `…` menu's**, at the top right where a page
/// keeps its own: Save, Reload, Save a copy and Open in app, Save only while
/// there is something to save, and a row chosen acts on that file.
/// **The tree marks the file in front** (the user, 2026-12-03), as it marks
/// an open page: a folder's file tab is its row's highlight.
#[test]
fn the_file_in_front_is_its_rows_highlight() {
    let (mut view, workspace) = container();
    let file = target();
    view.tabs_mut().push(loaded(file.clone(), "text"));
    view.refresh_explore(&workspace.ws, true);
    assert_eq!(
        view.explore.selected(),
        Some(crate::panes::explore::ExploreView::external_node(&file))
    );
}

#[test]
fn a_files_actions_are_its_menu_at_the_top_right() {
    use crate::mainview::context_menu::{MenuAction, MenuSubject};
    use crate::notepad_view::Action;
    let (mut view, mut workspace) = container();
    let tab = loaded(target(), "text");
    let id = tab.id;
    view.tabs_mut().push(tab);
    view.size_visible_groups();
    let button = view
        .document_ai_button()
        .expect("a file has its `…`")
        .rect();
    // At the top right of the column the file's text is read in, which is
    // the page's column whichever way the file is shown (the user,
    // 2026-12-20: plain text follows the page width) and not the pane's edge.
    let pane = view.focused_view_rect();
    let (left, width) = crate::result_document::ResultDocument::text_column(pane.w);
    assert!(
        (button.x + button.w - (pane.x + left + width)).abs() < 0.5 && button.y < pane.y + 48.0,
        "top right of the text column: {button:?} in {pane:?}"
    );
    assert!(view.open_document_menu(button));
    let menu = view.menu.as_ref().unwrap();
    assert_eq!(menu.subject, MenuSubject::File { tab: id });
    let rows: Vec<_> = menu
        .items()
        .iter()
        .filter(|a| !matches!(a, MenuAction::Divider))
        .copied()
        .collect();
    assert_eq!(rows, Action::ALL.map(MenuAction::File), "no Save row");
    let labels: Vec<_> = rows.iter().map(|row| row.label()).collect();
    assert_eq!(labels[..3], ["Save a copy", "Rename", "Reload from disk"]);
    assert_eq!(labels[4..], ["Open in default app", "Copy path"]);
    view.menu = None;

    // **Edits save themselves**: a second after the last keystroke the
    // write goes out, with nothing pressed.
    View::paste_text(&mut view, &mut workspace.ws, "more");
    let file = view.file_view_mut(id).unwrap();
    assert!(!file.is_saving(), "not on every keystroke");
    let later = std::time::Instant::now() + std::time::Duration::from_secs(2);
    file.tick(later);
    assert!(file.is_saving(), "the autosave went out");
}

/// **A click on a text file opens it in the tab in front** (the user's note
/// of 2026-12-03): going through a folder's files leaves one tab, not one
/// each — unless the tab in front holds unsaved text, which is kept.
#[test]
fn a_clicked_text_file_replaces_the_tab_in_front_unless_it_has_unsaved_text() {
    use crate::panes::directory_tree::Action;
    let (mut view, mut workspace) = crate::mainview::harness::on_document();
    let root = DirectoryRootId::new();
    let at = |name: &str| DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(std::path::Path::new(name)),
    };
    let count = view.tabs().len();
    let front = view.tabs().active_tab().id;
    assert!(view.directory_action(Action::OpenHere(at("one.md"))));
    assert_eq!(
        view.tabs().len(),
        count,
        "the page in front became the file"
    );
    assert_eq!(view.tabs().active_tab().id, front);
    assert!(view.directory_action(Action::OpenHere(at("two.txt"))));
    assert_eq!(view.tabs().len(), count, "and the next file replaced it");
    let file = view.file_view_mut(front).unwrap();
    assert_eq!(file.target(), &at("two.txt"));

    // Loaded and edited: the edit is kept, the next file opens beside it.
    let id = view.tabs().active_tab().id;
    view.tabs_mut().active_mut().view = loaded(at("two.txt"), "text").view;
    View::paste_text(&mut view, &mut workspace.ws, "unsaved");
    assert!(view.file_view_mut(id).unwrap().is_dirty());
    assert!(view.directory_action(Action::OpenHere(at("three.md"))));
    assert_eq!(view.tabs().len(), count + 1);
    assert!(view.file_view_mut(id).unwrap().is_dirty());
}

/// **A Markdown file opens as a page, built off the window thread**, and
/// its `…` offers the text; *Open as plain text* shows it.
#[test]
fn a_markdown_file_is_a_page_and_its_menu_offers_the_text() {
    use crate::mainview::context_menu::{MenuAction, MenuSubject};
    use crate::notepad_view::Action;
    let (mut view, _workspace) = container();
    let tab = Tab::notepad(
        NotepadView::new(
            target(),
            DirectoryFile {
                bytes: b"* one\n* two\n".to_vec(),
                fingerprint: "initial".into(),
            },
            "notes.md".into(),
        )
        .unwrap(),
    );
    let id = tab.id;
    view.tabs_mut().push(tab);
    view.size_visible_groups();
    // The page request goes to a worker, and its answer is taken next.
    view.maintain_directory_files();
    view.maintain_directory_files();
    assert!(view.file_view_mut(id).unwrap().is_formatted());

    let button = view
        .document_ai_button()
        .expect("a file has its `…`")
        .rect();
    assert!(view.open_document_menu(button));
    let rows: Vec<_> = view
        .menu
        .as_ref()
        .unwrap()
        .items()
        .iter()
        .filter(|a| !matches!(a, MenuAction::Divider))
        .copied()
        .collect();
    assert!(
        rows.contains(&MenuAction::File(Action::ShowPlain)),
        "{rows:?}"
    );
    assert!(!rows.contains(&MenuAction::File(Action::ShowFormatted)));
    view.menu = None;
    assert!(view.run_menu_action_for_test(
        MenuSubject::File { tab: id },
        MenuAction::File(Action::ShowPlain)
    ));
    let file = view.file_view_mut(id).unwrap();
    assert!(!file.is_formatted());
    assert_eq!(file.raw_text(), Some("* one\n* two\n"));
}

#[test]
fn plain_paste_fallback_edits_file_and_large_paste_is_rejected_without_native_mutation() {
    let (mut view, mut workspace) = container();
    let tab = loaded(target(), "text");
    let id = tab.id;
    view.tabs_mut().push(tab);
    View::paste_text(&mut view, &mut workspace.ws, "inserted");
    let before = view
        .file_view_mut(id)
        .unwrap()
        .raw_text()
        .unwrap()
        .to_owned();
    assert!(before.contains("inserted"));
    let over = koru_workspace_host::directory_roots::text::MAX_EDIT_BYTES + 1;
    View::paste_text(&mut view, &mut workspace.ws, &"x".repeat(over));
    assert_eq!(
        view.file_view_mut(id).unwrap().raw_text(),
        Some(before.as_str())
    );
    assert_eq!(view.tabs().active_tab().document, None);
    assert!(!view.tabs().active_tab().view.pops_out());
    assert!(!view.rename_here(&mut workspace.ws));
}

#[test]
fn clear_recents_reports_change_when_only_local_files_are_present() {
    let (mut view, _) = container();
    view.open_directory_file(target());
    view.recents.clear();
    assert!(view.clear_recents());
    assert!(view.directory_files.recents.as_slice().is_empty());
    assert!(!view.clear_recents());
}

/// **Open with Koru on a text file no attached folder holds** (the user's
/// note of 2026-12-03): a read-only preview read from disk off the window
/// thread, never saved with the session, whose actions are the window's
/// own imports.
#[test]
fn a_file_from_outside_opens_as_a_preview_whose_actions_import_it() {
    use crate::notepad_view::Action;
    let dir = std::env::temp_dir().join(format!("koru-preview-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.md");
    std::fs::write(&path, "# Notes\n\nFrom outside.\n").unwrap();

    let (mut view, _workspace) = crate::mainview::harness::on_document();
    let count = view.tabs().len();
    assert!(view.open_file_preview(path.clone()));
    assert!(
        view.open_file_preview(path.clone()),
        "the same file: the same tab"
    );
    assert_eq!(view.tabs().len(), count + 1);
    let id = view.tabs().active_tab().id;
    view.maintain_directory_files();
    view.maintain_directory_files();
    let file = view.file_view_mut(id).unwrap();
    assert!(file.is_preview());
    assert_eq!(file.raw_text(), Some("# Notes\n\nFrom outside.\n"));
    assert_eq!(
        file.preview_actions()[0],
        Action::Convert,
        "Markdown has an importer"
    );
    assert!(
        !view.file_view_mut(id).unwrap().can_restore_target(),
        "a preview is not restored with the session"
    );

    view.pane_requests.clear();
    view.file_view_mut(id).unwrap().action(Action::Convert);
    view.file_view_mut(id).unwrap().action(Action::ImportFile);
    view.maintain_directory_files();
    let asked: Vec<_> = view.pane_requests.drain(..).collect();
    assert!(asked.iter().any(|request| matches!(
        request,
        PaneRequest::ImportContent { format: "markdown", source: koru_workspace_host::ImportSourceSelection::Files(paths) } if paths == &[path.clone()]
    )), "{asked:?}");
    assert!(asked.iter().any(|request| matches!(
        request,
        PaneRequest::ImportFiles(koru_workspace_host::ImportSourceSelection::Files(paths)) if paths == &[path.clone()]
    )), "{asked:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
