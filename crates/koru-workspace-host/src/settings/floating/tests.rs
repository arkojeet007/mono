// SPDX-License-Identifier: MPL-2.0

use super::*;

#[derive(Default)]
struct TestHost {
    panes: Vec<FloatingWindow>,
    settings: Settings,
}

impl TestHost {
    fn contact_support(&mut self) -> usize {
        let open = self
            .panes
            .iter()
            .enumerate()
            .map(|(index, &which)| (Some(which), index));
        FloatingWindow::Support.find_in(open).unwrap_or_else(|| {
            self.panes.push(FloatingWindow::Support);
            self.panes.len() - 1
        })
    }

    fn moved(&mut self, index: usize, pos: (i32, i32)) {
        self.settings.remember_floating(self.panes[index], pos);
    }
}

#[test]
fn support_never_reuses_a_different_floating_window_or_its_place() {
    let bubble = FloatingWindow::Workspace(WorkspaceId::new());
    let mut host = TestHost::default();
    host.panes.push(bubble);
    host.moved(0, (123, 456));
    assert_eq!(host.contact_support(), 1);
    host.moved(1, (-350, 800));
    assert_eq!(host.contact_support(), 1);
    host.moved(0, (321, 654));
    assert_eq!(host.panes.len(), 2);
    assert_eq!(host.settings.floating_pos, Some((-350, 800)));
    assert_eq!(host.settings.floating_position(bubble), Some((321, 654)));
    let profile = host.settings.profile_body();
    let window = host.settings.window_row();
    assert!(!profile.contains("-350"));
    assert!(window.contains(";fx=-350;fy=800"));
    let mut loaded = Settings::from_text(&profile);
    loaded.apply_window_row(&window);
    assert_eq!(
        loaded.floating_position(FloatingWindow::Support),
        Some((-350, 800))
    );
    assert_eq!(loaded.floating_position(bubble), Some((321, 654)));
}

#[test]
fn separate_and_shared_bubbles_keep_their_scopes_across_reload_and_removal() {
    let mut settings = Settings::default();
    let a = WorkspaceId::new();
    let b = WorkspaceId::new();
    let id = Uuid::new_v4();
    let item = |workspace| FloatingWindow::Item { workspace, id };
    let keys = [
        FloatingWindow::Workspace(a),
        FloatingWindow::Workspace(b),
        item(Some(a)),
        item(Some(b)),
        item(None),
    ];
    for (n, key) in keys.into_iter().enumerate() {
        settings.remember_floating(key, (n as i32, 99));
        settings
            .floating_sizes
            .insert(key, (420.5 + n as f32, 600.));
    }
    settings.floating_avatars.insert(a, id);
    let body = settings.profile_body();
    let mut loaded = Settings::from_text(&body);
    assert_eq!(loaded.floating_places, settings.floating_places);
    assert_eq!(loaded.floating_places.len(), 5);
    assert_eq!(loaded.floating_sizes, settings.floating_sizes);
    assert_eq!(loaded.floating_avatars, settings.floating_avatars);
    loaded.retain_workspace_state(&[b].into_iter().collect());
    assert!(loaded.floating_avatars.is_empty());
    assert_eq!(loaded.floating_places.len(), 3);
    assert_eq!(loaded.floating_sizes.len(), 3);
    assert_eq!(loaded.floating_sizes[&item(Some(b))], (423.5, 600.));
    assert_eq!(
        loaded.floating_position(FloatingWindow::Workspace(b)),
        Some((1, 99))
    );
    assert_eq!(loaded.floating_position(item(Some(b))), Some((3, 99)));
    assert_eq!(loaded.floating_position(item(None)), Some((4, 99)));
}

#[test]
fn a_damaged_place_cannot_change_the_profile_scope_or_erase_a_neighbor() {
    let ws = WorkspaceId::new().to_storage();
    let id = Uuid::new_v4();
    let loaded = Settings::from_text(&format!(
        "floating.{ws}=-40,320\nfloating.{ws}.{id}=x,30\nfloating.invalid.{id}=9,9\nfloating.profile.{id}=-32000,-32000\n"
    ));
    assert_eq!(loaded.floating_places.len(), 1);
    assert_eq!(loaded.floating_places.values().next(), Some(&(-40, 320)));
    let damaged = Settings::from_text(&format!(
        "floating_size.{ws}=NaN,360\nfloating_size.{ws}.{id}=500,-1\nfloating_size.profile.{id}=999999,500\n"
    ));
    assert!(damaged.floating_sizes.is_empty());
}

#[test]
fn small_window_on_a_removed_monitor_falls_back_above_support() {
    let ws = FloatingWindow::Workspace(WorkspaceId::new());
    let support = FloatingWindow::Support;
    let mut settings = Settings::default();
    let monitors = [((0, 0, 1920, 1080), 1.5), ((-1280, 0, 0, 800), 1.)];
    let size = (48., 48.);
    for key in [ws, support] {
        settings.remember_floating(key, (-80, 400));
        settings.remember_floating(key, (-32000, -32000));
        assert_eq!(
            settings.restore_floating(key, size, monitors),
            Some((-80, 400))
        );
        assert_eq!(settings.restore_floating(key, size, [monitors[0]]), None);
    }
    // Near a secondary display's bottom edge, its own DPI determines
    // whether the center is still visible.
    settings.remember_floating(ws, (-80, 770));
    assert_eq!(
        settings.restore_floating(ws, size, monitors),
        Some((-80, 770))
    );
    let corner = |which: FloatingWindow, support_height| {
        which.corner((0, 0), (1920, 1080), 1.5, size, support_height)
    };
    assert_eq!(corner(support, None), (1812, 900));
    assert_eq!(corner(ws, None), corner(support, None));
    assert!(corner(ws, Some(48.)).1 + 72 <= corner(support, None).1);
}

#[test]
fn ten_personal_bubbles_round_trip_separately_and_prune_only_the_lost_workspace() {
    let mut s = Settings::default();
    let (a, b) = (WorkspaceId::new(), WorkspaceId::new());
    let mut items = Vec::new();
    for i in 0..10 {
        let key = FloatingWindow::Item {
            workspace: Some(if i < 5 { a } else { b }),
            id: Uuid::new_v4(),
        };
        s.floating_items.insert(key);
        s.remember_floating(key, (-100, 100 + i * 60));
        items.push(key);
    }
    let mut restored = Settings::from_text(&s.profile_body());
    assert_eq!(restored.floating_items, s.floating_items);
    assert_eq!(restored.floating_places, s.floating_places);
    for key in &items {
        assert_eq!(
            restored.restore_floating(*key, (64., 64.), [((0, 0, 1440, 960), 1.)]),
            None
        );
    }
    restored.floating_items.remove(&items[9]);
    let mut docked = Settings::from_text(&restored.profile_body());
    assert!(!docked.floating_items.contains(&items[9]));
    assert_eq!(docked.floating_position(items[9]), Some((-100, 640)));
    docked.retain_workspace_state(&[b].into_iter().collect());
    assert_eq!(docked.floating_items.len(), 4);
    assert_eq!(docked.floating_places.len(), 5);
}

#[test]
fn profile_item_uses_one_slot_through_restart_dock_and_scope_changes() {
    let (a, b) = (WorkspaceId::new(), WorkspaceId::new());
    let id = Uuid::new_v4();
    let mut s = Settings::default();
    let local = s.pin_item(id, a, false);
    s.remember_floating(local, (-520, 420));
    s.floating_sizes.insert(local, (512., 695.));
    assert_eq!(local.item_in(b), None);
    let global = s.pin_item(id, a, true);
    assert_eq!(global.item_in(a), Some(id));
    assert_eq!(global.item_in(b), Some(id));
    assert_eq!(s.floating_items.len(), 1);
    assert_eq!(s.floating_places.len(), 1);
    assert_eq!(s.floating_position(global), Some((-520, 420)));
    assert_eq!(s.floating_position(local), None);
    let mut restored = Settings::from_text(&s.profile_body());
    assert_eq!(restored.floating_homes.get(&id), Some(&a));
    assert_eq!(restored.floating_items, s.floating_items);
    assert_eq!(restored.floating_places, s.floating_places);
    assert_eq!(restored.floating_sizes[&global], (512., 695.));
    restored.remember_floating(global, (400, 350));
    restored.unpin_item(global, false);
    let mut docked = Settings::from_text(&restored.profile_body());
    assert!(docked.floating_homes.is_empty() && docked.floating_items.is_empty());
    assert_eq!(docked.pin_item(id, a, true), global);
    assert_eq!(docked.floating_position(global), Some((400, 350)));
    assert_eq!(docked.pin_item(id, a, false), local);
    assert_eq!(docked.floating_position(local), Some((400, 350)));
    assert_eq!(docked.floating_sizes[&local], (512., 695.));
    assert_eq!(docked.floating_places.len(), 1);
    assert!(docked.floating_homes.is_empty());
    docked.unpin_item(local, true);
    assert!(docked.floating_places.is_empty());
    assert!(docked.floating_sizes.is_empty());
    s.retain_workspace_state(&[b].into_iter().collect());
    assert!(
        s.floating_items.is_empty() && s.floating_homes.is_empty() && s.floating_places.is_empty()
    );
}

#[test]
fn floating_rail_states_round_trip_per_bubble_migrate_scope_and_ignore_damage() {
    let (a, b) = (WorkspaceId::new(), WorkspaceId::new());
    let id1 = Uuid::new_v4();
    let id2 = Uuid::new_v4();
    let mut s = Settings::default();
    let shared_a = FloatingWindow::Workspace(a);
    let shared_b = FloatingWindow::Workspace(b);
    let local = s.pin_item(id1, a, false);
    let global = s.pin_item(id2, a, true);
    s.floating_rails.insert(
        shared_a,
        FloatingRail::Hidden {
            restore_compact: false,
            expanded_width: Some(296.5),
        },
    );
    s.floating_rails
        .insert(shared_b, FloatingRail::Expanded(None));
    s.floating_rails.insert(local, FloatingRail::Compact);
    s.floating_rails.insert(
        global,
        FloatingRail::Hidden {
            restore_compact: true,
            expanded_width: None,
        },
    );
    let other_local = FloatingWindow::Item {
        workspace: Some(b),
        id: Uuid::new_v4(),
    };
    s.floating_rails
        .insert(other_local, FloatingRail::Expanded(Some(312.)));

    let body = s.profile_body();
    assert!(!body.contains(&format!("floating_rail.{}=", b.to_storage())));
    let mut loaded = Settings::from_text(&body);
    assert_eq!(
        loaded.floating_rails.get(&shared_a),
        Some(&FloatingRail::Hidden {
            restore_compact: false,
            expanded_width: Some(296.5),
        })
    );
    assert_eq!(loaded.floating_rails.get(&shared_b), None);
    assert_eq!(
        loaded.floating_rails.get(&local),
        Some(&FloatingRail::Compact)
    );
    assert_eq!(
        loaded.floating_rails.get(&global),
        Some(&FloatingRail::Hidden {
            restore_compact: true,
            expanded_width: None,
        })
    );
    assert_eq!(
        loaded.floating_rails.get(&other_local),
        Some(&FloatingRail::Expanded(Some(312.)))
    );

    // Promoting local -> profile carries its rail state, docking preserves it,
    // forgetting drops it.
    let promoted = loaded.pin_item(id1, a, true);
    assert_eq!(
        loaded.floating_rails.get(&promoted),
        Some(&FloatingRail::Compact)
    );
    assert_eq!(loaded.floating_rails.get(&local), None);
    loaded.unpin_item(promoted, false);
    assert_eq!(
        loaded.floating_rails.get(&promoted),
        Some(&FloatingRail::Compact)
    );
    assert_eq!(loaded.pin_item(id1, a, true), promoted);
    loaded.unpin_item(promoted, true);
    assert_eq!(loaded.floating_rails.get(&promoted), None);

    // Removing workspace `a` drops `shared_a` and the profile item whose home was `a`,
    // while keeping `other_local` in `b`.
    loaded.retain_workspace_state(&[b].into_iter().collect());
    assert_eq!(loaded.floating_rails.get(&shared_a), None);
    assert_eq!(loaded.floating_rails.get(&global), None);
    assert_eq!(
        loaded.floating_rails.get(&other_local),
        Some(&FloatingRail::Expanded(Some(312.)))
    );

    // Damaged lines never poison valid neighbors.
    let ws = a.to_storage();
    let parsed = Settings::from_text(&format!(
        "floating_rail.{ws}=bogus\n\
         floating_rail.{ws}.{id1}=expanded,NaN\n\
         floating_rail.{ws}.{id2}=hidden,40\n\
         floating_rail.profile.{id1}=expanded,5000\n\
         floating_rail.profile.{id2}=hidden\n"
    ));
    assert_eq!(parsed.floating_rails.len(), 1);
    assert_eq!(
        parsed.floating_rails.get(&global),
        Some(&FloatingRail::Hidden {
            restore_compact: false,
            expanded_width: None,
        })
    );
}
