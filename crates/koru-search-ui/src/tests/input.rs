// SPDX-License-Identifier: MPL-2.0

//! Keys, presses and dictation.

use super::*;
use crate::view::Press;

#[test]
fn escape_closes_a_menu_before_clearing_the_query() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "launch");
    surface.menu = SearchMenu::Sort;
    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty(),));
    assert_eq!(surface.menu, SearchMenu::None);
    assert_eq!(surface.query.raw_text(), "launch");
}

#[test]
fn one_click_requests_the_selected_result() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    let mut result = hit(profile, workspace, &node);
    result.spans = vec![koru_store_wire::search::MatchSpan { start: 0, end: 9 }];
    surface.page.hits = vec![result];

    let (x, y) = middle_of(&mut surface, Press::Stop(Stop::Hit(0)));
    assert!(surface.mouse_down(x, y, false));
    assert!(matches!(
        surface.take_target(),
        Some(Target::Store {
            profile: requested_profile,
            workspace: requested_workspace,
            document: Some(_),
            node: Some(requested_node),
            trashed: false,
            match_text: Some(requested_match),
            disposition: Disposition::CurrentWindow,
        }) if requested_profile == profile
            && requested_workspace == workspace
            && requested_node == node
            && requested_match == "Shortcuts"
    ));
}

#[test]
fn control_click_requests_a_new_window() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &node)];

    let (x, y) = middle_of(&mut surface, Press::Stop(Stop::Hit(0)));
    assert!(surface.mouse_down(x, y, true));
    assert!(matches!(
        surface.take_target(),
        Some(Target::Store {
            disposition: Disposition::NewWindow,
            ..
        })
    ));
}

#[test]
fn enter_preserves_the_query_and_requests_the_current_window() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &node)];

    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty(),));
    assert_eq!(surface.query.raw_text(), "shortcuts");
    assert!(matches!(
        surface.take_target(),
        Some(Target::Store {
            disposition: Disposition::CurrentWindow,
            ..
        })
    ));
}

#[test]
fn control_enter_preserves_the_query_and_requests_a_new_window() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &node)];

    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::CONTROL,));
    assert_eq!(surface.query.raw_text(), "shortcuts");
    assert!(matches!(
        surface.take_target(),
        Some(Target::Store {
            disposition: Disposition::NewWindow,
            ..
        })
    ));
}

#[test]
fn shift_enter_opens_in_the_current_window() {
    // New-window is Ctrl/Cmd only. Shift+Enter used to mean the same as
    // Ctrl+Enter and made ordinary Enter-with-shift look like a pop-out.
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &node)];

    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::SHIFT,));
    assert!(matches!(
        surface.take_target(),
        Some(Target::Store {
            disposition: Disposition::CurrentWindow,
            ..
        })
    ));
}

#[test]
fn tab_no_longer_opens_a_preview_panel_or_edits_the_query() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "launch");

    assert!(surface.key(&Key::Named(NamedKey::Tab), None, ModifiersState::empty(),));
    assert_eq!(surface.menu, SearchMenu::None);
    assert_eq!(surface.query.raw_text(), "launch");
}

#[test]
fn shift_left_and_backspace_replace_the_selected_query_text() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "launch");

    surface.key(
        &Key::Named(NamedKey::ArrowLeft),
        None,
        ModifiersState::SHIFT,
    );
    surface.key(
        &Key::Named(NamedKey::Backspace),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(surface.query.raw_text(), "launc");
}

#[test]
fn control_backspace_deletes_a_word_from_the_search_input() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "hello someone");

    surface.key(
        &Key::Named(NamedKey::Backspace),
        None,
        ModifiersState::CONTROL,
    );

    assert_eq!(surface.query.value(), "hello");
}

#[test]
fn control_character_backspace_is_recovered_by_the_search_surface() {
    for raw in ["\u{8}", "\u{7f}"] {
        let mut surface = LauncherSurface::new();
        set_query(&mut surface, "hello someone");

        surface.key(
            &Key::Character(raw.into()),
            Some(raw),
            ModifiersState::CONTROL,
        );

        assert_eq!(surface.query.value(), "hello", "raw key {raw:?}");
    }
}

#[test]
fn shell_normalized_backspace_does_not_decode_its_retained_text_as_ctrl_h() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "hello world");

    // This is the exact Windows shape observed with KORU_INPUT_DEBUG: the
    // shell has repaired the logical key, while winit retains U+0008 in
    // `KeyEvent::text`.
    surface.key(
        &Key::Named(NamedKey::Backspace),
        Some("\u{8}"),
        ModifiersState::CONTROL,
    );

    assert_eq!(surface.query.value(), "hello");
}

#[test]
fn removed_overflow_shortcuts_leave_search_and_filters_in_place() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "hello");
    for (key, mods) in [
        (",", ModifiersState::CONTROL),
        ("h", ModifiersState::CONTROL),
        ("f", ModifiersState::CONTROL | ModifiersState::SHIFT),
        ("/", ModifiersState::CONTROL),
    ] {
        surface.key(&Key::Character(key.into()), None, mods);
        assert_eq!(surface.menu, SearchMenu::None);
        assert_eq!(surface.query.raw_text(), "hello");
    }
}

#[test]
fn a_dictated_query_stays_provisional_then_refreshes_on_commit() {
    let (reader, _responses, requests) = SearchReader::test_pair();
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.reader = Some(reader);
    surface.pending_read = None;
    surface.pending_replace = None;
    with_catalog(&mut surface, profile, workspace);

    assert!(surface.begin_dictation());
    surface.update_dictation("release");
    surface.update_dictation("release plan");
    assert_eq!(surface.query.raw_text(), "", "partials are not queries");
    assert!(requests.try_recv().is_err(), "partials did not search");

    surface.commit_dictation("release plan");
    assert_eq!(surface.query.raw_text(), "release plan");
    let request = requests.recv().expect("the final query refreshed results");
    let SearchReadKind::FederatedPage { query, .. } = request.into_kind() else {
        panic!("global search must issue a federated page")
    };
    assert_eq!(query.text, "release plan");
}
