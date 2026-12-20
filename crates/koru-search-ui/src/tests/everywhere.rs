// SPDX-License-Identifier: MPL-2.0

//! The Launcher over the whole screen, with no window of Koru's behind it.

use super::*;
use crate::view::Press;

/// One over the screen, whose profile has two workspaces and one put away.
pub(crate) fn everywhere() -> (LauncherSurface, [WorkspaceId; 3]) {
    let mut surface = LauncherSurface::new();
    surface.host_everywhere();
    surface.set_new_defaults(Some(NewDefaults {
        task_list: "Inbox".into(),
        shell: "PowerShell".into(),
        agent_terminal: Some("Claude".into()),
    }));
    surface.set_viewport(760.0, 560.0);
    let profile = ProfileId::new();
    let ids = [WorkspaceId::new(), WorkspaceId::new(), WorkspaceId::new()];
    surface.catalog = Catalog::for_test_with_lifecycle(
        vec![
            (ids[0], "Work".into(), profile, false, false),
            (ids[1], "Personal".into(), profile, false, false),
            (ids[2], "Archive".into(), profile, true, false),
        ],
        vec![(profile, "Steven".into())],
    );
    surface.selected_profile = Some(profile);
    (surface, ids)
}

fn destination(surface: &LauncherSurface) -> Option<WorkspaceId> {
    surface.destination().map(|(_, workspace)| workspace)
}

#[test]
fn it_lists_what_was_opened_in_every_workspace() {
    let (mut surface, ids) = everywhere();
    assert!(surface.wants_recents());
    surface.recents = Some(vec![
        a_recent(RecentKind::Document, Some(ids[0]), "Plan"),
        a_recent(RecentKind::Document, Some(ids[1]), "Trip"),
    ]);

    let shown = surface.shown_recents();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].place, "Personal \u{b7} Document");
    assert!(is_drawn(&mut surface, Press::ClearRecent));
    assert!(is_drawn(
        &mut surface,
        Press::Stop(Stop::New(NewItem::Shell))
    ));
}

/// There is nothing to open beside, so the split chord opens.
#[test]
fn shift_enter_opens_and_ctrl_enter_takes_a_window() {
    for (mods, expected) in [
        (ModifiersState::empty(), Disposition::CurrentWindow),
        (ModifiersState::SHIFT, Disposition::CurrentWindow),
        (ModifiersState::CONTROL, Disposition::NewWindow),
    ] {
        let (mut surface, ids) = everywhere();
        surface.recents = Some(vec![a_recent(RecentKind::Document, Some(ids[0]), "Plan")]);
        surface.select(Stop::Recent(0));
        surface.key(&Key::Named(NamedKey::Enter), None, mods);
        let Some(LauncherAction::Recent { disposition, .. }) = surface.take_action() else {
            panic!("the recent document was not opened");
        };
        assert_eq!(disposition, expected);
    }
}

#[test]
fn new_things_go_to_the_first_preferred_workspace_that_is_still_open() {
    let (mut surface, ids) = everywhere();
    // Nothing preferred: the first by name.
    assert_eq!(destination(&surface), Some(ids[1]));
    // Put away, unknown, then one that is there.
    surface.set_destinations(vec![ids[2], WorkspaceId::new(), ids[0]]);
    assert_eq!(destination(&surface), Some(ids[0]));
}

#[test]
fn the_footer_says_where_new_things_go_and_lets_another_be_chosen() {
    let (mut surface, ids) = everywhere();
    surface.set_destinations(vec![ids[0]]);
    let (x, y) = middle_of(&mut surface, Press::Destination);
    assert!(surface.mouse_down(x, y, false));
    assert_eq!(
        surface.popover_mode(),
        Some(PopoverMode::DestinationWorkspace)
    );
    // Personal is above Work, where the keyboard starts.
    press(&mut surface, NamedKey::ArrowUp);
    press(&mut surface, NamedKey::Enter);
    assert_eq!(surface.popover_mode(), None);
    assert_eq!(destination(&surface), Some(ids[1]));
    assert!(matches!(
        surface.take_action(),
        Some(LauncherAction::Destination { workspace, .. }) if workspace == ids[1]
    ));
}

#[test]
fn a_window_has_its_own_workspace_and_asks_for_none() {
    for frame in [LauncherFrame::NewTab, LauncherFrame::Compact] {
        let mut surface = in_app(frame);
        with_catalog(&mut surface, ProfileId::new(), WorkspaceId::new());
        set_query(&mut surface, "plan");
        assert_eq!(surface.destination(), None);
        assert!(!is_drawn(&mut surface, Press::Destination));
    }
}

#[test]
fn with_no_profile_there_is_a_notice_and_one_thing_to_do() {
    let (mut surface, _) = everywhere();
    surface.catalog = Catalog::for_test(Vec::new(), Vec::new());
    surface.selected_profile = None;

    assert!(is_drawn(&mut surface, Press::SetUp));
    assert!(!is_drawn(
        &mut surface,
        Press::Stop(Stop::New(NewItem::Chat))
    ));
    assert!(!chord(&mut surface, "d") || surface.take_action().is_none());
    press(&mut surface, NamedKey::Enter);
    assert_eq!(surface.take_action(), Some(LauncherAction::SetUp));

    // Not said before it is known.
    let (mut surface, _) = everywhere();
    surface.catalog = Catalog::default();
    assert!(!is_drawn(&mut surface, Press::SetUp));
}
