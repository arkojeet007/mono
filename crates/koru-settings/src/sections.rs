// SPDX-License-Identifier: MPL-2.0

//! The three sections, and the per-field patch that changes one.
//!
//! **A patch names fields, never a whole section.** Today's writers serialize
//! the entire body and write it, so two windows that change two different
//! settings at the same time race and one loses a value it never touched —
//! survey note 4. Here a patch carries `Option` per field: a field the patch
//! does not mention is read back from disk and written out unchanged, so
//! different fields never clobber and the same field is simply
//! last-committed-wins.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::values::{
    AgentPermission, AiProvider, AppTextSizeSetting, CanvasBackground, CaretColorChoice,
    CaretHeightChoice, CaretWidthChoice, CloseBehaviorChoice, DensityChoice, DictationGesture,
    DictationInput, DictationLanguage, DictationShortcut, DictationTier, DocTextSizeSetting, Field,
    FontSetting, GlobalShortcut, IconPackChoice, LanguageChoice, PopoutCloseChoice,
    ReasoningChoice, RgbColor, ScrollSpeedChoice, TerminalCursorBlink, TerminalCursorHeight,
    TerminalCursorWidth, ThemeChoice, ViewModeChoice, Zoom, validate_endpoint, validate_model,
    validate_skin_tone,
};

#[cfg(test)]
mod tests;

/// Which section a setting belongs to — *who consumes it*.
///
/// Deliberately independent of [`StorageClass`], which is *where it lives*.
/// The two axes were conflated before this crate: "device-local" and "not a
/// Koru setting" were the same answer, which is how the terminal's appearance
/// ended up in the geometry file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Global,
    Ai,
    Terminal,
}

impl Section {
    pub const ALL: &'static [Self] = &[Self::Global, Self::Ai, Self::Terminal];

    pub fn token(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Ai => "ai",
            Self::Terminal => "terminal",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|section| section.token() == text)
    }
}

/// Where a setting is stored — *whether it follows the person or the machine*.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageClass {
    /// Follows the person. Today: the roaming config directory.
    Roaming,
    /// Belongs to this machine and does not travel.
    DeviceLocal,
    /// Held by an authority this crate faces rather than a file it owns.
    Delegated,
}

// ---------------------------------------------------------------- Global

/// The session recorder's last-used modal values (SESSIONRECORD) — an
/// internal dev tool's prefill and nothing more.
///
/// Device-local like [`GlobalSettings::delegate_temporary_root`]: the folder
/// names a directory on *this* machine, and the rest travels with it because
/// a recording rig is a machine, not a person. Written whole — the modal
/// always settles the set at once — and read tolerantly: a value this build
/// does not understand degrades to the default, never to a failed load.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct RecordingPrefs {
    /// The preset token — `current`, `youtube`, `tiktok`, `square`,
    /// `portrait`, `web`, `custom`. Empty means first use: *Current window
    /// size*, which is the modal's own default.
    pub preset: String,
    /// The last custom pair typed, kept whatever preset was chosen so
    /// *Custom…* never opens empty.
    pub custom_width: Option<u32>,
    pub custom_height: Option<u32>,
    /// 60 or 30. `None` is first use — 60, the modal's default.
    pub frame_rate: Option<u32>,
    /// Whether the mouse cursor is in the clip. `None` is first use — on.
    pub cursor: Option<bool>,
    /// The folder the last clip went to. `None` asks for the Videos folder.
    pub folder: Option<String>,
}

/// **One favorite model** in the chat's model picker: an agent, by its key
/// (`claude`, `codex`, …), and the model id that agent takes.
///
/// Keyed by the agent rather than by a provider id so that a favorite follows
/// the person to a machine where the same agent is installed under the same
/// key, which is what *roaming* is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FavoriteModel {
    /// The agent's key: lowercase ASCII letters, digits and `-`.
    pub agent: String,
    /// The model id the agent takes, as its model list names it.
    pub model: String,
}

impl FavoriteModel {
    pub fn new(agent: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            agent: agent.into(),
            model: model.into(),
        }
    }
}

/// Everything that applies to Koru as a whole, whoever is consuming it.
///
/// **Read tolerantly; written strictly.** A section is what the settings
/// authority *answers* — a client reads it — so it ignores a field it does
/// not know: an older Koru reading the section from a newer service keeps
/// every value it understands instead of failing the whole read and falling
/// back to defaults. Nothing ever writes a section: a write is a
/// [`GlobalPatch`], which still refuses an unknown field, so the service
/// answers a typo with a 400 rather than storing nothing. A field added
/// here is also `#[serde(default)]`, so a newer client reads an older
/// service. (The user's call, 2026-11-03: this reader shipped before any new
/// Global field did. koru-ai D79's `chat_font` was the first to wait, and
/// landed once the user ruled, 2026-11-04, that an older Koru may ignore it.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GlobalSettings {
    // Roaming — `preferences.conf`.
    pub theme: ThemeChoice,
    /// `None` follows the build's default artwork, now and later; it is
    /// persisted as no key, like a font role that follows the app.
    #[serde(default)]
    pub icon_pack: Option<IconPackChoice>,
    pub caret_color: CaretColorChoice,
    /// Independent dark-theme caret color. The original key is the light choice.
    #[serde(default)]
    pub caret_color_dark: CaretColorChoice,
    pub caret_width: CaretWidthChoice,
    pub caret_height: CaretHeightChoice,
    pub ui_font: FontSetting,
    pub body_font: FontSetting,
    pub headings_font: FontSetting,
    /// Document headings and titles, independent of body and UI weights.
    #[serde(default = "crate::text_rendering::default_heading_weight")]
    pub heading_weight: u16,
    pub code_font: FontSetting,
    /// **The typeface the AI chat is set in** — its messages and the box a
    /// person types in. `follow_default` follows the **app font** (`ui_font`),
    /// now and later, rather than a build default of its own: a person who
    /// never chooses sees the chat exactly as before, and a later change to
    /// the app font carries the chat with it. Persisted as no key while it
    /// follows, like every font role. `#[serde(default)]` so a section from a
    /// build without it reads as following the app font.
    #[serde(default)]
    pub chat_font: FontSetting,
    #[serde(default = "crate::text_rendering::default_hinting")]
    pub text_hinting: bool,
    #[serde(default)]
    pub text_antialiasing: crate::TextAntialiasing,
    #[serde(default = "crate::text_rendering::default_offset")]
    pub text_offset: f32,
    #[serde(default = "crate::text_rendering::default_gamma")]
    pub text_gamma: f32,
    #[serde(default = "crate::text_rendering::default_cutoff")]
    pub text_cutoff: f32,
    #[serde(default = "crate::text_rendering::default_hinting")]
    pub text_hinting_dark: bool,
    #[serde(default)]
    pub text_antialiasing_dark: crate::TextAntialiasing,
    #[serde(default)]
    pub text_offset_dark: f32,
    #[serde(default = "crate::text_rendering::default_dark_gamma")]
    pub text_gamma_dark: f32,
    #[serde(default = "crate::text_rendering::default_dark_cutoff")]
    pub text_cutoff_dark: f32,
    /// The document body size. Follows the build's default until chosen.
    #[serde(default)]
    pub document_text_size: DocTextSizeSetting,
    /// The app's own text size. Follows the build's default until chosen.
    #[serde(default)]
    pub app_text_size: AppTextSizeSetting,
    /// The Koru logo tone for the light theme, as `#rrggbb`; `null` shows the
    /// colorful mark and is persisted as no key.
    #[serde(default)]
    pub logo_color_light: Option<RgbColor>,
    /// The same for the dark theme, kept apart from the light one.
    #[serde(default)]
    pub logo_color_dark: Option<RgbColor>,
    /// The window's base color — the frame around the panes — for the light
    /// theme, as `#rrggbb`. `null` follows the theme, now and later, and is
    /// persisted as no key, like a font role that follows the app.
    #[serde(default)]
    pub base_color_light: Option<RgbColor>,
    /// The same for the dark theme. Each theme keeps its own; neither is
    /// derived from the other.
    #[serde(default)]
    pub base_color_dark: Option<RgbColor>,
    /// The accent — the colour a primary action wears — for the light
    /// theme, as `#rrggbb`; `null` follows the theme (2026-11-10).
    #[serde(default)]
    pub accent_color_light: Option<RgbColor>,
    /// The same for the dark theme, kept apart for the base colour's reason.
    #[serde(default)]
    pub accent_color_dark: Option<RgbColor>,
    pub density: DensityChoice,
    /// Absent from a file written before it existed, which reads as the
    /// default.
    #[serde(default)]
    pub scroll_speed: ScrollSpeedChoice,
    pub zoom: Zoom,
    pub default_view_mode: ViewModeChoice,
    pub default_canvas_background: CanvasBackground,
    pub pinned_show_title: bool,
    /// **Workspace tabs**: each workspace keeps its own tabs (`true`, *Per
    /// workspace*) or the open tabs stay as you switch (`false`, *Shared*,
    /// the default). Absent from an older file, which reads as *Shared*.
    #[serde(default)]
    pub tabs_per_workspace: bool,
    pub popout_close: PopoutCloseChoice,
    pub emoji_skin_tone: String,
    pub dictation_gesture: DictationGesture,
    pub dictation_language: DictationLanguage,
    pub dictation_tier: DictationTier,
    pub dictation_input: DictationInput,
    pub spellcheck_enabled: bool,
    pub spellcheck_language: LanguageChoice,
    /// **The models starred in the chat's model picker**, by agent key and
    /// model id, in the order they were starred; each pair once. Roaming,
    /// like the rest of how Koru looks to this person: a favorite made on
    /// one computer is a favorite on the next. An agent turned off on a
    /// machine keeps its favorites; the picker hides them there.
    /// `#[serde(default)]` so a section from a build without it still reads.
    #[serde(default)]
    pub favorite_models: Vec<FavoriteModel>,
    /// **Link previews in chat replies**: a web link in a Bot or AI reply
    /// shows the linked page's title and site icon, and a hover card with
    /// its image and description. Koru fetches those pages from this
    /// computer, so the site sees the person's IP address; off fetches
    /// nothing and links read as written. On by default. Absent from a
    /// section written before it existed, which reads as on.
    #[serde(default = "default_link_previews")]
    pub link_previews: bool,
    // Device-local — `desktop-v1.json`.
    pub close_behavior: CloseBehaviorChoice,
    pub global_shortcut: GlobalShortcut,
    /// Whether Agent may open a global microphone session and insert into an
    /// external application. Off until the person accepts the Voice notice.
    /// `None` means the first-use notice has never been accepted; `Some`
    /// remembers onboarding independently of the current enabled value.
    pub global_dictation_enabled: Option<bool>,
    /// The person's preferred global Dictation chord. Agent reports the
    /// registered fallback separately; this is intent, not availability.
    pub global_dictation_shortcut: DictationShortcut,
    pub start_on_login: bool,
    /// Live Bot agent sessions on this device; None uses installed RAM / 2 GB.
    #[serde(default)]
    pub bots_session_capacity: Option<u32>,
    pub reminder_start_on_login_explained: bool,
    pub automatic_update_checks: bool,
    /// **Where Koru makes a folder for a delegated run that belongs to no
    /// project** (ADR-365). `None` means the platform's temporary directory —
    /// `%TMP%` on Windows, `/tmp` on Unix — which is
    /// [`crate::paths::delegate_temporary_base`]'s answer and the only place
    /// the default is spelled.
    ///
    /// Device-local because it names a directory on *this* machine: the same
    /// person's other computer has different disks, and a path that travelled
    /// would send a run to a folder that is not there.
    ///
    /// A string rather than a `PathBuf` because it crosses JSON and the wire,
    /// and because an unreadable value has to survive a round trip rather than
    /// fail a load — the consumer falls back to the default instead.
    pub delegate_temporary_root: Option<String>,
    /// The internal session recorder's prefill. Device-local — see the type.
    pub recording: RecordingPrefs,
    /// **The coding agents turned off on this machine**, by agent key
    /// (`koru_session_profiles::ProfileLabel::agent_key`: `claude`, `codex`,
    /// …), sorted and without repeats. An agent named here is hidden from
    /// the chat's agent picker, the terminal's *Agents ›* menu and every new
    /// session choice; its chats and sessions are kept and keep working.
    ///
    /// **The off list, not the on list**, so empty is the default — every
    /// agent on — and an agent a later Koru adds is on until someone turns it
    /// off. Device-local because the agents installed differ per machine.
    /// `#[serde(default)]` so a section from a build without it still reads.
    #[serde(default)]
    pub disabled_agents: Vec<String>,
    /// **The permission a new chat with a supported agent starts in** — an
    /// agent that has an auto mode (Claude, Codex). *Manual* by default.
    /// The chat's own mode is still the chat's: a change inside a chat
    /// applies to that chat only, and this names only where the next new
    /// chat starts. Device-local, beside `disabled_agents`.
    #[serde(default)]
    pub default_permission: AgentPermission,
    /// The same for every other agent — one with no auto mode (OpenCode):
    /// *Manual* or *Yolo*, never *Auto*. *Manual* by default.
    #[serde(default)]
    pub default_permission_other: AgentPermission,
    /// **The agent a new chat starts with**, by agent key, or `None` for
    /// *Auto* — the last agent used, which is what a chat did before this
    /// existed. An agent that is turned off or not installed falls back to
    /// *Auto* where a chat is made; the key is kept, so turning it back on
    /// brings the choice back.
    #[serde(default)]
    pub default_agent: Option<String>,
    /// **The order the coding agents are listed in**, by agent key, as the
    /// person dragged them on *Agent providers*: the chat's agent rail, the
    /// terminal's *Agents ›* menu, the *Default agent* chips and the
    /// delegate dialog all follow it. Empty is the built-in order (Claude
    /// first); an agent it does not name — one a later Koru adds — follows
    /// the named ones in the built-in order. Each key once.
    #[serde(default)]
    pub agent_order: Vec<String>,
    /// **Where the launcher puts something new**, by workspace id, or `None`
    /// for the workspace last used. One that is gone reads as `None`.
    #[serde(default)]
    pub launcher_destination_workspace: Option<String>,
    /// **The list a new task goes to**, by workspace id. A workspace that is
    /// not here, or whose list is gone, uses its Inbox.
    #[serde(default)]
    pub default_task_lists: BTreeMap<String, String>,
    /// **The agent a new agent terminal starts**, by agent key, or `None` for
    /// the last one used. Its own choice, apart from the chat's
    /// `default_agent`.
    #[serde(default)]
    pub default_agent_terminal: Option<String>,
    /// Per-GPU-backend text rendering overrides (`dx12`, `vulkan`, `gl`, `metal`),
    /// stored device-locally because DX12 and Vulkan rasterize coverage differently.
    #[serde(default)]
    pub text_rendering_backends: crate::TextRenderingBackends,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            icon_pack: None,
            caret_color: CaretColorChoice::default(),
            caret_color_dark: CaretColorChoice::default(),
            caret_width: CaretWidthChoice::default(),
            caret_height: CaretHeightChoice::default(),
            ui_font: FontSetting::FollowDefault,
            body_font: FontSetting::FollowDefault,
            headings_font: FontSetting::FollowDefault,
            heading_weight: crate::text_rendering::DEFAULT_HEADING_WEIGHT,
            code_font: FontSetting::FollowDefault,
            // The app font's, whatever it is.
            chat_font: FontSetting::FollowDefault,
            text_hinting: crate::TextRendering::DEFAULT.hinting,
            text_antialiasing: crate::TextRendering::DEFAULT.antialiasing,
            text_offset: crate::TextRendering::DEFAULT.offset,
            text_gamma: crate::TextRendering::DEFAULT.gamma,
            text_cutoff: crate::TextRendering::DEFAULT.cutoff,
            text_hinting_dark: crate::TextRendering::DARK_DEFAULT.hinting,
            text_antialiasing_dark: crate::TextRendering::DARK_DEFAULT.antialiasing,
            text_offset_dark: crate::TextRendering::DARK_DEFAULT.offset,
            text_gamma_dark: crate::TextRendering::DARK_DEFAULT.gamma,
            text_cutoff_dark: crate::TextRendering::DARK_DEFAULT.cutoff,
            document_text_size: DocTextSizeSetting::FollowDefault,
            app_text_size: AppTextSizeSetting::FollowDefault,
            logo_color_light: None,
            logo_color_dark: None,
            base_color_light: None,
            base_color_dark: None,
            accent_color_light: None,
            accent_color_dark: None,
            density: DensityChoice::default(),
            scroll_speed: ScrollSpeedChoice::default(),
            zoom: Zoom::default(),
            default_view_mode: ViewModeChoice::default(),
            default_canvas_background: CanvasBackground::default(),
            pinned_show_title: false,
            tabs_per_workspace: false,
            popout_close: PopoutCloseChoice::default(),
            emoji_skin_tone: String::new(),
            dictation_gesture: DictationGesture::default(),
            dictation_language: DictationLanguage::default(),
            dictation_tier: DictationTier::default(),
            dictation_input: DictationInput::default(),
            // **On, not off** (spell-check plan D7): every editor has taught
            // people to expect the squiggles, and a locale with no dictionary
            // degrades to quietly-off at the consumer rather than here.
            spellcheck_enabled: true,
            spellcheck_language: LanguageChoice::Automatic,
            // No favorites until one is starred.
            favorite_models: Vec::new(),
            link_previews: true,
            close_behavior: CloseBehaviorChoice::default(),
            global_shortcut: GlobalShortcut::default(),
            global_dictation_enabled: None,
            global_dictation_shortcut: DictationShortcut::default(),
            start_on_login: false,
            bots_session_capacity: None,
            reminder_start_on_login_explained: false,
            // **True, not `false`.** `koru-update`'s own default is `true`,
            // and a bool that defaulted the other way here would silently stop
            // updating every install whose file predates the move.
            automatic_update_checks: true,
            // **Absent, not `%TMP%` spelled out.** Storing the resolved
            // directory would freeze whatever this machine's temporary
            // directory happened to be the first time Koru wrote the file,
            // and a person who never chose anything would then stop following
            // their own system when it moved.
            delegate_temporary_root: None,
            recording: RecordingPrefs::default(),
            // Every agent on.
            disabled_agents: Vec::new(),
            // A new chat asks before it acts until a person says otherwise.
            default_permission: AgentPermission::Manual,
            default_permission_other: AgentPermission::Manual,
            // *Auto*: the last agent used.
            default_agent: None,
            // The built-in order.
            agent_order: Vec::new(),
            launcher_destination_workspace: None,
            default_task_lists: BTreeMap::new(),
            default_agent_terminal: None,
            text_rendering_backends: crate::TextRenderingBackends::default(),
        }
    }
}

/// One patch of [`GlobalSettings`]. Absent fields are left alone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GlobalPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_pack: Option<IconPackChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret_color: Option<CaretColorChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret_color_dark: Option<CaretColorChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret_width: Option<CaretWidthChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret_height: Option<CaretHeightChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_font: Option<FontSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_font: Option<FontSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headings_font: Option<FontSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading_weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_font: Option<FontSetting>,
    /// `follow_default` puts the chat back on the app font.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_font: Option<FontSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_hinting: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_antialiasing: Option<crate::TextAntialiasing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_offset: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_gamma: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_cutoff: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_hinting_dark: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_antialiasing_dark: Option<crate::TextAntialiasing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_offset_dark: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_gamma_dark: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_cutoff_dark: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_text_size: Option<DocTextSizeSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_text_size: Option<AppTextSizeSetting>,
    /// `#rrggbb` sets the light theme's Koru logo tone; `null` restores the
    /// colorful logo, which Settings offers as the row's first swatch.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub logo_color_light: Field<RgbColor>,
    /// The same for the dark theme.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub logo_color_dark: Field<RgbColor>,
    /// `#rrggbb` sets the light theme's base color; `null` puts the theme's
    /// own back. Settings offers that as its first swatch, so unlike the text
    /// size this choice can be taken back — which is why this is a [`Field`]
    /// and not an `Option`.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub base_color_light: Field<RgbColor>,
    /// The same for the dark theme.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub base_color_dark: Field<RgbColor>,
    /// `#rrggbb` sets the light theme's accent; `null` puts the theme's own
    /// back, which Settings offers as the row's first swatch.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub accent_color_light: Field<RgbColor>,
    /// The same for the dark theme.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub accent_color_dark: Field<RgbColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub density: Option<DensityChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_speed: Option<ScrollSpeedChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_view_mode: Option<ViewModeChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_canvas_background: Option<CanvasBackground>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_show_title: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tabs_per_workspace: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub popout_close: Option<PopoutCloseChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_skin_tone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictation_gesture: Option<DictationGesture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictation_language: Option<DictationLanguage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictation_tier: Option<DictationTier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictation_input: Option<DictationInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spellcheck_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spellcheck_language: Option<LanguageChoice>,
    /// The whole favorites list, written whole on every star: an empty list
    /// clears them. Absent leaves the stored list alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite_models: Option<Vec<FavoriteModel>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_previews: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_behavior: Option<CloseBehaviorChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_shortcut: Option<GlobalShortcut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_dictation_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_dictation_shortcut: Option<DictationShortcut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_on_login: Option<bool>,
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub bots_session_capacity: Field<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reminder_start_on_login_explained: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic_update_checks: Option<bool>,
    /// `null` puts it back to the platform's temporary directory, which is
    /// why this is a [`Field`] and not an `Option`: *absent*, *null* and *a
    /// path* are three different instructions and only two of them fit in an
    /// `Option`.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub delegate_temporary_root: Field<String>,
    /// The recorder's prefill, written whole on every *Record*. Absent
    /// leaves the stored set alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<RecordingPrefs>,
    /// The whole off list, written whole on every switch: an empty list is
    /// *Restore defaults*. Absent leaves the stored list alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_agents: Option<Vec<String>>,
    /// The permission a new chat with a supported agent starts in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_permission: Option<AgentPermission>,
    /// The permission a new chat with any other agent starts in: *Manual*
    /// or *Yolo* — an agent with no auto mode has no *Auto* to start in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_permission_other: Option<AgentPermission>,
    /// The agent a new chat starts with; `null` is *Auto*.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub default_agent: Field<String>,
    /// The whole order, written whole on every move: an empty list is the
    /// built-in order. Absent leaves the stored order alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_order: Option<Vec<String>>,
    /// The workspace the launcher puts new things in; `null` is the last used.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub launcher_destination_workspace: Field<String>,
    /// Workspaces whose default task list changes: a list id sets it, `null`
    /// puts the Inbox back, and a workspace not named keeps what it has.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub default_task_lists: BTreeMap<String, Option<String>>,
    /// The agent a new agent terminal starts; `null` is the last used.
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub default_agent_terminal: Field<String>,
    /// Per-GPU-backend text rendering overrides, written whole when changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_rendering_backends: Option<crate::TextRenderingBackends>,
}

impl GlobalPatch {
    /// Whether this patch touches anything in `preferences.conf`.
    ///
    /// A Global patch can span two files, and a file nothing changed is a file
    /// that is not rewritten — so a theme change never restages
    /// `desktop-v1.json` and cannot fail on it.
    pub fn touches_roaming(&self) -> bool {
        self.theme.is_some()
            || self.icon_pack.is_some()
            || self.caret_color.is_some()
            || self.caret_color_dark.is_some()
            || self.caret_width.is_some()
            || self.caret_height.is_some()
            || self.ui_font.is_some()
            || self.body_font.is_some()
            || self.headings_font.is_some()
            || self.heading_weight.is_some()
            || self.code_font.is_some()
            || self.chat_font.is_some()
            || self.text_hinting.is_some()
            || self.text_antialiasing.is_some()
            || self.text_offset.is_some()
            || self.text_gamma.is_some()
            || self.text_cutoff.is_some()
            || self.text_hinting_dark.is_some()
            || self.text_antialiasing_dark.is_some()
            || self.text_offset_dark.is_some()
            || self.text_gamma_dark.is_some()
            || self.text_cutoff_dark.is_some()
            || self.document_text_size.is_some()
            || self.app_text_size.is_some()
            || !self.logo_color_light.is_unchanged()
            || !self.logo_color_dark.is_unchanged()
            || !self.base_color_light.is_unchanged()
            || !self.base_color_dark.is_unchanged()
            || !self.accent_color_light.is_unchanged()
            || !self.accent_color_dark.is_unchanged()
            || self.density.is_some()
            || self.scroll_speed.is_some()
            || self.zoom.is_some()
            || self.default_view_mode.is_some()
            || self.default_canvas_background.is_some()
            || self.pinned_show_title.is_some()
            || self.tabs_per_workspace.is_some()
            || self.popout_close.is_some()
            || self.emoji_skin_tone.is_some()
            || self.dictation_gesture.is_some()
            || self.dictation_language.is_some()
            || self.dictation_tier.is_some()
            || self.dictation_input.is_some()
            || self.spellcheck_enabled.is_some()
            || self.spellcheck_language.is_some()
            || self.favorite_models.is_some()
            || self.link_previews.is_some()
    }

    /// Whether this patch touches anything in `desktop-v1.json`.
    pub fn touches_device(&self) -> bool {
        self.close_behavior.is_some()
            || self.global_shortcut.is_some()
            || self.global_dictation_enabled.is_some()
            || self.global_dictation_shortcut.is_some()
            || self.start_on_login.is_some()
            || !self.bots_session_capacity.is_unchanged()
            || self.reminder_start_on_login_explained.is_some()
            || self.automatic_update_checks.is_some()
            || !self.delegate_temporary_root.is_unchanged()
            || self.recording.is_some()
            || self.disabled_agents.is_some()
            || self.default_permission.is_some()
            || self.default_permission_other.is_some()
            || !self.default_agent.is_unchanged()
            || self.agent_order.is_some()
            || !self.launcher_destination_workspace.is_unchanged()
            || !self.default_task_lists.is_empty()
            || !self.default_agent_terminal.is_unchanged()
            || self.text_rendering_backends.is_some()
    }

    pub fn is_empty(&self) -> bool {
        !self.touches_roaming() && !self.touches_device()
    }

    /// Refuse anything the files or the consumers could not hold.
    ///
    /// Validation runs before a single byte is staged, so a rejected patch
    /// leaves the disk exactly as it was.
    pub fn validate(&self) -> Result<(), Invalid> {
        if matches!(self.bots_session_capacity, Field::Set(0)) {
            return Err(Invalid::new(
                "bots_session_capacity",
                "capacity must be at least one, or null for automatic",
            ));
        }
        if self
            .heading_weight
            .is_some_and(|value| ![500, 600].contains(&value))
        {
            return Err(Invalid::new(
                "heading_weight",
                "heading weight must be 500 or 600",
            ));
        }
        for (field, value, min, max) in [
            ("text_offset", self.text_offset, 0.0, 1.0),
            ("text_gamma", self.text_gamma, 0.0, 3.0),
            ("text_cutoff", self.text_cutoff, 0.0, 0.5),
            ("text_offset_dark", self.text_offset_dark, 0.0, 1.0),
            ("text_gamma_dark", self.text_gamma_dark, 0.0, 3.0),
            ("text_cutoff_dark", self.text_cutoff_dark, 0.0, 0.5),
        ] {
            if value.is_some_and(|value| !value.is_finite() || !(min..=max).contains(&value)) {
                return Err(Invalid::new(
                    field,
                    "text raster parameter is outside its supported range",
                ));
            }
        }
        // An agent key is a profile key's shape — short, lowercase, ASCII —
        // and the list is bounded, so a hand-edit cannot grow the file.
        if let Some(agents) = &self.disabled_agents {
            if agents.len() > MAX_DISABLED_AGENTS || !agents.iter().all(|key| is_agent_key(key)) {
                return Err(Invalid::new(
                    "disabled_agents",
                    "an agent is named by its lowercase key, and at most 64 are listed",
                ));
            }
        }
        if self.default_permission_other == Some(AgentPermission::Auto) {
            return Err(Invalid::new(
                "default_permission_other",
                "an agent with no auto mode starts in manual or yolo",
            ));
        }
        if let Some(order) = &self.agent_order
            && (order.len() > MAX_DISABLED_AGENTS || !order.iter().all(|key| is_agent_key(key)))
        {
            return Err(Invalid::new(
                "agent_order",
                "an agent is named by its lowercase key, and at most 64 are listed",
            ));
        }
        // A favorite is an agent key and a model name in the shape a model
        // setting already takes; the list is bounded so a hand-edit cannot
        // grow the roaming file without end.
        if let Some(favorites) = &self.favorite_models
            && (favorites.len() > MAX_FAVORITE_MODELS || !favorites.iter().all(is_valid_favorite))
        {
            return Err(Invalid::new(
                "favorite_models",
                "a favorite is an agent's lowercase key and a model name, and at most 256 are kept",
            ));
        }
        if let Field::Set(key) = &self.default_agent_terminal
            && !is_agent_key(key)
        {
            return Err(Invalid::new(
                "default_agent_terminal",
                "an agent is named by its lowercase key, or null for the last used",
            ));
        }
        if let Field::Set(id) = &self.launcher_destination_workspace
            && !is_id(id)
        {
            return Err(Invalid::new(
                "launcher_destination_workspace",
                "a workspace is named by its id, or null for the last used",
            ));
        }
        if self.default_task_lists.len() > MAX_DEFAULT_TASK_LISTS
            || !self
                .default_task_lists
                .iter()
                .all(|(workspace, list)| is_id(workspace) && list.as_deref().is_none_or(is_id))
        {
            return Err(Invalid::new(
                "default_task_lists",
                "each entry is a workspace id and a list id, or null for its Inbox, and at most 256 are taken",
            ));
        }
        if let Field::Set(key) = &self.default_agent
            && !is_agent_key(key)
        {
            return Err(Invalid::new(
                "default_agent",
                "an agent is named by its lowercase key, or null for auto",
            ));
        }
        if let Some(zoom) = self.zoom
            && Zoom::new(zoom).is_none()
        {
            return Err(Invalid::new(
                "zoom",
                "a zoom factor is a finite number between 0.5 and 2.0",
            ));
        }
        if let Some(tone) = &self.emoji_skin_tone {
            validate_skin_tone(tone).map_err(|why| Invalid::new("emoji_skin_tone", why))?;
        }
        if let Some(language) = &self.dictation_language {
            language
                .validate()
                .map_err(|why| Invalid::new("dictation_language", why))?;
        }
        if let Some(language) = &self.spellcheck_language {
            language
                .validate()
                .map_err(|why| Invalid::new("spellcheck_language", why))?;
        }
        if let Some(input) = &self.dictation_input {
            input
                .validate()
                .map_err(|why| Invalid::new("dictation_input", why))?;
        }
        if let Some(shortcut) = &self.global_shortcut {
            shortcut
                .validate()
                .map_err(|why| Invalid::new("global_shortcut", why))?;
        }
        if let Some(shortcut) = &self.global_dictation_shortcut {
            shortcut
                .validate()
                .map_err(|why| Invalid::new("global_dictation_shortcut", why))?;
        }
        // **Only that it is a path at all.** Whether it exists and whether it
        // can be written to are questions about a machine, and they are asked
        // where the folder is chosen — before the setting is ever sent — so
        // that a person hears about an unusable folder while they are looking
        // at the picker rather than minutes later when a run will not start.
        if let Field::Set(root) = &self.delegate_temporary_root
            && root.trim().is_empty()
        {
            return Err(Invalid::new(
                "delegate_temporary_root",
                "a working folder is a path, or null for the temporary directory",
            ));
        }
        // The recorder's prefill is held to the modal's own rules, so a
        // hand-edit cannot stage a size or rate the encoder would refuse.
        if let Some(recording) = &self.recording {
            if let Some(folder) = &recording.folder
                && folder.trim().is_empty()
            {
                return Err(Invalid::new(
                    "recording",
                    "a recording folder is a path, or absent for the Videos folder",
                ));
            }
            if let Some(rate) = recording.frame_rate
                && !matches!(rate, 30 | 60)
            {
                return Err(Invalid::new(
                    "recording",
                    "a recording frame rate is 30 or 60",
                ));
            }
            for dim in [recording.custom_width, recording.custom_height]
                .into_iter()
                .flatten()
            {
                if !(160..=8192).contains(&dim) {
                    return Err(Invalid::new(
                        "recording",
                        "a custom recording size is between 160 and 8192 pixels",
                    ));
                }
            }
        }
        if let Some(backends) = &self.text_rendering_backends {
            backends.validate()?;
        }
        Ok(())
    }

    /// Fold this patch onto a section read from disk.
    pub fn apply(self, current: &mut GlobalSettings) {
        macro_rules! set {
            ($($field:ident),+ $(,)?) => {
                $( if let Some(value) = self.$field { current.$field = value; } )+
            };
        }
        if let Some(pack) = self.icon_pack {
            current.icon_pack = Some(pack);
        }
        set!(
            theme,
            caret_color,
            caret_color_dark,
            caret_width,
            caret_height,
            ui_font,
            body_font,
            headings_font,
            heading_weight,
            code_font,
            chat_font,
            text_hinting,
            text_antialiasing,
            text_offset,
            text_gamma,
            text_cutoff,
            text_hinting_dark,
            text_antialiasing_dark,
            text_offset_dark,
            text_gamma_dark,
            text_cutoff_dark,
            document_text_size,
            app_text_size,
            density,
            scroll_speed,
            default_view_mode,
            default_canvas_background,
            pinned_show_title,
            tabs_per_workspace,
            popout_close,
            dictation_gesture,
            dictation_tier,
            spellcheck_enabled,
            link_previews,
            close_behavior,
            start_on_login,
            reminder_start_on_login_explained,
            automatic_update_checks,
            default_permission,
            default_permission_other,
        );
        self.logo_color_light.apply(&mut current.logo_color_light);
        self.logo_color_dark.apply(&mut current.logo_color_dark);
        self.base_color_light.apply(&mut current.base_color_light);
        self.bots_session_capacity
            .apply(&mut current.bots_session_capacity);
        self.base_color_dark.apply(&mut current.base_color_dark);
        self.accent_color_light
            .apply(&mut current.accent_color_light);
        self.accent_color_dark.apply(&mut current.accent_color_dark);
        if let Some(zoom) = self.zoom.and_then(Zoom::new) {
            current.zoom = zoom;
        }
        if let Some(tone) = self.emoji_skin_tone {
            current.emoji_skin_tone = tone;
        }
        if let Some(language) = self.dictation_language {
            current.dictation_language = language;
        }
        if let Some(language) = self.spellcheck_language {
            current.spellcheck_language = language;
        }
        if let Some(input) = self.dictation_input {
            current.dictation_input = input;
        }
        if let Some(shortcut) = self.global_shortcut {
            current.global_shortcut = shortcut;
        }
        if let Some(shortcut) = self.global_dictation_shortcut {
            current.global_dictation_shortcut = shortcut;
        }
        if let Some(enabled) = self.global_dictation_enabled {
            current.global_dictation_enabled = Some(enabled);
        }
        self.delegate_temporary_root
            .apply(&mut current.delegate_temporary_root);
        if let Some(recording) = self.recording {
            current.recording = recording;
        }
        if let Some(agents) = self.disabled_agents {
            current.disabled_agents = normalized_agents(agents);
        }
        self.default_agent.apply(&mut current.default_agent);
        if let Some(order) = self.agent_order {
            current.agent_order = ordered_agents(order);
        }
        self.launcher_destination_workspace
            .apply(&mut current.launcher_destination_workspace);
        for (workspace, list) in self.default_task_lists {
            match list {
                Some(list) => current.default_task_lists.insert(workspace, list),
                None => current.default_task_lists.remove(&workspace),
            };
        }
        self.default_agent_terminal
            .apply(&mut current.default_agent_terminal);
        if let Some(backends) = self.text_rendering_backends {
            current.text_rendering_backends = backends.normalized();
        }
        if let Some(favorites) = self.favorite_models {
            current.favorite_models = ordered_favorites(favorites);
        }
    }
}

/// What a section without `link_previews` reads as: on.
fn default_link_previews() -> bool {
    true
}

/// Favorites as they are kept: each pair once, at its first place.
pub(crate) fn ordered_favorites(favorites: Vec<FavoriteModel>) -> Vec<FavoriteModel> {
    let mut seen = std::collections::HashSet::new();
    favorites
        .into_iter()
        .filter(|favorite| seen.insert(favorite.clone()))
        .collect()
}

/// Whether a favorite read from a file is one a patch could have written.
pub(crate) fn is_valid_favorite(favorite: &FavoriteModel) -> bool {
    is_agent_key(&favorite.agent) && validate_model(&favorite.model).is_ok()
}

/// The most favorites the list holds.
const MAX_FAVORITE_MODELS: usize = 256;

/// An order as it is kept: each key once, at its first place.
pub(crate) fn ordered_agents(order: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    order
        .into_iter()
        .filter(|key| seen.insert(key.clone()))
        .collect()
}

/// Whether `key` has an agent key's shape: short, lowercase ASCII letters,
/// digits and `-` (`claude`, `codex`, `qwen`, …).
pub(crate) fn is_agent_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_AGENT_KEY
        && key
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Whether `id` has the shape of an id this device wrote. Whether it still
/// names anything is the reader's question.
pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

const MAX_ID: usize = 64;
/// The most workspaces one patch may name.
const MAX_DEFAULT_TASK_LISTS: usize = 256;

/// The most agents the off list holds, and the longest key it takes.
const MAX_DISABLED_AGENTS: usize = 64;
const MAX_AGENT_KEY: usize = 32;

/// An off list as it is kept: sorted, each key once.
pub(crate) fn normalized_agents(mut agents: Vec<String>) -> Vec<String> {
    agents.sort();
    agents.dedup();
    agents
}

// -------------------------------------------------------------- Terminal

/// Koru Terminal's appearance.
///
/// **Roaming**, which is a change: these lived in this machine's `windows.conf`
/// row, beside the geometry, purely because the terminal had one file. How a
/// terminal looks is a preference about the person, not about the monitor it
/// happened to be opened on.
///
/// Read tolerantly, as [`GlobalSettings`] is: an unknown field is ignored on
/// the read; the [`TerminalPatch`] that writes it refuses one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TerminalSettings {
    pub theme: ThemeChoice,
    /// Mono-restricted, and deliberately **not** Global's `code_font`: a code
    /// block in a document and a terminal grid are different surfaces, and
    /// somebody who wants a wide face for one rarely wants it for the other.
    pub font: FontSetting,
    pub zoom: Zoom,
    pub cursor_color: CaretColorChoice,
    pub cursor_width: TerminalCursorWidth,
    pub cursor_height: TerminalCursorHeight,
    pub cursor_blink: TerminalCursorBlink,
    /// Whether a *new* window opens with its composer showing.
    ///
    /// The default only. Whether the composer is open in a window that already
    /// exists is furniture, and stays that window's `input_area` row.
    pub composer_default: bool,
    /// Built-in shell profile key to launch for new terminals (`powershell`,
    /// `bash`, …), or `None` for the OS's own platform shell (`platform-shell`).
    #[serde(default)]
    pub default_shell: Option<String>,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            font: FontSetting::FollowDefault,
            zoom: Zoom::default(),
            cursor_color: CaretColorChoice::default(),
            cursor_width: TerminalCursorWidth::default(),
            cursor_height: TerminalCursorHeight::default(),
            // **`On`, not the token parser's `Application`.** Those are two
            // different defaults answering two different questions: an
            // unrecognized token in a file falls back to *follow the
            // application*, while a person who has never chosen gets Koru's
            // product default — a visible cursor, as an editing affordance.
            // `koru_session_view::TerminalCursorPreferences` says the same
            // thing, and the appearance tests (written for Koru Terminal, kept by
            // koru.exe's session tabs) hold the two together: a terminal that
            // has heard nothing from the authority and one told the authority
            // holds nothing must blink alike.
            cursor_blink: TerminalCursorBlink::On,
            composer_default: true,
            default_shell: None,
        }
    }
}

/// One patch of [`TerminalSettings`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<ThemeChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<FontSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_color: Option<CaretColorChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_width: Option<TerminalCursorWidth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_height: Option<TerminalCursorHeight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor_blink: Option<TerminalCursorBlink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer_default: Option<bool>,
    #[serde(default, skip_serializing_if = "Field::is_unchanged")]
    pub default_shell: Field<String>,
}

impl TerminalPatch {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), Invalid> {
        if let Some(zoom) = self.zoom
            && Zoom::new(zoom).is_none()
        {
            return Err(Invalid::new(
                "zoom",
                "a zoom factor is a finite number between 0.5 and 2.0",
            ));
        }
        // The one validation that refuses rather than falling back: a
        // proportional face in a grid renderer is a broken window, not a
        // preference, so it is rejected at the door instead of silently
        // becoming the default and leaving somebody wondering.
        // An installed family is the per-agent picker's, not this section's:
        // the Settings page offers the bundled monospaced faces.
        if let Some(FontSetting::Installed(_)) = &self.font {
            return Err(Invalid::new(
                "font",
                "the terminal section takes a bundled monospaced font",
            ));
        }
        if let Some(FontSetting::Chosen(family)) = self.font
            && !family.is_mono()
        {
            return Err(Invalid::new(
                "font",
                "a terminal font is monospaced: jetbrainsmono, sourcecodepro or mono",
            ));
        }
        if let Field::Set(key) = &self.default_shell
            && !is_agent_key(key)
        {
            return Err(Invalid::new(
                "default_shell",
                "a shell is named by its lowercase profile key, or null for system",
            ));
        }
        Ok(())
    }

    pub fn apply(self, current: &mut TerminalSettings) {
        macro_rules! set {
            ($($field:ident),+ $(,)?) => {
                $( if let Some(value) = self.$field { current.$field = value; } )+
            };
        }
        set!(
            theme,
            font,
            cursor_color,
            cursor_width,
            cursor_height,
            cursor_blink,
            composer_default,
        );
        if let Some(zoom) = self.zoom.and_then(Zoom::new) {
            current.zoom = zoom;
        }
        self.default_shell.apply(&mut current.default_shell);
    }
}

// -------------------------------------------------------------------- AI

/// The AI section — **a facade, not a store.**
///
/// The values live in `ai.db` behind the AI worker, and the secrets live in
/// the OS vault behind `koru-ai-provider`. Both authorities are unchanged.
/// This type is the shape the facade presents; the mapping onto the worker is
/// the Gateway's, because the worker handle is the Gateway's.
///
/// **A secret never appears here, in either direction.** The only thing said
/// about the OpenAI key is whether one is configured.
///
/// Read tolerantly, as [`GlobalSettings`] is — and so are its two provider
/// parts: an unknown field is ignored on the read; the [`AiPatch`] that
/// writes it refuses one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AiSettings {
    pub selected_provider: Option<AiProvider>,
    pub openai: OpenAiSection,
    pub ollama: OllamaSection,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OpenAiSection {
    pub model: Option<String>,
    pub reasoning: ReasoningChoice,
    /// Whether a key is in the vault. **Read-only, and never a value.**
    pub credential_configured: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OllamaSection {
    pub endpoint: String,
    pub model: Option<String>,
    pub reasoning: ReasoningChoice,
}

impl Default for OllamaSection {
    fn default() -> Self {
        Self {
            endpoint: "http://localhost:11434".to_owned(),
            model: None,
            reasoning: ReasoningChoice::default(),
        }
    }
}

/// One patch of [`AiSettings`].
///
/// The nullable fields use [`Field`] so that clearing a model is expressible:
/// `"openai_model": null` clears it, and omitting the key leaves it alone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AiPatch {
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub selected_provider: Field<AiProvider>,
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub openai_model: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai_reasoning: Option<ReasoningChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ollama_endpoint: Option<String>,
    #[serde(skip_serializing_if = "Field::is_unchanged")]
    pub ollama_model: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ollama_reasoning: Option<ReasoningChoice>,
}

impl AiPatch {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn validate(&self) -> Result<(), Invalid> {
        if let Field::Set(model) = &self.openai_model {
            validate_model(model).map_err(|why| Invalid::new("openai_model", why))?;
        }
        if let Field::Set(model) = &self.ollama_model {
            validate_model(model).map_err(|why| Invalid::new("ollama_model", why))?;
        }
        if let Some(endpoint) = &self.ollama_endpoint {
            validate_endpoint(endpoint).map_err(|why| Invalid::new("ollama_endpoint", why))?;
        }
        Ok(())
    }

    /// Fold this patch onto a section read from the AI authority.
    ///
    /// Used to compute what the worker should be told; the worker remains the
    /// thing that persists it.
    pub fn apply(self, current: &mut AiSettings) {
        self.selected_provider.apply(&mut current.selected_provider);
        self.openai_model.apply(&mut current.openai.model);
        self.ollama_model.apply(&mut current.ollama.model);
        if let Some(reasoning) = self.openai_reasoning {
            current.openai.reasoning = reasoning;
        }
        if let Some(reasoning) = self.ollama_reasoning {
            current.ollama.reasoning = reasoning;
        }
        if let Some(endpoint) = self.ollama_endpoint {
            current.ollama.endpoint = endpoint;
        }
    }
}

/// A patch this authority will not apply, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Invalid {
    /// The field that was refused. Names a patch field, never a file key.
    pub field: String,
    pub message: String,
}

impl Invalid {
    pub fn new(field: &str, message: &str) -> Self {
        Self {
            field: field.to_owned(),
            message: message.to_owned(),
        }
    }
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// The typed value of one section, for the routes and the client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "section", rename_all = "snake_case")]
pub enum SectionValues {
    Global(GlobalSettings),
    Ai(AiSettings),
    Terminal(TerminalSettings),
}

impl SectionValues {
    pub fn section(&self) -> Section {
        match self {
            Self::Global(_) => Section::Global,
            Self::Ai(_) => Section::Ai,
            Self::Terminal(_) => Section::Terminal,
        }
    }
}

// **There is deliberately no `SectionPatch` union.** An untagged one is
// ambiguous — every patch type has all-optional fields, so `{}` matches the
// first variant — and a tagged one would put the section in the body as well
// as the path, where the two could disagree. The route already knows its
// section from `/v1/settings/{section}`, so it deserializes that section's
// patch type and nothing else can arrive.
