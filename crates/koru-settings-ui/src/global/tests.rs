// SPDX-License-Identifier: MPL-2.0

//! **Every row that existed still behaves the way it did**, now that it lives
//! on a page in a card.
//!
//! A row-by-row list on purpose: a summary test that asserted "the page draws"
//! would pass with a control missing.

use crate::action::FontRole;

#[test]
fn appearance_zoom_follows_app_font_and_fast_wheel_choices_apply() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let speed = theme::wheel_speed();
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    surface.relayout();
    let drawn = page_lines(&surface);
    let app = drawn.iter().position(|line| line == "App font").unwrap();
    let zoom = drawn.iter().position(|line| line == "Zoom").unwrap();
    let chat = drawn.iter().position(|line| line == "Chat font").unwrap();
    assert!(app < zoom && zoom < chat);
    let position = |label| drawn.iter().position(|line| line == label).unwrap();
    assert!(position("Text rendering") < position("Caret"));
    assert!(position("Caret") < position("App fonts"));
    assert!(position("App fonts") < app);
    assert!(chat < position("Density"));
    assert!(!drawn.iter().any(|line| line == "Document fonts"));
    assert!(crate::tests::press_on(
        &mut surface,
        PageId::Appearance,
        "See editor settings"
    ));
    assert_eq!(surface.page(), PageId::Editor);
    surface.relayout();
    assert!(
        page_lines(&surface)
            .iter()
            .any(|line| line == "Heading weight")
    );
    for choice in [
        koru_settings::ScrollSpeedChoice::X8,
        koru_settings::ScrollSpeedChoice::X16,
    ] {
        surface.perform(crate::action::Action::ScrollSpeed(choice));
        assert_eq!(theme::wheel_speed(), choice.factor());
    }
    surface.perform(crate::action::Action::ZoomIn);
    assert!(surface.take_requests().contains(&Request::ZoomIn));
    theme::set_wheel_speed(speed);
}

#[test]
fn appearance_colors_follow_the_active_theme_without_changing_the_other() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was_dark = theme::is_dark();
    let was = [theme::caret_color_for(false), theme::caret_color_for(true)];
    let was_logo = [theme::logo_color(false), theme::logo_color(true)];
    theme::set_logo_color(false, None);
    theme::set_logo_color(true, None);
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    for (dark, color, _active, _hidden) in [
        (
            false,
            koru_settings::CaretColorChoice::Blue,
            "light",
            "dark",
        ),
        (
            true,
            koru_settings::CaretColorChoice::Violet,
            "dark",
            "light",
        ),
    ] {
        theme::set_dark(dark);
        surface.relayout();
        let lines = page_lines(&surface);
        let at = |label: &str| lines.iter().position(|line| line == label).unwrap();
        assert!(at("Theme") < at("Logo tone"));
        assert!(at("Logo tone") < at("Base color"));
        assert!(at("Base color") < at("Accent color"));
        assert!(at("Accent color") < at("Text rendering"));
        assert_eq!(
            lines.iter().filter(|l| l.as_str() == "Logo tone").count(),
            1
        );
        assert_eq!(
            lines.iter().filter(|l| l.as_str() == "Base color").count(),
            1
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.as_str() == "Accent color")
                .count(),
            1
        );
        let logo_rects = swatches(&surface, "Logo tone");
        assert_eq!(logo_rects.len(), 1 + theme::LOGO_TONES_LIGHT.len());
        // Picking a tone in this mode sets only this mode's logo color.
        assert!(press_rect(&mut surface, logo_rects[1]));
        let expected_ink = if dark {
            theme::LOGO_TONES_DARK[0]
        } else {
            theme::LOGO_TONES_LIGHT[0]
        };
        assert_eq!(theme::logo_color(dark), Some(expected_ink));
        surface.perform(crate::action::Action::CaretColor(color));
    }
    assert_eq!(theme::logo_color(false), Some(theme::LOGO_TONES_LIGHT[0]));
    assert_eq!(theme::logo_color(true), Some(theme::LOGO_TONES_DARK[0]));
    // First swatch restores Colorful (`None`) for the active theme only.
    theme::set_dark(false);
    surface.relayout();
    let light_logo_rects = swatches(&surface, "Logo tone");
    assert!(press_rect(&mut surface, light_logo_rects[0]));
    assert_eq!(theme::logo_color(false), None);
    assert_eq!(theme::logo_color(true), Some(theme::LOGO_TONES_DARK[0]));

    theme::set_dark(false);
    assert_eq!(theme::caret_color(), theme::CaretColor::Blue);
    theme::set_dark(true);
    assert_eq!(theme::caret_color(), theme::CaretColor::Violet);
    theme::set_caret_color_for(false, was[0]);
    theme::set_caret_color_for(true, was[1]);
    theme::set_logo_color(false, was_logo[0]);
    theme::set_logo_color(true, was_logo[1]);
    theme::set_dark(was_dark);
}

#[test]
fn rendering_choices_and_resets_belong_to_the_resolved_theme() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = koru_draw::text_rendering::preferences();
    let dark = theme::is_dark();
    koru_draw::text_rendering::set_preferences(Default::default());
    let mut surface = koru();
    for (dark, gamma) in [(false, 2.5), (true, 0.5)] {
        theme::set_dark(dark);
        surface.perform(crate::action::Action::TextGamma(gamma));
        assert_eq!(koru_draw::text_rendering::current().gamma, gamma);
    }
    theme::set_dark(false);
    assert_eq!(koru_draw::text_rendering::current().gamma, 2.5);
    assert!(crate::tests::press_on(
        &mut surface,
        PageId::Appearance,
        "Restore defaults"
    ));
    assert_eq!(
        koru_draw::text_rendering::saved(),
        koru_settings::TextRendering::DEFAULT
    );
    theme::set_dark(true);
    assert_eq!(koru_draw::text_rendering::current().gamma, 0.5);
    assert!(crate::tests::press_on(
        &mut surface,
        PageId::Appearance,
        "Restore defaults"
    ));
    assert_eq!(
        koru_draw::text_rendering::saved(),
        koru_settings::TextRendering::DARK_DEFAULT
    );
    theme::set_dark(dark);
    koru_draw::text_rendering::set_preferences(was);
}

#[test]
fn text_controls_apply_immediately_and_raster_reset_keeps_heading_weight() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was_raster = koru_draw::text_rendering::current();
    let was_weight = theme::heading_weight();
    koru_draw::text_rendering::set(koru_settings::TextRendering::default());
    theme::set_heading_weight(600);
    let mut surface = koru();
    let choose = |surface: &mut SettingsSurface, word| {
        crate::tests::press_on(
            surface,
            if word == "500" {
                PageId::Editor
            } else {
                PageId::Appearance
            },
            word,
        )
    };
    assert!(choose(&mut surface, "500"));
    assert_eq!(theme::headings_font().weight_for(Some(1)), 500.0);
    assert_eq!(theme::headings_font().weight_for(Some(6)), 500.0);
    assert!(choose(&mut surface, "1.5"));
    assert_eq!(koru_draw::text_rendering::current().gamma, 1.5);
    assert!(choose(&mut surface, "MSAA8"));
    assert_eq!(
        koru_draw::text_rendering::current().antialiasing,
        koru_settings::TextAntialiasing::Msaa8
    );
    assert_eq!(koru_draw::text_rendering::current().gamma, 1.5);
    assert!(choose(&mut surface, "Restore defaults"));
    assert_eq!(
        koru_draw::text_rendering::current(),
        koru_settings::TextRendering::defaults(theme::is_dark())
    );
    assert_eq!(theme::heading_weight(), 500);
    koru_draw::text_rendering::set(was_raster);
    theme::set_heading_weight(was_weight);
}
use crate::page::Block;
use crate::tests::{
    GLOBALS, flip, goto, is_active, koru, labels, lines, page_lines, press, press_rect, rect_of,
    surface, swatches, switch_on,
};
use crate::{Availability, PageId, Request, Sections, SettingsSurface, VoiceFacts};
use koru_draw::geometry::Rect;
use koru_draw::theme;
use koru_settings::{
    CloseBehaviorChoice, DictationGesture, DictationInput, DictationLanguage, DictationTier,
    GlobalSettings,
};

#[test]
fn bots_capacity_is_positive_resettable_and_sent_to_the_existing_host_owner() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Bots);
    assert!(switch_on(&mut surface, "Use the automatic limit"));
    assert!(flip(&mut surface, "Use the automatic limit"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetBotsCapacity(Some(1))]
    );
    surface.relayout();
    let stepper = |surface: &SettingsSurface| {
        surface
            .laid
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Card(card) => card.rows.iter().find_map(|row| match row.widget {
                    crate::page::Widget::Stepper {
                        control,
                        less,
                        more,
                        ..
                    } => Some((control, less, more)),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap()
    };
    let (control, less, more) = stepper(&surface);
    assert!(less.is_none() && more.is_some());
    press_rect(&mut surface, control.more);
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetBotsCapacity(Some(2))]
    );
    surface.set_bots_capacity(Some(u32::MAX));
    surface.relayout();
    assert!(stepper(&surface).2.is_none());
    assert!(flip(&mut surface, "Use the automatic limit"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetBotsCapacity(None)]
    );
    assert!(!Sections::terminal().pages().contains(&PageId::Bots));
    for lang in koru_i18n::Lang::ALL {
        assert!(PageId::Bots.matches(
            lang,
            koru_i18n::t(lang, koru_i18n::Key::BotsEngineCapacityLabel)
        ));
    }
}

#[test]
fn bots_capacity_uses_one_field_patch_and_reconciles_a_refusal() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface =
        SettingsSurface::with_links(Sections::koru(), crate::SettingsLinks::inert(true, false));
    surface.perform(crate::action::Action::BotsCapacity(Some(3)));
    assert!(surface.take_requests().is_empty());
    let patch = surface.links.take_outstanding_global().unwrap();
    assert_eq!(patch.bots_session_capacity, koru_settings::Field::Set(3));
    assert_eq!(patch.start_on_login, None);
    surface.perform(crate::action::Action::BotsCapacity(Some(4)));
    surface.adopt_global(&GlobalSettings {
        bots_session_capacity: Some(2),
        ..Default::default()
    });
    assert_eq!(surface.global.bots_session_capacity, Some(2));
    assert!(surface.notice().is_some());
    surface.perform(crate::action::Action::BotsCapacity(None));
    assert_eq!(
        surface
            .links
            .take_outstanding_global()
            .unwrap()
            .bots_session_capacity,
        koru_settings::Field::Clear
    );
    surface.perform(crate::action::Action::BotsCapacity(Some(0)));
    assert!(surface.links.take_outstanding_global().is_none());
}

/// The names every setting is found under. If one disappears, a setting
/// disappeared with it.
const ROWS: [&str; 17] = [
    "Icon style",
    "Theme",
    "Density",
    "Pinned tabs",
    "App font",
    "Body",
    "Headings",
    "Code",
    "Color",
    "Shape",
    "Page width for new documents",
    "apply to all",
    "Microphone",
    "Speech model",
    "Start Koru when you log in",
    "When the last window closes",
    "Voice input",
];

#[test]
fn every_setting_is_still_drawn_somewhere() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let surface = koru();
    let drawn = lines(&surface);
    for row in ROWS {
        assert!(
            drawn.iter().any(|line| line == row),
            "the `{row}` row is gone: {drawn:?}"
        );
    }
    for role in FontRole::ALL {
        assert!(
            drawn
                .iter()
                .any(|line| line == role.row_label(koru_i18n::Lang::En)),
            "the `{}` picker is gone",
            role.label()
        );
    }
}

#[test]
fn the_first_minutes_link_opens_the_voice_card() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_viewport(1000.0, 400.0);
    assert_eq!(surface.page(), PageId::Appearance);
    assert!(surface.scroll_to_voice());
    assert_eq!(surface.page(), PageId::Voice);
    assert_eq!(surface.scroll, 0.0);
    assert_eq!(surface.take_requests(), vec![Request::AskVoiceDevices]);
    surface.relayout();
    assert!(
        surface
            .laid
            .anchors
            .iter()
            .any(|(anchor, _)| *anchor == crate::page::Anchor::Voice)
    );
}

#[test]
fn files_ocr_menu_link_reveals_the_reader_card() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_viewport(1000.0, 400.0);
    surface.set_reader(Some(crate::ReaderRow {
        status: crate::ReaderStatus::NotDownloaded {
            megabytes: None,
            offline: false,
            ended: None,
        },
        languages: Vec::new(),
        items: Vec::new(),
        more: 0,
        partly: Vec::new(),
        partly_more: 0,
        not_here: 0,
    }));
    surface.scroll_to_reader();
    assert_eq!(surface.page(), PageId::Editor);
    let anchor = surface
        .laid
        .anchors
        .iter()
        .find(|(anchor, _)| *anchor == crate::page::Anchor::Reader)
        .unwrap()
        .1;
    let title_top = anchor - crate::Card::TITLE_H - crate::Card::TITLE_GAP;
    assert!((title_top - surface.scroll - crate::page::TOP).abs() < 0.01);
}

// ------------------------------------------------ the live-global rows persist
//
// Each of these writes the same process global welcome wrote, which is what the
// shell's per-field patch reads.

#[test]
fn the_theme_tiles_move_the_live_theme() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::theme_preference();
    let mut surface = koru();
    for (label, expected) in [
        ("Dark", theme::ThemePreference::Dark),
        ("Light", theme::ThemePreference::Light),
        ("System", theme::ThemePreference::System),
    ] {
        assert!(press(&mut surface, label));
        assert_eq!(theme::theme_preference(), expected, "{label}");
        surface.relayout();
        assert!(is_active(&surface, label), "{label} reads as chosen");
    }
    theme::set_theme_preference(was);
}

#[test]
fn the_caret_shape_moves_the_live_caret() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let (was_w, was_h) = (theme::caret_width(), theme::caret_height());
    let mut surface = koru();
    assert!(press(&mut surface, "Thick"));
    assert_eq!(theme::caret_width(), theme::CaretWidth::Thick);
    assert!(press(&mut surface, "Tall"));
    assert_eq!(theme::caret_height(), theme::CaretHeight::Tall);
    theme::set_caret_width(was_w);
    theme::set_caret_height(was_h);
}

/// The swatches carry no words, so they are pressed by their rect.
#[test]
fn the_caret_color_swatches_move_the_live_color() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::caret_color();
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    surface.relayout();
    let rects = swatches(&surface, "Color");
    assert_eq!(rects.len(), theme::CaretColor::ALL.len());
    for (index, color) in theme::CaretColor::ALL.into_iter().enumerate() {
        assert!(press_rect(&mut surface, rects[index]));
        assert_eq!(theme::caret_color(), color);
        surface.relayout();
    }
    theme::set_caret_color(was);
}

#[test]
fn the_density_row_moves_the_live_density() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::density();
    let mut surface = koru();
    assert!(press(&mut surface, "Compact"));
    assert_eq!(theme::density(), theme::Density::Compact);
    assert!(press(&mut surface, "Normal"));
    assert_eq!(theme::density(), theme::Density::Normal);
    theme::set_density(was);
}

/// **Two densities on offer, and a stored third still reads.** *Comfortable*
/// is not offered any more, but the setting's format did not change: a
/// person whose saved value is Comfortable keeps it until they pick another,
/// and the row ticks neither rather than pretending.
#[test]
fn comfortable_is_not_offered_and_a_stored_one_ticks_neither() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::density();
    theme::set_density(theme::Density::Comfortable);
    let mut surface = koru();
    assert!(goto(&mut surface, "Compact"));
    assert!(!labels(&surface).iter().any(|l| l == "Comfortable"));
    assert!(!is_active(&surface, "Compact"));
    assert!(!is_active(&surface, "Normal"));
    assert_eq!(theme::density(), theme::Density::Comfortable);
    theme::set_density(was);
}

#[test]
fn icon_style_changes_live_and_survives_reopening_the_page() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = koru_draw::icons::active_pack();
    let mut surface = koru();
    for pack in koru_draw::icons::IconPack::ALL {
        assert!(press(&mut surface, pack.label()));
        assert_eq!(koru_draw::icons::active_pack(), pack);
        let reopened = koru();
        assert!(is_active(&reopened, pack.label()));
    }
    koru_draw::icons::set_icon_pack(was);
}

#[test]
fn icon_style_dropdown_accepts_keyboard_selection_and_escape() {
    use koru_draw::icons::{self, IconPack};
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = icons::active_pack();
    icons::set_icon_pack(IconPack::Phosphor);
    let mut surface = koru();
    let field = rect_of(&surface, "Phosphor").unwrap();
    assert!(press_rect(&mut surface, field));
    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(
        icons::active_pack(),
        IconPack::Phosphor,
        "preview must not persist"
    );
    assert_eq!(icons::rendered_pack(), IconPack::Tabler);
    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty()));
    assert_eq!(icons::active_pack(), IconPack::Tabler);
    assert!(press_rect(&mut surface, field));
    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty()
    ));
    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()));
    assert_eq!(icons::active_pack(), IconPack::Tabler);
    assert_eq!(
        icons::rendered_pack(),
        IconPack::Tabler,
        "Escape cancels the preview"
    );
    icons::set_icon_pack(was);
}

#[test]
fn hovering_icon_styles_previews_and_dismissal_restores_the_saved_choice() {
    use koru_draw::icons::{self, IconPack};
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = icons::active_pack();
    icons::set_icon_pack(IconPack::Tabler);
    let mut surface = koru();
    let field = rect_of(&surface, "Tabler").unwrap();
    for dismissal in 0..4 {
        assert!(press_rect(&mut surface, field));
        let open = surface.open.as_ref().unwrap();
        let index = open
            .menu
            .items()
            .iter()
            .position(|item| item.label == "Remix")
            .unwrap();
        let (x, y) = open.menu.item_rect(surface.viewport, index).centre();
        surface.mouse_move(x, y);
        assert_eq!(icons::rendered_pack(), IconPack::Remix);
        assert_eq!(icons::active_pack(), IconPack::Tabler);
        assert!(
            is_active(&surface, "Tabler"),
            "the checkmark remains on the saved choice"
        );
        match dismissal {
            0 => {
                surface.mouse_down(0.0, 0.0);
            }
            1 => surface.focus_search(),
            2 => surface.dismiss_menu(),
            _ => {
                drop(surface);
                surface = koru();
            }
        }
        assert_eq!(icons::rendered_pack(), IconPack::Tabler);
    }
    icons::set_icon_pack(was);
}

#[test]
fn an_older_menu_cannot_overwrite_or_clear_a_newer_preview() {
    use koru_draw::icons::{self, IconPack, IconPreview};
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = icons::active_pack();
    icons::set_icon_pack(IconPack::Phosphor);
    let mut old = IconPreview::new(IconPack::Tabler);
    let new = IconPreview::new(IconPack::Lucide);
    old.set(IconPack::Phosphor);
    drop(old);
    assert_eq!(icons::rendered_pack(), IconPack::Lucide);
    drop(new);
    assert_eq!(icons::rendered_pack(), IconPack::Phosphor);
    let preview = IconPreview::new(IconPack::Lucide);
    icons::set_icon_pack(IconPack::Tabler);
    drop(preview);
    assert_eq!(icons::rendered_pack(), IconPack::Tabler);
    icons::set_icon_pack(was);
}

/// The dropdown that sets `role`'s family.
fn font_field(surface: &SettingsSurface, role: FontRole) -> Rect {
    surface
        .laid
        .dropdowns
        .iter()
        .find(|dropdown| {
            dropdown.options.iter().any(|(action, _)| {
                matches!(action, crate::action::Action::Font(found, _) if *found == role)
            })
        })
        .expect("each font role has its own dropdown")
        .field
}

/// Press the option labelled `label` in `role`'s list.
fn choose_in(surface: &mut SettingsSurface, role: FontRole, label: &str) {
    surface.show_page(match role {
        FontRole::App | FontRole::Chat => PageId::Appearance,
        FontRole::Body | FontRole::Headings | FontRole::Code => PageId::Editor,
    });
    surface.relayout();
    assert!(press_rect(surface, font_field(surface, role)));
    let open = surface.open.as_ref().expect("the list is open");
    let item = open
        .menu
        .items()
        .iter()
        .position(|option| option.label == label)
        .unwrap_or_else(|| panic!("{role:?} offers {label}"));
    let (x, y) = open.menu.item_rect(surface.viewport, item).centre();
    assert!(surface.mouse_down(x, y));
}

/// Each font role is its own dropdown; choosing in one moves that role only.
/// Compared as settings: the chat's *face* follows the app font's until it
/// is chosen, and that is not the chat's setting moving.
#[test]
fn every_font_picker_moves_its_own_role_and_no_other() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let setting = |role: FontRole| theme::font_setting(role.slot());
    let before: Vec<_> = FontRole::ALL.into_iter().map(setting).collect();
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    let wanted = theme::FontChoice::Lora;
    for (index, role) in FontRole::ALL.into_iter().enumerate() {
        choose_in(&mut surface, role, wanted.label());
        assert_eq!(role.current(), wanted, "{role:?}");
        for (other, was) in FontRole::ALL.into_iter().zip(&before).skip(index + 1) {
            assert_eq!(setting(other), *was, "{other:?} moved with {role:?}");
        }
    }
    for (role, was) in FontRole::ALL.into_iter().zip(before) {
        theme::set_font_setting(role.slot(), was);
    }
}

/// **The Chat font row** (koru-ai D79): beside the App font, *Same as
/// documents* first and ticked until a family is chosen; while it follows,
/// the chat draws the documents' body font and moves with it, not with the
/// app font (2026-12-01: "consistent across chats and documents"); a family
/// chosen holds whatever the body font does; and *Same as documents* takes
/// it back.
#[test]
fn the_chat_font_follows_the_body_font_until_a_family_is_chosen() {
    use koru_settings::FontSetting;
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = (
        theme::font_setting(theme::FontSlot::Ui),
        theme::font_setting(theme::FontSlot::Chat),
        theme::font_setting(theme::FontSlot::Body),
    );
    theme::set_font_setting(theme::FontSlot::Chat, FontSetting::FollowDefault);
    theme::set_ui_font(theme::FontChoice::Inter);
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    surface.relayout();

    let drawn = lines(&surface);
    let app = drawn
        .iter()
        .position(|line| line == "App font")
        .expect("App font");
    let chat = drawn
        .iter()
        .position(|line| line == "Chat font")
        .expect("Chat font");
    assert!(chat > app, "beside the app font, after it: {drawn:?}");
    let chat_list = surface
        .laid
        .dropdowns
        .iter()
        .find(|dropdown| {
            matches!(
                dropdown.options.first(),
                Some((
                    crate::action::Action::FontSetting(FontRole::Chat, FontSetting::FollowDefault),
                    _
                ))
            )
        })
        .expect("the chat's list opens with Same as documents");
    let ticked: Vec<_> = chat_list
        .options
        .iter()
        .filter(|(_, option)| option.selected)
        .map(|(_, option)| option.label.as_str())
        .collect();
    assert_eq!(
        ticked,
        ["Same as documents"],
        "not the face it happens to draw"
    );

    choose_in(
        &mut surface,
        FontRole::Body,
        theme::FontChoice::Poppins.label(),
    );
    assert_eq!(theme::chat_font(), theme::FontChoice::Poppins, "it follows");
    choose_in(
        &mut surface,
        FontRole::App,
        theme::FontChoice::Manrope.label(),
    );
    assert_eq!(
        theme::chat_font(),
        theme::FontChoice::Poppins,
        "not the app font"
    );
    assert_eq!(
        theme::font_setting(theme::FontSlot::Chat),
        FontSetting::FollowDefault
    );

    choose_in(
        &mut surface,
        FontRole::Chat,
        theme::FontChoice::Lora.label(),
    );
    assert_eq!(theme::chat_font(), theme::FontChoice::Lora);
    assert_eq!(
        theme::body_font(),
        theme::FontChoice::Poppins,
        "documents keep their own"
    );
    choose_in(
        &mut surface,
        FontRole::Body,
        theme::FontChoice::Nunito.label(),
    );
    assert_eq!(
        theme::chat_font(),
        theme::FontChoice::Lora,
        "a choice holds"
    );

    choose_in(&mut surface, FontRole::Chat, "Same as documents");
    assert_eq!(
        theme::font_setting(theme::FontSlot::Chat),
        FontSetting::FollowDefault
    );
    assert_eq!(theme::chat_font(), theme::FontChoice::Nunito);

    theme::set_font_setting(theme::FontSlot::Ui, was.0);
    theme::set_font_setting(theme::FontSlot::Chat, was.1);
    theme::set_font_setting(theme::FontSlot::Body, was.2);
}

/// Font options are set in their own face — the point of a font picker.
#[test]
fn every_font_option_is_set_in_its_own_face() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    surface.relayout();
    let app_font = surface
        .laid
        .dropdowns
        .iter()
        .find(|dropdown| {
            matches!(
                dropdown.options.first(),
                Some((crate::action::Action::Font(FontRole::App, _), _))
            )
        })
        .expect("the app font dropdown");
    // The family rows; *More fonts…* opens a picker rather than naming one.
    for (action, option) in &app_font.options {
        let crate::action::Action::Font(_, family) = action else {
            continue;
        };
        assert_eq!(option.label, family.label());
        assert_eq!(option.font_stack, Some(family.stack()));
    }
}

#[test]
fn the_page_width_row_moves_the_live_default_view_mode() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::default_view_mode();
    let mut surface = koru();
    assert!(press(&mut surface, "Narrow"));
    assert_eq!(theme::default_view_mode(), theme::ViewMode::Narrow);
    assert_eq!(surface.view_mode(), theme::ViewMode::Narrow);
    theme::set_default_view_mode(was);
}

/// The row follows the live default, not a stale copy of `Settings`.
#[test]
fn the_page_width_row_follows_the_live_default_not_a_stale_field() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::default_view_mode();
    theme::set_default_view_mode(theme::ViewMode::Page);
    let mut surface = koru();
    surface.adopt_preferences(
        theme::ViewMode::Full,
        None,
        false,
        CloseBehaviorChoice::default(),
    );
    surface.show_page(PageId::Editor);
    surface.relayout();
    assert!(
        is_active(&surface, "Page"),
        "a stale Full copy must not restyle the row"
    );
    assert!(!is_active(&surface, "Full"));
    theme::set_default_view_mode(was);
}

/// The page background is a Page concept: in Narrow or Full it would be a
/// control that does nothing, so it is absent rather than dead.
#[test]
fn the_page_background_is_offered_only_in_page_mode() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::default_view_mode();
    let mut surface = koru();
    surface.show_page(PageId::Editor);
    theme::set_default_view_mode(theme::ViewMode::Page);
    surface.relayout();
    assert_eq!(swatches(&surface, "Page background").len(), 4);
    theme::set_default_view_mode(theme::ViewMode::Full);
    surface.relayout();
    assert!(swatches(&surface, "Page background").is_empty());
    theme::set_default_view_mode(was);
}

// -------------------------------------------------------- the host-drained rows

#[test]
fn the_pinned_tabs_row_moves_the_value_the_host_captures() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(press(&mut surface, "Icon and title"));
    assert!(surface.pinned_show_title());
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetPinnedShowTitle(true)]
    );
    assert!(press(&mut surface, "Icon and title"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetPinnedShowTitle(true)],
        "the chosen option re-applies to existing pins"
    );
    assert!(press(&mut surface, "Icon only"));
    assert!(!surface.pinned_show_title());
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetPinnedShowTitle(false)]
    );
}

#[test]
fn the_closing_row_asks_the_host_to_record_the_choice() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(press(&mut surface, "Quit"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetCloseBehavior(CloseBehaviorChoice::Quit)]
    );
    assert_eq!(surface.close_behavior(), CloseBehaviorChoice::Quit);
    // Choosing what is already chosen asks for nothing.
    assert!(press(&mut surface, "Quit"));
    assert!(surface.take_requests().is_empty());
    // And the sentence under the row says what the choice means.
    surface.relayout();
    assert!(
        page_lines(&surface)
            .iter()
            .any(|line| line.starts_with("Koru quits"))
    );
}

#[test]
fn the_page_background_offers_every_color_and_selects_directly() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let was = theme::default_view_mode();
    theme::set_default_view_mode(theme::ViewMode::Page);
    surface.show_page(PageId::Editor);
    surface.relayout();
    let colors = swatches(&surface, "Page background");
    assert_eq!(colors.len(), 4);
    let rect = colors[2];
    assert!(press_rect(&mut surface, rect));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetCanvasBackground(Some(
            theme::canvas_presets()[1]
        ))]
    );
    surface.set_canvas_background(Some([1, 2, 3, 255]));
    assert_eq!(surface.canvas_background(), Some([1, 2, 3, 255]));
    theme::set_default_view_mode(was);
}

#[test]
fn clearing_the_personal_dictionary_is_a_host_request() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(press(&mut surface, "Clear…"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::ClearPersonalDictionary]
    );
}

#[test]
fn the_spelling_switch_asks_the_host_and_hides_the_language_while_off() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_spelling(
        true,
        koru_settings::LanguageChoice::default(),
        vec![(
            koru_settings::LanguageChoice::default(),
            "Automatic".to_owned(),
        )],
        None,
    );
    assert!(goto(&mut surface, "Automatic"), "the language row is shown");
    assert!(flip(&mut surface, "Check spelling while typing"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetSpellcheckEnabled(false)]
    );
    surface.relayout();
    assert!(
        rect_of(&surface, "Automatic").is_none(),
        "no language to choose for a check that is off"
    );
}

/// **Link previews** are on until the person turns them off, and the switch
/// asks the host rather than writing anything itself: the host feeds every
/// chat it owns.
#[test]
fn the_link_previews_switch_starts_on_and_asks_the_host() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(surface.link_previews(), "on by default");
    assert!(flip(&mut surface, "Link previews"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetLinkPreviews(false)]
    );
    assert!(!surface.link_previews());
    assert!(surface.set_link_previews(true), "the host's value moves it");
    assert!(
        !surface.set_link_previews(true),
        "and the same value does not"
    );
}

// -------------------------------------------------------------------- voice

#[test]
fn every_voice_row_asks_the_host_to_perform_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    for (label, expected) in [
        (
            "English",
            vec![Request::SetVoiceLanguage(DictationLanguage::parse("en"))],
        ),
        (
            "Yeti Nano",
            vec![
                Request::AskVoiceDevices,
                Request::SetVoiceInput(DictationInput::parse("Yeti Nano")),
            ],
        ),
        (
            "High accuracy",
            vec![Request::SetVoiceTier(DictationTier::HighAccuracy)],
        ),
        (
            "Toggle",
            vec![Request::SetVoiceGesture(DictationGesture::Toggle)],
        ),
        ("Remove", vec![Request::RemoveVoiceModels]),
        ("Revoke", vec![Request::RevokeVoiceConsent]),
    ] {
        assert!(press(&mut surface, label), "{label}");
        assert_eq!(surface.take_requests(), expected, "{label}");
    }
}

#[test]
fn opening_microphone_dropdown_asks_for_devices_and_refreshes_in_place() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let mut initial = crate::tests::voice_facts();
    initial.inputs = vec![(DictationInput::SystemDefault, "System default".to_owned())];
    surface.set_voice_facts(initial.clone());
    surface.show_page(PageId::Voice);
    assert_eq!(surface.take_requests(), vec![Request::AskVoiceDevices]);
    surface.relayout();

    // Opening the Microphone dropdown triggers a fresh device enumeration.
    let mic_dropdown = surface
        .laid
        .dropdowns
        .iter()
        .position(|d| {
            d.options
                .iter()
                .any(|(action, _)| matches!(action, crate::Action::VoiceInput(_)))
        })
        .expect("microphone dropdown");
    let field = surface.laid.dropdowns[mic_dropdown].field;
    let (x, y) = field.centre();
    assert!(surface.mouse_down(x, y));
    assert!(surface.menu_open());
    assert_eq!(surface.take_requests(), vec![Request::AskVoiceDevices]);
    assert_eq!(surface.open.as_ref().unwrap().actions.len(), 1);

    // When a USB microphone arrives while the picker is open, the open menu
    // updates in place rather than staying stale.
    let mut updated = initial;
    updated
        .inputs
        .push((DictationInput::parse("Yeti X"), "Yeti X".to_owned()));
    surface.set_voice_facts(updated);
    surface.relayout();
    assert!(surface.menu_open());
    assert_eq!(surface.open.as_ref().unwrap().actions.len(), 2);
}

/// The model button is derived from the host's reading, never from a stored
/// flag: the same press installs when nothing is installed.
#[test]
fn the_model_button_installs_when_nothing_is_installed() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let mut facts = crate::tests::voice_facts();
    facts.model_line = "Not installed — dictation offers the download".to_owned();
    facts.model_action = "Install…".to_owned();
    facts.model_removes = false;
    surface.set_voice_facts(facts);
    assert!(press(&mut surface, "Install…"));
    assert_eq!(surface.take_requests(), vec![Request::InstallVoiceModels]);
}

/// A switched-off installation says so rather than drawing controls that lead
/// nowhere.
#[test]
fn a_switched_off_installation_draws_the_sentence_and_no_controls() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let mut facts = crate::tests::voice_facts();
    facts.blocked =
        Some("Voice input is switched off on this installation (KORU_VOICE_DISABLED).".to_owned());
    surface.set_voice_facts(facts);
    let drawn = lines(&surface);
    assert!(
        drawn
            .iter()
            .any(|line| line.contains("KORU_VOICE_DISABLED"))
    );
    assert!(
        !goto(&mut surface, "High accuracy"),
        "no quality picker on a switched-off installation"
    );
    assert!(!goto(&mut surface, "Remove"));
}

/// A host that has said nothing about dictation draws no voice card at all.
#[test]
fn a_host_that_says_nothing_about_voice_gets_no_voice_card() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = surface(Sections::koru());
    surface.set_voice_facts(VoiceFacts::default());
    assert!(!lines(&surface).iter().any(|line| line == "Voice input"));
}

/// Revoking is a promise being withdrawn, so the row exists only while there is
/// one to withdraw.
#[test]
fn the_revoke_row_is_absent_without_a_consent_record() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let mut facts = crate::tests::voice_facts();
    facts.consent_granted = false;
    surface.set_voice_facts(facts);
    assert!(!goto(&mut surface, "Revoke"));
}

// ------------------------------------------------------------- start on login

/// The one Global row this surface patches itself: it has no process global and
/// no window mirror, so there is nothing else that could carry it.
#[test]
fn start_on_login_patches_the_field_and_nothing_else() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = crate::SettingsSurface::with_links(
        Sections::koru(),
        crate::SettingsLinks::inert(true, false),
    );
    surface.set_viewport(1000.0, 700.0);
    surface.set_voice_facts(crate::tests::voice_facts());
    surface.set_renderer(crate::tests::renderer_row());
    assert!(flip(&mut surface, "Start Koru when you log in"));
    assert!(surface.global.start_on_login, "applied at once");
    let outstanding = surface
        .links
        .take_outstanding_global()
        .expect("the patch was sent");
    assert_eq!(outstanding.start_on_login, Some(true));
    assert!(
        !outstanding.touches_roaming(),
        "a start-on-login patch never restages preferences.conf"
    );
}

/// The switch draws what the authority says, not what this window last pressed.
#[test]
fn start_on_login_draws_the_authoritative_value() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(!switch_on(&mut surface, "Start Koru when you log in"));
    surface.adopt_global(&GlobalSettings {
        start_on_login: true,
        ..GlobalSettings::default()
    });
    assert!(switch_on(&mut surface, "Start Koru when you log in"));
}

/// Dimmed, but still there: a read-only surface shows the last authoritative
/// values rather than blanking or guessing.
#[test]
fn a_read_only_surface_still_shows_its_values() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.adopt_global(&GlobalSettings {
        start_on_login: true,
        ..GlobalSettings::default()
    });
    surface.set_availability(Availability::Down);
    assert!(switch_on(&mut surface, "Start Koru when you log in"));
}

/// A missing dictionary says what is missing and offers the download; while
/// it runs there is nothing to press.
#[test]
fn a_missing_dictionary_offers_its_download() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_dictionary(Some(crate::DictionaryRow {
        line: "The English (US) dictionary is missing (0.6 MB).".to_owned(),
        action: Some("Download".to_owned()),
    }));
    assert!(press(&mut surface, "Download"));
    assert_eq!(surface.take_requests(), vec![Request::DownloadDictionary]);

    surface.set_dictionary(Some(crate::DictionaryRow {
        line: "Downloading the English (US) dictionary — 0.3 of 0.6 MB".to_owned(),
        action: None,
    }));
    assert!(lines(&surface).iter().any(|l| l.starts_with("Downloading")));
    assert!(!goto(&mut surface, "Download"));

    surface.set_dictionary(None);
    assert!(!lines(&surface).iter().any(|l| l == "Dictionary"));
}

/// *Apply to all* is a link ending the page-width sentence: pressing it asks
/// the host, and the link then says it was done.
#[test]
fn the_apply_to_all_link_asks_the_host_and_then_says_so() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(press(&mut surface, "apply to all"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::ApplyLayoutToAllDocuments]
    );
    surface.relayout();
    assert!(
        page_lines(&surface)
            .iter()
            .any(|l| l == "applied to all documents")
    );
}

/// The personal dictionary's row says how many words it holds.
#[test]
fn the_personal_dictionary_counts_its_words() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Editor);
    for (words, line) in [
        (Some(0), "Empty."),
        (Some(1), "1 word you've told Koru to accept."),
        (Some(12), "12 words you've told Koru to accept."),
    ] {
        surface.set_personal_dictionary_words(words);
        surface.relayout();
        assert!(page_lines(&surface).iter().any(|l| l == line), "{line}");
    }
    assert!(labels(&surface).iter().any(|l| l == "Clear…"));
}

/// The voice shortcut's chord sits in a key chip beside the row's name.
#[test]
fn the_voice_shortcut_wears_its_chord_as_a_key_chip() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Voice);
    surface.relayout();
    let chip = surface.laid.blocks.iter().find_map(|block| match block {
        Block::Card(card) => card
            .rows
            .iter()
            .find(|row| row.label == "Shortcut")
            .and_then(|row| row.chip.clone()),
        _ => None,
    });
    assert!(chip.is_some_and(|chord: String| !chord.is_empty()));
}

/// Advanced is always unfolded: a plain card title, the renderer row under
/// it, and no *Show* / *Hide* link or summary line.
#[test]
fn advanced_is_always_shown() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::System);
    surface.relayout();
    let drawn = page_lines(&surface);
    assert!(drawn.iter().any(|l| l == "Advanced"), "{drawn:?}");
    assert!(
        !drawn
            .iter()
            .any(|l| l.contains("Nothing here needs attention"))
    );
    assert!(labels(&surface).iter().any(|l| l == "Vulkan"));
    assert!(!labels(&surface).iter().any(|l| l == "Show" || l == "Hide"));
}

/// *Document fonts* ends its title line with *Preview in sample document*,
/// and pressing it asks the host for the sample — a request, because only a
/// host with panes can put a page beside this one.
#[test]
fn document_fonts_links_to_the_sample_document() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Editor);
    surface.relayout();
    let link = "Preview in sample document";
    let caption = surface.laid.blocks.iter().find_map(|block| match block {
        Block::Caption {
            title,
            link: Some((text, _, _)),
            ..
        } if title == "Document fonts" => Some((title.clone(), text.clone())),
        _ => None,
    });
    assert_eq!(
        caption,
        Some(("Document fonts".to_owned(), link.to_owned()))
    );
    assert!(press(&mut surface, link));
    assert_eq!(surface.take_requests(), vec![Request::OpenSampleDocument]);
}

/// A host that cannot open a sample gets the plain title and no link that
/// would do nothing.
#[test]
fn a_host_without_a_sample_document_draws_no_link() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.offer_sample_document(false);
    surface.show_page(PageId::Editor);
    surface.relayout();
    assert!(page_lines(&surface).iter().any(|l| l == "Document fonts"));
    assert!(!goto(&mut surface, "Preview in sample document"));
}

// ---------------------------------------------------------------- privacy

/// **The withdrawal the opt-in contract requires** (2026-10-11): a switch on
/// the System page whenever the host has a record to show, which moves at once
/// and leaves the write to the host.
#[test]
fn the_usage_data_switch_shows_the_record_and_asks_the_host_to_change_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let label = "Share anonymous usage data";
    assert!(
        !lines(&surface).iter().any(|line| line == "Privacy"),
        "no record read, no Privacy card"
    );

    assert!(surface.set_telemetry_consent(Some(true)));
    assert!(!surface.set_telemetry_consent(Some(true)), "nothing moved");
    assert!(switch_on(&mut surface, label));
    assert!(flip(&mut surface, label));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetTelemetryConsent(false)],
        "withdrawing is the host's to perform, off the event loop"
    );
    assert!(
        !switch_on(&mut surface, label),
        "the switch moves under the hand"
    );

    // Unanswered draws off, and turning it on asks for a yes.
    surface.set_telemetry_consent(Some(false));
    assert!(flip(&mut surface, label));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetTelemetryConsent(true)]
    );

    // A host whose record says something else puts it back.
    assert!(switch_on(&mut surface, label), "moved to on under the hand");
    surface.set_telemetry_consent(Some(false));
    assert!(
        !switch_on(&mut surface, label),
        "and back to what the record holds"
    );
}

#[test]
fn the_usage_data_switch_lives_on_the_system_page_and_is_found_by_search() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_telemetry_consent(Some(false));
    surface.show_page(PageId::System);
    surface.relayout();
    assert!(
        page_lines(&surface).iter().any(|line| line == "Privacy"),
        "the card is titled Privacy, on the System page"
    );
    assert_eq!(
        crate::tests::switch(&surface, "Share anonymous usage data").map(|(_, on)| on),
        Some(false)
    );
    for word in ["privacy", "telemetry", "usage"] {
        assert!(
            PageId::System.matches(koru_i18n::Lang::En, word),
            "a search for `{word}` keeps the System page"
        );
    }
}

// ---------------------------------------------------------------- app menu

/// Linux's *Show Koru in the app menu*: drawn only when the host has a reading,
/// moved at once, and written by the host, whose reading puts it back if the
/// file did not change.
#[test]
fn the_app_menu_switch_shows_the_file_and_asks_the_host_to_change_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let label = "Show Koru in the app menu";
    surface.show_page(PageId::System);
    surface.relayout();
    assert_eq!(
        crate::tests::switch(&surface, label),
        None,
        "no app menu on this platform, no row"
    );

    assert!(surface.set_app_menu_entry(Some(false)));
    assert!(!surface.set_app_menu_entry(Some(false)), "nothing moved");
    surface.relayout();
    assert!(!switch_on(&mut surface, label));
    assert!(flip(&mut surface, label));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetAppMenuEntry(true)]
    );
    assert!(
        switch_on(&mut surface, label),
        "the switch moves under the hand"
    );

    // The file was not written: the host's reading puts it back.
    surface.set_app_menu_entry(Some(false));
    assert!(!switch_on(&mut surface, label));
    for word in ["app menu", "launcher", "dock"] {
        assert!(
            PageId::System.matches(koru_i18n::Lang::En, word),
            "a search for `{word}` keeps the System page"
        );
    }
}

// ------------------------------------------------- dictation into other apps

const DICTATE: &str = "Dictate into other apps";

fn with_other_apps(start_on_login: bool, shortcut: Option<&str>) -> crate::SettingsSurface {
    let mut surface = crate::SettingsSurface::with_links(
        Sections::koru(),
        crate::SettingsLinks::inert(true, false),
    );
    surface.set_viewport(1000.0, 700.0);
    surface.set_voice_facts(crate::tests::voice_facts());
    surface.set_renderer(crate::tests::renderer_row());
    surface.set_other_apps(Some(crate::OtherApps {
        start_on_login,
        shortcut: shortcut.map(str::to_owned),
    }));
    surface
}

fn voice_lines(surface: &mut crate::SettingsSurface) -> Vec<String> {
    surface.show_page(PageId::Voice);
    surface.relayout();
    page_lines(surface)
}

/// The card is the Agent's to offer: a host whose Agent takes no machine-wide
/// input says nothing, and nothing is drawn.
#[test]
fn dictation_into_other_apps_is_drawn_only_when_the_agent_offers_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let drawn = |surface: &mut crate::SettingsSurface| {
        voice_lines(surface).iter().any(|line| line == DICTATE)
    };
    assert!(!drawn(&mut surface));
    assert!(surface.set_other_apps(Some(crate::OtherApps::default())));
    assert!(drawn(&mut surface));
    assert!(
        voice_lines(&mut surface)
            .iter()
            .any(|line| line == "Other apps")
    );
    assert!(surface.set_other_apps(None));
    assert!(!drawn(&mut surface));
}

/// **The first switch-on also starts the Agent at sign-in**, where that is the
/// Agent's to do, and says so before it is pressed. After that the two are
/// separate switches.
#[test]
fn the_first_switch_on_also_starts_the_agent_at_sign_in() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = with_other_apps(true, Some("Ctrl+Shift+D"));
    assert!(
        voice_lines(&mut surface)
            .iter()
            .any(|line| line.contains("starts silently with Windows"))
    );
    assert!(flip(&mut surface, DICTATE));
    assert_eq!(surface.global.global_dictation_enabled, Some(true));
    let first = surface.links.take_outstanding_global().unwrap();
    assert_eq!(first.global_dictation_enabled, Some(true));
    assert_eq!(first.start_on_login, Some(true));
    assert!(
        !voice_lines(&mut surface)
            .iter()
            .any(|line| line.contains("starts silently with Windows"))
    );

    assert!(switch_on(&mut surface, DICTATE));
    assert!(flip(&mut surface, DICTATE));
    assert!(!switch_on(&mut surface, DICTATE));
    let off = surface.links.take_outstanding_global().unwrap();
    assert_eq!(off.global_dictation_enabled, Some(false));
    assert_eq!(off.start_on_login, None);

    assert!(flip(&mut surface, DICTATE));
    let again = surface.links.take_outstanding_global().unwrap();
    assert_eq!(again.global_dictation_enabled, Some(true));
    assert_eq!(again.start_on_login, None, "only the first time");

    // An Agent on a root of its own is not started at sign-in.
    let mut rooted = with_other_apps(false, Some("Ctrl+Shift+D"));
    assert!(flip(&mut rooted, DICTATE));
    let patch = rooted.links.take_outstanding_global().unwrap();
    assert_eq!(patch.start_on_login, None);
}

/// **In Koru the window's shell saves it.** Koru's page holds no Global link,
/// so a press is handed over whole and the saved value comes back from the
/// shell; a press that only moved the control would be a switch that looks on
/// and is not.
#[test]
fn a_host_with_the_global_link_is_asked_to_save_and_says_what_is_saved() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = crate::SettingsSurface::with_links(
        Sections::koru(),
        crate::SettingsLinks::inert(false, false),
    );
    surface.set_viewport(1000.0, 700.0);
    surface.set_voice_facts(crate::tests::voice_facts());
    surface.set_renderer(crate::tests::renderer_row());
    surface.set_other_apps(Some(crate::OtherApps {
        start_on_login: true,
        shortcut: Some("Ctrl+Shift+D".into()),
    }));
    surface.show_page(PageId::Voice);
    let _ = surface.take_requests();

    assert!(flip(&mut surface, DICTATE));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SaveGlobal(Box::new(koru_settings::GlobalPatch {
            global_dictation_enabled: Some(true),
            start_on_login: Some(true),
            ..koru_settings::GlobalPatch::default()
        }))]
    );
    assert!(switch_on(&mut surface, DICTATE));

    surface.perform(crate::Action::GlobalDictationShortcut(
        koru_settings::DictationShortcut::try_new("Ctrl+Alt+M").unwrap(),
    ));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SaveGlobal(Box::new(koru_settings::GlobalPatch {
            global_dictation_shortcut: Some(
                koru_settings::DictationShortcut::try_new("Ctrl+Alt+M").unwrap()
            ),
            ..koru_settings::GlobalPatch::default()
        }))]
    );

    // What the shell's link holds is what the page shows, and nothing else
    // of the section is taken with it.
    let saved = GlobalSettings {
        global_dictation_enabled: Some(false),
        start_on_login: true,
        bots_session_capacity: Some(9),
        ..GlobalSettings::default()
    };
    assert!(surface.adopt_host_switches(&saved));
    assert!(!surface.adopt_host_switches(&saved));
    surface.show_page(PageId::Voice);
    assert!(!switch_on(&mut surface, DICTATE));
    assert!(surface.global.start_on_login);
    assert_eq!(surface.global.bots_session_capacity, None);
}

/// **A chord another program holds is said, with the one in use**, and only
/// once the Agent has answered: a chord just chosen is not taken merely
/// because it is not registered yet.
#[test]
fn a_chosen_chord_is_saved_and_a_refused_one_is_said() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let taken = |surface: &mut crate::SettingsSurface| {
        voice_lines(surface)
            .into_iter()
            .find(|line| line.contains("already used"))
    };
    let mut surface = with_other_apps(false, Some("Ctrl+Shift+D"));
    assert_eq!(taken(&mut surface), None);

    assert!(press(&mut surface, "Ctrl+Alt+M"));
    let patch = surface.links.take_outstanding_global().unwrap();
    assert_eq!(
        patch.global_dictation_shortcut.as_ref().map(|c| c.as_str()),
        Some("Ctrl+Alt+M")
    );
    assert_eq!(patch.global_dictation_enabled, None);
    assert_eq!(taken(&mut surface), None, "the Agent has not answered yet");

    // Refused: the Agent says again, with the chord it still holds.
    assert!(surface.set_other_apps(Some(crate::OtherApps {
        start_on_login: false,
        shortcut: Some("Ctrl+Shift+D".into()),
    })));
    assert_eq!(
        taken(&mut surface).as_deref(),
        Some("Ctrl+Alt+M is already used by another app. Koru is using Ctrl+Shift+D.")
    );

    // Given: nothing to say.
    surface.set_other_apps(Some(crate::OtherApps {
        start_on_login: false,
        shortcut: Some("Ctrl+Alt+M".into()),
    }));
    assert_eq!(taken(&mut surface), None);

    // No chord at all.
    surface.set_other_apps(Some(crate::OtherApps::default()));
    assert_eq!(
        taken(&mut surface).as_deref(),
        Some("Ctrl+Alt+M is already used by another app, so there is no shortcut. Choose another.")
    );
}

/// A chord saved from somewhere else is still offered, so the list never
/// shows nothing chosen.
#[test]
fn a_chord_from_elsewhere_is_listed_with_the_rest() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = with_other_apps(false, Some("Ctrl+Win+7"));
    surface.adopt_global(&GlobalSettings {
        global_dictation_shortcut: koru_settings::DictationShortcut::try_new("Ctrl+Win+7").unwrap(),
        ..GlobalSettings::default()
    });
    surface.show_page(PageId::Voice);
    surface.relayout();
    assert!(crate::tests::is_active(&surface, "Ctrl+Win+7"));
    for chord in crate::global::OTHER_APPS_CHORDS {
        assert!(
            koru_settings::DictationShortcut::try_new(chord).is_ok(),
            "{chord}"
        );
        assert!(crate::tests::find(&surface, chord).is_some(), "{chord}");
    }
}
