// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::mainview::harness::container;
use koru_api_client::directory_roots::DirectoryEntry;
use koru_store_core::directory_roots::{DirectoryRoot, DirectoryRootIdentity};
use koru_workspace::Workspace;

fn entry(path: &str, kind: DirectoryEntryKind, bytes: u64) -> DirectoryEntry {
    DirectoryEntry {
        relative: DirectoryPath::from_path(Path::new(path)),
        name: Path::new(path)
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned(),
        kind,
        bytes,
        locally_available: true,
        modified_ms: None,
    }
}

fn listing(entries: Vec<DirectoryEntry>) -> DirectoryListing {
    DirectoryListing { entries }
}

/// A window whose workspace has one attached folder, `notes`, whose listing
/// is known: a folder, a Markdown file, a picture, a file that is no text,
/// and a Markdown file that is not on this device.
fn attached() -> (MainView, Workspace, DirectoryTarget) {
    let (mut view, workspace) = container();
    let root = DirectoryRootId::from_uuid(uuid::Uuid::from_u128(7));
    view.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![DirectoryRootState {
            root: DirectoryRoot {
                id: root,
                workspace: store_id(view.current_workspace().unwrap()),
                path: DirectoryPath::from_path(Path::new("notes")),
                identity: DirectoryRootIdentity {
                    object_key: "notes".into(),
                    ancestor_keys: vec![],
                },
                position: 0,
                blocked_by: None,
                mcp_access: Default::default(),
            },
            status: DirectoryRootStatus::Active,
        }],
    });
    let top = target(root, Path::new(""));
    let mut cloud = entry("cloud.md", DirectoryEntryKind::File, 300);
    cloud.locally_available = false;
    view.directory_ui.listings.push((
        top.clone(),
        listing(vec![
            entry("docs", DirectoryEntryKind::Directory, 0),
            entry("README.md", DirectoryEntryKind::File, 120),
            entry("photo.PNG", DirectoryEntryKind::File, 4_000),
            entry("archive.zip", DirectoryEntryKind::File, 9_000),
            cloud,
        ]),
    ));
    view.refresh_directory_tree();
    (view, workspace, top)
}

fn page(view: &MainView) -> &LibraryPage {
    match &view.tabs().active_tab().view {
        TabView::Library(page) => page,
        _ => panic!("an external folder's page is in front"),
    }
}

fn card<'a>(view: &'a MainView, name: &str) -> &'a Item {
    page(view)
        .items()
        .iter()
        .find(|item| item.title == name)
        .unwrap_or_else(|| panic!("a card named {name}"))
}

fn disk(view: &MainView, name: &str) -> DiskItem {
    card(view, name)
        .disk
        .clone()
        .expect("a card of a disk entry")
}

/// **A press on an external folder's row opens its page and its row** (the
/// user, 2026-12-20): the grid a Koru folder opens, fed from the folder's
/// listing — and a second press neither shuts the row nor opens a second tab.
#[test]
fn a_press_on_an_external_folder_opens_its_page_and_its_row() {
    let (mut view, _workspace, top) = attached();
    let tabs = view.tabs().len();
    assert!(view.directory_action(Action::OpenFolder(top.clone())));
    assert!(view.directory_ui.expanded.contains(&top));
    assert_eq!(page(&view).disk.as_ref(), Some(&top));
    assert!(!page(&view).is_home());
    assert_eq!(view.tabs().active_tab().label, "notes");
    assert_eq!(view.tabs().active_tab().document, None);
    let names: Vec<&str> = page(&view)
        .items()
        .iter()
        .map(|item| item.title.as_str())
        .collect();
    assert_eq!(
        names,
        ["docs", "README.md", "photo.PNG", "archive.zip", "cloud.md"]
    );
    let opened = view.tabs().len();
    assert_eq!(opened, tabs + 1, "beside the welcome tab, which is kept");

    assert!(view.directory_action(Action::OpenFolder(top.clone())));
    assert!(view.directory_ui.expanded.contains(&top), "still open");
    assert_eq!(view.tabs().len(), opened, "the page already there is shown");
}

/// **What a card may show is decided from the listing alone**: a text file
/// its first lines, a picture its thumbnail, anything else its icon — and a
/// file that is not on this device is never read for a card.
#[test]
fn a_card_shows_what_its_file_is() {
    let (mut view, _workspace, top) = attached();
    view.directory_action(Action::OpenFolder(top));
    assert_eq!(card(&view, "docs").kind, KIND_FOLDER);
    assert_eq!(disk(&view, "docs").preview, DiskPreview::Icon);

    let readme = disk(&view, "README.md");
    assert_eq!(card(&view, "README.md").kind, KIND_FILE);
    assert_eq!(readme.preview, DiskPreview::Text);
    assert!(readme.opens_here && readme.markdown);
    assert_eq!(readme.bytes, 120);

    let photo = disk(&view, "photo.PNG");
    assert_eq!(photo.preview, DiskPreview::Picture);
    assert!(!photo.opens_here, "a picture opens in its own app");

    assert_eq!(disk(&view, "archive.zip").preview, DiskPreview::Icon);

    let cloud = disk(&view, "cloud.md");
    assert_eq!(
        cloud.preview,
        DiskPreview::Icon,
        "reading it would fetch it"
    );
    assert!(!cloud.opens_here);

    // A card is its row: one identity for both.
    assert_eq!(
        card(&view, "README.md").id,
        disk_item_id(&disk(&view, "README.md").target)
    );
}

/// **A folder's card opens that folder's page where the card was**, with the
/// path back up; the tree is left as the person set it. A step of the path
/// returns to the folder above.
#[test]
fn a_folder_card_opens_its_page_and_the_path_leads_back() {
    let (mut view, _workspace, top) = attached();
    view.directory_action(Action::OpenFolder(top.clone()));
    let tabs = view.tabs().len();
    let tab = view.tabs().active_tab().id;
    let docs = disk(&view, "docs");
    view.directory_ui.listings.push((
        docs.target.clone(),
        listing(vec![entry("docs/plan.md", DirectoryEntryKind::File, 40)]),
    ));
    assert!(view.open_disk_item(docs.clone()));
    assert_eq!(view.tabs().len(), tabs, "in the same tab");
    assert_eq!(view.tabs().active_tab().id, tab);
    assert_eq!(page(&view).disk.as_ref(), Some(&docs.target));
    assert_eq!(page(&view).title(), "docs");
    assert_eq!(view.tabs().active_tab().label, "docs");
    assert_eq!(card(&view, "plan.md").kind, KIND_FILE);
    assert!(
        !view.directory_ui.expanded.contains(&docs.target),
        "a card opens no row"
    );

    assert!(view.open_disk_crumb(&docs.target, disk_item_id(&top)));
    assert_eq!(page(&view).disk.as_ref(), Some(&top));
    assert_eq!(view.tabs().len(), tabs);
    assert!(!view.open_disk_crumb(&docs.target, DocumentId::new()));
}

/// **A text file's card opens the file where the grid stood, and Back
/// returns to the grid**: the page of a folder on disk is a place.
#[test]
fn a_text_card_opens_here_and_back_returns_to_the_grid() {
    let (mut view, workspace, top) = attached();
    view.directory_action(Action::OpenFolder(top.clone()));
    let tabs = view.tabs().len();
    let tab = view.tabs().active_tab().id;
    let readme = disk(&view, "README.md");
    assert!(view.open_disk_item(readme.clone()));
    assert_eq!(view.tabs().len(), tabs);
    assert_eq!(view.tabs().active_tab().id, tab);
    assert_eq!(
        view.tabs()
            .active_tab()
            .notepad_view()
            .map(|file| file.target()),
        Some(&readme.target)
    );

    assert!(view.step_history(&workspace.ws, -1));
    assert_eq!(view.tabs().active_tab().id, tab);
    assert_eq!(page(&view).disk.as_ref(), Some(&top));
    assert_eq!(view.tabs().len(), tabs);
}

/// **A page follows its folder's listing**: nothing is said about an empty
/// folder before its listing arrives, what arrives is shown, and a folder
/// that can no longer be read shows nothing a card could open.
#[test]
fn a_page_follows_its_listing() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    assert!(view.show_disk_folder(docs.clone()));
    assert!(page(&view).items().is_empty());
    assert!(page(&view).is_waiting(), "not yet known to be empty");

    view.directory_ui.listings.push((
        docs.clone(),
        listing(vec![entry("docs/plan.md", DirectoryEntryKind::File, 40)]),
    ));
    view.refresh_directory_tree();
    assert_eq!(page(&view).items().len(), 1);
    assert!(!page(&view).is_waiting());

    // The listing is being read again: the page keeps what it showed.
    view.directory_ui
        .listings
        .retain(|(folder, _)| folder != &docs);
    view.refresh_directory_tree();
    assert_eq!(page(&view).items().len(), 1);

    view.directory_ui.unavailable.push(docs.clone());
    view.refresh_directory_tree();
    assert!(page(&view).items().is_empty());
    // A refresh does not ask about it again; showing it again would.
    assert!(!view.listed_targets().contains(&docs));
}

/// **An open page's folder is read again with the open rows**, whether or
/// not its row is open in the tree.
#[test]
fn an_open_page_is_refreshed_with_the_tree() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    assert!(view.listed_targets().is_empty());
    view.show_disk_folder(docs.clone());
    assert_eq!(view.listed_targets(), vec![docs]);
}

/// **A card's menu is its row's menu even when the tree has the folder
/// shut**: what the entry is comes from its folder's listing.
#[test]
fn a_card_of_a_shut_folder_still_has_its_entrys_menu() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    let plan = target(top.root, Path::new("docs/plan.md"));
    view.directory_ui.listings.push((
        docs,
        listing(vec![entry("docs/plan.md", DirectoryEntryKind::File, 40)]),
    ));
    view.refresh_directory_tree();
    assert!(
        !view
            .explore
            .directory_tree
            .rows
            .iter()
            .any(|row| row.target == plan),
        "no row of it in the tree"
    );
    assert_eq!(
        view.directory_entry_state(&plan),
        Some((DirectoryEntryKind::File, true))
    );
    assert_eq!(
        view.directory_entry_state(&target(top.root, Path::new("docs/gone.md"))),
        None
    );
    view.directory_mutations.supported = Some(true);
    view.open_directory_entry_menu(plan, (1., 1.));
    use crate::mainview::context_menu::MenuAction;
    let menu = view.menu.take().expect("the file's menu");
    assert!(menu.items().contains(&MenuAction::DirectoryRename));
}

/// **A right-click on a folder page's empty space opens that folder's own
/// menu** (the user, 2026-12-22: "Right click at the bottom space area
/// should bring the right context menu"): the attached folder's, with *New
/// file*, *New folder* and *Remove from workspace*; a folder inside it's,
/// with *Rename*.
#[test]
fn a_right_click_below_the_cards_opens_the_folders_own_menu() {
    use crate::mainview::context_menu::MenuAction;
    let (mut view, mut workspace, top) = attached();
    view.directory_mutations.supported = Some(true);
    assert!(view.directory_action(Action::OpenFolder(top.clone())));
    let at = view.focused_view_rect();
    let (x, y) = (at.x + at.w / 2.0, at.y + at.h - 4.0);

    assert!(view.context_menu(&mut workspace.ws, x, y));
    let menu = view.menu.take().expect("the attached folder's menu");
    for action in [
        MenuAction::DirectoryNewFile,
        MenuAction::DirectoryNewFolder,
        MenuAction::DirectoryRemove,
    ] {
        assert!(menu.items().contains(&action), "{action:?}");
    }

    let docs = target(top.root, Path::new("docs"));
    view.directory_ui
        .listings
        .push((docs.clone(), listing(Vec::new())));
    view.refresh_directory_tree();
    assert!(view.directory_action(Action::OpenFolder(docs)));
    assert!(view.context_menu(&mut workspace.ws, x, y));
    let menu = view.menu.take().expect("the inner folder's menu");
    assert!(menu.items().contains(&MenuAction::DirectoryNewFile));
    assert!(menu.items().contains(&MenuAction::DirectoryRename));
    assert!(!menu.items().contains(&MenuAction::DirectoryRemove));
}

/// **An open page comes back after a restart as the line a file in the
/// folder is saved as** (the user, 2026-12-20): the attached folder and the
/// path inside it, no new format. The attached folder's own page has no
/// path to write, and is not saved.
#[test]
fn a_page_is_saved_as_its_folders_path() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    view.show_disk_folder(docs.clone());
    let saved = view.saved_tab_ref(view.tabs().active_tab());
    assert!(matches!(
        saved,
        Some(koru_workspace_host::TabRef::DirectoryFile { root, relative_path })
            if root == docs.root && relative_path == docs.relative
    ));
    view.show_disk_folder(top);
    assert!(view.saved_tab_ref(view.tabs().active_tab()).is_none());
}

/// **A restored tab whose path turns out to name a folder becomes that
/// folder's page**, where it stands, with the listing that said so.
#[test]
fn a_restored_tab_over_a_folder_becomes_its_page() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    let tab = view.restored_directory_file(docs.root, docs.relative.clone());
    let id = tab.id;
    view.tabs_mut().push(tab);
    view.select(view.tabs().len() - 1);
    assert!(view.tabs().active_tab().notepad_view().is_some());

    view.adopt_disk_listing(
        &docs,
        listing(vec![entry("docs/plan.md", DirectoryEntryKind::File, 40)]),
    );
    view.become_disk_folder(id, docs.clone());
    assert_eq!(view.tabs().active_tab().id, id);
    assert_eq!(page(&view).disk.as_ref(), Some(&docs));
    assert_eq!(view.tabs().active_tab().label, "docs");
    assert_eq!(page(&view).items().len(), 1);
    assert!(!page(&view).is_waiting());
}

/// **A rename on disk moves the page with its folder**: the page is the
/// folder's, wherever it now is.
#[test]
fn a_page_follows_its_folder_through_a_rename() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    let papers = target(top.root, Path::new("papers"));
    view.show_disk_folder(docs.clone());
    view.directory_entry_changed(&docs, Some(&papers), true);
    assert_eq!(page(&view).disk.as_ref(), Some(&papers));
    assert_eq!(view.tabs().active_tab().label, "papers");
    let place = page(&view).disk_place.expect("a place");
    assert_eq!(view.disk_place_target(place), Some(papers));
}

/// **A folder removed outside Koru just stops being shown** (the user,
/// 2026-12-20: "I deleted from the file explorer, that's ok, shouldn't be
/// such a big error message"): its row leaves the tree at once, the page over
/// it moves up to the folder that held it, and nothing is said.
#[test]
fn a_folder_gone_from_disk_leaves_quietly() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    let inner = target(top.root, Path::new("docs/inner"));
    view.directory_ui.listings.push((
        docs.clone(),
        listing(vec![entry("docs/inner", DirectoryEntryKind::Directory, 0)]),
    ));
    view.directory_ui
        .listings
        .push((inner.clone(), listing(vec![])));
    view.directory_ui
        .expanded
        .extend([top.clone(), docs.clone()]);
    view.directory_action(Action::OpenFolder(inner.clone()));
    assert_eq!(page(&view).disk.as_ref(), Some(&inner));
    let tabs = view.tabs().len();

    view.disk_entry_gone(&docs);

    assert!(view.error.is_none(), "not a failure to report");
    assert_eq!(view.directory_ui.expanded, std::slice::from_ref(&top));
    assert!(
        view.directory_ui
            .listings
            .iter()
            .all(|(folder, _)| folder == &top),
        "nothing inside it is still listed"
    );
    let (_, above) = &view.directory_ui.listings[0];
    assert!(
        above.entries.iter().all(|entry| entry.name != "docs"),
        "its row is gone before the folder above is read again"
    );
    assert_eq!(view.tabs().len(), tabs, "the tab stays");
    assert_eq!(page(&view).disk.as_ref(), Some(&top), "one folder up");
    assert_eq!(view.tabs().active_tab().label, "notes");
    assert!(view.directory_ui.refresh_requested.get());
}

/// **A folder that cannot be read says so once**: it is read again on every
/// refresh, and the same dialog each time the window comes forward is noise.
#[test]
fn an_unreadable_folder_is_reported_once() {
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    let fail = |view: &mut MainView| {
        let ticket = view
            .directory_ui
            .generations
            .issue(RequestKind::Listing(docs.clone()));
        let (send, receiver) = mpsc::channel();
        send.send(Err("filesystem_error: Access is denied.".into()))
            .unwrap();
        view.directory_ui.jobs.push(Job { ticket, receiver });
        view.maintain_directories();
    };
    // The first pass settles which workspace the listings belong to.
    view.maintain_directories();
    fail(&mut view);
    assert!(view.error.take().is_some(), "said the first time");
    assert!(view.directory_ui.unavailable.contains(&docs));
    fail(&mut view);
    assert!(view.error.is_none(), "and not again");
}

/// **An entry of an external folder can be moved to the Recycle Bin from its
/// menu** (the user, 2026-12-20): the last row, below a hairline, where the
/// regular folder menu has *Move to trash*. The attached folder itself is
/// not deleted from here — it is taken off the workspace instead.
#[test]
fn an_entrys_menu_ends_with_move_to_recycle_bin() {
    use crate::mainview::context_menu::MenuAction;
    let (mut view, _workspace, top) = attached();
    view.directory_mutations.supported = Some(true);
    for name in ["README.md", "docs"] {
        view.open_directory_entry_menu(target(top.root, Path::new(name)), (1.0, 1.0));
        let menu = view.menu.take().expect("the entry's menu");
        assert_eq!(
            menu.items()[menu.items().len() - 2..],
            [MenuAction::Divider, MenuAction::DirectoryRecycle],
            "{name}"
        );
    }
    view.open_directory_entry_menu(top.clone(), (1.0, 1.0));
    let menu = view.menu.take().expect("the attached folder's menu");
    assert!(!menu.items().contains(&MenuAction::DirectoryRecycle));

    // Without the means to change files on disk, it is not offered.
    view.directory_mutations.supported = Some(false);
    view.open_directory_entry_menu(target(top.root, Path::new("README.md")), (1.0, 1.0));
    let menu = view.menu.take().expect("the entry's menu");
    assert!(!menu.items().contains(&MenuAction::DirectoryRecycle));
}

/// **What went to the Recycle Bin is gone from everything that showed it**:
/// its row, the rows inside it, and the page over it — which moves up to the
/// folder that held it — exactly as when it is removed outside Koru.
#[test]
fn a_recycled_folder_leaves_the_tree_and_its_page_moves_up() {
    use koru_workspace_host::directory_roots::rename::{Mutation, MutationRequest, MutationResult};
    let (mut view, _workspace, top) = attached();
    let docs = target(top.root, Path::new("docs"));
    view.directory_ui
        .listings
        .push((docs.clone(), listing(vec![])));
    view.directory_ui
        .expanded
        .extend([top.clone(), docs.clone()]);
    view.directory_action(Action::OpenFolder(docs.clone()));
    assert_eq!(page(&view).disk.as_ref(), Some(&docs));
    let request = MutationRequest {
        origin: uuid::Uuid::new_v4(),
        request: 1,
        workspace: view.current_workspace().unwrap(),
        mutation: Mutation::Recycle {
            entry: koru_api_client::directory_roots::RecycleDirectoryEntry {
                target: docs.clone(),
                expected_identity: "identity".into(),
            },
            subtree: true,
        },
    };
    view.finish_entry_mutation(
        1,
        &request,
        &Ok(MutationResult::Recycled(
            koru_api_client::directory_roots::DirectoryRecycleResult {
                target: docs.clone(),
                kind: DirectoryEntryKind::Directory,
            },
        )),
    );
    assert_eq!(view.directory_ui.expanded, std::slice::from_ref(&top));
    assert_eq!(page(&view).disk.as_ref(), Some(&top));
    assert!(
        view.explore
            .directory_tree
            .rows
            .iter()
            .all(|row| row.target != docs),
        "its row is gone"
    );
    assert!(view.error.is_none());
}

/// **`@` can mention a folder kept on disk** (the user, 2026-12-20: "Allow
/// me to @ reference folders and external folders, use the icon color to
/// match the workspace view"; offered are those "Attached + shown in
/// sidebar"; and, 2026-12-21, the pill saves "Name + private id").
///
/// The window offers the attached folder and the folders its listings name,
/// in the tree's blue, each under an id that stays its own. Only a mention
/// that was made is remembered, on this device and with the session; the
/// document is told nothing of where the folder is. The pill then wears the
/// blue while its attached folder can be reached, and opens the folder's
/// page.
#[test]
fn a_disk_folder_is_offered_to_at_remembered_once_mentioned_and_opened_from_its_pill() {
    use koru_core::attributes::ROLE_DIRECTORY_FOLDER;
    use koru_draw::pill::FolderTint;
    use koru_editor::pillinfo::directory_entity_key;
    use koru_editor::view_state::OpenWhere;

    let (mut view, mut workspace, top) = attached();
    let note = crate::mainview::harness::a_document(&mut workspace.ws, "Notes");
    view.open_node(&workspace.ws, note);
    let docs = target(top.root, Path::new("docs"));
    let blue = FolderTint::of(Some(crate::panes::directory_tree::EXTERNAL_FOLDER_ACCENT));
    assert_ne!(blue, FolderTint::PLAIN, "the tree's blue is a color");

    let offered = |view: &MainView| -> Vec<(String, String)> {
        view.directory_files
            .mention_choices
            .iter()
            .map(|choice| (choice.id.clone(), choice.title.clone()))
            .collect()
    };
    let first = offered(&view);
    assert_eq!(
        first
            .iter()
            .map(|(_, title)| title.as_str())
            .collect::<Vec<_>>(),
        ["notes", "docs"],
        "the attached folder and the folder it lists; never a file"
    );
    for choice in &view.directory_files.mention_choices {
        let folder = choice.folder.as_ref().expect("offered as a folder");
        assert_eq!(folder.role, ROLE_DIRECTORY_FOLDER);
        assert_eq!(folder.tint, blue);
        assert_eq!(folder.label, label(koru_i18n::Key::DirectoryMentionKind));
    }
    // The tree is read again: each folder is still offered under its id.
    view.refresh_directory_tree();
    assert_eq!(offered(&view), first);
    assert!(
        view.directory_files.mentions.is_empty(),
        "an offer is not a mention"
    );
    assert!(view.entity_folders.is_empty());

    // Typed into the document: the `@` picker is fed them, and lists the
    // one whose name is being typed.
    use koru_editor::components::Overlay;
    let type_ = |view: &mut MainView, ws: &mut koru_core::schema::WorkspaceDoc, text: &str| {
        view.active_editing_leaf()
            .expect("a document is in front")
            .key(
                ws,
                &Key::Character(text.into()),
                Some(text),
                Default::default(),
            );
        view.sync_assignment_picker();
    };
    type_(&mut view, &mut workspace.ws, "@");
    type_(&mut view, &mut workspace.ws, "d");
    type_(&mut view, &mut workspace.ws, "o");
    let id = view.directory_files.mention_offer[&docs];
    let leaf = view.active_editing_leaf().expect("a document is in front");
    let Overlay::Entity(picker) = &leaf.view().overlay else {
        panic!("the picker is open")
    };
    assert_eq!(
        picker
            .extras
            .iter()
            .flat_map(|section| section.choices.iter())
            .filter(|choice| choice.folder.is_some())
            .map(|choice| choice.id.clone())
            .collect::<Vec<_>>(),
        first.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()
    );
    assert_eq!(
        picker
            .extra_shown
            .iter()
            .map(|choice| choice.id.clone())
            .collect::<Vec<_>>(),
        [id.to_string()],
        "`do` finds the folder `docs`"
    );
    // Enter makes the pill, and the window keeps what its id names.
    leaf.key(
        &mut workspace.ws,
        &Key::Named(NamedKey::Enter),
        None,
        Default::default(),
    );
    assert!(!leaf.view().overlay.is_open());
    assert!(view.sync_assignment_picker());
    let row = workspace
        .ws
        .read(
            view.active_editing_leaf()
                .expect("a document is in front")
                .body()
                .focused()
                .expect("the caret's row")
                .id,
        )
        .unwrap();
    let pill = &row.content.attrs()[0];
    assert_eq!(pill.role, ROLE_DIRECTORY_FOLDER);
    assert_eq!(
        pill.value,
        koru_core::node::AttrValue::Text(id.to_string()),
        "the document holds the id"
    );
    assert_eq!(pill.label.as_deref(), Some("docs"), "and the folder's name");
    assert_eq!(view.directory_files.mentions.get(id), Some(&docs));
    assert_eq!(
        view.entity_folders
            .get(&directory_entity_key(&id.to_string())),
        Some(&blue),
        "its pill wears the tree's blue"
    );
    assert!(!view.keep_folder_mentions(), "told once");
    let mut settings = koru_workspace_host::Settings::default();
    view.capture_session(&mut settings);
    assert_eq!(settings.directory_mentions.get(id), Some(&docs));
    view.refresh_directory_tree();
    assert_eq!(view.directory_files.mention_offer[&docs], id);

    // An id this device knows nothing of — a mention made elsewhere — says
    // so and opens nothing.
    let ask = |view: &mut MainView, id: &str| {
        view.active_editing_leaf()
            .expect("a document is in front")
            .view_mut()
            .wants_directory_open = Some((id.to_owned(), OpenWhere::SameTab));
        view.drain_directory_pill_open()
    };
    assert!(ask(&mut view, &uuid::Uuid::from_u128(99).to_string()));
    assert_eq!(
        view.toast.as_ref().map(|(toast, _)| toast.message()),
        Some(label(koru_i18n::Key::DirectoryUnavailable))
    );
    assert!(matches!(view.tabs().active_tab().view, TabView::Leaf(_)));

    // The attached folder stops answering: the pill is no longer vouched
    // for, the mention is kept for when it answers again.
    let mut snapshot = view.directory_ui.snapshot.clone().unwrap();
    snapshot.roots[0].status = DirectoryRootStatus::Unavailable;
    view.directory_ui.snapshot = Some(snapshot.clone());
    view.refresh_directory_tree();
    assert!(view.entity_folders.is_empty());
    assert_eq!(view.directory_files.mentions.get(id), Some(&docs));
    assert!(view.directory_files.mention_choices.is_empty());
    view.toast = None;
    assert!(ask(&mut view, &id.to_string()));
    assert!(view.toast.is_some());

    snapshot.roots[0].status = DirectoryRootStatus::Active;
    view.directory_ui.snapshot = Some(snapshot);
    view.refresh_directory_tree();
    assert!(view.entity_folders.len() == 1);
    assert!(ask(&mut view, &id.to_string()));
    assert_eq!(page(&view).disk.as_ref(), Some(&docs), "the folder's page");
}

/// **A folder on disk's page is fed when each entry last changed**, wears
/// the color every such folder wears, and opens sorted by name with the
/// sorts a disk has: no manual order, no last-opened, and sizes instead.
#[test]
fn a_disk_folders_page_is_fed_times_and_offers_a_disks_sorts() {
    use koru_workspace_host::library_view::{LibraryLayout, LibraryPlace, LibrarySort};

    let (mut view, _workspace, top) = attached();
    view.directory_ui.listings[0].1.entries[1].modified_ms = Some(1_700_000_000_000);
    // What is inside `docs` is known: its tile can say how many.
    let docs = target(top.root, Path::new("docs"));
    view.directory_ui.listings.push((
        docs,
        listing(vec![
            entry("docs/a.md", DirectoryEntryKind::File, 1),
            entry("docs/b.md", DirectoryEntryKind::File, 1),
        ]),
    ));
    view.directory_action(Action::OpenFolder(top.clone()));

    assert_eq!(card(&view, "README.md").changed_ms, Some(1_700_000_000_000));
    assert_eq!(card(&view, "README.md").opened_ms, None);
    assert_eq!(card(&view, "photo.PNG").changed_ms, None);
    assert_eq!(card(&view, "docs").count, Some(2));
    assert!(
        card(&view, "docs").tint.color().is_some(),
        "the disk's color"
    );
    assert_eq!(card(&view, "README.md").count, None);

    let place = LibraryPlace::Disk(top);
    assert_eq!(page(&view).view().layout, LibraryLayout::Grid);
    assert_eq!(page(&view).view().sort, LibrarySort::Name);
    assert_eq!(
        place.sorts(),
        [LibrarySort::Modified, LibrarySort::Name, LibrarySort::Size]
    );
}
