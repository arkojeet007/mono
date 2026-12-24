// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_core::explore::KIND_DOCUMENT;

fn item(title: &str, kind: &'static str) -> Item {
    Item {
        id: DocumentId::new(),
        title: title.to_owned(),
        kind,
        mime: None,
        disk: None,
        tint: FolderTint::PLAIN,
        count: None,
        changed_ms: None,
        opened_ms: None,
    }
}

fn page_with(items: Vec<Item>) -> LibraryPage {
    let mut page = LibraryPage::new(DocumentId::new(), NodeId::new());
    page.set_contents("Personal".into(), "Trips".into(), Vec::new(), items);
    page.set_viewport(900.0, 600.0);
    page
}

/// **An unchanged listing is no change**, so the container can hand every
/// folder tab the listing on each push without relaying anything out.
#[test]
fn the_same_contents_twice_is_not_a_change() {
    let items = vec![item("Packing", KIND_DOCUMENT)];
    let mut page = page_with(items.clone());
    assert!(!page.set_contents("Personal".into(), "Trips".into(), Vec::new(), items.clone()));
    assert!(page.set_contents("Personal".into(), "Travel".into(), Vec::new(), items));
}

/// **Enter on the keyboard's card opens it**, through the container: the
/// page asks, it never opens anything itself.
#[test]
fn enter_on_a_card_asks_to_open_it() {
    let packing = item("Packing", KIND_DOCUMENT);
    let map = item("map.png", KIND_FILE);
    let mut page = page_with(vec![packing, map.clone()]);
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
    assert!(page.key(
        &mut ws,
        &Key::Named(NamedKey::ArrowRight),
        None,
        ModifiersState::empty()
    ));
    assert!(page.key(
        &mut ws,
        &Key::Named(NamedKey::ArrowRight),
        None,
        ModifiersState::empty()
    ));
    assert!(page.key(
        &mut ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(page.take_request(), Some(Request::Open(map)));
    assert_eq!(page.take_request(), None, "asked once");
}

/// **The arrows walk the grid as it is laid out**: down moves a whole row,
/// and the ends stop rather than wrap.
#[test]
fn the_arrows_walk_rows_and_stop_at_the_ends() {
    let items: Vec<Item> = (0..10)
        .map(|i| item(&format!("P{i}"), KIND_DOCUMENT))
        .collect();
    let mut page = page_with(items);
    page.columns = LibraryPage::columns_for(900.0);
    assert!(page.columns > 1, "a wide page has several columns");
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
    page.key(
        &mut ws,
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(
        page.focus,
        Some(0),
        "the first arrow lands on the first card"
    );
    page.key(
        &mut ws,
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(page.focus, Some(page.columns));
    page.key(
        &mut ws,
        &Key::Named(NamedKey::End),
        None,
        ModifiersState::empty(),
    );
    page.key(
        &mut ws,
        &Key::Named(NamedKey::ArrowRight),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(page.focus, Some(9), "the last card is the last");
}

/// **A narrow page keeps one column** and a wide one fits more, never less
/// than one.
#[test]
fn columns_follow_the_width_and_never_reach_zero() {
    assert_eq!(LibraryPage::columns_for(0.0), 1);
    assert_eq!(LibraryPage::columns_for(200.0), 1);
    assert!(LibraryPage::columns_for(1600.0) >= 6);
}

/// **A folder of thousands builds a screenful** (PLAN.final §6): the grid
/// lays out the rows in view and an overscan, and only those are asked for.
#[test]
fn a_large_folder_builds_and_asks_for_only_the_rows_in_view() {
    let items: Vec<Item> = (0..2_500)
        .map(|i| item(&format!("P{i}"), KIND_DOCUMENT))
        .collect();
    let mut page = page_with(items);
    let _ = page.tree(&ImageCache::new());
    let in_view = page.in_view().len();
    assert!(in_view > 0);
    assert!(in_view <= 6 * page.columns, "{in_view} built of 2,500");
}

/// **A preview is handed over once per revision**; the same revision again
/// is no change, so an unchanged answer re-lays out nothing.
#[test]
fn a_preview_is_taken_once_per_revision() {
    let packing = item("Packing", KIND_DOCUMENT);
    let mut page = page_with(vec![packing.clone()]);
    let preview = Arc::new(DocumentPreview {
        document: koru_store_core::ids::DocumentId::from_uuid(packing.id.as_uuid()),
        revision: "r1".into(),
        modified_at: 0,
        nodes: Vec::new(),
    });
    assert!(page.set_previews(|_| Some(preview.clone())));
    assert!(!page.set_previews(|_| Some(preview.clone())));
}

fn laid_out(page: &mut LibraryPage) {
    page.lay_out_for_test();
}

fn card_centre(page: &LibraryPage, item: &Item) -> (f32, f32) {
    let rect = page
        .frame
        .as_ref()
        .and_then(|frame| frame.node(LibraryPage::card_key(item)))
        .map(|node| node.rect)
        .expect("the card is laid out");
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

/// **A file's card is chosen by a click and opened by a double-click**: it
/// opens in another app, so one click must not send the person out of Koru.
/// A page's card still opens on the first click, as its Library row does.
#[test]
fn a_file_opens_on_a_double_click_and_a_page_on_a_click() {
    let packing = item("Packing", KIND_DOCUMENT);
    let map = item("map.png", KIND_FILE);
    let mut page = page_with(vec![packing.clone(), map.clone()]);
    laid_out(&mut page);
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();

    let (x, y) = card_centre(&page, &map);
    assert!(
        page.mouse_down(&mut ws, x, y, false),
        "the click chooses it"
    );
    assert_eq!(page.focus, Some(1));
    assert_eq!(page.take_request(), None, "and opens nothing");
    assert!(page.mouse_double_click(&ws, x, y));
    assert_eq!(page.take_request(), Some(Request::Open(map)));

    let (x, y) = card_centre(&page, &packing);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), Some(Request::Open(packing)));
    assert!(!page.mouse_double_click(&ws, x, y), "opened once");
    assert_eq!(page.take_request(), None);
}

/// **A card's picture is asked for as soon as its preview arrives**, before
/// any draw: the shell asks a view what it wants before drawing it, and a
/// page that only knew after drawing showed the placeholder until the next
/// click.
#[test]
fn a_preview_names_its_picture_before_the_card_is_drawn() {
    let packing = item("Packing", KIND_DOCUMENT);
    let mut page = page_with(vec![packing.clone()]);
    let _ = page.tree(&ImageCache::new());
    assert!(page.wanted_images().is_empty(), "no preview yet");
    let picture = koru_store_wire::previews::PreviewNode {
        depth: 1,
        kind: "image".into(),
        text: String::new(),
        heading: None,
        list_style: None,
        done: false,
        blob: Some("fern".into()),
        mime: Some("image/jpeg".into()),
        place: None,
    };
    let preview = Arc::new(DocumentPreview {
        document: koru_store_core::ids::DocumentId::from_uuid(packing.id.as_uuid()),
        revision: "r1".into(),
        modified_at: 0,
        nodes: vec![picture],
    });
    assert!(page.set_previews(|_| Some(preview.clone())));
    assert_eq!(page.wanted_images(), ["fern"]);
}

/// **A right-click on a card asks for its row's menu** (the user,
/// 2026-12-06), and makes the card the keyboard's. Space between the cards
/// asks for nothing. Its name's place is inside the card, under the preview.
#[test]
fn a_right_click_on_a_card_asks_for_its_menu() {
    let packing = item("Packing", KIND_DOCUMENT);
    let map = item("map.png", KIND_FILE);
    let mut page = page_with(vec![packing, map.clone()]);
    laid_out(&mut page);
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();

    let (x, y) = card_centre(&page, &map);
    assert!(page.context_menu(&mut ws, x, y));
    assert_eq!(page.focus, Some(1));
    assert_eq!(page.take_request(), Some(Request::Menu(map.clone())));

    let label = page.card_label_rect(map.id).expect("the card is on screen");
    let card = page
        .frame
        .as_ref()
        .and_then(|frame| frame.node(LibraryPage::card_key(&map)))
        .map(|node| node.rect)
        .unwrap();
    assert!(label.x > card.x && label.x + label.w < card.x + card.w);
    assert!(label.y > card.y + card.h / 2.0 && label.y + label.h <= card.y + card.h + 0.5);

    // Empty space: the menu of the folder the page shows (2026-12-22).
    assert!(page.context_menu(&mut ws, 2.0, 590.0), "empty space");
    assert_eq!(page.take_request(), Some(Request::FolderMenu));
}

fn disk_item(name: &str, kind: &'static str, opens_here: bool, preview: DiskPreview) -> Item {
    use koru_api_client::directory_roots::{DirectoryPath, DirectoryRootId};
    Item {
        id: DocumentId::new(),
        title: name.to_owned(),
        kind,
        mime: None,
        disk: Some(DiskItem {
            target: DirectoryTarget {
                root: DirectoryRootId::from_uuid(uuid::Uuid::nil()),
                relative: DirectoryPath::from_path(std::path::Path::new(name)),
            },
            opens_here,
            preview,
            bytes: 64,
            markdown: name.ends_with(".md"),
        }),
        tint: FolderTint::PLAIN,
        count: None,
        changed_ms: None,
        opened_ms: None,
    }
}

fn disk_page_with(items: Vec<Item>) -> LibraryPage {
    let folder = disk_item("notes", KIND_FOLDER, false, DiskPreview::Icon)
        .disk
        .unwrap()
        .target;
    let mut page = LibraryPage::disk(folder, 0);
    page.set_contents("Personal".into(), "notes".into(), Vec::new(), items);
    page.set_viewport(900.0, 600.0);
    page
}

/// **An external folder's cards open as its rows do**: a text file opens in
/// Koru, so on the first click, like a page; anything that opens in another
/// app waits for the double-click; a folder opens its page at once.
#[test]
fn an_external_folders_cards_open_as_their_rows_do() {
    let notes = disk_item("notes.md", KIND_FILE, true, DiskPreview::Text);
    let photo = disk_item("photo.png", KIND_FILE, false, DiskPreview::Picture);
    let docs = disk_item("docs", KIND_FOLDER, false, DiskPreview::Icon);
    let mut page = disk_page_with(vec![notes.clone(), photo.clone(), docs.clone()]);
    laid_out(&mut page);
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();

    let (x, y) = card_centre(&page, &notes);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), Some(Request::Open(notes)));

    let (x, y) = card_centre(&page, &photo);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), None, "chosen, not sent out of Koru");
    assert!(page.mouse_double_click(&ws, x, y));
    assert_eq!(page.take_request(), Some(Request::Open(photo)));

    let (x, y) = card_centre(&page, &docs);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), Some(Request::Open(docs)));
}

/// **Only a card with something to read is asked for**, and never of the
/// store: an external folder's previews are made from its files, a card
/// that shows its icon asks for nothing.
#[test]
fn an_external_folder_asks_for_what_its_cards_can_show() {
    let notes = disk_item("notes.md", KIND_FILE, true, DiskPreview::Text);
    let photo = disk_item("photo.png", KIND_FILE, false, DiskPreview::Picture);
    let archive = disk_item("archive.zip", KIND_FILE, false, DiskPreview::Icon);
    let docs = disk_item("docs", KIND_FOLDER, false, DiskPreview::Icon);
    let mut page = disk_page_with(vec![notes.clone(), photo.clone(), archive, docs]);
    let _ = page.tree(&ImageCache::new());
    assert!(page.in_view().is_empty(), "nothing is asked of the store");
    let wanted: Vec<(DocumentId, DiskPreview, bool)> = page
        .disk_in_view()
        .iter()
        .map(|want| (want.id, want.preview, want.markdown))
        .collect();
    assert_eq!(
        wanted,
        [
            (notes.id, DiskPreview::Text, true),
            (photo.id, DiskPreview::Picture, false)
        ]
    );

    // A text file's first lines are a miniature; a picture's are not.
    let preview = |id: DocumentId| {
        Arc::new(DocumentPreview {
            document: koru_store_core::ids::DocumentId::from_uuid(id.as_uuid()),
            revision: "r1".into(),
            modified_at: 0,
            nodes: Vec::new(),
        })
    };
    assert!(page.set_previews(|id| (id == notes.id).then(|| preview(id))));
    assert!(!page.set_previews(|id| (id == photo.id).then(|| preview(id))));
}

/// **An external folder's page is not Home, and says nothing about being
/// empty until its listing has arrived.**
#[test]
fn an_external_folder_waits_for_its_listing() {
    let mut page = disk_page_with(Vec::new());
    assert!(!page.is_home());
    assert!(page.is_waiting());
    assert!(page.set_listed(), "the listing arrived");
    assert!(!page.set_listed(), "once");
    assert!(LibraryPage::home().is_home());
}

// ------------------------------------------------------------------------
// The shelf, the list, the sort and the header's two controls.

const KORU_SORTS: &[LibrarySort] = &[
    LibrarySort::Opened,
    LibrarySort::Modified,
    LibrarySort::Name,
    LibrarySort::Manual,
];

fn folder(title: &str) -> Item {
    Item {
        count: Some(3),
        ..item(title, KIND_FOLDER)
    }
}

fn dated(title: &str, kind: &'static str, changed: Option<i64>, opened: Option<i64>) -> Item {
    Item {
        changed_ms: changed,
        opened_ms: opened,
        ..item(title, kind)
    }
}

fn choice(layout: LibraryLayout, sort: LibrarySort) -> LibraryChoice {
    LibraryChoice { layout, sort }
}

fn rect_of(page: &LibraryPage, key: el::Key) -> Rect {
    page.frame
        .as_ref()
        .and_then(|frame| frame.node(key))
        .map(|node| node.rect)
        .expect("laid out")
}

fn centre(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

fn shown_titles(page: &LibraryPage) -> Vec<&str> {
    page.order
        .iter()
        .map(|&index| page.items[index].title.as_str())
        .collect()
}

/// **Folders are a shelf of one-line tiles above the cards**, on the cards'
/// own columns (the user, 2026-12-21, option A): a folder has no first
/// screen, so it no longer takes a card's worth of empty box.
#[test]
fn folders_are_a_shelf_of_tiles_above_the_cards() {
    let archive = folder("archive");
    let notes = item("Notes", KIND_DOCUMENT);
    let company = folder("company");
    let mut page = page_with(vec![archive.clone(), notes.clone(), company.clone()]);
    laid_out(&mut page);

    assert_eq!(shown_titles(&page), ["archive", "company", "Notes"]);
    let a = rect_of(&page, LibraryPage::card_key(&archive));
    let c = rect_of(&page, LibraryPage::card_key(&company));
    let n = rect_of(&page, LibraryPage::card_key(&notes));
    assert_eq!(a.h, parts::TILE_H, "a tile is one line");
    assert_eq!(a.y, c.y, "the folders share a row");
    assert!(c.x > a.x);
    assert!(n.y >= a.y + a.h, "the cards start under the shelf");
    assert!(
        (n.x - a.x).abs() < 0.5 && (n.w - a.w).abs() < 0.5,
        "on the same columns"
    );
    assert_eq!(n.h, card_h());

    // A tile opens its folder on the first click, and its name's place is
    // inside it.
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
    let (x, y) = centre(c);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.focus, Some(1));
    assert_eq!(page.take_request(), Some(Request::Open(company)));
    let label = page.card_label_rect(archive.id).expect("on screen");
    assert!(label.x > a.x && label.x + label.w <= a.x + a.w);
}

/// **Folders come first under every sort**, ordered among themselves; the
/// rest follows by the key. What was never opened follows what was, most
/// recently changed first, and an item with no time comes last.
#[test]
fn every_sort_puts_folders_first_and_orders_the_rest() {
    let items = vec![
        dated("beta", KIND_DOCUMENT, Some(30), Some(5)),
        dated("zeta", KIND_FOLDER, Some(1), None),
        dated("Alpha", KIND_DOCUMENT, Some(10), None),
        dated("gamma", KIND_CANVAS, Some(20), Some(9)),
        dated("Yak", KIND_FOLDER, Some(99), None),
        dated("delta", KIND_FILE, None, None),
    ];
    let mut page = page_with(items);
    assert_eq!(
        shown_titles(&page),
        ["zeta", "Yak", "beta", "Alpha", "gamma", "delta"],
        "as arranged, until the container says otherwise"
    );
    assert_eq!(page.folders, 2);

    let mut sorted = |sort| {
        assert!(page.set_view(choice(LibraryLayout::Grid, sort), KORU_SORTS));
        shown_titles(&page)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sorted(LibrarySort::Name),
        ["Yak", "zeta", "Alpha", "beta", "delta", "gamma"]
    );
    assert_eq!(
        sorted(LibrarySort::Modified),
        ["Yak", "zeta", "beta", "gamma", "Alpha", "delta"]
    );
    assert_eq!(
        sorted(LibrarySort::Opened),
        ["Yak", "zeta", "gamma", "beta", "Alpha", "delta"]
    );
    assert_eq!(
        sorted(LibrarySort::Manual),
        ["zeta", "Yak", "beta", "Alpha", "gamma", "delta"]
    );
}

/// **A folder on disk sorts by size**, largest first; its folders, which
/// have none, stay first and by name.
#[test]
fn a_folder_on_disk_sorts_by_size_largest_first() {
    let sized = |name: &str, bytes: u64| {
        let mut item = disk_item(name, KIND_FILE, false, DiskPreview::Icon);
        item.disk.as_mut().unwrap().bytes = bytes;
        item
    };
    let mut page = disk_page_with(vec![
        sized("small.bin", 10),
        disk_item("src", KIND_FOLDER, false, DiskPreview::Icon),
        sized("big.bin", 9_000),
        disk_item("docs", KIND_FOLDER, false, DiskPreview::Icon),
        sized("mid.bin", 500),
    ]);
    page.set_view(
        choice(LibraryLayout::Grid, LibrarySort::Size),
        &[LibrarySort::Modified, LibrarySort::Name, LibrarySort::Size],
    );
    assert_eq!(
        shown_titles(&page),
        ["docs", "src", "big.bin", "mid.bin", "small.bin"]
    );
}

/// **The keyboard stays on its item when the order changes**, and a new
/// order starts at the top.
#[test]
fn the_keyboard_stays_on_its_item_when_the_order_changes() {
    let mut page = page_with(vec![
        item("beta", KIND_DOCUMENT),
        item("Alpha", KIND_DOCUMENT),
    ]);
    page.focus = Some(0);
    page.scroll = 240.0;
    assert!(page.set_view(choice(LibraryLayout::Grid, LibrarySort::Name), KORU_SORTS));
    assert_eq!(shown_titles(&page), ["Alpha", "beta"]);
    assert_eq!(page.focus, Some(1), "still on beta");
    assert_eq!(page.scroll, 0.0);
    assert!(
        !page.set_view(choice(LibraryLayout::Grid, LibrarySort::Name), KORU_SORTS),
        "the same view twice is no change"
    );
}

/// **The arrows read the shelf and the cards as one grid**: down from the
/// shelf's last row lands on the cards in the same column, up from the
/// first row of cards on the shelf, and the ends stop rather than wrap.
#[test]
fn the_arrows_cross_between_the_shelf_and_the_cards() {
    // Five folders and seven cards, three across:
    //   shelf  [0 1 2] [3 4]      cards  [5 6 7] [8 9 10] [11]
    let step = |from, by| order::step(from, by, 5, 12, 3);
    assert_eq!(step(0, Step::Down), 3);
    assert_eq!(step(2, Step::Down), 4, "no tile under it: the row's last");
    assert_eq!(step(3, Step::Down), 5);
    assert_eq!(step(4, Step::Down), 6);
    assert_eq!(step(5, Step::Up), 3);
    assert_eq!(step(6, Step::Up), 4);
    assert_eq!(step(7, Step::Up), 4, "no tile above it: the row's last");
    assert_eq!(step(8, Step::Up), 5);
    assert_eq!(step(8, Step::Down), 11);
    assert_eq!(step(9, Step::Down), 11, "a short last row: its last card");
    assert_eq!(step(11, Step::Down), 11);
    assert_eq!(step(0, Step::Up), 0);
    assert_eq!(step(4, Step::Next), 5);
    assert_eq!(step(5, Step::Previous), 4);
    assert_eq!(step(11, Step::Next), 11);
    assert_eq!(step(0, Step::Previous), 0);
    // Only folders, only cards, nothing at all.
    assert_eq!(order::step(4, Step::Down, 5, 5, 3), 4);
    assert_eq!(order::step(1, Step::Up, 0, 5, 3), 1);
    assert_eq!(order::step(0, Step::Down, 0, 0, 3), 0);
}

/// **The list is one row an item, folders first**, as wide as the page. A
/// row opens as its card does, its `…` asks for the menu a right-click
/// does, every arrow is one row, and no preview is asked for.
#[test]
fn the_list_is_one_row_an_item_and_its_dots_ask_for_the_menu() {
    let docs = folder("docs");
    let notes = item("Notes", KIND_DOCUMENT);
    let map = item("map.png", KIND_FILE);
    let mut page = page_with(vec![notes.clone(), docs.clone(), map.clone()]);
    assert!(page.set_view(choice(LibraryLayout::List, LibrarySort::Manual), KORU_SORTS));
    laid_out(&mut page);
    let d = rect_of(&page, LibraryPage::card_key(&docs));
    let n = rect_of(&page, LibraryPage::card_key(&notes));
    let m = rect_of(&page, LibraryPage::card_key(&map));
    assert_eq!(d.h, parts::ROW_H);
    assert!(d.y < n.y && n.y < m.y, "folders first, then as arranged");
    assert!(
        (d.w - (900.0 - 2.0 * PAGE_PAD_W)).abs() < 0.5,
        "edge to edge"
    );
    assert!(page.in_view().is_empty(), "a row draws no preview");

    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
    let (x, y) = centre(n);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), Some(Request::Open(notes.clone())));

    // The `…` at the row's end, which lights under the pointer.
    let (x, y) = centre(parts::row_more_rect(m));
    assert!(page.mouse_move(x, y));
    assert!(page.more_hot);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), Some(Request::Menu(map.clone())));
    assert!(
        !page.mouse_double_click(&ws, x, y),
        "the menu, not the file"
    );
    assert_eq!(page.take_request(), None);

    // The rename field goes over the name, inside the row.
    let label = page.card_label_rect(map.id).expect("on screen");
    assert!(label.x > m.x && label.x + label.w < m.x + m.w);

    page.focus = Some(0);
    for (key, lands) in [
        (NamedKey::ArrowDown, 1),
        (NamedKey::ArrowRight, 2),
        (NamedKey::ArrowDown, 2),
        (NamedKey::ArrowUp, 1),
        (NamedKey::ArrowLeft, 0),
    ] {
        page.key(&mut ws, &Key::Named(key), None, ModifiersState::empty());
        assert_eq!(page.focus, Some(lands), "{key:?}");
    }
}

/// **A list of thousands builds a screenful of rows.**
#[test]
fn a_large_folder_as_a_list_builds_only_the_rows_in_view() {
    let items: Vec<Item> = (0..2_500)
        .map(|i| item(&format!("P{i}"), KIND_DOCUMENT))
        .collect();
    let mut page = page_with(items.clone());
    page.set_view(choice(LibraryLayout::List, LibrarySort::Manual), KORU_SORTS);
    laid_out(&mut page);
    let frame = page.frame.as_ref().unwrap();
    let built = items
        .iter()
        .filter(|item| frame.node(LibraryPage::card_key(item)).is_some())
        .count();
    assert!(built > 0);
    assert!(built <= 60, "{built} rows built of 2,500");
}

/// **The header's two controls ask; the page does not change itself.** The
/// view button asks for the other view, the sort field opens the list of
/// what this folder offers, and a choice comes back as a request the
/// container remembers. A page nobody has told what its folder offers
/// draws neither.
#[test]
fn the_header_asks_for_the_other_view_and_for_a_sort() {
    let mut page = page_with(vec![item("Notes", KIND_DOCUMENT)]);
    laid_out(&mut page);
    assert!(page.frame.as_ref().unwrap().node(SORT_KEY).is_none());
    assert!(page.frame.as_ref().unwrap().node(VIEW_KEY).is_none());

    let grid = choice(LibraryLayout::Grid, LibrarySort::Manual);
    assert!(page.set_view(grid, KORU_SORTS));
    laid_out(&mut page);
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();

    let (x, y) = centre(rect_of(&page, VIEW_KEY));
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(
        page.take_request(),
        Some(Request::View(choice(
            LibraryLayout::List,
            LibrarySort::Manual
        )))
    );
    assert_eq!(page.view(), grid, "the container decides");

    // The list opens on the sort in force; the arrows and Enter choose.
    let (sx, sy) = centre(rect_of(&page, SORT_KEY));
    assert!(page.mouse_down(&mut ws, sx, sy, false));
    assert_eq!(page.take_request(), None);
    assert_eq!(page.menu.as_ref().and_then(|menu| menu.hover), Some(3));
    page.key(
        &mut ws,
        &Key::Named(NamedKey::ArrowUp),
        None,
        ModifiersState::empty(),
    );
    page.key(
        &mut ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    assert!(page.menu.is_none());
    assert_eq!(
        page.take_request(),
        Some(Request::View(choice(
            LibraryLayout::Grid,
            LibrarySort::Name
        )))
    );

    // A press on a row of the list chooses it...
    assert!(page.mouse_down(&mut ws, sx, sy, false));
    let row = page.menu.as_ref().unwrap().item_rect(page.viewport, 0);
    let (x, y) = centre(row);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(
        page.take_request(),
        Some(Request::View(choice(
            LibraryLayout::Grid,
            LibrarySort::Opened
        )))
    );
    // ...the sort already in force asks for nothing, and a press anywhere
    // else only closes the list.
    assert!(page.mouse_down(&mut ws, sx, sy, false));
    let row = page.menu.as_ref().unwrap().item_rect(page.viewport, 3);
    let (x, y) = centre(row);
    assert!(page.mouse_down(&mut ws, x, y, false));
    assert_eq!(page.take_request(), None);
    assert!(page.mouse_down(&mut ws, sx, sy, false));
    assert!(page.mouse_down(&mut ws, 8.0, 590.0, false));
    assert!(page.menu.is_none());
    assert_eq!(page.take_request(), None);
}

/// **A date is how long ago for a month, then the day itself**, with its
/// year once that is not this one.
#[test]
fn a_rows_date_is_relative_for_a_month_and_a_day_after() {
    let lang = Lang::En;
    let day = 24 * 60 * 60 * 1000_i64;
    // Mid-month, mid-year instants, so no time zone moves the day's month.
    let now = 1_781_524_800_000_i64; // 2026-06-15 12:00 UTC
    assert_eq!(
        when_text(lang, now - 2 * day, now),
        koru_i18n::time::relative_long(lang, now - 2 * day, now)
    );
    let this_year = when_text(lang, now - 60 * day, now);
    assert!(!this_year.contains("2026"), "{this_year}");
    let last_year = when_text(lang, now - 365 * day, now);
    assert!(last_year.contains("2025"), "{last_year}");
}

/// **An empty Home hides sort/view controls and shows the quiet drop-zone
/// placeholder** with its starter actions: Create a document, Create a
/// folder, Map a drive folder (when available) and Import from….
#[test]
fn empty_home_shows_placeholder_and_emits_starter_requests() {
    let mut page = LibraryPage::home();
    page.set_contents("Personal".into(), "Personal".into(), Vec::new(), Vec::new());
    page.set_view(choice(LibraryLayout::Grid, LibrarySort::Manual), KORU_SORTS);
    assert!(page.set_can_map_folder(true));
    page.set_viewport(960.0, 640.0);
    laid_out(&mut page);

    let frame = page.frame.as_ref().unwrap();
    assert!(
        frame.node(SORT_KEY).is_none() && frame.node(VIEW_KEY).is_none(),
        "empty workspace hides sort and view header controls"
    );
    assert!(frame.rect_of("Library empty box").is_some());

    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
    for (key, expected) in [
        (EMPTY_DOC_KEY, Request::CreateDocument),
        (EMPTY_FOLDER_KEY, Request::CreateFolder),
        (EMPTY_MAP_KEY, Request::MapDriveFolder),
    ] {
        let (x, y) = centre(rect_of(&page, key));
        assert!(page.mouse_down(&mut ws, x, y, false));
        assert_eq!(page.take_request(), Some(expected));
    }

    let import_rect = rect_of(&page, EMPTY_IMPORT_KEY);
    let (ix, iy) = centre(import_rect);
    assert!(page.mouse_down(&mut ws, ix, iy, false));
    assert_eq!(
        page.take_request(),
        Some(Request::Import {
            at: (import_rect.x, import_rect.y + import_rect.h + 4.0)
        })
    );
}

/// **Empty subfolders and disk folders keep the standard folder view**:
/// sort/view header controls stay visible and the workspace empty-state box
/// does not appear inside ordinary folders.
#[test]
fn empty_subfolder_and_disk_folder_keep_standard_folder_view() {
    let mut sub = page_with(Vec::new());
    sub.set_view(choice(LibraryLayout::Grid, LibrarySort::Manual), KORU_SORTS);
    assert!(
        !sub.set_can_map_folder(true),
        "only Home maps drive folders"
    );
    laid_out(&mut sub);
    let frame = sub.frame.as_ref().unwrap();
    assert!(frame.node(SORT_KEY).is_some() && frame.node(VIEW_KEY).is_some());
    assert!(frame.rect_of("Library empty box").is_none());
    assert!(frame.node(EMPTY_DOC_KEY).is_none());
    assert!(frame.node(EMPTY_FOLDER_KEY).is_none());
    assert!(frame.node(EMPTY_MAP_KEY).is_none());
    assert!(frame.node(EMPTY_IMPORT_KEY).is_none());

    let mut disk = disk_page_with(Vec::new());
    disk.set_view(choice(LibraryLayout::Grid, LibrarySort::Name), KORU_SORTS);
    disk.set_listed();
    laid_out(&mut disk);
    let frame = disk.frame.as_ref().unwrap();
    assert!(frame.node(SORT_KEY).is_some() && frame.node(VIEW_KEY).is_some());
    assert!(frame.rect_of("Library empty box").is_none());
    assert!(frame.node(EMPTY_DOC_KEY).is_none());
    assert!(frame.node(EMPTY_FOLDER_KEY).is_none());
    assert!(frame.node(EMPTY_MAP_KEY).is_none());
    assert!(frame.node(EMPTY_IMPORT_KEY).is_none());
}
