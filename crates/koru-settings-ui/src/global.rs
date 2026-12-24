// SPDX-License-Identifier: MPL-2.0

//! **The Appearance, Editor and System pages** — the Global section's rows,
//! grouped into cards.
//!
//! Every setting here existed before the sidebar did, and every value it
//! offers is the one the registry defines; the pages changed how they are
//! grouped and which control each gets, not what can be chosen. The
//! redesign's brief was *fewer things on the screen*: a font picker is one
//! field showing the font in force rather than a wall of thirteen chips, a
//! yes/no is a switch rather than two words, and a card title replaces the
//! heading every row used to wear.
//!
//! Settings wording uses the shared eight-language catalog.

use koru_draw::theme;
use koru_i18n::{Key, Lang};
use koru_settings::{
    CaretColorChoice, CaretHeightChoice, CaretWidthChoice, CloseBehaviorChoice, DensityChoice,
    DictationGesture, DictationInput, DictationLanguage, DictationShortcut, DictationTier,
    GlobalSettings, LanguageChoice, ScrollSpeedChoice, ThemeChoice, ViewModeChoice,
};
use koru_ui::DropdownOption;

use crate::action::{Action, FontRole};
use crate::page::{Anchor, Builder, TilePreview};
use crate::state::{DictionaryRow, RendererRow, VoiceFacts};

#[cfg(test)]
mod tests;
mod text_rendering;

/// What the Global pages need. A struct rather than fourteen arguments, and
/// borrowed rather than cloned: the layout pass runs on every draw.
pub(crate) struct Rows<'a> {
    pub(crate) lang: Lang,
    pub(crate) section: &'a GlobalSettings,
    pub(crate) pinned_show_title: bool,
    pub(crate) close_behavior: CloseBehaviorChoice,
    pub(crate) renderer: &'a RendererRow,
    pub(crate) voice: &'a VoiceFacts,
    /// Dictation into other apps; `None` draws no card.
    pub(crate) other_apps: Option<&'a crate::OtherApps>,
    pub(crate) shortcut_awaited: bool,
    pub(crate) voice_language: &'a DictationLanguage,
    pub(crate) voice_input: &'a DictationInput,
    pub(crate) voice_tier: DictationTier,
    pub(crate) voice_gesture: DictationGesture,
    pub(crate) spelling_enabled: bool,
    pub(crate) spelling_language: &'a LanguageChoice,
    pub(crate) spelling_languages: &'a [(LanguageChoice, String)],
    pub(crate) spelling_note: Option<&'a str>,
    /// *Link previews* in chat replies.
    pub(crate) link_previews: bool,
    pub(crate) dictionary: Option<&'a DictionaryRow>,
    /// The *Recognize text and images in PDFs* card; `None` draws none.
    pub(crate) reader: Option<&'a crate::ReaderRow>,
    /// How many words the personal dictionary holds, once the host has read it.
    pub(crate) personal_words: Option<usize>,
    /// *Apply to all* was pressed this session; the link says so.
    pub(crate) layout_applied: bool,
    /// This device's telemetry answer; `None` draws no Privacy card.
    pub(crate) telemetry: Option<bool>,
    /// Whether the profiling log is being written; `None` draws no row.
    pub(crate) profiling: Option<bool>,
    /// Whether Koru's app-menu entry is there; `None` draws no row.
    pub(crate) app_menu: Option<bool>,
    /// The host can open the sample document, so *Document fonts* links to it.
    pub(crate) sample_document: bool,
}

// ------------------------------------------------------------- Appearance

pub(crate) fn appearance(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    let now = crate::theme_choice(theme::theme_preference());
    b.tiles(
        Some(koru_i18n::t(lang, Key::SettingsTheme)),
        ThemeChoice::ALL
            .iter()
            .map(|choice| {
                let preview = match choice {
                    ThemeChoice::System => TilePreview::System,
                    ThemeChoice::Light => TilePreview::Light,
                    ThemeChoice::Dark => TilePreview::Dark,
                };
                (
                    Action::Theme(*choice),
                    theme_label(lang, *choice).to_owned(),
                    preview,
                    *choice == now,
                )
            })
            .collect(),
    );

    b.card(None);
    logo_row(b, lang, theme::is_dark());
    base_row(b, lang, theme::is_dark());
    accent_row(b, lang, theme::is_dark());
    text_rendering::rows(b, lang);
    caret_rows(b, lang);
    app_font_rows(b, lang);
    b.card(Some(koru_i18n::t(lang, Key::SettingsInterface)));
    b.row_dropdown(
        koru_i18n::t(lang, Key::SettingsIconStyle),
        None,
        koru_draw::icons::IconPack::ALL
            .into_iter()
            .map(|pack| {
                (
                    Action::IconPack(koru_settings::IconPackChoice::parse(pack.token())),
                    DropdownOption::new(pack.label(), pack == koru_draw::icons::active_pack()),
                )
            })
            .collect(),
    );
    // Read from the live global, like density: two Settings tabs are two
    // views of one preference.
    let speed_now = theme::wheel_speed();
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsScrollSpeed),
        Some(koru_i18n::t(lang, Key::SettingsScrollSpeedHint)),
        ScrollSpeedChoice::ALL
            .iter()
            .map(|choice| {
                (
                    Action::ScrollSpeed(*choice),
                    format!("{}\u{d7}", choice.factor()),
                    choice.factor() == speed_now,
                )
            })
            .collect(),
    );
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsPinnedTabs),
        None,
        vec![
            (
                Action::PinnedShowTitle(false),
                koru_i18n::t(lang, Key::SettingsIconOnly).to_owned(),
                !rows.pinned_show_title,
            ),
            (
                Action::PinnedShowTitle(true),
                koru_i18n::t(lang, Key::SettingsIconAndTitle).to_owned(),
                rows.pinned_show_title,
            ),
        ],
    );
    // **Workspace tabs**, under the pinned tabs (2026-11-10): whether the
    // open tabs stay as you switch workspace, or each workspace keeps its own.
    let per_workspace = theme::tabs_per_workspace();
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsWorkspaceTabs),
        Some(koru_i18n::t(lang, Key::SettingsWorkspaceTabsHint)),
        vec![
            (
                Action::WorkspaceTabs(false),
                koru_i18n::t(lang, Key::SettingsWorkspaceTabsShared).to_owned(),
                !per_workspace,
            ),
            (
                Action::WorkspaceTabs(true),
                koru_i18n::t(lang, Key::SettingsWorkspaceTabsPerWorkspace).to_owned(),
                per_workspace,
            ),
        ],
    );
}

fn caret_rows(b: &mut Builder<'_>, lang: Lang) {
    b.card(Some(koru_i18n::t(lang, Key::SettingsCaret)));
    let color_now = crate::caret_color_choice(theme::caret_color());
    b.row_swatches(
        koru_i18n::t(lang, Key::TerminalCursorColor),
        None,
        CaretColorChoice::ALL
            .iter()
            .map(|choice| {
                (
                    Action::CaretColor(*choice),
                    Some(crate::caret_color(*choice).color()),
                    *choice == color_now,
                )
            })
            .collect(),
    );
    let width_now = theme::caret_width();
    let height_now = theme::caret_height();
    b.row_pair(
        koru_i18n::t(lang, Key::SettingsShape),
        Some(koru_i18n::t(lang, Key::SettingsCaretShapeAlsoTerminal)),
        CaretWidthChoice::ALL
            .iter()
            .map(|choice| {
                let width = crate::caret_width(*choice);
                let named = koru_settings::TerminalCursorWidth::parse(choice.token());
                (
                    Action::CaretWidth(*choice),
                    DropdownOption::new(
                        crate::terminal::width_label(lang, named),
                        width == width_now,
                    ),
                )
            })
            .collect(),
        CaretHeightChoice::ALL
            .iter()
            .map(|choice| {
                let height = crate::caret_height(*choice);
                let named = koru_settings::TerminalCursorHeight::parse(choice.token());
                (
                    Action::CaretHeight(*choice),
                    DropdownOption::new(
                        crate::terminal::height_label(lang, named),
                        height == height_now,
                    ),
                )
            })
            .collect(),
    );
}

fn app_font_rows(b: &mut Builder<'_>, lang: Lang) {
    b.card(Some(koru_i18n::t(lang, Key::SettingsAppFonts)));
    font_row(
        b,
        lang,
        FontRole::App,
        Some(koru_i18n::t(lang, Key::SettingsMenusSidebarAndControls)),
    );
    // **The app's text size, beside its font** (Steven, 2026-12-01: "let the
    // user change the font base size from 14px to 16px so 110% doesn't get
    // fractionalized … Same as the editor").
    size_row(
        b,
        lang,
        &koru_settings::AppTextSize::ALL,
        koru_settings::AppTextSize::DEFAULT.px(),
        theme::chosen_app_text_size(),
        Action::AppTextSize,
    );
    let zoom = theme::zoom();
    let zoom_hint = crate::shortcuts::zoom_hint(lang);
    b.row_stepper(
        koru_i18n::t(lang, Key::SettingsZoom),
        Some(&zoom_hint),
        format!("{}%", koru_i18n::number::fraction(lang, zoom * 100.0)),
        "200%",
        (zoom > theme::ZOOM_MIN).then_some(Action::ZoomOut),
        (zoom < theme::ZOOM_MAX).then_some(Action::ZoomIn),
    );
    // Beside the app font, whose size it shares: the chat has no size of
    // its own, as the app font has none.
    font_row(
        b,
        lang,
        FontRole::Chat,
        Some(koru_i18n::t(lang, Key::SettingsChatFontHint)),
    );
    let density_now = theme::density();
    // Tightest to loosest, not the registry's order. *Comfortable* is not
    // offered: it did not hold up. A stored Comfortable still parses and still
    // draws; the row simply ticks neither until somebody picks one.
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsDensity),
        Some(koru_i18n::t(lang, Key::SettingsSpacingOfTextAndControls)),
        [DensityChoice::Compact, DensityChoice::Normal]
            .into_iter()
            .map(|choice| {
                (
                    Action::Density(choice),
                    density_label(lang, choice).to_owned(),
                    crate::density(choice) == density_now,
                )
            })
            .collect(),
    );
    b.row_link(
        koru_i18n::t(lang, Key::SettingsEditor),
        Action::ShowPage(crate::PageId::Editor),
        koru_i18n::t(lang, Key::SettingsSeeEditorSettings),
    );
}

fn document_font_rows(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    // The document fonts are seen on a page rather than named: the link opens
    // a short sample document beside this tab, and it follows every choice
    // made here. A host that cannot open one gets the plain title.
    if rows.sample_document {
        b.caption_with_link(
            koru_i18n::t(lang, Key::SettingsDocumentFonts),
            koru_i18n::t(lang, Key::SettingsPreviewInSampleDocument),
            Action::PreviewSampleDocument,
        );
        b.card(None);
    } else {
        b.card(Some(koru_i18n::t(lang, Key::SettingsDocumentFonts)));
    }
    font_row(b, lang, FontRole::Body, None);
    font_row(b, lang, FontRole::Headings, None);
    font_row(b, lang, FontRole::Code, None);
    doc_size_row(b, lang);
    b.row_dropdown(
        koru_i18n::t(lang, Key::SettingsHeadingWeight),
        None,
        [500, 600]
            .into_iter()
            .map(|weight| {
                let label = koru_i18n::number::fraction(lang, weight as f32);
                let label = if weight == koru_settings::text_rendering::DEFAULT_HEADING_WEIGHT {
                    koru_i18n::fill(koru_i18n::t(lang, Key::SettingsTextDefaultValue), &[&label])
                } else {
                    label
                };
                (
                    Action::HeadingWeight(weight),
                    DropdownOption::new(label, weight == theme::chosen_heading_weight()),
                )
            })
            .collect(),
    );
}

/// The Koru logo tone for one theme: Colorful first (previewed as the rainbow
/// mark inside the first swatch), then theme ink and the accent hues tuned for
/// that theme. Each theme keeps its own; neither is derived from the other.
fn logo_row(b: &mut Builder<'_>, lang: Lang, dark: bool) {
    let tones = if dark {
        theme::LOGO_TONES_DARK
    } else {
        theme::LOGO_TONES_LIGHT
    };
    let now = theme::logo_color(dark);
    let mut swatches = vec![(Action::LogoColor(dark, None), None, now.is_none())];
    swatches.extend(tones.iter().map(|&rgb| {
        (
            Action::LogoColor(dark, Some(rgb)),
            Some(theme::rgb_hex(rgb)),
            now == Some(rgb),
        )
    }));
    b.row_logo_swatches(koru_i18n::t(lang, Key::SettingsLogoTone), None, swatches);
}

/// The base colour for one theme: the theme's own first, then the tints
/// offered for that theme. Each theme keeps its own; neither is derived from
/// the other.
fn base_row(b: &mut Builder<'_>, lang: Lang, dark: bool) {
    let (label, own, tints) = if dark {
        (
            Key::SettingsBaseColorDark,
            theme::DARK.ground,
            theme::BASE_TINTS_DARK,
        )
    } else {
        (
            Key::SettingsBaseColorLight,
            theme::LIGHT.ground,
            theme::BASE_TINTS_LIGHT,
        )
    };
    let now = theme::rendered_base_color(dark);
    let mut swatches = vec![(Action::BaseColor(dark, None), Some(own), now.is_none())];
    swatches.extend(tints.iter().map(|&rgb| {
        (
            Action::BaseColor(dark, Some(rgb)),
            Some(theme::rgb_hex(rgb)),
            now == Some(rgb),
        )
    }));
    let is_custom = now.is_some_and(|rgb| !tints.contains(&rgb));
    b.row_swatches_with_custom(
        koru_i18n::t(lang, label),
        None,
        swatches,
        crate::page::CustomSwatchSpec {
            mode: koru_ui::ColorPopoverMode::Base { dark },
            active: now
                .filter(|_| is_custom)
                .or_else(|| koru_ui::ColorPopoverMode::Base { dark }.last_custom())
                .map(theme::rgb_hex),
            selected: is_custom,
        },
    );
}

/// The accent for one theme (2026-11-10): the theme's own first, then the
/// accents offered for that theme — deep ones on light, light ones on dark,
/// so the words on a primary button stay readable.
fn accent_row(b: &mut Builder<'_>, lang: Lang, dark: bool) {
    let (label, own, choices) = if dark {
        (
            Key::SettingsAccentColorDark,
            theme::DARK.accent,
            theme::ACCENT_CHOICES_DARK,
        )
    } else {
        (
            Key::SettingsAccentColorLight,
            theme::LIGHT.accent,
            theme::ACCENT_CHOICES_LIGHT,
        )
    };
    let now = theme::rendered_accent_color(dark);
    let mut swatches = vec![(Action::AccentColor(dark, None), Some(own), now.is_none())];
    swatches.extend(choices.iter().map(|&rgb| {
        (
            Action::AccentColor(dark, Some(rgb)),
            Some(theme::rgb_hex(rgb)),
            now == Some(rgb),
        )
    }));
    let is_custom = now.is_some_and(|rgb| !choices.contains(&rgb));
    b.row_swatches_with_custom(
        koru_i18n::t(lang, label),
        None,
        swatches,
        crate::page::CustomSwatchSpec {
            mode: koru_ui::ColorPopoverMode::Accent { dark },
            active: now
                .filter(|_| is_custom)
                .or_else(|| koru_ui::ColorPopoverMode::Accent { dark }.last_custom())
                .map(theme::rgb_hex),
            selected: is_custom,
        },
    );
}

/// The document body size in *Document fonts*, labelled in px.
fn doc_size_row(b: &mut Builder<'_>, lang: Lang) {
    size_row(
        b,
        lang,
        &koru_settings::DocTextSize::ALL,
        koru_settings::DocTextSize::DEFAULT.px(),
        theme::chosen_doc_text_size(),
        Action::DocTextSize,
    );
}

/// A text size row: every size in `all`, labelled in px, the default named.
///
/// Ticks the size in force — `chosen`, or the default while there is none —
/// never the one being previewed.
fn size_row(
    b: &mut Builder<'_>,
    lang: Lang,
    all: &[u8],
    default: u8,
    chosen: Option<u8>,
    action: fn(u8) -> Action,
) {
    let current = chosen.unwrap_or(default);
    b.row_dropdown(
        koru_i18n::t(lang, Key::SettingsDocumentTextSize),
        None,
        all.iter()
            .map(|&px| {
                let size = koru_i18n::t(lang, Key::SettingsSizePx).replace("{}", &px.to_string());
                let label = if px == default {
                    koru_i18n::t(lang, Key::SettingsSizeDefault).replace("{}", &size)
                } else {
                    size
                };
                (action(px), DropdownOption::new(label, px == current))
            })
            .collect(),
    );
}

/// One font role: a dropdown of every family, each set in its own face.
///
/// The chat's list starts with *Same as documents*: its default is the
/// documents' body font (2026-12-01; the app font before),
/// followed rather than copied, so following is a choice of its own — ticked
/// instead of the face it happens to draw, and the way back once a family
/// was chosen. The documents' Body and Headings lists start with *Same as
/// app* the same way (Steven, 2026-12-02): followed, so an App font change
/// carries them along.
fn font_row(b: &mut Builder<'_>, lang: Lang, role: FontRole, hint: Option<&str>) {
    use koru_settings::FontSetting;
    let current = role.current();
    let setting = theme::font_setting(role.slot());
    // The state a role may follow instead of naming a face: the chat follows
    // the documents' body font, a document's text the app font.
    let follow = match role {
        FontRole::Chat => Some((
            FontSetting::FollowDefault,
            Key::SettingsFollowDocuments,
            theme::chosen_font(theme::FontSlot::Body),
        )),
        FontRole::Body | FontRole::Headings => Some((
            FontSetting::FollowApp,
            Key::SettingsSameAsApp,
            theme::chosen_font(theme::FontSlot::Ui),
        )),
        _ => None,
    };
    let follows = follow
        .as_ref()
        .is_some_and(|(state, _, _)| *state == setting);
    // An installed family set for this role but not installed here: the
    // default draws, and the row says why rather than ticking the default.
    let missing = theme::missing_font(role.slot());
    let mut options: Vec<(Action, DropdownOption)> = Vec::new();
    if let Some((state, label, face)) = follow {
        options.push((
            Action::FontSetting(role, state),
            DropdownOption::new(koru_i18n::t(lang, label), follows).in_face(face.stack()),
        ));
    }
    // Promote the Windows face through the existing installed-family setting;
    // do not introduce a second stored identity for a named system font.
    let featured = if cfg!(target_os = "windows") {
        koru_draw::installed_fonts::resolve("Segoe UI").map(theme::FontChoice::Installed)
    } else {
        None
    };
    options.extend(
        featured
            .into_iter()
            .chain(theme::FontChoice::ALL.iter().copied())
            .map(|family| {
                (
                    Action::Font(role, family),
                    DropdownOption::new(
                        family.label(),
                        !follows && missing.is_none() && family == current,
                    )
                    .in_face(family.stack()),
                )
            }),
    );
    if let Some(name) = missing {
        options.push((
            Action::FontSetting(role, theme::font_setting(role.slot())),
            DropdownOption::new(
                koru_i18n::t(lang, Key::SettingsFontNotInstalled).replace("{}", &name),
                true,
            ),
        ));
    } else if let theme::FontChoice::Installed(_) = current
        && !follows
        && Some(current) != featured
    {
        // The installed family in force, listed after the bundled ones, ticked
        // and drawn in its own face. Not while the chat follows the app font,
        // which is what *Follow app* already ticks.
        options.push((
            Action::Font(role, current),
            DropdownOption::new(current.label(), true).in_face(current.stack()),
        ));
    }
    options.push((
        Action::MoreFonts(role),
        DropdownOption::new(koru_i18n::t(lang, Key::SettingsMoreFonts), false),
    ));
    b.row_dropdown(role.row_label(lang), hint, options);
}

// ----------------------------------------------------------------- Editor

pub(crate) fn editor(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    document_font_rows(b, rows);
    documents(b, lang, rows.layout_applied);
    spelling(b, rows);
    links(b, rows);
    // Beside the other downloads — the dictionaries and voice's model
    // (OCR EXPERIENCE §4).
    if let Some(reader) = rows.reader {
        crate::reader::lay_out(b, lang, reader);
    }
}

/// Page width for new documents, *Apply to all*, and the Page-only background.
///
/// The segments read the process globals a new document opens with, not the
/// host's copy of `Settings`: a Settings tab reopened from a stale copy would
/// otherwise show Full while the live default was already Page.
fn documents(b: &mut Builder<'_>, lang: Lang, applied: bool) {
    b.card(Some(koru_i18n::t(lang, Key::DocumentsHeading)));
    let mode = theme::default_view_mode();
    let now = crate::view_mode_choice(mode);
    // *Apply to all* is a link ending the sentence that says what it would
    // change, rather than a row of its own.
    b.next_row_link(
        koru_i18n::t(
            lang,
            if applied {
                Key::SettingsAppliedToAllDocuments
            } else {
                Key::SettingsApplyToAllLink
            },
        ),
        Action::ApplyLayoutToAll,
    );
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsPageWidthForNewDocuments),
        Some(koru_i18n::t(lang, Key::SettingsExistingDocumentsKeepTheirs)),
        ViewModeChoice::ALL
            .iter()
            .map(|choice| {
                (
                    Action::ViewMode(*choice),
                    view_mode_label(lang, *choice).to_owned(),
                    *choice == now,
                )
            })
            .collect(),
    );
    // The background is a Page concept: in Narrow or Full it would be a
    // control that does nothing, so it is absent rather than dead.
    if mode == theme::ViewMode::Page {
        b.row_swatches(
            koru_i18n::t(lang, Key::SettingsPageBackground),
            None,
            std::iter::once(None)
                .chain(theme::canvas_presets().iter().copied().map(Some))
                .map(|color| {
                    (
                        Action::CanvasBackground(color),
                        Some(crate::canvas_swatch_color(color)),
                        color == theme::default_canvas_bg(),
                    )
                })
                .collect(),
        );
    }
}

/// *Link previews* in Bot and AI replies, beside spelling: the other
/// setting about what Koru does to text it shows. The hint says what turning
/// it on costs — the linked sites see this computer's address.
fn links(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    b.card(None);
    b.row_toggle(
        koru_i18n::t(lang, Key::SettingsLinkPreviews),
        Some(koru_i18n::t(lang, Key::SettingsLinkPreviewsHint)),
        rows.link_previews,
        Action::LinkPreviews(!rows.link_previews),
    );
}

/// Spell-check. Keyed wording, because it had none to carry across.
fn spelling(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    b.card(Some(koru_i18n::t(rows.lang, Key::SpellingSectionTitle)));
    b.row_toggle(
        koru_i18n::t(rows.lang, Key::SpellingCheckWhileTyping),
        // The D6 sentence: automatic resolved to no dictionary. It names the
        // language below as the way out.
        rows.spelling_note,
        rows.spelling_enabled,
        Action::SpellcheckEnabled(!rows.spelling_enabled),
    );
    // The files the check needs are missing: say which, and offer them —
    // under the switch, because without them the switch does nothing.
    if let Some(row) = rows.dictionary.filter(|_| rows.spelling_enabled) {
        match row.action.as_deref() {
            Some(action) => b.row_button(
                koru_i18n::t(lang, Key::SettingsDictionary),
                Some(&row.line),
                Action::DownloadDictionary,
                action,
            ),
            None => b.row_text(koru_i18n::t(lang, Key::SettingsDictionary), Some(&row.line)),
        }
    }
    if rows.spelling_enabled && !rows.spelling_languages.is_empty() {
        b.row_dropdown(
            koru_i18n::t(rows.lang, Key::Language),
            None,
            rows.spelling_languages
                .iter()
                .map(|(language, label)| {
                    (
                        Action::SpellcheckLanguage(language.clone()),
                        DropdownOption::new(label.clone(), language == rows.spelling_language),
                    )
                })
                .collect(),
        );
    }
    // How many words, once the host has read the dictionary; the quiet
    // *Clear…* asks before it empties anything.
    let count = rows.personal_words.map(|words| match words {
        0 => koru_i18n::t(lang, Key::SettingsPersonalDictionaryEmpty).to_owned(),
        1 => koru_i18n::t(lang, Key::SettingsOneWordYouToldKoruToAccept).to_owned(),
        n => koru_i18n::fill(
            koru_i18n::t(lang, Key::SettingsWordsYouToldKoruToAccept),
            &[&n.to_string()],
        ),
    });
    b.row_text_button(
        koru_i18n::t(rows.lang, Key::SpellingPersonalDictionary),
        count.as_deref(),
        Action::ClearPersonalDictionary,
        koru_i18n::t(rows.lang, Key::SettingsClearEllipsis),
    );
}

/// **Voice input** — and the fourth place a person can find out dictation
/// exists.
///
/// Every reading it draws was taken by the host: the kill switch, the verified
/// model cache, the microphones the worker last saw, the size out of a signed
/// descriptor. A surface that took them itself would have to link the crates
/// that own them.
pub(crate) fn voice(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    let voice = rows.voice;
    if voice.is_absent() {
        return;
    }
    b.card_with_aside(
        Some(koru_i18n::t(lang, Key::SettingsVoiceInput)),
        Some(koru_i18n::t(lang, Key::SettingsTranscribedOnThisDevice)),
    );
    b.anchor(Anchor::Voice);
    if let Some(blocked) = voice.blocked.as_deref() {
        b.row_text(
            koru_i18n::t(lang, Key::ReminderAuthorizationUnavailable),
            Some(blocked),
        );
        return;
    }
    b.row_dropdown(
        koru_i18n::t(lang, Key::Language),
        None,
        voice
            .languages
            .iter()
            .map(|(language, label)| {
                (
                    Action::VoiceLanguage(language.clone()),
                    DropdownOption::new(label.clone(), language == rows.voice_language),
                )
            })
            .collect(),
    );
    // A remembered device that is not plugged in keeps its selection; the
    // sentence says what is being used instead. Never as an error, and never
    // silently.
    b.row_dropdown(
        koru_i18n::t(lang, Key::SettingsMicrophone),
        voice.input_note.as_deref(),
        voice
            .inputs
            .iter()
            .map(|(input, label)| {
                (
                    Action::VoiceInput(input.clone()),
                    DropdownOption::new(label.clone(), input == rows.voice_input),
                )
            })
            .collect(),
    );
    // The chord in a key chip beside the row's name, from the shortcut
    // registry; the gesture it starts beside it.
    if let Some(chord) = voice.chord.as_deref() {
        b.next_row_chip(chord);
    }
    b.row_choice(
        koru_i18n::t(lang, Key::VoiceGlobalShortcut),
        None,
        vec![
            (
                Action::VoiceGesture(DictationGesture::PushToTalk),
                koru_i18n::t(lang, Key::SettingsHoldToTalk).to_owned(),
                rows.voice_gesture == DictationGesture::PushToTalk,
            ),
            (
                Action::VoiceGesture(DictationGesture::Toggle),
                koru_i18n::t(lang, Key::SettingsToggle).to_owned(),
                rows.voice_gesture == DictationGesture::Toggle,
            ),
        ],
    );
    // The sentence changes with the selection rather than appearing, so
    // nothing below it moves when somebody presses.
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsQuality),
        Some(voice.tier_note(rows.voice_tier)),
        voice
            .tiers
            .iter()
            .map(|(tier, label)| {
                (
                    Action::VoiceTier(*tier),
                    label.clone(),
                    *tier == rows.voice_tier,
                )
            })
            .collect(),
    );
    // Directly under Quality: the quality picks which model is needed, so
    // whether that model is here — and the way to get it — sits beside it.
    b.row_button(
        koru_i18n::t(lang, Key::SettingsSpeechModel),
        Some(&voice.model_line),
        Action::VoiceModels,
        &voice.model_action,
    );
    // **Consent is a record, not a preference** (ADR-251), so the row is here
    // only while there is a promise to withdraw.
    if voice.consent_granted {
        b.row_button(
            koru_i18n::t(lang, Key::SettingsConsent),
            Some(&voice.consent_line),
            Action::RevokeVoiceConsent,
            &voice.consent_action,
        );
    }
    other_apps(b, rows);
}

/// The chords offered for dictation into other apps. A setting holds any chord
/// the Agent's registrar accepts, so one saved from elsewhere is listed too.
pub(crate) const OTHER_APPS_CHORDS: [&str; 8] = [
    "Ctrl+Shift+D",
    "Ctrl+Alt+D",
    "Ctrl+Shift+M",
    "Ctrl+Alt+M",
    "Ctrl+Win+D",
    "Shift+Win+D",
    "Ctrl+Alt+Space",
    "Ctrl+Shift+Space",
];

/// **Dictation into other apps**: its switch and its chord.
///
/// The chord is chosen from a list, not pressed. A chord pressed in a Koru
/// window is Koru's own shortcut first, and pressing the one now registered
/// would start a dictation.
fn other_apps(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let Some(apps) = rows.other_apps else {
        return;
    };
    let lang = rows.lang;
    b.card(Some(koru_i18n::t(lang, Key::SettingsVoiceOtherApps)));
    let on = rows.section.global_dictation_enabled == Some(true);
    let first = rows.section.global_dictation_enabled.is_none();
    b.row_toggle(
        koru_i18n::t(lang, Key::SettingsVoiceDictateOtherApps),
        Some(koru_i18n::t(
            lang,
            if first && apps.start_on_login {
                Key::VoiceGlobalNotice
            } else {
                Key::VoiceGlobalNoticeNoStartup
            },
        )),
        on,
        Action::GlobalDictation(!on),
    );
    let wanted = rows.section.global_dictation_shortcut.as_str();
    // Said only once the Agent has answered: the chord just chosen is not
    // taken merely because it is not registered yet.
    let taken = (!rows.shortcut_awaited && apps.shortcut.as_deref() != Some(wanted)).then(|| {
        match apps.shortcut.as_deref() {
            Some(used) => koru_i18n::fill(
                koru_i18n::t(lang, Key::SettingsVoiceShortcutTakenUsing),
                &[wanted, used],
            ),
            None => koru_i18n::fill(
                koru_i18n::t(lang, Key::SettingsVoiceShortcutTaken),
                &[wanted],
            ),
        }
    });
    let listed = OTHER_APPS_CHORDS.contains(&wanted);
    let options = OTHER_APPS_CHORDS
        .iter()
        .copied()
        .chain((!listed).then_some(wanted))
        .filter_map(|chord| {
            let shortcut = DictationShortcut::try_new(chord).ok()?;
            Some((
                Action::GlobalDictationShortcut(shortcut),
                DropdownOption::new(chord, chord == wanted),
            ))
        })
        .collect();
    b.row_dropdown(
        koru_i18n::t(lang, Key::VoiceGlobalShortcut),
        taken.as_deref(),
        options,
    );
}

// ----------------------------------------------------------------- System

pub(crate) fn bots(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    let selected = rows.section.bots_session_capacity;
    b.card(None);
    b.row_toggle(
        koru_i18n::t(lang, Key::BotsEngineCapacityAutomatic),
        Some(koru_i18n::t(lang, Key::BotsEngineCapacityDefault)),
        selected.is_none(),
        // Starting a manual limit at one is safe on any host. The adjacent
        // stepper offers every positive integer, without assuming its RAM.
        Action::BotsCapacity(if selected.is_none() { Some(1) } else { None }),
    );
    if let Some(value) = selected {
        b.row_stepper(
            koru_i18n::t(lang, Key::BotsEngineCapacityLabel),
            Some(koru_i18n::t(lang, Key::BotsEngineCapacityHint)),
            value.to_string(),
            &value.max(999).to_string(),
            (value > 1).then(|| Action::BotsCapacity(Some(value - 1))),
            value
                .checked_add(1)
                .map(|value| Action::BotsCapacity(Some(value))),
        );
    }
}

pub(crate) fn system(b: &mut Builder<'_>, rows: &Rows<'_>) {
    let lang = rows.lang;
    b.card(Some(koru_i18n::t(lang, Key::SettingsStartupAndWindows)));
    b.row_toggle(
        koru_i18n::t(rows.lang, Key::SettingsStartOnLogin),
        None,
        rows.section.start_on_login,
        Action::StartOnLogin(!rows.section.start_on_login),
    );
    if let Some(on) = rows.app_menu {
        b.row_toggle(
            koru_i18n::t(lang, Key::SettingsShowInAppMenu),
            Some(koru_i18n::t(lang, Key::SettingsShowInAppMenuHint)),
            on,
            Action::AppMenuEntry(!on),
        );
    }
    // *Keep in background* first because it is the default.
    b.row_choice(
        koru_i18n::t(lang, Key::SettingsWhenTheLastWindowCloses),
        Some(close_hint(lang, rows.close_behavior)),
        [
            CloseBehaviorChoice::Background,
            CloseBehaviorChoice::Ask,
            CloseBehaviorChoice::Quit,
        ]
        .into_iter()
        .map(|choice| {
            (
                Action::CloseBehavior(choice),
                close_label(lang, choice).to_owned(),
                choice == rows.close_behavior,
            )
        })
        .collect(),
    );

    // **The withdrawal the opt-in contract requires**: discoverable, and in
    // effect the moment it is pressed — the record's own write deletes
    // whatever was queued. Present whenever there is a record to show, so the
    // way back out is never hidden behind having said yes.
    if let Some(on) = rows.telemetry {
        b.card(Some(koru_i18n::t(lang, Key::SettingsPrivacy)));
        b.row_toggle(
            koru_i18n::t(lang, Key::SettingsShareUsageData),
            Some(koru_i18n::t(lang, Key::SettingsShareUsageDataHint)),
            on,
            Action::TelemetryConsent(!on),
        );
    }

    // **Off unless somebody is chasing a slow or hot computer.** While it
    // is on, every Koru process writes what it uses to one log that goes out
    // with a report, which is how a problem a person can only describe as
    // "it is still busy" gets a cause.
    if let Some(on) = rows.profiling {
        b.card(Some(koru_i18n::t(lang, Key::SettingsDiagnostics)));
        b.row_toggle(
            koru_i18n::t(lang, Key::SettingsRecordPerformance),
            Some(koru_i18n::t(lang, Key::SettingsRecordPerformanceHint)),
            on,
            Action::Profiling(!on),
        );
    }

    // No Koru AI card for now: its providers are set up in Koru AI itself.
    // The host's slot (`set_ai_slot`) is still taken, and simply not drawn.

    // The renderer passthrough: the one control here that does not take
    // effect as you press it, and the row says so. Always shown — a fold
    // with a summary line was one more thing to read to reach one row.
    if rows.renderer.is_offered() {
        b.card(Some(koru_i18n::t(lang, Key::SettingsAdvanced)));
        let current = rows.renderer.current.as_str();
        b.row_dropdown(
            &rows.renderer.label,
            Some(&rows.renderer.note),
            rows.renderer
                .options
                .iter()
                .map(|(token, label)| {
                    (
                        Action::Renderer(token.clone()),
                        DropdownOption::new(label.clone(), token == current),
                    )
                })
                .collect(),
        );
    }
}

// ------------------------------------------------------------------- labels
//
// Shared choices use the same localized names throughout Settings.

pub(crate) fn theme_label(lang: Lang, choice: ThemeChoice) -> &'static str {
    match choice {
        ThemeChoice::System => koru_i18n::t(lang, Key::SettingsSystem),
        ThemeChoice::Light => koru_i18n::t(lang, Key::SettingsLight),
        ThemeChoice::Dark => koru_i18n::t(lang, Key::SettingsDark),
    }
}

fn view_mode_label(lang: Lang, choice: ViewModeChoice) -> &'static str {
    match choice {
        ViewModeChoice::Page => koru_i18n::t(lang, Key::SettingsPage),
        ViewModeChoice::Narrow => koru_i18n::t(lang, Key::SettingsNarrow),
        ViewModeChoice::Full => koru_i18n::t(lang, Key::SettingsFull),
    }
}

fn density_label(lang: Lang, choice: DensityChoice) -> &'static str {
    match choice {
        DensityChoice::Compact => koru_i18n::t(lang, Key::SettingsCompact),
        DensityChoice::Normal => koru_i18n::t(lang, Key::SettingsNormal),
        DensityChoice::Comfortable => koru_i18n::t(lang, Key::SettingsComfortable),
    }
}

fn close_label(lang: Lang, choice: CloseBehaviorChoice) -> &'static str {
    match choice {
        CloseBehaviorChoice::Background => koru_i18n::t(lang, Key::SettingsKeepInBackground),
        CloseBehaviorChoice::Ask => koru_i18n::t(lang, Key::SettingsAsk),
        CloseBehaviorChoice::Quit => koru_i18n::t(lang, Key::AgentQuitConfirm),
    }
}

fn close_hint(lang: Lang, choice: CloseBehaviorChoice) -> &'static str {
    match choice {
        CloseBehaviorChoice::Background => koru_i18n::t(lang, Key::SettingsCloseBackgroundHint),
        CloseBehaviorChoice::Ask => koru_i18n::t(lang, Key::SettingsCloseAskHint),
        CloseBehaviorChoice::Quit => koru_i18n::t(lang, Key::SettingsCloseQuitHint),
    }
}
