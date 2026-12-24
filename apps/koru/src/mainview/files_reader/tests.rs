// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_store_wire::reader::InstalledReader;
use koru_workspace_host::View;

/// **The reader's settings left the right-click menu** for the column `…`
/// (the user, 2026-12-03): the menu is the `+` menu's rows, and the reader's
/// answer keeps them — adding only *Rescan all files* while it is on.
#[test]
fn the_library_background_menu_keeps_its_rows_when_the_reader_answers() {
    let (mut view, _) = crate::mainview::harness::container();
    view.explore.show_library();
    view.open_library_menu((100.0, 100.0));
    let opened = view.menu.as_ref().unwrap().items().to_vec();
    assert!(opened.contains(&MenuAction::LibraryAddDocument));
    view.set_files_reader_state(ReaderState::default());
    assert_eq!(view.menu.as_ref().unwrap().items(), opened.as_slice());
    view.menu = None;
    assert!(!view.set_files_reader_state(ReaderState::default()));
    assert!(view.menu.is_none(), "a dismissed menu is not reopened");
}

/// The column `…`'s *OCR settings* opens the reader's page.
#[test]
fn the_column_ocr_settings_row_opens_the_readers_page() {
    let (mut view, workspace) = crate::mainview::harness::container();
    while View::take_pane_request(&mut view).is_some() {}
    assert!(view.apply(&workspace.ws, crate::panes::Outcome::OcrSettings));
    let TabView::Settings(settings) = &view.tabs().active_tab().view else {
        panic!("settings");
    };
    assert_eq!(settings.page(), koru_settings_ui::PageId::Editor);
    assert!(
        View::take_pane_request(&mut view).is_none(),
        "navigation never installs"
    );
}

#[test]
fn files_ocr_rescan_menu_captures_workspace_and_requires_enabled_reader() {
    let (mut view, _) = crate::mainview::harness::container();
    let workspace = view.current_workspace().unwrap();
    view.explore.show_library();
    view.open_library_menu((100.0, 100.0));
    view.set_files_reader_state(ReaderState {
        installed: Some(InstalledReader {
            model: "test".into(),
            version: "1".into(),
            download_bytes: 1,
            licence: "test".into(),
            attribution: "test".into(),
        }),
        ..ReaderState::default()
    });
    let menu = view.menu.as_ref().unwrap();
    assert!(menu.items().contains(&MenuAction::RescanAllFiles));
    assert!(
        menu.items()
            .iter()
            .zip(view.enabled_items(menu))
            .all(|(action, enabled)| enabled || *action == MenuAction::Divider)
    );
    assert!(
        !view
            .files_reader
            .menu_items(false)
            .contains(&MenuAction::RescanAllFiles)
    );
    while View::take_pane_request(&mut view).is_some() {}
    assert!(view.run_menu_action(MenuSubject::NewTab, MenuAction::RescanAllFiles));
    let request = View::take_pane_request(&mut view);
    view.set_pane_context(
        Vec::new(),
        koru_core::ProfileId::new(),
        Vec::new(),
        Some(koru_core::WorkspaceId::new()),
    );
    assert_eq!(
        request,
        Some(koru_workspace_host::PaneRequest::RescanWorkspaceFiles(
            workspace
        ))
    );
    view.set_files_reader_state(ReaderState::default());
    assert!(
        !view
            .files_reader
            .menu_items(true)
            .contains(&MenuAction::RescanAllFiles)
    );
}
