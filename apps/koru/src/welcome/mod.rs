// SPDX-License-Identifier: MPL-2.0

//! The Welcome tab: one page that greets the owner, offers the first five
//! minutes of Koru as a checklist, and points at what comes after.
//!
//! **Not an editor.** It has no `Body` and no `ViewState`, which is precisely
//! why `TabView` implements only [`View`] while [`Leaf`](crate::leaf::Leaf)
//! implements both — see the note on `Leaf` for why the two are separate enums.
//!
//! ## One page, not two
//!
//! Until the First Run redesign this view had two modes: an ordinary Welcome
//! (brand, Pinned, Recent with *Clear*, import chips, *Getting around*) and a
//! "first minutes" checklist shown once after onboarding. Every Welcome tab is
//! now the checklist page. The recents moved to **+ → Documents** (with
//! *Clear recents* at the bottom), pins live on the tab strip, and the import
//! chips and the *Getting around* hints became rows of the checklist.
//!
//! ## Where things are
//!
//! - [`rows`] — the stable row ids, which rows are counted, which tick.
//! - [`layout`] — every rectangle, measured before anything is drawn. Drawing
//!   and hit-testing both read the one [`layout::Layout`], so a control can
//!   never be pressable somewhere other than where it is painted.
//! - [`draw`] — painting, every element inside a named inspector scope.
//! - [`hints`] — the *Learn your way around* lines, from `koru_keys` (the
//!   row is off the page for now), and the chord beside the first row.
//! - [`mcp`] — the command an MCP host runs to reach this installation.
//! - [`build`] — the build stamp and channel copy the update surface uses.
//!
//! The view never performs an effect. It raises [`WelcomeWant`]s and newly
//! ticked rows, and the container drains both: the wants become the existing
//! commands (new tab, import, Settings, Link another device, …) and the
//! ticks are written machine-wide to the Store's `store_state` table.
//!
//! **A card never folds.** Each counted card keeps its *n of m done* and
//! stays open when it reaches *m of m*; there is no *Show* / *Hide*.

use std::collections::BTreeSet;

use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::preview::{Preview, PreviewSlot};
use koru_draw::{ImageCache, theme};
use koru_ui::{ColorPopover, ColorPopoverMode, ColorPopoverOutcome, PopoverAlign};
use koru_workspace::Workspace;
use koru_workspace_host::View;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

mod build;
mod draw;
mod hints;
mod layout;
pub(crate) mod mcp;
mod rows;

pub(crate) use build::{DOWNLOAD_URL, build_stamp, channel_label, channel_note};
pub(crate) use rows::RowId;
use rows::Section;

// ------------------------------------------------------------------- copy
//
// English only this pass; translating the page is a named backlog item in
// `docs/product/INITIATIVES.md`. Every string the page draws is here.

const CUSTOMIZE_TITLE: &str = "Customize Koru";
const CUSTOMIZE_HINT: &str = "Pick the basics here; everything else is in Settings.";
const CUSTOMIZE_BUTTON: &str = "All settings\u{2026}";
/// The quick choices' line labels, in the order they are drawn.
const QUICK_THEME: &str = "Theme";
const QUICK_ACCENT: &str = "Accent";
const QUICK_LOGO: &str = "Logo";
const QUICK_FONT: &str = "Font";
const QUICK_SIZE: &str = "Size";
const QUICK_ICONS: &str = "Icons";

const FIRST_MINUTES_LABEL: &str = "Your first five minutes";
const DEVICES_LABEL: &str = "Connect your devices";
const AGENTS_LABEL: &str = "Set up your agents";
const BOTS_LABEL: &str = "Work with bots";

const CLOUD_TITLE: &str = "Sync with Koru Cloud";
const CLOUD_HINT: &str =
    "Create a free account \u{2014} 1 GB of storage, and your workspaces on every device.";
const CLOUD_BUTTON: &str = "Create free account";

const ASSISTANTS_TITLE: &str = "Access your workspace from Claude, ChatGPT, Grok and others";
const ASSISTANTS_BEFORE: &str = "Add Koru as a custom MCP connector, or ";
const ASSISTANTS_PLUGIN: &str = "download the plugin";
const ASSISTANTS_AFTER: &str =
    ". Needs Koru Cloud: an assistant reaches only the Cloud workspaces you approve.";
/// Koru's hosted MCP server: what a custom connector is pointed at.
pub(crate) const CLOUD_MCP_SERVER: &str = "https://mcp.koru.do/mcp";
/// The plugin's releases: the packaged plugin, and how each assistant installs it.
const PLUGIN_RELEASES_URL: &str = "https://github.com/koruworks/koru-plugin/releases/latest";

/// An assistant with a connectors page of its own to open. Any other client
/// takes [`CLOUD_MCP_SERVER`] by hand, or the plugin.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Assistant {
    Claude,
    ChatGpt,
    Grok,
}

impl Assistant {
    pub(crate) const ALL: [Self; 3] = [Self::Claude, Self::ChatGpt, Self::Grok];

    /// The product's own name, which is not translated.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
            Self::Grok => "Grok",
        }
    }

    /// Where a connector is added — the addresses koru.do/connect opens.
    /// Claude's takes the name and the server with it; the other two open
    /// their connectors page, where the copied address is pasted.
    pub(crate) const fn url(self) -> &'static str {
        match self {
            Self::Claude => {
                "https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=Koru&connectorUrl=https%3A%2F%2Fmcp.koru.do%2Fmcp"
            }
            Self::ChatGpt => "https://chatgpt.com/#settings/Connectors",
            Self::Grok => "https://grok.com/connectors",
        }
    }
}

const RUNTIMES_TITLE: &str = "Set up your agent runtimes";
const RUNTIMES_BEFORE: &str =
    "Koru runs coding agents such as Claude Code and Codex on this computer. ";
const RUNTIMES_LINK: &str = "Manage runtimes";

const FIRST_BOT_TITLE: &str = "Create your first bot";
const FIRST_BOT_HINT: &str = "A bot with a name and a job that helps you with day-to-day work.";
const FIRST_BOT_BUTTON: &str = "New bot\u{2026}";
const FURTHER_LABEL: &str = "When you're ready to go further";
/// `{n} of {m} done`.
const PROGRESS: &str = "{n} of {m} done";

const FIRST_DOCUMENT_TITLE: &str = "Make your first document";
const FIRST_DOCUMENT_BEFORE: &str = "Type it, or ";
const FIRST_DOCUMENT_MIC: &str = "set up your mic";
const FIRST_DOCUMENT_AFTER: &str = " and dictate it.";

const DOCUMENTS_TITLE: &str = "Bring your documents in";
const DOCUMENTS_HINT: &str = "Import from the app you use today.";

const FILES_TITLE: &str = "Bring your files in";
const FILES_HINT: &str = "Drop files or folders here — PDFs, images and more land in {workspace} as nodes you can link to.";
// **Where files come in is where reading them is offered.** The words say
// what it does and where it happens, never the acronym: reading is on this
// computer, and what it read travels only as the rest of the workspace
// does, when sync is on.
const FILES_READ_BEFORE: &str = " To search the text inside pictures and scanned PDFs, ";
const FILES_READ_LINK: &str = "turn on text recognition";
const FILES_READ_AFTER: &str =
    ". It runs on this computer; the text leaves it only if you sync the workspace.";
const FILES_BUTTON: &str = "Choose files\u{2026}";

const LEARN_TITLE: &str = "Learn your way around";
const LEARN_HINT: &str = "The handful of shortcuts that make Koru feel fast.";

const TASK_LIST_TITLE: &str = "Turn one document into a task list";

const REMINDER_TITLE: &str = "Set up a reminder";
const REMINDER_HINT: &str = "Nudge yourself about a task or a document, on your schedule.";

const FEEDBACK_TITLE: &str = "Let us know how it went";
const FEEDBACK_BEFORE: &str = "We love to hear from you — ";
const FEEDBACK_FORM: &str = "feedback form";
const FEEDBACK_OR: &str = " or ";
const FEEDBACK_EMAIL: &str = "email";
const FEEDBACK_AFTER: &str = ".";

const PHONE_TITLE: &str = "Phone";
const PHONE_HINT: &str = "Capture notes and photos on the go.";
const COMPUTER_TITLE: &str = "Another computer";
const COMPUTER_HINT: &str = "Keep this workspace in step across your machines.";
const WATCH_TITLE: &str = "Watch";
const WATCH_HINT: &str = "Reminders and quick task ticks on your wrist.";

const AI_TITLE: &str = "Set up your AI";
const AI_HINT: &str = "Pick a model and connect a key — Koru works fine without it.";
const MCP_TITLE: &str = "Access your Koru workspace via MCP";
const CLOUD_MCP_URL: &str = "https://mcp.koru.do/mcp";
const CLOUD_PRICING_URL: &str = "https://koru.do/pricing";
pub(crate) fn cloud_pricing_url() -> &'static str {
    CLOUD_PRICING_URL
}
pub(crate) fn plugin_releases_url() -> &'static str {
    PLUGIN_RELEASES_URL
}
const MCP_HINT: &str = "Let your coding agent read and write this workspace. Pick it, then run the command in a terminal.";
const MCP_COPY: &str = "Copy";
const AGENT_TITLE: &str = "Run an agent in a terminal";
const AGENT_HINT: &str = "Point a coding agent at your workspace from the command line.";
const AGENT_COMMAND: &str = "koru agent";
const APPS_TITLE: &str = "Write your own apps";
const APPS_HINT: &str =
    "Review the API documentation and browse community apps built for Koru on GitHub.";

/// Text lines one notch of the wheel moves.
///
/// **Three, which is what the document editor already does** (`scroll_by` in
/// `koru-editor`, `FONT_SIZE * LINE_HEIGHT * 3.0`) and what Windows itself
/// means by a wheel click.
const WHEEL_LINES: f32 = 3.0;

fn files_hint(workspace: &str) -> String {
    let named = if workspace.trim().is_empty() {
        "your workspace"
    } else {
        workspace
    };
    FILES_HINT.replace("{workspace}", named)
}

fn progress(done: usize, of: usize) -> String {
    PROGRESS
        .replace("{n}", &done.to_string())
        .replace("{m}", &of.to_string())
}

/// What the page asks the container to do. The view requests; it never
/// performs — each of these is an existing command the container already has.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WelcomeWant {
    /// *Make your first document* — a new tab with a page to type on, no name
    /// asked first.
    NewDocument,
    /// *set up your mic* — voice set-up: the model download, or "ready".
    VoiceSettings,
    /// *turn on text recognition* — Settings, scrolled to that section.
    ReaderSettings,
    TerminalSettings,
    SubscribeCloud,
    /// One import format's chip, by the format registry's stable id.
    Import(&'static str),
    /// *Choose files…* — the file picker behind `PaneRequest::ImportFiles`.
    ImportFiles,
    /// *Set up a reminder* — All Reminders.
    Reminders,
    /// *feedback form* — the Send feedback tab.
    Feedback,
    /// *email* — the support mailto.
    Email,
    /// *Copy* — the registration command for this agent,
    /// [`mcp::command`], on the clipboard.
    CopyMcpCommand(mcp::Agent),
    /// *Phone*, *Another computer*, the pairing square — Link another device.
    LinkDevice,
    /// *Customize…* — the Settings tab.
    Settings,
    /// *Set up your AI* — the Providers and models tab Settings → AI opens.
    AiSetup,
    /// *Run an agent in a terminal* — the session menu's list of agents, at the
    /// pointer.
    Agents,
    /// *Add Koru to your app menu* — Linux's desktop entry, written by the
    /// container, which ticks the row once it is there.
    AddToAppMenu,
    /// *Create free account* — Manage → Koru Cloud, where the account is made.
    CloudSignup,
    /// *Manage runtimes* — Settings → Agent runtimes.
    AgentRuntimes,
    /// *Create your first bot* — the New bot dialog.
    FirstBot,
    /// An assistant's chip — its connectors page, in the browser.
    OpenAssistant(Assistant),
    /// *Copy* beside the hosted server's address.
    CopyCloudMcpUrl,
    /// *download the plugin* — the plugin's releases page.
    DownloadPlugin,
}

/// Whether this computer syncs through Koru Cloud — which decides whether
/// *Connect your devices* is on the page at all, and whether it offers the
/// free account. Pushed by the container from the Agent's account stage.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum WelcomeCloud {
    /// The build has no Koru Cloud: the device section as it always was.
    #[default]
    NotConfigured,
    /// Cloud exists and this computer is not signed in to it: the device
    /// section, led by the free account.
    Offline,
    /// Signed in: Cloud keeps devices in step, so the section is not shown.
    Connected,
}

/// The quick choices in the Customize card. Each line's options are fixed
/// lists, indexed by the `u8` a [`Target`] carries.
pub(crate) mod quick {
    use koru_draw::theme::{self, FontChoice, ThemePreference};

    pub const THEMES: [(ThemePreference, &str); 3] = [
        (ThemePreference::System, "System"),
        (ThemePreference::Light, "Light"),
        (ThemePreference::Dark, "Dark"),
    ];
    /// The platform's own face first: it is the default on a Mac and on
    /// Windows, then the three sans faces Koru ships that read best in chrome.
    pub const FONTS: [FontChoice; 4] = [
        FontChoice::System,
        FontChoice::Inter,
        FontChoice::SourceSans3,
        FontChoice::IbmPlexSans,
    ];
    pub const SIZES: [u8; 5] = koru_settings::AppTextSize::ALL;
    pub const ICONS: [koru_draw::icons::IconPack; 4] = koru_draw::icons::IconPack::ALL;
    /// The theme's own accent, then the six Settings offers.
    pub const ACCENTS: usize = 1 + theme::ACCENT_CHOICES_LIGHT.len();
    /// Colorful Koru mark first, then the seven logo tones Settings offers.
    pub const LOGOS: usize = 1 + theme::LOGO_TONES_LIGHT.len();

    pub fn theme_now() -> usize {
        let now = theme::theme_preference();
        THEMES
            .iter()
            .position(|(pref, _)| *pref == now)
            .unwrap_or(0)
    }

    pub fn font_now() -> Option<usize> {
        let now = theme::chosen_font(theme::FontSlot::Ui);
        FONTS.iter().position(|font| *font == now)
    }

    pub fn size_now() -> Option<usize> {
        let now = theme::app_text_size().round() as u8;
        SIZES.iter().position(|px| *px == now)
    }

    pub fn icons_now() -> usize {
        let now = koru_draw::icons::active_pack();
        ICONS.iter().position(|pack| *pack == now).unwrap_or(0)
    }

    /// The Koru logo tone chosen for the active theme: `0` for Colorful,
    /// `1..LOGOS` for a preset tone, or `None` for another custom value.
    pub fn logo_now() -> Option<usize> {
        let dark = theme::is_dark();
        let tones = if dark {
            theme::LOGO_TONES_DARK
        } else {
            theme::LOGO_TONES_LIGHT
        };
        match theme::logo_color(dark) {
            None => Some(0),
            Some(rgb) => tones.iter().position(|tone| *tone == rgb).map(|i| i + 1),
        }
    }

    /// The colour each logo swatch is drawn in for the active theme (`None`
    /// for index `0`, which draws the colorful Koru mark).
    pub fn logo_color(index: usize) -> Option<vello::peniko::Color> {
        if index == 0 {
            return None;
        }
        let tones = if theme::is_dark() {
            theme::LOGO_TONES_DARK
        } else {
            theme::LOGO_TONES_LIGHT
        };
        tones.get(index - 1).map(|&rgb| theme::rgb_hex(rgb))
    }

    /// The accent chosen for the active theme: a preset index `0..ACCENTS`,
    /// or `None` when a custom accent outside the built-in presets is active.
    pub fn accent_now() -> Option<usize> {
        let dark = theme::is_dark();
        let choices = if dark {
            theme::ACCENT_CHOICES_DARK
        } else {
            theme::ACCENT_CHOICES_LIGHT
        };
        match theme::rendered_accent_color(dark) {
            None => Some(0),
            Some(rgb) => choices
                .iter()
                .position(|choice| *choice == rgb)
                .map(|i| i + 1),
        }
    }

    /// The active theme's custom accent, even while a preset is selected.
    pub fn custom_accent() -> Option<vello::peniko::Color> {
        let dark = theme::is_dark();
        let choices = if dark {
            theme::ACCENT_CHOICES_DARK
        } else {
            theme::ACCENT_CHOICES_LIGHT
        };
        match theme::rendered_accent_color(dark) {
            Some(rgb) if !choices.contains(&rgb) => Some(theme::rgb_hex(rgb)),
            _ => koru_ui::ColorPopoverMode::Accent { dark }
                .last_custom()
                .map(theme::rgb_hex),
        }
    }

    /// The colour each accent dot is drawn in, for the theme on screen.
    pub fn accent_color(index: usize) -> vello::peniko::Color {
        let dark = theme::is_dark();
        match index {
            0 => {
                if dark {
                    theme::DARK.accent
                } else {
                    theme::LIGHT.accent
                }
            }
            i => {
                let choices = if dark {
                    theme::ACCENT_CHOICES_DARK
                } else {
                    theme::ACCENT_CHOICES_LIGHT
                };
                theme::rgb_hex(choices[i - 1])
            }
        }
    }

    /// Apply a choice. Live, like Settings' own controls: the host reads
    /// the globals back after the press and saves them.
    pub fn apply(target: super::Target) {
        match target {
            super::Target::QuickTheme(i) => {
                if let Some((pref, _)) = THEMES.get(usize::from(i)) {
                    theme::set_theme_preference(*pref);
                }
            }
            super::Target::QuickFont(i) => {
                if let Some(font) = FONTS.get(usize::from(i)) {
                    theme::set_ui_font(*font);
                }
            }
            super::Target::QuickSize(i) => {
                if let Some(px) = SIZES.get(usize::from(i)) {
                    theme::set_app_text_size(Some(*px));
                }
            }
            super::Target::QuickIcon(i) => {
                if let Some(pack) = ICONS.get(usize::from(i)) {
                    koru_draw::icons::set_icon_pack(*pack);
                }
            }
            super::Target::QuickAccent(0) => {
                theme::set_accent_color(false, None);
                theme::set_accent_color(true, None);
            }
            super::Target::QuickAccent(i) => {
                let i = usize::from(i) - 1;
                if let (Some(light), Some(dark)) = (
                    theme::ACCENT_CHOICES_LIGHT.get(i),
                    theme::ACCENT_CHOICES_DARK.get(i),
                ) {
                    theme::set_accent_color(false, Some(*light));
                    theme::set_accent_color(true, Some(*dark));
                }
            }
            super::Target::QuickLogo(0) => {
                theme::set_logo_color(false, None);
                theme::set_logo_color(true, None);
            }
            super::Target::QuickLogo(i) => {
                let i = usize::from(i) - 1;
                if let (Some(light), Some(dark)) = (
                    theme::LOGO_TONES_LIGHT.get(i),
                    theme::LOGO_TONES_DARK.get(i),
                ) {
                    theme::set_logo_color(false, Some(*light));
                    theme::set_logo_color(true, Some(*dark));
                }
            }
            _ => {}
        }
    }
}

/// Who the page greets and whose page it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WelcomeIdentity {
    /// The owner's display name, when this session knows it.
    pub owner: Option<String>,
    pub workspace: String,
    /// The Profile, so the owner's name is only used for the Profile it was
    /// given with.
    pub profile: String,
}

/// Something the page can be pressed on. Hit-testing, focus and drawing all
/// name targets, never indices.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Customize,
    /// One option on one of the Customize card's quick lines, by index into
    /// that line's list in [`quick`].
    QuickTheme(u8),
    QuickAccent(u8),
    /// Trailing custom-accent swatch (`+` or active custom color) opening the
    /// color popover for the active theme.
    QuickAccentCustom,
    QuickLogo(u8),
    QuickFont(u8),
    QuickSize(u8),
    QuickIcon(u8),
    /// *Create free account* on the Cloud row.
    CloudSignup,
    /// *Manage runtimes*, in the runtimes row.
    RuntimesLink,
    /// *New bot…* on the first-bot row.
    NewBot,
    /// One assistant's chip on the assistants row.
    Assistant(Assistant),
    /// The hosted server's address and the *Copy* beside it.
    CopyCloudUrl,
    /// *download the plugin*, in the assistants row.
    PluginLink,
    /// A row whose whole surface is the action.
    Row(RowId),
    MicLink,
    /// *turn on text recognition*, in the files row.
    ReaderLink,
    TerminalSettings,
    SubscribeCloud,
    Import(&'static str),
    ChooseFiles,
    FeedbackForm,
    Email,
    /// The MCP row's *Copy* button and the command beside it.
    CopyMcp,
    /// One agent's chip on the MCP row: the command becomes that agent's.
    McpAgent(mcp::Agent),
    /// The pairing square beside the device rows.
    PairQr,
}

impl Target {
    /// A row-wide target loses to anything drawn on top of it.
    fn is_row(self) -> bool {
        matches!(self, Self::Row(_))
    }
}

struct OpenAccentPopover {
    popover: ColorPopover,
    preview: Option<Preview>,
}

impl OpenAccentPopover {
    fn set_preview(&mut self, rgb: u32) {
        let slot = PreviewSlot::AccentColor(self.popover.mode().is_dark());
        let encoded = theme::encode_optional_rgb(Some(rgb));
        match self.preview.as_mut() {
            Some(preview) if preview.slot() == slot => preview.set(encoded),
            _ => self.preview = Some(Preview::new(slot, encoded)),
        }
    }
}

pub struct WelcomeView {
    identity: WelcomeIdentity,
    /// Ticked rows. Machine-wide: seeded from the Store by the container.
    done: BTreeSet<RowId>,
    /// Rows ticked here since the container last asked, to be persisted.
    newly_done: Vec<RowId>,
    wants: Vec<WelcomeWant>,
    /// *Learn your way around* is open.
    learn_open: bool,
    focus: Option<Target>,
    viewport: (f32, f32),
    engine: TextEngine,
    pointer: (f32, f32),
    /// Vertical scroll of the column, in logical pixels.
    scroll: f32,
    /// The measured page, rebuilt whenever something it depends on changes.
    laid: Option<layout::Layout>,
    /// The interactive rectangles the last draw painted, in paint order — the
    /// evidence that hit-testing and drawing share one geometry.
    drawn: Vec<(Target, Rect)>,
    /// The agent the MCP row registers the bridge with: Claude Code until
    /// the person picks another.
    mcp_agent: mcp::Agent,
    /// What the MCP row shows: [`mcp_agent`](Self::mcp_agent)'s command.
    /// The executable's path does not move while it runs.
    mcp_command: String,
    /// How far the MCP row's agent chips are scrolled sideways. They keep to
    /// one line, which is wider than the row; the measure clamps this.
    agents_scroll: f32,
    /// Whether Koru Cloud keeps this computer's devices in step.
    cloud: WelcomeCloud,
    /// Open custom accent color popover anchored to the Customize card's
    /// trailing `+` / custom swatch.
    accent_popover: Option<OpenAccentPopover>,
}

impl Default for WelcomeView {
    fn default() -> Self {
        Self::new()
    }
}

impl WelcomeView {
    pub fn new() -> Self {
        Self {
            identity: WelcomeIdentity::default(),
            done: BTreeSet::new(),
            newly_done: Vec::new(),
            wants: Vec::new(),
            learn_open: false,
            focus: None,
            viewport: (900.0, 560.0),
            engine: TextEngine::new(),
            pointer: (0.0, 0.0),
            scroll: 0.0,
            laid: None,
            drawn: Vec::new(),
            mcp_agent: mcp::Agent::ClaudeCode,
            mcp_command: mcp::command(mcp::Agent::ClaudeCode),
            agents_scroll: 0.0,
            cloud: WelcomeCloud::default(),
            accent_popover: None,
        }
    }

    /// Whether this computer syncs through Koru Cloud — pushed by the
    /// container, which reads the Agent's account stage.
    pub fn set_cloud(&mut self, cloud: WelcomeCloud) {
        if cloud != self.cloud {
            self.cloud = cloud;
            self.laid = None;
        }
    }

    /// Whether `row` is on the page as things stand: in this build, and —
    /// for the rows that depend on it — in this computer's Cloud state.
    pub(crate) fn row_shown(&self, row: RowId) -> bool {
        if !row.shown_in_product() {
            return false;
        }
        match (row, self.cloud) {
            (RowId::Cloud, cloud) => cloud == WelcomeCloud::Offline,
            // The hosted server is Koru Cloud's: a build with none has
            // nothing for an assistant to connect to.
            (RowId::Assistants, cloud) => cloud != WelcomeCloud::NotConfigured,
            (RowId::Phone | RowId::Computer | RowId::Watch, WelcomeCloud::Connected) => false,
            _ => true,
        }
    }

    /// A section's rows on the page now; empty for a section not shown.
    pub(crate) fn rows_of(&self, section: Section) -> Vec<RowId> {
        section
            .rows()
            .into_iter()
            .filter(|row| self.row_shown(*row))
            .collect()
    }

    /// The page right after onboarding: greets `owner` and names `workspace`.
    /// The container fills the rest of the identity on its next sync.
    pub fn first_minutes(owner: impl Into<String>, workspace: impl Into<String>) -> Self {
        let mut view = Self::new();
        let owner = owner.into();
        view.identity.owner = (!owner.trim().is_empty()).then_some(owner);
        view.identity.workspace = workspace.into();
        view
    }

    #[cfg(test)]
    pub fn identity(&self) -> &WelcomeIdentity {
        &self.identity
    }

    #[cfg(test)]
    pub(crate) fn focused_target(&self) -> Option<Target> {
        self.focus
    }

    /// Who the page greets — pushed by the container, which owns the answer.
    pub fn set_identity(&mut self, identity: WelcomeIdentity) {
        if identity != self.identity {
            self.identity = identity;
            self.laid = None;
        }
    }

    /// The machine-wide ticks, by stable row id. Unknown ids are ignored, so
    /// a newer build's rows do not confuse an older one.
    pub fn set_done<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        let done: BTreeSet<RowId> = ids.into_iter().filter_map(RowId::from_key).collect();
        let merged: BTreeSet<RowId> = done.union(&self.done).copied().collect();
        if merged != self.done {
            self.done = merged;
            self.laid = None;
        }
    }

    #[cfg(test)]
    pub fn is_done(&self, row: RowId) -> bool {
        self.done.contains(&row)
    }

    /// Rows ticked since the last ask, as their stable ids.
    pub fn take_newly_done(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.newly_done)
            .into_iter()
            .map(RowId::key)
            .collect()
    }

    pub fn take_wants(&mut self) -> Vec<WelcomeWant> {
        std::mem::take(&mut self.wants)
    }

    fn tick(&mut self, row: RowId) {
        if row.ticks() && self.done.insert(row) {
            self.newly_done.push(row);
            self.laid = None;
        }
    }

    /// `(done, of)` for a section's counted rows.
    pub(crate) fn progress_of(&self, section: Section) -> (usize, usize) {
        let counted: Vec<RowId> = self
            .rows_of(section)
            .into_iter()
            .filter(|row| row.counted())
            .collect();
        let done = counted.iter().filter(|row| self.done.contains(row)).count();
        (done, counted.len())
    }

    /// The MCP row's line of agent chips, as last measured.
    fn agents_strip(&mut self) -> Option<layout::AgentStrip> {
        self.ensure_laid()
            .sections
            .iter()
            .flat_map(|s| s.rows.iter())
            .find_map(|row| row.agents_strip)
    }

    /// Scroll the agent chips sideways to `to`, clamped to the line.
    fn scroll_agents_to(&mut self, to: f32) -> bool {
        let Some(strip) = self.agents_strip() else {
            return false;
        };
        let to = to.clamp(0.0, strip.overflow);
        if (to - strip.scroll).abs() < 0.01 {
            return false;
        }
        self.agents_scroll = to;
        self.laid = None;
        true
    }

    /// Scroll the agent chips just far enough that `agent`'s is whole.
    fn reveal_agent(&mut self, agent: mcp::Agent) {
        let Some(strip) = self.agents_strip() else {
            return;
        };
        let Some(rect) = self
            .ensure_laid()
            .sections
            .iter()
            .flat_map(|s| s.rows.iter())
            .flat_map(|row| row.agents.iter())
            .find(|(a, _, _)| *a == agent)
            .map(|(_, rect, _)| *rect)
        else {
            return;
        };
        let window = strip.window;
        // Where the chip starts along the whole line, scroll undone.
        let along = rect.x - window.x + strip.scroll;
        if rect.x < window.x {
            self.scroll_agents_to(along);
        } else if rect.x + rect.w > window.x + window.w {
            self.scroll_agents_to(along + rect.w - window.w);
        }
    }

    pub(crate) fn scroll_offset(&self) -> f32 {
        self.scroll
    }
    pub(crate) fn restore_scroll(&mut self, scroll: f32) {
        self.ensure_laid();
        self.scroll = scroll.clamp(0.0, self.max_scroll());
    }

    fn activate(&mut self, target: Target) {
        match target {
            Target::Customize => self.wants.push(WelcomeWant::Settings),
            Target::QuickTheme(_)
            | Target::QuickAccent(_)
            | Target::QuickLogo(_)
            | Target::QuickFont(_)
            | Target::QuickSize(_)
            | Target::QuickIcon(_) => {
                quick::apply(target);
                // The chosen option moves, and a font or size moves every
                // measurement on the page.
                self.laid = None;
            }
            Target::QuickAccentCustom => {
                self.open_accent_popover();
            }
            Target::CloudSignup => {
                self.wants.push(WelcomeWant::CloudSignup);
                self.tick(RowId::Cloud);
            }
            Target::RuntimesLink => {
                self.wants.push(WelcomeWant::AgentRuntimes);
                self.tick(RowId::Runtimes);
            }
            Target::NewBot => {
                self.wants.push(WelcomeWant::FirstBot);
                self.tick(RowId::FirstBot);
            }
            Target::Assistant(assistant) => {
                self.wants.push(WelcomeWant::OpenAssistant(assistant));
                self.tick(RowId::Assistants);
            }
            Target::CopyCloudUrl => {
                self.wants.push(WelcomeWant::CopyCloudMcpUrl);
                self.tick(RowId::Assistants);
            }
            Target::PluginLink => {
                self.wants.push(WelcomeWant::DownloadPlugin);
                self.tick(RowId::Assistants);
            }
            Target::MicLink => self.wants.push(WelcomeWant::VoiceSettings),
            Target::ReaderLink => self.wants.push(WelcomeWant::ReaderSettings),
            Target::TerminalSettings => self.wants.push(WelcomeWant::TerminalSettings),
            Target::SubscribeCloud => self.wants.push(WelcomeWant::SubscribeCloud),
            Target::Import(format) => {
                self.wants.push(WelcomeWant::Import(format));
                self.tick(RowId::Documents);
            }
            Target::ChooseFiles => {
                self.wants.push(WelcomeWant::ImportFiles);
                self.tick(RowId::Files);
            }
            Target::FeedbackForm => {
                self.wants.push(WelcomeWant::Feedback);
                self.tick(RowId::Feedback);
            }
            Target::Email => {
                self.wants.push(WelcomeWant::Email);
                self.tick(RowId::Feedback);
            }
            Target::CopyMcp => {
                self.wants.push(WelcomeWant::CopyMcpCommand(self.mcp_agent));
                self.tick(RowId::Mcp);
            }
            Target::McpAgent(agent) => {
                if agent != self.mcp_agent {
                    self.mcp_agent = agent;
                    self.mcp_command = mcp::command(agent);
                    self.laid = None;
                }
                // A chip picked half out of view comes all the way in.
                self.reveal_agent(agent);
            }
            Target::PairQr => self.wants.push(WelcomeWant::LinkDevice),
            Target::Row(row) => match row {
                RowId::FirstDocument => {
                    self.wants.push(WelcomeWant::NewDocument);
                    self.tick(row);
                }
                RowId::Learn => {
                    self.learn_open = !self.learn_open;
                    self.laid = None;
                    if self.learn_open {
                        self.tick(row);
                    }
                }
                RowId::Reminder => {
                    self.wants.push(WelcomeWant::Reminders);
                    self.tick(row);
                }
                // Not ticked here: a write that fails must leave it unticked.
                RowId::AppMenu => self.wants.push(WelcomeWant::AddToAppMenu),
                RowId::Phone | RowId::Computer => {
                    self.wants.push(WelcomeWant::LinkDevice);
                    self.tick(row);
                }
                RowId::Ai => {
                    self.wants.push(WelcomeWant::AiSetup);
                    self.tick(row);
                }
                RowId::TerminalAgent => {
                    self.wants.push(WelcomeWant::Agents);
                    self.tick(row);
                }
                RowId::Cloud => {
                    self.wants.push(WelcomeWant::CloudSignup);
                    self.tick(row);
                }
                RowId::FirstBot => {
                    self.wants.push(WelcomeWant::FirstBot);
                    self.tick(row);
                }
                // Rows that act only through their links, chips and buttons,
                // and drawn rows with nothing behind them yet; never a target.
                RowId::Documents
                | RowId::Files
                | RowId::TaskList
                | RowId::Feedback
                | RowId::Watch
                | RowId::Mcp
                | RowId::Runtimes
                | RowId::Assistants
                | RowId::OwnApps => {}
            },
        }
    }

    /// The measured page, measuring it first if anything has changed.
    fn ensure_laid(&mut self) -> &layout::Layout {
        if self.laid.is_none() {
            let laid = layout::measure(self);
            self.laid = Some(laid);
        }
        self.laid.as_ref().expect("measured above")
    }

    fn max_scroll(&self) -> f32 {
        self.laid
            .as_ref()
            .map_or(0.0, |laid| (laid.bottom - self.viewport.1).max(0.0))
    }

    /// What is under a content-space point: anything drawn over a row wins
    /// over the row itself. An agent chip scrolled out of its line has an
    /// empty rect: it keeps its place in the Tab order and cannot be pressed.
    fn target_at(laid: &layout::Layout, x: f32, y: f32) -> Option<Target> {
        let hits = laid
            .hits
            .iter()
            .filter(|(_, rect)| rect.w > 0.0 && rect.h > 0.0 && rect.contains(x, y));
        let mut row = None;
        for (target, _) in hits {
            if !target.is_row() {
                return Some(*target);
            }
            row.get_or_insert(*target);
        }
        row
    }

    fn focus_order(&mut self) -> Vec<Target> {
        self.ensure_laid()
            .hits
            .iter()
            .map(|(target, _)| *target)
            .collect()
    }

    fn move_focus(&mut self, forward: bool) {
        let order = self.focus_order();
        if order.is_empty() {
            self.focus = None;
            return;
        }
        let at = self
            .focus
            .and_then(|focus| order.iter().position(|t| *t == focus));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => order.len() - 1,
            (Some(i), true) => (i + 1) % order.len(),
            (Some(i), false) => i.checked_sub(1).unwrap_or(order.len() - 1),
        };
        self.focus = Some(order[next]);
        self.reveal_focus();
    }

    /// Scroll just far enough that the focused control is on screen.
    fn reveal_focus(&mut self) {
        let Some(focus) = self.focus else {
            return;
        };
        if let Target::McpAgent(agent) = focus {
            self.reveal_agent(agent);
        }
        let Some(rect) = self
            .ensure_laid()
            .hits
            .iter()
            .find(|(target, _)| *target == focus)
            .map(|(_, rect)| *rect)
        else {
            return;
        };
        let vh = self.viewport.1;
        if rect.y < self.scroll {
            self.scroll = (rect.y - 16.0).max(0.0);
        } else if rect.y + rect.h > self.scroll + vh {
            self.scroll = (rect.y + rect.h + 16.0 - vh).min(self.max_scroll());
        }
    }

    fn hot(&self) -> Option<Target> {
        if self.accent_popover.is_some() {
            return None;
        }
        let laid = self.laid.as_ref()?;
        Self::target_at(laid, self.pointer.0, self.pointer.1 + self.scroll)
    }

    fn open_accent_popover(&mut self) {
        let Some(rect) = self
            .ensure_laid()
            .hits
            .iter()
            .find(|(target, _)| *target == Target::QuickAccentCustom)
            .map(|(_, rect)| *rect)
        else {
            return;
        };
        let anchor = Rect::new(rect.x, rect.y - self.scroll, rect.w, rect.h);
        let dark = theme::is_dark();
        let initial = ColorPopoverMode::Accent { dark }.theme_swatch();
        let popover = ColorPopover::open(
            &mut self.engine,
            ColorPopoverMode::Accent { dark },
            anchor,
            self.viewport,
            PopoverAlign::Start,
            initial,
        );
        self.accent_popover = Some(OpenAccentPopover {
            popover,
            preview: None,
        });
    }

    fn handle_accent_popover_outcome(&mut self, outcome: ColorPopoverOutcome) -> bool {
        match outcome {
            ColorPopoverOutcome::None => false,
            ColorPopoverOutcome::Redraw => true,
            ColorPopoverOutcome::Preview(rgb) => {
                if let Some(open) = self.accent_popover.as_mut() {
                    open.set_preview(rgb);
                }
                self.laid = None;
                true
            }
            ColorPopoverOutcome::Commit(rgb) => {
                if let Some(open) = self.accent_popover.take() {
                    let dark = open.popover.mode().is_dark();
                    drop(open);
                    ColorPopoverMode::Accent { dark }.remember(rgb);
                    theme::set_accent_color(dark, Some(rgb));
                    self.laid = None;
                }
                true
            }
            ColorPopoverOutcome::Reset => {
                if let Some(open) = self.accent_popover.take() {
                    let dark = open.popover.mode().is_dark();
                    drop(open);
                    theme::set_accent_color(dark, None);
                    self.laid = None;
                }
                true
            }
            ColorPopoverOutcome::Cancel => {
                self.accent_popover = None;
                self.laid = None;
                true
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn accent_popover_open(&self) -> bool {
        self.accent_popover.is_some()
    }
}

impl View for WelcomeView {
    /// A workspace switch changes nothing this page draws by itself; the
    /// container pushes the new workspace's name with the next identity.
    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.accent_popover.is_some() {
            let outcome = self
                .accent_popover
                .as_mut()
                .expect("checked above")
                .popover
                .key(&mut self.engine, key, text, mods);
            return self.handle_accent_popover_outcome(outcome);
        }
        match key {
            Key::Named(NamedKey::Tab) if mods == ModifiersState::SHIFT => {
                self.move_focus(false);
                true
            }
            Key::Named(NamedKey::Tab) if mods.is_empty() => {
                self.move_focus(true);
                true
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) if mods.is_empty() => {
                let Some(focus) = self.focus else {
                    return false;
                };
                self.activate(focus);
                true
            }
            Key::Named(NamedKey::Escape) if mods.is_empty() && self.focus.is_some() => {
                self.focus = None;
                true
            }
            _ => false,
        }
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        if self.accent_popover.is_some() {
            let viewport = self.viewport;
            let outcome = self
                .accent_popover
                .as_mut()
                .expect("checked above")
                .popover
                .mouse_down(&mut self.engine, viewport, x, y);
            self.handle_accent_popover_outcome(outcome);
            return true;
        }
        // The column scrolls, so hit-tests compare against content-space y.
        let cy = y + self.scroll;
        let Some(target) = Self::target_at(self.ensure_laid(), x, cy) else {
            return false;
        };
        self.focus = Some(target);
        self.activate(target);
        true
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let moved = self.pointer != (x, y);
        self.pointer = (x, y);
        if self.accent_popover.is_some() {
            let viewport = self.viewport;
            let outcome = self
                .accent_popover
                .as_mut()
                .expect("checked above")
                .popover
                .mouse_move(&mut self.engine, viewport, x, y);
            return self.handle_accent_popover_outcome(outcome) || moved;
        }
        let before = self.hot();
        moved && (before != self.hot() || self.max_scroll() > 0.0)
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        if let Some(open) = self.accent_popover.as_mut() {
            return open.popover.mouse_up();
        }
        false
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if let Some(open) = self.accent_popover.as_mut() {
            return open
                .popover
                .mouse_double_click(&mut self.engine, self.viewport, x, y);
        }
        false
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if self.accent_popover.is_some() {
            return;
        }
        let step = theme::text_metrics::DOC_BODY.line_height * WHEEL_LINES;
        let (across, lines) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (x * step, y * step),
            // A trackpad or precision wheel already reports pixels, and those
            // are the distance the finger asked for.
            MouseScrollDelta::PixelDelta(p) => (p.x as f32, p.y as f32),
        };
        // Over the MCP row's agent chips the wheel moves them sideways first,
        // and the page only once they are at their end.
        let (px, py) = (self.pointer.0, self.pointer.1 + self.scroll);
        if let Some(strip) = self.agents_strip()
            && strip.overflow > 0.0
            && strip.window.contains(px, py)
        {
            let along = if across != 0.0 { across } else { lines };
            if self.scroll_agents_to(strip.scroll - along) {
                return;
            }
        }
        self.ensure_laid();
        self.scroll = (self.scroll - lines).clamp(0.0, self.max_scroll());
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        if self.viewport != (w, h) {
            self.viewport = (w, h);
            self.laid = None;
        }
    }

    fn cursor_icon(&self) -> CursorIcon {
        if let Some(open) = self.accent_popover.as_ref() {
            return open.popover.cursor_icon();
        }
        // Koru does not use the hand cursor (`docs/features/design/DESIGN.md`).
        if self.hot().is_some() {
            koru_ui::cursor::PRESS
        } else {
            koru_ui::cursor::IDLE
        }
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {
        // A theme or font change moves every measurement.
        self.engine.clear_pill_cache();
        self.laid = None;
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        _workspace: &Workspace,
        _images: &ImageCache,
        root: Affine,
        _caret_on: bool,
        _pointer: (f32, f32),
    ) {
        self.draw_page(scene, root);
    }
}

#[cfg(test)]
mod tests;
