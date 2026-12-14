// SPDX-License-Identifier: MPL-2.0
use super::*;
use winit::keyboard::KeyCode;

#[test]
fn reject_letterbox_and_map_last_pixel_safely() {
    let mut state = Input {
        viewport: Some((Rect::new(8., 40., 640., 400.), 1280., 800.)),
        ..Default::default()
    };
    for (cursor, remote) in [
        ((100., 19.), None),
        ((6., 100.), None),
        ((328., 240.), Some((640, 400))),
        ((648., 440.), Some((1279, 799))),
        ((649., 440.), None),
    ] {
        state.cursor = Some(cursor);
        assert_eq!(state.point(), remote);
    }
}

#[test]
fn release_clears_held_keys_and_mouse_once() {
    let mut state = Input {
        keys: vec![(PhysicalKey::Code(KeyCode::ShiftLeft), 0xffe1)],
        last: (10, 20),
        buttons: 1,
        ..Default::default()
    };
    let mut out = Vec::new();
    state.release(&mut out);
    assert_eq!(out, [4, 0, 0, 0, 0, 0, 255, 225, 5, 0, 0, 10, 0, 20]);
    out.clear();
    state.release(&mut out);
    assert!(out.is_empty());
}

#[test]
fn translate_common_keys_and_unicode() {
    assert_eq!(keysym(&Key::Named(NamedKey::ArrowLeft)), Some(0xff51));
    assert_eq!(keysym(&Key::Character("A".into())), Some(65));
    assert_eq!(keysym(&Key::Character("λ".into())), Some(0x010003bb));
    assert_eq!(keysym(&Key::Character("aa".into())), None);
}
