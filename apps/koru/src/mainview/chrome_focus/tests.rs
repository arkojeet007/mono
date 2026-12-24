// SPDX-License-Identifier: MPL-2.0

use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::*;
use crate::mainview::harness::container;
use crate::panes::explore::NavigatorMode;
use koru_keys::PRIMARY_SHIFT;

/// The rail's stops before its views: each workspace square, then the `…`
/// that opens the workspace menu.
fn lead(v: &MainView) -> usize {
    v.explore.apps_rail_rects(v.rail_area()).workspaces.len() + 1
}

fn press(v: &mut MainView, ws: &mut WorkspaceDoc, key: NamedKey) -> bool {
    v.key(ws, &Key::Named(key), None, ModifiersState::empty())
}

/// With the pane open, `F6` walks lane → apps → floor and wraps; with it
/// shut, only the lane is standing, so a second `F6` stays there.
#[test]
fn f6_rotates_over_the_standing_stops_and_wraps() {
    koru_features::testing::with(koru_features::Features::ALL_OFF, || {
        let (mut v, mut workspace) = container();
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(v.chrome_focus, Some(ChromeStop::Lane(LaneControl::Toggle)));
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(
            v.chrome_focus,
            Some(ChromeStop::Lane(LaneControl::Toggle)),
            "the pane is shut: the lane is the only stop"
        );

        assert!(v.key(
            &mut workspace.ws,
            &Key::Character("e".into()),
            Some("e"),
            PRIMARY_SHIFT
        ));
        assert!(v.sidebar.is_open());
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert!(
            matches!(v.chrome_focus, Some(ChromeStop::Apps(_))),
            "{:?}",
            v.chrome_focus
        );
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(
            v.chrome_focus,
            Some(ChromeStop::Lane(LaneControl::Toggle)),
            "wraps"
        );
    });
}

/// The arrows move within a stop; Enter activates; Escape leaves.
#[test]
fn arrows_move_within_a_stop_enter_activates_and_escape_leaves() {
    // The Library and Chats: two apps to move between.
    let two = koru_features::Features {
        ai: true,
        ..koru_features::Features::ALL_OFF
    };
    koru_features::testing::with(two, || {
        let (mut v, mut workspace) = container();
        assert!(v.key(
            &mut workspace.ws,
            &Key::Character("e".into()),
            Some("e"),
            PRIMARY_SHIFT
        ));
        // Lane → apps.
        press(&mut v, &mut workspace.ws, NamedKey::F6);
        press(&mut v, &mut workspace.ws, NamedKey::F6);
        let shown = NavigatorMode::visible();
        let lead = lead(&v);
        // Home leads the row; the Library, the active app, is second.
        let documents = shown
            .iter()
            .position(|m| *m == NavigatorMode::Library)
            .expect("the Library is shown");
        assert_eq!(
            v.chrome_focus,
            Some(ChromeStop::Apps(documents + lead)),
            "lands on the active app"
        );
        assert!(press(&mut v, &mut workspace.ws, NamedKey::ArrowRight));
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(documents + lead + 1)));
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
        assert_eq!(
            v.explore.navigator_mode(),
            shown[documents + 1],
            "Enter shows the app"
        );
        // Past the last app are Help, App settings and the profile square,
        // then it wraps. ↓ walks the rail as → does.
        for _ in 0..shown.len() + lead {
            press(&mut v, &mut workspace.ws, NamedKey::ArrowDown);
        }
        assert_eq!(
            v.chrome_focus,
            Some(ChromeStop::Apps(documents + lead)),
            "wrapped past the foot"
        );
        // The workspace squares lead the rail; Enter on the open one is
        // already answered.
        for _ in 0..documents + lead {
            press(&mut v, &mut workspace.ws, NamedKey::ArrowLeft);
        }
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(0)));
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
        assert!(
            !v.explore.popover_open(),
            "Enter on the open workspace's square opens nothing"
        );
        // The `…` after them opens the menu.
        for _ in 0..lead - 1 {
            press(&mut v, &mut workspace.ws, NamedKey::ArrowRight);
        }
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(lead - 1)));
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
        assert!(v.explore.popover_open(), "Enter on the `…` opens the menu");
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));
        assert!(!v.explore.popover_open(), "Escape shuts the popover first");
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));
        assert_eq!(v.chrome_focus, None, "and then leaves the chrome");
    });
}

/// Enter on the lane's toggle shuts the pane; the lane keeps the keyboard
/// and the stops that went with the pane are gone from the rotation.
#[test]
fn enter_on_the_toggle_shuts_the_pane_and_the_lane_keeps_the_keyboard() {
    koru_features::testing::with(koru_features::Features::ALL_OFF, || {
        let (mut v, mut workspace) = container();
        assert!(v.key(
            &mut workspace.ws,
            &Key::Character("e".into()),
            Some("e"),
            PRIMARY_SHIFT
        ));
        press(&mut v, &mut workspace.ws, NamedKey::F6);
        assert_eq!(v.chrome_focus, Some(ChromeStop::Lane(LaneControl::Toggle)));
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
        assert!(!v.sidebar.is_open());
        assert_eq!(v.chrome_focus, Some(ChromeStop::Lane(LaneControl::Toggle)));
        press(&mut v, &mut workspace.ws, NamedKey::F6);
        assert_eq!(
            v.chrome_focus,
            Some(ChromeStop::Lane(LaneControl::Toggle)),
            "no apps or floor stop while the pane is shut"
        );
        // A press anywhere moves the keyboard.
        v.mouse_down(
            &mut workspace.ws,
            v.viewport.0 * 0.5,
            v.viewport.1 * 0.5,
            false,
        );
        assert_eq!(v.chrome_focus, None);
    });
}

/// **`Ctrl+Shift+↓`/`↑` on a rail view the keyboard is on moves it**, and the
/// keyboard goes with it; at the top there is nowhere to go and the chord is
/// still the view's. The order is what the session saves, and the digits stay
/// with the slots — the user, 2026-11-03: "if I move Chats to first
/// position, it becomes Alt+1".
#[test]
fn the_move_chords_move_the_focused_rail_view_and_the_slots_keep_their_digits() {
    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let (mut v, mut workspace) = container();
        assert!(v.key(
            &mut workspace.ws,
            &Key::Character("e".into()),
            Some("e"),
            PRIMARY_SHIFT
        ));
        // `F6` round to the rail: the bell and the lane come first while
        // reminders are shown.
        for _ in 0..4 {
            if matches!(v.chrome_focus, Some(ChromeStop::Apps(_))) {
                break;
            }
            press(&mut v, &mut workspace.ws, NamedKey::F6);
        }
        let default = NavigatorMode::visible();
        let chats = default.iter().position(|m| *m == NavigatorMode::Chats);
        let chats = chats.expect("Chats is shown");
        let lead = lead(&v);
        // Onto Chats, and up the rail to the top: one place per chord.
        for _ in 0..chats {
            press(&mut v, &mut workspace.ws, NamedKey::ArrowDown);
        }
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(chats + lead)));
        let up = Key::Named(NamedKey::ArrowUp);
        for at in (0..chats).rev() {
            assert!(v.key(&mut workspace.ws, &up, None, PRIMARY_SHIFT));
            assert_eq!(
                v.chrome_focus,
                Some(ChromeStop::Apps(at + lead)),
                "follows it"
            );
        }
        assert_eq!(v.explore.rail_modes()[0], NavigatorMode::Chats);
        assert!(
            v.key(&mut workspace.ws, &up, None, PRIMARY_SHIFT),
            "at the top the chord is still the view's"
        );
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(lead)));
        assert_eq!(v.explore.rail_modes()[0], NavigatorMode::Chats);
        // First in the rail, so `Alt+1` — and the Library, one down, `Alt+2`.
        assert_eq!(
            v.explore.rail_shortcut(NavigatorMode::Chats),
            Some(koru_keys::ShortcutId::ShowRailView1)
        );
        assert_eq!(
            v.explore.rail_shortcut(NavigatorMode::Library),
            Some(koru_keys::ShortcutId::ShowRailView2)
        );
        // The ring stays on Chats while the digits are pressed.
        assert!(alt_digit(&mut v, &mut workspace.ws, "3"));
        assert_eq!(
            v.explore.navigator_mode(),
            NavigatorMode::Tasks,
            "Chats, Library, Tasks: the third slot"
        );
        assert!(alt_digit(&mut v, &mut workspace.ws, "1"));
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Chats);
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(lead)));

        // Down once: Chats under the Library.
        let down = Key::Named(NamedKey::ArrowDown);
        assert!(v.key(&mut workspace.ws, &down, None, PRIMARY_SHIFT));
        assert_eq!(
            &v.explore.rail_modes()[..2],
            &[NavigatorMode::Library, NavigatorMode::Chats]
        );
        assert_eq!(v.chrome_focus, Some(ChromeStop::Apps(1 + lead)));
        // Enter shows the view the ring is on, which is the one that moved.
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Chats);

        let mut settings = koru_workspace_host::Settings::default();
        koru_workspace_host::View::capture(&v, &mut settings);
        assert!(
            settings.rail_order.contains("library,chats,tasks"),
            "{}",
            settings.rail_order
        );

        // The digits stayed with the slots: Chats is second now, so `Alt+2`.
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));
        assert!(alt_digit(&mut v, &mut workspace.ws, "1"));
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Library);
        assert!(alt_digit(&mut v, &mut workspace.ws, "2"));
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Chats);
        assert_eq!(
            v.explore.rail_shortcut(NavigatorMode::Chats),
            Some(koru_keys::ShortcutId::ShowRailView2)
        );
    });
}

fn alt_digit(v: &mut MainView, ws: &mut WorkspaceDoc, digit: &str) -> bool {
    v.key(
        ws,
        &Key::Character(digit.into()),
        Some(digit),
        koru_keys::VIEW,
    )
}

/// **A hidden view takes no slot, so the digits count only what is drawn.**
/// With Tasks and Koru AI's Chats on alone, the rail is the Library, Tasks,
/// Chats — and with Tasks off it is the Library and Chats, so Chats is
/// `Alt+2`. A digit with no view in its slot falls through to the
/// tab as an unbound key would: nothing is shown and nothing is claimed.
#[test]
fn a_hidden_view_takes_no_slot_and_an_empty_slots_digit_falls_through() {
    use koru_features::Features;
    let chats_alone = Features {
        ai: true,
        ..Features::ALL_OFF
    };
    koru_features::testing::with(chats_alone, || {
        let (mut v, mut workspace) = container();
        assert_eq!(
            v.explore.rail_modes(),
            [NavigatorMode::Library, NavigatorMode::Chats]
        );
        assert!(alt_digit(&mut v, &mut workspace.ws, "2"));
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Chats);
        assert_eq!(
            v.explore.rail_shortcut(NavigatorMode::Chats),
            Some(koru_keys::ShortcutId::ShowRailView2)
        );
        assert_eq!(v.explore.rail_shortcut(NavigatorMode::Tasks), None);
        assert!(
            !alt_digit(&mut v, &mut workspace.ws, "3"),
            "the third slot is empty: the key is not the container's"
        );
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Chats);
    });
}

/// Without the keyboard on the rail the chord is not the rail's: the order
/// stays as it is.
#[test]
fn the_move_chords_leave_the_rail_alone_without_the_keyboard_on_it() {
    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let (mut v, mut workspace) = container();
        let before = v.explore.rail_modes();
        v.key(
            &mut workspace.ws,
            &Key::Named(NamedKey::ArrowDown),
            None,
            PRIMARY_SHIFT,
        );
        assert_eq!(v.chrome_focus, None);
        assert_eq!(v.explore.rail_modes(), before);
    });
}

/// Enter and the focus ring read the same rail controls. The sole footer
/// control now opens the Profile menu, including Settings and Help.
#[test]
fn enter_on_the_rails_foot_activates_the_control_the_ring_is_on() {
    use crate::panes::explore::PopoverKind;
    koru_features::testing::with(koru_features::Features::ALL_OFF, || {
        let (mut v, mut workspace) = container();
        assert!(v.key(
            &mut workspace.ws,
            &Key::Character("e".into()),
            Some("e"),
            PRIMARY_SHIFT
        ));
        press(&mut v, &mut workspace.ws, NamedKey::F6);
        press(&mut v, &mut workspace.ws, NamedKey::F6);
        let index = v.explore.rail_modes().len() + lead(&v);
        for _ in 0..=index {
            if v.chrome_focus == Some(ChromeStop::Apps(index)) {
                break;
            }
            press(&mut v, &mut workspace.ws, NamedKey::ArrowDown);
        }
        assert_eq!(
            v.explore_chrome_focus(),
            Some(ExploreChromeFocus::RailProfile)
        );
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
        assert!(v.explore.popover_is(PopoverKind::Profiles));
    });
}

/// Settings open from the navigator menu. F6 visits their visible controls,
/// while a plain conversation has no phantom stop for the removed header.
#[test]
fn f6_reaches_a_bot_tabs_settings_and_gives_the_keyboard_back() {
    use crate::bots::view::region::SETTINGS_BUTTON;
    use crate::mainview::tab::TabView;
    let features = koru_features::Features {
        agents: true,
        ai: true,
        ..koru_features::Features::ALL_OFF
    };
    koru_features::testing::with(features, || {
        let (mut v, mut workspace) = container();
        let rotation_without_a_bot_tab = {
            let mut seen = Vec::new();
            for _ in 0..3 {
                press(&mut v, &mut workspace.ws, NamedKey::F6);
                seen.push(v.current_stop());
            }
            seen
        };
        assert!(
            !rotation_without_a_bot_tab.contains(&Some(Stop::Tab)),
            "a document tab has no header stop"
        );
        assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));

        let bot = crate::bots::roster::RosterBot::from(crate::bots::tests::bot(
            koru_ai_core::bots::BotId::mint(),
            koru_store_core::ids::WorkspaceId::new(),
            "Scout",
            false,
        ));
        v.explore.bots_mut().listed_for_test(vec![bot.clone()]);
        assert!(v.open_bot_tab(bot.clone()));
        let bot_focus = |v: &MainView| match &v.tabs().active_tab().view {
            TabView::Bot(view) => view.focus(),
            _ => panic!("the Bot tab is in front"),
        };
        let settings_shown = |v: &MainView| match &v.tabs().active_tab().view {
            TabView::Bot(view) => view.settings_shown(),
            _ => panic!("the Bot tab is in front"),
        };
        // A settled conversation offers one real header stop, its name.
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(v.chrome_focus, Some(ChromeStop::Lane(LaneControl::Toggle)));
        assert_eq!(bot_focus(&v), None);
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(v.current_stop(), Some(Stop::Tab));
        assert_eq!(
            bot_focus(&v),
            Some(crate::bots::view::list::CONVERSATIONS_BUTTON)
        );
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(v.current_stop(), Some(Stop::Lane));
        assert_eq!(bot_focus(&v), None);

        // Opening Settings replaces the chip with the region's controls.
        assert!(v.choose_bot_roster_action(
            Some(bot.id),
            crate::mainview::context_menu::MenuAction::BotSettings,
        ));
        assert!(v.maintain_bot_roster_actions());
        assert!(settings_shown(&v));
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(v.chrome_focus, None, "the sidebar's stop is left");
        assert_eq!(bot_focus(&v), Some(SETTINGS_BUTTON), "on Settings");
        assert_eq!(v.current_stop(), Some(Stop::Tab));

        assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));
        assert!(!settings_shown(&v));
        assert_eq!(bot_focus(&v), None, "Back returns to the composer");

        // F6 moves on, round to the lane, and the tab lets go.
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(v.chrome_focus, Some(ChromeStop::Lane(LaneControl::Toggle)));
        assert_eq!(bot_focus(&v), None);

        // Open Settings again, then a press outside its visible controls.
        assert!(v.choose_bot_roster_action(
            Some(bot.id),
            crate::mainview::context_menu::MenuAction::BotSettings,
        ));
        assert!(v.maintain_bot_roster_actions());
        assert!(press(&mut v, &mut workspace.ws, NamedKey::F6));
        assert_eq!(bot_focus(&v), Some(SETTINGS_BUTTON));
        let lane = v.lane_controls().toggle;
        v.mouse_down(
            &mut workspace.ws,
            lane.x + lane.w * 0.5,
            lane.y + lane.h * 0.5,
            false,
        );
        assert_eq!(bot_focus(&v), None, "a press outside the tab clears it");
    });
}

/// **`Shift+F6` walks the same stops backwards**, in every mode, entered as
/// a real key enters the window (`MainView::key`). It was never bound — F6
/// resolved only with no modifier from the first public build — and the
/// third window run of Bots found it dead in Documents, Chats and Bots. With
/// a Bot tab in front every stop stands: the lane, the rail, the column's
/// list and the tab's header.
#[test]
fn shift_f6_walks_the_same_stops_backwards_in_every_mode() {
    use crate::mainview::tab::TabView;
    let features = koru_features::Features {
        agents: true,
        ai: true,
        ..koru_features::Features::ALL_OFF
    };
    koru_features::testing::with(features, || {
        let (mut v, mut workspace) = crate::mainview::harness::on_document();
        let bot = crate::bots::roster::RosterBot::from(crate::bots::tests::bot(
            koru_ai_core::bots::BotId::mint(),
            koru_store_core::ids::WorkspaceId::new(),
            "Scout",
            false,
        ));
        v.explore.bots_mut().listed_for_test(vec![bot.clone()]);
        let back = |v: &mut MainView, ws: &mut WorkspaceDoc| {
            v.key(ws, &Key::Named(NamedKey::F6), None, ModifiersState::SHIFT)
        };
        for mode in [
            NavigatorMode::Library,
            NavigatorMode::Chats,
            NavigatorMode::Bots,
        ] {
            // Switching apps keeps a collapsed explorer collapsed (main,
            // 9e91c3632): the docked column is opened for its stop.
            v.sidebar.set_immediately(true);
            v.show_navigator(mode);
            if mode == NavigatorMode::Bots {
                assert!(v.open_bot_tab(bot.clone()));
                assert!(matches!(v.tabs().active_tab().view, TabView::Bot(_)));
            }
            v.chrome_focus = None;
            v.explore.clear_focus();
            v.release_tab_keyboard();
            let n = v.standing_stops().len();
            let mut forward = Vec::new();
            for _ in 0..n {
                press(&mut v, &mut workspace.ws, NamedKey::F6);
                forward.push(v.current_stop());
            }
            assert!(forward.iter().all(Option::is_some), "{mode:?}: {forward:?}");
            for expected in forward[..n - 1].iter().rev() {
                assert!(back(&mut v, &mut workspace.ws), "{mode:?}: Shift+F6 moved");
                assert_eq!(
                    v.current_stop(),
                    *expected,
                    "{mode:?}: backwards over {forward:?}"
                );
            }
            if mode == NavigatorMode::Bots {
                assert_eq!(
                    forward.iter().filter(|s| **s == Some(Stop::Tab)).count(),
                    1,
                    "one stop for the conversation name"
                );
                assert!(
                    forward.contains(&Some(Stop::Column)),
                    "{forward:?} over {:?}",
                    v.standing_stops()
                );
                // From nowhere, the last stop.
                v.chrome_focus = None;
                v.explore.clear_focus();
                v.release_tab_keyboard();
                assert!(back(&mut v, &mut workspace.ws));
                assert_eq!(v.current_stop(), forward.last().copied().flatten());
            }
        }
    });
}

/// **`Shift+F6` with a Bot tab in front walks every stop backwards, as a
/// keyboard sends it** — the Shift key first, on its own, then `F6` held
/// with it (the shell dispatches a modifier's first press,
/// `koru-workspace-host` `app.rs`, dropping only its repeats). The fourth
/// window run: from the composer `Shift+F6` reached the tab's *Settings*
/// and never moved again, in every mode, because the Shift on its own
/// handed the tab's keyboard back to the conversation before `F6` arrived.
/// A full backwards cycle from the composer visits the stops `F6` visits,
/// reversed, and comes round to where it began.
#[test]
fn shift_f6_as_a_keyboard_sends_it_walks_a_bot_tab_backwards_in_every_mode() {
    use crate::mainview::tab::TabView;
    let features = koru_features::Features {
        agents: true,
        ai: true,
        ..koru_features::Features::ALL_OFF
    };
    koru_features::testing::with(features, || {
        let (mut v, mut workspace) = crate::mainview::harness::on_document();
        let bot = crate::bots::roster::RosterBot::from(crate::bots::tests::bot(
            koru_ai_core::bots::BotId::mint(),
            koru_store_core::ids::WorkspaceId::new(),
            "Scout",
            false,
        ));
        v.explore.bots_mut().listed_for_test(vec![bot.clone()]);
        assert!(v.open_bot_tab(bot.clone()));
        let back = |v: &mut MainView, ws: &mut WorkspaceDoc| {
            v.key(
                ws,
                &Key::Named(NamedKey::Shift),
                None,
                ModifiersState::SHIFT,
            );
            v.key(ws, &Key::Named(NamedKey::F6), None, ModifiersState::SHIFT)
        };
        let to_composer = |v: &mut MainView| {
            v.chrome_focus = None;
            v.explore.clear_focus();
            v.release_tab_keyboard();
        };
        for mode in [
            NavigatorMode::Library,
            NavigatorMode::Chats,
            NavigatorMode::Bots,
        ] {
            v.show_navigator(mode);
            assert!(matches!(v.tabs().active_tab().view, TabView::Bot(_)));
            to_composer(&mut v);
            // F6's cycle from the composer: every stop it lands on, until
            // it comes round to the first again (a list with nothing to
            // land on is passed over).
            let mut forward = Vec::new();
            for _ in 0..2 * v.standing_stops().len() {
                press(&mut v, &mut workspace.ws, NamedKey::F6);
                let stop = v.current_stop();
                if forward.first() == Some(&stop) {
                    break;
                }
                forward.push(stop);
            }
            assert!(forward.iter().all(Option::is_some), "{mode:?}: {forward:?}");
            assert_eq!(
                forward.iter().filter(|s| **s == Some(Stop::Tab)).count(),
                1,
                "{mode:?}: closed settings leave the name chip"
            );
            to_composer(&mut v);
            let mut backward = Vec::new();
            for _ in 0..forward.len() {
                assert!(back(&mut v, &mut workspace.ws), "{mode:?}: Shift+F6 moved");
                backward.push(v.current_stop());
            }
            let reversed: Vec<_> = forward.iter().rev().copied().collect();
            assert_eq!(backward, reversed, "{mode:?}: F6's stops, reversed");
            assert!(back(&mut v, &mut workspace.ws));
            assert_eq!(
                v.current_stop(),
                reversed.first().copied().flatten(),
                "{mode:?}: round to where the backwards walk began"
            );
        }
    });
}
