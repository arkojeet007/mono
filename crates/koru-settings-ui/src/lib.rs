// SPDX-License-Identifier: MPL-2.0

//! **One Settings surface: a sidebar of pages, each a stack of cards.**
//!
//! Charter: *the Settings surface: page composition, rows, and asynchronous
//! use of the typed settings client; it reads and writes no files and names no
//! document, workspace, or session.*
//!
//! Before this crate the preference rows were methods on `apps/koru`'s
//! `WelcomeView`. The precedent is `koru-search-ui` and `koru-ai-ui`: one
//! reusable surface, a thin host.
//!
//! ## Pages
//!
//! The sidebar lists [`PageId`]s — Appearance, Editor, Reminders, Terminal,
//! System, and under a **Coding** heading ([`PageGroup`]) Agent runtimes —
//! with a search box that narrows them by what they hold. One page is
//! laid out at a time, so a page that is not showing has no rects and cannot be
//! pressed. **Reminders is the host's page**: its rows belong to `apps/koru`
//! and are drawn into the slot [`host_section_rect`](SettingsSurface::host_section_rect)
//! reports; this crate knows only its title.
//!
//! Every control is a shared `koru-ui` component (see [`page`]), so the
//! inspector shows `KoruCard`, `KoruCardRow`, `KoruSegmented`, `KoruDropdown`
//! and the rest here exactly as it does anywhere else.
//!
//! ## Where a value comes from, and where a press goes
//!
//! Three routes, and which one a row takes is a fact about the row rather than
//! a style:
//!
//! - **A live process global** — theme, caret, density, the four font roles,
//!   the default view mode. The row reads `koru_draw::theme` and writes it
//!   back on press, and the shell's per-field patch carries it to the
//!   authority.
//! - **The authority, through this surface's own link** — `start_on_login` and
//!   the whole Terminal page. These have no process global and no window
//!   mirror, so the surface reads them through [`SettingsLinks`] and patches
//!   them per field on press.
//! - **The host** — everything whose effect belongs to somebody else:
//!   `renderer.conf`, the voice model cache, the consent record, every open
//!   document tab. The press raises a [`Request`] and the host performs it.
//!
//! ## Immediate saves, and the two states they owe
//!
//! There is no Apply button. A press takes effect at once and the patch goes
//! out at once (SP-6b's press-time pattern), which leaves two states a surface
//! that pretended otherwise would not have:
//!
//! - **A write that did not land reconciles visibly.** The link re-reads the
//!   section after a refusal, so what comes back is what is stored; the control
//!   moves back to it and a quiet [`Notice`] says so (S23).
//! - **A Gateway that is not answering makes the rows read-only.** They stay
//!   visible, dimmed, carrying their last authoritative values, and the page
//!   says why (S9's idiom).

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::preview::{self, Preview, PreviewSlot};
use koru_draw::{icons, inspect, scene, theme};
use koru_i18n::{Key, Lang};
use koru_settings::{
    CaretColorChoice, CaretHeightChoice, CaretWidthChoice, CloseBehaviorChoice, DensityChoice,
    DictationGesture, DictationInput, DictationLanguage, DictationTier, FontSetting, GlobalPatch,
    GlobalSettings, LanguageChoice, TerminalCursorHeight, TerminalCursorWidth, TerminalPatch,
    TerminalSettings, ThemeChoice, ViewModeChoice,
};
use koru_ui::{
    ActionButton, Card, CardRow, ColorPopover, ColorPopoverMode, ColorPopoverOutcome, Dropdown,
    DropdownOption, InputStyle, Menu, NavItem, NavList, PageShell, PopoverAlign, PreviewTile, Step,
    Swatch, TextInput, Toggle,
};
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Color;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::CursorIcon;

pub mod action;
pub mod links;
mod page;
pub mod state;

mod agents;
mod global;
mod reader;
mod terminal;

#[cfg(test)]
mod dependency;
#[cfg(test)]
mod tests;

pub use action::{FontRole, Request};
pub use links::SettingsLinks;
pub use page::{PageGroup, PageId};
mod find;
mod host_pages;
mod shortcuts;
pub use find::{AccountPage, FoundPage, find_pages};
pub use host_pages::HostPage;
pub use reader::{
    READER_ITEMS_SHOWN, ReaderBlocked, ReaderDownloadEnd, ReaderDownloadStage, ReaderItemRow,
    ReaderPartlyRow, ReaderRow, ReaderStatus,
};
pub use state::{
    AgentAccountLimit, AgentAccountRow, AgentAccounts, AgentAttention, AgentDefaults,
    AgentProviderRow, AgentProviderStatus, AgentSignIn, AgentUpdate, AiSlot, Availability,
    DictionaryRow, NeededVersion, Notice, OtherApps, RendererRow, VoiceFacts,
};

use action::Action;
use page::{Block, Builder, Laid, Target, TilePreview, Widget};

/// Text lines one notch of the wheel moves — three, which is what the document
/// editor does and what Windows itself means by a wheel click.
const WHEEL_LINES: f32 = 3.0;

/// The alpha a read-only row draws at. `koru_ui::icon_button`'s disabled
/// tone, so a dimmed control here reads as the same kind of dimmed everywhere.
const DIMMED: f32 = 0.45;

/// **Where the nav and the page go is the shared [`PageShell`]** — Manage
/// lays itself out by the same geometry. Settings' nav column: its width, its
/// left air, and where its search box starts — level with the page's title.
const SHELL: PageShell = PageShell {
    nav_w: PageShell::SETTINGS.nav_w * 1.3,
    ..PageShell::SETTINGS
};
/// Named for the suite, which places presses by them.
#[cfg(test)]
const NAV_W: f32 = SHELL.nav_w;
const NAV_TOP: f32 = PageShell::TOP;
/// The search box, and the air between it and the list (or chips) under it.
const SEARCH_H: f32 = 30.0;
const SEARCH_GAP: f32 = 14.0;
/// The page column's side air.
const PAGE_MARGIN: f32 = PageShell::PAGE_MARGIN;
/// **Below this width the nav has no column of its own**: the search box and
/// the sections as chips sit above the page instead, so a narrow window or a
/// split pane keeps the page's full width.
#[cfg(test)]
const COMPACT_BELOW: f32 = PageShell::COMPACT_BELOW;
const COMPACT_TOP: f32 = PageShell::COMPACT_TOP;
const COMPACT_SEARCH_MAX: f32 = 260.0;
const COMPACT_CHIPS_GAP: f32 = 12.0;

/// A page title: the one large line on the surface — the same title role
/// every first-run and Welcome screen uses, so Koru has one size of title.
pub(crate) fn title_style() -> theme::TextStyle {
    theme::role::title()
}

/// **Which sections this host shows.**
///
/// Koru shows every page. The other constructor remains for the standalone
/// Terminal window until it is removed; it is not designed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sections {
    pub global: bool,
    pub ai: bool,
    pub terminal: bool,
    /// The host fills a Reminders page.
    pub reminders: bool,
    /// The host lists the coding agents, so *Coding → Agent runtimes* is a
    /// page (Koru's window only: it is the one that hides them).
    pub agents: bool,
}

impl Sections {
    /// Koru's window: everything.
    pub fn koru() -> Self {
        Self {
            global: true,
            ai: true,
            terminal: true,
            reminders: true,
            agents: true,
        }
    }

    /// Koru Terminal's window: what applies to the app, and its own appearance.
    pub fn terminal() -> Self {
        Self {
            global: true,
            ai: false,
            terminal: true,
            reminders: false,
            agents: false,
        }
    }

    /// The pages these sections make, in sidebar order.
    pub fn pages(self) -> Vec<PageId> {
        PageId::ALL
            .into_iter()
            .filter(|page| match page {
                PageId::Host(_) => false,
                PageId::Appearance | PageId::Editor => self.global,
                PageId::Voice => self.global && self.ai,
                PageId::Reminders => self.reminders,
                PageId::Terminal => self.terminal,
                PageId::System => self.global || self.ai,
                PageId::Shortcuts => true,
                PageId::AgentProviders => self.agents,
                PageId::Bots => self.agents && self.global,
            })
            .collect()
    }
}

/// A dropdown whose list is showing.
struct OpenDropdown {
    /// Which of the page's dropdowns, so a relayout can tell it still exists.
    index: usize,
    menu: Menu<DropdownOption>,
    actions: Vec<Action>,
    /// Snapshot of option labels & checked flags so a live update (such as a
    /// hot-plugged USB microphone answering while the picker is open) rebuilds
    /// the menu in place without closing it.
    options_sig: Vec<(String, bool)>,
    /// What the lit row is showing on the whole app, owned by this menu: it
    /// ends when the menu closes, by a choice or not, and a stale menu cannot
    /// end a newer one's (`theme::preview`).
    preview: Option<Preview>,
}

/// An open custom color picker popover and its live theme preview guard.
struct OpenColorPopover {
    popover: ColorPopover,
    preview: Option<Preview>,
}

impl OpenColorPopover {
    fn preview_slot(&self) -> PreviewSlot {
        match self.popover.mode() {
            ColorPopoverMode::Base { dark } => PreviewSlot::BaseColor(dark),
            ColorPopoverMode::Accent { dark } => PreviewSlot::AccentColor(dark),
            ColorPopoverMode::Tile { .. } => {
                unreachable!("tiles preview inside the appearance panel")
            }
        }
    }

    fn set_preview(&mut self, rgb: u32) {
        let slot = self.preview_slot();
        let encoded = theme::encode_optional_rgb(Some(rgb));
        match self.preview.as_mut() {
            Some(preview) if preview.slot() == slot => preview.set(encoded),
            _ => self.preview = Some(Preview::new(slot, encoded)),
        }
    }
}

impl OpenDropdown {
    /// Preview the lit row, if it is a choice that previews: a font, a
    /// document size or an icon style. A row that does not preview leaves
    /// the last preview in place.
    fn preview_highlight(&mut self) {
        let Some(want) = self
            .menu
            .hover
            .and_then(|i| self.actions.get(i))
            .and_then(previewed_by)
        else {
            return;
        };
        match self.preview.as_mut() {
            Some(preview) if preview.slot() == want.0 => preview.set(want.1),
            _ => self.preview = Some(Preview::new(want.0, want.1)),
        }
    }
}

/// The slot and value a list row previews, when it previews anything.
fn previewed_by(action: &Action) -> Option<(PreviewSlot, u32)> {
    match action {
        Action::Font(role, family) => Some((
            PreviewSlot::Font(role.slot()),
            u32::from(theme::font_preview_value(*family)),
        )),
        // *Same as documents* on the chat's list, and *Same as app* on a
        // document font's, show the face they would follow.
        Action::FontSetting(
            role,
            setting @ (koru_settings::FontSetting::FollowDefault
            | koru_settings::FontSetting::FollowApp),
        ) => Some((
            PreviewSlot::Font(role.slot()),
            u32::from(theme::font_preview_value(theme::resolve_font(
                role.slot(),
                setting,
            ))),
        )),
        Action::DocTextSize(px) => Some((PreviewSlot::DocTextSize, u32::from(*px))),
        Action::HeadingWeight(weight) => Some((PreviewSlot::HeadingWeight, u32::from(*weight))),
        Action::TextAntialiasing(aa) => Some((
            PreviewSlot::TextAntialiasing(koru_draw::theme::is_dark()),
            koru_settings::TextAntialiasing::ALL
                .iter()
                .position(|choice| choice == aa)? as u32,
        )),
        Action::TextOffset(value) => Some((
            PreviewSlot::TextOffset(koru_draw::theme::is_dark()),
            value.to_bits(),
        )),
        Action::TextGamma(value) => Some((
            PreviewSlot::TextGamma(koru_draw::theme::is_dark()),
            value.to_bits(),
        )),
        Action::TextCutoff(value) => Some((
            PreviewSlot::TextCutoff(koru_draw::theme::is_dark()),
            value.to_bits(),
        )),
        Action::IconPack(choice) => Some((
            PreviewSlot::IconPack,
            icons::IconPack::parse(choice.token()) as u32,
        )),
        _ => None,
    }
}

/// The air above a sidebar group's heading.
const NAV_GROUP_GAP: f32 = 14.0;

/// One run of the sidebar: a group's heading (none for the ungrouped pages)
/// and the list under it, by index into the listed pages.
struct NavRun {
    group: Option<String>,
    heading: Option<Rect>,
    area: Rect,
    pages: Vec<usize>,
}

/// Where the pointer is, in the surface's own vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointed {
    Search,
    Nav(usize),
    /// A hit of the page, by index into [`Laid::hits`].
    Hit(usize),
}

/// The Settings surface.
pub struct SettingsSurface {
    sections: Sections,
    lang: Lang,
    engine: TextEngine,
    viewport: (f32, f32),
    pointer: (f32, f32),
    /// The page's vertical scroll. The sidebar does not scroll.
    scroll: f32,

    page: PageId,
    host_pages: Vec<HostPage>,
    nav_scroll: f32,
    search: TextInput,
    search_focused: bool,
    open: Option<OpenDropdown>,
    color_popover: Option<OpenColorPopover>,

    /// Geometry reserved on the Reminders page for rows that belong to the
    /// host. The shared surface knows only its height.
    host_section_height: f32,

    /// The authority's link, and the two mirrors it fills.
    links: SettingsLinks,
    global: GlobalSettings,
    terminal: TerminalSettings,

    /// **The four values a host keeps a copy of**, fed through
    /// [`adopt_preferences`](Self::adopt_preferences). `pinned_show_title` and
    /// `close_behavior` are drawn from these. `view_mode` and `canvas_background`
    /// are also process globals — the rows read those live, the same values a
    /// new document opens with, so a stale copy cannot show the wrong choice.
    view_mode: theme::ViewMode,
    canvas_background: Option<[u8; 4]>,
    pinned_show_title: bool,
    close_behavior: CloseBehaviorChoice,

    /// The dictation preferences, seeded and re-seeded by the host. They live
    /// in process globals this crate may not reach (`koru-workspace-host`'s
    /// `voice_prefs`), so the host mirrors them here and performs the writes.
    voice_language: DictationLanguage,
    voice_input: DictationInput,
    voice_tier: DictationTier,
    voice_gesture: DictationGesture,

    /// The spelling preferences, the same host-mirrored route as voice.
    spelling_enabled: bool,
    spelling_language: LanguageChoice,
    /// The choices the host offers — Automatic first, then each dictionary
    /// language by endonym. Labels come from the host so this crate never
    /// names the closed language set.
    spelling_languages: Vec<(LanguageChoice, String)>,
    /// The D6 sentence when "automatic" resolves to no dictionary.
    spelling_note: Option<String>,
    /// *Link previews* in chat replies, host-mirrored like spelling: the
    /// host holds the value with its preferences and feeds its chats.
    link_previews: bool,
    /// The row offering a missing dictionary's download, when one is missing.
    dictionary: Option<DictionaryRow>,
    /// The *Recognize text and images in PDFs* card (OCR Plan 2.5), host-fed.
    reader: Option<ReaderRow>,
    /// The personal dictionary's size, as the host last read it.
    personal_words: Option<usize>,
    /// *Apply to all* was pressed while this tab was open.
    layout_applied: bool,
    /// The host can open a sample document beside this tab, so *Document
    /// fonts* offers the link that asks it to. Off until a host says so: a
    /// window with nowhere to put one draws no link that would do nothing.
    sample_document: bool,
    /// *Share anonymous usage data*, as the host last read this device's
    /// record. `None` draws no row: there is no record to show a switch for
    /// (the events worker is not there, or has not answered yet).
    telemetry: Option<bool>,
    /// *Record performance*, as the host last read it. `None` draws no row:
    /// the host has no logs folder to keep the profiling log in.
    profiling: Option<bool>,
    /// *Show Koru in the app menu*, as the host last read it. `None` draws no
    /// row: the platform has no app menu Koru adds itself to.
    app_menu: Option<bool>,

    voice: VoiceFacts,
    /// Dictation into other apps, as the host last read it from the Agent.
    other_apps: Option<OtherApps>,
    /// A chord was chosen here and the Agent has not yet said whether the
    /// system gave it. Until it does, the row does not call the chord taken.
    shortcut_awaited: bool,
    renderer: RendererRow,
    /// The coding agents on *Agent runtimes*, as the host last read them.
    agent_providers: Vec<AgentProviderRow>,
    /// Each agent's accounts on *Agent runtimes*, as the host last read them.
    agent_accounts: Vec<AgentAccounts>,
    /// The agent whose accounts show under its row (*N accounts*).
    accounts_open: Option<String>,
    /// The account whose name is being edited, and its field.
    renaming: Option<(String, TextInput)>,
    /// Where a new chat starts, as the host last read it.
    agent_defaults: AgentDefaults,
    /// The host's Koru AI slot. Held but **not drawn** while the card is off
    /// Settings; kept so the hosts that fill it need not change.
    #[cfg_attr(not(test), allow(dead_code))]
    ai: AiSlot,

    availability: Availability,
    notice: Option<Notice>,

    laid: Laid,
    /// The agent row the keyboard is on (*Agent runtimes*), by key: a press
    /// on the row or its handle puts it there, and the move chords move it.
    agent_focus: Option<String>,
    /// An agent row being dragged by its handle: where it came from and
    /// where it would land, by index into the rows.
    agent_drag: Option<(usize, usize)>,
    /// The compact nav's chips, in viewport space, and the band they sit in.
    nav_chips: Vec<Rect>,
    nav_band_h: f32,
    requests: Vec<Request>,
}

impl SettingsSurface {
    /// A surface with no link, for a host that supplies every section itself
    /// and for every test. It never dials a Gateway.
    pub fn new(sections: Sections) -> Self {
        Self::with_links(sections, SettingsLinks::disabled())
    }

    /// A surface that reads and patches through its own links.
    pub fn with_links(sections: Sections, links: SettingsLinks) -> Self {
        let mut engine = TextEngine::new();
        let search = TextInput::new(&mut engine, theme::role::row());
        Self {
            sections,
            lang: Lang::default(),
            engine,
            viewport: (900.0, 560.0),
            pointer: (0.0, 0.0),
            scroll: 0.0,
            page: sections
                .pages()
                .first()
                .copied()
                .unwrap_or(PageId::Appearance),
            search,
            search_focused: false,
            open: None,
            color_popover: None,
            host_section_height: 0.0,
            host_pages: Vec::new(),
            nav_scroll: 0.0,
            global: links.global_authoritative(),
            terminal: links.terminal_authoritative(),
            links,
            view_mode: theme::default_view_mode(),
            canvas_background: theme::default_canvas_bg(),
            pinned_show_title: false,
            close_behavior: CloseBehaviorChoice::default(),
            voice_language: DictationLanguage::default(),
            voice_input: DictationInput::default(),
            voice_tier: DictationTier::default(),
            voice_gesture: DictationGesture::default(),
            spelling_enabled: true,
            spelling_language: LanguageChoice::default(),
            link_previews: true,
            spelling_languages: Vec::new(),
            spelling_note: None,
            dictionary: None,
            reader: None,
            personal_words: None,
            layout_applied: false,
            sample_document: false,
            telemetry: None,
            profiling: None,
            app_menu: None,
            voice: VoiceFacts::default(),
            other_apps: None,
            shortcut_awaited: false,
            renderer: RendererRow::none(),
            agent_providers: Vec::new(),
            agent_accounts: Vec::new(),
            accounts_open: None,
            renaming: None,
            agent_defaults: AgentDefaults::default(),
            ai: AiSlot::default(),
            availability: Availability::Live,
            notice: None,
            laid: Laid::default(),
            agent_focus: None,
            agent_drag: None,
            nav_chips: Vec::new(),
            nav_band_h: 0.0,
            requests: Vec::new(),
        }
    }

    /// **The Terminal's Settings tab, ready to be hosted.** Kept until the
    /// standalone Terminal is removed.
    pub fn for_terminal(segment: &str, root: Option<std::path::PathBuf>) -> Self {
        Self::with_links(
            Sections::terminal(),
            SettingsLinks::open(segment, root, true, true),
        )
    }

    // ------------------------------------------------------- the host feeds it

    pub fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
    }

    pub fn sections(&self) -> Sections {
        self.sections
    }

    /// The four values the host owns a copy of.
    pub fn adopt_preferences(
        &mut self,
        view_mode: theme::ViewMode,
        canvas_background: Option<[u8; 4]>,
        pinned_show_title: bool,
        close_behavior: CloseBehaviorChoice,
    ) {
        self.view_mode = view_mode;
        self.canvas_background = canvas_background;
        self.pinned_show_title = pinned_show_title;
        self.close_behavior = close_behavior;
    }

    /// What the host is showing for *When the last window closes*.
    pub fn close_behavior(&self) -> CloseBehaviorChoice {
        self.close_behavior
    }

    pub fn pinned_show_title(&self) -> bool {
        self.pinned_show_title
    }

    pub fn view_mode(&self) -> theme::ViewMode {
        self.view_mode
    }

    pub fn canvas_background(&self) -> Option<[u8; 4]> {
        self.canvas_background
    }

    /// The host cycled the canvas color and hands back what it landed on.
    pub fn set_canvas_background(&mut self, background: Option<[u8; 4]>) {
        self.canvas_background = background;
    }

    /// The dictation preferences as the host's own globals hold them.
    pub fn set_voice_preferences(
        &mut self,
        language: DictationLanguage,
        input: DictationInput,
        tier: DictationTier,
        gesture: DictationGesture,
    ) {
        self.voice_language = language;
        self.voice_input = input;
        self.voice_tier = tier;
        self.voice_gesture = gesture;
    }

    /// A fresh reading of what this machine offers dictation.
    pub fn set_voice_facts(&mut self, facts: VoiceFacts) {
        self.voice = facts;
    }

    /// What the Agent holds for dictation into other apps, each time it says.
    ///
    /// **Every reading ends the wait**, changed or not: the Agent says again
    /// when a registration ends, and one that was refused leaves the chord as
    /// it was.
    pub fn set_other_apps(&mut self, facts: Option<OtherApps>) -> bool {
        let changed = self.other_apps != facts || self.shortcut_awaited;
        self.other_apps = facts;
        self.shortcut_awaited = false;
        if changed {
            self.invalidate();
        }
        changed
    }

    /// The spelling preferences and their choices, as the host's globals hold
    /// them. One call carries all four so the page can never show a
    /// half-updated state.
    pub fn set_spelling(
        &mut self,
        enabled: bool,
        language: LanguageChoice,
        languages: Vec<(LanguageChoice, String)>,
        note: Option<String>,
    ) {
        self.spelling_enabled = enabled;
        self.spelling_language = language;
        self.spelling_languages = languages;
        self.spelling_note = note;
    }

    /// *Link previews* as the host holds it. Answers whether it moved.
    pub fn set_link_previews(&mut self, on: bool) -> bool {
        let moved = self.link_previews != on;
        self.link_previews = on;
        moved
    }

    /// What the *Link previews* switch shows.
    pub fn link_previews(&self) -> bool {
        self.link_previews
    }

    /// The missing-dictionary row, or `None` when the files are here.
    pub fn set_dictionary(&mut self, row: Option<DictionaryRow>) {
        self.dictionary = row;
    }

    /// The *Recognize text and images in PDFs* card, as the host last read it, or
    /// `None` for a host that says nothing about the reader. Answers whether
    /// it changed, so a host repaints only then.
    pub fn set_reader(&mut self, row: Option<ReaderRow>) -> bool {
        if self.reader == row {
            return false;
        }
        self.reader = row;
        true
    }

    /// How many words the personal dictionary holds; `None` until the host
    /// has read it, when the row says nothing about its size.
    pub fn set_personal_dictionary_words(&mut self, words: Option<usize>) {
        self.personal_words = words;
    }

    pub fn set_renderer(&mut self, row: RendererRow) {
        self.renderer = row;
    }

    pub fn set_ai_slot(&mut self, slot: AiSlot) {
        self.ai = slot;
    }

    /// The host's device-local Bot limit, or automatic. No machine read runs here.
    pub fn set_bots_capacity(&mut self, value: Option<u32>) -> bool {
        let value = value.filter(|value| *value > 0);
        let moved = self.global.bots_session_capacity != value;
        self.global.bots_session_capacity = value;
        moved
    }

    /// The coding agents *Agent runtimes* lists, in the host's order, each
    /// with its status and switch. Answers whether anything moved.
    pub fn set_agent_providers(&mut self, rows: Vec<AgentProviderRow>) -> bool {
        let moved = self.agent_providers != rows;
        self.agent_providers = rows;
        moved
    }

    /// Each agent's accounts, as the host reads them. Answers whether
    /// anything moved.
    pub fn set_agent_accounts(&mut self, accounts: Vec<AgentAccounts>) -> bool {
        let moved = self.agent_accounts != accounts;
        self.agent_accounts = accounts;
        moved
    }

    /// Which agent's expanded accounts drawer is currently open on the Agent
    /// providers page, if any.
    pub fn open_agent_accounts_kind(&self) -> Option<&str> {
        (self.page == PageId::AgentProviders)
            .then_some(self.accounts_open.as_deref())
            .flatten()
    }

    /// The rows as this surface holds them — the host's, with any press
    /// already applied.
    pub fn agent_providers(&self) -> &[AgentProviderRow] {
        &self.agent_providers
    }

    /// Where a new chat starts, as the host's settings hold it. Answers
    /// whether anything moved.
    pub fn set_agent_defaults(&mut self, defaults: AgentDefaults) -> bool {
        let moved = self.agent_defaults != defaults;
        self.agent_defaults = defaults;
        moved
    }

    /// The defaults as this surface holds them, with any press applied.
    pub fn agent_defaults(&self) -> &AgentDefaults {
        &self.agent_defaults
    }

    /// Say whether this host can open the sample document
    /// ([`Request::OpenSampleDocument`]); only then does *Document fonts*
    /// carry the link.
    pub fn offer_sample_document(&mut self, offered: bool) {
        self.sample_document = offered;
    }

    /// This device's telemetry answer, as the host last read it: `Some(on)`
    /// draws the switch in that position, `None` draws no row. Answers
    /// whether anything moved, so a host asks for a frame only when it did.
    pub fn set_telemetry_consent(&mut self, granted: Option<bool>) -> bool {
        let changed = self.telemetry != granted;
        self.telemetry = granted;
        changed
    }

    /// Whether the profiling log is being written, as the host last read
    /// it: `Some(on)` draws the switch in that position, `None` draws no
    /// row. Answers whether anything moved.
    pub fn set_profiling(&mut self, on: Option<bool>) -> bool {
        let changed = self.profiling != on;
        self.profiling = on;
        changed
    }

    /// Whether Koru's app-menu entry is there, as the host last read it:
    /// `None` draws no row. Answers whether anything moved.
    pub fn set_app_menu_entry(&mut self, added: Option<bool>) -> bool {
        let changed = self.app_menu != added;
        self.app_menu = added;
        changed
    }

    /// The switches this surface draws from the Global section and a host
    /// with its own Global link saves ([`Request::SaveGlobal`]): *Start on
    /// login*, dictation into other apps and its chord, as the host's link
    /// holds them. Only those three: the rest of the section reaches such a
    /// host's page by other setters, and taking the whole of it here would put
    /// a value the page has just moved back for a moment. Answers whether
    /// anything moved.
    pub fn adopt_host_switches(&mut self, section: &GlobalSettings) -> bool {
        let moved = self.global.start_on_login != section.start_on_login
            || self.global.global_dictation_enabled != section.global_dictation_enabled
            || self.global.global_dictation_shortcut != section.global_dictation_shortcut;
        self.global.start_on_login = section.start_on_login;
        self.global.global_dictation_enabled = section.global_dictation_enabled;
        self.global.global_dictation_shortcut = section.global_dictation_shortcut.clone();
        moved
    }

    /// Take an authoritative Global section the **host's** link produced, for a
    /// host that already holds one. Answers whether anything this surface shows
    /// moved.
    pub fn adopt_global(&mut self, section: &GlobalSettings) -> bool {
        let moved = self.global != *section;
        self.reconcile_global(section);
        self.global = section.clone();
        moved
    }

    /// The same for the Terminal section.
    pub fn adopt_terminal(&mut self, section: &TerminalSettings) -> bool {
        let moved = self.terminal != *section;
        self.reconcile_terminal(section);
        self.terminal = section.clone();
        moved
    }

    /// Say so directly, for a host that knows better than the inference in
    /// [`poll`](Self::poll) — one that is already watching the Gateway.
    pub fn set_availability(&mut self, availability: Availability) {
        self.availability = availability;
    }

    pub fn availability(&self) -> Availability {
        self.availability
    }

    /// The links this surface holds, so a host can assert what it handed over
    /// — chiefly that a test build handed over nothing that dials.
    pub fn links(&self) -> &SettingsLinks {
        &self.links
    }

    /// The Terminal section as this surface holds it — its authority's value,
    /// with any press already applied.
    pub fn terminal(&self) -> &TerminalSettings {
        &self.terminal
    }

    /// The quiet sentence a failed write left behind, if there is one.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// What only the host can do. Drained, so a request is performed once.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    // ----------------------------------------------------------- the links

    /// **Take whatever the links have, and decide whether anyone is home.**
    ///
    /// Never blocks: every read, every patch and the bounded startup wait
    /// happen on the link's own worker, and this is a `try_recv` and a clock
    /// comparison. Answers whether anything moved.
    ///
    /// **Liveness is inferred, not observed.** `SectionLink` publishes a
    /// section on every outcome a reachable authority can produce and nothing
    /// at all when the Gateway is unreachable, so "nothing has published inside
    /// the deadline" is the signal — noticed at the first edit after a loss,
    /// which is exactly the moment SP-6b describes.
    pub fn poll(&mut self) -> bool {
        let mut moved = false;
        if let Some(section) = self.links.poll_global() {
            self.availability = Availability::Live;
            moved |= self.adopt_global(&section);
        }
        if let Some(section) = self.links.poll_terminal() {
            self.availability = Availability::Live;
            moved |= self.adopt_terminal(&section);
        }
        if self.links.is_overdue() {
            if !self.availability.is_down() {
                self.availability = Availability::Down;
                moved = true;
            }
            self.links.acknowledge_overdue();
        }
        moved
    }

    /// When this surface next wants a pass even if nothing happens.
    pub fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        self.links.deadline()
    }

    /// Hand down the call that makes the host's loop take another pass.
    pub fn on_update(&self, wake: impl Fn() + Send + Clone + 'static) {
        self.links.on_update(wake);
    }

    // --------------------------------------------------------------- pages

    /// The page showing.
    pub fn page(&self) -> PageId {
        self.page
    }

    /// Whether a dropdown's list is open — it is drawn above everything, so a
    /// host's own rows must not take the pointer while it is.
    pub fn menu_open(&self) -> bool {
        self.open.is_some()
    }

    /// Dismiss transient choices when the host loses focus or hides this page.
    pub fn dismiss_menu(&mut self) {
        self.open = None;
    }

    /// Show `page`, from its top. Answers whether anything changed; a page this
    /// host does not have is refused.
    pub fn show_page(&mut self, page: PageId) -> bool {
        if !self.pages().contains(&page) {
            return false;
        }
        let moved = self.page != page || self.scroll != 0.0;
        self.page = page;
        self.scroll = 0.0;
        self.open = None;
        self.color_popover = None;
        self.agent_focus = None;
        self.agent_drag = None;
        self.sync_preview();
        if page == PageId::Voice {
            self.requests.push(Request::AskVoiceDevices);
        }
        moved
    }

    /// The pages the sidebar lists now — the host's pages, narrowed by the
    /// search box.
    fn listed(&self) -> Vec<PageId> {
        let query = self.search.value();
        self.pages()
            .into_iter()
            .filter(|page| match page {
                PageId::Host(id) => self
                    .host_pages
                    .iter()
                    .find(|p| p.id == *id)
                    .is_some_and(|p| {
                        let account = AccountPage::ALL.into_iter().find(|a| a.id() == p.id);
                        if account.is_some_and(|page| page.matches(self.lang, &query)) {
                            return true;
                        }
                        format!("{} {}", p.group, p.label)
                            .to_lowercase()
                            .contains(&query.to_lowercase())
                    }),
                _ => page.matches(self.lang, &query),
            })
            .collect()
    }

    // ------------------------------------------------------------ geometry

    pub fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
    }

    pub fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    pub fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if !self.compact() && self.sidebar_rect().contains(self.pointer.0, self.pointer.1) {
            let amount = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 40.0,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            let bottom = self
                .nav_runs(&self.listed())
                .last()
                .map_or(0.0, |r| r.area.y + r.area.h + self.nav_scroll);
            self.nav_scroll =
                (self.nav_scroll + amount).clamp(0.0, (bottom - self.viewport.1 + 16.0).max(0.0));
            return;
        }
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => {
                y * theme::text_metrics::DOC_BODY.line_height * WHEEL_LINES
            }
            // A trackpad already reports the distance the finger asked for.
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        self.open = None;
        self.sync_preview();
        if self.color_popover.is_some() {
            return;
        }
        self.scroll = (self.scroll - lines).max(0.0);
    }

    /// Open the Voice page from its top.
    ///
    /// Welcome links here directly, instead of making a new user hunt for it
    /// after choosing *set up your mic*.
    pub fn scroll_to_voice(&mut self) -> bool {
        self.show_page(PageId::Voice)
    }

    /// The Files menu's setup link, positioned by the card's semantic anchor.
    pub fn scroll_to_reader(&mut self) -> bool {
        self.scroll_to_editor_anchor(page::Anchor::Reader)
    }

    fn scroll_to_editor_anchor(&mut self, anchor: page::Anchor) -> bool {
        let paged = self.show_page(PageId::Editor);
        self.relayout();
        let Some(y) = self
            .laid
            .anchors
            .iter()
            .find(|(candidate, _)| *candidate == anchor)
            .map(|(_, y)| *y)
        else {
            return paged;
        };
        let next = (y - Card::TITLE_H - Card::TITLE_GAP - page::TOP).max(0.0);
        let moved = (self.scroll - next).abs() > f32::EPSILON;
        self.scroll = next;
        paged || moved
    }

    /// Scroll only as far as needed to reveal a content-space rectangle.
    ///
    /// Host-owned rows use the same content coordinates as the shared rows.
    /// Keeping this operation here preserves one scroll authority.
    pub fn reveal_content_rect(&mut self, rect: Rect) -> bool {
        const MARGIN: f32 = 16.0;

        self.relayout();
        let viewport_h = self.viewport.1.max(0.0);
        let max_scroll = (self.laid.bottom - viewport_h).max(0.0);
        let next = if rect.y < self.scroll + MARGIN {
            rect.y - MARGIN
        } else if rect.y + rect.h > self.scroll + viewport_h - MARGIN {
            rect.y + rect.h + MARGIN - viewport_h
        } else {
            self.scroll
        }
        .clamp(0.0, max_scroll);
        let changed = next != self.scroll;
        self.scroll = next;
        changed
    }

    /// Reserve room for the host's rows on the Reminders page.
    ///
    /// Non-finite and negative values mean no rows.
    pub fn set_host_section_height(&mut self, height: f32) {
        self.host_section_height = if height.is_finite() {
            height.max(0.0)
        } else {
            0.0
        };
    }

    /// The host's slot in content coordinates after the last
    /// [`relayout`](Self::relayout) — `None` unless the Reminders page is
    /// showing. At height zero it still reports the insertion point, so a host
    /// can measure its rows before reserving their height.
    pub fn host_section_rect(&self) -> Option<Rect> {
        self.laid.host
    }

    /// Map a viewport-space pointer coordinate into the scrolled page space
    /// used by [`host_section_rect`](Self::host_section_rect).
    pub fn content_y(&self, viewport_y: f32) -> f32 {
        viewport_y + self.scroll
    }

    /// Whether the nav sits above the page as chips rather than beside it.
    fn compact(&self) -> bool {
        SHELL.compact(self.viewport.0)
    }

    /// The nav's own region: a column at the centred group's left, or —
    /// compact — a band across the top holding the search box and the chips.
    pub fn sidebar_rect(&self) -> Rect {
        SHELL.sidebar(self.viewport, self.nav_band_h)
    }

    fn search_rect(&self) -> Rect {
        if self.compact() {
            Rect::new(
                PAGE_MARGIN,
                COMPACT_TOP,
                COMPACT_SEARCH_MAX.min((self.viewport.0 - PAGE_MARGIN * 2.0).max(0.0)),
                SEARCH_H,
            )
        } else {
            let nav = SHELL.nav_area(self.viewport, self.nav_band_h, NAV_TOP);
            Rect::new(nav.x, nav.y, nav.w, SEARCH_H)
        }
    }

    fn nav_rect(&self) -> Rect {
        let search = self.search_rect();
        SHELL.nav_area(
            self.viewport,
            self.nav_band_h,
            search.y + search.h + SEARCH_GAP,
        )
    }

    /// **The sidebar's runs**: the ungrouped pages first, then each group's
    /// pages under its heading, with the listed pages' indices each run
    /// holds. One function for drawing and hit-testing, as everywhere here.
    fn nav_runs(&self, listed: &[PageId]) -> Vec<NavRun> {
        let nav = self.nav_rect();
        let mut runs: Vec<NavRun> = Vec::new();
        let mut y = nav.y - self.nav_scroll;
        for (index, page) in listed.iter().enumerate() {
            let group = match page {
                PageId::Host(id) => self
                    .host_pages
                    .iter()
                    .find(|p| p.id == *id)
                    .map(|p| p.group.clone()),
                _ => page.group().map(|g| g.label(self.lang).to_owned()),
            };
            let same = runs.last().is_some_and(|run| run.group == group);
            if !same {
                if let Some(last) = runs.last() {
                    y = last.area.y + last.area.h;
                }
                if group.is_none() && !runs.is_empty() {
                    y += NAV_GROUP_GAP;
                }
                let heading = group.as_ref().map(|_| {
                    if !runs.is_empty() {
                        y += NAV_GROUP_GAP;
                    }
                    let at = Rect::new(nav.x, y, nav.w, Card::TITLE_H);
                    y += Card::TITLE_H + Card::TITLE_GAP;
                    at
                });
                runs.push(NavRun {
                    group,
                    heading,
                    area: Rect::new(nav.x, y, nav.w, 0.0),
                    pages: Vec::new(),
                });
            }
            let run = runs.last_mut().expect("a run was just pushed");
            run.pages.push(index);
            run.area.h = NavList::height(run.pages.len());
        }
        runs
    }

    /// Where the compact chips start: under the search box.
    fn chips_area(&self) -> Rect {
        let search = self.search_rect();
        SHELL.chips_area(self.viewport.0, search.y + search.h + COMPACT_CHIPS_GAP)
    }

    /// The page area: right of the nav column, or under the compact band.
    pub fn page_area(&self) -> Rect {
        SHELL.page_area(self.viewport, self.nav_band_h)
    }

    /// Where the page's column sits: right after the nav (wide) or centred
    /// under the chips (compact), and never wider than the column width.
    pub fn column_rect(&self) -> Rect {
        SHELL.column(self.viewport, self.nav_band_h)
    }

    /// Lay the compact chips out, and so the band's height. Before the page,
    /// because the page starts under the band.
    fn relayout_nav(&mut self) {
        if !self.compact() {
            self.nav_chips.clear();
            self.nav_band_h = 0.0;
            return;
        }
        let listed = self.listed();
        let host_pages = self.host_pages.clone();
        let labels: Vec<_> = listed
            .iter()
            .map(|p| self.page_label(*p).to_owned())
            .collect();
        let items: Vec<NavItem<'_>> = listed
            .iter()
            .zip(&labels)
            .map(|(page, label)| {
                host_pages
                    .iter()
                    .find(|p| *page == PageId::Host(p.id))
                    .map_or_else(|| NavItem::new(label), HostPage::item)
            })
            .collect();
        let area = self.chips_area();
        self.nav_chips = koru_ui::ChipNav::layout(&mut self.engine, area, &items);
        let chips_h = koru_ui::ChipNav::height(&self.nav_chips);
        self.nav_band_h = PageShell::band_h(area, chips_h);
    }

    /// **Lay the showing page out.** Public because the draw pass is not the
    /// only caller that needs the rects: a test presses a control without a
    /// GPU, and a host that wants a content height before it paints can ask.
    pub fn relayout(&mut self) {
        self.relayout_nav();
        let rect = self.column_rect();
        let query = self.search.value();
        if self.visible_page().is_none() {
            let mut b = Builder::new(&mut self.engine, rect.x, rect.w, rect.y);
            b.note(koru_i18n::t(self.lang, Key::SettingsSearchEmpty));
            self.laid = b.finish();
            return;
        }
        if matches!(self.page, PageId::Host(_)) {
            self.laid = Builder::new(&mut self.engine, rect.x, rect.w, rect.y).finish();
            return;
        }
        let Self {
            lang,
            engine,
            page,
            host_section_height,
            global,
            terminal,
            pinned_show_title,
            close_behavior,
            other_apps,
            shortcut_awaited,
            voice_language,
            voice_input,
            voice_tier,
            voice_gesture,
            spelling_enabled,
            spelling_language,
            spelling_languages,
            spelling_note,
            link_previews,
            dictionary,
            reader,
            personal_words,
            layout_applied,
            sample_document,
            telemetry,
            profiling,
            app_menu,
            voice,
            renderer,
            agent_providers,
            agent_accounts,
            accounts_open,
            renaming,
            agent_defaults,
            availability,
            notice,
            laid,
            ..
        } = self;
        let lang = *lang;
        let mut b = Builder::new(engine, rect.x, rect.w, rect.y);
        b.search(&query);
        b.title_with_button(
            page.label(lang),
            page.description(lang),
            (*page == PageId::AgentProviders).then(|| agents::title_button(lang)),
        );
        // The one sentence a read-only surface owes, first thing on the page.
        if availability.is_down() && *page != PageId::Reminders {
            b.note(koru_i18n::t(lang, Key::SettingsUnavailableReadOnly));
        }
        if let Some(notice) = notice.as_ref() {
            b.note(&notice.text);
        }
        let rows = global::Rows {
            lang,
            section: global,
            pinned_show_title: *pinned_show_title,
            close_behavior: *close_behavior,
            renderer,
            voice,
            other_apps: other_apps.as_ref(),
            shortcut_awaited: *shortcut_awaited,
            voice_language,
            voice_input,
            voice_tier: *voice_tier,
            voice_gesture: *voice_gesture,
            spelling_enabled: *spelling_enabled,
            spelling_language,
            spelling_languages,
            spelling_note: spelling_note.as_deref(),
            link_previews: *link_previews,
            dictionary: dictionary.as_ref(),
            reader: reader.as_ref(),
            personal_words: *personal_words,
            layout_applied: *layout_applied,
            telemetry: *telemetry,
            profiling: *profiling,
            app_menu: *app_menu,
            sample_document: *sample_document,
        };
        match page {
            PageId::Host(_) => {}
            PageId::Appearance => global::appearance(&mut b, &rows),
            PageId::Editor => global::editor(&mut b, &rows),
            PageId::Voice => global::voice(&mut b, &rows),
            PageId::Reminders => {
                b.host(*host_section_height);
            }
            PageId::Terminal => terminal::lay_out(&mut b, lang, terminal),
            PageId::System => global::system(&mut b, &rows),
            PageId::Bots => global::bots(&mut b, &rows),
            PageId::Shortcuts => shortcuts::lay_out(&mut b, lang, &query),
            PageId::AgentProviders => agents::lay_out(
                &mut b,
                lang,
                agent_providers,
                agent_defaults,
                &agents::Accounts {
                    agents: agent_accounts,
                    open: accounts_open.as_deref(),
                    renaming: renaming.as_ref().map(|(id, _)| id.as_str()),
                },
            ),
        }
        *laid = b.finish();
        if let Some(open) = self.color_popover.as_mut() {
            let mode = open.popover.mode();
            match self
                .laid
                .hits
                .iter()
                .find(|hit| matches!(hit.target, Target::CustomColor(m) if m == mode))
            {
                Some(hit) => open.popover.set_anchor(Rect::new(
                    hit.rect.x,
                    hit.rect.y - self.scroll,
                    hit.rect.w,
                    hit.rect.h,
                )),
                None => self.color_popover = None,
            }
        }
        // A relayout can drop the dropdown a list was opened from — the page
        // changed, or the setting it belonged to went away — or its live
        // options may have updated (e.g., a newly plugged-in USB microphone).
        if let Some(open) = self.open.as_mut() {
            match self.laid.dropdowns.get(open.index) {
                None => {
                    self.open = None;
                    self.sync_preview();
                }
                Some(laid) => {
                    let sig: Vec<(String, bool)> = laid
                        .options
                        .iter()
                        .map(|(_, option)| (option.label.clone(), option.selected))
                        .collect();
                    if open.options_sig != sig {
                        let field = Rect::new(
                            laid.field.x,
                            laid.field.y - self.scroll,
                            laid.field.w,
                            laid.field.h,
                        );
                        let options: Vec<DropdownOption> = laid
                            .options
                            .iter()
                            .map(|(_, option)| option.clone())
                            .collect();
                        let actions = laid
                            .options
                            .iter()
                            .map(|(action, _)| clone_action(action))
                            .collect();
                        let hover = open.menu.hover.filter(|&i| i < options.len());
                        let mut menu = Dropdown::menu(&mut self.engine, field, options);
                        menu.hover = hover;
                        open.menu = menu;
                        open.actions = actions;
                        open.options_sig = sig;
                    }
                }
            }
        }
    }

    /// The bottom of the laid-out page, the scroll range's upper bound.
    pub fn restore_scroll(&mut self, scroll: f32) {
        self.scroll = scroll.max(0.0);
    }

    pub fn content_bottom(&self) -> f32 {
        self.laid.bottom
    }

    // --------------------------------------------------------------- input

    /// What the pointer is over, against the last layout. `(x, y)` is in
    /// viewport space.
    fn pointed(&self, x: f32, y: f32) -> Option<Pointed> {
        let sidebar = self.sidebar_rect();
        if sidebar.contains(x, y) {
            if self.search_rect().contains(x, y) {
                return Some(Pointed::Search);
            }
            if self.compact() {
                return koru_ui::ChipNav::chip_at(&self.nav_chips, x, y).map(Pointed::Nav);
            }
            if y < self.nav_rect().y {
                return None;
            }
            let listed = self.listed();
            return self.nav_runs(&listed).iter().find_map(|run| {
                NavList::row_at(run.area, run.pages.len(), x, y)
                    .map(|row| Pointed::Nav(run.pages[row]))
            });
        }
        let cy = y + self.scroll;
        self.laid
            .hits
            .iter()
            .position(|hit| hit.rect.contains(x, cy))
            .map(Pointed::Hit)
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let moved = self.pointer != (x, y);
        self.pointer = (x, y);
        if self.color_popover.is_some() {
            let viewport = self.viewport;
            let outcome = self
                .color_popover
                .as_mut()
                .expect("checked above")
                .popover
                .mouse_move(&mut self.engine, viewport, x, y);
            return self.handle_color_popover_outcome(outcome) || moved;
        }
        if let Some((from, to)) = self.agent_drag {
            let over = self.drag_target(y + self.scroll).unwrap_or(to);
            self.agent_drag = Some((from, over));
            return moved || over != to;
        }
        if let Some(open) = self.open.as_mut() {
            let viewport = self.viewport;
            open.menu.hover = open.menu.item_at(viewport, x, y).or(open.menu.hover);
        }
        self.sync_preview() || moved
    }

    /// Preview the highlighted choice until the owning menu closes. The host
    /// compares effective appearance to distinguish typography (layout) from
    /// icon and raster changes (paint); persistence reads committed values.
    fn sync_preview(&mut self) -> bool {
        let shown = Self::previews_shown();
        if let Some(open) = self.open.as_mut() {
            open.preview_highlight();
        }
        Self::previews_shown() != shown
    }

    /// Every slot a list can preview, as it reads now.
    fn previews_shown() -> [Option<u32>; 12] {
        use theme::FontSlot;
        [
            PreviewSlot::Font(FontSlot::Ui),
            PreviewSlot::Font(FontSlot::Body),
            PreviewSlot::Font(FontSlot::Headings),
            PreviewSlot::Font(FontSlot::Code),
            PreviewSlot::Font(FontSlot::Chat),
            PreviewSlot::DocTextSize,
            PreviewSlot::IconPack,
            PreviewSlot::HeadingWeight,
            PreviewSlot::TextAntialiasing(koru_draw::theme::is_dark()),
            PreviewSlot::TextOffset(koru_draw::theme::is_dark()),
            PreviewSlot::TextGamma(koru_draw::theme::is_dark()),
            PreviewSlot::TextCutoff(koru_draw::theme::is_dark()),
        ]
        .map(preview::previewed)
    }

    pub fn mouse_up(&mut self) -> bool {
        if let Some(open) = self.color_popover.as_mut() {
            return open.popover.mouse_up();
        }
        self.search.release();
        match self.agent_drag.take() {
            Some((from, to)) => {
                self.move_agent(from, to);
                true
            }
            None => false,
        }
    }

    pub fn mouse_double_click(&mut self, x: f32, y: f32) -> bool {
        if let Some(open) = self.color_popover.as_mut() {
            return open
                .popover
                .mouse_double_click(&mut self.engine, self.viewport, x, y);
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn color_popover_open(&self) -> bool {
        self.color_popover.is_some()
    }

    /// The draggable row a drag at content-space `y` lands on: the one under
    /// it, the first above them all and the last below.
    fn drag_target(&self, y: f32) -> Option<usize> {
        let rows = &self.laid.drag_rows;
        let first = rows.first()?;
        if y < first.y {
            return Some(0);
        }
        Some(
            rows.iter()
                .position(|row| y < row.y + row.h)
                .unwrap_or(rows.len() - 1),
        )
    }

    /// **Move agent row `from` to `to`** — by a drag or a chord — and ask the
    /// host to store the whole order. The row keeps the keyboard.
    fn move_agent(&mut self, from: usize, to: usize) -> bool {
        let len = self.agent_providers.len();
        if from == to || from >= len || to >= len || self.availability.is_down() {
            return false;
        }
        let row = self.agent_providers.remove(from);
        self.agent_focus = Some(row.key.clone());
        self.agent_providers.insert(to, row);
        self.requests.push(Request::SetAgentOrder(
            self.agent_providers
                .iter()
                .map(|row| row.key.clone())
                .collect(),
        ));
        true
    }

    /// The agent row the keyboard is on, by index.
    fn agent_focus_index(&self) -> Option<usize> {
        let key = self.agent_focus.as_deref()?;
        self.agent_providers.iter().position(|row| row.key == key)
    }

    /// The agent row the keyboard is on, by key — for a host's test.
    pub fn focused_agent(&self) -> Option<&str> {
        self.agent_focus.as_deref()
    }

    /// **The keys an agent row with the keyboard answers** (*Agent
    /// providers*): the editor's move chords — the same registry entries a
    /// paragraph block moves with — move it up or down; Up and Down move the
    /// keyboard to the next row; Escape lets it go. `None` for any other key,
    /// or with no row focused.
    fn agent_row_key(
        &mut self,
        key: &WinitKey,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        if self.page != PageId::AgentProviders {
            return None;
        }
        let at = self.agent_focus_index()?;
        let chord = |id| koru_keys::registry::get(id).chord.matches(key, text, mods);
        if chord(koru_keys::ShortcutId::MoveRowUp) {
            // Taken at the top too: the row is the keyboard's, and a chord
            // that cannot move it still belongs to it.
            if at > 0 {
                self.move_agent(at, at - 1);
            }
            return Some(true);
        }
        if chord(koru_keys::ShortcutId::MoveRowDown) {
            self.move_agent(at, at + 1);
            return Some(true);
        }
        if !mods.is_empty() {
            return None;
        }
        let step = |to: usize| self.agent_providers.get(to).map(|row| row.key.clone());
        match key {
            WinitKey::Named(NamedKey::ArrowUp) => {
                if let Some(key) = at.checked_sub(1).and_then(step) {
                    self.agent_focus = Some(key);
                }
                Some(true)
            }
            WinitKey::Named(NamedKey::ArrowDown) => {
                if let Some(key) = step(at + 1) {
                    self.agent_focus = Some(key);
                }
                Some(true)
            }
            WinitKey::Named(NamedKey::Escape) => {
                self.agent_focus = None;
                Some(true)
            }
            _ => None,
        }
    }

    /// **An account's name is done**: kept (Enter, a press elsewhere) as a
    /// request to the host, or dropped (Esc).
    fn finish_rename(&mut self, keep: bool) {
        let Some((id, input)) = self.renaming.take() else {
            return;
        };
        if keep {
            self.requests.push(Request::RenameAgentAccount {
                id,
                name: input.value().trim().to_owned(),
            });
        }
        self.relayout();
    }

    /// Whether an account's name is being edited: the keyboard is the
    /// page's.
    pub fn renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// Put the keyboard in the search box with the query it holds selected,
    /// so the next thing typed replaces the last search rather than
    /// extending it. The chord's way in: `Ctrl+,` opens Settings to find
    /// something, and a person who arrived by keyboard should not have to
    /// reach for the mouse to say what. An open list closes; it was the
    /// mouse's.
    pub fn focus_search(&mut self) {
        self.open = None;
        self.color_popover = None;
        self.sync_preview();
        self.search_focused = true;
        self.search.select_all(&mut self.engine);
    }

    /// Whether the search box has the keyboard.
    pub fn clear_search(&mut self) {
        self.search.set_text(&mut self.engine, "");
        self.search_focused = false;
        self.nav_scroll = 0.0;
    }

    pub fn blur_search(&mut self) {
        self.search_focused = false;
    }

    pub fn search_focused(&self) -> bool {
        self.search_focused
    }

    /// **A press, gated by what is actually drawn.**
    ///
    /// The hit test runs against the controls the last layout produced, so a
    /// page that is not showing has no rects and cannot be pressed, and blank
    /// space cannot mutate a hidden setting.
    pub fn mouse_down(&mut self, x: f32, y: f32) -> bool {
        // **An account's name being edited**: a press in its field places
        // the caret; anywhere else keeps what was typed, as Enter does.
        if self.renaming.is_some() {
            // A colour pressed while the account is edited is applied, and
            // the editing goes on.
            if let Some(Pointed::Hit(index)) = self.pointed(x, y)
                && matches!(
                    self.laid.hits.get(index).map(|hit| &hit.target),
                    Some(Target::Action(Action::AgentAccountColor(..)))
                )
            {
                self.press_hit(index);
                return true;
            }
            if let Some(field) = self.laid.rename_field {
                let field = Rect::new(field.x, field.y - self.scroll, field.w, field.h);
                if field.contains(x, y) {
                    if let Some((_, input)) = self.renaming.as_mut() {
                        input.click(&mut self.engine, field, x, y);
                    }
                    return true;
                }
            }
            self.finish_rename(true);
        }
        if self.color_popover.is_some() {
            let viewport = self.viewport;
            let outcome = self
                .color_popover
                .as_mut()
                .expect("checked above")
                .popover
                .mouse_down(&mut self.engine, viewport, x, y);
            self.handle_color_popover_outcome(outcome);
            return true;
        }
        // An open list takes the next press whatever it lands on: a row
        // chooses, anything else closes it, and nothing underneath is pressed.
        if let Some(open) = self.open.take() {
            if let Some(item) = open.menu.item_at(self.viewport, x, y) {
                self.choose(open, item);
            }
            self.sync_preview();
            return true;
        }
        match self.pointed(x, y) {
            Some(Pointed::Search) => {
                self.search_focused = true;
                let rect = self.search_text_rect();
                self.search.click(&mut self.engine, rect, x, y);
                true
            }
            Some(Pointed::Nav(index)) => {
                self.search_focused = false;
                if let Some(page) = self.listed().get(index).copied() {
                    self.show_page(page);
                }
                true
            }
            Some(Pointed::Hit(index)) => {
                self.search_focused = false;
                // **A read-only surface consumes the press and changes nothing.**
                if self.availability.is_down() {
                    return true;
                }
                self.press_hit(index);
                true
            }
            None => {
                let was = self.search_focused || self.agent_focus.is_some();
                self.search_focused = false;
                self.agent_focus = None;
                was
            }
        }
    }

    fn press_hit(&mut self, index: usize) {
        let Some(hit) = self.laid.hits.get(index) else {
            return;
        };
        // An agent row keeps the keyboard only while it is what was pressed.
        let row = match hit.target {
            Target::Grip(n) | Target::Row(n) => Some(n),
            _ => None,
        };
        self.agent_focus = row
            .and_then(|n| self.agent_providers.get(n))
            .map(|row| row.key.clone());
        match &hit.target {
            Target::Action(action) => {
                let action = clone_action(action);
                self.perform(action);
            }
            Target::Dropdown(dropdown) => {
                let dropdown = *dropdown;
                self.open_dropdown(dropdown);
            }
            Target::CustomColor(mode) => {
                let mode = *mode;
                let anchor = hit.rect;
                self.open_color_popover(mode, anchor);
            }
            // The handle starts a drag; the drop is the release.
            Target::Grip(n) => self.agent_drag = Some((*n, *n)),
            Target::Row(_) => {}
        }
    }

    fn open_dropdown(&mut self, index: usize) {
        let Some(laid) = self.laid.dropdowns.get(index) else {
            return;
        };
        // The menu draws in viewport space, above the scrolled page.
        let field = Rect::new(
            laid.field.x,
            laid.field.y - self.scroll,
            laid.field.w,
            laid.field.h,
        );
        let options_sig: Vec<(String, bool)> = laid
            .options
            .iter()
            .map(|(_, option)| (option.label.clone(), option.selected))
            .collect();
        let options: Vec<DropdownOption> = laid
            .options
            .iter()
            .map(|(_, option)| option.clone())
            .collect();
        let actions: Vec<Action> = laid
            .options
            .iter()
            .map(|(action, _)| clone_action(action))
            .collect();
        if actions
            .iter()
            .any(|action| matches!(action, Action::VoiceInput(_)))
        {
            self.requests.push(Request::AskVoiceDevices);
        }
        let menu = Dropdown::menu(&mut self.engine, field, options);
        self.open = Some(OpenDropdown {
            index,
            menu,
            actions,
            options_sig,
            preview: None,
        });
    }

    fn open_color_popover(&mut self, mode: ColorPopoverMode, anchor_content: Rect) {
        self.open = None;
        self.sync_preview();
        let anchor = Rect::new(
            anchor_content.x,
            anchor_content.y - self.scroll,
            anchor_content.w,
            anchor_content.h,
        );
        let initial = mode.theme_swatch();
        let popover = ColorPopover::open(
            &mut self.engine,
            mode,
            anchor,
            self.viewport,
            PopoverAlign::End,
            initial,
        );
        self.color_popover = Some(OpenColorPopover {
            popover,
            preview: None,
        });
    }

    fn handle_color_popover_outcome(&mut self, outcome: ColorPopoverOutcome) -> bool {
        match outcome {
            ColorPopoverOutcome::None => false,
            ColorPopoverOutcome::Redraw => true,
            ColorPopoverOutcome::Preview(rgb) => {
                if let Some(open) = self.color_popover.as_mut() {
                    open.set_preview(rgb);
                }
                true
            }
            ColorPopoverOutcome::Commit(rgb) => {
                if let Some(open) = self.color_popover.take() {
                    let mode = open.popover.mode();
                    drop(open);
                    mode.remember(rgb);
                    match mode {
                        ColorPopoverMode::Base { dark } => theme::set_base_color(dark, Some(rgb)),
                        ColorPopoverMode::Tile { .. } => unreachable!(),
                        ColorPopoverMode::Accent { dark } => {
                            theme::set_accent_color(dark, Some(rgb))
                        }
                    }
                    self.relayout();
                }
                true
            }
            ColorPopoverOutcome::Reset => {
                if let Some(open) = self.color_popover.take() {
                    let mode = open.popover.mode();
                    drop(open);
                    match mode {
                        ColorPopoverMode::Base { dark } => theme::set_base_color(dark, None),
                        ColorPopoverMode::Tile { .. } => unreachable!(),
                        ColorPopoverMode::Accent { dark } => theme::set_accent_color(dark, None),
                    }
                    self.relayout();
                }
                true
            }
            ColorPopoverOutcome::Cancel => {
                self.color_popover = None;
                self.relayout();
                true
            }
        }
    }

    fn choose(&mut self, open: OpenDropdown, item: usize) {
        if self.availability.is_down() {
            return;
        }
        if let Some(action) = open.actions.into_iter().nth(item) {
            self.perform(action);
        }
    }

    /// **The keys this surface claims**: the open list's (arrows, Enter,
    /// Escape) and the search box's. Everything else belongs to the host,
    /// which sees it first.
    pub fn key(&mut self, key: &WinitKey, text: Option<&str>, mods: ModifiersState) -> bool {
        if let Some((_, input)) = self.renaming.as_mut() {
            match key {
                WinitKey::Named(NamedKey::Enter) => self.finish_rename(true),
                WinitKey::Named(NamedKey::Escape) => self.finish_rename(false),
                _ => {
                    input.key(&mut self.engine, key, text, mods);
                }
            }
            return true;
        }
        if self.color_popover.is_some() {
            let outcome = self
                .color_popover
                .as_mut()
                .expect("checked above")
                .popover
                .key(&mut self.engine, key, text, mods);
            return self.handle_color_popover_outcome(outcome);
        }
        if let Some(open) = self.open.as_mut() {
            let enabled = vec![true; open.menu.items().len()];
            match key {
                WinitKey::Named(NamedKey::ArrowDown) => open.menu.step(&enabled, 1),
                WinitKey::Named(NamedKey::ArrowUp) => open.menu.step(&enabled, -1),
                WinitKey::Named(NamedKey::Escape) => self.open = None,
                WinitKey::Named(NamedKey::Enter | NamedKey::Space) => {
                    if let Some(open) = self.open.take()
                        && let Some(item) = open.menu.hover
                    {
                        self.choose(open, item);
                    }
                }
                _ => return false,
            }
            self.sync_preview();
            return true;
        }
        if *key == WinitKey::Named(NamedKey::Escape) && !self.search.is_empty() {
            self.search.set_text(&mut self.engine, "");
            self.search_focused = false;
            self.nav_scroll = 0.0;
            self.relayout();
            return true;
        }
        if !self.search_focused
            && let Some(handled) = self.agent_row_key(key, text, mods)
        {
            return handled;
        }
        if self.search_focused {
            match key {
                WinitKey::Named(NamedKey::Escape) => {
                    if self.search.is_empty() {
                        self.search_focused = false;
                    } else {
                        self.search.set_text(&mut self.engine, "");
                    }
                    return true;
                }
                // Enter goes to the first page the search kept.
                WinitKey::Named(NamedKey::Enter) => {
                    if let Some(page) = self.listed().first().copied() {
                        self.show_page(page);
                    }
                    self.search_focused = false;
                    return true;
                }
                _ => {
                    let typed = self.search.key(&mut self.engine, key, text, mods);
                    if typed == koru_ui::text_field::Typed::Handled {
                        let listed = self.listed();
                        if !listed.contains(&self.page)
                            && let Some(page) = listed.first()
                        {
                            self.show_page(*page);
                        }
                        self.scroll = 0.0;
                        self.nav_scroll = 0.0;
                        self.relayout();
                    }
                    return typed == koru_ui::text_field::Typed::Handled;
                }
            }
        }
        false
    }

    /// Koru does not use the hand cursor (`docs/features/design/DESIGN.md`), so both
    /// answers are an arrow; the hit test stays because it is the register of
    /// what this screen can be pressed on.
    pub fn cursor_icon(&self) -> CursorIcon {
        if self.availability.is_down() {
            return koru_ui::cursor::IDLE;
        }
        if let Some(open) = self.color_popover.as_ref() {
            return open.popover.cursor_icon();
        }
        match self.pointed(self.pointer.0, self.pointer.1) {
            Some(Pointed::Search) => CursorIcon::Text,
            Some(_) => koru_ui::cursor::PRESS,
            None => koru_ui::cursor::IDLE,
        }
    }

    /// Brushes are baked into parley layouts and every layout here is built
    /// fresh each frame, so a theme flip needs nothing kept.
    pub fn invalidate(&mut self) {
        self.engine.clear_pill_cache();
    }

    // --------------------------------------------------------------- draw

    pub fn draw(&mut self, scene_out: &mut Scene, root: Affine) {
        let p = theme::p();
        let (vw, vh) = self.viewport;
        scene::fill(scene_out, root, p.bg, &scene::rect(0.0, 0.0, vw, vh));

        self.relayout();
        let bottom = self.laid.bottom;
        let max_scroll = (bottom - vh).max(0.0);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }

        let area = self.page_area();
        {
            let _page = inspect::scope(
                "Settings page",
                "container",
                root,
                scene::rect(area.x, area.y, area.w, area.h),
                |r| r.property("page", self.page_label(self.page), "view state"),
            );
            scene_out.push_clip_layer(
                vello::peniko::Fill::NonZero,
                root,
                &scene::rect(area.x, area.y, area.w, area.h),
            );
            let content = root * Affine::translate((0.0, -(self.scroll as f64)));
            let pointed = (!self.availability.is_down()
                && self.open.is_none()
                && self.color_popover.is_none())
            .then(|| self.pointed(self.pointer.0, self.pointer.1))
            .flatten();
            let hovered = match pointed {
                Some(Pointed::Hit(index)) => Some(index),
                _ => None,
            };
            let blocks = std::mem::take(&mut self.laid.blocks);
            for block in &blocks {
                self.draw_block(scene_out, content, block, hovered);
            }
            self.laid.blocks = blocks;
            self.draw_drop_line(scene_out, content);
            scene_out.pop_layer();
        }

        if max_scroll > 0.0 {
            self.draw_scrollbar(scene_out, root, vw, vh, bottom, max_scroll);
        }

        self.draw_sidebar(scene_out, root);

        if let Some(open) = self.open.as_ref() {
            let enabled = vec![!self.availability.is_down(); open.menu.items().len()];
            open.menu
                .draw(scene_out, root, &mut self.engine, self.viewport, &enabled);
        }
        if let Some(open) = self.color_popover.as_mut() {
            open.popover
                .draw(scene_out, root, &mut self.engine, self.viewport);
        }
    }

    fn alpha(&self) -> f32 {
        if self.availability.is_down() {
            DIMMED
        } else {
            1.0
        }
    }

    fn draw_sidebar(&mut self, scene_out: &mut Scene, root: Affine) {
        let p = theme::p();
        let s = self.sidebar_rect();
        let _sidebar = inspect::scope(
            "Settings sidebar",
            "container",
            root,
            scene::rect(s.x, s.y, s.w, s.h),
            |_| {},
        );
        // No fill and no edge: the nav sits on the page's own background, and
        // its rules are what set it apart.
        self.draw_search(scene_out, root);

        let listed = self.listed();
        let host_pages = self.host_pages.clone();
        let labels: Vec<_> = listed
            .iter()
            .map(|p| self.page_label(*p).to_owned())
            .collect();
        let items: Vec<NavItem<'_>> = listed
            .iter()
            .zip(&labels)
            .map(|(page, label)| {
                host_pages
                    .iter()
                    .find(|p| *page == PageId::Host(p.id))
                    .map_or_else(|| NavItem::new(label), HostPage::item)
            })
            .collect();
        let current = listed.iter().position(|page| *page == self.page);
        let hovered = match (self.open.is_none() && self.color_popover.is_none())
            .then(|| self.pointed(self.pointer.0, self.pointer.1))
            .flatten()
        {
            Some(Pointed::Nav(index)) => Some(index),
            _ => None,
        };
        let nav = self.nav_rect();
        if self.compact() {
            koru_ui::ChipNav::draw(
                scene_out,
                root,
                &mut self.engine,
                &self.nav_chips,
                &items,
                current,
                hovered,
                None,
            );
        } else {
            let clip = scene::rect(s.x, nav.y, s.w, (s.h - nav.y).max(0.0));
            scene_out.push_clip_layer(vello::peniko::Fill::NonZero, root, &clip);
            for run in self.nav_runs(&listed) {
                if let (Some(group), Some(at)) = (run.group, run.heading) {
                    // A group's heading: a card caption's words, as Manage's
                    // nav captions are.
                    koru_ui::text_paragraph::draw_line(
                        scene_out,
                        root,
                        &mut self.engine,
                        &group,
                        at.x + 8.0,
                        at.y,
                        theme::role::meta(),
                        "theme::role::meta()",
                        p.text_dim,
                    );
                }
                let run_items: Vec<NavItem<'_>> =
                    run.pages.iter().map(|index| items[*index]).collect();
                let local = |index: Option<usize>| {
                    index.and_then(|index| run.pages.iter().position(|page| *page == index))
                };
                NavList::draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    run.area,
                    &run_items,
                    local(current),
                    local(hovered),
                    None,
                );
            }
        }
        if !self.compact() {
            scene_out.pop_layer();
        }
        if items.is_empty() {
            koru_ui::text_paragraph::draw_line(
                scene_out,
                root,
                &mut self.engine,
                koru_i18n::t(self.lang, Key::SettingsSearchEmpty),
                nav.x + 8.0,
                nav.y + 8.0,
                theme::role::meta(),
                "theme::role::meta()",
                p.text_dim,
            );
        }
    }

    /// The search box's text area: the box, less the magnifier's slot.
    fn search_text_rect(&self) -> Rect {
        let r = self.search_rect();
        // No chord inside the box (the review's note): the rail's Settings
        // tooltip carries it.
        Rect::new(r.x + 26.0, r.y, (r.w - 30.0).max(0.0), r.h)
    }

    fn draw_search(&mut self, scene_out: &mut Scene, root: Affine) {
        let p = theme::p();
        let r = self.search_rect();
        let _search = inspect::scope(
            "Settings search",
            "part",
            root,
            scene::rect(r.x, r.y, r.w, r.h),
            |rec| rec.property("focused", self.search_focused, "view state"),
        );
        // A filled pill, outlined only while it has the keyboard.
        let shape = scene::rrect(r.x, r.y, r.w, r.h, 8.0);
        scene::fill(scene_out, root, p.status_bg, &shape);
        if self.search_focused {
            scene::stroke(scene_out, root, p.focus_ring, theme::BORDER_W, &shape);
        }
        let glass = self.engine.icon_layout(icons::SEARCH, 13.0);
        let placeholder = koru_i18n::t(self.lang, Key::SettingsSearchPlaceholder);
        let label = self
            .engine
            .simple_layout(placeholder, InputStyle::search().style);
        // TextInput centers its baseline; align the icon's visible ink to
        // the label's visible ink rather than to the icon font's line box.
        let label_y = koru_ui::text_field::baseline_centred_y(&label, r.y, r.h);
        let (_, centered_label_y) = scene::centre_in(&label, r);
        let icon_box = Rect::new(r.x + 9.0, r.y + label_y - centered_label_y, 13.0, r.h);
        let (icon_x, icon_y) = scene::centre_in(&glass, icon_box);
        scene::draw_layout(scene_out, root, &glass, icon_x, icon_y, Some(p.placeholder));
        let text = self.search_text_rect();
        self.search.draw(
            scene_out,
            root,
            &mut self.engine,
            text,
            InputStyle {
                fill: None,
                border: None,
                ..InputStyle::search()
            },
            Some(placeholder),
            self.search_focused,
        );
    }

    fn draw_block(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        block: &Block,
        hovered: Option<usize>,
    ) {
        let p = theme::p();
        let alpha = self.alpha();
        match block {
            Block::Title {
                title,
                description,
                x,
                y,
                w,
                title_h,
                button,
            } => {
                if let Some((label, rect, hit)) = button {
                    ActionButton {
                        label,
                        style: koru_ui::ActionStyle::Secondary,
                        trailing_icon: None,
                    }
                    .draw(
                        scene_out,
                        root,
                        &mut self.engine,
                        *rect,
                        hovered == Some(*hit),
                    );
                }
                koru_ui::text_paragraph::KoruTextParagraph::new(
                    title,
                    title_style(),
                    "theme::role::title()",
                    p.text,
                )
                .draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    Rect::new(*x, *y, *w, 0.0),
                );
                koru_ui::text_paragraph::KoruTextParagraph::new(
                    description,
                    theme::role::ui(),
                    "theme::role::ui()",
                    p.text_dim,
                )
                .draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    Rect::new(*x, *y + *title_h + 8.0, *w, 0.0),
                );
            }
            Block::Note { text, rect } => {
                koru_ui::text_paragraph::KoruTextParagraph::new(
                    text,
                    theme::role::meta(),
                    "theme::role::meta()",
                    p.text_dim,
                )
                .highlight(&self.search.value())
                .draw(scene_out, root, &mut self.engine, *rect);
            }
            Block::Tiles { title, y, x, tiles } => {
                if let Some(title) = title {
                    koru_ui::text_paragraph::draw_line(
                        scene_out,
                        root,
                        &mut self.engine,
                        title,
                        *x,
                        *y,
                        theme::role::meta(),
                        "theme::role::meta()",
                        p.text_dim.multiply_alpha(alpha),
                    );
                }
                for tile in tiles {
                    PreviewTile::new(&tile.label, tile.selected).draw(
                        scene_out,
                        root,
                        &mut self.engine,
                        tile.rect,
                        hovered == Some(tile.hit),
                        alpha,
                        |canvas, root, area| paint_theme_preview(canvas, root, area, tile.preview),
                    );
                }
            }
            Block::Card(card) => {
                // An inset row sits in its panel, with no card divider over it.
                let dividers: Vec<f32> = card
                    .rows
                    .iter()
                    .skip(1)
                    .filter(|row| !row.inset)
                    .map(|row| row.rect.y)
                    .collect();
                let _card = Card {
                    title: card.title.as_deref(),
                    aside: card.aside.as_deref(),
                }
                .draw_highlighted(
                    scene_out,
                    root,
                    &mut self.engine,
                    card.rect,
                    &dividers,
                    alpha,
                    &self.search.value(),
                );
                self.draw_inset_panels(scene_out, root, &card.rows, alpha);
                for row in &card.rows {
                    self.draw_row_drag(scene_out, root, row);
                    self.draw_row_extras(scene_out, root, row, alpha);
                    if let Some(key) = &row.mark {
                        let size = page::MARK_SIZE;
                        let at = Rect::new(
                            row.rect.x + CardRow::PAD_X,
                            row.rect.y + (row.rect.h - size) * 0.5,
                            size,
                            size,
                        );
                        draw_mark(scene_out, root, &mut self.engine, at, key, alpha);
                    }
                    // A row of chips has no name of its own.
                    if row.label.is_empty() {
                        self.draw_widget(scene_out, root, &row.widget, hovered, alpha);
                        continue;
                    }
                    let _row = CardRow {
                        label: if row.editor { " " } else { &row.label },
                        hint: row.hint.as_deref(),
                        link: row.link.as_ref().map(|(text, _)| text.as_str()),
                        chip: row.chip.as_deref(),
                    }
                    .draw_highlighted(
                        scene_out,
                        root,
                        &mut self.engine,
                        row.text_rect(),
                        row.text_w,
                        alpha,
                        &self.search.value(),
                    );
                    self.draw_widget(scene_out, root, &row.widget, hovered, alpha);
                    if let Some((note, at)) = &row.danger_note {
                        koru_ui::text_paragraph::KoruTextParagraph::new(
                            note,
                            theme::role::meta(),
                            "theme::role::meta()",
                            p.close_hover.multiply_alpha(alpha),
                        )
                        .highlight(&self.search.value())
                        .draw(scene_out, root, &mut self.engine, *at);
                    }
                }
            }
            // The host draws its own rows through `draw_host_section`.
            Block::Caption { title, x, y, link } => {
                let _caption = inspect::scope(
                    "Settings caption",
                    "part",
                    root,
                    scene::rect(
                        *x,
                        *y,
                        link.as_ref().map_or(0.0, |(_, r, _)| r.x + r.w - *x),
                        Card::TITLE_H,
                    ),
                    |r| r.property("title", title.as_str(), "page content"),
                );
                koru_ui::text_paragraph::KoruTextParagraph::new(
                    title,
                    theme::role::meta(),
                    "theme::role::meta()",
                    p.text_dim.multiply_alpha(alpha),
                )
                .highlight(&self.search.value())
                .draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    Rect::new(*x, *y, self.viewport.0 - *x, 0.0),
                );
                if let Some((label, rect, hit)) = link {
                    koru_ui::text_paragraph::draw_line(
                        scene_out,
                        root,
                        &mut self.engine,
                        label,
                        rect.x,
                        rect.y,
                        theme::role::meta(),
                        "theme::role::meta() — a link",
                        if hovered == Some(*hit) {
                            p.text
                        } else {
                            p.accent
                        }
                        .multiply_alpha(alpha),
                    );
                }
            }
            Block::Host => {}
        }
    }

    /// **The panels inset rows sit in** (agent-accounts): one rounded
    /// ground under each run of inset rows, and a hairline between two.
    fn draw_inset_panels(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        rows: &[page::RowLaid],
        alpha: f32,
    ) {
        let p = theme::p();
        let mut index = 0;
        while index < rows.len() {
            if !rows[index].inset {
                index += 1;
                continue;
            }
            let first = index;
            while index < rows.len() && rows[index].inset {
                index += 1;
            }
            let top = rows[first].rect;
            let bottom = rows[index - 1].rect;
            let panel = Rect::new(top.x, top.y, top.w, bottom.y + bottom.h - top.y);
            let _panel = inspect::scope(
                "Account panel",
                "part",
                root,
                scene::rect(panel.x, panel.y, panel.w, panel.h),
                |r| r.property("rows", index - first, "page content"),
            );
            scene::fill(
                scene_out,
                root,
                p.status_bg.multiply_alpha(alpha),
                &scene::rrect(panel.x, panel.y, panel.w, panel.h, 12.0),
            );
            for row in &rows[first + 1..index] {
                scene::fill(
                    scene_out,
                    root,
                    p.panel_border.multiply_alpha(alpha),
                    &scene::rect(
                        row.rect.x + CardRow::PAD_X,
                        row.rect.y,
                        row.rect.w - CardRow::PAD_X * 2.0,
                        theme::BORDER_W as f32,
                    ),
                );
            }
        }
    }

    /// Where a row's name sits: the top of its first line, as the shared
    /// row lays it out.
    fn row_label_top(&mut self, row: &page::RowLaid) -> f32 {
        let r = row.text_rect();
        let label_h = self
            .engine
            .simple_layout_wrapped(&row.label, theme::role::ui(), row.text_w)
            .height();
        let hint_h = row.hint.as_deref().map_or(0.0, |hint| {
            2.0 + self
                .engine
                .simple_layout_wrapped(hint, theme::role::meta(), row.text_w)
                .height()
        });
        r.y + (r.h - label_h - hint_h) * 0.5
    }

    /// **What an account row adds to the shared row**: its letter tile, the
    /// *In use* tag after its name, its limits' bars under its text, and its
    /// name's field while it is renamed.
    fn draw_row_extras(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        row: &page::RowLaid,
        alpha: f32,
    ) {
        if row.tile.is_none() && row.tag.is_none() && row.bars.is_empty() && !row.editor {
            return;
        }
        let p = theme::p();
        let line = theme::role::ui().metrics.line_height;
        let top = self.row_label_top(row);
        if let Some((letter, color)) = &row.tile {
            let size = page::TILE_SIZE;
            let at = Rect::new(
                row.rect.x + CardRow::PAD_X,
                top + (line - size) * 0.5,
                size,
                size,
            );
            let (fill, ink) = match color {
                Some(color) => (*color, Color::WHITE),
                None => (p.chip_bg, p.text),
            };
            scene::fill(
                scene_out,
                root,
                fill.multiply_alpha(alpha),
                &scene::rrect(at.x, at.y, at.w, at.h, 7.0),
            );
            let layout = self.engine.simple_layout(letter, theme::role::meta());
            let (x, y) = scene::centre_in(&layout, at);
            scene::draw_layout(
                scene_out,
                root,
                &layout,
                x,
                y,
                Some(ink.multiply_alpha(alpha)),
            );
        }
        if let Some(tag) = &row.tag
            && !row.editor
        {
            let name_w = self
                .engine
                .simple_layout(&row.label, theme::role::ui())
                .width()
                .min(row.text_w);
            let layout = self.engine.simple_layout(tag, theme::role::meta());
            let w = layout.width() + 16.0;
            let h = theme::role::meta().metrics.line_height + 2.0;
            let at = Rect::new(
                row.text_rect().x + CardRow::PAD_X + name_w + 8.0,
                top + (line - h) * 0.5,
                w,
                h,
            );
            scene::fill(
                scene_out,
                root,
                p.success.multiply_alpha(0.16 * alpha),
                &scene::rrect(at.x, at.y, at.w, at.h, h * 0.5),
            );
            let (x, y) = scene::centre_in(&layout, at);
            scene::draw_layout(
                scene_out,
                root,
                &layout,
                x,
                y,
                Some(p.success.multiply_alpha(alpha)),
            );
        }
        if !row.bars.is_empty() {
            let at = row.bars_at;
            let _bars = inspect::scope(
                "Account limits",
                "part",
                root,
                scene::rect(at.x, at.y, at.w, at.h),
                |r| r.property("windows", row.bars.len(), "page content"),
            );
            for (index, bar) in row.bars.iter().enumerate() {
                let y = at.y + index as f32 * (page::BAR_ROW_H + page::BAR_GAP);
                let words_ink = if bar.low { p.notice_fg } else { p.text_dim };
                let label = self.engine.simple_layout(&bar.label, theme::role::meta());
                let (_, ly) = scene::centre_in(&label, Rect::new(at.x, y, 52.0, page::BAR_ROW_H));
                scene::draw_layout(
                    scene_out,
                    root,
                    &label,
                    at.x,
                    ly,
                    Some(p.text_dim.multiply_alpha(alpha)),
                );
                let words = self.engine.simple_layout(&bar.words, theme::role::meta());
                let words_w = words.width();
                scene::draw_layout(
                    scene_out,
                    root,
                    &words,
                    at.x + at.w - words_w,
                    ly,
                    Some(words_ink.multiply_alpha(alpha)),
                );
                let track = Rect::new(
                    at.x + 62.0,
                    y + (page::BAR_ROW_H - 4.0) * 0.5,
                    (at.w - 62.0 - words_w - 10.0).max(24.0),
                    4.0,
                );
                scene::fill(
                    scene_out,
                    root,
                    p.panel_border.multiply_alpha(alpha),
                    &scene::rrect(track.x, track.y, track.w, track.h, 2.0),
                );
                let fill_w = track.w * bar.left.clamp(0.0, 1.0);
                if fill_w > 0.0 {
                    scene::fill(
                        scene_out,
                        root,
                        if bar.low { p.notice_fg } else { p.text }.multiply_alpha(alpha),
                        &scene::rrect(track.x, track.y, fill_w, track.h, 2.0),
                    );
                }
            }
        }
        if row.editor
            && let (Some(field), Some((_, input))) =
                (self.laid.rename_field, self.renaming.as_mut())
        {
            let placeholder = koru_i18n::t(self.lang, Key::AgentAccountNamePlaceholder);
            input.draw(
                scene_out,
                root,
                &mut self.engine,
                field,
                InputStyle::inline(),
                Some(placeholder),
                true,
            );
        }
    }

    /// While an agent row is dragged: a line where it would land — the
    /// block drag's own drop indicator, two pixels in `drop_indicator`, at
    /// the target row's top edge moving up and its bottom edge moving down.
    fn draw_drop_line(&self, scene_out: &mut Scene, root: Affine) {
        let Some((from, to)) = self.agent_drag.filter(|(from, to)| from != to) else {
            return;
        };
        let Some(row) = self.laid.drag_rows.get(to) else {
            return;
        };
        let y = if to < from { row.y } else { row.y + row.h };
        let _line = inspect::scope(
            "Drop indicator",
            "part",
            root,
            scene::rect(row.x, y - 1.0, row.w, 2.0),
            |r| r.property("lands at", to, "view state"),
        );
        scene::fill(
            scene_out,
            root,
            theme::p().drop_indicator,
            &scene::rrect(row.x, y - 1.0, row.w, 2.0, 1.0),
        );
    }

    /// A draggable row's move handle — the editor's six-dot grip, shown, as
    /// a block's is, while the pointer is on the row, while the row has the
    /// keyboard and while it is dragged — and the focus ring of the row the
    /// keyboard is on.
    fn draw_row_drag(&mut self, scene_out: &mut Scene, root: Affine, row: &page::RowLaid) {
        let Some((n, grip)) = row.drag else {
            return;
        };
        let pointer = (self.pointer.0, self.pointer.1 + self.scroll);
        let on_row = row.rect.contains(pointer.0, pointer.1) && self.open.is_none();
        let focused = self.agent_focus_index() == Some(n);
        let dragged = self.agent_drag.is_some_and(|(from, _)| from == n);
        if focused && koru_draw::focus::shown() {
            scene::stroke(
                scene_out,
                root,
                theme::p().focus_ring,
                theme::BORDER_W * 2.0,
                &scene::rrect(
                    row.rect.x + 1.0,
                    row.rect.y + 1.0,
                    row.rect.w - 2.0,
                    row.rect.h - 2.0,
                    6.0,
                ),
            );
        }
        if !(on_row || focused || dragged) || self.availability.is_down() {
            return;
        }
        let name = self
            .agent_providers
            .get(n)
            .map(|agent| {
                koru_i18n::fill(
                    koru_i18n::t(self.lang, Key::SettingsAgentMoveHandle),
                    &[&agent.name],
                )
            })
            .unwrap_or_default();
        let _grip = inspect::scope(
            "Grip icon",
            "part",
            root,
            scene::rect(grip.x, grip.y, grip.w, grip.h),
            |r| {
                r.property("name", name.as_str(), "accessible name");
                r.property("drawn", "koru_draw::scene::grip_dots", "shared painter");
            },
        );
        let over_grip = pointer.0 < row.rect.x + CardRow::PAD_X && on_row;
        let color = if over_grip || dragged {
            theme::p().grip_active
        } else {
            theme::p().grip
        };
        scene::grip_dots(scene_out, root, grip, color);
    }

    fn draw_widget(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        widget: &Widget,
        hovered: Option<usize>,
        alpha: f32,
    ) {
        match widget {
            Widget::None => {}
            Widget::Segmented {
                control,
                labels,
                selected,
                first,
            } => {
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let hovered = hovered
                    .and_then(|h| h.checked_sub(*first))
                    .filter(|h| *h < labels.len());
                let dangerous = (0..labels.len()).find(|i| {
                    matches!(
                        self.laid.hits.get(first + i).map(|h| &h.target),
                        Some(Target::Action(Action::AgentPermission(
                            _,
                            koru_settings::AgentPermission::Yolo
                        )))
                    )
                });
                control.draw_highlighted(
                    scene_out,
                    root,
                    &mut self.engine,
                    &refs,
                    *selected,
                    hovered,
                    false,
                    alpha,
                    dangerous,
                    &self.search.value(),
                );
            }
            Widget::Dropdown {
                rect,
                value,
                face,
                hit,
                dropdown,
            } => {
                let dangerous = self.laid.dropdowns[*dropdown]
                    .options
                    .iter()
                    .any(|(_, option)| option.selected && option.dangerous);
                let query = self.search.value();
                let mut field = Dropdown::new(value)
                    .highlight(&query)
                    .dangerous(dangerous)
                    .open(self.open.as_ref().is_some_and(|o| o.index == *dropdown));
                if let Some(stack) = face {
                    field = field.in_face(stack);
                }
                field.draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    *rect,
                    hovered == Some(*hit),
                    alpha,
                );
            }
            Widget::Toggle { rect, on, hit } => {
                Toggle::new(*on).enabled(alpha >= 1.0).draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    *rect,
                    false,
                    hovered == Some(*hit),
                    false,
                );
            }
            Widget::Swatches {
                rects,
                colors,
                selected,
                first,
                colorful_first,
                custom,
            } => {
                if let Some(at) = rects.first() {
                    let row = koru_ui::ColorPickerRow::new(colors)
                        .selected(*selected)
                        .hovered(
                            hovered
                                .and_then(|hit| hit.checked_sub(*first))
                                .filter(|index| *index < rects.len()),
                        )
                        .alpha(alpha);
                    let rect = Rect::new(at.x, at.y, row.width(), row.height());
                    row.draw(scene_out, root, &mut self.engine, rect);
                    if *colorful_first {
                        const MARK: f32 = 16.0;
                        let x = at.x + (at.w - MARK) * 0.5;
                        let y = at.y + (at.h - MARK) * 0.5;
                        if alpha < 1.0 {
                            let clip = scene::rrect(at.x, at.y, at.w, at.h, 6.0);
                            scene::fade_layer(scene_out, root, alpha, &clip);
                            koru_ui::logo::KoruLogo::new(MARK)
                                .colorful()
                                .draw(scene_out, root, x, y);
                            scene_out.pop_layer();
                        } else {
                            koru_ui::logo::KoruLogo::new(MARK)
                                .colorful()
                                .draw(scene_out, root, x, y);
                        }
                    }
                    if let Some(custom) = custom {
                        Swatch::draw_custom(
                            scene_out,
                            root,
                            &mut self.engine,
                            custom.rect,
                            custom.active,
                            custom.selected,
                            hovered == Some(custom.hit),
                            false,
                            alpha,
                        );
                    }
                }
            }
            Widget::Link { rect, label, hit } => {
                koru_ui::text_paragraph::KoruTextParagraph::new(
                    label,
                    theme::role::meta(),
                    "theme::role::meta() — a link",
                    if hovered == Some(*hit) {
                        theme::p().text
                    } else {
                        theme::p().accent
                    }
                    .multiply_alpha(alpha),
                )
                .highlight(&self.search.value())
                .draw(scene_out, root, &mut self.engine, *rect);
            }
            Widget::Button {
                rect,
                label,
                style,
                icon,
                hit,
            } => {
                ActionButton {
                    label,
                    style: *style,
                    trailing_icon: *icon,
                }
                .draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    *rect,
                    hovered == Some(*hit),
                );
            }
            Widget::Stepper {
                control,
                value,
                less,
                more,
            } => {
                let step = match hovered {
                    Some(h) if Some(h) == *less => Some(Step::Less),
                    Some(h) if Some(h) == *more => Some(Step::More),
                    _ => None,
                };
                control.draw(
                    scene_out,
                    root,
                    &mut self.engine,
                    value,
                    less.is_some(),
                    more.is_some(),
                    step,
                    alpha,
                );
            }
            Widget::Pair(first, second) => {
                self.draw_widget(scene_out, root, first, hovered, alpha);
                self.draw_widget(scene_out, root, second, hovered, alpha);
            }
            Widget::Chips(chips) => {
                for laid in chips {
                    let slot = if laid.mark.is_some() {
                        page::CHIP_MARK_SLOT
                    } else {
                        0.0
                    };
                    let chip = koru_ui::Chip::new(&laid.label, laid.selected).leading(slot);
                    chip.draw(
                        scene_out,
                        root,
                        &mut self.engine,
                        laid.rect,
                        hovered == Some(laid.hit),
                        false,
                    );
                    if let Some(key) = &laid.mark {
                        let lead = chip.leading_rect(laid.rect);
                        let size = page::CHIP_MARK_SIZE;
                        let at = Rect::new(lead.x, lead.y + (lead.h - size) * 0.5, size, size);
                        draw_mark(scene_out, root, &mut self.engine, at, key, alpha);
                    }
                }
            }
        }
    }

    /// Draw the host-owned rows with the same clip and scroll transform as
    /// the shared rows. Call after [`draw`](Self::draw), which refreshes the
    /// slot. Nothing is drawn unless the Reminders page is showing.
    pub fn draw_host_section(
        &self,
        scene_out: &mut Scene,
        root: Affine,
        draw: impl FnOnce(&mut Scene, Affine, Rect),
    ) {
        let Some(slot) = self.laid.host.filter(|slot| slot.h > 0.0) else {
            return;
        };
        let area = self.page_area();
        scene_out.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rect(area.x, area.y, area.w, area.h),
        );
        let content_root = root * Affine::translate((0.0, -(self.scroll as f64)));
        draw(scene_out, content_root, slot);
        scene_out.pop_layer();
    }

    fn draw_scrollbar(
        &self,
        scene_out: &mut Scene,
        root: Affine,
        vw: f32,
        vh: f32,
        bottom: f32,
        max_scroll: f32,
    ) {
        let thumb_h = (vh * vh / bottom).max(theme::SCROLLBAR_MIN_THUMB).min(vh);
        let travel = (vh - thumb_h).max(0.0);
        let thumb_top = travel * (self.scroll / max_scroll);
        let gutter_x = (vw - theme::SCROLLBAR_EDGE_CLEAR - theme::SCROLLBAR_GUTTER_W).max(0.0);
        let gutter_w = theme::SCROLLBAR_GUTTER_W.min(vw - gutter_x).max(0.0);
        let over = self.pointer.0 >= gutter_x
            && self.pointer.0 <= gutter_x + gutter_w
            && self.pointer.1 >= 0.0
            && self.pointer.1 <= vh;
        let tw = theme::SCROLLBAR_W.min(gutter_w);
        let tx = gutter_x + gutter_w - tw;
        // Shown while the pointer moves over the page.
        koru_draw::scrollbar::draw_thumb_over(
            scene_out,
            root,
            koru_draw::geometry::Rect::new(0.0, 0.0, vw, vh),
            koru_draw::geometry::Rect::new(tx, thumb_top, tw, thumb_h),
            over,
        );
    }
}

/// What a theme tile shows: a sliver of that theme's page and ink, from the
/// real palettes rather than a drawing of them.
/// An agent's brand mark in the square `at` — before an agent row's name, or
/// in a *Default agent* chip: the agent's own mark where it has one, the
/// robot otherwise — the mark the chat's rail and the terminal's Agents menu
/// draw for the same key.
fn draw_mark(
    canvas: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    at: Rect,
    key: &str,
    alpha: f32,
) {
    let color = theme::p().text.multiply_alpha(alpha);
    let size = at.w;
    match koru_draw::brand::for_profile(key)
        .unwrap_or(koru_draw::brand::ProfileMark::Glyph(icons::ROBOT))
    {
        koru_draw::brand::ProfileMark::Brand(icon) => {
            scene::draw_brand_icon(canvas, root, at, color, icon)
        }
        koru_draw::brand::ProfileMark::Glyph(glyph) => {
            let layout = engine.icon_layout(glyph, size);
            scene::draw_layout(
                canvas,
                root,
                &layout,
                at.x + (at.w - layout.width()) * 0.5,
                at.y + (at.h - layout.height()) * 0.5,
                Some(color),
            );
        }
    }
}

fn paint_theme_preview(canvas: &mut Scene, root: Affine, area: Rect, preview: TilePreview) {
    let sheet = |canvas: &mut Scene, rect: Rect, palette: &theme::Palette| {
        scene::fill(
            canvas,
            root,
            palette.bg,
            &scene::rect(rect.x, rect.y, rect.w, rect.h),
        );
        let bar = |canvas: &mut Scene, y: f32, w: f32, color: Color| {
            scene::fill(
                canvas,
                root,
                color,
                &scene::rrect(rect.x + 14.0, rect.y + y, w, 6.0, 3.0),
            );
        };
        bar(
            canvas,
            16.0,
            rect.w * 0.55,
            palette.text.multiply_alpha(0.35),
        );
        bar(
            canvas,
            29.0,
            rect.w * 0.7,
            palette.text_dim.multiply_alpha(0.3),
        );
        bar(
            canvas,
            42.0,
            rect.w * 0.4,
            palette.accent.multiply_alpha(0.6),
        );
    };
    match preview {
        TilePreview::Light => sheet(canvas, area, &theme::LIGHT),
        TilePreview::Dark => sheet(canvas, area, &theme::DARK),
        TilePreview::System => {
            let half = area.w * 0.5;
            sheet(
                canvas,
                Rect::new(area.x, area.y, half, area.h),
                &theme::LIGHT,
            );
            sheet(
                canvas,
                Rect::new(area.x + half, area.y, area.w - half, area.h),
                &theme::DARK,
            );
        }
    }
}

// ------------------------------------------------------------------ presses

impl SettingsSurface {
    /// Do what a control says. The action is read out of the layout the press
    /// was tested against, so a control cannot do something other than what it
    /// was drawn as.
    fn perform(&mut self, action: Action) {
        match action {
            Action::BotsCapacity(value) => {
                if value == Some(0) {
                    return;
                }
                if self.links.holds_global() {
                    self.patch_global(GlobalPatch {
                        bots_session_capacity: value
                            .map_or(koru_settings::Field::Clear, koru_settings::Field::Set),
                        ..GlobalPatch::default()
                    });
                } else {
                    self.global.bots_session_capacity = value;
                    self.requests.push(Request::SetBotsCapacity(value));
                }
            }
            Action::ShowPage(page) => {
                self.clear_search();
                self.show_page(page);
                self.relayout();
            }

            Action::Theme(choice) => theme::set_theme_preference(theme_preference(choice)),
            Action::CaretColor(choice) => theme::set_caret_color(caret_color(choice)),
            Action::CaretWidth(choice) => theme::set_caret_width(caret_width(choice)),
            Action::CaretHeight(choice) => theme::set_caret_height(caret_height(choice)),
            Action::ViewMode(choice) => {
                let mode = view_mode(choice);
                self.view_mode = mode;
                // Live: a document opened now picks this up, before the next save.
                theme::set_default_view_mode(mode);
            }
            Action::CanvasBackground(color) => {
                self.requests.push(Request::SetCanvasBackground(color))
            }
            Action::ApplyLayoutToAll => {
                self.layout_applied = true;
                self.requests.push(Request::ApplyLayoutToAllDocuments);
            }
            Action::PreviewSampleDocument => self.requests.push(Request::OpenSampleDocument),
            Action::Density(choice) => theme::set_density(density(choice)),
            Action::ScrollSpeed(choice) => theme::set_wheel_speed(choice.factor()),
            Action::IconPack(choice) => {
                icons::set_icon_pack(icons::IconPack::parse(choice.token()))
            }
            Action::WorkspaceTabs(per_workspace) => theme::set_tabs_per_workspace(per_workspace),
            Action::PinnedShowTitle(show) => {
                self.pinned_show_title = show;
                self.requests.push(Request::SetPinnedShowTitle(show));
            }
            Action::Font(role, family) => role.set(family),
            Action::DocTextSize(px) => theme::set_doc_text_size(Some(px)),
            Action::AppTextSize(px) => theme::set_app_text_size(Some(px)),
            Action::LogoColor(dark, rgb) => theme::set_logo_color(dark, rgb),
            Action::BaseColor(dark, rgb) => theme::set_base_color(dark, rgb),
            Action::AccentColor(dark, rgb) => theme::set_accent_color(dark, rgb),
            Action::FontSetting(role, setting) => theme::set_font_setting(role.slot(), setting),
            Action::MoreFonts(role) => self.requests.push(Request::MoreFonts(role)),
            Action::TextRendering(settings) => koru_draw::text_rendering::set(settings),
            Action::TextAntialiasing(aa) => {
                koru_draw::text_rendering::set(koru_settings::TextRendering {
                    antialiasing: aa,
                    ..koru_draw::text_rendering::saved()
                })
            }
            Action::TextOffset(value) => {
                koru_draw::text_rendering::set(koru_settings::TextRendering {
                    offset: value,
                    ..koru_draw::text_rendering::saved()
                })
            }
            Action::TextGamma(value) => {
                koru_draw::text_rendering::set(koru_settings::TextRendering {
                    gamma: value,
                    ..koru_draw::text_rendering::saved()
                })
            }
            Action::TextCutoff(value) => {
                koru_draw::text_rendering::set(koru_settings::TextRendering {
                    cutoff: value,
                    ..koru_draw::text_rendering::saved()
                })
            }
            Action::HeadingWeight(weight) => theme::set_heading_weight(weight),
            Action::ZoomIn => self.requests.push(Request::ZoomIn),
            Action::ZoomOut => self.requests.push(Request::ZoomOut),
            Action::VoiceLanguage(language) => {
                self.voice_language = language.clone();
                self.requests.push(Request::SetVoiceLanguage(language));
            }
            Action::VoiceInput(input) => {
                self.voice_input = input.clone();
                self.requests.push(Request::SetVoiceInput(input));
            }
            Action::VoiceTier(tier) => {
                self.voice_tier = tier;
                self.requests.push(Request::SetVoiceTier(tier));
            }
            Action::VoiceGesture(gesture) => {
                self.voice_gesture = gesture;
                self.requests.push(Request::SetVoiceGesture(gesture));
            }
            Action::SpellcheckEnabled(on) => {
                self.spelling_enabled = on;
                self.requests.push(Request::SetSpellcheckEnabled(on));
            }
            Action::SpellcheckLanguage(language) => {
                self.spelling_language = language.clone();
                self.requests.push(Request::SetSpellcheckLanguage(language));
            }
            Action::LinkPreviews(on) => {
                self.link_previews = on;
                self.requests.push(Request::SetLinkPreviews(on));
            }
            Action::ClearPersonalDictionary => self.requests.push(Request::ClearPersonalDictionary),
            Action::DownloadDictionary => self.requests.push(Request::DownloadDictionary),
            Action::ReaderTurnOn => self.requests.push(Request::TurnOnReader),
            Action::ReaderStop => self.requests.push(Request::StopReaderInstall),
            Action::ReaderTurnOff => self.requests.push(Request::TurnOffReader),
            Action::ReaderRemove => self.requests.push(Request::RemoveReader),
            Action::ShowReaderItem(key) => self.requests.push(Request::ShowReaderItem(key)),
            Action::ReaderReadAgain(key) => self.requests.push(Request::ReadReaderItemAgain(key)),
            Action::ReaderReadAll(key) => self.requests.push(Request::ReadAllReaderPages(key)),
            Action::VoiceModels => self.requests.push(if self.voice.model_removes {
                Request::RemoveVoiceModels
            } else {
                Request::InstallVoiceModels
            }),
            Action::RevokeVoiceConsent => self.requests.push(Request::RevokeVoiceConsent),
            Action::Renderer(token) => self.requests.push(Request::SetRenderer(token)),
            Action::CloseBehavior(choice) => {
                if choice != self.close_behavior {
                    self.close_behavior = choice;
                    self.requests.push(Request::SetCloseBehavior(choice));
                }
            }
            Action::StartOnLogin(value) => self.patch_global(GlobalPatch {
                start_on_login: Some(value),
                ..GlobalPatch::default()
            }),
            // **The first time, the Agent is also started at sign-in**, where
            // it may be: a chord that stops answering after a restart is a
            // switch that looks on and is not. Afterwards that is the System
            // page's switch alone.
            Action::GlobalDictation(on) => {
                let first = self.global.global_dictation_enabled.is_none();
                let starts = self
                    .other_apps
                    .as_ref()
                    .is_some_and(|apps| apps.start_on_login);
                self.patch_global(GlobalPatch {
                    global_dictation_enabled: Some(on),
                    start_on_login: (on && first && starts).then_some(true),
                    ..GlobalPatch::default()
                });
            }
            Action::GlobalDictationShortcut(chord) => {
                if chord != self.global.global_dictation_shortcut {
                    // The Agent says nothing about a chord it already holds.
                    self.shortcut_awaited = self
                        .other_apps
                        .as_ref()
                        .and_then(|apps| apps.shortcut.as_deref())
                        != Some(chord.as_str());
                    self.patch_global(GlobalPatch {
                        global_dictation_shortcut: Some(chord),
                        ..GlobalPatch::default()
                    });
                }
            }
            // The switch moves at once and the host performs the write off
            // the event loop; the host's next reading of the record puts it
            // back if the write did not land.
            Action::TelemetryConsent(on) => {
                self.telemetry = Some(on);
                self.requests.push(Request::SetTelemetryConsent(on));
            }
            // The switch is a file every Koru process looks for; the host
            // writes it and pushes back what it finds.
            Action::Profiling(on) => {
                self.profiling = Some(on);
                self.requests.push(Request::SetProfiling(on));
            }
            // As above: the host writes the file and pushes what it finds.
            Action::AppMenuEntry(on) => {
                self.app_menu = Some(on);
                self.requests.push(Request::SetAppMenuEntry(on));
            }
            Action::TerminalTheme(choice) => self.patch_terminal(TerminalPatch {
                theme: Some(choice),
                ..TerminalPatch::default()
            }),
            Action::TerminalFont(family) => self.patch_terminal(TerminalPatch {
                font: Some(FontSetting::Chosen(family)),
                ..TerminalPatch::default()
            }),
            Action::TerminalZoom(factor) => self.patch_terminal(TerminalPatch {
                zoom: Some(factor),
                ..TerminalPatch::default()
            }),
            Action::TerminalCursorColor(choice) => self.patch_terminal(TerminalPatch {
                cursor_color: Some(choice),
                ..TerminalPatch::default()
            }),
            Action::TerminalCursorWidth(choice) => self.patch_terminal(TerminalPatch {
                cursor_width: Some(choice),
                ..TerminalPatch::default()
            }),
            Action::TerminalCursorHeight(choice) => self.patch_terminal(TerminalPatch {
                cursor_height: Some(choice),
                ..TerminalPatch::default()
            }),
            Action::TerminalCursorBlink(choice) => self.patch_terminal(TerminalPatch {
                cursor_blink: Some(choice),
                ..TerminalPatch::default()
            }),
            // One patch, two fields: the switch is the two of them.
            Action::TerminalMatchCaret(true) => self.patch_terminal(TerminalPatch {
                cursor_width: Some(TerminalCursorWidth::Application),
                cursor_height: Some(TerminalCursorHeight::Application),
                ..TerminalPatch::default()
            }),
            Action::TerminalMatchCaret(false) => {
                let (width, height) = terminal::caret_now();
                self.patch_terminal(TerminalPatch {
                    cursor_width: Some(width),
                    cursor_height: Some(height),
                    ..TerminalPatch::default()
                })
            }
            Action::TerminalDefaultShell(shell) => self.patch_terminal(TerminalPatch {
                default_shell: match shell {
                    Some(key) => koru_settings::Field::Set(key),
                    None => koru_settings::Field::Clear,
                },
                ..TerminalPatch::default()
            }),
            // The switch moves at once; the host stores the list and hides
            // the agent everywhere, and hands the rows back.
            Action::AgentEnabled(key, on) => {
                if let Some(row) = self.agent_providers.iter_mut().find(|row| row.key == key) {
                    row.on = on;
                }
                self.requests.push(Request::SetAgentEnabled { key, on });
            }
            Action::RestoreAgentDefaults => {
                for row in &mut self.agent_providers {
                    row.on = true;
                }
                // Both permissions on Manual, and Auto for the agent.
                self.agent_defaults = AgentDefaults::default();
                self.requests.push(Request::RestoreAgentDefaults);
            }
            Action::RefreshAgentStatus => self.requests.push(Request::RefreshAgentStatus),
            Action::AgentGuide(url) => self.requests.push(Request::OpenAgentGuide(url)),
            Action::InstallAgent(key) => self.requests.push(Request::InstallAgent(key)),
            Action::UpdateAgent(key) => self.requests.push(Request::UpdateAgent(key)),
            Action::SignInAgent(key) => self.requests.push(Request::SignInAgent(key)),
            Action::OpenAgentSignIn(key) => self.requests.push(Request::OpenAgentSignIn(key)),
            Action::CancelAgentSignIn(key) => self.requests.push(Request::CancelAgentSignIn(key)),
            Action::UseAgentAccount(key, account) => self
                .requests
                .push(Request::UseAgentAccount { key, account }),
            Action::AddAgentAccount(key) => self.requests.push(Request::AddAgentAccount(key)),
            Action::SignInAgentAccount(id) => self.requests.push(Request::SignInAgentAccount(id)),
            Action::RemoveAgentAccount(id) => self.requests.push(Request::RemoveAgentAccount(id)),
            Action::ToggleAgentAccounts(key) => {
                self.accounts_open = match self.accounts_open.take() {
                    Some(open) if open == key => None,
                    _ => Some(key),
                };
                self.relayout();
            }
            Action::RenameAgentAccount(id) => {
                let current = self
                    .agent_accounts
                    .iter()
                    .flat_map(|agent| agent.rows.iter().map(move |row| (agent.key.as_str(), row)))
                    .find(|(key, row)| {
                        row.id.as_deref() == Some(id.as_str())
                            || (row.id.is_none() && id.strip_prefix("default:") == Some(*key))
                    })
                    .map(|(_, row)| row.label.clone())
                    .unwrap_or_default();
                let mut field = TextInput::new(&mut self.engine, theme::role::row());
                field.set_text(&mut self.engine, &current);
                field.select_all(&mut self.engine);
                self.search_focused = false;
                self.renaming = Some((id, field));
                self.relayout();
            }
            Action::OpenAccountSignIn(id) => self.requests.push(Request::OpenAccountSignIn(id)),
            Action::RemoveDefaultLogin(key) => self.requests.push(Request::RemoveDefaultLogin(key)),
            Action::ShowDefaultLogin(key) => self.requests.push(Request::ShowDefaultLogin(key)),
            Action::AgentAccountColor(id, color) => {
                // The tile takes it at once; the host stores it.
                for row in self
                    .agent_accounts
                    .iter_mut()
                    .flat_map(|agent| agent.rows.iter_mut())
                    .filter(|row| row.id.as_deref() == Some(id.as_str()))
                {
                    row.color = Some(color.to_owned());
                }
                self.requests.push(Request::SetAgentAccountColor {
                    id,
                    color: color.to_owned(),
                });
                self.relayout();
            }
            Action::CancelAccountSignIn(id) => self.requests.push(Request::CancelAccountSignIn(id)),
            // The control moves at once; the host stores it and hands every
            // chat surface the new default.
            Action::AgentPermission(other, permission) => {
                let current = if other {
                    &mut self.agent_defaults.permission_other
                } else {
                    &mut self.agent_defaults.permission
                };
                if *current != permission {
                    *current = permission;
                    self.requests
                        .push(Request::SetAgentPermission { other, permission });
                }
            }
            Action::DefaultAgent(agent) => {
                if self.agent_defaults.agent != agent {
                    self.agent_defaults.agent = agent.clone();
                    // The host says again whether the new choice can be had.
                    self.agent_defaults.agent_note = None;
                    self.requests.push(Request::SetDefaultAgent(agent));
                }
            }
        }
    }

    /// **Applied here, sent at once.** The mirror moves before the patch goes
    /// out so the control answers the press immediately; the authority's reply
    /// then replaces it, which is what makes a refusal reconcile rather than
    /// compound.
    ///
    /// **A host that holds the Global link saves it.** Two writers of one
    /// section in one process would race, so a surface without the link hands
    /// the patch over; without this a press would move the control and save
    /// nothing.
    fn patch_global(&mut self, patch: GlobalPatch) {
        patch.clone().apply(&mut self.global);
        if self.links.holds_global() {
            self.links.save_global(patch);
        } else {
            self.requests.push(Request::SaveGlobal(Box::new(patch)));
        }
        self.notice = None;
    }

    fn patch_terminal(&mut self, patch: TerminalPatch) {
        patch.clone().apply(&mut self.terminal);
        self.links.save_terminal(patch);
        self.notice = None;
    }

    /// **Did what came back match what was asked for?**
    ///
    /// Only the fields this surface itself patched are compared, and only while
    /// one of them is outstanding — a field this surface never named moving is
    /// another window's change arriving, which is convergence rather than
    /// refusal.
    fn reconcile_global(&mut self, arriving: &GlobalSettings) {
        let Some(outstanding) = self.links.take_outstanding_global() else {
            return;
        };
        if (outstanding.start_on_login.is_some()
            && arriving.start_on_login != self.global.start_on_login)
            || (outstanding.global_dictation_enabled.is_some()
                && arriving.global_dictation_enabled != self.global.global_dictation_enabled)
            || (outstanding.global_dictation_shortcut.is_some()
                && arriving.global_dictation_shortcut != self.global.global_dictation_shortcut)
            || (!outstanding.bots_session_capacity.is_unchanged()
                && arriving.bots_session_capacity != self.global.bots_session_capacity)
        {
            self.notice = Some(self.not_saved());
        }
    }

    fn reconcile_terminal(&mut self, arriving: &TerminalSettings) {
        let Some(outstanding) = self.links.take_outstanding_terminal() else {
            return;
        };
        let mut wanted = self.terminal.clone();
        outstanding.apply(&mut wanted);
        if *arriving != wanted {
            self.notice = Some(self.not_saved());
        }
    }

    fn not_saved(&self) -> Notice {
        Notice {
            text: koru_i18n::t(self.lang, Key::SettingsNotSaved).to_owned(),
            at: std::time::Instant::now(),
        }
    }
}

// ------------------------------------------------- the two vocabularies meet

/// The registry's token for a theme, as `koru-draw`'s live global spells it.
///
/// Both sides parse by token, and `koru_settings`' doc comment says the tokens
/// are `koru_draw::theme`'s — so a round trip through the token is the one
/// conversion that cannot drift when either enum grows.
fn theme_preference(choice: ThemeChoice) -> theme::ThemePreference {
    theme::ThemePreference::parse(choice.token())
}

fn theme_choice(preference: theme::ThemePreference) -> ThemeChoice {
    ThemeChoice::parse(preference.key())
}

fn caret_color(choice: CaretColorChoice) -> theme::CaretColor {
    theme::CaretColor::parse(choice.token())
}

fn caret_color_choice(color: theme::CaretColor) -> CaretColorChoice {
    CaretColorChoice::parse(color.key())
}

fn caret_width(choice: CaretWidthChoice) -> theme::CaretWidth {
    theme::CaretWidth::parse(choice.token())
}

fn caret_height(choice: CaretHeightChoice) -> theme::CaretHeight {
    theme::CaretHeight::parse(choice.token())
}

fn density(choice: DensityChoice) -> theme::Density {
    theme::Density::parse(choice.token())
}

fn view_mode(choice: ViewModeChoice) -> theme::ViewMode {
    match choice {
        ViewModeChoice::Page => theme::ViewMode::Page,
        ViewModeChoice::Narrow => theme::ViewMode::Narrow,
        ViewModeChoice::Full => theme::ViewMode::Full,
    }
}

fn view_mode_choice(mode: theme::ViewMode) -> ViewModeChoice {
    match mode {
        theme::ViewMode::Page => ViewModeChoice::Page,
        theme::ViewMode::Narrow => ViewModeChoice::Narrow,
        theme::ViewMode::Full => ViewModeChoice::Full,
    }
}

/// `Action` is not `Clone` — it carries owned device names — so the one place
/// that needs a copy names the cost rather than deriving it everywhere.
fn clone_action(action: &Action) -> Action {
    match action {
        Action::BotsCapacity(value) => Action::BotsCapacity(*value),
        Action::ShowPage(page) => Action::ShowPage(*page),
        Action::Theme(v) => Action::Theme(*v),
        Action::CaretColor(v) => Action::CaretColor(*v),
        Action::CaretWidth(v) => Action::CaretWidth(*v),
        Action::CaretHeight(v) => Action::CaretHeight(*v),
        Action::ViewMode(v) => Action::ViewMode(*v),
        Action::CanvasBackground(color) => Action::CanvasBackground(*color),
        Action::ApplyLayoutToAll => Action::ApplyLayoutToAll,
        Action::Density(v) => Action::Density(*v),
        Action::ScrollSpeed(v) => Action::ScrollSpeed(*v),
        Action::IconPack(v) => Action::IconPack(*v),
        Action::PinnedShowTitle(v) => Action::PinnedShowTitle(*v),
        Action::WorkspaceTabs(v) => Action::WorkspaceTabs(*v),
        Action::Font(role, family) => Action::Font(*role, *family),
        Action::DocTextSize(px) => Action::DocTextSize(*px),
        Action::AppTextSize(px) => Action::AppTextSize(*px),
        Action::LogoColor(dark, rgb) => Action::LogoColor(*dark, *rgb),
        Action::BaseColor(dark, rgb) => Action::BaseColor(*dark, *rgb),
        Action::AccentColor(dark, rgb) => Action::AccentColor(*dark, *rgb),
        Action::FontSetting(role, setting) => Action::FontSetting(*role, setting.clone()),
        Action::MoreFonts(role) => Action::MoreFonts(*role),
        Action::TextRendering(settings) => Action::TextRendering(*settings),
        Action::TextAntialiasing(value) => Action::TextAntialiasing(*value),
        Action::TextOffset(value) => Action::TextOffset(*value),
        Action::TextGamma(value) => Action::TextGamma(*value),
        Action::TextCutoff(value) => Action::TextCutoff(*value),
        Action::HeadingWeight(weight) => Action::HeadingWeight(*weight),
        Action::ZoomIn => Action::ZoomIn,
        Action::ZoomOut => Action::ZoomOut,
        Action::VoiceLanguage(v) => Action::VoiceLanguage(v.clone()),
        Action::VoiceInput(v) => Action::VoiceInput(v.clone()),
        Action::VoiceTier(v) => Action::VoiceTier(*v),
        Action::VoiceGesture(v) => Action::VoiceGesture(*v),
        Action::GlobalDictation(v) => Action::GlobalDictation(*v),
        Action::GlobalDictationShortcut(v) => Action::GlobalDictationShortcut(v.clone()),
        Action::SpellcheckEnabled(v) => Action::SpellcheckEnabled(*v),
        Action::SpellcheckLanguage(v) => Action::SpellcheckLanguage(v.clone()),
        Action::LinkPreviews(v) => Action::LinkPreviews(*v),
        Action::ClearPersonalDictionary => Action::ClearPersonalDictionary,
        Action::DownloadDictionary => Action::DownloadDictionary,
        Action::ReaderTurnOn => Action::ReaderTurnOn,
        Action::ReaderStop => Action::ReaderStop,
        Action::ReaderTurnOff => Action::ReaderTurnOff,
        Action::ReaderRemove => Action::ReaderRemove,
        Action::ShowReaderItem(key) => Action::ShowReaderItem(key.clone()),
        Action::ReaderReadAgain(key) => Action::ReaderReadAgain(key.clone()),
        Action::ReaderReadAll(key) => Action::ReaderReadAll(key.clone()),
        Action::VoiceModels => Action::VoiceModels,
        Action::RevokeVoiceConsent => Action::RevokeVoiceConsent,
        Action::Renderer(v) => Action::Renderer(v.clone()),
        Action::CloseBehavior(v) => Action::CloseBehavior(*v),
        Action::StartOnLogin(v) => Action::StartOnLogin(*v),
        Action::TelemetryConsent(v) => Action::TelemetryConsent(*v),
        Action::Profiling(v) => Action::Profiling(*v),
        Action::AppMenuEntry(v) => Action::AppMenuEntry(*v),
        Action::PreviewSampleDocument => Action::PreviewSampleDocument,
        Action::TerminalTheme(v) => Action::TerminalTheme(*v),
        Action::TerminalFont(v) => Action::TerminalFont(*v),
        Action::TerminalZoom(v) => Action::TerminalZoom(*v),
        Action::TerminalCursorColor(v) => Action::TerminalCursorColor(*v),
        Action::TerminalCursorWidth(v) => Action::TerminalCursorWidth(*v),
        Action::TerminalCursorHeight(v) => Action::TerminalCursorHeight(*v),
        Action::TerminalCursorBlink(v) => Action::TerminalCursorBlink(*v),
        Action::TerminalMatchCaret(v) => Action::TerminalMatchCaret(*v),
        Action::TerminalDefaultShell(v) => Action::TerminalDefaultShell(v.clone()),
        Action::AgentEnabled(key, on) => Action::AgentEnabled(key.clone(), *on),
        Action::RestoreAgentDefaults => Action::RestoreAgentDefaults,
        Action::RefreshAgentStatus => Action::RefreshAgentStatus,
        Action::AgentGuide(url) => Action::AgentGuide(url),
        Action::InstallAgent(key) => Action::InstallAgent(key.clone()),
        Action::UpdateAgent(key) => Action::UpdateAgent(key.clone()),
        Action::SignInAgent(key) => Action::SignInAgent(key.clone()),
        Action::OpenAgentSignIn(key) => Action::OpenAgentSignIn(key.clone()),
        Action::CancelAgentSignIn(key) => Action::CancelAgentSignIn(key.clone()),
        Action::UseAgentAccount(key, account) => {
            Action::UseAgentAccount(key.clone(), account.clone())
        }
        Action::AddAgentAccount(key) => Action::AddAgentAccount(key.clone()),
        Action::SignInAgentAccount(id) => Action::SignInAgentAccount(id.clone()),
        Action::RemoveAgentAccount(id) => Action::RemoveAgentAccount(id.clone()),
        Action::ToggleAgentAccounts(key) => Action::ToggleAgentAccounts(key.clone()),
        Action::RenameAgentAccount(id) => Action::RenameAgentAccount(id.clone()),
        Action::OpenAccountSignIn(id) => Action::OpenAccountSignIn(id.clone()),
        Action::RemoveDefaultLogin(key) => Action::RemoveDefaultLogin(key.clone()),
        Action::ShowDefaultLogin(key) => Action::ShowDefaultLogin(key.clone()),
        Action::AgentAccountColor(id, color) => Action::AgentAccountColor(id.clone(), color),
        Action::CancelAccountSignIn(id) => Action::CancelAccountSignIn(id.clone()),
        Action::AgentPermission(other, permission) => Action::AgentPermission(*other, *permission),
        Action::DefaultAgent(agent) => Action::DefaultAgent(agent.clone()),
    }
}

/// The canvas swatch's colour. `None` follows the theme canvas, which is what
/// *Auto* means and is why the swatch is a colour rather than a word.
fn canvas_swatch_color(rgba: Option<[u8; 4]>) -> Color {
    match rgba {
        Some([r, g, b, a]) => Color::from_rgba8(r, g, b, a),
        None => theme::p().canvas,
    }
}
