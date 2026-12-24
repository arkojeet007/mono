// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_draw::inspect;
use koru_draw::theme;
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

#[test]
fn hsv_and_rgb_round_trip_across_hues_and_grays() {
    let samples = [
        0x000000, 0xFFFFFF, 0x808080, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x00FFFF, 0xFF00FF,
        0xE11D48, 0x3B6BB5, 0x1F7A7A, 0xDCE8F8, 0x293750,
    ];
    for rgb in samples {
        let (h, s, v) = rgb_to_hsv(rgb);
        let back = hsv_to_rgb(h, s, v);
        assert_eq!(back, rgb, "round trip failed for #{rgb:06X}");
    }
}

#[test]
fn hex_parser_accepts_full_hex_with_or_without_hash_and_rejects_partials() {
    assert_eq!(parse_hex_rgb("#e11d48"), Some(0xE11D48));
    assert_eq!(parse_hex_rgb("E11D48"), Some(0xE11D48));
    assert_eq!(parse_hex_rgb("  #00ff88  "), Some(0x00FF88));
    assert_eq!(parse_hex_rgb("#123"), None);
    assert_eq!(parse_hex_rgb("#12345"), None);
    assert_eq!(parse_hex_rgb("#1234567"), None);
    assert_eq!(parse_hex_rgb("#GGGGGG"), None);
    assert_eq!(parse_hex_rgb(""), None);
    assert_eq!(format_hex_rgb(0x0A1B2C), "#0A1B2C");
}

#[test]
fn built_in_presets_pass_their_contrast_guards() {
    for rgb in theme::ACCENT_CHOICES_LIGHT {
        let mode = ColorPopoverMode::Accent { dark: false };
        assert!(
            mode.contrast_ratio(rgb) >= mode.min_contrast(),
            "light accent preset #{rgb:06X} failed contrast: {:.2}",
            mode.contrast_ratio(rgb)
        );
    }
    for rgb in theme::ACCENT_CHOICES_DARK {
        let mode = ColorPopoverMode::Accent { dark: true };
        assert!(
            mode.contrast_ratio(rgb) >= mode.min_contrast(),
            "dark accent preset #{rgb:06X} failed contrast: {:.2}",
            mode.contrast_ratio(rgb)
        );
    }
    for rgb in theme::BASE_TINTS_LIGHT {
        let mode = ColorPopoverMode::Base { dark: false };
        assert!(
            mode.contrast_ratio(rgb) >= mode.min_contrast(),
            "light base preset #{rgb:06X} failed contrast: {:.2}",
            mode.contrast_ratio(rgb)
        );
    }
    for rgb in theme::BASE_TINTS_DARK {
        let mode = ColorPopoverMode::Base { dark: true };
        assert!(
            mode.contrast_ratio(rgb) >= mode.min_contrast(),
            "dark base preset #{rgb:06X} failed contrast: {:.2}",
            mode.contrast_ratio(rgb)
        );
    }
}

#[test]
fn fix_contrast_rescues_every_extreme_color_in_all_four_modes() {
    let extremes = [
        0x000000, 0xFFFFFF, 0x777777, 0xFDE047, 0xFF0000, 0x00FF00, 0x0000FF, 0x1E1B4B, 0xFEF08A,
    ];
    let modes = [
        ColorPopoverMode::Accent { dark: false },
        ColorPopoverMode::Accent { dark: true },
        ColorPopoverMode::Base { dark: false },
        ColorPopoverMode::Base { dark: true },
    ];
    for mode in modes {
        for rgb in extremes {
            let fixed = fix_contrast(rgb, mode);
            let ratio = mode.contrast_ratio(fixed);
            assert!(
                ratio >= mode.min_contrast(),
                "mode {mode:?} failed to fix #{rgb:06X} -> #{fixed:06X} (ratio {ratio:.2})"
            );
            // Fixing a color that already passes is a no-op.
            assert_eq!(fix_contrast(fixed, mode), fixed);
        }
    }
}

#[test]
fn drag_sv_and_hue_live_preview_and_commit_or_cancel() {
    let mut engine = TextEngine::new();
    let viewport = (1000.0, 800.0);
    let anchor = Rect::new(600.0, 200.0, 22.0, 22.0);
    let mut popover = ColorPopover::open(
        &mut engine,
        ColorPopoverMode::Accent { dark: false },
        anchor,
        viewport,
        PopoverAlign::End,
        None,
    );

    // Clicking outside without edits cancels rather than saving default as custom.
    assert_eq!(
        popover.mouse_down(&mut engine, viewport, 10.0, 10.0),
        ColorPopoverOutcome::Cancel
    );

    let laid = popover.layout(&mut engine, viewport);
    // Press top-right of SV canvas -> full saturation & value.
    let outcome = popover.mouse_down(
        &mut engine,
        viewport,
        laid.sv.x + laid.sv.w - 1.0,
        laid.sv.y + 1.0,
    );
    assert!(matches!(outcome, ColorPopoverOutcome::Preview(_)));

    // Drag along the Hue slider to pure green (~1/3 along track).
    popover.mouse_up();
    let hue_x = laid.hue.x + laid.hue.w * (120.0 / 360.0);
    let hue_y = laid.hue.y + laid.hue.h * 0.5;
    let outcome = popover.mouse_down(&mut engine, viewport, hue_x, hue_y);
    let ColorPopoverOutcome::Preview(green_ish) = outcome else {
        panic!("expected preview on hue click, got {outcome:?}");
    };
    let (h, _, _) = rgb_to_hsv(green_ish);
    assert!((h - 120.0).abs() < 3.0, "expected green hue ~120, got {h}");
    assert!(popover.mouse_up());

    // Clicking Done commits the picked color.
    let laid = popover.layout(&mut engine, viewport);
    let done = popover.mouse_down(
        &mut engine,
        viewport,
        laid.done_button.x + laid.done_button.w * 0.5,
        laid.done_button.y + laid.done_button.h * 0.5,
    );
    assert_eq!(done, ColorPopoverOutcome::Commit(green_ish));
}

#[test]
fn recent_colors_are_bounded_deduplicated_and_removable_without_changing_the_preview() {
    let base = ColorPopoverMode::Base { dark: false };
    let accent = ColorPopoverMode::Accent { dark: true };
    ColorHistory::default().restore();
    base.remember(0x123456);
    for rgb in 0..10 {
        accent.remember(rgb);
    }
    accent.remember(7);
    let history = ColorHistory::current();
    assert_eq!(history.recent, [7, 9, 8, 6, 5, 4, 3]);
    assert_eq!(base.last_custom(), Some(0x123456));
    assert_eq!(accent.last_custom(), Some(7));
    assert_eq!(ColorHistory::parse(&history.encode()), history);
    let mut engine = TextEngine::new();
    let viewport = (900.0, 650.0);
    let mut picker = ColorPopover::open(
        &mut engine,
        base,
        Rect::new(300., 60., 22., 22.),
        viewport,
        PopoverAlign::End,
        Some(0x123456),
    );
    let layout = picker.layout(&mut engine, viewport);
    let (swatch, remove) = ColorPopover::recent_rects(layout.recent, 0);
    let (x, y) = swatch.centre();
    picker.mouse_move(&mut engine, viewport, x, y);
    let (dx, dy) = remove.centre();
    assert_eq!(
        picker.mouse_down(&mut engine, viewport, dx, dy),
        ColorPopoverOutcome::Redraw
    );
    assert_eq!(picker.rgb(), 0x123456);
    assert_eq!(accent.last_custom(), None);
    assert_eq!(
        picker.mouse_down(&mut engine, viewport, x, y),
        ColorPopoverOutcome::Preview(9)
    );
    assert_eq!(base.last_custom(), Some(0x123456));
    assert_eq!(
        picker.layout(&mut engine, viewport).shell.rect,
        layout.shell.rect
    );
    ColorHistory::default().restore();
}

#[test]
fn deleting_the_open_color_and_pressing_done_leaves_it_out_of_recents() {
    ColorHistory::default().restore();
    let mode = ColorPopoverMode::Accent { dark: false };
    mode.remember(0x123456);
    let mut engine = TextEngine::new();
    let viewport = (800.0, 380.0);
    let mut picker = ColorPopover::open(
        &mut engine,
        mode,
        Rect::new(300., 60., 22., 22.),
        viewport,
        PopoverAlign::End,
        mode.last_custom(),
    );
    let layout = picker.layout(&mut engine, viewport);
    assert!(layout.done_button.y + layout.done_button.h <= viewport.1);
    let (swatch, remove) = ColorPopover::recent_rects(layout.recent, 0);
    let (x, y) = swatch.centre();
    picker.mouse_move(&mut engine, viewport, x, y);
    let (x, y) = remove.centre();
    picker.mouse_down(&mut engine, viewport, x, y);
    let (x, y) = layout.done_button.centre();
    assert_eq!(
        picker.mouse_down(&mut engine, viewport, x, y),
        ColorPopoverOutcome::Cancel
    );
    assert_eq!(ColorHistory::current(), ColorHistory::default());
}

#[test]
fn contrast_changes_never_move_the_picker_under_a_drag() {
    let mut engine = TextEngine::new();
    let viewport = (800.0, 700.0);
    for y in [32.0, 350.0, 640.0] {
        let mut picker = ColorPopover::open(
            &mut engine,
            ColorPopoverMode::Accent { dark: false },
            Rect::new(500.0, y, 22.0, 22.0),
            viewport,
            PopoverAlign::End,
            Some(0x000000),
        );
        let before = picker.layout(&mut engine, viewport);
        assert!(before.fix_button.is_none());
        let x = before.sv.x + 1.0;
        let y = before.sv.y + 1.0;
        picker.mouse_down(&mut engine, viewport, x, y);
        let light = picker.rgb();
        let warning = picker.layout(&mut engine, viewport);
        let fix = warning.fix_button.expect("inline fix for low contrast");
        assert_eq!(fix.centre().1, warning.preview_badge.centre().1);
        assert!(fix.x >= warning.preview_badge.x + warning.preview_badge.w);
        assert!(warning.preview_sample.x + warning.preview_sample.w < warning.preview_badge.x);
        assert_eq!(
            warning.preview_box.h,
            warning.preview_sample.h + 2.0 * PREVIEW_PAD
        );
        assert_eq!(before.preview_box, warning.preview_box);
        assert_eq!(before.shell.rect, warning.shell.rect);
        assert_eq!(before.sv, warning.sv);
        assert_eq!(before.hue, warning.hue);
        assert_eq!(before.done_button, warning.done_button);
        picker.mouse_move(&mut engine, viewport, x, y);
        assert_eq!(picker.rgb(), light);
        picker.mouse_move(&mut engine, viewport, x, y + before.sv.h - 2.0);
        let dark = picker.layout(&mut engine, viewport);
        assert!(dark.fix_button.is_none());
        assert_eq!(dark.shell.rect, before.shell.rect);
    }
}

#[test]
fn low_contrast_shows_fix_button_and_clicking_fix_resolves_it() {
    let mut engine = TextEngine::new();
    let viewport = (1000.0, 800.0);
    let anchor = Rect::new(600.0, 200.0, 22.0, 22.0);
    let mut popover = ColorPopover::open(
        &mut engine,
        ColorPopoverMode::Accent { dark: false },
        anchor,
        viewport,
        PopoverAlign::End,
        Some(0xFDE047), // pale yellow on white text -> fails AA
    );
    assert!(!popover.contrast_passes());
    let laid = popover.layout(&mut engine, viewport);
    let fix = laid
        .fix_button
        .expect("Fix button must appear on low contrast");

    let outcome = popover.mouse_down(
        &mut engine,
        viewport,
        fix.x + fix.w * 0.5,
        fix.y + fix.h * 0.5,
    );
    let ColorPopoverOutcome::Preview(fixed) = outcome else {
        panic!("expected preview on Fix click, got {outcome:?}");
    };
    assert!(popover.contrast_passes());
    assert_eq!(popover.rgb(), fixed);
    assert!(popover.layout(&mut engine, viewport).fix_button.is_none());
}

#[test]
fn typing_hex_updates_color_and_escape_cancels_and_reset_resets() {
    let mut engine = TextEngine::new();
    let viewport = (1000.0, 800.0);
    let anchor = Rect::new(600.0, 200.0, 22.0, 22.0);
    let mut popover = ColorPopover::open(
        &mut engine,
        ColorPopoverMode::Base { dark: false },
        anchor,
        viewport,
        PopoverAlign::End,
        Some(0xDCE8F8),
    );
    let laid = popover.layout(&mut engine, viewport);
    assert!(popover.mouse_double_click(
        &mut engine,
        viewport,
        laid.hex.x + 10.0,
        laid.hex.y + 10.0
    ));
    let outcome = popover.key(
        &mut engine,
        &Key::Character("#E4E9F0".into()),
        Some("#E4E9F0"),
        ModifiersState::empty(),
    );
    assert_eq!(outcome, ColorPopoverOutcome::Preview(0xE4E9F0));
    assert_eq!(popover.rgb(), 0xE4E9F0);

    // Escape always cancels.
    assert_eq!(
        popover.key(
            &mut engine,
            &Key::Named(NamedKey::Escape),
            None,
            ModifiersState::empty()
        ),
        ColorPopoverOutcome::Cancel
    );

    // Reset button returns Reset.
    let laid = popover.layout(&mut engine, viewport);
    assert_eq!(
        popover.mouse_down(
            &mut engine,
            viewport,
            laid.reset_button.x + laid.reset_button.w * 0.5,
            laid.reset_button.y + laid.reset_button.h * 0.5,
        ),
        ColorPopoverOutcome::Reset
    );
}

#[test]
fn draw_registers_koru_color_popover_inspector_component() {
    let mut engine = TextEngine::new();
    let viewport = (1000.0, 800.0);
    let anchor = Rect::new(600.0, 200.0, 22.0, 22.0);
    let mut popover = ColorPopover::open(
        &mut engine,
        ColorPopoverMode::Accent { dark: false },
        anchor,
        viewport,
        PopoverAlign::End,
        Some(0xE11D48),
    );
    let mut canvas = Scene::new();
    let frame = inspect::Frame::begin(
        1,
        Affine::IDENTITY,
        vello::kurbo::Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    popover.draw(&mut canvas, Affine::IDENTITY, &mut engine, viewport);
    let snapshot = frame.finish();
    let root = snapshot
        .records
        .iter()
        .find(|r| r.name == "KoruColorPopover" && r.kind == "component")
        .expect("KoruColorPopover component scope must be recorded");
    assert!(
        root.properties
            .iter()
            .any(|p| p.name == "hex" && p.value == "#E11D48")
    );
}
