// SPDX-License-Identifier: MPL-2.0

use koru_draw::el::{FrameCx, Key, TextCache};
use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::text::TextEngine;
use vello::Scene;
use vello::kurbo::Affine;

use super::{EmptyStateHover, EmptyStateKeys, SidebarEmptyState};

#[test]
fn draw_lays_out_centered_action_and_secondary_links_inside_column() {
    let mut engine = TextEngine::new();
    let mut scene = Scene::new();
    let state = SidebarEmptyState::new(
        icons::DOCUMENT,
        "Nothing here yet",
        "Create a document, add a folder, or drop files here.",
    )
    .with_action("New document")
    .with_secondary(&["New folder", "Import…"]);

    let layout = state.draw(
        &mut scene,
        Affine::IDENTITY,
        &mut engine,
        10.0,
        40.0,
        252.0,
        EmptyStateHover::default(),
    );
    let action = layout.action.expect("primary button rect");
    assert!(action.x >= 10.0 && action.x + action.w <= 262.0);
    assert_eq!(layout.secondary.len(), 2);
    assert!(layout.secondary[0].x >= 10.0);
    assert!(layout.secondary[1].x > layout.secondary[0].x + layout.secondary[0].w);
    assert!(layout.secondary[1].x + layout.secondary[1].w <= 262.0);
    assert!(layout.secondary[0].y > action.y + action.h);
    assert!(layout.bounds.h > 120.0);
}

#[test]
fn compact_top_uses_tighter_vertical_height_than_standalone() {
    let mut engine = TextEngine::new();
    let standalone = SidebarEmptyState::new(icons::ROBOT, "No bots yet", "Give a bot a role.")
        .with_action("Create bot")
        .measure(&mut engine, 0.0, 0.0, 252.0);
    let compact = SidebarEmptyState::new(icons::ROBOT, "No bots yet", "Give a bot a role.")
        .with_action("Create bot")
        .compact_top()
        .measure(&mut engine, 0.0, 0.0, 252.0);
    assert!(compact.bounds.h < standalone.bounds.h);
    assert!(compact.action.unwrap().y < standalone.action.unwrap().y);
}

#[test]
fn element_builder_exposes_container_and_action_hit_targets() {
    let mut engine = TextEngine::new();
    let container = Key::surface("test-empty", "container");
    let action = Key::surface("test-empty", "action");
    let el = SidebarEmptyState::new(
        icons::ROBOT,
        "No bots yet",
        "Give a bot a role, instructions, and workspace access.",
    )
    .with_action("Create bot")
    .compact_top()
    .el(
        &mut engine,
        252.0,
        EmptyStateKeys {
            container,
            action: Some(action),
        },
        None,
        false,
    );

    let mut cache = TextCache::default();
    let frame = el.layout(
        &mut engine,
        &mut cache,
        Rect::new(0.0, 0.0, 252.0, 320.0),
        FrameCx::root(),
    );
    assert!(frame.contains(container));
    let btn = frame.node(action).expect("action button is in the frame");
    assert!(btn.rect.w > 40.0 && btn.rect.h > 20.0);
    assert_eq!(
        frame.hit_at(btn.rect.centre().0, btn.rect.centre().1),
        Some(action)
    );
    let mut scene = Scene::new();
    frame.paint(&el, &mut scene, Affine::IDENTITY, &mut engine);
}
