// SPDX-License-Identifier: MPL-2.0

//! The container's half of a folder, driven the way the shell drives it: a
//! listing pushed, a document announced, a card pressed (Library P1, rung 1).

use super::*;

use crate::mainview::context_menu::{MenuAction, MenuSubject};
use crate::mainview::harness::*;
use crate::panes::Outcome;
use koru_core::WorkspaceId;
use koru_core::explore::ExploreEntry;
use winit::keyboard::{Key, ModifiersState, NamedKey};

fn a_folder(title: &str) -> (WorkspaceDoc, NodeId) {
    let mut ws = WorkspaceDoc::create(WorkspaceId::new(), "t").expect("create");
    let root = koru_workspace::seed_document(&mut ws, title, KIND_FOLDER).expect("seed");
    (ws, root)
}

fn listed(id: DocumentId, title: &str, kind: &str, parent: Option<DocumentId>) -> ExploreEntry {
    ExploreEntry {
        id,
        parent,
        ordinal: 0,
        title: title.into(),
        kind: kind.into(),
        mime: None,
        note: None,
        trashed_at: None,
        trashed_by: None,
    }
}

fn requests(v: &mut MainView) -> Vec<PaneRequest> {
    std::iter::from_fn(|| View::take_pane_request(v)).collect()
}

fn typed(v: &mut MainView, ws: &mut WorkspaceDoc, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        v.key(
            ws,
            &Key::Character(s.as_str().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
}

fn enter(v: &mut MainView, ws: &mut WorkspaceDoc) {
    v.key(
        ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
}

fn active_page(v: &MainView) -> &LibraryPage {
    match &v.tabs().active_tab().view {
        TabView::Library(page) => page,
        _ => panic!("the tab in front is not a folder page"),
    }
}

/// **Rung 1's first half**: *New folder…* from the `+` menu asks for a name,
/// and the name becomes a folder at the root — or inside the folder whose page
/// is in front (Q6).
#[test]
fn new_folder_asks_for_a_name_and_files_it_where_the_person_is() {
    let (mut v, mut workspace) = container();
    assert!(v.run_menu_action(MenuSubject::NewTab, MenuAction::LibraryAddFolder));
    typed(&mut v, &mut workspace.ws, "Trips");
    enter(&mut v, &mut workspace.ws);
    assert_eq!(
        requests(&mut v),
        vec![PaneRequest::CreateFolder {
            title: "Trips".into(),
            parent: None,
        }]
    );

    // With a folder's page in front, the next one goes inside it.
    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    let _ = requests(&mut v);
    assert!(v.apply(&workspace.ws, Outcome::NewFolder));
    typed(&mut v, &mut workspace.ws, "Japan");
    enter(&mut v, &mut workspace.ws);
    assert_eq!(
        requests(&mut v),
        vec![PaneRequest::CreateFolder {
            title: "Japan".into(),
            parent: Some(trips),
        }]
    );
}

/// **A folder opens as its grid**, fed from the listing: its children in the
/// manifest's order, its path above it, nothing trashed and nothing hidden.
#[test]
fn a_folder_opens_as_the_grid_of_what_it_holds() {
    let (mut v, _) = container();
    let (folder_ws, root) = a_folder("Japan");
    let trips = DocumentId::new();
    let japan = DocumentId::new();
    let packing = DocumentId::new();
    let map = DocumentId::new();
    let gone = DocumentId::new();
    let mut trashed = listed(gone, "Old", KIND_DOCUMENT, Some(japan));
    trashed.trashed_at = Some(1);
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(japan, "Japan", KIND_FOLDER, Some(trips)),
            listed(packing, "Packing", KIND_DOCUMENT, Some(japan)),
            listed(map, "map.png", KIND_FILE, Some(japan)),
            trashed,
            listed(DocumentId::new(), "Elsewhere", KIND_DOCUMENT, None),
        ],
        Some(japan),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(japan)));

    let page = active_page(&v);
    assert_eq!(page.folder, Some(japan));
    assert_eq!(v.tabs().active_tab().view.root(), Some(root));
    assert_eq!(page.title(), "Japan");
    let titles: Vec<&str> = page.items().iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Packing", "map.png"]);
}

/// **The grid follows the listing**: a page moved into the folder on another
/// window, or here by a drop, appears on the open folder page at the next push.
#[test]
fn an_open_folder_page_follows_the_listing() {
    let (mut v, _) = container();
    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    let packing = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(packing, "Packing", KIND_DOCUMENT, None),
        ],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    assert!(active_page(&v).items().is_empty());

    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(packing, "Packing", KIND_DOCUMENT, Some(trips)),
        ],
        Some(trips),
    );
    assert_eq!(
        active_page(&v).items().len(),
        1,
        "the dropped page is in it"
    );
}

/// **A card opens its item the way the Library row would**: a page through
/// the ordinary open path, a file in its app.
#[test]
fn a_card_opens_a_page_in_a_tab_and_a_file_in_its_app() {
    let (mut v, mut workspace) = container();
    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    let map = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(map, "map.png", KIND_FILE, Some(trips)),
        ],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    let _ = requests(&mut v);
    v.key(
        &mut workspace.ws,
        &Key::Named(NamedKey::ArrowRight),
        None,
        ModifiersState::empty(),
    );
    enter(&mut v, &mut workspace.ws);
    assert!(
        requests(&mut v).contains(&PaneRequest::OpenFile(map)),
        "the file card opens the file"
    );
}

/// **A folder stays out of the recents** (Q12): it is a place, not something
/// worked on, so the `+` menu and the Jump List never offer one.
#[test]
fn a_folder_is_never_a_recent() {
    let (mut v, _) = container();
    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    v.remember();
    assert!(!v.recents.contains(&trips));
}

/// **A folder row opens its page and unfolds** (Q4): a collapsed folder shows
/// what is in it in the tree and on the page at once.
#[test]
fn opening_a_folder_row_unfolds_it() {
    let (mut v, workspace) = container();
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        None,
    );
    let node = NodeId::from_uuid(trips.as_uuid());
    v.explore.set_collapsed([node]);
    v.apply(&workspace.ws, Outcome::OpenNode(node));
    assert!(!v.explore.collapsed().contains(&node));
}

/// **Rung 1's drag**: a page dropped onto a folder's row goes inside it; a
/// file dropped beside a page's child would be inside a page, which takes
/// pages only, so nothing moves (PLAN.final §4, Q11).
#[test]
fn a_drop_files_a_page_in_a_folder_and_a_page_refuses_a_file() {
    use crate::panes::{DropTarget, DropZone};
    let (mut v, mut workspace) = container();
    let trips = DocumentId::new();
    let packing = DocumentId::new();
    let brief = DocumentId::new();
    let child = DocumentId::new();
    let map = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(packing, "Packing", KIND_DOCUMENT, None),
            listed(brief, "Brief", KIND_DOCUMENT, None),
            listed(child, "Child", KIND_DOCUMENT, Some(brief)),
            listed(map, "map.png", KIND_FILE, None),
        ],
        None,
    );
    let row = |id: DocumentId| NodeId::from_uuid(id.as_uuid());
    let _ = requests(&mut v);

    assert!(v.move_nodes(
        &mut workspace.ws,
        vec![row(packing)],
        DropTarget::Row {
            node: row(trips),
            zone: DropZone::Nest,
        },
    ));
    assert!(requests(&mut v).contains(&PaneRequest::MoveDocument {
        id: packing,
        parent: Some(trips),
        index: usize::MAX,
    }));

    assert!(!v.move_nodes(
        &mut workspace.ws,
        vec![row(map)],
        DropTarget::Row {
            node: row(child),
            zone: DropZone::After,
        },
    ));
    assert!(requests(&mut v).is_empty(), "a page takes no file");
}

/// **Rung 1's drag through the window**: the sidebar open on a page and the
/// folder below it, a press on the page, the pointer carried down onto the
/// folder in small steps, a release — and the shell is asked to file the page
/// in the folder.
#[test]
fn a_page_dragged_onto_a_folder_row_in_the_window_is_filed_in_it() {
    let (mut v, mut workspace) = container();
    let packing = DocumentId::new();
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(packing, "Packing", KIND_DOCUMENT, None),
            listed(trips, "Trips", KIND_FOLDER, None),
        ],
        None,
    );
    v.toggle_sidebar();
    v.sidebar
        .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
    v.relayout();
    v.refresh_explore(&workspace.ws, true);
    let rows = v.explore.row_rects(v.explore_area());
    let rect = |id: DocumentId| {
        rows.iter()
            .find(|(i, _)| v.explore.row_node(*i) == Some(NodeId::from_uuid(id.as_uuid())))
            .map(|(_, r)| *r)
            .expect("listed")
    };
    let (from, to) = (rect(packing), rect(trips));
    let _ = requests(&mut v);
    let x = from.x + from.w * 0.4;
    v.mouse_down(&mut workspace.ws, x, from.centre().1, false);
    for step in 1..=12 {
        let y = from.centre().1 + (to.centre().1 - from.centre().1) * step as f32 / 12.0;
        v.mouse_move(x, y);
    }
    v.mouse_up(&mut workspace.ws);
    assert!(
        requests(&mut v).contains(&PaneRequest::MoveDocument {
            id: packing,
            parent: Some(trips),
            index: usize::MAX,
        }),
        "the page is filed in the folder"
    );
}

/// **One row looks chosen, not two** (the user, 2026-12-02): with a page
/// open, selecting a file in the Library takes the open page's highlight
/// away; selecting the page again brings it back.
#[test]
fn a_selected_file_takes_the_open_pages_highlight() {
    let (mut v, workspace) = container();
    let page = DocumentId::new();
    let file = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(page, "What Koru means", KIND_DOCUMENT, None),
            listed(file, "certificate.pdf", KIND_FILE, None),
        ],
        Some(page),
    );
    let row = |id: DocumentId| NodeId::from_uuid(id.as_uuid());
    v.refresh_explore(&workspace.ws, true);
    assert_eq!(v.explore.selected(), Some(row(page)), "the open page");

    v.explore.select_only(row(file));
    v.refresh_explore(&workspace.ws, true);
    assert_eq!(v.explore.selected(), None, "the file is the one selection");

    v.explore.select_only(row(page));
    v.refresh_explore(&workspace.ws, true);
    assert_eq!(v.explore.selected(), Some(row(page)));
}

/// **The Library `+`** (the user's 2026-12-02 note): Document, Folder…, the
/// one Import list and External folder…; a folder asks for its name, a
/// document lands in the folder in front, an external folder asks the shell
/// for a disk folder.
#[test]
fn the_library_plus_offers_document_folder_import_and_external_folder() {
    let (mut v, mut workspace) = container();
    v.explore.directory_tree.available = true;
    assert!(v.apply(&workspace.ws, Outcome::LibraryNew { at: (200.0, 60.0) }));
    let items = v.menu.as_ref().unwrap().items().to_vec();
    assert_eq!(
        items,
        vec![
            MenuAction::LibraryAddDocument,
            MenuAction::LibraryAddFolder,
            MenuAction::LibraryAddExternalFolder,
            MenuAction::Divider,
            MenuAction::ImportAs,
        ]
    );

    assert!(v.run_menu_action(MenuSubject::NewTab, MenuAction::LibraryAddExternalFolder));
    assert!(matches!(
        requests(&mut v).as_slice(),
        [PaneRequest::ChooseDirectoryRoot { .. }]
    ));

    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    let _ = requests(&mut v);
    assert!(v.run_menu_action(MenuSubject::NewTab, MenuAction::LibraryAddDocument));
    assert_eq!(
        requests(&mut v),
        vec![PaneRequest::CreateDocumentIn {
            parent: trips,
            title: String::new(),
        }],
        "a document lands in the folder in front"
    );

    assert!(v.run_menu_action(MenuSubject::NewTab, MenuAction::LibraryAddFolder));
    typed(&mut v, &mut workspace.ws, "Japan");
    enter(&mut v, &mut workspace.ws);
    assert_eq!(
        requests(&mut v),
        vec![PaneRequest::CreateFolder {
            title: "Japan".into(),
            parent: Some(trips),
        }]
    );

    // Where no disk folder can be attached, the row is not offered.
    v.explore.directory_tree.available = false;
    assert!(v.apply(&workspace.ws, Outcome::LibraryNew { at: (200.0, 60.0) }));
    assert!(
        !v.menu
            .as_ref()
            .unwrap()
            .items()
            .contains(&MenuAction::LibraryAddExternalFolder)
    );
}

/// **Home is the cards of the workspace's top level** — opened from the
/// Library's heading or the Launcher's *Home* place (closing the last tab
/// leaves a New Tab since the 2026-12-20 merge) — under the workspace's
/// name, kept up to date by the listing like any folder page.
#[test]
fn home_shows_the_workspaces_top_level_as_cards() {
    let (mut v, _) = container();
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(DocumentId::new(), "Japan", KIND_FOLDER, Some(trips)),
            listed(DocumentId::new(), "Welcome", KIND_DOCUMENT, None),
        ],
        None,
    );
    assert!(v.open_library_home());
    let page = active_page(&v);
    assert_eq!(page.folder, None);
    let titles: Vec<&str> = page.items().iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Trips", "Welcome"]);
    assert_eq!(page.title(), v.library_root_label());
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        None,
    );
    let titles: Vec<&str> = active_page(&v)
        .items()
        .iter()
        .map(|i| i.title.as_str())
        .collect();
    assert_eq!(titles, ["Trips"]);
}

/// Press the card `nth` from the left on the folder page in front, with the
/// keyboard, and say which document the window asked the shell for.
fn open_card(v: &mut MainView, ws: &mut WorkspaceDoc, nth: usize) -> Option<DocumentId> {
    let _ = requests(v);
    for _ in 0..=nth {
        v.key(
            ws,
            &Key::Named(NamedKey::ArrowRight),
            None,
            ModifiersState::empty(),
        );
    }
    enter(v, ws);
    requests(v).into_iter().find_map(|request| match request {
        PaneRequest::Navigate {
            target: koru_workspace_host::NavigationTarget::Document { document, .. },
            ..
        } => Some(document),
        _ => None,
    })
}

/// **A folder page is a stop in the history**: a card opens the folder it
/// shows in the same tab, and Back returns to the page it was opened from.
#[test]
fn back_returns_from_a_folder_to_the_folder_page_it_was_opened_from() {
    let (mut v, _) = container();
    let (mut trips_ws, _) = a_folder("Trips");
    let (mut japan_ws, _) = a_folder("Japan");
    let trips = DocumentId::new();
    let japan = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(japan, "Japan", KIND_FOLDER, Some(trips)),
        ],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &trips_ws, Some(trips)));
    let tab = v.tabs().active_tab().id;
    assert_eq!(open_card(&mut v, &mut trips_ws, 0), Some(japan));
    assert!(View::show_active_document(&mut v, &japan_ws, Some(japan)));
    assert_eq!(active_page(&v).folder, Some(japan));
    assert_eq!(
        v.tabs().active_tab().id,
        tab,
        "the card opened in its own tab"
    );

    assert!(v.step_history(&japan_ws, -1));
    assert!(View::show_active_document(&mut v, &trips_ws, Some(trips)));
    assert_eq!(active_page(&v).folder, Some(trips));
    assert_eq!(v.tabs().active_tab().id, tab);

    assert!(v.step_history(&trips_ws, 1));
    assert!(View::show_active_document(&mut v, &japan_ws, Some(japan)));
    assert_eq!(
        active_page(&v).folder,
        Some(japan),
        "and Forward goes back in"
    );
    let _ = &mut japan_ws;
}

/// **Home is a stop too**: Back from the folder a Home card opened puts the
/// tab back on Home, and Forward goes into the folder again.
#[test]
fn back_returns_from_a_folder_to_home() {
    let (mut v, mut workspace) = container();
    let (trips_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        None,
    );
    assert!(v.open_library_home());
    assert_eq!(active_page(&v).folder, None, "Home");
    let tab = v.tabs().active_tab().id;
    assert_eq!(open_card(&mut v, &mut workspace.ws, 0), Some(trips));
    assert!(View::show_active_document(&mut v, &trips_ws, Some(trips)));
    assert_eq!(active_page(&v).folder, Some(trips));

    assert!(v.step_history(&trips_ws, -1));
    assert_eq!(active_page(&v).folder, None, "Back lands on Home");
    assert_eq!(v.tabs().active_tab().id, tab, "in the same tab");
    assert_eq!(v.tabs().active_tab().document, None);

    assert!(v.step_history(&trips_ws, 1));
    let _ = View::show_active_document(&mut v, &trips_ws, Some(trips));
    assert_eq!(
        active_page(&v).folder,
        Some(trips),
        "Forward goes into it again"
    );
}

/// The centre of `id`'s card on the page in front, in window coordinates.
fn card_in_window(v: &mut MainView, id: DocumentId) -> (f32, f32) {
    let at = v.focused_view_rect();
    let TabView::Library(page) = &mut v.tabs_mut().active_mut().view else {
        panic!("the tab in front is not a folder page");
    };
    page.lay_out_for_test();
    let label = page.card_label_rect(id).expect("the card is laid out");
    (at.x + label.x + 4.0, at.y + label.y + label.h / 2.0)
}

/// **A card's right-click is its row's menu** (the user, 2026-12-06: "Right
/// click should have the same context as on the pane"): a file's card offers
/// what the file's row offers, a page's card what the page's row offers. A
/// *Rename* chosen there edits the name on the card, not in the tree.
#[test]
fn a_cards_right_click_is_its_rows_menu_and_renames_on_the_card() {
    let (mut v, mut workspace) = container();
    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    let packing = DocumentId::new();
    let map = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(
                packing,
                "Packing",
                koru_core::explore::KIND_DOCUMENT,
                Some(trips),
            ),
            listed(map, "map.png", KIND_FILE, Some(trips)),
        ],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    let _ = requests(&mut v);

    let (x, y) = card_in_window(&mut v, map);
    assert!(v.context_menu(&mut workspace.ws, x, y));
    let menu = v.menu.as_ref().expect("the file's menu");
    let node = NodeId::from_uuid(map.as_uuid());
    assert_eq!(&menu.subject, &MenuSubject::Files(vec![node]));
    assert_eq!(
        menu.items(),
        crate::mainview::context_menu::explore_file_items(1, Some(false), None).as_slice()
    );

    assert!(v.run_menu_action(MenuSubject::Files(vec![node]), MenuAction::Rename));
    let field = v
        .workspace_rename_row()
        .expect("the name field has a place");
    let (cx, cy) = card_in_window(&mut v, map);
    assert!(field.contains(cx, cy), "the field is on the card's name");

    v.workspace_rename = None;
    v.menu = None;
    let (x, y) = card_in_window(&mut v, packing);
    assert!(v.context_menu(&mut workspace.ws, x, y));
    let menu = v.menu.as_ref().expect("the page's menu");
    assert_eq!(
        &menu.subject,
        &MenuSubject::Nodes(vec![NodeId::from_uuid(packing.as_uuid())])
    );
    assert_eq!(
        menu.items(),
        crate::mainview::context_menu::node_items(1).as_slice()
    );
}

/// **A right-click below a Koru folder's cards is the folder's row menu**
/// (2026-12-22), and on Home the tree's empty space's.
#[test]
fn a_right_click_on_a_pages_empty_space_is_its_folders_menu() {
    let (mut v, mut workspace) = container();
    let (folder_ws, _) = a_folder("Trips");
    let trips = DocumentId::new();
    let packing = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(
                packing,
                "Packing",
                koru_core::explore::KIND_DOCUMENT,
                Some(trips),
            ),
        ],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &folder_ws, Some(trips)));
    let _ = requests(&mut v);
    let _ = card_in_window(&mut v, packing);
    let at = v.focused_view_rect();
    let (x, y) = (at.x + at.w / 2.0, at.y + at.h - 4.0);

    assert!(v.context_menu(&mut workspace.ws, x, y));
    let menu = v.menu.take().expect("the folder's menu");
    assert_eq!(
        &menu.subject,
        &MenuSubject::Nodes(vec![NodeId::from_uuid(trips.as_uuid())])
    );
    // A folder has no tags, color, due date or priority to set.
    assert_eq!(
        menu.items(),
        crate::mainview::context_menu::folder_items().as_slice()
    );

    assert!(v.open_library_home());
    if let TabView::Library(page) = &mut v.tabs_mut().active_mut().view {
        page.lay_out_for_test();
    }
    assert!(v.context_menu(&mut workspace.ws, x, y));
    let menu = v.menu.take().expect("Home's menu");
    assert_eq!(
        menu.items(),
        crate::mainview::context_menu::library_add_items(v.explore.directory_tree.available)
            .as_slice()
    );
}

/// **The ways to Home** (the user, 2026-12-20): the Library's heading, and
/// the Launcher's *Home* place. A second ask goes to the Home already open
/// rather than opening another.
#[test]
fn the_library_heading_and_the_launchers_home_place_open_home_once() {
    let (mut v, _) = container();
    v.explore.show_library();
    let area = v.explore_area();
    let title = v.explore.library_heading_rect(area);
    assert_eq!(
        v.explore.mouse_down(
            area,
            (area.w, area.h),
            title.x + title.w * 0.5,
            title.y + title.h * 0.5,
            false
        ),
        crate::panes::Outcome::LibraryHome
    );
    let before = v.tabs().len();
    assert!(v.open_library_home());
    assert_eq!(active_page(&v).folder, None);
    assert_eq!(v.tabs().len(), before + 1);
    let home = v.tabs().active();
    assert!(v.choose(
        crate::search::Choice::LibraryHome,
        koru_search_ui::Disposition::CurrentWindow
    ));
    assert_eq!(v.tabs().len(), before + 1, "no second Home");
    assert_eq!(v.tabs().active(), home);
}

// ------------------------------------------------------------------------
// How a folder is looked at, and what its page is fed for it.

use koru_workspace_host::library_view::{LibraryChoice, LibraryPlace};

/// The centre of the header's view button on the page in front, in window
/// coordinates.
fn view_button_in_window(v: &mut MainView) -> (f32, f32) {
    let at = v.focused_view_rect();
    let TabView::Library(page) = &mut v.tabs_mut().active_mut().view else {
        panic!("the tab in front is not a folder page");
    };
    page.lay_out_for_test();
    let (button, _) = page.header_controls_for_test().expect("the controls");
    (
        at.x + button.x + button.w / 2.0,
        at.y + button.y + button.h / 2.0,
    )
}

/// **A folder remembers how it is looked at, on this device, per folder**
/// (the user, 2026-12-21: "Per folder"): the header's button turns this
/// folder's page into a list, another folder keeps its own view, the choice
/// is saved with the session, and a page of the folder opened later is the
/// list again.
#[test]
fn a_folders_view_is_remembered_for_that_folder_and_saved_with_the_session() {
    let (mut v, mut workspace) = container();
    let (trips_ws, _) = a_folder("Trips");
    let (work_ws, _) = a_folder("Work");
    let trips = DocumentId::new();
    let work = DocumentId::new();
    let entries = vec![
        listed(trips, "Trips", KIND_FOLDER, None),
        listed(work, "Work", KIND_FOLDER, None),
        listed(DocumentId::new(), "Packing", KIND_DOCUMENT, Some(trips)),
    ];
    View::set_entries(&mut v, entries.clone(), Some(trips));
    assert!(View::show_active_document(&mut v, &trips_ws, Some(trips)));
    let default = LibraryPlace::Folder(trips).default_choice();
    assert_eq!(active_page(&v).view(), default, "a grid, as arranged");

    let (x, y) = view_button_in_window(&mut v);
    v.mouse_down(&mut workspace.ws, x, y, false);
    let list = LibraryChoice {
        layout: LibraryLayout::List,
        sort: default.sort,
    };
    assert_eq!(active_page(&v).view(), list);

    // Another folder is still its own.
    View::set_entries(&mut v, entries.clone(), Some(work));
    assert!(View::show_active_document(&mut v, &work_ws, Some(work)));
    assert_eq!(active_page(&v).folder, Some(work));
    assert_eq!(active_page(&v).view(), default);

    // Saved with the session, under the folder...
    let mut settings = koru_workspace_host::settings::Settings::default();
    v.capture_session(&mut settings);
    assert_eq!(
        settings.library_views.get(&LibraryPlace::Folder(trips)),
        list
    );
    assert_eq!(
        settings.library_views.get(&LibraryPlace::Folder(work)),
        default
    );

    // ...and a window that read it opens the folder as the list.
    let (mut later, _) = container();
    later.library_views = settings.library_views.clone();
    View::set_entries(&mut later, entries, Some(trips));
    assert!(View::show_active_document(
        &mut later,
        &trips_ws,
        Some(trips)
    ));
    assert_eq!(active_page(&later).view(), list);
}

/// **A folder page is fed what its tiles and its sorts need**, from the
/// listing and what this window already holds: how many things a folder
/// holds, when each item last changed — a folder's being its newest
/// descendant's — and when each was last opened here. A folder is never
/// "opened".
#[test]
fn a_folder_page_is_fed_counts_times_and_what_was_opened() {
    let (mut v, _) = container();
    let (trips_ws, _) = a_folder("Trips");
    let workspace = v.current_workspace().expect("the harness has a workspace");
    let trips = DocumentId::new();
    let japan = DocumentId::new();
    let kyoto = DocumentId::new();
    let (packing, plan, temples) = (DocumentId::new(), DocumentId::new(), DocumentId::new());
    let mut gone = listed(DocumentId::new(), "Old", KIND_DOCUMENT, Some(japan));
    gone.trashed_at = Some(1);
    v.library_times
        .set_for_test(workspace, &[(packing, 200), (plan, 100), (temples, 300)]);
    v.library_opened.record(packing, 555);
    v.library_opened.record(japan, 777);
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(japan, "Japan", KIND_FOLDER, Some(trips)),
            listed(kyoto, "Kyoto", KIND_FOLDER, Some(japan)),
            listed(plan, "Plan", KIND_DOCUMENT, Some(japan)),
            listed(temples, "Temples", KIND_DOCUMENT, Some(kyoto)),
            gone,
            listed(packing, "Packing", KIND_DOCUMENT, Some(trips)),
        ],
        Some(trips),
    );
    assert!(View::show_active_document(&mut v, &trips_ws, Some(trips)));

    let items = active_page(&v).items();
    let japan_tile = items.iter().find(|item| item.id == japan).unwrap();
    assert_eq!(japan_tile.count, Some(2), "Kyoto and Plan; nothing trashed");
    assert_eq!(
        japan_tile.changed_ms,
        Some(300),
        "its newest descendant, two folders down"
    );
    assert_eq!(japan_tile.opened_ms, None, "a folder is a place");
    let page = items.iter().find(|item| item.id == packing).unwrap();
    assert_eq!(page.count, None);
    assert_eq!(page.changed_ms, Some(200));
    assert_eq!(page.opened_ms, Some(555));
}

/// **What is opened is remembered on this device**: a page coming to the
/// front, a file sent to its viewer — never a folder (Q13). The folder
/// pages are fed again, so one sorted by *Last opened* moves.
#[test]
fn a_page_or_a_file_opened_is_remembered_and_a_folder_is_not() {
    let (mut v, _) = container();
    let trips = DocumentId::new();
    let packing = DocumentId::new();
    let map = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![
            listed(trips, "Trips", KIND_FOLDER, None),
            listed(packing, "Packing", KIND_DOCUMENT, Some(trips)),
            listed(map, "map.png", KIND_FILE, Some(trips)),
        ],
        Some(packing),
    );
    v.library_feed_stale = false;

    v.note_opened(trips);
    assert_eq!(v.library_opened.get(trips), None);
    assert!(!v.library_feed_stale);

    v.active_document = Some(packing);
    v.remember();
    assert!(v.library_opened.get(packing).is_some());
    assert!(v.library_feed_stale);

    v.ask_pane(PaneRequest::OpenFile(map));
    assert!(v.library_opened.get(map).is_some());

    let mut settings = koru_workspace_host::settings::Settings::default();
    v.capture_session(&mut settings);
    assert!(settings.library_opened.get(packing).is_some());
    assert!(settings.library_opened.get(map).is_some());
}

/// **Empty Home's placeholder buttons wire straight into Koru's real flows**:
/// *Create a folder* opens the folder prompt, *Import from…* opens the shared
/// Import format menu, and active attached drive folders surface at the root
/// of Home once mapped.
#[test]
fn empty_home_buttons_and_attached_drive_folders_work_on_home() {
    use koru_api_client::directory_roots::{
        DirectoryPath, DirectoryRootId, DirectoryRootState, DirectoryRootStatus,
        DirectoryRootsSnapshot,
    };
    use koru_store_core::directory_roots::{DirectoryRoot, DirectoryRootIdentity};
    use std::path::Path;

    let (mut v, mut workspace) = container();
    v.explore.directory_tree.available = true;
    View::set_entries(&mut v, Vec::new(), None);
    assert!(v.open_library_home());
    assert!(active_page(&v).items().is_empty());

    let at = v.focused_view_rect();
    if let TabView::Library(page) = &mut v.tabs_mut().active_mut().view {
        page.lay_out_for_test();
    }
    let folder_key = koru_draw::el::Key::surface("library-page", "empty-create-folder");
    let import_key = koru_draw::el::Key::surface("library-page", "empty-import");
    let rect_of = |v: &MainView, key| {
        let TabView::Library(page) = &v.tabs().active_tab().view else {
            panic!("Home in front");
        };
        page.frame_node_rect_for_test(key).expect("button laid out")
    };

    let fr = rect_of(&v, folder_key);
    assert!(v.mouse_down(
        &mut workspace.ws,
        at.x + fr.x + fr.w * 0.5,
        at.y + fr.y + fr.h * 0.5,
        false
    ));
    assert!(v.new_document.is_some(), "Create a folder opens the prompt");
    v.new_document = None;

    let ir = rect_of(&v, import_key);
    assert!(v.mouse_down(
        &mut workspace.ws,
        at.x + ir.x + ir.w * 0.5,
        at.y + ir.y + ir.h * 0.5,
        false
    ));
    let menu = v.menu.take().expect("Import from… opens the import menu");
    assert_eq!(
        menu.items(),
        crate::mainview::context_menu::import_menu_items().as_slice()
    );

    let root = DirectoryRootId::from_uuid(uuid::Uuid::from_u128(42));
    v.directory_ui.snapshot = Some(DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![DirectoryRootState {
            root: DirectoryRoot {
                id: root,
                workspace: koru_store_core::ids::WorkspaceId::from_uuid(
                    v.current_workspace().unwrap().as_uuid(),
                ),
                path: DirectoryPath::from_path(Path::new("koru-docs")),
                identity: DirectoryRootIdentity {
                    object_key: "koru-docs".into(),
                    ancestor_keys: vec![],
                },
                position: 0,
                blocked_by: None,
                mcp_access: Default::default(),
            },
            status: DirectoryRootStatus::Active,
        }],
    });
    v.refresh_directory_tree();
    let titles: Vec<&str> = active_page(&v)
        .items()
        .iter()
        .map(|item| item.title.as_str())
        .collect();
    assert_eq!(titles, ["koru-docs"]);
}

/// **Clicking the Library/Workspace icon on the rail opens Workspace Home**,
/// showing the workspace's root contents (or its empty placeholder when empty).
#[test]
fn clicking_the_library_icon_on_the_rail_opens_workspace_home() {
    let (mut v, mut workspace) = container();
    v.toggle_sidebar();
    v.sidebar
        .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
    v.relayout();
    let trips = DocumentId::new();
    View::set_entries(
        &mut v,
        vec![listed(trips, "Trips", KIND_FOLDER, None)],
        None,
    );
    let rail = v.rail_area();
    assert!(rail.w > 0.0, "rail is visible");
    let (_, icon) = v
        .explore
        .apps_rail_rects(rail)
        .apps
        .into_iter()
        .find(|(mode, _)| *mode == crate::panes::explore::NavigatorMode::Library)
        .expect("Library icon on rail");
    assert!(v.mouse_down(
        &mut workspace.ws,
        icon.x + icon.w * 0.5,
        icon.y + icon.h * 0.5,
        false
    ));
    let page = active_page(&v);
    assert!(page.is_home());
    let titles: Vec<&str> = page.items().iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Trips"]);
}

/// **Clicking Projects or Chats on the rail always focuses their default view**
/// — `Open project` for Projects (even when already open in a background tab)
/// and the blank *New chat* view for Chats (reusing an open blank chat tab
/// rather than duplicating it).
#[test]
fn clicking_projects_and_chats_rail_icons_focus_their_default_views() {
    use crate::panes::explore::NavigatorMode;
    let (mut v, mut workspace) = container();
    v.toggle_sidebar();
    v.sidebar
        .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
    v.relayout();
    let rail = v.rail_area();
    let click_mode = |v: &mut MainView, ws: &mut WorkspaceDoc, target: NavigatorMode| {
        let (_, icon) = v
            .explore
            .apps_rail_rects(rail)
            .apps
            .into_iter()
            .find(|(mode, _)| *mode == target)
            .expect("mode icon on rail");
        assert!(v.mouse_down(ws, icon.x + icon.w * 0.5, icon.y + icon.h * 0.5, false));
        v.mouse_up(ws);
    };

    // 1. Click Projects -> opens Open project tab.
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Code);
    assert!(matches!(v.tabs().active_tab().view, TabView::CodeHome(_)));

    // 2. Click Library -> switches to Workspace Home (Open project stays open in background).
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Library);
    assert!(matches!(v.tabs().active_tab().view, TabView::Library(_)));

    // 3. Click Projects again -> focuses the existing Open project tab instead of staying on Personal.
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Code);
    assert!(matches!(v.tabs().active_tab().view, TabView::CodeHome(_)));
    let code_homes = v
        .tabs()
        .iter()
        .filter(|t| matches!(t.view, TabView::CodeHome(_)))
        .count();
    assert_eq!(code_homes, 1, "reuses the existing Open project tab");

    // 4. Click Chats -> opens the New chat view.
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Chats);
    assert!(matches!(v.tabs().active_tab().view, TabView::AiChat(_)));

    // 5. Switch to Library and click Chats again -> reuses the blank New chat tab.
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Library);
    assert!(matches!(v.tabs().active_tab().view, TabView::Library(_)));
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Chats);
    assert!(matches!(v.tabs().active_tab().view, TabView::AiChat(_)));
    let blank_chats = v
        .tabs()
        .iter()
        .filter(|t| matches!(&t.view, TabView::AiChat(c) if c.shown_chat_id().is_none()))
        .count();
    assert_eq!(blank_chats, 1, "reuses the blank New chat tab");

    // 6. Click Tasks -> opens Today as the default Tasks view and reuses it.
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Tasks);
    assert!(matches!(
        &v.tabs().active_tab().view,
        TabView::Tasks(t)
            if t.target()
                == crate::panes::explore::rail::RailTarget::Bucket(
                    crate::panes::explore::rail::Bucket::Today
                )
    ));
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Library);
    click_mode(&mut v, &mut workspace.ws, NavigatorMode::Tasks);
    assert!(matches!(
        &v.tabs().active_tab().view,
        TabView::Tasks(t)
            if t.target()
                == crate::panes::explore::rail::RailTarget::Bucket(
                    crate::panes::explore::rail::Bucket::Today
                )
    ));
    let tasks_tabs = v
        .tabs()
        .iter()
        .filter(|t| matches!(t.view, TabView::Tasks(_)))
        .count();
    assert_eq!(tasks_tabs, 1, "reuses the existing Today tasks tab");
}
