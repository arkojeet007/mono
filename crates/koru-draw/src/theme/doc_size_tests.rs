// SPDX-License-Identifier: MPL-2.0

//! The document text size: the scaled ramp, the metrics that follow it, and
//! the global a document reads.

use super::preview::{Preview, PreviewSlot};
use super::*;
use crate::geometry::{checkbox_x, marker_right_x, marker_right_x_in, text_x, text_x_in};

const LEVELS: [Option<u8>; 7] = [None, Some(1), Some(2), Some(3), Some(4), Some(5), Some(6)];

#[test]
fn at_the_base_size_every_step_and_metric_is_todays() {
    for level in LEVELS {
        assert_eq!(type_step_at(level, 1.0), type_step(level), "{level:?}");
        assert_eq!(DocMetrics::BASE.step(level), type_step(level));
    }
    let base = DocMetrics::BASE;
    assert_eq!(base.checkbox, CHECKBOX_SIZE);
    assert_eq!(base.gutter, GUTTER);
    assert_eq!(base.bullet_r, BULLET_R);
    assert_eq!(base.marker_gap, MARKER_GAP);
    assert_eq!(base.code_pad, CODE_PAD);
    assert_eq!(base.code_pad_x, CODE_PAD_X);
    assert_eq!(base.line, FONT_SIZE * LINE_HEIGHT);
    assert_eq!(base.title_gap, TITLE_GAP_BELOW);
}

/// One factor: H1 stays 1.875 × the body, the space above keeps its rhythm,
/// and leading is a ratio that does not move.
#[test]
fn the_ramp_scales_as_one_and_keeps_its_leading() {
    let scale = 20.0 / 16.0;
    assert_eq!(type_step_at(None, scale).size, 20.0);
    let h1 = type_step_at(Some(1), scale);
    assert_eq!(h1.size, 37.5);
    assert_eq!(h1.line_height, type_step(Some(1)).line_height);
    assert_eq!(h1.space_above, 35.0);
    for level in LEVELS {
        let (base, scaled) = (type_step(level), type_step_at(level, scale));
        assert!((scaled.size / base.size - scale).abs() < 1e-6);
        assert_eq!(scaled.line_height, base.line_height);
    }
}

/// The checkbox column stays where the indent puts it; the gutter after it
/// and the gap before a marker grow with the text.
#[test]
fn the_gutter_and_the_marker_gap_grow_and_the_column_does_not() {
    assert_eq!(text_x(2u16, true), text_x_in(&DocMetrics::BASE, 2u16, true));
    assert_eq!(
        marker_right_x(2u16),
        marker_right_x_in(&DocMetrics::BASE, 2u16)
    );
    for px in [14.0f32, 16.0, 22.0] {
        let m = DocMetrics::at(px / FONT_SIZE);
        for depth in [0u16, 3] {
            assert_eq!(text_x_in(&m, depth, true) - checkbox_x(depth), m.gutter);
            assert_eq!(text_x_in(&m, depth, false), checkbox_x(depth));
            assert_eq!(
                text_x_in(&m, depth, true) - marker_right_x_in(&m, depth),
                m.marker_gap
            );
        }
    }
}

/// The global a document reads: a preview stands in for the choice, saving
/// reads the choice alone, and following the default is no choice at all.
#[test]
fn a_preview_stands_in_for_the_chosen_size_and_saving_never_sees_it() {
    let _serial = super::preview::SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    set_doc_text_size(None);
    assert_eq!(chosen_doc_text_size(), None);
    assert_eq!(doc_text_size(), 14.0);
    assert_eq!(doc_scale(), 14.0 / FONT_SIZE);
    set_doc_text_size(Some(16));
    assert_eq!(doc_text_size(), 16.0, "an explicit size keeps its value");
    set_doc_text_size(Some(20));
    assert_eq!(doc_scale(), 1.25);
    let preview = Preview::new(PreviewSlot::DocTextSize, 22);
    assert_eq!(doc_text_size(), 22.0);
    assert_eq!(chosen_doc_text_size(), Some(20));
    drop(preview);
    assert_eq!(doc_text_size(), 20.0);
    set_doc_text_size(None);
    assert_eq!(doc_text_size(), 14.0);
}

/// **A role keeps what it was set to, apart from what it draws.** An
/// installed family missing here draws the default and keeps its name; a
/// face chosen from a list records the matching setting; a preview of an
/// installed family round-trips through the preview value.
#[test]
fn a_font_role_keeps_its_setting_apart_from_its_face() {
    use koru_settings::{FamilyName, FontSetting};
    let _serial = super::preview::SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let was = font_setting(FontSlot::Headings);
    let missing = FontSetting::Installed(FamilyName::new("No Such Face 9000").unwrap());
    set_font_setting(FontSlot::Headings, missing.clone());
    assert_eq!(font_setting(FontSlot::Headings), missing);
    assert_eq!(chosen_font(FontSlot::Headings), default_headings_font());
    assert_eq!(
        missing_font(FontSlot::Headings).as_deref(),
        Some("No Such Face 9000")
    );

    set_headings_font(FontChoice::Lora);
    assert_eq!(
        font_setting(FontSlot::Headings),
        FontSetting::Chosen(koru_settings::FontFamily::Lora)
    );
    assert_eq!(missing_font(FontSlot::Headings), None);

    let installed = crate::installed_fonts::resolve("Inter").expect("bundled");
    set_font_setting(
        FontSlot::Headings,
        FontSetting::Installed(FamilyName::new("Inter").unwrap()),
    );
    assert_eq!(
        chosen_font(FontSlot::Headings),
        FontChoice::Installed(installed)
    );
    assert_eq!(
        font_of_value(font_preview_value(FontChoice::Installed(installed))),
        Some(FontChoice::Installed(installed))
    );
    set_font_setting(FontSlot::Headings, FontSetting::FollowDefault);
    assert_eq!(chosen_font(FontSlot::Headings), default_headings_font());
    set_font_setting(FontSlot::Headings, was);
}

/// **The chat font follows the documents' body font until chosen** (koru-ai
/// D79; the body rather than the app font since 2026-12-01: "consistent
/// across chats and documents") — live, not as a copy taken when it was
/// set: a Body font change, and a preview of one, carry an unchosen chat
/// with them; a chosen one stays put; and a chosen family missing here
/// draws the body font, keeping its name.
#[test]
fn the_chat_font_follows_the_body_font_until_chosen() {
    use koru_settings::{FamilyName, FontFamily, FontSetting};
    let _serial = super::preview::SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let (was_ui, was_chat) = (font_setting(FontSlot::Ui), font_setting(FontSlot::Chat));
    let was_body = font_setting(FontSlot::Body);

    set_font_setting(FontSlot::Chat, FontSetting::FollowDefault);
    set_font_setting(FontSlot::Body, FontSetting::Chosen(FontFamily::Poppins));
    assert_eq!(chat_font(), FontChoice::Poppins);
    set_font_setting(FontSlot::Body, FontSetting::Chosen(FontFamily::Nunito));
    assert_eq!(chat_font(), FontChoice::Nunito, "followed, not copied");
    assert_eq!(chosen_font(FontSlot::Chat), FontChoice::Nunito);
    assert_eq!(chat_stack(), FontChoice::Nunito.stack());
    set_ui_font(FontChoice::Inter);
    assert_eq!(
        chat_font(),
        FontChoice::Nunito,
        "the app font is not the chat's"
    );
    {
        let _preview = Preview::new(
            PreviewSlot::Font(FontSlot::Body),
            u32::from(font_preview_value(FontChoice::Lora)),
        );
        assert_eq!(chat_font(), FontChoice::Lora, "a Body font preview too");
    }

    set_chat_font(FontChoice::SourceSerif4);
    assert_eq!(
        font_setting(FontSlot::Chat),
        FontSetting::Chosen(FontFamily::SourceSerif4)
    );
    set_ui_font(FontChoice::Inter);
    assert_eq!(chat_font(), FontChoice::SourceSerif4, "a choice stays put");
    assert_eq!(ui_font(), FontChoice::Inter, "and the app font is its own");
    {
        let _preview = Preview::new(
            PreviewSlot::Font(FontSlot::Chat),
            u32::from(font_preview_value(FontChoice::Manrope)),
        );
        assert_eq!(chat_font(), FontChoice::Manrope);
        assert_eq!(chosen_font(FontSlot::Chat), FontChoice::SourceSerif4);
        assert_eq!(ui_font(), FontChoice::Inter, "a chat preview is the chat's");
    }

    let missing = FontSetting::Installed(FamilyName::new("No Such Face 9000").unwrap());
    set_font_setting(FontSlot::Chat, missing.clone());
    assert_eq!(font_setting(FontSlot::Chat), missing, "the name is kept");
    set_font_setting(FontSlot::Body, FontSetting::Chosen(FontFamily::Poppins));
    assert_eq!(chat_font(), FontChoice::Poppins, "drawn in the body font");
    assert_eq!(
        missing_font(FontSlot::Chat).as_deref(),
        Some("No Such Face 9000")
    );

    set_font_setting(FontSlot::Ui, was_ui);
    set_font_setting(FontSlot::Body, was_body);
    set_font_setting(FontSlot::Chat, was_chat);
}

/// **A document font set to *Same as app* follows the app font** (Steven,
/// 2026-12-02) — live, preview included, and the chat that follows the body
/// font goes along; choosing a family stops following. It is saved as the
/// state, `app`, never as the face it draws.
#[test]
fn a_document_font_same_as_app_follows_the_app_font() {
    use koru_settings::{FontFamily, FontSetting};
    let _serial = super::preview::SERIAL
        .lock()
        .unwrap_or_else(|held| held.into_inner());
    let was = [
        FontSlot::Ui,
        FontSlot::Body,
        FontSlot::Headings,
        FontSlot::Chat,
    ]
    .map(|slot| (slot, font_setting(slot)));

    set_ui_font(FontChoice::Poppins);
    set_font_setting(FontSlot::Body, FontSetting::FollowApp);
    set_font_setting(FontSlot::Headings, FontSetting::FollowApp);
    set_font_setting(FontSlot::Chat, FontSetting::FollowDefault);
    assert_eq!(body_font(), FontChoice::Poppins);
    assert_eq!(headings_font(), FontChoice::Poppins);
    set_ui_font(FontChoice::Nunito);
    assert_eq!(body_font(), FontChoice::Nunito, "followed, not copied");
    assert_eq!(headings_font(), FontChoice::Nunito);
    assert_eq!(chat_font(), FontChoice::Nunito, "the chat follows the body");
    assert_eq!(font_setting(FontSlot::Body), FontSetting::FollowApp);
    assert_eq!(
        FontSetting::FollowApp.file_value().as_deref(),
        Some("app"),
        "saved as the state"
    );
    assert_eq!(FontSetting::parse_file_value("app"), FontSetting::FollowApp);
    {
        let _preview = Preview::new(
            PreviewSlot::Font(FontSlot::Ui),
            u32::from(font_preview_value(FontChoice::Lora)),
        );
        assert_eq!(body_font(), FontChoice::Lora, "an App font preview too");
    }

    set_font_setting(FontSlot::Body, FontSetting::Chosen(FontFamily::Manrope));
    set_ui_font(FontChoice::Inter);
    assert_eq!(body_font(), FontChoice::Manrope, "a choice stays put");
    assert_eq!(headings_font(), FontChoice::Inter);

    // The app font cannot follow itself: it draws its default.
    set_font_setting(FontSlot::Ui, FontSetting::FollowApp);
    assert_eq!(chosen_font(FontSlot::Ui), default_ui_font());

    for (slot, setting) in was {
        set_font_setting(slot, setting);
    }
}

/// Each theme keeps its own base colour; neither is derived from the other,
/// and no choice is the theme's own ground.
#[test]
fn each_theme_keeps_its_own_base_colour() {
    set_base_color(true, Some(0x18202E));
    assert_eq!(base_color(true), Some(0x18202E));
    assert_eq!(base_color(false), None, "the light base is untouched");
    set_base_color(false, Some(0xDDE7F6));
    assert_eq!(base_color(false), Some(0xDDE7F6));
    assert_eq!(base_color(true), Some(0x18202E));
    // An element's ground is the base colour of its own theme's
    // appearance, whatever the root theme is (QUESTIONS M2).
    for (theme, base) in [
        (&themes::LIGHT_THEME, 0xDDE7F6),
        (&themes::DARK_THEME, 0x18202E),
    ] {
        for contrast in themes::Contrast::ALL {
            assert_eq!(Surface::Ground.resolve(theme, contrast), rgb_hex(base));
        }
    }
    set_base_color(true, None);
    set_base_color(false, None);
    assert_eq!(base_fill(), p().ground);
    for theme in themes::registered() {
        assert_eq!(
            Surface::Ground.resolve(theme, themes::Contrast::Standard),
            theme.standard.ground,
            "{}: no choice is the theme's own ground",
            theme.key
        );
    }
}

/// Each theme keeps its own Koru logo tone; neither is derived from the other,
/// and `None` restores the colorful mark.
#[test]
fn each_theme_keeps_its_own_logo_color() {
    set_logo_color(true, Some(0xF5F5F5));
    assert_eq!(logo_color(true), Some(0xF5F5F5));
    assert_eq!(logo_color(false), None, "the light logo tone is untouched");
    set_logo_color(false, Some(0x191919));
    assert_eq!(logo_color(false), Some(0x191919));
    assert_eq!(logo_color(true), Some(0xF5F5F5));
    set_logo_color(true, None);
    set_logo_color(false, None);
    assert_eq!(logo_color(false), None);
    assert_eq!(logo_color(true), None);
}

/// **The app's text steps stay on whole pixels** (Steven, 2026-12-01: "so
/// 110% doesn't get fractionalized"): at the default every chrome step is
/// what it was; at 16 each grows by 16/14 and lands on a whole size, its
/// leading too, and the order of the steps holds.
#[test]
fn app_text_steps_grow_to_whole_pixels_from_the_chosen_size() {
    let steps = [
        text_metrics::MICRO,
        text_metrics::XS,
        text_metrics::SM,
        text_metrics::UI_BODY,
        text_metrics::UI_HEADING,
        text_metrics::UI_TITLE,
        text_metrics::_2XL,
    ];
    for step in steps {
        assert_eq!(app_metrics_at(step, 14.0), step);
    }
    assert_eq!(
        app_metrics_at(text_metrics::UI_BODY, 16.0),
        TextMetrics::new(16.0, 23.0)
    );
    assert_eq!(app_metrics_at(text_metrics::SM, 16.0).size, 15.0);
    for px in koru_settings::AppTextSize::ALL {
        let sized: Vec<TextMetrics> = steps
            .iter()
            .map(|&step| app_metrics_at(step, f32::from(px)))
            .collect();
        for m in &sized {
            assert_eq!(m.size, m.size.round(), "{px}: {m:?}");
            assert_eq!(m.line_height, m.line_height.round(), "{px}: {m:?}");
            assert!(m.line_height > m.size, "{px}: {m:?}");
        }
        assert!(
            sized.windows(2).all(|pair| pair[0].size < pair[1].size),
            "{px}: {sized:?}"
        );
    }
}

/// Compact tightens leading and vertical spacing in documents while leaving
/// every font size and glyph-scaled horizontal measurement unchanged.
#[test]
fn compact_density_tightens_document_spacing_without_changing_font_size() {
    for px in [14.0f32, 16.0, 20.0] {
        let scale = px / FONT_SIZE;
        let normal = DocMetrics::at_density(scale, Density::Normal);
        let compact = DocMetrics::at_density(scale, Density::Compact);
        let comfortable = DocMetrics::at_density(scale, Density::Comfortable);

        assert_eq!(compact.scale, normal.scale);
        assert_eq!(compact.checkbox, normal.checkbox);
        assert_eq!(compact.gutter, normal.gutter);
        assert_eq!(compact.bullet_r, normal.bullet_r);
        assert_eq!(compact.marker_gap, normal.marker_gap);
        assert_eq!(compact.code_pad_x, normal.code_pad_x);
        assert_eq!(compact.glyph, normal.glyph);

        assert!(compact.line < normal.line, "{px}: line");
        assert!(compact.line > px, "{px}: line stays above font size");
        assert!(compact.title_gap < normal.title_gap, "{px}: title_gap");
        assert!(compact.code_pad < normal.code_pad, "{px}: code_pad");
        assert!(compact.row_gap < normal.row_gap, "{px}: row_gap");

        for level in LEVELS {
            let ns = normal.step(level);
            let cs = compact.step(level);
            assert_eq!(cs.size, ns.size, "{px} {level:?}: font size unchanged");
            assert!(
                cs.line_height < ns.line_height,
                "{px} {level:?}: leading tightens"
            );
            assert!(cs.line_height >= 1.15, "{px} {level:?}: safe leading floor");
            if ns.space_above > 0.0 {
                assert!(
                    cs.space_above < ns.space_above,
                    "{px} {level:?}: heading space_above tightens"
                );
            }
            assert_eq!(comfortable.step(level), ns, "Comfortable matches Normal");
        }
    }
}

/// App UI and terminal metrics keep the configured app text size across
/// densities; Compact tightens whole-pixel line height only.
#[test]
fn ui_metrics_keep_configured_size_and_tighten_leading_in_compact() {
    for px in koru_settings::AppTextSize::ALL {
        let normal = ui_metrics_at(Density::Normal, f32::from(px));
        let compact = ui_metrics_at(Density::Compact, f32::from(px));
        let comfortable = ui_metrics_at(Density::Comfortable, f32::from(px));

        assert_eq!(normal.size, f32::from(px), "{px}: Normal size");
        assert_eq!(compact.size, f32::from(px), "{px}: Compact size");
        assert_eq!(comfortable, normal, "{px}: Comfortable matches Normal");
        assert!(compact.line_height < normal.line_height, "{px}: tighter");
        assert!(compact.line_height > compact.size, "{px}: above size");
        assert_eq!(compact.line_height, compact.line_height.round());
    }
}
