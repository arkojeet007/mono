// SPDX-License-Identifier: MPL-2.0

//! **An external folder is a row like any other** (the user's 2026-12-02
//! note): its rows sit in the Library's one tree, after the workspace's own,
//! and answer the window rather than the manifest.

use super::*;
use crate::panes::directory_tree::{Action, Row as DirRow};
use koru_api_client::directory_roots::{DirectoryEntryKind, DirectoryPath, DirectoryTarget};

fn area() -> Rect {
    Rect::new(0.0, theme::CAPTION_H, theme::SIDEBAR_W, 600.0)
}

fn entry(path: &str, depth: usize, kind: DirectoryEntryKind) -> DirRow {
    DirRow {
        target: DirectoryTarget {
            root: koru_store_core::ids::DirectoryRootId::from_uuid(uuid::Uuid::nil()),
            relative: DirectoryPath::from_path(std::path::Path::new(path)),
        },
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        depth,
        kind,
        expanded: depth == 0,
        available: true,
    }
}

fn page(title: &str) -> ExploreEntry {
    ExploreEntry {
        id: DocumentId::new(),
        parent: None,
        ordinal: 0,
        title: title.to_owned(),
        kind: KIND_DOCUMENT.to_owned(),
        mime: None,
        note: None,
        trashed_at: None,
        trashed_by: None,
    }
}

fn library() -> ExploreView {
    let mut view = ExploreView::new();
    view.rebuild_from_entries(&[page("Welcome"), page("Packing list")]);
    view.set_directory_rows(vec![
        entry("", 0, DirectoryEntryKind::Directory),
        entry("architecture", 1, DirectoryEntryKind::Directory),
        entry("README.md", 1, DirectoryEntryKind::File),
    ]);
    view
}

fn labels(view: &ExploreView) -> Vec<&str> {
    view.rows.iter().map(|row| row.label.as_str()).collect()
}

/// The attached folder and its listing follow the workspace's own rows, at
/// their own depths, with a chevron on the folders — and they survive the
/// manifest's next rebuild.
#[test]
fn an_attached_folder_is_rows_of_the_same_tree() {
    let mut view = library();
    assert_eq!(
        labels(&view),
        ["Welcome", "Packing list", "", "architecture", "README.md"]
    );
    assert_eq!(view.rows[3].depth, 1);
    assert!(view.rows[2].has_children && view.rows[2].expanded);
    assert_eq!(view.rows[4].kind, Kind::File);
    view.rebuild_from_entries(&[page("Welcome")]);
    assert_eq!(labels(&view), ["Welcome", "", "architecture", "README.md"]);
    assert!(view.directory_row(view.rows[1].node).is_some());
    assert!(view.directory_row(view.rows[0].node).is_none());
}

/// A press does what the entry is — a folder shows its page, its chevron
/// alone opens and shuts it, a text file opens in the tab in front — and
/// seeds no drag and joins no selection.
#[test]
fn a_press_on_an_external_row_is_the_windows_to_act_on() {
    let mut view = library();
    let a = area();
    let folder = view.row_band(a, 3);
    let architecture = entry("architecture", 1, DirectoryEntryKind::Directory).target;
    let outcome = view.mouse_down(a, (1200.0, 800.0), folder.x + 60.0, folder.y + 4.0, false);
    assert!(matches!(
        outcome,
        Outcome::Directory(Action::OpenFolder(target)) if target == architecture
    ));
    // **The chevron opens and shuts the folder and shows nothing** (the
    // user, 2026-12-20), as a Koru folder's does.
    let caret = view.row_parts(&view.rows[3].clone(), folder).caret;
    assert!(caret.w > 0.0, "a folder has a chevron");
    let outcome = view.mouse_down(
        a,
        (1200.0, 800.0),
        caret.x + caret.w / 2.0,
        caret.y + caret.h / 2.0,
        false,
    );
    assert!(matches!(
        outcome,
        Outcome::Directory(Action::Toggle(target)) if target == architecture
    ));
    assert!(view.drag.is_none());
    assert!(view.selection.is_empty());
    let file = view.row_band(a, 4);
    let outcome = view.mouse_down(a, (1200.0, 800.0), file.x + 60.0, file.y + 4.0, false);
    assert!(
        matches!(outcome, Outcome::Directory(Action::OpenHere(_))),
        "a click opens a text file in front"
    );
    assert_eq!(view.focused_directory_row().unwrap().name, "README.md");
    let outcome = view.mouse_double_click(a, (1200.0, 800.0), file.x + 60.0, file.y + 4.0);
    assert!(matches!(outcome, Outcome::Directory(Action::OpenHere(_))));
    let outcome = view.mouse_double_click(a, (1200.0, 800.0), folder.x + 60.0, folder.y + 4.0);
    assert!(
        matches!(outcome, Outcome::Consumed),
        "a folder answered each press already"
    );
}

/// With the keyboard on an external row nothing may treat it as a document,
/// and its keys open, shut and step out of the folder on disk.
#[test]
fn the_keyboard_on_an_external_row_is_never_on_a_document() {
    let mut view = library();
    let a = area();
    assert!(view.reveal_directory(a, &entry("README.md", 1, DirectoryEntryKind::File).target));
    assert!(view.focused().is_none());
    assert_eq!(view.focused_directory_row().unwrap().name, "README.md");
    assert!(matches!(
        view.nav_key(
            a,
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter)
        ),
        Some(Outcome::Directory(Action::Open(_)))
    ));
    view.nav_key(
        a,
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowLeft),
    );
    assert_eq!(
        view.focused_directory_row().unwrap().depth,
        0,
        "Left steps to the folder"
    );
    assert!(matches!(
        view.nav_key(
            a,
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowLeft)
        ),
        Some(Outcome::Directory(Action::Toggle(_)))
    ));
    assert!(matches!(
        view.focused_directory_menu(a),
        Some(Action::RootMenu(..))
    ));
}

/// A page dragged down past the workspace's rows lands after them, never in
/// or among the folder on disk — and an external row takes no `+`.
#[test]
fn nothing_is_dropped_among_external_rows() {
    let view = library();
    let a = area();
    let below = view.row_band(a, 3);
    let target = view
        .drop_target_for(&HashSet::new(), below.y + below.h * 0.5, 0.0, a)
        .unwrap();
    assert!(match target {
        DropTarget::Library => true,
        DropTarget::Row { node, .. } => view.directory_row(node).is_none(),
    });
    let folder = &view.rows[2];
    assert_eq!(view.row_parts(folder, view.row_band(a, 2)).plus.w, 0.0);
}
