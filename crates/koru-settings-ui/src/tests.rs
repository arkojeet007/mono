// SPDX-License-Identifier: MPL-2.0

//! **The gates SP-7 named**, and the helpers its sibling suites press with.
//!
//! Nothing here dials a Gateway or resolves a path: every surface is built with
//! [`SettingsLinks::disabled`], and every section arrives through the host
//! contract. That is not only a test convenience — it is the contract a host
//! under `cfg(test)` uses too, because a dependency is never compiled with
//! `cfg(test)` and a guard inside this crate could not cover `apps/koru`.

use super::*;
use koru_settings::TerminalCursorWidth;

/// **The process globals this surface writes are shared by the whole binary.**
/// `koru_draw::theme`'s setters are atomics, so the tests that move one take
/// this — otherwise a test asserting the density is Compact fails whenever the
/// test setting it to Comfortable happens to be running beside it.
pub(crate) static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A surface with a viewport, no links, and nothing fed yet.
pub(crate) fn surface(sections: Sections) -> SettingsSurface {
    let mut surface = SettingsSurface::new(sections);
    surface.set_viewport(1000.0, 700.0);
    surface.relayout();
    surface
}

/// A full reading, the shape a host takes one.
pub(crate) fn voice_facts() -> VoiceFacts {
    VoiceFacts {
        blocked: None,
        languages: vec![
            (
                DictationLanguage::default(),
                "Detect automatically".to_owned(),
            ),
            (DictationLanguage::parse("en"), "English".to_owned()),
        ],
        inputs: vec![
            (DictationInput::default(), "System default".to_owned()),
            (DictationInput::parse("Yeti Nano"), "Yeti Nano".to_owned()),
        ],
        input_note: None,
        tiers: vec![
            (DictationTier::Compact, "Compact".to_owned()),
            (DictationTier::HighAccuracy, "High accuracy".to_owned()),
        ],
        tier_notes: vec![
            (
                DictationTier::Compact,
                "Compact — 57 MB. Words appear when you finish speaking.".to_owned(),
            ),
            (
                DictationTier::HighAccuracy,
                "High accuracy — Words appear as you speak.".to_owned(),
            ),
        ],
        model_line: "Installed · 648 MB".to_owned(),
        model_action: "Remove".to_owned(),
        model_removes: true,
        consent_granted: true,
        consent_line: "You agreed to voice input on this machine.".to_owned(),
        consent_action: "Revoke".to_owned(),
        chord: Some("Ctrl+Shift+D".to_owned()),
    }
}

pub(crate) fn renderer_row() -> RendererRow {
    RendererRow {
        label: "Renderer".to_owned(),
        note: "Applies the next time Koru starts.".to_owned(),
        options: vec![
            ("auto".to_owned(), "Auto".to_owned()),
            ("dx12".to_owned(), "DirectX 12".to_owned()),
            ("vulkan".to_owned(), "Vulkan".to_owned()),
            ("gl".to_owned(), "OpenGL".to_owned()),
        ],
        current: "auto".to_owned(),
    }
}

/// Koru's surface: every section, every host reading fed.
pub(crate) fn koru() -> SettingsSurface {
    let mut surface = surface(Sections::koru());
    surface.set_voice_facts(voice_facts());
    surface.set_renderer(renderer_row());
    surface.set_ai_slot(AiSlot {
        note: "OpenAI · a key is configured".to_owned(),
        action: Some("Open AI setup…".to_owned()),
    });
    surface.offer_sample_document(true);
    surface.relayout();
    surface
}

/// Every sentence the **showing page** puts on the screen: its title and
/// description, notes, card titles and asides, row names and hints.
pub(crate) fn page_lines(surface: &SettingsSurface) -> Vec<String> {
    let mut out = Vec::new();
    for block in &surface.laid.blocks {
        match block {
            Block::Title {
                title,
                description,
                button,
                ..
            } => {
                out.push(title.clone());
                out.push(description.clone());
                out.extend(button.as_ref().map(|(label, _, _)| label.clone()));
            }
            Block::Note { text, .. } => out.push(text.clone()),
            Block::Tiles { title, .. } => out.extend(title.clone()),
            Block::Card(card) => {
                out.extend(card.title.clone());
                out.extend(card.aside.clone());
                for row in &card.rows {
                    if !matches!(row.widget, crate::page::Widget::Chips(_)) {
                        out.push(row.label.clone());
                    }
                    out.extend(row.hint.clone());
                    out.extend(row.link.as_ref().map(|(text, _)| text.clone()));
                    out.extend(row.chip.clone());
                    out.extend(row.danger_note.as_ref().map(|(text, _)| text.clone()));
                }
            }
            Block::Caption { title, link, .. } => {
                out.push(title.clone());
                out.extend(link.as_ref().map(|(text, _, _)| text.clone()));
            }
            Block::Host => {}
        }
    }
    out
}

/// Every sentence on **every page** this host has — what a person could read
/// by walking the sidebar. The original is not moved.
pub(crate) fn lines(surface: &SettingsSurface) -> Vec<String> {
    let mut walk = clone_surface(surface);
    let mut out = Vec::new();
    for page in walk.sections.pages() {
        walk.page = page;
        walk.relayout();
        out.extend(page_lines(&walk));
    }
    out
}

/// A copy of what a layout reads, for walking pages without moving the
/// original. The links are not copied — a walk never presses anything.
fn clone_surface(surface: &SettingsSurface) -> SettingsSurface {
    let mut copy = SettingsSurface::new(surface.sections);
    copy.lang = surface.lang;
    copy.viewport = surface.viewport;
    copy.global = surface.global.clone();
    copy.terminal = surface.terminal.clone();
    copy.pinned_show_title = surface.pinned_show_title;
    copy.close_behavior = surface.close_behavior;
    copy.voice_language = surface.voice_language.clone();
    copy.voice_input = surface.voice_input.clone();
    copy.voice_tier = surface.voice_tier;
    copy.voice_gesture = surface.voice_gesture;
    copy.spelling_enabled = surface.spelling_enabled;
    copy.spelling_language = surface.spelling_language.clone();
    copy.spelling_languages = surface.spelling_languages.clone();
    copy.spelling_note = surface.spelling_note.clone();
    copy.link_previews = surface.link_previews;
    copy.dictionary = surface.dictionary.clone();
    copy.reader = surface.reader.clone();
    copy.voice = surface.voice.clone();
    copy.renderer = surface.renderer.clone();
    copy.agent_providers = surface.agent_providers.clone();
    copy.ai = surface.ai.clone();
    copy.telemetry = surface.telemetry;
    copy.profiling = surface.profiling;
    copy.sample_document = surface.sample_document;
    copy.availability = surface.availability;
    copy.notice = surface.notice.clone();
    copy.host_section_height = surface.host_section_height;
    copy
}

/// A word a person can press on the showing page, and where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Found {
    /// A segment, tile or button: hit `n` of the page.
    Hit(usize),
    /// Option `item` of dropdown `dropdown`.
    Option { dropdown: usize, item: usize },
    /// A stepper's readout: it reads as chosen and cannot be pressed.
    Readout,
}

/// Every word a widget on the showing page carries, with where pressing it
/// lands and whether it reads as chosen.
pub(crate) fn words(surface: &SettingsSurface) -> Vec<(String, Found, bool)> {
    fn walk(widget: &Widget, laid: &Laid, out: &mut Vec<(String, Found, bool)>) {
        match widget {
            Widget::Segmented {
                labels,
                selected,
                first,
                ..
            } => {
                for (i, label) in labels.iter().enumerate() {
                    out.push((label.clone(), Found::Hit(first + i), *selected == Some(i)));
                }
            }
            Widget::Dropdown { dropdown, .. } => {
                for (item, (_, option)) in laid.dropdowns[*dropdown].options.iter().enumerate() {
                    out.push((
                        option.label.clone(),
                        Found::Option {
                            dropdown: *dropdown,
                            item,
                        },
                        option.selected,
                    ));
                }
            }
            Widget::Button { label, hit, .. } | Widget::Link { label, hit, .. } => {
                out.push((label.clone(), Found::Hit(*hit), false));
            }
            Widget::Stepper { value, .. } => {
                out.push((value.clone(), Found::Readout, true));
            }
            Widget::Pair(a, b) => {
                walk(a, laid, out);
                walk(b, laid, out);
            }
            Widget::Chips(chips) => {
                for chip in chips {
                    out.push((chip.label.clone(), Found::Hit(chip.hit), chip.selected));
                }
            }
            Widget::None | Widget::Toggle { .. } | Widget::Swatches { .. } => {}
        }
    }
    let mut out = Vec::new();
    for block in &surface.laid.blocks {
        match block {
            Block::Tiles { tiles, .. } => {
                for tile in tiles {
                    out.push((tile.label.clone(), Found::Hit(tile.hit), tile.selected));
                }
            }
            Block::Card(card) => {
                for row in &card.rows {
                    // A link ending a row's hint is pressed like any control.
                    if let Some((text, hit)) = &row.link {
                        out.push((text.clone(), Found::Hit(*hit), false));
                    }
                    walk(&row.widget, &surface.laid, &mut out);
                }
            }
            Block::Caption {
                link: Some((text, _, hit)),
                ..
            } => out.push((text.clone(), Found::Hit(*hit), false)),
            Block::Title {
                button: Some((label, _, hit)),
                ..
            } => out.push((label.clone(), Found::Hit(*hit), false)),
            _ => {}
        }
    }
    out
}

/// Every pressable word on the showing page.
pub(crate) fn labels(surface: &SettingsSurface) -> Vec<String> {
    words(surface)
        .into_iter()
        .filter(|(_, found, _)| *found != Found::Readout)
        .map(|(word, _, _)| word)
        .collect()
}

pub(crate) fn find(surface: &SettingsSurface, word: &str) -> Option<Found> {
    words(surface)
        .into_iter()
        .find(|(w, found, _)| w == word && *found != Found::Readout)
        .map(|(_, found, _)| found)
}

/// The content-space rect a word is pressed at: the control itself, or for a
/// dropdown option the field that opens its list. Showing page only.
pub(crate) fn rect_of(surface: &SettingsSurface, word: &str) -> Option<Rect> {
    match find(surface, word)? {
        Found::Hit(index) => Some(surface.laid.hits[index].rect),
        Found::Option { dropdown, .. } => Some(surface.laid.dropdowns[dropdown].field),
        Found::Readout => None,
    }
}

/// Whether the word reads as the current choice on the showing page.
pub(crate) fn is_active(surface: &SettingsSurface, word: &str) -> bool {
    words(surface)
        .into_iter()
        .any(|(w, _, chosen)| w == word && chosen)
}

/// Show the first page (in sidebar order) that carries `word`.
pub(crate) fn goto(surface: &mut SettingsSurface, word: &str) -> bool {
    for page in surface.sections.pages() {
        surface.page = page;
        surface.scroll = 0.0;
        surface.relayout();
        if words(surface).iter().any(|(w, _, _)| w == word) {
            return true;
        }
    }
    false
}

/// Press the viewport point over a content-space rect, scrolling it into view
/// first as a person would.
pub(crate) fn press_rect(surface: &mut SettingsSurface, rect: Rect) -> bool {
    surface.reveal_content_rect(rect);
    let (x, y) = rect.centre();
    surface.mouse_down(x, y - surface.scroll)
}

/// Press the control carrying this word — on whichever page has it, opening
/// its dropdown first when it is an option. Panics if there is none, because a
/// test that silently pressed nothing would pass for the wrong reason.
pub(crate) fn press(surface: &mut SettingsSurface, word: &str) -> bool {
    assert!(
        goto(surface, word),
        "no control carries `{word}` on any page"
    );
    match find(surface, word).unwrap_or_else(|| panic!("`{word}` is not pressable")) {
        Found::Hit(index) => {
            let rect = surface.laid.hits[index].rect;
            press_rect(surface, rect)
        }
        Found::Option { dropdown, item } => {
            let field = surface.laid.dropdowns[dropdown].field;
            assert!(press_rect(surface, field), "the field opens its list");
            let open = surface.open.as_ref().expect("the list is open");
            let (x, y) = open.menu.item_rect(surface.viewport, item).centre();
            surface.mouse_down(x, y)
        }
        Found::Readout => unreachable!("filtered by find"),
    }
}

/// Press the control carrying `word` on one named page — for a word two pages
/// share, such as a theme's *Dark*.
pub(crate) fn press_on(surface: &mut SettingsSurface, page: PageId, word: &str) -> bool {
    surface.show_page(page);
    surface.relayout();
    match find(surface, word).unwrap_or_else(|| panic!("`{word}` is not on {page:?}")) {
        Found::Hit(index) => {
            let rect = surface.laid.hits[index].rect;
            press_rect(surface, rect)
        }
        Found::Option { dropdown, item } => {
            let field = surface.laid.dropdowns[dropdown].field;
            assert!(press_rect(surface, field), "the field opens its list");
            let open = surface.open.as_ref().expect("the list is open");
            let (x, y) = open.menu.item_rect(surface.viewport, item).centre();
            surface.mouse_down(x, y)
        }
        Found::Readout => unreachable!("filtered by find"),
    }
}

/// The switch on the row named `row` on the showing page: its hit, and
/// whether it is on.
pub(crate) fn switch(surface: &SettingsSurface, row: &str) -> Option<(usize, bool)> {
    fn toggle(widget: &Widget) -> Option<(usize, bool)> {
        match widget {
            Widget::Toggle { on, hit, .. } => Some((*hit, *on)),
            // A switch with a button before it — an agent's *Install*.
            Widget::Pair(a, b) => toggle(a).or_else(|| toggle(b)),
            _ => None,
        }
    }
    surface.laid.blocks.iter().find_map(|block| match block {
        Block::Card(card) => card
            .rows
            .iter()
            .find_map(|r| (r.label == row).then(|| toggle(&r.widget)).flatten()),
        _ => None,
    })
}

/// Show the page with the switch named `row`, and say whether it is on.
pub(crate) fn switch_on(surface: &mut SettingsSurface, row: &str) -> bool {
    for page in surface.sections.pages() {
        surface.page = page;
        surface.relayout();
        if let Some((_, on)) = switch(surface, row) {
            return on;
        }
    }
    panic!("no switch named `{row}` on any page")
}

/// Press the switch on the row named `row`, on whichever page has it.
pub(crate) fn flip(surface: &mut SettingsSurface, row: &str) -> bool {
    for page in surface.sections.pages() {
        surface.page = page;
        surface.scroll = 0.0;
        surface.relayout();
        if let Some((hit, _)) = switch(surface, row) {
            let rect = surface.laid.hits[hit].rect;
            return press_rect(surface, rect);
        }
    }
    panic!("no switch named `{row}` on any page")
}

/// The swatch rects of the row named `row` on the showing page.
pub(crate) fn swatches(surface: &SettingsSurface, row: &str) -> Vec<Rect> {
    surface
        .laid
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Card(card) => card.rows.iter().find_map(|r| match &r.widget {
                Widget::Swatches { rects, .. } if r.label == row => Some(rects.clone()),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_default()
}

// ----------------------------------------------------------------- pages

#[test]
fn koru_lists_every_page_in_sidebar_order() {
    assert_eq!(
        Sections::koru().pages(),
        vec![
            PageId::Appearance,
            PageId::Editor,
            PageId::Voice,
            PageId::Reminders,
            PageId::Terminal,
            PageId::System,
            PageId::Shortcuts,
            PageId::AgentProviders,
            PageId::Bots,
        ]
    );
    // The standalone Terminal host, while it lasts: no Reminders, and no
    // coding agents.
    assert!(
        !Sections::terminal()
            .pages()
            .contains(&PageId::AgentProviders)
    );
    assert!(!Sections::terminal().pages().contains(&PageId::Reminders));
}

#[test]
fn shortcuts_reference_covers_the_registry_and_filters_individual_rows() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Shortcuts);
    surface.relayout();
    let rows = |surface: &SettingsSurface| {
        surface
            .laid
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Card(card) => Some(
                    card.rows
                        .iter()
                        .map(|row| (row.label.clone(), row.chip.clone()))
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>()
    };
    let all = rows(&surface);
    assert_eq!(all.len(), koru_keys::REGISTRY.len());
    let internal: Vec<_> = koru_keys::REGISTRY
        .iter()
        .filter(|entry| entry.internal_only)
        .map(|entry| entry.label)
        .collect();
    assert_eq!(
        all[all.len() - internal.len()..]
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        internal,
        "internal shortcuts follow every ordinary shortcut"
    );
    for entry in koru_keys::REGISTRY {
        assert!(all.contains(&(
            entry.label.to_owned(),
            koru_keys::show_hint(entry.id, koru_keys::Section::Reference)
        )));
    }
    surface.focus_search();
    surface.key(
        &WinitKey::Character("zoom".into()),
        Some("zoom"),
        ModifiersState::empty(),
    );
    let filtered = rows(&surface);
    assert!(!filtered.is_empty());
    assert!(filtered.len() < all.len());
    assert!(
        filtered
            .iter()
            .all(|(label, _)| label.to_lowercase().contains("zoom"))
    );
}

#[test]
fn the_sidebar_switches_pages_and_starts_each_from_the_top() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert_eq!(surface.page(), PageId::Appearance);
    let nav = surface.nav_runs(&surface.listed())[0].area;
    let system_index = surface
        .listed()
        .iter()
        .position(|p| *p == PageId::System)
        .unwrap();
    let system = NavList::row_rect(nav, system_index);
    let (x, y) = system.centre();
    surface.scroll = 30.0;
    assert!(surface.mouse_down(x, y));
    assert_eq!(surface.page(), PageId::System);
    assert_eq!(surface.scroll, 0.0);
    surface.relayout();
    assert!(page_lines(&surface).iter().any(|line| line == "System"));
}

/// **Narrow, the nav is chips above the page**: no column beside it, the page
/// keeps the full width, and a chip switches pages like a list row does.
#[test]
fn a_narrow_window_turns_the_nav_into_chips_above_the_page() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.relayout();
    assert!(!surface.compact());
    assert!(surface.nav_chips.is_empty());
    let wide_column = surface.column_rect();
    assert!(
        wide_column.x >= NAV_W,
        "the wide page sits right of the nav column"
    );

    surface.set_viewport(COMPACT_BELOW - 40.0, 700.0);
    surface.relayout();
    assert!(surface.compact());
    assert_eq!(surface.nav_chips.len(), surface.listed().len());
    let band = surface.sidebar_rect();
    assert_eq!(band.w, COMPACT_BELOW - 40.0, "the band spans the width");
    let column = surface.column_rect();
    assert!(
        column.y >= band.y + band.h,
        "the page starts under the chips"
    );
    assert!(
        column.x < NAV_W,
        "no nav column takes width beside the page"
    );
    let search = surface.search_rect();
    assert!(search.w <= COMPACT_SEARCH_MAX);
    for chip in &surface.nav_chips {
        assert!(chip.y >= search.y + search.h && chip.y + chip.h <= band.y + band.h);
    }

    let system_index = surface
        .listed()
        .iter()
        .position(|p| *p == PageId::System)
        .unwrap();
    let (x, y) = surface.nav_chips[system_index].centre();
    assert!(surface.mouse_down(x, y));
    assert_eq!(surface.page(), PageId::System);
}

/// **The hit-gating property, kept.** A page that is not showing has no rects,
/// so nothing on it can be pressed — the same guarantee `WelcomeView` held with
/// a flag, with nothing left to forget.
#[test]
fn a_page_that_is_not_showing_has_no_pressable_rect() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    surface.relayout();
    assert!(
        find(&surface, "Quit").is_none(),
        "System's rows are not here"
    );
    surface.show_page(PageId::System);
    surface.relayout();
    assert!(find(&surface, "Quit").is_some());
}

#[test]
fn a_page_this_host_does_not_have_is_refused() {
    let mut surface = SettingsSurface::new(Sections {
        terminal: false,
        ..Sections::koru()
    });
    assert!(!surface.show_page(PageId::Terminal));
    assert_ne!(surface.page(), PageId::Terminal);
}

/// Search narrows the sidebar by what a page holds, not only by its name.
#[test]
fn searching_narrows_the_sidebar_by_what_a_page_holds() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let search = surface.search_rect();
    let (x, y) = search.centre();
    assert!(surface.mouse_down(x, y));
    for c in "microphone".chars() {
        let text = c.to_string();
        assert!(surface.key(
            &WinitKey::Character(text.clone().into()),
            Some(&text),
            ModifiersState::empty()
        ));
    }
    assert_eq!(surface.listed(), vec![PageId::Voice]);
    // Enter goes to the first page it kept.
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(surface.page(), PageId::Voice);
    assert!(PageId::System.matches(koru_i18n::Lang::En, "vulkan"));
    assert!(PageId::Appearance.matches(koru_i18n::Lang::En, "  Caret color "));
    assert!(!PageId::Terminal.matches(koru_i18n::Lang::En, "dictionary"));
}

/// `focus_search` is the chord's way in: the box takes the keyboard with its
/// query selected, so the next search replaces the last one instead of being
/// typed onto its end.
#[test]
fn focusing_the_search_box_selects_its_query_for_the_next_one() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(!surface.search_focused());
    surface.focus_search();
    assert!(surface.search_focused());
    let type_in = |surface: &mut SettingsSurface, word: &str| {
        for c in word.chars() {
            let text = c.to_string();
            assert!(surface.key(
                &WinitKey::Character(text.clone().into()),
                Some(&text),
                ModifiersState::empty()
            ));
        }
    };
    type_in(&mut surface, "microphone");
    assert_eq!(surface.listed(), vec![PageId::Voice]);
    // Focused again, the old query is selected: the new one replaces it.
    surface.focus_search();
    assert!(surface.search_focused());
    type_in(&mut surface, "vulkan");
    assert_eq!(
        surface.listed(),
        vec![PageId::System],
        "\"vulkan\", not \"microphonevulkan\""
    );
}

#[test]
fn scroll_search_keeps_appearance_and_shows_the_speed_control() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Editor);
    surface.focus_search();
    assert!(surface.key(
        &WinitKey::Character("Scroll".into()),
        Some("Scroll"),
        ModifiersState::empty()
    ));
    surface.relayout();
    assert_eq!(surface.listed(), vec![PageId::Appearance]);
    let lines = page_lines(&surface);
    assert!(lines.iter().any(|line| line == "Scroll speed"));
    assert!(!lines.iter().any(|line| line == "Text rendering"));
    for lang in Lang::ALL {
        for key in [Key::SettingsScrollSpeed, Key::SettingsScrollSpeedHint] {
            assert!(PageId::Appearance.matches(lang, koru_i18n::t(lang, key)));
        }
    }
}

#[test]
fn quick_search_filters_cards_and_escape_restores_them_after_focus_moves() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_spelling(
        true,
        LanguageChoice::default(),
        vec![(LanguageChoice::default(), "Automatic".to_owned())],
        None,
    );
    surface.show_page(PageId::Editor);
    surface.relayout();
    let original = page_lines(&surface);
    surface.focus_search();
    assert!(surface.key(
        &WinitKey::Character("lang".into()),
        Some("lang"),
        ModifiersState::empty()
    ));
    surface.relayout();
    let lines = page_lines(&surface);
    assert!(lines.iter().any(|line| line == "Spelling"));
    assert!(!lines.iter().any(|line| line == "Documents"));
    assert!(
        !lines
            .iter()
            .any(|line| line == "Page width for new documents")
    );
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert!(!surface.search_focused());
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(surface.search.is_empty());
    assert_eq!(surface.listed(), surface.sections.pages());
    assert_eq!(page_lines(&surface), original);
    assert!(!surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
}

#[test]
fn unmatched_search_hides_host_pages_until_escape() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_host_pages(vec![HostPage::new(7, "Linked devices", "Sync options")]);
    surface.show_page(PageId::Host(7));
    surface.focus_search();
    surface.key(
        &WinitKey::Character("zzzzz".into()),
        Some("zzzzz"),
        ModifiersState::empty(),
    );
    assert_eq!(surface.visible_page(), None);
    assert!(
        page_lines(&surface)
            .iter()
            .any(|line| line == koru_i18n::t(Lang::En, Key::SettingsSearchEmpty))
    );
    surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(surface.visible_page(), Some(PageId::Host(7)));
}

/// Blank space is blank space: the margins beside the page column belong to
/// nobody.
#[test]
fn blank_space_beside_the_column_mutates_nothing() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    // Below the sidebar's last row (Coding's *Agent runtimes* now sits
    // where 300 used to be blank).
    assert!(!surface.mouse_down(NAV_W + 4.0, 600.0));
    assert!(!surface.mouse_down(996.0, 300.0));
    assert!(surface.take_requests().is_empty());
}

// ------------------------------------------------------------- dropdowns

#[test]
fn a_dropdown_opens_its_list_and_a_choice_closes_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::body_font();
    let mut surface = koru();
    assert!(press(&mut surface, theme::FontChoice::Lora.label()));
    assert!(surface.open.is_none(), "choosing closes the list");
    // The first Lora on the page is the App font's; it moved, and only it.
    assert_eq!(theme::ui_font(), theme::FontChoice::Lora);
    theme::set_ui_font(was);
    theme::set_body_font(was);
}

/// **A font list previews the lit face on the whole app**, and only a
/// choice keeps it: the face under the pointer shows everywhere at once,
/// leaving the list without choosing puts the chosen face back, and what
/// Settings saves (`chosen_font`) never sees the preview.
#[test]
fn a_font_list_previews_the_lit_face_and_only_a_choice_keeps_it() {
    use theme::{FontChoice, FontSlot};
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::chosen_font(FontSlot::Ui);
    theme::set_ui_font(FontChoice::Inter);
    let mut surface = koru();
    let lora = FontChoice::Lora.label();
    assert!(goto(&mut surface, lora));
    // The first Lora on the page is the App font's.
    let Some(Found::Option { dropdown, item }) = find(&surface, lora) else {
        panic!("Lora is an option of a list");
    };
    let field = surface.laid.dropdowns[dropdown].field;
    assert!(press_rect(&mut surface, field));
    let at = |surface: &SettingsSurface| {
        surface
            .open
            .as_ref()
            .expect("the list is open")
            .menu
            .item_rect(surface.viewport, item)
            .centre()
    };
    let (x, y) = at(&surface);
    assert!(surface.mouse_move(x, y));
    assert_eq!(
        theme::ui_font(),
        FontChoice::Lora,
        "the app shows the lit face"
    );
    assert_eq!(theme::chosen_font(FontSlot::Ui), FontChoice::Inter);
    assert!(
        !is_active(&surface, lora),
        "the list still ticks the choice"
    );

    // Escape: no choice, and the chosen face is back.
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(theme::ui_font(), FontChoice::Inter);

    // Lit and chosen: it stays.
    assert!(press_rect(&mut surface, field));
    let (x, y) = at(&surface);
    surface.mouse_move(x, y);
    assert!(surface.mouse_down(x, y));
    assert_eq!(theme::ui_font(), FontChoice::Lora);
    assert_eq!(theme::chosen_font(FontSlot::Ui), FontChoice::Lora);
    theme::set_ui_font(was);
}

#[test]
fn a_press_outside_an_open_list_closes_it_and_presses_nothing() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::System);
    surface.relayout();
    let field = rect_of(&surface, "Vulkan").expect("the renderer field");
    assert!(press_rect(&mut surface, field));
    assert!(surface.open.is_some());
    let quit = rect_of(&surface, "Quit").expect("the closing row");
    let (x, y) = quit.centre();
    assert!(
        surface.mouse_down(x, y - surface.scroll),
        "the press is ours"
    );
    assert!(surface.open.is_none());
    assert!(
        surface.take_requests().is_empty(),
        "and Quit was not chosen"
    );
}

#[test]
fn the_keyboard_steps_through_an_open_list() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::System);
    surface.relayout();
    let field = rect_of(&surface, "Vulkan").expect("the renderer field");
    assert!(press_rect(&mut surface, field));
    // Opens on the value in force (Auto, the first), steps to DirectX 12.
    let down = WinitKey::Named(NamedKey::ArrowDown);
    assert!(surface.key(&down, None, ModifiersState::empty()));
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetRenderer("dx12".to_owned())]
    );
    // Escape closes without choosing.
    assert!(press_rect(&mut surface, field));
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(surface.open.is_none());
    assert!(surface.take_requests().is_empty());
}

// ----------------------------------------------------------- the two owed states

#[test]
fn a_gateway_that_is_not_answering_leaves_the_rows_read_only() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_availability(Availability::Down);
    surface.show_page(PageId::Editor);
    surface.relayout();
    let drawn = page_lines(&surface);
    assert!(
        drawn
            .iter()
            .any(|line| line == koru_i18n::t(Lang::En, Key::SettingsUnavailableReadOnly)),
        "the page must say why it is read-only: {drawn:?}"
    );
    // Visible, not gone: the rows are still there, carrying their last values.
    assert!(rect_of(&surface, "apply to all").is_some());
}

#[test]
fn a_read_only_surface_takes_the_press_and_changes_nothing() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_availability(Availability::Down);
    let before = theme::density();
    assert!(
        press(&mut surface, "Compact"),
        "the press is still ours — the pointer is over a control"
    );
    assert_eq!(theme::density(), before, "and it moved nothing");
    assert!(surface.take_requests().is_empty());
}

#[test]
fn a_read_only_surface_shows_no_press_cursor() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Editor);
    surface.relayout();
    let rect = rect_of(&surface, "apply to all").expect("the button");
    let (x, y) = rect.centre();
    surface.mouse_move(x, y);
    assert_eq!(surface.cursor_icon(), koru_ui::cursor::PRESS);
    surface.set_availability(Availability::Down);
    assert_eq!(surface.cursor_icon(), koru_ui::cursor::IDLE);
}

/// **S23.** A write that did not land comes back as the stored value, and the
/// surface says so rather than going on showing what nobody kept.
#[test]
fn a_refused_write_reconciles_visibly_with_a_quiet_notice() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface =
        SettingsSurface::with_links(Sections::koru(), SettingsLinks::inert(false, true));
    surface.set_viewport(1000.0, 700.0);
    // The person asks for their own cursor, then a thick one.
    assert!(flip(&mut surface, "Match the editor caret"));
    surface.links.take_outstanding_terminal();
    assert!(press_on(
        &mut surface,
        PageId::Terminal,
        koru_i18n::t(Lang::En, Key::TerminalCursorThick)
    ));
    assert_eq!(surface.terminal.cursor_width, TerminalCursorWidth::Thick);
    assert!(surface.notice().is_none(), "nothing has failed yet");

    // The authority re-read the file and answered with what it kept.
    let refused = TerminalSettings::default();
    surface.adopt_terminal(&refused);
    assert_eq!(
        surface.terminal.cursor_width,
        TerminalCursorWidth::default(),
        "the control is back on the authoritative value"
    );
    let said = surface.notice().expect("a notice").text().to_owned();
    assert_eq!(said, koru_i18n::t(Lang::En, Key::SettingsNotSaved));
    surface.relayout();
    assert!(page_lines(&surface).contains(&said));
}

/// A field this surface never asked about moving is another window's change
/// arriving — convergence, not refusal, and it says nothing.
#[test]
fn another_windows_change_arriving_is_not_a_failed_write() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface =
        SettingsSurface::with_links(Sections::koru(), SettingsLinks::inert(false, true));
    surface.set_viewport(1000.0, 700.0);
    let elsewhere = TerminalSettings {
        theme: ThemeChoice::Dark,
        ..TerminalSettings::default()
    };
    assert!(surface.adopt_terminal(&elsewhere));
    assert!(
        surface.notice().is_none(),
        "nothing was outstanding, so nothing was refused"
    );
    surface.show_page(PageId::Terminal);
    surface.relayout();
    assert!(is_active(&surface, "Dark"));
}

/// A committed write clears nothing and says nothing.
#[test]
fn a_write_the_authority_kept_says_nothing() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface =
        SettingsSurface::with_links(Sections::koru(), SettingsLinks::inert(false, true));
    surface.set_viewport(1000.0, 700.0);
    surface.show_page(PageId::Terminal);
    surface.relayout();
    let dark = rect_of(&surface, "Dark").expect("the terminal theme");
    assert!(press_rect(&mut surface, dark));
    let kept = TerminalSettings {
        theme: ThemeChoice::Dark,
        ..TerminalSettings::default()
    };
    surface.adopt_terminal(&kept);
    assert!(surface.notice().is_none());
}

// ------------------------------------------------------------ the host contract

#[test]
fn a_request_is_drained_once() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(press(&mut surface, "apply to all"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::ApplyLayoutToAllDocuments]
    );
    assert!(surface.take_requests().is_empty(), "and only once");
}

#[test]
fn the_renderer_row_hands_the_host_its_own_token() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    assert!(press(&mut surface, "Vulkan"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetRenderer("vulkan".to_owned())],
        "the surface never learns what a RendererBackend is"
    );
}

/// **The row shows what is stored, not what was pressed.** A pick is only a
/// request; the field and its tick move when the host hands back a fresh
/// reading of `renderer.conf`, so a write that did not land visibly does not
/// switch — and one that did, does.
#[test]
fn the_renderer_row_follows_the_hosts_fresh_reading() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let closed = |surface: &SettingsSurface| {
        surface.laid.blocks.iter().find_map(|block| match block {
            Block::Card(card) => card.rows.iter().find_map(|row| match &row.widget {
                Widget::Dropdown { value, .. } if row.label == "Renderer" => Some(value.clone()),
                _ => None,
            }),
            _ => None,
        })
    };
    assert!(press(&mut surface, "DirectX 12"));
    assert_eq!(
        surface.take_requests(),
        vec![Request::SetRenderer("dx12".to_owned())]
    );
    surface.relayout();
    assert_eq!(
        closed(&surface).as_deref(),
        Some("Auto"),
        "nothing stored yet"
    );
    assert!(is_active(&surface, "Auto"));

    // The host wrote it and read the file back.
    surface.set_renderer(RendererRow {
        current: "dx12".to_owned(),
        ..renderer_row()
    });
    surface.relayout();
    assert_eq!(closed(&surface).as_deref(), Some("DirectX 12"));
    assert!(is_active(&surface, "DirectX 12"));
    assert!(!is_active(&surface, "Auto"));
}

/// A host that offers no renderer choice — macOS has one backend — gets no row
/// rather than a control with nothing to control.
#[test]
fn a_host_with_no_renderer_choice_draws_no_renderer_row() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_renderer(RendererRow::none());
    assert!(!lines(&surface).iter().any(|line| line == "Renderer"));
    assert!(!goto(&mut surface, "Vulkan"));
}

/// **No Koru AI card, for now**, even with the slot filled: its providers are
/// set up in Koru AI itself, and the System page no longer names them.
#[test]
fn a_filled_ai_slot_draws_no_card_for_now() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    let drawn = lines(&surface);
    assert!(!drawn.iter().any(|line| line == "Koru AI"));
    assert!(
        !drawn
            .iter()
            .any(|line| line == "Providers, models and reasoning")
    );
    assert!(
        !drawn
            .iter()
            .any(|line| line == "OpenAI · a key is configured")
    );
    assert!(!goto(&mut surface, "Open AI setup…"));
}

/// A host that fills nothing draws no AI card either — an empty card is worse
/// than no card.
#[test]
fn an_unfilled_ai_slot_draws_nothing() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let surface = surface(Sections::koru());
    assert!(!lines(&surface).iter().any(|line| line == "AI"));
}

// ------------------------------------------------------ the host's page

#[test]
fn the_host_slot_exists_only_on_the_reminders_page() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_host_section_height(137.0);
    surface.relayout();
    assert!(surface.host_section_rect().is_none(), "not on Appearance");
    surface.show_page(PageId::Reminders);
    surface.relayout();
    let slot = surface.host_section_rect().expect("the host slot");
    assert_eq!(slot.h, 137.0);
    let column = surface.column_rect();
    assert_eq!((slot.x, slot.w), (column.x, column.w));
    assert!(surface.content_bottom() > slot.y + slot.h);
}

#[test]
fn a_zero_height_host_section_still_reports_its_insertion_point() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Reminders);
    surface.set_host_section_height(0.0);
    surface.relayout();
    let bottom = surface.content_bottom();
    let insertion = surface.host_section_rect().expect("insertion point");
    assert_eq!(insertion.h, 0.0);
    surface.set_host_section_height(f32::NAN);
    surface.relayout();
    assert_eq!(
        surface.content_bottom(),
        bottom,
        "an invalid height takes no room"
    );
}

#[test]
fn host_geometry_uses_the_shared_scroll_and_draw_clip() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.show_page(PageId::Reminders);
    surface.set_host_section_height(900.0);
    surface.relayout();
    surface.scroll_by(winit::event::MouseScrollDelta::PixelDelta(
        winit::dpi::PhysicalPosition::new(0.0, -40.0),
    ));
    assert_eq!(surface.content_y(12.0), 52.0);

    let mut scene = Scene::new();
    surface.draw(&mut scene, Affine::IDENTITY);
    let called = std::cell::Cell::new(false);
    surface.draw_host_section(&mut scene, Affine::IDENTITY, |_, _, slot| {
        called.set(true);
        assert_eq!(slot, surface.host_section_rect().expect("host slot"));
    });
    assert!(called.get());

    surface.show_page(PageId::Appearance);
    surface.relayout();
    let not_called = std::cell::Cell::new(true);
    surface.draw_host_section(&mut scene, Affine::IDENTITY, |_, _, _| {
        not_called.set(false);
    });
    assert!(not_called.get(), "no slot off the Reminders page");
}

// ----------------------------------------------------------------- scrolling

#[test]
fn the_page_scrolls_and_a_press_follows_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_viewport(1000.0, 300.0);
    surface.show_page(PageId::Editor);
    surface.relayout();
    let rect = rect_of(&surface, "apply to all").expect("the button");
    let (x, y) = rect.centre();
    surface.scroll_by(winit::event::MouseScrollDelta::PixelDelta(
        winit::dpi::PhysicalPosition::new(0.0, -40.0),
    ));
    assert!(
        surface.mouse_down(x, y - 40.0),
        "the control moved up by exactly what the wheel moved"
    );
    assert_eq!(
        surface.take_requests(),
        vec![Request::ApplyLayoutToAllDocuments]
    );
}

#[test]
fn scrolling_never_goes_above_the_top() {
    let mut surface = SettingsSurface::new(Sections::koru());
    surface.scroll_by(winit::event::MouseScrollDelta::PixelDelta(
        winit::dpi::PhysicalPosition::new(0.0, 200.0),
    ));
    assert_eq!(surface.scroll, 0.0);
}

#[test]
fn revealing_a_host_rect_scrolls_minimally_and_clamps_to_content() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_viewport(1000.0, 260.0);
    surface.show_page(PageId::Reminders);
    surface.set_host_section_height(300.0);
    surface.relayout();
    let host = surface.host_section_rect().unwrap();
    let target = Rect::new(host.x, host.y + 220.0, 132.0, 32.0);

    assert!(surface.reveal_content_rect(target));
    assert!(target.y >= surface.scroll + 16.0);
    assert!(target.y + target.h <= surface.scroll + 260.0 - 16.0);
    assert!(!surface.reveal_content_rect(target));

    let top = Rect::new(host.x, 0.0, 132.0, 32.0);
    assert!(surface.reveal_content_rect(top));
    assert_eq!(surface.scroll, 0.0);
}

// ------------------------------------------------------------------ keyboard

/// With no list open and the search box not focused, every key belongs to the
/// host, which sees it first.
#[test]
fn the_surface_claims_no_chord_of_its_own() {
    let mut surface = SettingsSurface::new(Sections::koru());
    assert!(!surface.key(
        &WinitKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
}

// ------------------------------------------------------------ inspection

/// **Every control is a shared component, and every row nests under its
/// card** — what the maintainers checks in the inspector, checked here first.
#[test]
fn every_page_draws_shared_components_nested_in_cards() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    for page in [
        PageId::Appearance,
        PageId::Editor,
        PageId::Terminal,
        PageId::System,
    ] {
        surface.show_page(page);
        let capture =
            inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0.0, 0.0, 1000.0, 700.0));
        surface.draw(&mut Scene::new(), Affine::IDENTITY);
        let snapshot = capture.finish();
        let records = &snapshot.records;
        let named = |name: &str| records.iter().filter(|r| r.name == name).count();
        // Two runs: the ungrouped pages, and Coding's under its heading.
        assert_eq!(named("KoruNavList"), 2, "{page:?}");
        assert!(named("KoruCard") >= 1, "{page:?}");
        let under = |index: usize, ancestor: &str| {
            let mut at = records[index].parent;
            while let Some(i) = at {
                if records[i].name == ancestor {
                    return true;
                }
                at = records[i].parent;
            }
            false
        };
        for (index, record) in records.iter().enumerate() {
            if record.name == "KoruCardRow" {
                assert!(under(index, "KoruCard"), "{page:?}: a row escaped its card");
            }
            if matches!(
                record.name,
                "KoruSegmented" | "KoruDropdown" | "KoruToggle" | "KoruSwatch" | "KoruStepper"
            ) {
                assert!(
                    under(index, "KoruCardRow"),
                    "{page:?}: a {} escaped its row",
                    record.name
                );
            }
        }
    }
}

/// **The nav and the page sit together**, centred as one group: in a wide
/// window the page starts right after the nav, not in the middle of what the
/// nav leaves.
#[test]
fn a_wide_window_keeps_the_page_beside_the_nav() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let mut surface = koru();
    surface.set_viewport(2400.0, 900.0);
    surface.relayout();
    let nav = surface.sidebar_rect();
    let column = surface.column_rect();
    assert!(
        (column.x - (nav.x + nav.w) - PAGE_MARGIN).abs() < 0.5,
        "the page starts one margin after the nav"
    );
    let left = nav.x;
    let right = 2400.0 - (column.x + column.w + PAGE_MARGIN);
    assert!(
        (left - right).abs() < 1.0,
        "the group is centred: {left} vs {right}"
    );
    // The nav's own parts move with it.
    assert!(surface.search_rect().x >= nav.x);
    assert!(surface.nav_rect().x >= nav.x);
}

/// **The Size row previews and keeps a document size** the way the font
/// lists do: the lit size shows on every document, the choice does not move
/// until a click, and Escape puts it back.
#[test]
fn text_settings_preview_without_saving_and_restore_on_dismissal() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    use koru_draw::theme::preview::{PreviewSlot, previewed};
    let original = koru_draw::text_rendering::saved();
    let original_weight = theme::chosen_heading_weight();
    for (label, slot, bits) in [
        (
            "0.75",
            PreviewSlot::TextOffset(koru_draw::theme::is_dark()),
            0.75_f32.to_bits(),
        ),
        (
            "1.5",
            PreviewSlot::TextGamma(koru_draw::theme::is_dark()),
            1.5_f32.to_bits(),
        ),
        (
            "30%",
            PreviewSlot::TextCutoff(koru_draw::theme::is_dark()),
            0.3_f32.to_bits(),
        ),
        (
            "MSAA8",
            PreviewSlot::TextAntialiasing(koru_draw::theme::is_dark()),
            1,
        ),
        ("500", PreviewSlot::HeadingWeight, 500),
    ] {
        koru_draw::text_rendering::set(koru_settings::TextRendering::default());
        theme::set_heading_weight(600);
        let saved = koru_draw::text_rendering::saved();
        let mut surface = koru();
        assert!(goto(&mut surface, label));
        let Some(Found::Option { dropdown, item }) = find(&surface, label) else {
            panic!("missing {label}")
        };
        let field = surface.laid.dropdowns[dropdown].field;
        assert!(press_rect(&mut surface, field));
        let at = |surface: &SettingsSurface| {
            surface
                .open
                .as_ref()
                .unwrap()
                .menu
                .item_rect(surface.viewport, item)
                .centre()
        };
        let (x, y) = at(&surface);
        surface.mouse_move(x, y);
        assert_eq!(previewed(slot), Some(bits), "{label} shows immediately");
        assert_eq!(
            koru_draw::text_rendering::saved(),
            saved,
            "hover never changes persisted values"
        );
        assert_eq!(theme::chosen_heading_weight(), 600);
        assert!(surface.key(
            &WinitKey::Named(NamedKey::Escape),
            None,
            ModifiersState::empty()
        ));
        assert_eq!(previewed(slot), None);
        assert_eq!(koru_draw::text_rendering::current(), saved);
        assert_eq!(theme::heading_weight(), 600);

        assert!(press_rect(&mut surface, field));
        let (x, y) = at(&surface);
        surface.mouse_move(x, y);
        let shown = (
            koru_draw::text_rendering::current(),
            theme::heading_weight(),
        );
        assert!(surface.mouse_down(x, y));
        assert_eq!(previewed(slot), None);
        assert_eq!(
            (
                koru_draw::text_rendering::saved(),
                theme::chosen_heading_weight()
            ),
            shown,
            "click commits {label}"
        );
    }
    koru_draw::text_rendering::set(original);
    theme::set_heading_weight(original_weight);
}

#[test]
fn the_size_row_previews_the_lit_size_and_only_a_choice_keeps_it() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    theme::set_doc_text_size(None);
    let mut surface = koru();
    let twenty = "20 px";
    assert!(goto(&mut surface, twenty));
    let Some(Found::Option { dropdown, item }) = find(&surface, twenty) else {
        panic!("20 px is an option of a list");
    };
    let field = surface.laid.dropdowns[dropdown].field;
    assert!(press_rect(&mut surface, field));
    let at = |surface: &SettingsSurface| {
        surface
            .open
            .as_ref()
            .expect("the list is open")
            .menu
            .item_rect(surface.viewport, item)
            .centre()
    };
    let (x, y) = at(&surface);
    surface.mouse_move(x, y);
    assert_eq!(theme::doc_text_size(), 20.0, "documents show the lit size");
    assert_eq!(theme::chosen_doc_text_size(), None);
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(theme::doc_text_size(), 14.0);
    assert!(press_rect(&mut surface, field));
    let (x, y) = at(&surface);
    surface.mouse_move(x, y);
    assert!(surface.mouse_down(x, y));
    assert_eq!(theme::chosen_doc_text_size(), Some(20));
    theme::set_doc_text_size(None);
}

/// **The app's text size is a list beside the app font** (Steven,
/// 2026-12-01): 14 to 18 px, 14 named the default and ticked until a size is
/// chosen. Lighting a size does not preview it — the list itself would grow
/// under the pointer — and choosing one keeps it.
#[test]
fn the_app_size_row_keeps_a_chosen_size_and_does_not_preview() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    theme::set_app_text_size(None);
    let mut surface = koru();
    assert!(goto(&mut surface, "14 px (default)"));
    let dropdown = surface
        .laid
        .dropdowns
        .iter()
        .position(|dropdown| matches!(dropdown.options.first(), Some((Action::AppTextSize(_), _))))
        .expect("the app text size list");
    let sizes: Vec<u8> = surface.laid.dropdowns[dropdown]
        .options
        .iter()
        .map(|(action, _)| match action {
            Action::AppTextSize(px) => *px,
            _ => panic!("only sizes"),
        })
        .collect();
    assert_eq!(sizes, koru_settings::AppTextSize::ALL);
    assert!(surface.laid.dropdowns[dropdown].options[0].1.selected);
    let item = sizes.iter().position(|&px| px == 16).unwrap();
    let field = surface.laid.dropdowns[dropdown].field;
    assert!(press_rect(&mut surface, field));
    let (x, y) = surface
        .open
        .as_ref()
        .expect("the list is open")
        .menu
        .item_rect(surface.viewport, item)
        .centre();
    surface.mouse_move(x, y);
    assert_eq!(theme::app_text_size(), 14.0, "no preview");
    assert!(surface.mouse_down(x, y));
    assert_eq!(theme::chosen_app_text_size(), Some(16));
    assert_eq!(theme::role::ui().metrics.size, 16.0);
    theme::set_app_text_size(None);
}

/// *More fonts…* ends a font list and asks the host for the picker; a role
/// set to an installed family missing here lists it, ticked, as not
/// installed rather than ticking the default it draws.
#[test]
fn more_fonts_asks_the_host_and_a_missing_family_is_named() {
    use koru_settings::{FamilyName, FontSetting};
    use theme::FontSlot;
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    let was = theme::font_setting(FontSlot::Ui);
    theme::set_font_setting(
        FontSlot::Ui,
        FontSetting::Installed(FamilyName::new("No Such Face 9000").unwrap()),
    );
    let mut surface = koru();
    let missing = "No Such Face 9000 (not installed)";
    assert!(goto(&mut surface, missing));
    assert!(is_active(&surface, missing), "the missing family is ticked");
    let more = koru_i18n::t(koru_i18n::Lang::En, koru_i18n::Key::SettingsMoreFonts);
    let Some(Found::Option { dropdown, item }) = find(&surface, more) else {
        panic!("More fonts… ends the list");
    };
    let field = surface.laid.dropdowns[dropdown].field;
    assert!(press_rect(&mut surface, field));
    let (x, y) = surface
        .open
        .as_ref()
        .expect("the list is open")
        .menu
        .item_rect(surface.viewport, item)
        .centre();
    surface.mouse_move(x, y);
    assert!(surface.mouse_down(x, y));
    assert_eq!(
        surface.take_requests(),
        vec![Request::MoreFonts(crate::FontRole::App)]
    );
    theme::set_font_setting(FontSlot::Ui, was);
}

#[test]
fn custom_color_popover_previews_commits_cancels_and_resets_for_base_and_accent() {
    let _guard = GLOBALS.lock().unwrap_or_else(|held| held.into_inner());
    struct Restore {
        dark: bool,
        base_light: Option<u32>,
        accent_dark: Option<u32>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            theme::set_dark(self.dark);
            theme::set_base_color(false, self.base_light);
            theme::set_accent_color(true, self.accent_dark);
        }
    }
    let _restore = Restore {
        dark: theme::is_dark(),
        base_light: theme::base_color(false),
        accent_dark: theme::accent_color(true),
    };
    theme::set_dark(false);
    theme::set_base_color(false, Some(0xAAABAC));
    koru_ui::color_popover::ColorHistory::default().restore_with_theme();
    theme::set_base_color(false, Some(theme::BASE_TINTS_LIGHT[0]));
    assert_eq!(
        ColorPopoverMode::Base { dark: false }.theme_swatch(),
        Some(0xAAABAC)
    );
    koru_ui::color_popover::ColorHistory::default().restore();
    theme::set_base_color(false, None);
    theme::set_accent_color(true, None);

    let mut surface = koru();
    surface.show_page(PageId::Appearance);
    surface.relayout();

    // 1. Open Light Base custom popover -> preview via hex -> Escape cancels without saving.
    let base_rect = surface
        .laid
        .hits
        .iter()
        .find(|hit| {
            matches!(
                hit.target,
                Target::CustomColor(ColorPopoverMode::Base { dark: false })
            )
        })
        .expect("light base custom swatch")
        .rect;
    assert!(press_rect(&mut surface, base_rect));
    assert!(surface.color_popover_open());

    let hex_rect = surface
        .color_popover
        .as_ref()
        .unwrap()
        .popover
        .layout(&mut surface.engine, surface.viewport)
        .hex;
    assert!(surface.mouse_double_click(hex_rect.x + 8.0, hex_rect.y + 8.0));
    assert!(surface.key(
        &WinitKey::Character("#DCE8F8".into()),
        Some("#DCE8F8"),
        ModifiersState::empty(),
    ));
    assert_eq!(
        theme::rendered_base_color(false),
        Some(0xDCE8F8),
        "typing hex live-previews the base color"
    );
    assert_eq!(
        theme::base_color(false),
        None,
        "live preview never mutates the saved base color"
    );

    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty(),
    ));
    assert!(!surface.color_popover_open());
    assert_eq!(
        theme::rendered_base_color(false),
        None,
        "Escape reverts live preview"
    );
    assert_eq!(theme::base_color(false), None);

    // 2. Switch to Dark theme -> open Dark Accent custom popover -> edit hex -> Enter commits -> Reset clears.
    theme::set_dark(true);
    surface.relayout();
    let accent_rect = surface
        .laid
        .hits
        .iter()
        .find(|hit| {
            matches!(
                hit.target,
                Target::CustomColor(ColorPopoverMode::Accent { dark: true })
            )
        })
        .expect("dark accent custom swatch")
        .rect;
    assert!(press_rect(&mut surface, accent_rect));
    let hex_rect = surface
        .color_popover
        .as_ref()
        .unwrap()
        .popover
        .layout(&mut surface.engine, surface.viewport)
        .hex;
    assert!(surface.mouse_double_click(hex_rect.x + 8.0, hex_rect.y + 8.0));
    assert!(surface.key(
        &WinitKey::Character("#F472B6".into()),
        Some("#F472B6"),
        ModifiersState::empty(),
    ));
    assert_eq!(theme::rendered_accent_color(true), Some(0xF472B6));
    assert_eq!(theme::accent_color(true), None);
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    ));
    assert!(!surface.color_popover_open());
    assert_eq!(theme::accent_color(true), Some(0xF472B6));
    assert_eq!(
        theme::accent_color(false),
        None,
        "light accent stays independent"
    );

    // Reopen and click Reset to default.
    let accent_rect = surface
        .laid
        .hits
        .iter()
        .find(|hit| {
            matches!(
                hit.target,
                Target::CustomColor(ColorPopoverMode::Accent { dark: true })
            )
        })
        .unwrap()
        .rect;
    assert!(press_rect(&mut surface, accent_rect));
    let reset_rect = surface
        .color_popover
        .as_ref()
        .unwrap()
        .popover
        .layout(&mut surface.engine, surface.viewport)
        .reset_button;
    assert!(surface.mouse_down(
        reset_rect.x + reset_rect.w * 0.5,
        reset_rect.y + reset_rect.h * 0.5,
    ));
    assert!(!surface.color_popover_open());
    assert_eq!(theme::accent_color(true), None);
    assert_eq!(
        ColorPopoverMode::Accent { dark: true }.last_custom(),
        Some(0xF472B6)
    );
    assert!(press_rect(&mut surface, accent_rect));
    assert_eq!(
        surface.color_popover.as_ref().unwrap().popover.rgb(),
        0xF472B6
    );
    koru_ui::color_popover::ColorHistory::default().restore();
}
