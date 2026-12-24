// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn terminal_palette_is_owned_by_the_captured_style() {
    let appearance = TerminalAppearance {
        dark: false,
        font: FontChoice::SourceCodePro,
        custom_stack: None,
        zoom: 1.25,
    };
    let epoch = appearance.epoch(1.5);
    let light = TerminalStyle {
        epoch,
        metrics: TextMetrics::new(14.0, 20.0),
        stack: appearance.font.stack(),
        cell_width: 8.0,
        cell_height: 20.0,
    };
    let dark = TerminalStyle {
        epoch: StyleEpoch {
            dark: true,
            ..epoch
        },
        ..light
    };
    assert_eq!(epoch.font, FontChoice::SourceCodePro);
    assert_eq!(f32::from_bits(epoch.zoom_bits), 1.25);
    assert_eq!(f32::from_bits(epoch.scale_bits), 1.5);
    let defaults = CellStyle::default();
    assert_eq!(
        light.resolve(defaults).background,
        light.palette().background
    );
    assert_eq!(dark.resolve(defaults).background, dark.palette().background);
    assert_ne!(light.resolve(defaults), dark.resolve(defaults));
    for index in 0..16 {
        let cell = CellStyle {
            foreground: TerminalColor::Indexed { index },
            ..defaults
        };
        assert_eq!(
            light.resolve(cell).foreground,
            light.palette().ansi[index as usize]
        );
        assert_eq!(
            dark.resolve(cell).foreground,
            dark.palette().ansi[index as usize]
        );
    }
}

#[test]
fn a_named_family_replaces_the_stack_the_font_choice_would_give() {
    let mut engine = koru_draw::text::TextEngine::new();
    let appearance = TerminalAppearance {
        dark: true,
        font: FontChoice::JetBrainsMono,
        custom_stack: Some("Fira Code, monospace"),
        zoom: 1.0,
    };
    let style = TerminalStyle::capture_epoch(&mut engine, appearance.epoch(1.0));
    assert_eq!(style.stack, "Fira Code, monospace");
    let plain = TerminalAppearance {
        custom_stack: None,
        ..appearance
    };
    assert_ne!(
        TerminalStyle::capture_epoch(&mut engine, plain.epoch(1.0)).stack,
        style.stack
    );
    assert_ne!(
        appearance.epoch(1.0),
        plain.epoch(1.0),
        "choosing a family is a style change, so the rows are laid out again"
    );
}

#[test]
fn terminal_metrics_follow_app_text_size_and_keep_terminal_zoom_independent() {
    let mut engine = koru_draw::text::TextEngine::new();
    let base_epoch = StyleEpoch {
        dark: true,
        density: Density::Normal,
        font: FontChoice::JetBrainsMono,
        custom_stack: None,
        scale_bits: 1.0f32.to_bits(),
        zoom_bits: 1.0f32.to_bits(),
        app_text_size_bits: 14.0f32.to_bits(),
    };
    let larger_epoch = StyleEpoch {
        app_text_size_bits: 16.0f32.to_bits(),
        ..base_epoch
    };
    let zoomed_epoch = StyleEpoch {
        zoom_bits: 1.25f32.to_bits(),
        ..larger_epoch
    };

    assert_ne!(base_epoch, larger_epoch);
    let base = TerminalStyle::capture_epoch(&mut engine, base_epoch);
    let larger = TerminalStyle::capture_epoch(&mut engine, larger_epoch);
    let zoomed = TerminalStyle::capture_epoch(&mut engine, zoomed_epoch);

    assert_eq!(base.metrics, TextMetrics::new(14.0, 20.0));
    assert_eq!(larger.metrics, TextMetrics::new(16.0, 23.0));
    assert!(larger.cell_width > base.cell_width);
    assert_eq!(zoomed.metrics, TextMetrics::new(20.0, 28.75));
}

#[test]
fn compact_density_tightens_terminal_cell_height_without_shrinking_font_size() {
    let mut engine = koru_draw::text::TextEngine::new();
    for (app_px, compact_line, normal_line) in [(14.0_f32, 18.0_f32, 20.0_f32), (16.0, 21.0, 23.0)]
    {
        let epoch = |density| StyleEpoch {
            dark: true,
            density,
            font: FontChoice::JetBrainsMono,
            custom_stack: None,
            scale_bits: 1.0f32.to_bits(),
            zoom_bits: 1.0f32.to_bits(),
            app_text_size_bits: app_px.to_bits(),
        };
        let compact = TerminalStyle::capture_epoch(&mut engine, epoch(Density::Compact));
        let normal = TerminalStyle::capture_epoch(&mut engine, epoch(Density::Normal));
        let comfortable = TerminalStyle::capture_epoch(&mut engine, epoch(Density::Comfortable));

        assert_eq!(compact.metrics.size, app_px);
        assert_eq!(normal.metrics.size, app_px);
        assert_eq!(compact.cell_width, normal.cell_width);
        assert_eq!(compact.cell_height, compact_line);
        assert_eq!(normal.cell_height, normal_line);
        assert!(compact.cell_height < normal.cell_height);
        assert_eq!(comfortable.metrics, normal.metrics);
        assert_eq!(comfortable.cell_width, normal.cell_width);
        assert_eq!(comfortable.cell_height, normal.cell_height);
    }
}
