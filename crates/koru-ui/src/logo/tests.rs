// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::sync::Mutex;

static LOGO_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn the_mark_registers_with_its_size_and_colour_treatment() {
    let _guard = LOGO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let was = theme::logo_color(theme::is_dark());
    theme::set_logo_color(theme::is_dark(), None);
    let mut scene_out = Scene::new();
    let root = Affine::IDENTITY;
    let capture = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 200.0, 200.0));
    KoruLogo::new(34.0).draw(&mut scene_out, root, 44.0, 40.0);
    let snapshot = capture.finish();
    theme::set_logo_color(theme::is_dark(), was);
    let logo = &snapshot.records[0];
    assert_eq!(logo.name, "KoruLogo");
    assert_eq!(logo.rect(), scene::rect(44.0, 40.0, 34.0, 34.0));
    assert!(
        logo.properties
            .iter()
            .any(|p| p.name == "colour" && p.value == "brand bitmap")
    );
}

#[test]
fn theme_logo_tone_applies_and_colorful_ignores_it() {
    let _guard = LOGO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dark = theme::is_dark();
    let was = theme::logo_color(dark);
    theme::set_logo_color(dark, Some(0x1F7A7A));
    let mut scene_out = Scene::new();
    let root = Affine::IDENTITY;

    let capture = inspect::Frame::begin(3, root, scene::rect(0.0, 0.0, 200.0, 200.0));
    KoruLogo::new(24.0).draw(&mut scene_out, root, 0.0, 0.0);
    KoruLogo::new(16.0)
        .colorful()
        .draw(&mut scene_out, root, 30.0, 0.0);
    let snapshot = capture.finish();
    theme::set_logo_color(dark, was);

    assert!(
        snapshot.records[0]
            .properties
            .iter()
            .any(|p| p.name == "colour" && p.value.starts_with("#1F7A7A"))
    );
    assert!(
        snapshot.records[1]
            .properties
            .iter()
            .any(|p| p.name == "colour" && p.value == "brand bitmap")
    );
}

#[test]
fn a_tinted_mark_reports_the_tint_and_still_draws() {
    let mut scene_out = Scene::new();
    let root = Affine::IDENTITY;
    let capture = inspect::Frame::begin(2, root, scene::rect(0.0, 0.0, 200.0, 200.0));
    KoruLogo::new(20.0)
        .tint(Color::WHITE)
        .draw(&mut scene_out, root, 4.0, 4.0);
    let snapshot = capture.finish();
    let logo = &snapshot.records[0];
    assert_eq!(logo.name, "KoruLogo");
    assert!(
        logo.properties
            .iter()
            .any(|p| p.name == "colour" && p.value.starts_with("#FFFFFF"))
    );
}

#[test]
fn degenerate_sizes_draw_nothing_and_panic_nowhere() {
    let mut scene_out = Scene::new();
    KoruLogo::new(0.0).draw(&mut scene_out, Affine::IDENTITY, 0.0, 0.0);
    KoruLogo::new(-4.0)
        .tint(Color::BLACK)
        .draw(&mut scene_out, Affine::IDENTITY, 0.0, 0.0);
}
