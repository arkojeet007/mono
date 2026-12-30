// SPDX-License-Identifier: MPL-2.0

//! **One page at a time, laid out once and walked twice.**
//!
//! Settings is a sidebar of pages, and a page is a title, a sentence, and a
//! stack of cards of rows. This module is the builder a page's content pushes
//! onto and the record it produces: every card, row and control is measured
//! here into [`Block`]s and a flat list of [`Hit`]s, and both the draw pass and
//! every hit test walk those lists — the rule the surface followed before, *one
//! function for drawing and hit-testing*, kept.
//!
//! The controls are the shared `koru-ui` components — [`Segmented`],
//! [`Dropdown`], [`Toggle`], [`Swatch`], [`Stepper`], [`PreviewTile`] — so a row
//! here is the same control, with the same inspector identity, as anywhere
//! else in Koru. What the page decides is only which control a setting gets:
//! a handful of short words is a segmented track; anything longer, or longer
//! than the row can hold, is a dropdown.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_i18n::{Key, Lang};
use koru_ui::{
    ActionButton, Card, CardRow, Chip, Dropdown, DropdownOption, PageShell, PreviewTile, Segmented,
    Stepper, Toggle,
};
use vello::peniko::Color;

use crate::action::Action;

/// The pages, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageId {
    /// A host-owned page, identified without coupling Settings to its domain.
    Host(u128),
    Appearance,
    Editor,
    Voice,
    Reminders,
    Terminal,
    System,
    Bots,
    Shortcuts,
    /// *Coding → Agent runtimes*: which coding agents Koru shows, and
    /// whether their CLIs are ready. The host fills its rows.
    AgentProviders,
}

/// A heading in the sidebar over the pages that belong together. A page
/// with none sits in the ungrouped run at the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageGroup {
    Preferences,
    Coding,
}

impl PageGroup {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Preferences => koru_i18n::t(lang, Key::SettingsPreferences),
            Self::Coding => koru_i18n::t(lang, Key::SettingsCoding),
        }
    }
}

impl PageId {
    pub const ALL: [Self; 9] = [
        Self::Appearance,
        Self::Editor,
        Self::Voice,
        Self::Reminders,
        Self::Terminal,
        Self::System,
        Self::Shortcuts,
        Self::AgentProviders,
        // Under Coding, after the agents Bots run on (merge of main, 2026-11-23).
        Self::Bots,
    ];

    /// The sidebar heading this page sits under, if any. A group's pages
    /// follow the ungrouped ones in [`ALL`](Self::ALL).
    pub fn group(self) -> Option<PageGroup> {
        match self {
            Self::AgentProviders | Self::Bots => Some(PageGroup::Coding),
            Self::Host(_) => None,
            Self::Appearance
            | Self::Editor
            | Self::Voice
            | Self::Reminders
            | Self::Terminal
            | Self::System
            | Self::Shortcuts => Some(PageGroup::Preferences),
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Host(_) => "",
            Self::Appearance => koru_i18n::t(lang, Key::SettingsAppearance),
            Self::Editor => koru_i18n::t(lang, Key::SettingsEditor),
            Self::Voice => koru_i18n::t(lang, Key::SettingsVoice),
            Self::Reminders => koru_i18n::t(lang, Key::ReminderTitle),
            Self::Terminal => koru_i18n::t(lang, Key::SettingsTerminal),
            Self::System => koru_i18n::t(lang, Key::SettingsSystem),
            Self::Bots => koru_i18n::t(lang, Key::BotsTitle),
            Self::Shortcuts => koru_i18n::t(lang, Key::SettingsShortcuts),
            Self::AgentProviders => koru_i18n::t(lang, Key::SettingsAgentProviders),
        }
    }

    /// What the page is filed under when it is remembered as opened.
    pub(crate) fn token(self) -> &'static str {
        match self {
            Self::Host(_) => "",
            Self::Appearance => "appearance",
            Self::Editor => "editor",
            Self::Voice => "voice",
            Self::Reminders => "reminders",
            Self::Terminal => "terminal",
            Self::System => "system",
            Self::Bots => "bots",
            Self::Shortcuts => "shortcuts",
            Self::AgentProviders => "agent_providers",
        }
    }

    pub(crate) fn description(self, lang: Lang) -> &'static str {
        match self {
            Self::Bots => koru_i18n::t(lang, Key::BotsEngineCapacityDescription),
            Self::Host(_) => "",
            Self::Appearance => koru_i18n::t(lang, Key::SettingsAppearanceDescription),
            Self::Editor => koru_i18n::t(lang, Key::SettingsEditorDescription),
            Self::Voice => koru_i18n::t(lang, Key::SettingsVoiceDescription),
            Self::Reminders => koru_i18n::t(lang, Key::SettingsRemindersDescription),
            Self::Terminal => koru_i18n::t(lang, Key::SettingsTerminalDescription),
            Self::System => koru_i18n::t(lang, Key::SettingsSystemDescription),
            Self::Shortcuts => koru_i18n::t(lang, Key::SettingsShortcutsDescription),
            Self::AgentProviders => koru_i18n::t(lang, Key::SettingsAgentProvidersDescription),
        }
    }

    /// What a search in the sidebar matches besides the name — the settings
    /// the page holds, in the words a person would type for them.
    pub(crate) fn keywords(self) -> &'static str {
        match self {
            Self::Bots => "bots capacity limit simultaneous concurrent sessions automatic memory",
            Self::Host(_) => "",
            Self::Appearance => {
                "theme dark light system logo tone colorful font fonts typeface density pinned tabs caret color cursor typography icon icons phosphor tabler lucide remix sample preview rendering hinting antialiasing msaa gamma cutoff offset pixels"
            }
            Self::Editor => {
                "font fonts body headings code size weight sample preview page width layout background canvas spelling spell check language dictionary link links preview previews web url chat reply replies ip privacy"
            }
            Self::Voice => {
                "voice dictation microphone mic audio usb input speech model quality shortcut consent language other apps global anywhere"
            }
            Self::Reminders => {
                "reminder notification notifications sound tone week day end of day deliver test"
            }
            Self::Terminal => "shell cursor zoom font theme blink",
            Self::Shortcuts => "keyboard shortcuts keys hotkeys bindings",
            Self::System => {
                "login startup start quit background close window app menu launcher dock desktop entry renderer graphics vulkan directx opengl advanced privacy telemetry usage data analytics diagnostics profiling performance cpu memory slow"
            }
            Self::AgentProviders => {
                "coding agents agent providers cli claude codex opencode grok kimi antigravity copilot qwen muse install path enable disable hide"
            }
        }
    }

    fn localized_keywords(self, lang: Lang) -> String {
        let keys: &[Key] = match self {
            Self::Bots => &[
                Key::BotsEngineCapacityLabel,
                Key::BotsEngineCapacityAutomatic,
            ],
            Self::Host(_) => &[],
            Self::Shortcuts => &[Key::SettingsShortcuts, Key::SettingsShortcutsDescription],
            Self::Appearance => &[
                Key::SettingsTheme,
                Key::SettingsLogoTone,
                Key::SettingsIconStyle,
                Key::SettingsScrollSpeed,
                Key::SettingsScrollSpeedHint,
                Key::SettingsDensity,
                Key::SettingsPinnedTabs,
                Key::SettingsAppFont,
                Key::SettingsAppFonts,
                Key::SettingsZoom,
                Key::SettingsTextRendering,
                Key::SettingsTextHinting,
                Key::SettingsTextAntialiasing,
                Key::SettingsTextOffset,
                Key::SettingsTextGamma,
                Key::SettingsTextCutoff,
                Key::SettingsCaret,
                Key::TerminalCursorColor,
                Key::SettingsShape,
                Key::SettingsLight,
                Key::SettingsDark,
            ],
            Self::Editor => &[
                Key::SettingsDocumentFonts,
                Key::SettingsHeadingWeight,
                Key::DocumentsHeading,
                Key::SettingsPageWidthForNewDocuments,
                Key::SettingsPageBackground,
                Key::SettingsDictionary,
                Key::Language,
                Key::SpellingSectionTitle,
                Key::SpellingCheckWhileTyping,
                Key::SpellingPersonalDictionary,
                Key::SettingsLinkPreviews,
            ],
            Self::Voice => &[
                Key::SettingsVoice,
                Key::SettingsVoiceDescription,
                Key::SettingsVoiceInput,
                Key::Language,
                Key::SettingsMicrophone,
                Key::SettingsSpeechModel,
                Key::SettingsQuality,
                Key::VoiceGlobalShortcut,
                Key::SettingsConsent,
                Key::SettingsVoiceOtherApps,
                Key::SettingsVoiceDictateOtherApps,
            ],
            Self::Reminders => &[
                Key::ReminderTitle,
                Key::SettingsSchedule,
                Key::SettingsNotifications,
                Key::SettingsNotificationTestHint,
                Key::ReminderDefaultTone,
                Key::ReminderWeekStart,
            ],
            Self::Terminal => &[
                Key::SettingsTerminal,
                Key::SettingsFont,
                Key::SettingsTheme,
                Key::SettingsMatchTheEditorCaret,
                Key::TerminalCursor,
                Key::TerminalCursorBlink,
                Key::SettingsZoom,
            ],
            Self::System => &[
                Key::SettingsStartupAndWindows,
                Key::SettingsWhenTheLastWindowCloses,
                Key::SettingsAdvanced,
                Key::SettingsStartOnLogin,
                Key::SettingsPrivacy,
                Key::SettingsShareUsageData,
            ],
            Self::AgentProviders => &[
                Key::SettingsCoding,
                Key::SettingsEnabledAgents,
                Key::SettingsRestoreDefaults,
                Key::SettingsRefreshAgentStatus,
                Key::SettingsAgentSetupGuide,
            ],
        };
        keys.iter()
            .map(|key| koru_i18n::t(lang, *key))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Whether a search for `query`, here or in the Launcher, keeps this page.
    pub fn matches(self, lang: Lang, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        if self == Self::Shortcuts && crate::shortcuts::matches(&query) {
            return true;
        }
        let haystack = format!(
            "{} {} {} {}",
            self.label(lang),
            self.description(lang),
            self.keywords(),
            self.localized_keywords(lang)
        )
        .to_lowercase();
        query.split_whitespace().all(|word| haystack.contains(word))
    }
}

/// Stable destinations another surface can link into — layout data, never
/// inferred from the words a card currently carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    Voice,
    Reader,
}

/// Where the page's title sits under the window's top edge — the shared
/// shell's, as is the column's width.
pub(crate) const TOP: f32 = PageShell::TOP;
/// The title, the sentence under it, and the air before the first card.
const TITLE_GAP: f32 = PageShell::TITLE_GAP;
const DESC_GAP: f32 = PageShell::LEAD_GAP;
/// The air below the last card, so it does not sit on the window's edge.
const BOTTOM_PAD: f32 = PageShell::BOTTOM_PAD;
/// A segmented track takes at most this share of a row; past it the setting
/// is a dropdown, so the row's name always keeps room to be read.
const SEGMENTED_SHARE: f32 = 0.6;
/// A setting with more values than this is a dropdown however short they are.
const SEGMENTED_MAX: usize = 3;
/// Between the two halves of a paired control (a caret's width and height).
const PAIR_GAP: f32 = 8.0;

/// A preview a theme tile paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TilePreview {
    System,
    Light,
    Dark,
}

/// One pressable rect, and what pressing it means.
pub(crate) struct Hit {
    pub(crate) rect: Rect,
    pub(crate) target: Target,
}

pub(crate) enum Target {
    Action(Action),
    /// Open dropdown `n` of the page's [`Laid::dropdowns`].
    Dropdown(usize),
    /// Open the custom color popover for a Base or Accent swatch row.
    CustomColor(koru_ui::ColorPopoverMode),
    /// The move handle of draggable row `n` ([`Laid::drag_rows`]): a press
    /// takes the row's focus and starts a drag.
    Grip(usize),
    /// The rest of draggable row `n`: a press takes its focus, which the
    /// move chords then act on. Pushed after the row's controls, so a
    /// switch or a link still wins.
    Row(usize),
}

/// Trailing custom-color swatch appended to a preset swatch row.
pub(crate) struct CustomSwatchSpec {
    pub(crate) mode: koru_ui::ColorPopoverMode,
    pub(crate) active: Option<Color>,
    pub(crate) selected: bool,
}

/// Placed trailing custom swatch inside [`Widget::Swatches`].
pub(crate) struct CustomSwatchLaid {
    pub(crate) rect: Rect,
    pub(crate) active: Option<Color>,
    pub(crate) selected: bool,
    pub(crate) hit: usize,
}

/// A dropdown's list, kept beside the layout so a press can open it.
pub(crate) struct DropdownLaid {
    pub(crate) field: Rect,
    pub(crate) options: Vec<(Action, DropdownOption)>,
}

/// The control at a row's right end.
pub(crate) enum Widget {
    None,
    Link {
        rect: Rect,
        label: String,
        hit: usize,
    },
    Segmented {
        control: Segmented,
        labels: Vec<String>,
        selected: Option<usize>,
        /// The first segment's index in [`Laid::hits`]; the rest follow.
        first: usize,
    },
    Dropdown {
        rect: Rect,
        value: String,
        face: Option<&'static str>,
        hit: usize,
        dropdown: usize,
    },
    Toggle {
        rect: Rect,
        on: bool,
        hit: usize,
    },
    Swatches {
        rects: Vec<Rect>,
        colors: Vec<Option<Color>>,
        selected: Option<usize>,
        first: usize,
        colorful_first: bool,
        custom: Option<CustomSwatchLaid>,
    },
    Button {
        rect: Rect,
        label: String,
        style: koru_ui::ActionStyle,
        /// A glyph after the words: *N accounts*' chevron.
        icon: Option<char>,
        hit: usize,
    },
    Stepper {
        control: Stepper,
        value: String,
        less: Option<usize>,
        more: Option<usize>,
    },
    Pair(Box<Widget>, Box<Widget>),
    /// A wrapping row of choice chips across the whole row — *Default
    /// agent*'s *Auto* and one per agent. The row has no name of its own.
    Chips(Vec<ChipLaid>),
}

/// One chip of a [`Widget::Chips`] row.
pub(crate) struct ChipLaid {
    pub(crate) rect: Rect,
    pub(crate) label: String,
    /// A brand mark, by profile key, in the chip's leading slot.
    pub(crate) mark: Option<String>,
    pub(crate) selected: bool,
    pub(crate) hit: usize,
}

/// The leading slot a chip with a brand mark reserves: the mark and the air
/// after it.
pub(crate) const CHIP_MARK_SLOT: f32 = 20.0;
/// The mark's own square inside it.
pub(crate) const CHIP_MARK_SIZE: f32 = 14.0;

pub(crate) struct RowLaid {
    pub(crate) rect: Rect,
    pub(crate) label: String,
    pub(crate) hint: Option<String>,
    /// A link ending the hint, and its index in [`Laid::hits`].
    pub(crate) link: Option<(String, usize)>,
    /// A key chip beside the name.
    pub(crate) chip: Option<String>,
    /// A brand mark before the name, by profile key — an agent's row on
    /// *Agent runtimes*. The text then starts [`MARK_SLOT`] further in.
    pub(crate) mark: Option<String>,
    /// A row that can be dragged to a new place: its index among the
    /// page's draggable rows, and its move handle, in the card's left inset.
    pub(crate) drag: Option<(usize, Rect)>,
    pub(crate) text_w: f32,
    pub(crate) widget: Widget,
    /// A warning line drawn in red directly under the row's control — e.g.
    /// *Not recommended* when Yolo is chosen.
    pub(crate) danger_note: Option<(String, Rect)>,
    /// **A row inside the panel under the row before it** — an account
    /// under its agent (agent-accounts): set in from the card's edges, on
    /// the panel's ground, with no card divider above it.
    pub(crate) inset: bool,
    /// A letter tile before the name, and its colour: an account's.
    pub(crate) tile: Option<(String, Option<Color>)>,
    /// A small tag after the name: *In use*.
    pub(crate) tag: Option<String>,
    /// Bars under the text — an account's limits — and where they go.
    pub(crate) bars: Vec<BarLaid>,
    pub(crate) bars_at: Rect,
    /// How tall the text part is: the row less its bars.
    pub(crate) text_h: f32,
    /// The name is a field being edited: [`Laid::rename_field`].
    pub(crate) editor: bool,
}

/// One bar under a row's text: a window's limit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BarLaid {
    pub(crate) label: String,
    pub(crate) left: f32,
    pub(crate) words: String,
    pub(crate) low: bool,
}

impl RowLaid {
    /// Where the row's text is laid: the row, less a leading mark's or
    /// tile's slot, and above its bars.
    pub(crate) fn text_rect(&self) -> Rect {
        let indent = self.indent();
        Rect::new(
            self.rect.x + indent,
            self.rect.y,
            self.rect.w - indent,
            self.text_h,
        )
    }

    pub(crate) fn indent(&self) -> f32 {
        if self.mark.is_some() {
            MARK_SLOT
        } else if self.tile.is_some() {
            TILE_SLOT
        } else {
            0.0
        }
    }
}

/// An inset row's distance from the card's start and end edges.
pub(crate) const INSET_START: f32 = 32.0;
pub(crate) const INSET_END: f32 = 16.0;
/// Air under the last row of an inset panel.
pub(crate) const INSET_FOOT: f32 = 10.0;
/// A letter tile's slot and its square.
pub(crate) const TILE_SLOT: f32 = 36.0;
pub(crate) const TILE_SIZE: f32 = 24.0;
/// A bar's line, the air between two, and above the first.
pub(crate) const BAR_ROW_H: f32 = 18.0;
pub(crate) const BAR_GAP: f32 = 6.0;
pub(crate) const BAR_TOP: f32 = 4.0;
/// The widest the bars run, so a wide window does not stretch them.
pub(crate) const BARS_MAX_W: f32 = 440.0;

/// The move handle's slot in a draggable row: in the card's left inset, the
/// editor's grip size, a little in from the card's edge.
pub(crate) const GRIP_INSET: f32 = 3.0;

/// The room a row's leading brand mark takes: the mark and the air after it.
pub(crate) const MARK_SLOT: f32 = 28.0;
/// The mark's own square.
pub(crate) const MARK_SIZE: f32 = 18.0;
/// Gap between a row's control and its warning caption below it.
const DANGER_NOTE_GAP: f32 = 4.0;

pub(crate) struct CardLaid {
    pub(crate) rect: Rect,
    pub(crate) title: Option<String>,
    pub(crate) aside: Option<String>,
    pub(crate) rows: Vec<RowLaid>,
}

pub(crate) struct TileLaid {
    pub(crate) rect: Rect,
    pub(crate) label: String,
    pub(crate) preview: TilePreview,
    pub(crate) selected: bool,
    pub(crate) hit: usize,
}

pub(crate) enum Block {
    Title {
        title: String,
        description: String,
        x: f32,
        y: f32,
        w: f32,
        title_h: f32,
        /// A page-wide action at the title's right end — *Restore
        /// defaults* — and its index in [`Laid::hits`].
        button: Option<(String, Rect, usize)>,
    },
    /// A sentence standing on its own between cards — the read-only reason,
    /// a notice, a blocked section.
    Note {
        text: String,
        rect: Rect,
    },
    Tiles {
        title: Option<String>,
        y: f32,
        x: f32,
        tiles: Vec<TileLaid>,
    },
    Card(CardLaid),
    /// A card's caption standing alone, with a link at its right end — the
    /// *Preview in sample document* above the document fonts.
    Caption {
        title: String,
        x: f32,
        y: f32,
        link: Option<(String, Rect, usize)>,
    },
    /// Room reserved for a page whose rows belong to the host; its rect is
    /// [`Laid::host`].
    Host,
}

/// What one layout pass produced.
#[derive(Default)]
pub(crate) struct Laid {
    pub(crate) blocks: Vec<Block>,
    pub(crate) hits: Vec<Hit>,
    pub(crate) dropdowns: Vec<DropdownLaid>,
    pub(crate) anchors: Vec<(Anchor, f32)>,
    pub(crate) host: Option<Rect>,
    pub(crate) bottom: f32,
    /// Every draggable row's rect, by its index — where a drag lands and
    /// where the drop line is drawn.
    pub(crate) drag_rows: Vec<Rect>,
    /// The account name being edited, where its field is.
    pub(crate) rename_field: Option<Rect>,
}

/// The card being filled.
struct OpenCard {
    title: Option<String>,
    aside: Option<String>,
    top: f32,
    rows: Vec<RowLaid>,
}

/// The accumulator a page's content pushes onto.
pub(crate) struct Builder<'a> {
    engine: &'a mut TextEngine,
    x: f32,
    w: f32,
    y: f32,
    laid: Laid,
    card: Option<OpenCard>,
    /// Set by [`next_row_link`](Self::next_row_link) and
    /// [`next_row_chip`](Self::next_row_chip); taken by the next row.
    pending_link: Option<(String, Action)>,
    pending_chip: Option<String>,
    /// Set by [`next_row_mark`](Self::next_row_mark); taken by the next row.
    pending_mark: Option<String>,
    /// Set by [`next_row_draggable`](Self::next_row_draggable); taken by
    /// the next row.
    pending_drag: Option<usize>,
    /// Set by [`next_row_danger_note`](Self::next_row_danger_note); taken by
    /// the next row.
    pending_danger_note: Option<String>,
    /// Set by [`next_row_inset`](Self::next_row_inset) and the next-row
    /// calls after it; taken by the next row.
    pending_inset: bool,
    pending_tile: Option<(String, Option<Color>)>,
    pending_tag: Option<String>,
    pending_bars: Vec<BarLaid>,
    pending_editor: bool,
    /// The last row was inset: a row that is not closes the panel first.
    in_inset: bool,
    query: String,
}

/// What a row asks for before it knows where it is.
enum Spec {
    None,
    Link(Action, String),
    Segmented(Vec<(Action, String, bool)>),
    Dropdown(Vec<(Action, DropdownOption)>),
    Toggle(bool, Action),
    Swatches {
        items: Vec<(Action, Option<Color>, bool)>,
        colorful_first: bool,
        custom: Option<CustomSwatchSpec>,
    },
    Button(Action, String, koru_ui::ActionStyle),
    /// A button with a glyph after its words.
    IconButton(Action, String, koru_ui::ActionStyle, char),
    Stepper {
        value: String,
        widest: String,
        less: Option<Action>,
        more: Option<Action>,
    },
    Pair(Box<Spec>, Box<Spec>),
}

impl<'a> Builder<'a> {
    pub(crate) fn new(engine: &'a mut TextEngine, x: f32, w: f32, top: f32) -> Self {
        Self {
            engine,
            x,
            w,
            y: top,
            laid: Laid::default(),
            card: None,
            pending_link: None,
            pending_chip: None,
            pending_mark: None,
            pending_drag: None,
            pending_danger_note: None,
            pending_inset: false,
            pending_tile: None,
            pending_tag: None,
            pending_bars: Vec::new(),
            pending_editor: false,
            in_inset: false,
            query: String::new(),
        }
    }

    /// Draw the next row inside the panel under the row before it.
    pub(crate) fn next_row_inset(&mut self) {
        self.pending_inset = true;
    }

    /// A letter tile before the next row's name.
    pub(crate) fn next_row_tile(&mut self, letter: &str, color: Option<Color>) {
        self.pending_tile = Some((letter.to_owned(), color));
    }

    /// A small tag after the next row's name.
    pub(crate) fn next_row_tag(&mut self, text: &str) {
        self.pending_tag = Some(text.to_owned());
    }

    /// Bars under the next row's text.
    pub(crate) fn next_row_bars(&mut self, bars: Vec<BarLaid>) {
        self.pending_bars = bars;
    }

    /// The next row's name is a field being edited.
    pub(crate) fn next_row_editor(&mut self) {
        self.pending_editor = true;
    }

    /// Show a red warning caption directly below the next row's control.
    pub(crate) fn next_row_danger_note(&mut self, text: &str) {
        self.pending_danger_note = Some(text.to_owned());
    }

    /// Make the next row draggable — index `n` among the page's draggable
    /// rows — with a move handle in its left inset.
    pub(crate) fn next_row_draggable(&mut self, n: usize) {
        self.pending_drag = Some(n);
    }

    /// Put a brand mark — the profile `key`'s — before the next row's name.
    pub(crate) fn next_row_mark(&mut self, key: &str) {
        self.pending_mark = Some(key.to_owned());
    }

    /// End the next row's hint with a link that does `action` — *apply to
    /// all* after a sentence saying what it would change.
    pub(crate) fn next_row_link(&mut self, text: &str, action: Action) {
        self.pending_link = Some((text.to_owned(), action));
    }

    /// Put a key chip beside the next row's name.
    pub(crate) fn next_row_chip(&mut self, text: &str) {
        self.pending_chip = Some(text.to_owned());
    }

    pub(crate) fn search(&mut self, query: &str) {
        self.query = query.to_owned();
    }

    pub(crate) fn finish(mut self) -> Laid {
        self.end_card();
        self.laid.bottom = self.y + BOTTOM_PAD;
        self.laid
    }

    // ----------------------------------------------------------- page level

    /// The page's title and its sentence, with an optional page-wide action
    /// at its right end — the shared secondary button, level with the
    /// title's first line. The title and its sentence wrap short of it.
    pub(crate) fn title_with_button(
        &mut self,
        title: &str,
        description: &str,
        button: Option<(&str, Action)>,
    ) {
        let title_style = crate::title_style();
        let button = button.map(|(label, action)| {
            let w = ActionButton {
                label,
                style: koru_ui::ActionStyle::Secondary,
                trailing_icon: None,
            }
            .width(self.engine);
            let line = title_style.metrics.line_height;
            let at = Rect::new(
                self.x + self.w - w,
                self.y + (line - ActionButton::H).max(0.0) * 0.5,
                w,
                ActionButton::H,
            );
            let hit = self.push_hit(at, Target::Action(action));
            (label.to_owned(), at, hit)
        });
        let text_w = match &button {
            Some((_, at, _)) => (self.w - at.w - CardRow::GAP).max(40.0),
            None => self.w,
        };
        let title_h = self
            .engine
            .simple_layout_wrapped(title, title_style, text_w)
            .height();
        let desc_h = self
            .engine
            .simple_layout_wrapped(description, theme::role::ui(), text_w)
            .height();
        self.laid.blocks.push(Block::Title {
            title: title.to_owned(),
            description: description.to_owned(),
            x: self.x,
            y: self.y,
            w: text_w,
            title_h,
            button,
        });
        self.y += title_h + TITLE_GAP + desc_h + DESC_GAP;
    }

    pub(crate) fn note(&mut self, text: &str) {
        self.end_card();
        if !search_matches(text, &self.query) {
            return;
        }
        let h = self
            .engine
            .simple_layout_wrapped(text, theme::role::meta(), self.w)
            .height();
        self.laid.blocks.push(Block::Note {
            text: text.to_owned(),
            rect: Rect::new(self.x, self.y, self.w, h),
        });
        self.y += h + Card::GAP;
    }

    pub(crate) fn anchor(&mut self, anchor: Anchor) {
        self.laid.anchors.push((anchor, self.y));
    }

    /// Reserve `height` for the host's own rows and return where they go. A
    /// zero height reports the insertion point without taking any room.
    pub(crate) fn host(&mut self, height: f32) -> Rect {
        self.end_card();
        let rect = Rect::new(self.x, self.y, self.w, height);
        self.laid.blocks.push(Block::Host);
        self.laid.host = Some(rect);
        if height > 0.0 {
            self.y += height + Card::GAP;
        }
        rect
    }

    /// A row of preview tiles — the theme choice.
    pub(crate) fn tiles(
        &mut self,
        title: Option<&str>,
        items: Vec<(Action, String, TilePreview, bool)>,
    ) {
        self.end_card();
        let words = format!(
            "{} {}",
            title.unwrap_or(""),
            items
                .iter()
                .map(|(_, l, _, _)| l.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
        if !search_matches(&words, &self.query) {
            return;
        }
        let header = Card::new(title).header_h();
        let rects = PreviewTile::row(self.x, self.y + header, self.w, items.len());
        let mut tiles = Vec::with_capacity(items.len());
        for (rect, (action, label, preview, selected)) in rects.into_iter().zip(items) {
            let hit = self.push_hit(rect, Target::Action(action));
            tiles.push(TileLaid {
                rect,
                label,
                preview,
                selected,
                hit,
            });
        }
        self.laid.blocks.push(Block::Tiles {
            title: title.map(str::to_owned),
            y: self.y,
            x: self.x,
            tiles,
        });
        self.y += header + PreviewTile::H + Card::GAP;
    }

    // ----------------------------------------------------------- card level

    pub(crate) fn card(&mut self, title: Option<&str>) {
        self.card_with_aside(title, None);
    }

    pub(crate) fn card_with_aside(&mut self, title: Option<&str>, aside: Option<&str>) {
        self.end_card();
        let header = Card { title, aside }.header_h();
        self.card = Some(OpenCard {
            title: title.map(str::to_owned),
            aside: aside.map(str::to_owned),
            top: self.y,
            rows: Vec::new(),
        });
        self.y += header;
    }

    /// A caption with a link at its right end, and no card of its own: what
    /// follows is the untitled card it heads (`b.card(None)` and its rows),
    /// which then reads exactly like a titled card with a link beside its
    /// title.
    pub(crate) fn caption_with_link(&mut self, title: &str, link: &str, action: Action) {
        self.end_card();
        let style = theme::role::meta();
        let w = self.engine.simple_layout(link, style).width();
        let at = Rect::new(self.x + self.w - w, self.y, w, style.metrics.line_height);
        let hit = self.push_hit(at, Target::Action(action));
        self.laid.blocks.push(Block::Caption {
            title: title.to_owned(),
            x: self.x,
            y: self.y,
            link: Some((link.to_owned(), at, hit)),
        });
        self.y += Card::TITLE_H + Card::TITLE_GAP;
    }

    fn end_card(&mut self) {
        // An inset panel that ends the card keeps its air at the foot.
        if std::mem::take(&mut self.in_inset) && self.card.is_some() {
            self.y += INSET_FOOT;
        }
        let Some(card) = self.card.take() else {
            return;
        };
        if card.rows.is_empty() {
            // A card with nothing in it is not drawn, and gives back its title.
            self.y = card.top;
            return;
        }
        let text = format!(
            "{} {} {}",
            card.title.as_deref().unwrap_or(""),
            card.aside.as_deref().unwrap_or(""),
            card.rows
                .iter()
                .map(|r| format!(
                    "{} {} {}",
                    r.label,
                    r.hint.as_deref().unwrap_or(""),
                    widget_words(&r.widget)
                ))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let caption = match self.laid.blocks.last() {
            Some(Block::Caption { title, .. }) => title.as_str(),
            _ => "",
        };
        if !search_matches(&format!("{caption} {text}"), &self.query) {
            let mut top = card.top;
            if let Some(Block::Caption { y, .. }) = self.laid.blocks.last() {
                top = *y;
                self.laid.blocks.pop();
            }
            for hit in &mut self.laid.hits {
                if hit.rect.y >= top {
                    hit.rect = Rect::new(0.0, 0.0, 0.0, 0.0);
                }
            }
            for row in &mut self.laid.drag_rows {
                if row.y >= top {
                    *row = Rect::new(0.0, 0.0, 0.0, 0.0);
                }
            }
            self.y = top;
            return;
        }
        let rect = Rect::new(self.x, card.top, self.w, self.y - card.top);
        self.laid.blocks.push(Block::Card(CardLaid {
            rect,
            title: card.title,
            aside: card.aside,
            rows: card.rows,
        }));
        self.y += Card::GAP;
    }

    // ------------------------------------------------------------ row level

    /// A row with nothing to press — a fact, or a sentence explaining why the
    /// rest of the card is absent.
    pub(crate) fn row_text(&mut self, label: &str, hint: Option<&str>) {
        self.row(label, hint, Spec::None);
    }

    /// A choice among values: a segmented track when there are few short ones,
    /// a dropdown otherwise.
    pub(crate) fn row_choice(
        &mut self,
        label: &str,
        hint: Option<&str>,
        items: Vec<(Action, String, bool)>,
    ) {
        let labels: Vec<&str> = items.iter().map(|(_, l, _)| l.as_str()).collect();
        let fits = items.len() <= SEGMENTED_MAX
            && Segmented::width(self.engine, &labels) <= self.w * SEGMENTED_SHARE;
        if fits {
            self.row(label, hint, Spec::Segmented(items));
        } else {
            self.row_dropdown(
                label,
                hint,
                items
                    .into_iter()
                    .map(|(action, label, on)| (action, DropdownOption::new(label, on)))
                    .collect(),
            );
        }
    }

    pub(crate) fn row_dropdown(
        &mut self,
        label: &str,
        hint: Option<&str>,
        options: Vec<(Action, DropdownOption)>,
    ) {
        self.row(label, hint, Spec::Dropdown(options));
    }

    /// Two choices side by side under one name — a caret's width and height.
    pub(crate) fn row_pair(
        &mut self,
        label: &str,
        hint: Option<&str>,
        first: Vec<(Action, DropdownOption)>,
        second: Vec<(Action, DropdownOption)>,
    ) {
        self.row(
            label,
            hint,
            Spec::Pair(
                Box::new(Spec::Dropdown(first)),
                Box::new(Spec::Dropdown(second)),
            ),
        );
    }

    /// A switch. `press` is what pressing it does — the opposite of `on`.
    pub(crate) fn row_toggle(&mut self, label: &str, hint: Option<&str>, on: bool, press: Action) {
        self.row(label, hint, Spec::Toggle(on, press));
    }

    /// A switch with a secondary button before it — an agent's *Install*
    /// beside the switch that shows it. The two controls are the existing
    /// [`Spec::Pair`], the same composition as a caret's width and height, so
    /// no control is new: the button is the one [`row_button`](Self::row_button)
    /// draws, the switch the one [`row_toggle`](Self::row_toggle) does.
    pub(crate) fn row_button_toggle(
        &mut self,
        label: &str,
        hint: Option<&str>,
        (button, action): (&str, Action),
        on: bool,
        press: Action,
    ) {
        self.row(
            label,
            hint,
            Spec::Pair(
                Box::new(Spec::Button(
                    action,
                    button.to_owned(),
                    koru_ui::ActionStyle::Secondary,
                )),
                Box::new(Spec::Toggle(on, press)),
            ),
        );
    }

    /// A switch with one or more buttons before it — e.g. *Open sign-in page*
    /// and *Cancel* beside an agent's toggle while a background sign-in runs.
    pub(crate) fn row_buttons_toggle(
        &mut self,
        label: &str,
        hint: Option<&str>,
        buttons: Vec<(String, Action, koru_ui::ActionStyle)>,
        on: bool,
        press: Action,
    ) {
        let toggle = Spec::Toggle(on, press);
        let spec = match buttons
            .into_iter()
            .map(|(words, action, style)| Spec::Button(action, words, style))
            .reduce(|first, next| Spec::Pair(Box::new(first), Box::new(next)))
        {
            Some(group) => Spec::Pair(Box::new(group), Box::new(toggle)),
            None => toggle,
        };
        self.row(label, hint, spec);
    }

    pub(crate) fn row_swatches(
        &mut self,
        label: &str,
        hint: Option<&str>,
        items: Vec<(Action, Option<Color>, bool)>,
    ) {
        self.row(
            label,
            hint,
            Spec::Swatches {
                items,
                colorful_first: false,
                custom: None,
            },
        );
    }

    pub(crate) fn row_swatches_with_custom(
        &mut self,
        label: &str,
        hint: Option<&str>,
        items: Vec<(Action, Option<Color>, bool)>,
        custom: CustomSwatchSpec,
    ) {
        self.row(
            label,
            hint,
            Spec::Swatches {
                items,
                colorful_first: false,
                custom: Some(custom),
            },
        );
    }

    pub(crate) fn row_logo_swatches(
        &mut self,
        label: &str,
        hint: Option<&str>,
        items: Vec<(Action, Option<Color>, bool)>,
    ) {
        self.row(
            label,
            hint,
            Spec::Swatches {
                items,
                colorful_first: true,
                custom: None,
            },
        );
    }

    pub(crate) fn row_button(
        &mut self,
        label: &str,
        hint: Option<&str>,
        action: Action,
        button: &str,
    ) {
        self.row(
            label,
            hint,
            Spec::Button(action, button.to_owned(), koru_ui::ActionStyle::Secondary),
        );
    }

    /// A navigation link, painted like the existing caption links.
    pub(crate) fn row_link(&mut self, label: &str, action: Action, link: &str) {
        self.row(label, None, Spec::Link(action, link.to_owned()));
    }

    /// A quiet text button — *Clear…* — for an action the row offers but does
    /// not recommend.
    pub(crate) fn row_text_button(
        &mut self,
        label: &str,
        hint: Option<&str>,
        action: Action,
        button: &str,
    ) {
        self.row(
            label,
            hint,
            Spec::Button(action, button.to_owned(), koru_ui::ActionStyle::Ghost),
        );
    }

    /// Two quiet text buttons — *Read again* and *Show* — side by side: the
    /// existing [`Spec::Pair`] of the button [`row_text_button`](Self::row_text_button)
    /// draws, so no control is new.
    pub(crate) fn row_text_buttons(
        &mut self,
        label: &str,
        hint: Option<&str>,
        (first, first_action): (&str, Action),
        (second, second_action): (&str, Action),
    ) {
        self.row(
            label,
            hint,
            Spec::Pair(
                Box::new(Spec::Button(
                    first_action,
                    first.to_owned(),
                    koru_ui::ActionStyle::Ghost,
                )),
                Box::new(Spec::Button(
                    second_action,
                    second.to_owned(),
                    koru_ui::ActionStyle::Ghost,
                )),
            ),
        );
    }

    /// A row with any number of buttons at its end, in order, each with
    /// its words, what it does and its style.
    pub(crate) fn row_buttons(
        &mut self,
        label: &str,
        hint: Option<&str>,
        buttons: Vec<(String, Action, koru_ui::ActionStyle)>,
    ) {
        let spec = buttons
            .into_iter()
            .map(|(words, action, style)| Spec::Button(action, words, style))
            .reduce(|first, next| Spec::Pair(Box::new(first), Box::new(next)))
            .unwrap_or(Spec::None);
        self.row(label, hint, spec);
    }

    /// **An agent's row with its accounts' disclosure** — *N accounts* and a
    /// chevron that turns while they show — and, as on every agent row, an
    /// optional button (*Install*, *Update*) and the switch at the end.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn row_disclosure_toggle(
        &mut self,
        label: &str,
        hint: Option<&str>,
        (words, open, disclose): (&str, bool, Action),
        button: Option<(&str, Action)>,
        on: bool,
        press: Action,
    ) {
        let chevron = if open {
            koru_draw::icons::CARET_UP
        } else {
            koru_draw::icons::CARET_DOWN
        };
        let mut spec = Spec::IconButton(
            disclose,
            words.to_owned(),
            koru_ui::ActionStyle::Ghost,
            chevron,
        );
        if let Some((button, action)) = button {
            spec = Spec::Pair(
                Box::new(Spec::Button(
                    action,
                    button.to_owned(),
                    koru_ui::ActionStyle::Secondary,
                )),
                Box::new(spec),
            );
        }
        self.row(
            label,
            hint,
            Spec::Pair(Box::new(spec), Box::new(Spec::Toggle(on, press))),
        );
    }

    /// **A row of choice chips**, wrapping across the card's width — the
    /// shared [`Chip`], each optionally led by a brand mark (by profile key).
    /// The row has no name; the card's title says what the chips choose.
    pub(crate) fn row_chips(&mut self, items: Vec<(Action, String, Option<String>, bool)>) {
        if self.card.is_none() {
            self.card(None);
        }
        let left = self.x + CardRow::PAD_X;
        let right = self.x + self.w - CardRow::PAD_X;
        let top = self.y + CardRow::PAD_Y;
        let (mut x, mut y) = (left, top);
        let mut chips = Vec::with_capacity(items.len());
        for (action, label, mark, selected) in items {
            let slot = if mark.is_some() { CHIP_MARK_SLOT } else { 0.0 };
            let w = Chip::new(&label, selected)
                .leading(slot)
                .width(self.engine)
                .max(koru_ui::chip::MIN_W);
            if x > left && x + w > right {
                x = left;
                y += Chip::H + koru_ui::chip::GAP;
            }
            let rect = Rect::new(x, y, w, Chip::H);
            let hit = self.push_hit(rect, Target::Action(action));
            chips.push(ChipLaid {
                rect,
                label,
                mark,
                selected,
                hit,
            });
            x += w + koru_ui::chip::GAP;
        }
        let bottom = chips
            .iter()
            .map(|chip| chip.rect.y + chip.rect.h)
            .fold(top, f32::max);
        let h = (bottom + CardRow::PAD_Y - self.y).max(CardRow::MIN_H);
        let rect = Rect::new(self.x, self.y, self.w, h);
        if let Some(card) = self.card.as_mut() {
            card.rows.push(RowLaid {
                rect,
                label: String::new(),
                hint: None,
                link: None,
                chip: None,
                mark: None,
                drag: None,
                text_w: 0.0,
                widget: Widget::Chips(chips),
                danger_note: None,
                inset: false,
                tile: None,
                tag: None,
                bars: Vec::new(),
                bars_at: rect,
                text_h: h,
                editor: false,
            });
        }
        self.y += h;
    }

    pub(crate) fn row_stepper(
        &mut self,
        label: &str,
        hint: Option<&str>,
        value: String,
        widest: &str,
        less: Option<Action>,
        more: Option<Action>,
    ) {
        self.row(
            label,
            hint,
            Spec::Stepper {
                value,
                widest: widest.to_owned(),
                less,
                more,
            },
        );
    }

    fn row(&mut self, label: &str, hint: Option<&str>, spec: Spec) {
        if self.card.is_none() {
            self.card(None);
        }
        let (control_w, control_h) = self.measure(&spec);
        let pending_danger = self.pending_danger_note.take().map(|text| {
            let w = self
                .engine
                .simple_layout(&text, theme::role::meta())
                .width();
            let h = theme::role::meta().metrics.line_height;
            (text, w, h)
        });
        let (slot_w, slot_h) = match &pending_danger {
            Some((_, note_w, note_h)) => (
                control_w.max(*note_w),
                control_h + DANGER_NOTE_GAP + *note_h,
            ),
            None => (control_w, control_h),
        };
        let mark = self.pending_mark.take();
        let tile = self.pending_tile.take();
        let tag = self.pending_tag.take();
        let bars = std::mem::take(&mut self.pending_bars);
        let editor = std::mem::take(&mut self.pending_editor);
        let inset = std::mem::take(&mut self.pending_inset);
        if self.in_inset && !inset {
            self.y += INSET_FOOT;
        }
        self.in_inset = inset;
        let (x, w) = if inset {
            (self.x + INSET_START, self.w - INSET_START - INSET_END)
        } else {
            (self.x, self.w)
        };
        let indent = if mark.is_some() {
            MARK_SLOT
        } else if tile.is_some() {
            TILE_SLOT
        } else {
            0.0
        };
        let text_w = CardRow::text_w(w - indent, slot_w);
        let pending_link = self.pending_link.take();
        let chip = self.pending_chip.take();
        let row = CardRow {
            label,
            hint,
            link: pending_link.as_ref().map(|(text, _)| text.as_str()),
            chip: chip.as_deref(),
        };
        let text_h = row.height(self.engine, text_w, slot_h).max(CardRow::MIN_H);
        let bars_h = if bars.is_empty() {
            0.0
        } else {
            BAR_TOP + bars.len() as f32 * BAR_ROW_H + (bars.len() - 1) as f32 * BAR_GAP
        };
        let h = text_h + bars_h;
        let rect = Rect::new(x, self.y, w, h);
        let bars_at = Rect::new(
            x + indent + CardRow::PAD_X,
            self.y + text_h - CardRow::PAD_Y + BAR_TOP,
            text_w.min(BARS_MAX_W),
            (bars_h - BAR_TOP).max(0.0),
        );
        if editor {
            let line = theme::role::ui().metrics.line_height;
            self.laid.rename_field = Some(Rect::new(
                x + indent + CardRow::PAD_X - 4.0,
                self.y + CardRow::PAD_Y - 4.0,
                text_w.min(320.0),
                line + 8.0,
            ));
        }
        // The handle's press covers the whole inset, the row's full height,
        // so it is not a 12-pixel target.
        let drag = self.pending_drag.take().map(|n| {
            let grip = Rect::new(
                rect.x + GRIP_INSET,
                rect.y + (rect.h - koru_draw::theme::GRIP_H) * 0.5,
                koru_draw::theme::GRIP_W,
                koru_draw::theme::GRIP_H,
            );
            self.push_hit(
                Rect::new(rect.x, rect.y, CardRow::PAD_X, rect.h),
                Target::Grip(n),
            );
            if self.laid.drag_rows.len() <= n {
                self.laid
                    .drag_rows
                    .resize(n + 1, Rect::new(0.0, 0.0, 0.0, 0.0));
            }
            self.laid.drag_rows[n] = rect;
            (n, grip)
        });
        let text_rect = Rect::new(rect.x + indent, rect.y, rect.w - indent, text_h);
        let at = row.link_rect(self.engine, text_rect, text_w);
        let link = match (pending_link, at) {
            (Some((text, action)), Some(at)) => {
                Some((text, self.push_hit(at, Target::Action(action))))
            }
            _ => None,
        };
        let slot = CardRow::control_slot(rect, slot_w, slot_h);
        let control_slot = Rect::new(slot.x + slot.w - control_w, slot.y, control_w, control_h);
        let widget = self.place(spec, control_slot);
        let danger_note = pending_danger.map(|(text, note_w, note_h)| {
            (
                text,
                Rect::new(
                    slot.x + slot.w - note_w,
                    slot.y + control_h + DANGER_NOTE_GAP,
                    note_w,
                    note_h,
                ),
            )
        });
        if let Some((n, _)) = drag {
            self.push_hit(rect, Target::Row(n));
        }
        if let Some(card) = self.card.as_mut() {
            card.rows.push(RowLaid {
                rect,
                label: label.to_owned(),
                hint: hint.map(str::to_owned),
                link,
                chip,
                mark,
                drag,
                text_w,
                widget,
                danger_note,
                inset,
                tile,
                tag,
                bars,
                bars_at,
                text_h,
                editor,
            });
        }
        self.y += h;
    }

    fn measure(&mut self, spec: &Spec) -> (f32, f32) {
        match spec {
            Spec::None => (0.0, 0.0),
            Spec::Link(_, label) => (
                self.engine
                    .simple_layout(label, theme::role::meta())
                    .width(),
                theme::role::meta().metrics.line_height,
            ),
            Spec::Segmented(items) => {
                let labels: Vec<&str> = items.iter().map(|(_, l, _)| l.as_str()).collect();
                (Segmented::width(self.engine, &labels), Segmented::H)
            }
            Spec::Dropdown(options) => {
                let options: Vec<DropdownOption> =
                    options.iter().map(|(_, option)| option.clone()).collect();
                (Dropdown::width_for(self.engine, &options), Dropdown::H)
            }
            Spec::Toggle(..) => (Toggle::new(false).width(), Toggle::H),
            Spec::Swatches { items, custom, .. } => {
                let count = items.len() + usize::from(custom.is_some());
                (koru_ui::Swatch::row_width(count), koru_ui::Swatch::SIZE)
            }
            Spec::Button(_, label, style) => (
                ActionButton {
                    label,
                    style: *style,
                    trailing_icon: None,
                }
                .width(self.engine),
                ActionButton::H,
            ),
            Spec::IconButton(_, label, style, icon) => (
                ActionButton {
                    label,
                    style: *style,
                    trailing_icon: Some(*icon),
                }
                .width(self.engine),
                ActionButton::H,
            ),
            Spec::Stepper { widest, .. } => (Stepper::width(self.engine, widest), Stepper::H),
            Spec::Pair(first, second) => {
                let (aw, ah) = self.measure(first);
                let (bw, bh) = self.measure(second);
                (aw + PAIR_GAP + bw, ah.max(bh))
            }
        }
    }

    fn push_hit(&mut self, rect: Rect, target: Target) -> usize {
        self.laid.hits.push(Hit { rect, target });
        self.laid.hits.len() - 1
    }

    fn place(&mut self, spec: Spec, slot: Rect) -> Widget {
        match spec {
            Spec::None => Widget::None,
            Spec::Segmented(items) => {
                let labels: Vec<String> = items.iter().map(|(_, l, _)| l.clone()).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let control = Segmented::layout(self.engine, &refs, slot.x, slot.y);
                let selected = items.iter().position(|(_, _, on)| *on);
                let first = self.laid.hits.len();
                for ((action, _, _), rect) in items.into_iter().zip(control.segments.clone()) {
                    self.push_hit(rect, Target::Action(action));
                }
                Widget::Segmented {
                    control,
                    labels,
                    selected,
                    first,
                }
            }
            Spec::Dropdown(mut options) => {
                for (action, option) in &mut options {
                    option.dangerous = matches!(
                        action,
                        Action::AgentPermission(_, koru_settings::AgentPermission::Yolo)
                    );
                }
                let (value, face) = options
                    .iter()
                    .find(|(_, option)| option.selected)
                    .map(|(_, option)| (option.label.clone(), option.font_stack))
                    .unwrap_or_default();
                let dropdown = self.laid.dropdowns.len();
                self.laid.dropdowns.push(DropdownLaid {
                    field: slot,
                    options,
                });
                let hit = self.push_hit(slot, Target::Dropdown(dropdown));
                Widget::Dropdown {
                    rect: slot,
                    value,
                    face,
                    hit,
                    dropdown,
                }
            }
            Spec::Toggle(on, action) => {
                let hit = self.push_hit(slot, Target::Action(action));
                Widget::Toggle {
                    rect: slot,
                    on,
                    hit,
                }
            }
            Spec::Swatches {
                items,
                colorful_first,
                custom,
            } => {
                let selected = items.iter().position(|(_, _, on)| *on);
                let first = self.laid.hits.len();
                let colors: Vec<_> = items.iter().map(|(_, color, _)| *color).collect();
                let total = items.len() + usize::from(custom.is_some());
                let all_rects = koru_ui::Swatch::row(slot.x, slot.y, total);
                let rects = all_rects[..items.len()].to_vec();
                for ((action, _, _), rect) in items.into_iter().zip(rects.iter()) {
                    self.push_hit(*rect, Target::Action(action));
                }
                let custom = custom.map(|spec| {
                    let rect = all_rects[rects.len()];
                    let hit = self.push_hit(rect, Target::CustomColor(spec.mode));
                    CustomSwatchLaid {
                        rect,
                        active: spec.active,
                        selected: spec.selected,
                        hit,
                    }
                });
                Widget::Swatches {
                    rects,
                    colors,
                    selected,
                    first,
                    colorful_first,
                    custom,
                }
            }
            Spec::Link(action, label) => {
                let hit = self.push_hit(slot, Target::Action(action));
                Widget::Link {
                    rect: slot,
                    label,
                    hit,
                }
            }
            Spec::Button(action, label, style) => {
                let hit = self.push_hit(slot, Target::Action(action));
                Widget::Button {
                    rect: slot,
                    label,
                    style,
                    icon: None,
                    hit,
                }
            }
            Spec::IconButton(action, label, style, icon) => {
                let hit = self.push_hit(slot, Target::Action(action));
                Widget::Button {
                    rect: slot,
                    label,
                    style,
                    icon: Some(icon),
                    hit,
                }
            }
            Spec::Stepper {
                value,
                widest,
                less,
                more,
            } => {
                let control = Stepper::layout(self.engine, &widest, slot.x, slot.y);
                let less = less.map(|a| self.push_hit(control.less, Target::Action(a)));
                let more = more.map(|a| self.push_hit(control.more, Target::Action(a)));
                Widget::Stepper {
                    control,
                    value,
                    less,
                    more,
                }
            }
            Spec::Pair(first, second) => {
                let (aw, ah) = self.measure(&first);
                let (bw, bh) = self.measure(&second);
                let a = self.place(
                    *first,
                    Rect::new(slot.x, slot.y + (slot.h - ah) * 0.5, aw, ah),
                );
                let b = self.place(
                    *second,
                    Rect::new(slot.x + aw + PAIR_GAP, slot.y + (slot.h - bh) * 0.5, bw, bh),
                );
                Widget::Pair(Box::new(a), Box::new(b))
            }
        }
    }
}

#[cfg(test)]
mod tests;

fn search_matches(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

fn widget_words(widget: &Widget) -> String {
    match widget {
        Widget::Segmented { labels, .. } => labels.join(" "),
        Widget::Dropdown { value, .. } => value.clone(),
        Widget::Button { label, .. } | Widget::Link { label, .. } => label.clone(),
        Widget::Stepper { value, .. } => value.clone(),
        Widget::Pair(a, b) => format!("{} {}", widget_words(a), widget_words(b)),
        Widget::Chips(chips) => chips
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}
