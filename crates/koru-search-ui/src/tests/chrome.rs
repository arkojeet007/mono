// SPDX-License-Identifier: MPL-2.0

//! The search box, sorting, the footer and the warning.

use super::*;
use crate::elements::{BODY_KEY, QUERY_KEY, SORT_KEY};
use crate::menus::SORTS;

#[test]
fn the_search_bar_holds_the_glass_the_field_and_the_sort_on_one_line() {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);

    let frame = &surface.lay_out().frame;
    let icon = frame.rect_of("Search icon").unwrap();
    let field = frame.node(QUERY_KEY).unwrap().rect;
    let sort = frame.node(SORT_KEY).unwrap().rect;
    assert_eq!((icon.x, icon.w), (16.0, 16.0));
    assert_eq!(field.x, icon.x + icon.w, "the field's own inset is the gap");
    assert_eq!(
        field.h, HEADER_H,
        "the whole height of the bar is the field"
    );
    assert_eq!(field.x + field.w, sort.x);
    assert_eq!(600.0 - (sort.x + sort.w), 10.0);
    for control in [icon, sort] {
        assert_eq!(control.y + control.h * 0.5, HEADER_H * 0.5);
    }
}

/// The workspaces filter is the footer's scope chip now: nothing sits
/// between the query and the results, and the chip is at the bottom left.
#[test]
fn the_scope_chip_is_at_the_footers_left_and_takes_no_row_of_its_own() {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);

    let chip = surface.scope_chip_rect();
    assert!(chip.y >= 400.0 - FOOTER_H);
    assert!(chip.y + chip.h <= 400.0);
    let body = surface.rect_of(BODY_KEY);
    assert_eq!(body.y, HEADER_H + 1.0, "a hairline under the search bar");

    // Widened or not, it is in the one place: pressing it changes its words
    // and moves nothing.
    surface.scope = SearchScope::Workspace {
        profile: ProfileId::new(),
        workspace: WorkspaceId::new(),
        name: "Koru".into(),
    };
    surface.lay_out();
    assert_eq!(surface.scope_chip_rect().x, chip.x);
}

#[test]
fn global_profile_control_is_anchored_in_the_footer() {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);

    let profile = surface.profiles_chip_rect();
    assert!(profile.y >= surface.viewport.1 - FOOTER_H);
    assert!(profile.y + profile.h <= surface.viewport.1);
}

#[test]
#[ignore = "profile selection is off for now (PROFILE_PICKER)"]
fn footer_profile_control_opens_the_shared_picker_above_results() {
    let profile = ProfileId::new();
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);
    surface.catalog = Catalog::for_test(Vec::new(), vec![(profile, "Steven".into())]);
    surface.selected_profile = Some(profile);

    let control = surface.profiles_chip_rect();
    assert!(surface.mouse_down(
        control.x + control.w * 0.5,
        control.y + control.h * 0.5,
        false,
    ));
    assert_eq!(surface.menu, SearchMenu::Profiles);

    let picker = surface.popover().expect("profile picker");
    assert!(picker.rect.y + picker.rect.h <= control.y);
    assert_eq!(
        surface.popover_row_at(
            picker.rect.x + 10.0,
            picker.rect.y + profile_picker::PAD + profile_picker::HEADING_H * 0.5,
        ),
        None,
    );
    let first = profile_picker::row_rect(picker.rect, 0, 0.0);
    assert_eq!(
        surface.popover_row_at(first.x + 10.0, first.y + first.h * 0.5),
        Some(0),
    );
}

#[test]
#[ignore = "profile selection is off for now (PROFILE_PICKER)"]
fn ctrl_alt_p_opens_the_footer_profile_picker() {
    let mut surface = LauncherSurface::new();
    let mods = ModifiersState::CONTROL | ModifiersState::ALT;

    assert!(surface.key(&Key::Character("p".into()), Some("p"), mods));
    assert_eq!(surface.menu, SearchMenu::Profiles);
}

#[test]
fn profile_picker_arrows_move_its_rows_instead_of_search_results() {
    let alpha = ProfileId::new();
    let beta = ProfileId::new();
    let gamma = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.catalog = Catalog::for_test(
        vec![(workspace, "Workspace".into(), alpha)],
        vec![
            (alpha, "Alpha".into()),
            (beta, "Beta".into()),
            (gamma, "Gamma".into()),
        ],
    );
    surface.selected_profile = Some(alpha);
    surface.page.hits = vec![hit(alpha, workspace, &a_node_id()); 3];
    surface.selected = Some(Stop::Hit(1));
    surface.open_menu(SearchMenu::Profiles);

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.menu_selected, Some(1));
    assert_eq!(
        surface.selected_hit(),
        Some(1),
        "the result selection did not move"
    );

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowUp),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.menu_selected, Some(0));
    assert!(surface.key(
        &Key::Named(NamedKey::ArrowUp),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.menu_selected, Some(2), "Up wraps to the last row");

    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty(),));
    assert_eq!(surface.selected_profile, Some(gamma));
    assert_eq!(surface.menu, SearchMenu::None);
}

#[test]
fn a_long_profile_picker_is_capped_at_300() {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 600.0);
    surface.catalog = Catalog::for_test(
        Vec::new(),
        (0..20)
            .map(|index| (ProfileId::new(), format!("Profile {index}")))
            .collect(),
    );
    surface.open_menu(SearchMenu::Profiles);

    assert_eq!(
        surface.popover().expect("profile picker").rect.h,
        profile_picker::MAX_H
    );
}

#[test]
fn ctrl_p_is_not_a_profile_picker_alias() {
    let mut surface = LauncherSurface::new();
    assert!(surface.key(
        &Key::Character("p".into()),
        Some("p"),
        ModifiersState::CONTROL,
    ));
    assert_eq!(surface.menu, SearchMenu::None);
}

#[test]
fn profile_picker_blocks_pointer_state_and_clicks_from_results_beneath_it() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);
    set_query(&mut surface, "result");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &a_node_id()); 10];
    surface.menu = SearchMenu::Profiles;

    let picker = surface.popover().expect("profile picker");
    let x = picker.rect.x + picker.rect.w * 0.5;
    let y = picker.rect.y + picker.rect.h * 0.5;
    surface.lay_out();
    assert!(surface.rect_of(BODY_KEY).contains(x, y));
    surface.hot = surface.target_at(x, y);
    assert!(surface.hot.is_some());

    assert!(surface.mouse_move(x, y));
    assert_eq!(surface.hot, None, "a result still reacted under the picker");

    // Dismissing the picker over a result consumes that same press.
    let dismiss_x = surface.viewport.0 - 4.0;
    let dismiss_y = HEADER_H + 4.0;
    assert!(!picker.rect.contains(dismiss_x, dismiss_y));
    assert!(surface.mouse_down(dismiss_x, dismiss_y, false));
    assert_eq!(surface.menu, SearchMenu::None);
    assert!(surface.take_target().is_none());
}

/// **A surface nobody has touched asks for the most recently modified
/// first**, and asks the *store* for it — the ordering is an `ORDER BY`,
/// not a shuffle of one page, so it holds across the whole result set and
/// not merely the fifty rows already fetched.
#[test]
fn a_fresh_surface_sorts_by_last_modified() {
    let surface = LauncherSurface::new();
    assert_eq!(surface.sort, SearchSort::ObservedModified);
    assert_eq!(surface.search_query(0).sort, SearchSort::ObservedModified);
}

/// The chip names the ordering even at the default, and does not resize
/// the query field beside it when the ordering changes.
#[test]
fn the_sort_chip_names_every_sort_at_one_width() {
    let mut surface = LauncherSurface::new();
    let width = surface.sort_rect().w;
    let query_right = surface.query_rect().x + surface.query_rect().w;
    for (sort, _, chip) in SORTS {
        surface.sort = sort;
        surface.lay_out();
        assert_eq!(sort_glyph(sort), chip);
        assert_eq!(surface.sort_rect().w, width);
        assert_eq!(surface.query_rect().x + surface.query_rect().w, query_right);
    }
}

/// Clicking row *n* chooses the sort row *n* shows. They used to be two
/// hand-written lists in the same file.
#[test]
fn every_sort_row_chooses_the_sort_it_shows() {
    // A fourth variant stops this compiling, which is what stops a sort
    // that has no row and no label from being added silently.
    for sort in [
        SearchSort::Relevance,
        SearchSort::ObservedModified,
        SearchSort::LastUsedWorkspace,
    ] {
        match sort {
            SearchSort::Relevance
            | SearchSort::ObservedModified
            | SearchSort::LastUsedWorkspace => {}
        }
        assert!(SORTS.iter().any(|(listed, ..)| *listed == sort));
    }

    let mut surface = LauncherSurface::new();
    for (row, (sort, label, _)) in SORTS.into_iter().enumerate() {
        surface.open_menu(SearchMenu::Sort);
        assert_eq!(surface.menu_row_count(), SORTS.len());
        surface.activate_popover_row(row);
        assert_eq!(surface.sort, sort, "row {row} is labelled {label:?}");
    }
}

/// The chip and Ctrl+Space are one toggle: this workspace only, every
/// workspace, and back.
#[test]
fn the_scope_chip_and_ctrl_space_toggle_the_scope() {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);
    surface.scope = SearchScope::Workspace {
        profile: ProfileId::new(),
        workspace: WorkspaceId::new(),
        name: "Koru".into(),
    };
    surface.lay_out();
    let chip = surface.scope_chip_rect();
    surface.mouse_down(chip.x + 4.0, chip.y + 4.0, false);
    assert_eq!(surface.scope, SearchScope::Global);
    assert_eq!(surface.menu, SearchMenu::None);

    // Pressed again it narrows back to where it was opened, as
    // Ctrl+Space does.
    surface.lay_out();
    let chip = surface.scope_chip_rect();
    surface.mouse_down(chip.x + 4.0, chip.y + 4.0, false);
    assert!(matches!(surface.scope, SearchScope::Workspace { .. }));
    assert!(surface.key(&Key::Named(NamedKey::Space), None, ModifiersState::CONTROL));
    assert_eq!(surface.scope, SearchScope::Global);
    assert!(surface.key(&Key::Named(NamedKey::Space), None, ModifiersState::CONTROL));
    assert!(matches!(surface.scope, SearchScope::Workspace { .. }));

    // Opened wide, there is nowhere to narrow to: the chip is the filter.
    let mut wide = LauncherSurface::new();
    wide.set_viewport(600.0, 400.0);
    let chip = wide.scope_chip_rect();
    wide.mouse_down(chip.x + 4.0, chip.y + 4.0, false);
    assert_eq!(wide.menu, SearchMenu::Workspaces);
}

#[test]
fn an_availability_warning_reserves_a_banner_and_clears_stale_results() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "roadmap");
    surface.page.hits = vec![hit(ProfileId::new(), WorkspaceId::new(), &a_node_id())];
    surface.lay_out();
    let before = surface.rect_of(BODY_KEY).y;

    assert!(surface.set_availability_warning(Some("Store unavailable".into())));
    assert_eq!(surface.availability_warning(), Some("Store unavailable"));
    surface.lay_out();
    assert_eq!(surface.rect_of(BODY_KEY).y, before + WARNING_H);
    assert!(surface.page.hits.is_empty());
    assert!(!surface.set_availability_warning(Some("Store unavailable".into())));

    assert!(surface.set_availability_warning(None));
    surface.lay_out();
    assert_eq!(surface.rect_of(BODY_KEY).y, before);
}

#[test]
fn store_recovery_does_not_clear_a_hosts_launch_warning() {
    let mut surface = LauncherSurface::new();
    assert!(surface.set_host_warning(Some("Koru app was not found".into())));
    assert!(surface.set_availability_warning(Some("Store unavailable".into())));

    assert!(surface.set_availability_warning(None));
    assert_eq!(surface.host_warning(), Some("Koru app was not found"));
    assert_eq!(surface.warning_message(), Some("Koru app was not found"));
}
