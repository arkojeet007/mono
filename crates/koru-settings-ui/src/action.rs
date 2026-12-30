// SPDX-License-Identifier: MPL-2.0

//! **What a press means, and what the host is asked to do about it.**
//!
//! Two vocabularies and not one, because the two answer different questions.
//! [`Action`] is *which control was pressed* — private, produced by the layout
//! pass and consumed by [`SettingsSurface::press`](crate::SettingsSurface).
//! [`Request`] is *what only the host can do* — public, drained by the host,
//! and deliberately small: a surface that could install a voice model, write
//! `renderer.conf` or revoke a consent record would be a surface that had to
//! link the crates that own those things, and then it could not be hosted by
//! three different applications.

use koru_draw::theme::FontChoice;
use koru_settings::{
    CaretColorChoice, CaretHeightChoice, CaretWidthChoice, CloseBehaviorChoice, DensityChoice,
    DictationGesture, DictationInput, DictationLanguage, DictationShortcut, DictationTier,
    FontFamily, IconPackChoice, LanguageChoice, ScrollSpeedChoice, TerminalCursorBlink,
    TerminalCursorHeight, TerminalCursorWidth, ThemeChoice, ViewModeChoice,
};

/// Which of the five font roles a chip belongs to.
///
/// The first four are welcome's, in the order they are drawn: app, body,
/// headings, code. The chat's is drawn beside the app's, and is the one
/// role whose default is another role — the app font, followed live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontRole {
    App,
    Body,
    Headings,
    Code,
    /// The AI chat's messages and composer.
    Chat,
}

impl FontRole {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 5] = [
        Self::App,
        Self::Body,
        Self::Headings,
        Self::Code,
        Self::Chat,
    ];

    /// The label welcome drew, carried across unchanged.
    #[cfg(test)]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::App => "App font",
            Self::Body => "Body font",
            Self::Headings => "Headings font",
            Self::Code => "Code font",
            Self::Chat => "Chat font",
        }
    }

    /// The row's name inside its card — *Document fonts* already says what
    /// the three document roles are fonts of.
    pub(crate) fn row_label(self, lang: koru_i18n::Lang) -> &'static str {
        match self {
            Self::App => koru_i18n::t(lang, koru_i18n::Key::SettingsAppFont),
            Self::Body => koru_i18n::t(lang, koru_i18n::Key::SettingsBody),
            Self::Headings => koru_i18n::t(lang, koru_i18n::Key::SettingsHeadings),
            Self::Code => koru_i18n::t(lang, koru_i18n::Key::SettingsCode),
            Self::Chat => koru_i18n::t(lang, koru_i18n::Key::SettingsChatFont),
        }
    }

    /// The font chosen for this role: what its list ticks, never the one
    /// being previewed. For the chat while it follows, the app font's.
    pub(crate) fn current(self) -> FontChoice {
        koru_draw::theme::chosen_font(self.slot())
    }

    /// The theme global this role sets.
    pub fn slot(self) -> koru_draw::theme::FontSlot {
        use koru_draw::theme::FontSlot;
        match self {
            Self::App => FontSlot::Ui,
            Self::Body => FontSlot::Body,
            Self::Headings => FontSlot::Headings,
            Self::Code => FontSlot::Code,
            Self::Chat => FontSlot::Chat,
        }
    }

    pub(crate) fn set(self, family: FontChoice) {
        match self {
            Self::App => koru_draw::theme::set_ui_font(family),
            Self::Body => koru_draw::theme::set_body_font(family),
            Self::Headings => koru_draw::theme::set_headings_font(family),
            Self::Code => koru_draw::theme::set_code_font(family),
            Self::Chat => koru_draw::theme::set_chat_font(family),
        }
    }
}

/// One control, named by what it sets.
pub(crate) enum Action {
    BotsCapacity(Option<u32>),
    ShowPage(crate::PageId),
    // ------------------------------------------------------------- Global
    Theme(ThemeChoice),
    CaretColor(CaretColorChoice),
    CaretWidth(CaretWidthChoice),
    CaretHeight(CaretHeightChoice),
    ViewMode(ViewModeChoice),
    CanvasBackground(Option<[u8; 4]>),
    ApplyLayoutToAll,
    Density(DensityChoice),
    ScrollSpeed(ScrollSpeedChoice),
    IconPack(IconPackChoice),
    PinnedShowTitle(bool),
    /// *Workspace tabs*: `true` for *Per workspace*, `false` for *Shared*.
    WorkspaceTabs(bool),
    Font(FontRole, FontChoice),
    /// A document body size, in px, from `DocTextSize::ALL`.
    DocTextSize(u8),
    /// The app's own text size, in px, from `AppTextSize::ALL`.
    AppTextSize(u8),
    /// The Koru logo tone for the light (`false`) or dark (`true`) theme:
    /// `0xRRGGBB`, or `None` for the colorful mark.
    LogoColor(bool, Option<u32>),
    /// The base colour — the window's frame — for the light (`false`) or
    /// dark (`true`) theme:
    /// `0xRRGGBB`, or `None` for the theme's own.
    BaseColor(bool, Option<u32>),
    /// The accent for the light (`false`) or dark (`true`) theme:
    /// `0xRRGGBB`, or `None` for the theme's own.
    AccentColor(bool, Option<u32>),
    /// A font role set to exactly this — the row for an installed family
    /// that is not installed here keeps it.
    FontSetting(FontRole, koru_settings::FontSetting),
    /// *More fonts…*: the picker over every installed family, for a role.
    MoreFonts(FontRole),
    TextRendering(koru_settings::TextRendering),
    TextAntialiasing(koru_settings::TextAntialiasing),
    TextOffset(f32),
    TextGamma(f32),
    TextCutoff(f32),
    HeadingWeight(u16),
    ZoomIn,
    ZoomOut,
    VoiceLanguage(DictationLanguage),
    VoiceInput(DictationInput),
    VoiceTier(DictationTier),
    VoiceGesture(DictationGesture),
    /// Dictation into other apps, on or off.
    GlobalDictation(bool),
    /// The chord wanted for it. The Koru Agent registers it, or says that
    /// another program holds it.
    GlobalDictationShortcut(DictationShortcut),
    SpellcheckEnabled(bool),
    SpellcheckLanguage(LanguageChoice),
    /// *Link previews*: the value the switch moves to.
    LinkPreviews(bool),
    ClearPersonalDictionary,
    DownloadDictionary,
    /// *Install…* or *Remove*, whichever the reading calls for.
    VoiceModels,
    RevokeVoiceConsent,
    /// The renderer passthrough. The value is the **host's** token: this crate
    /// never names a `RendererBackend`, because `renderer.conf` is exempt from
    /// the authority (ADR-266) and belongs to `koru-window`.
    Renderer(String),
    CloseBehavior(CloseBehaviorChoice),
    StartOnLogin(bool),
    /// *Share anonymous usage data*: the value the switch moves to.
    TelemetryConsent(bool),
    /// *Record performance*: the value the switch moves to.
    Profiling(bool),
    /// *Show Koru in the app menu*: the value the switch moves to.
    AppMenuEntry(bool),
    /// *Preview in sample document*, at the right of *Document fonts*.
    PreviewSampleDocument,
    // ------------------------------- Recognize text and images in PDFs (OCR Plan 2.5)
    /// **Turn on**, or **Try again** after a download that did not finish.
    ReaderTurnOn,
    ReaderStop,
    ReaderTurnOff,
    ReaderRemove,
    /// **Show** beside a *could not be read* item: the host's token for it.
    ShowReaderItem(String),
    /// **Read again** beside a *could not be read* item (OCR Plan 3.5).
    ReaderReadAgain(String),
    /// **Read all pages** beside a *partly read* item (OCR Plan 3.5).
    ReaderReadAll(String),

    // ----------------------------------------------------------- Terminal
    TerminalTheme(ThemeChoice),
    TerminalFont(FontFamily),
    TerminalZoom(f32),
    TerminalCursorColor(CaretColorChoice),
    TerminalCursorWidth(TerminalCursorWidth),
    TerminalCursorHeight(TerminalCursorHeight),
    TerminalCursorBlink(TerminalCursorBlink),
    /// *Match the editor caret*: `true` sets width and height to
    /// `Application`; `false` gives them the editor caret's current values.
    TerminalMatchCaret(bool),
    /// *Default shell*: a shell profile key (`powershell`, `bash`), or `None`
    /// for *System* (`platform-shell`).
    TerminalDefaultShell(Option<String>),

    // ---------------------------------------------------- Agent runtimes
    /// An agent's switch: its key, and the value the switch moves to.
    AgentEnabled(String, bool),
    /// *Restore defaults*: every agent on.
    RestoreAgentDefaults,
    /// *Refresh status*: read every agent's status again.
    RefreshAgentStatus,
    /// *Setup guide ↗*: the agent's install or setup page.
    AgentGuide(&'static str),
    /// *Install*: run the vendor's install command for the agent, by key.
    InstallAgent(String),
    /// *Update*: run the agent CLI's own updater, by key.
    UpdateAgent(String),
    /// *Sign in*: sign in to the agent locally (browser OAuth or tracked
    /// terminal), by key.
    SignInAgent(String),
    /// *Open sign-in page*: open the URL printed by an active local sign-in.
    OpenAgentSignIn(String),
    /// *Cancel*: stop an active local background sign-in.
    CancelAgentSignIn(String),
    /// *Use* on an account: the agent's key and the account (`None`: the
    /// person's own login).
    UseAgentAccount(String, Option<String>),
    /// *Add account* under an agent's accounts.
    AddAgentAccount(String),
    /// *Sign in again* on an account.
    SignInAgentAccount(String),
    /// *Remove* on an account.
    RemoveAgentAccount(String),
    /// *N accounts* on an agent's row: show or hide its accounts. The
    /// page's own; the host is not asked.
    ToggleAgentAccounts(String),
    /// *Rename* on an account: its name becomes a field.
    RenameAgentAccount(String),
    /// *Open sign-in page* on an account signing in.
    OpenAccountSignIn(String),
    /// *Remove* on an agent's *Default* login, by the agent's key.
    RemoveDefaultLogin(String),
    /// *Show* the agent's *Default* login again, by its key.
    ShowDefaultLogin(String),
    /// A colour swatch pressed while an account is edited: its id and the
    /// workspace colour's name.
    AgentAccountColor(String, &'static str),
    /// *Cancel* on an account signing in.
    CancelAccountSignIn(String),
    /// *Default permission for new chats*: `true` for the *Other agents*
    /// row, and the permission chosen.
    AgentPermission(bool, koru_settings::AgentPermission),
    /// *Default agent*: an agent's key, or `None` for *Auto*.
    DefaultAgent(Option<String>),
}

/// **What the surface cannot do for itself.**
///
/// Everything here is either an effect that belongs to another authority
/// (`renderer.conf`, the voice-consent record, the model cache) or an effect
/// that reaches things this crate must not know about (every open document
/// tab). A host drains these with [`take_requests`](crate::SettingsSurface::take_requests)
/// and performs them in its own vocabulary.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Host-owned Global link: None restores the automatic device limit.
    SetBotsCapacity(Option<u32>),
    /// Host-owned Global link: save these fields. Raised only by a surface
    /// that holds no Global link of its own, for the switches it draws from
    /// that section and no other request names: *Start on login*, dictation
    /// into other apps and its chord. The host answers with
    /// [`adopt_host_switches`](crate::SettingsSurface::adopt_host_switches).
    SaveGlobal(Box<koru_settings::GlobalPatch>),
    /// Change the whole-window display scale through the host's zoom path.
    ZoomIn,
    ZoomOut,
    /// *More fonts…* on a font list: the container opens the installed-font
    /// picker for this role (it owns the window the picker stands over).
    MoreFonts(FontRole),
    /// *Apply to all documents*. Only the container can reach every open tab.
    ApplyLayoutToAllDocuments,
    /// Apply the chosen title visibility to every open pin, even if this
    /// option was already selected. The host owns the tab strips.
    SetPinnedShowTitle(bool),
    /// The canvas swatch was pressed; the host saves this color and hands the new
    /// value back with [`set_canvas_background`](crate::SettingsSurface::set_canvas_background).
    SetCanvasBackground(Option<[u8; 4]>),
    /// A close-behavior choice for the host to record. The shell holds the
    /// live copy it consults when the moment comes, so a view may not write it.
    SetCloseBehavior(CloseBehaviorChoice),
    /// The renderer passthrough, in the host's own token vocabulary.
    SetRenderer(String),
    SetVoiceLanguage(DictationLanguage),
    SetVoiceInput(DictationInput),
    SetVoiceTier(DictationTier),
    SetVoiceGesture(DictationGesture),
    /// The two spelling preferences live in the host's process globals
    /// (`koru-workspace-host`'s `spelling`), the voice route exactly.
    SetSpellcheckEnabled(bool),
    SetSpellcheckLanguage(LanguageChoice),
    /// *Link previews* in chat replies, on or off. The host holds the value
    /// with the window's preferences and hands it to every chat it owns.
    SetLinkPreviews(bool),
    /// Clear the active Profile's synced personal spelling dictionary.
    ClearPersonalDictionary,
    /// Download the spelling dictionary the check would use; see
    /// [`DictionaryRow`](crate::DictionaryRow).
    DownloadDictionary,
    /// Reach a catalog and download several hundred megabytes. Not a view's.
    InstallVoiceModels,
    /// Delete them. Likewise.
    RemoveVoiceModels,
    /// Enumerate microphones. It opens nothing and downloads nothing; what it
    /// cannot be is a call from a view, because it blocks on a socket.
    AskVoiceDevices,
    /// Act through `koru-voice-consent`, which is the record's only owner.
    RevokeVoiceConsent,
    /// Open the AI provider setup the AI surface owns. No Settings row raises
    /// it while the Koru AI card is off the System page; Welcome's *Set up
    /// your AI* still does, through the same host path.
    OpenAiSetup,
    /// Show the sample document — an editable, temporary page in the person's
    /// document fonts — beside this Settings tab, or bring it forward if it
    /// is already open. Only a host with tabs and panes can; see
    /// [`offer_sample_document`](crate::SettingsSurface::offer_sample_document).
    OpenSampleDocument,
    /// Record this device's telemetry answer. The record is the events
    /// journal's, behind the Gateway (the opt-in contract of 2026-10-11), and
    /// the write must leave the event loop — so it is the host's to perform.
    SetTelemetryConsent(bool),
    /// Start or stop the profiling log. Its switch is a file in the logs
    /// folder that every Koru process looks for, so it is the host's to
    /// write.
    SetProfiling(bool),
    /// Add Koru's entry to the desktop's app menu, or take it out. A file the
    /// host's executable path goes into, so the host writes it.
    SetAppMenuEntry(bool),
    /// Turn a coding agent on or off on this machine, by its key. The host
    /// holds the stored list and everything that hides an agent.
    SetAgentEnabled {
        key: String,
        on: bool,
    },
    /// Turn every coding agent on.
    RestoreAgentDefaults,
    /// Read every agent's status again — the host's existing checks, off
    /// the event loop.
    RefreshAgentStatus,
    /// Open an agent's setup guide in the browser: a fixed vendor page.
    OpenAgentGuide(&'static str),
    /// Make an account the agent's default (`None`: the person's own
    /// login): what new chats, Bots and terminal tabs start on. A chat or
    /// Bot already started keeps its own (docs/features/agent-accounts).
    UseAgentAccount {
        key: String,
        account: Option<String>,
    },
    /// Add an account: the host makes its home and runs the agent's own
    /// sign-in there, in the browser.
    AddAgentAccount(String),
    /// Sign an account in again, in the browser.
    SignInAgentAccount(String),
    /// Remove an account and its login.
    RemoveAgentAccount(String),
    /// Name an account (agent-accounts); an empty name goes back to its
    /// email.
    RenameAgentAccount {
        id: String,
        name: String,
    },
    /// An account's colour, by a workspace colour's name.
    SetAgentAccountColor {
        id: String,
        color: String,
    },
    /// Remove an agent's own login (*Default*) from Koru, by its key; its
    /// CLI stays signed in.
    RemoveDefaultLogin(String),
    /// Offer an agent's own login again, by its key.
    ShowDefaultLogin(String),
    /// Open the page an account's running sign-in sends the person to.
    OpenAccountSignIn(String),
    /// End an account's running sign-in.
    CancelAccountSignIn(String),
    /// Install an agent, by key: the host opens a terminal tab running the
    /// vendor's install command, where the person sees its output and
    /// answers its prompts, and checks the agent again when it ends.
    InstallAgent(String),
    /// Update an agent's CLI, by key: the host asks the Agent to run the
    /// CLI's own updater, and the card that reports its progress appears.
    UpdateAgent(String),
    /// Sign in to an agent locally, by key: the host launches background
    /// browser OAuth (or the agent's tracked terminal sign-in when interactive).
    SignInAgent(String),
    /// Open the sign-in URL printed by a running local agent sign-in.
    OpenAgentSignIn(String),
    /// Cancel a running local agent sign-in.
    CancelAgentSignIn(String),
    /// Store the permission new chats start in, on this machine: for the
    /// supported agents, or (`other`) for every other agent.
    SetAgentPermission {
        other: bool,
        permission: koru_settings::AgentPermission,
    },
    /// Store the agent new chats start with, on this machine: a key, or
    /// `None` for *Auto* (the last agent used).
    SetDefaultAgent(Option<String>),
    /// Store the order the agents are listed in, on this machine: every
    /// agent's key, in the order the page now shows them.
    SetAgentOrder(Vec<String>),
    /// **Turn on** the reader that finds words in pictures, from Settings —
    /// which installs whatever *Not now* said (OCR Plan 2.5). The host sends
    /// the terms the row was showing; the Store downloads.
    TurnOnReader,
    /// **Stop** its download. A partial download resumes next time.
    StopReaderInstall,
    /// **Turn off**: reading stops on this computer and the download stays
    /// (OCR Plan 3.5). **Turn on** while the row says off turns it on again
    /// with no download; the host tells the two **Turn on**s apart from the
    /// Store's state.
    TurnOffReader,
    /// **Remove** the download from this computer. Readings already made stay.
    RemoveReader,
    /// Go to where a *could not be read* item lives, by the token the host
    /// gave it: Explore → Files with the file selected, or the page holding
    /// the picture — the same navigation a search result takes.
    ShowReaderItem(String),
    /// **Read again** an item that could not be read, by the host's token —
    /// offered where a right-click menu on it would offer it (OCR Plan 3.5).
    ReadReaderItemAgain(String),
    /// **Read all pages** of a partly read item, by the host's token.
    ReadAllReaderPages(String),
}
