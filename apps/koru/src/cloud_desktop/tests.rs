// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn viewer_has_both_windows_cloud_icon_sizes() {
    for side in [24, 64] {
        assert!(cloud_icon(side).is_some());
    }
}

#[test]
fn only_the_one_use_local_viewer_can_open() {
    let url = format!("http://127.0.0.1:49261/#{}", "a".repeat(43));
    assert!(allowed(&url));
    for invalid in [
        url.replace("127.0.0.1", "example.org"),
        url.replace("49261", "0"),
        url.replace("/#", "/other#"),
        format!("{url}/"),
        url.replace("49261", "49261@host"),
    ] {
        assert!(!allowed(&invalid));
    }
}

#[test]
fn desktop_starts_below_one_caption_and_leaves_resize_edges_only_when_restored() {
    let size = PhysicalSize::new(1600, 900);
    let full = bounds(size, 1.5, true);
    assert_eq!(
        (full.x, full.y, full.width, full.height),
        (0, 57, 1600, 843)
    );
    let restored = bounds(size, 1.5, false);
    assert_eq!((restored.x, restored.y), (9, full.y));
    assert_eq!((restored.width, restored.height), (1582, 834));
    let minimized = bounds(PhysicalSize::new(0, 0), 1.25, false);
    assert_eq!((minimized.width, minimized.height), (0, 0));
}

#[test]
fn viewer_actions_share_the_caption_without_stealing_window_controls_or_drag_space() {
    let mut engine = TextEngine::new();
    let mut viewer = Viewer::default();
    let key = WindowKey(1);
    for width in [480, 599, 600, 700, 1120] {
        for state in [None, Some(false), Some(true)] {
            viewer.controlling = state;
            viewer.draw(key, &mut Scene::new(), &mut engine, width as f32, 360.);
            let hits: Vec<_> = (0..width)
                .filter_map(|x| viewer.header.hit(x as f32, 19.))
                .collect();
            assert_eq!(hits.contains(&Hit::Control), state.is_some());
            assert_eq!(hits.contains(&Hit::Watch), state.is_some());
            assert!(!hits.contains(&Hit::Fullscreen));
            assert!(!hits.contains(&Hit::More));
            assert!(!hits.iter().any(|h| matches!(h, Hit::Encoding(_))));
            assert!(viewer.is_caption(key, 45., 19.));
            assert!(!viewer.is_caption(key, 45., 60.));
            for (i, action) in [Action::Close, Action::ToggleMaximise, Action::Minimise]
                .into_iter()
                .enumerate()
            {
                let x = width as f32 - (i as f32 + 0.5) * theme::CAPTION_BTN;
                assert_eq!(viewer.header.hit(x, 19.), Some(Hit::Window(action)));
                assert!(!viewer.is_caption(key, x, 19.));
            }
        }
    }
}

#[test]
fn watch_and_control_are_explicit_modes_even_when_the_caption_is_narrow() {
    let key = WindowKey(1);
    let mut viewer = Viewer {
        controlling: Some(true),
        native_title: Some("Grok Test’s computer".into()),
        header: Header::new(Some(11)),
        ..Default::default()
    };
    let mut engine = TextEngine::new();
    for (width, fullscreen) in [(480, false), (1120, false), (1120, true)] {
        viewer.fullscreen = fullscreen;
        viewer.overlay = fullscreen;
        for (mode, control) in [(Hit::Watch, false), (Hit::Control, true)] {
            viewer.draw(key, &mut Scene::new(), &mut engine, width as f32, 760.);
            let x = (0..width)
                .find(|x| viewer.header.hit(*x as f32, 19.) == Some(mode))
                .unwrap() as f32
                + 6.;
            assert!(!viewer.is_caption(key, x, 19.));
            assert!(viewer.click(key, &mut engine, x, 19., false));
            assert_eq!(viewer.controlling, Some(control));
            assert!(!viewer.click(key, &mut engine, x, 19., false));
            assert_eq!(viewer.controlling, Some(control));
            assert_eq!(viewer.take_fullscreen_request(key), None);
            assert!(!viewer.exit);
        }
    }
}

#[test]
fn native_caption_keeps_the_bot_name_and_actions_at_any_width() {
    let mut engine = TextEngine::new();
    let key = WindowKey(1);
    let mut viewer = Viewer {
        controlling: Some(true),
        native_title: Some("Grok’s computer".to_string()),
        ..Default::default()
    };
    assert_eq!(
        viewer.title("Local Firecracker"),
        "Koru · Grok’s computer · Local Firecracker"
    );
    viewer.native_title = Some("Long name ".repeat(30));
    for width in [480, 599, 600, 779, 780, 1120] {
        viewer.draw(key, &mut Scene::new(), &mut engine, width as f32, 360.);
        let x = (0..width)
            .find(|x| viewer.header.hit(*x as f32, 19.) == Some(Hit::Fullscreen))
            .unwrap() as f32;
        assert!(!viewer.is_caption(key, x, 19.));
        assert!(viewer.click(key, &mut engine, x, 19., false));
        assert_eq!(viewer.take_fullscreen_request(key), Some(true));
        assert_eq!(viewer.take_fullscreen_request(key), None);
        assert_eq!(
            viewer.header.hit(width as f32 - 10., 19.),
            Some(Hit::Window(Action::Close))
        );
        assert!(!viewer.exit);
    }
}

#[test]
fn switch_compression_in_place_without_granting_control() {
    use rfb::Encoding::{Raw, Zrle};
    let key = WindowKey(1);
    let mut engine = TextEngine::new();
    let mut viewer = Viewer {
        native_title: Some("Grok’s computer".into()),
        controlling: Some(false),
        ..Default::default()
    };
    assert_eq!(viewer.encoding, Zrle);
    for width in [480, 649, 650, 820, 1120] {
        for full in [false, true] {
            viewer.fullscreen = full;
            viewer.overlay = full;
            viewer.draw(key, &mut Scene::new(), &mut engine, width as f32, 480.);
            let button = (0..width)
                .find(|x| viewer.header.hit(*x as f32, 19.) == Some(Hit::More))
                .unwrap() as f32
                + 6.;
            assert!(!viewer.header.menu_open());
            assert!(!viewer.is_caption(key, button, 19.));
            assert!(
                (0..width)
                    .all(|x| !matches!(viewer.header.hit(x as f32, 19.), Some(Hit::Encoding(_))))
            );
            assert!(viewer.pointer_moved(key, button, 19.));
            assert!(viewer.click(key, &mut engine, button, 19., false));
            for next in [Raw, Zrle] {
                viewer.draw(key, &mut Scene::new(), &mut engine, width as f32, 480.);
                let (x, y) = (42..90)
                    .step_by(8)
                    .flat_map(|y| (0..width).step_by(7).map(move |x| (x as f32, y as f32)))
                    .find(|&(x, y)| viewer.header.hit(x, y) == Some(Hit::Encoding(next)))
                    .expect("measured compression segment below More");
                assert!(viewer.pointer_moved(key, x, y));
                assert!(!viewer.pointer_moved(key, x, y));
                assert_eq!(viewer.overlay, full);
                assert!(!viewer.is_caption(key, x, y));
                assert!(viewer.click(key, &mut engine, x, y, false));
                assert_eq!(viewer.encoding, next);
                assert_eq!(viewer.controlling, Some(false));
                assert!(!viewer.click(key, &mut engine, x, y, false));
                assert!(viewer.header.menu_open());
                assert!(!viewer.exit);
            }
            assert!(viewer.click(key, &mut engine, 26., 300., false));
            assert!(!viewer.header.menu_open() && !viewer.overlay);
        }
    }
}

#[test]
fn more_owns_pointer_scroll_and_keys_until_dismissal_including_key_up() {
    use winit::event::{DeviceId, MouseButton, MouseScrollDelta, TouchPhase};
    use winit::keyboard::KeyCode;
    let key = WindowKey(1);
    let mut engine = TextEngine::new();
    let mut viewer = Viewer {
        native_title: Some("Bot".into()),
        controlling: Some(true),
        ..Default::default()
    };
    let click = WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    let wheel = WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta: MouseScrollDelta::LineDelta(0., 1.),
        phase: TouchPhase::Moved,
    };
    let movement = WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: winit::dpi::PhysicalPosition::new(200., 400.),
    };
    for fullscreen in [false, true] {
        viewer.fullscreen = fullscreen;
        viewer.overlay = fullscreen;
        viewer.draw(key, &mut Scene::new(), &mut engine, 960., 520.);
        let x = (0..960)
            .find(|x| viewer.header.hit(*x as f32, 19.) == Some(Hit::More))
            .unwrap() as f32
            + 6.;
        assert!(viewer.click(key, &mut engine, x, 19., false));
        assert!(viewer.header.menu_open());
        for event in [&click, &wheel, &movement] {
            assert!(viewer.local_pointer(event, 1.5));
        }
        let esc = Key::Named(NamedKey::Escape);
        let physical = PhysicalKey::Code(KeyCode::Escape);
        assert!(viewer.local_key(&esc, physical, ElementState::Pressed, false, false));
        assert!(viewer.key(key, &mut engine, &esc, None, ModifiersState::empty()));
        assert!(!viewer.header.menu_open());
        assert!(viewer.local_key(&esc, physical, ElementState::Pressed, true, false));
        assert!(viewer.local_key(&esc, physical, ElementState::Released, false, false));
        assert!(!viewer.local_key(&esc, physical, ElementState::Pressed, false, false));
        viewer.pointer_moved(key, 220., 250.);
        for event in [&click, &wheel, &movement] {
            assert!(!viewer.local_pointer(event, 1.5));
        }
        assert_eq!(viewer.controlling, Some(true));
    }
}

#[test]
fn fullscreen_reveals_the_whole_header_from_either_edge_or_center() {
    let mut engine = TextEngine::new();
    let key = WindowKey(1);
    let mut viewer = Viewer {
        controlling: Some(false),
        native_title: Some("Grok’s computer".to_string()),
        fullscreen: true,
        ..Default::default()
    };
    for edge in [1., 800., 1599.] {
        viewer.draw(key, &mut Scene::new(), &mut engine, 1600., 900.);
        assert_eq!(
            viewer.resize_direction(key, 1600., 900., 0., 0., false),
            None
        );
        assert!(!viewer.is_caption(key, 12., 12.));
        assert!(!viewer.pointer_moved(key, edge, 18.));
        assert!(viewer.pointer_moved(key, edge, 0.));
        viewer.draw(key, &mut Scene::new(), &mut engine, 1600., 900.);
        let find = |hit| {
            (0..1600)
                .find(|x| viewer.header.hit(*x as f32, 19.) == Some(hit))
                .unwrap() as f32
        };
        let x = find(Hit::Fullscreen) + 5.;
        find(Hit::Control);
        find(Hit::Watch);
        viewer.pointer_moved(key, x, 19.);
        assert!(viewer.overlay);
        assert!(viewer.click(key, &mut engine, x, 19., false));
        assert_eq!(viewer.take_fullscreen_request(key), Some(false));
        assert!(viewer.pointer_moved(key, x, 60.));
        assert!(!viewer.overlay);
        assert!(!viewer.click(key, &mut engine, x, 19., false));
        assert_eq!(viewer.controlling, Some(false));
        assert!(!viewer.exit);
    }
}

#[test]
fn native_viewer_owns_the_fullscreen_chord_once_per_physical_press() {
    use winit::event::ElementState::{Pressed, Released};
    use winit::keyboard::{KeyCode, NamedKey};
    let key = WindowKey(1);
    let physical = PhysicalKey::Code(KeyCode::F11);
    let toggle = Key::Named(NamedKey::F11);
    let mut viewer = Viewer {
        native_title: Some("Grok’s computer".to_string()),
        controlling: Some(true),
        ..Default::default()
    };
    for fullscreen in [false, true] {
        viewer.fullscreen = fullscreen;
        viewer.controlling = Some(!fullscreen);
        assert!(viewer.local_key(&toggle, physical, Pressed, false, false));
        assert_eq!(viewer.take_fullscreen_request(key), Some(!fullscreen));
        assert!(viewer.local_key(&toggle, physical, Pressed, true, false));
        viewer.modifiers = ModifiersState::SHIFT;
        assert!(viewer.local_key(&toggle, physical, Released, false, false));
        assert_eq!(viewer.take_fullscreen_request(key), None);
        assert_eq!(viewer.controlling, Some(!fullscreen));
        assert!(!viewer.local_key(&toggle, physical, Pressed, false, false));
        viewer.modifiers = ModifiersState::empty();
        assert!(!viewer.local_key(&toggle, physical, Released, false, false));
    }
    assert!(viewer.local_key(&toggle, physical, Pressed, false, true));
    assert_eq!(viewer.take_fullscreen_request(key), None);
    assert!(!viewer.local_key(
        &Key::Named(NamedKey::Escape),
        PhysicalKey::Code(KeyCode::Escape),
        Pressed,
        false,
        false
    ));
    viewer.native_title = None;
    assert!(!viewer.local_key(&toggle, physical, Pressed, false, false));
    assert_eq!(viewer.take_fullscreen_request(key), None);
}
