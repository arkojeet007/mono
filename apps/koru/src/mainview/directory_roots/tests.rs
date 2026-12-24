// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_store_core::directory_roots::{DirectoryRoot, DirectoryRootIdentity};

fn state() -> DirectoryRootState {
    DirectoryRootState {
        root: DirectoryRoot {
            id: DirectoryRootId::from_uuid(uuid::Uuid::nil()),
            workspace: koru_store_core::ids::WorkspaceId::from_uuid(uuid::Uuid::nil()),
            path: DirectoryPath::from_path(Path::new("folder")),
            identity: DirectoryRootIdentity {
                object_key: "folder".into(),
                ancestor_keys: vec![],
            },
            position: 0,
            blocked_by: None,
            mcp_access: Default::default(),
        },
        status: DirectoryRootStatus::Active,
    }
}

#[test]
fn root_menu_is_keyboard_accessible_and_emits_only_typed_removal() {
    let (mut view, _) = crate::mainview::harness::container();
    let mut root = state();
    root.root.workspace = store_id(view.current_workspace().unwrap());
    root.status = DirectoryRootStatus::Unavailable;
    let item = target(root.root.id, Path::new(""));
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 7,
        roots: vec![root.clone()],
    });
    view.refresh_directory_tree();
    if !view.sidebar.is_open() {
        view.toggle_sidebar();
    }
    assert!(view.explore.reveal_directory(view.explore_area(), &item));
    assert!(view.directory_context_key(&Key::Named(NamedKey::F10), None, koru_keys::SHIFT));
    use crate::mainview::context_menu::{MenuAction, MenuSubject};
    // **The window's own context menu**, the one a Koru folder's row opens,
    // and no modal of the directory's own (the user, 2026-12-20).
    assert!(!view.directory_modal_open());
    let menu = view.menu.as_ref().expect("the entry's menu");
    let MenuSubject::DirectoryEntry {
        target, revision, ..
    } = menu.subject.clone()
    else {
        panic!("an external folder's menu");
    };
    assert_eq!((target, revision), (item.clone(), 7));
    // Drawn as a Koru folder's right-click menu is: words on one left edge,
    // no leading marks.
    assert!(!menu.shows_icons());
    // *Show in Explorer* first, with no line for the path: the path is its
    // tooltip (the user's 2026-12-03 note). Removal is last, below a
    // hairline, under the line that says the files stay.
    let mut expected = Vec::new();
    if koru_workspace_host::reveal::is_supported() {
        expected.push(MenuAction::DirectoryReveal);
    }
    // Between them, what Bots and agents may do in the folder: its own
    // setting, offered whether or not its disk can be reached now.
    expected.extend([
        MenuAction::Divider,
        MenuAction::DirectoryMcpAccess(false),
        MenuAction::Divider,
        MenuAction::DirectoryRemoveHint,
        MenuAction::DirectoryRemove,
    ]);
    if expected.first() == Some(&MenuAction::Divider) {
        expected.remove(0);
    }
    assert_eq!(menu.items(), expected.as_slice());
    assert!(
        menu.items()
            .iter()
            .all(|row| !row.label().contains(std::path::MAIN_SEPARATOR))
    );
    // The keyboard never lands on a note.
    let enabled = view.enabled_items(view.menu.as_ref().unwrap());
    let hint = expected
        .iter()
        .position(|row| *row == MenuAction::DirectoryRemoveHint)
        .unwrap();
    assert!(!enabled[hint]);
    assert!(view.directory_ui.jobs.is_empty());
    let subject = view.menu.take().unwrap().subject.clone();
    assert!(view.run_menu_action_for_test(subject, MenuAction::DirectoryRemove));
    assert!(
        matches!(view.pane_requests.pop_back(), Some(PaneRequest::RemoveDirectoryRoot { root: id, expected_revision: 7, .. }) if id == root.root.id)
    );
}

/// **An attached folder says what Bots and agents may do in it, and its
/// person changes that from its menu** (the user, 2026-12-22: "MCP access ->
/// read | read and write"). The row names the choice in force; its two
/// choices check that one; taking the other asks the host for the change and
/// taking the one in force asks for nothing. The answer changes the setting
/// and nothing else about the folder the window is showing.
#[test]
fn an_attached_folder_offers_its_access_for_bots_and_agents() {
    use crate::mainview::context_menu::{self, MenuAction};
    use koru_api_client::directory_roots::DirectoryMcpAccess;
    use koru_ui::MenuItem as _;
    let (mut view, _) = crate::mainview::harness::container();
    let workspace = view.current_workspace().unwrap();
    let mut root = state();
    root.root.workspace = store_id(workspace);
    let id = root.root.id;
    let item = target(id, Path::new(""));
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 3,
        roots: vec![root.clone()],
    });
    view.refresh_directory_tree();
    let label = |key| koru_i18n::t(crate::format::lang(), key);

    // Every folder starts read only, and its row says so without opening.
    view.open_directory_entry_menu(item.clone(), (1., 1.));
    let menu = view.menu.take().expect("the folder's menu");
    let row = MenuAction::DirectoryMcpAccess(false);
    assert!(menu.items().contains(&row));
    assert_eq!(
        MenuItem::label(&row),
        label(koru_i18n::Key::DirectoryMcpAccess)
    );
    assert_eq!(
        MenuItem::shortcut(&row).as_deref(),
        Some(label(koru_i18n::Key::DirectoryMcpAccessRead))
    );
    assert!(MenuItem::has_submenu(&row));
    let choices = context_menu::submenu(row).unwrap();
    assert_eq!(
        choices,
        [
            MenuAction::DirectoryMcpAccessIs {
                write: false,
                selected: true
            },
            MenuAction::DirectoryMcpAccessIs {
                write: true,
                selected: false
            },
        ]
    );
    assert_eq!(
        choices
            .iter()
            .map(|choice| (choice.label().into_owned(), MenuItem::checked(choice)))
            .collect::<Vec<_>>(),
        [
            (
                label(koru_i18n::Key::DirectoryMcpAccessRead).to_owned(),
                Some(true)
            ),
            (
                label(koru_i18n::Key::DirectoryMcpAccessReadWrite).to_owned(),
                Some(false)
            ),
        ]
    );

    // The choice in force asks for nothing; the other asks the host.
    assert!(view.run_menu_action_for_test(menu.subject.clone(), choices[0]));
    assert!(view.pane_requests.is_empty());
    assert!(view.run_menu_action_for_test(menu.subject.clone(), choices[1]));
    assert_eq!(
        view.pane_requests.pop_back(),
        Some(PaneRequest::SetDirectoryRootAccess {
            workspace,
            root: id,
            access: DirectoryMcpAccess::ReadWrite,
        })
    );

    // The host's answer: the same folder, open to writing. The window keeps
    // what it was showing of it and its next menu says the new choice.
    view.directory_ui.expanded.push(item.clone());
    root.root.mcp_access = DirectoryMcpAccess::ReadWrite;
    view.apply_directory_roots_snapshot(DirectoryRootsSnapshot {
        revision: 4,
        roots: vec![root],
    });
    assert!(view.directory_ui.expanded.contains(&item));
    view.open_directory_entry_menu(item.clone(), (1., 1.));
    let menu = view.menu.take().expect("the folder's menu");
    assert!(menu.items().contains(&MenuAction::DirectoryMcpAccess(true)));
    assert_eq!(
        MenuItem::shortcut(&MenuAction::DirectoryMcpAccess(true)).as_deref(),
        Some(label(koru_i18n::Key::DirectoryMcpAccessReadWrite))
    );
    let MenuSubject::DirectoryEntry { revision, .. } = menu.subject else {
        panic!("an external folder's menu");
    };
    assert_eq!(revision, 4, "a later removal is asked at the new revision");

    // An entry inside the folder has no setting of its own.
    view.directory_mutations.supported = Some(true);
    assert!(
        !context_menu::directory_entry_items(true, false, true, true, Some(true), None)
            .iter()
            .any(|row| matches!(row, MenuAction::DirectoryMcpAccess(_)))
    );
}

#[test]
fn create_actions_require_mutation_capability_and_reuse_the_name_prompt() {
    let (mut view, _) = crate::mainview::harness::container();
    let mut root = state();
    root.root.workspace = store_id(view.current_workspace().unwrap());
    let item = target(root.root.id, Path::new(""));
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![root],
    });
    view.refresh_directory_tree();
    view.directory_mutations.supported = Some(false);
    use crate::mainview::context_menu::MenuAction;
    view.open_directory_entry_menu(item.clone(), (1., 1.));
    let creating = [
        MenuAction::DirectoryNewFile,
        MenuAction::DirectoryNewFolder,
        MenuAction::DirectoryRename,
    ];
    let menu = view.menu.take().expect("the folder's menu");
    assert!(!menu.items().iter().any(|row| creating.contains(row)));
    // Why nothing can be made here is a line of the menu, never a row to take.
    let note = menu
        .items()
        .iter()
        .position(|row| *row == MenuAction::DirectoryMutationUnavailable)
        .expect("the reason is said");
    assert!(!view.enabled_items(&menu)[note]);
    view.directory_mutations.supported = Some(true);
    view.open_directory_entry_menu(item.clone(), (1., 1.));
    let menu = view.menu.take().expect("the folder's menu");
    // An attached folder is not renamed from here; a file or a folder is
    // made in it.
    assert!(menu.items().contains(&MenuAction::DirectoryNewFile));
    assert!(menu.items().contains(&MenuAction::DirectoryNewFolder));
    assert!(!menu.items().contains(&MenuAction::DirectoryRename));
    assert!(view.run_menu_action_for_test(menu.subject.clone(), MenuAction::DirectoryNewFile));
    assert_eq!(
        view.new_document.as_ref().unwrap().purpose(),
        super::super::new_document::Purpose::DirectoryFile
    );
    view.submit_directory_entry_name("note.txt".into());
    let Some(PaneRequest::MutateDirectoryEntry(request)) = view.pane_requests.pop_back() else {
        panic!("typed create");
    };
    let koru_workspace_host::directory_roots::rename::Mutation::Create(create) = request.mutation
    else {
        panic!("create");
    };
    assert_eq!(create.target.root, item.root);
    assert_eq!(
        create.kind,
        koru_api_client::directory_roots::DirectoryCreateKind::File
    );
    assert_eq!(
        create.target.relative,
        DirectoryPath::from_path(Path::new("note.txt"))
    );
}

#[test]
fn same_named_roots_have_distinct_path_qualified_labels() {
    let (mut view, _) = crate::mainview::harness::container();
    let mut first = state();
    first.root.workspace = store_id(view.current_workspace().unwrap());
    first.root.path = DirectoryPath::from_path(Path::new("first/shared"));
    let mut second = first.clone();
    second.root.id = DirectoryRootId::new();
    second.root.path = DirectoryPath::from_path(Path::new("second/shared"));
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![first, second],
    });
    view.refresh_directory_tree();
    let rows = &view.explore.directory_tree.rows;
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].name, rows[1].name);
    assert!(rows[0].name.contains("first"));
    assert!(rows[1].name.contains("second"));
}

#[test]
fn root_menu_assistive_action_uses_the_same_choice_and_retires_after_selection() {
    use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
    let (mut view, mut workspace) = crate::mainview::harness::container();
    let mut root = state();
    root.root.workspace = store_id(view.current_workspace().unwrap());
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 5,
        roots: vec![root],
    });
    view.refresh_directory_tree();
    if !view.sidebar.is_open() {
        view.toggle_sidebar();
    }
    let window = WindowSlot::from_raw(1);
    let slot = ViewSlot::from_raw(1);
    view.seat_accessibility(window);
    let cx = crate::panes::explore::accessibility::Context {
        window,
        view: slot,
        area: view.explore_area(),
        rail: Rect::new(0., 0., 0., 0.),
        viewport: view.viewport,
        lang: koru_i18n::Lang::En,
    };
    let row = cx.model(
        crate::panes::explore::ExploreView::external_node(&target(
            view.directory_ui.snapshot.as_ref().unwrap().roots[0]
                .root
                .id,
            Path::new(""),
        ))
        .as_uuid(),
        koru_workspace_host::accessibility::ControlPart::ROOT,
    );
    assert!(view.accessibility_action(
        &mut workspace.ws,
        row,
        accesskit::Action::ShowContextMenu,
        None
    ));
    // The window's own menu answers, published the way every context menu
    // is: a menu item per row a person can take.
    fn flatten(
        node: &koru_workspace_host::accessibility::SemanticNode,
        out: &mut Vec<koru_workspace_host::accessibility::SemanticNode>,
    ) {
        out.push(node.clone());
        for child in &node.children {
            flatten(child, out);
        }
    }
    let mut published = Vec::new();
    for node in koru_workspace_host::View::semantics(
        &view,
        slot,
        koru_workspace_host::accessibility::Scope::Whole,
    ) {
        flatten(&node, &mut published);
    }
    let remove = label(koru_i18n::Key::DirectoryRemove);
    let action = published
        .iter()
        .find(|node| {
            node.role == accesskit::Role::MenuItem && node.label.as_deref() == Some(remove)
        })
        .expect("the removal is a menu item");
    // The line that says the files stay is read with the removal, never
    // offered as a control of its own.
    let hint = label(koru_i18n::Key::DirectoryRemoveHint);
    assert_eq!(action.description.as_deref(), Some(hint));
    let action = action.occurrence;
    assert!(!published.iter().any(|node| {
        node.role == accesskit::Role::MenuItem && node.label.as_deref() == Some(hint)
    }));
    assert!(view.accessibility_action(&mut workspace.ws, action, accesskit::Action::Click, None));
    assert!(view.menu.is_none());
    assert!(!view.accessibility_action(&mut workspace.ws, action, accesskit::Action::Click, None));
    assert!(matches!(
        view.pane_requests.pop_back(),
        Some(PaneRequest::RemoveDirectoryRoot { .. })
    ));
}

#[test]
fn local_search_refuses_stale_workspace_and_reveals_the_typed_active_root() {
    let (mut view, _) = crate::mainview::harness::container();
    let workspace = view.current_workspace().unwrap();
    let mut root = state();
    root.root.workspace = store_id(workspace);
    let item = target(root.root.id, Path::new(""));
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![root],
    });
    view.directory_ui.expanded.push(item.clone());
    view.search_only = true;
    assert!(!view.open_directory_search_target(
        workspace,
        item.clone(),
        DirectoryEntryKind::Directory,
        None
    ));
    view.search_only = false;
    assert!(!view.open_directory_search_target(
        WorkspaceId::new(),
        item.clone(),
        DirectoryEntryKind::Directory,
        None
    ));
    assert!(view.explore.focused_directory_row().is_none());
    assert!(view.open_directory_search_target(
        workspace,
        item,
        DirectoryEntryKind::Directory,
        None
    ));
    assert!(view.explore.focused_directory_row().is_some());
    assert!(view.directory_ui.search_reveal.is_none());
}

#[test]
fn cancel_clears_deferred_reveal_and_originating_path() {
    let mut ui = DirectoryUi::default();
    let intent = ui.generations.begin_launch();
    let root = state();
    ui.launch_path = Some(PathBuf::from("folder/file"));
    ui.reveal = Some((
        intent,
        app_id(root.root.workspace),
        target(root.root.id, Path::new("file")),
        false,
    ));
    ui.cancel_launch();
    assert!(ui.reveal.is_none());
    assert!(ui.launch_path.is_none());
    assert!(!ui.generations.launch_is_current(intent));
    assert!(ui.can_start_launch());
}

#[test]
fn cancelled_runtime_switch_releases_only_its_originating_directory_intent() {
    let (mut view, _) = crate::mainview::harness::container();
    let origin = uuid::Uuid::new_v4();
    view.directory_ui.instance = Some(origin);
    let old = view.directory_ui.generations.begin_launch();
    view.directory_ui.cancel_launch();
    let current = view.directory_ui.generations.begin_launch();
    view.directory_ui.launch_path = Some(PathBuf::from("new/file.txt"));
    assert!(view.directory_navigation_cancel(origin, old));
    assert!(view.directory_ui.generations.launch_is_current(current));
    assert!(view.directory_navigation_cancel(origin, current));
    assert!(view.directory_ui.can_start_launch());
    assert!(view.directory_ui.launch_path.is_none());
    assert!(
        view.error.is_none(),
        "a deliberate Cancel is not an error dialog"
    );
}

#[test]
fn navigation_failure_unblocks_next_launch_without_reviving_its_callback() {
    let mut ui = DirectoryUi::default();
    let origin = uuid::Uuid::from_u128(7);
    ui.instance = Some(origin);
    let intent = ui.generations.begin_launch();
    ui.launch_path = Some(PathBuf::from("folder/file.txt"));
    assert_eq!(
        ui.navigation_delivery(origin, intent),
        NavigationDelivery::Current
    );
    ui.cancel_launch();
    assert!(ui.can_start_launch());
    assert_eq!(
        ui.navigation_delivery(origin, intent),
        NavigationDelivery::Retired
    );
    assert_eq!(
        DirectoryUi::default().navigation_delivery(origin, intent),
        NavigationDelivery::Replacement
    );
}

#[test]
fn root_removal_clears_cache_and_rejects_pending_listing() {
    let mut ui = DirectoryUi::default();
    let root = state();
    let first = ui.generations.issue(RequestKind::Catalog);
    assert!(ui.install_snapshot(
        &first,
        DirectoryRootsSnapshot {
            revision: 1,
            roots: vec![root.clone()]
        }
    ));
    let target = target(root.root.id, Path::new(""));
    ui.expanded.push(target.clone());
    let pending = ui.generations.issue(RequestKind::Listing(target));
    let removed = ui.generations.issue(RequestKind::Catalog);
    assert!(ui.install_snapshot(
        &removed,
        DirectoryRootsSnapshot {
            revision: 2,
            roots: vec![]
        }
    ));
    assert!(ui.expanded.is_empty());
    assert!(!ui.generations.is_current(&pending));
}

#[test]
fn delayed_equal_revision_catalog_cannot_revive_dormant_root() {
    let mut ui = DirectoryUi::default();
    let active = state();
    let mut dormant = active.clone();
    dormant.status = DirectoryRootStatus::Dormant;
    let old = ui.generations.issue(RequestKind::Catalog);
    let new = ui.generations.issue(RequestKind::Catalog);
    assert!(ui.install_snapshot(
        &new,
        DirectoryRootsSnapshot {
            revision: 4,
            roots: vec![dormant]
        }
    ));
    assert!(!ui.install_snapshot(
        &old,
        DirectoryRootsSnapshot {
            revision: 4,
            roots: vec![active]
        }
    ));
    assert_eq!(
        ui.snapshot.unwrap().roots[0].status,
        DirectoryRootStatus::Dormant
    );
}

#[test]
fn native_confirmation_buttons_block_content_and_retire_after_cancel() {
    use koru_workspace_host::accessibility::{Scope, ViewSlot, WindowSlot};
    let (mut view, mut workspace) = crate::mainview::harness::container();
    view.seat_accessibility(WindowSlot::from_raw(1));
    view.directory_ui.generations.begin_launch();
    view.directory_ui.launch_path = Some(PathBuf::from("file.txt"));
    view.directory_ui.confirm = Some((
        PathBuf::from("folder"),
        koru_ui::Choice::new("Include folder", "Other files become browsable.")
            .answer("Choose workspace")
            .answer("Cancel"),
    ));
    assert_eq!(
        view.editable_target(),
        koru_workspace_host::routing::EditableTarget::None
    );
    let tree = view.semantics(ViewSlot::from_raw(1), Scope::Whole);
    let dialog = &tree[0].children[0];
    assert_eq!(dialog.role, accesskit::Role::Dialog);
    assert_eq!(dialog.children.len(), 2);
    let cancel = dialog.children[1].occurrence;
    assert!(view.accessibility_action(&mut workspace.ws, cancel, accesskit::Action::Click, None));
    assert!(view.directory_ui.can_start_launch());
    assert!(!view.accessibility_action(&mut workspace.ws, cancel, accesskit::Action::Click, None));
}

/// **An attached folder's entry is a row of the one tree**: focused by a
/// screen reader like any row, and while the keyboard is on it nothing types
/// into the document behind.
#[test]
fn an_external_entry_is_a_row_of_the_tree_and_takes_no_typing() {
    use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
    let (mut view, mut workspace) = crate::mainview::harness::container();
    if !view.sidebar.is_open() {
        view.toggle_sidebar();
    }
    let window = WindowSlot::from_raw(1);
    let slot = ViewSlot::from_raw(1);
    view.seat_accessibility(window);
    let root = state();
    view.explore.directory_tree.enabled = true;
    view.explore.directory_tree.available = true;
    view.explore.set_directory_rows(vec![Row {
        target: target(root.root.id, Path::new("file.txt")),
        name: "file.txt".into(),
        depth: 1,
        kind: DirectoryEntryKind::File,
        expanded: false,
        available: true,
    }]);
    let cx = crate::panes::explore::accessibility::Context {
        window,
        view: slot,
        area: view.explore_area(),
        rail: Rect::new(0., 0., 0., 0.),
        viewport: view.viewport,
        lang: koru_i18n::Lang::En,
    };
    let row = cx.model(
        crate::panes::explore::ExploreView::external_node(&target(
            root.root.id,
            Path::new("file.txt"),
        ))
        .as_uuid(),
        koru_workspace_host::accessibility::ControlPart::ROOT,
    );
    assert!(view.accessibility_action(&mut workspace.ws, row, accesskit::Action::Focus, None));
    assert_eq!(view.accessibility_focus(slot), Some(row));
    assert!(view.explore.focused().is_none(), "never a document node");
    assert_eq!(
        view.editable_target(),
        koru_workspace_host::routing::EditableTarget::None
    );
}

/// A path is shown and handed to the file manager without the long-path
/// prefix Windows puts in front of it.
#[test]
fn a_shown_path_has_no_long_path_prefix() {
    assert_eq!(
        shown_path(Path::new(r"\\?\D:\docs\")),
        PathBuf::from(r"D:\docs\")
    );
    assert_eq!(
        shown_path(Path::new(r"\\?\UNC\server\share")),
        PathBuf::from(r"\\server\share")
    );
    assert_eq!(shown_path(Path::new(r"D:\docs")), PathBuf::from(r"D:\docs"));
}
