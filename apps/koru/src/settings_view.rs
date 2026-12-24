// SPDX-License-Identifier: MPL-2.0

//! **Koru's Settings tab: the shared surface, and the readings only this
//! process can take.**
//!
//! The rows moved out of `welcome/` into `koru-settings-ui`, which Koru, Koru
//! Terminal and Koru AI all host. What could not move is everything a row
//! *reads about this machine*: the GPU backends `koru-window` offers, the
//! verified voice-model cache, the microphones the worker last saw, the
//! dictation preferences that live in `koru-workspace-host`'s own globals. A
//! surface that took those readings itself would have to link the crates that
//! own them, and then the Terminal could not host it.
//!
//! So this file is the seam, and it is deliberately thin: take the readings,
//! hand them down, drain what the surface asks for, perform it here.
//!
//! **Nothing about how a preference persists changed.** The rows that wrote a
//! process global still write it, and the shell's `patch_settings` — which
//! already runs straight out of the press that changed a setting — still
//! carries it to the authority as a per-field patch. That is what makes the
//! swap provable rather than merely plausible: the same suite that watched
//! `WelcomeView` move the theme watches this move it.

use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{ImageCache, scene, theme};
use koru_settings::{
    CloseBehaviorChoice, DictationGesture, DictationInput, DictationLanguage, DictationTier,
};
use koru_settings_ui::{
    AiSlot, RendererRow, Request, Sections, SettingsLinks, SettingsSurface, VoiceFacts,
};
use koru_workspace::Workspace;
use koru_workspace_host::voice_prefs::{self, InputChoice, ModelTier, Requested, VoiceLanguage};
use koru_workspace_host::{Settings, View};
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

pub(crate) mod reader_link;
mod reminders;
mod sync_pages;
#[cfg(test)]
mod tests;

/// Why there is nothing to configure.
///
/// Two variants and not three: *no model installed* is a state of the **Model**
/// row rather than of the section, because the language and quality pickers are
/// exactly what decides which model a download would fetch.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum VoiceOff {
    /// `KORU_VOICE_DISABLED`. A kill switch rather than a diagnostic.
    Disabled,
    /// This build has no voice runtime for its platform yet (Linux). Nothing
    /// a person sets turns it on, so the line names the platform and not the
    /// switch.
    Platform,
    /// A dictation was refused because the worker would not start. Reported by
    /// the container out of `View::dictation_refused`, because nothing may
    /// *ask* a worker to start in order to draw a settings page.
    WorkerUnavailable,
}

impl VoiceOff {
    fn line(self) -> &'static str {
        match self {
            Self::Disabled => {
                "Voice input is switched off on this installation (KORU_VOICE_DISABLED)."
            }
            Self::WorkerUnavailable => {
                "Voice input is unavailable: the voice worker would not start."
            }
            Self::Platform => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::VoiceNotOnLinuxYet)
            }
        }
    }
}

pub struct SettingsView {
    pub(crate) manage: Box<crate::manage::ManageView>,
    manage_shown: Option<crate::manage::Page>,
    surface: SettingsSurface,
    /// The shared settings crate owns its typography engine; this second one
    /// belongs only to Koru's host section. It keeps reminder input and layout
    /// state out of the reusable surface without duplicating scroll authority.
    reminder_engine: TextEngine,
    reminders: reminders::ReminderSurface,
    off: Option<VoiceOff>,
    /// Set when this page is built and drained by the container. **A view may
    /// not ask a worker anything**: enumerating microphones is a blocking
    /// socket round trip, so the shell does it on a thread.
    wants_voice_devices: bool,
    /// The dictionary download's version when this page last read it, so a
    /// progress step or a finish repaints the row without polling the disk.
    dictionary_version: u64,
    /// `spelling::overlay_version` when the dictionary count was last read.
    overlay_version: u64,
    /// `spelling::prefs_version` when the spelling switch/language was last read.
    spelling_prefs_version: u64,
    /// `global_dictation::said` when dictation into other apps was last read.
    other_apps_said: u64,
    app_menu_read: Option<std::sync::mpsc::Receiver<crate::app_menu::Outcome>>,
    /// *Text in pictures and PDFs* (OCR Plan 2.5): the thread that asks the
    /// Store, the state it last answered, and when it was last asked — a
    /// running download is asked about again on a short deadline, and nothing
    /// else polls. `None` under test, where no Store may be dialled.
    reader: Option<reader_link::ReaderLink>,
    reader_state: Option<koru_store_wire::reader::ReaderState>,
    reader_scroll_pending: bool,
    reader_asked_at: Option<std::time::Instant>,
    /// Commands sent and not yet answered: the page looks for the answer on a
    /// short wake, as it does for the app-menu read.
    reader_pending: usize,
    reader_catalog_polls: u32,
    /// The last answer listed an item a person asked to have read (OCR Plan
    /// 3.5): the page asks again, slowly, until none is.
    reader_requested: bool,
}

/// How often a running download of the reader is asked about.
const READER_POLL: std::time::Duration = std::time::Duration::from_millis(500);
/// How often the lists are asked about while a person's *Read again* or *Read
/// all pages* is waiting or under way. A page takes about a second to read.
const READER_REQUEST_POLL: std::time::Duration = std::time::Duration::from_secs(2);
/// While the Store is still reading the reader's catalog: how often, and how
/// many times, the card asks again for the size it would offer.
const READER_CATALOG_POLL: std::time::Duration = std::time::Duration::from_secs(1);
const READER_CATALOG_POLLS: u32 = 10;

/// Where a *could not be read* item lives, from the token the card handed
/// back — for `MainView`, which carries out the navigation.
pub(crate) fn reader_item_target(key: &str) -> Option<koru_workspace_host::NavigationTarget> {
    reader_link::item_target(key)
}

impl Default for SettingsView {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsView {
    pub fn new() -> Self {
        // **Koru's arrangement: the shell keeps the Global link.** It has held
        // one since SP-6b and patches every preference this page moves; a
        // second writer of the same fields would be two windows' worth of race
        // inside one process. The Terminal section has no other reader here, so
        // the surface holds that link itself.
        //
        // Under test it holds neither: a dependency is never compiled with
        // `cfg(test)`, so a guard inside `koru-settings-ui` could not stop this
        // binary's suite from dialling whatever Gateway the machine has running.
        let links = if cfg!(test) {
            SettingsLinks::inert(false, true)
        } else {
            SettingsLinks::terminal_only(
                koru_channel::segment(),
                koru_workspace_host::cli::root_from_args(),
            )
        };
        let mut surface = SettingsSurface::with_links(sections(), links);
        surface.set_lang(crate::format::lang());
        surface.set_renderer(renderer_row());
        surface.set_ai_slot(ai_slot());
        // Koru has panes: *Document fonts* may open its sample beside this tab.
        surface.offer_sample_document(true);
        surface.set_telemetry_consent(koru_workspace_host::telemetry_consent::current().toggle());
        surface.set_profiling(profiling());

        // Read the record again as the page opens: another window may have
        // answered since this process last looked, or the Gateway may not have
        // been answering then. Off the event loop; the maintenance pass pushes
        // what comes back.
        koru_workspace_host::telemetry_consent::refresh();
        let mut reminder_engine = TextEngine::new();
        let reminders = reminders::ReminderSurface::new(&mut reminder_engine);
        let mut view = Self {
            manage: Box::new(crate::manage::ManageView::new()),
            manage_shown: None,
            surface,
            reminder_engine,
            reminders,
            off: None,
            wants_voice_devices: false,
            dictionary_version: 0,
            overlay_version: 0,
            spelling_prefs_version: 0,
            other_apps_said: 0,
            app_menu_read: koru_autostart::app_menu::SUPPORTED.then(crate::app_menu::read),
            reader: None,
            reader_state: None,
            reader_scroll_pending: false,
            reader_asked_at: None,
            reader_pending: 0,
            reader_catalog_polls: 0,
            reader_requested: false,
        };
        // **The world, asked once.** The kill switch and a walk of the model
        // cache — neither may happen on a frame, and neither may happen under
        // `cargo test`, where the cache it would walk is the developer's own.
        if !cfg!(test) {
            // The reader's card is read off the event loop, on a thread of
            // its own; the first answer draws it.
            view.reader =
                reader_link::ReaderLink::start(koru_workspace_host::cli::root_from_args());
            view.ask_reader(reader_link::Command::Refresh);
            view.refresh_voice();
            view.wants_voice_devices = true;
            view.reminders.set_system_week_start(
                koru_workspace_host::environment::preferred_first_day_of_week(),
            );
        }
        view.push_voice_preferences();
        view.push_spelling_preferences();
        view
    }

    /// Whether this page still wants to know which microphones there are.
    pub fn take_wants_voice_devices(&mut self) -> bool {
        std::mem::take(&mut self.wants_voice_devices)
    }

    /// What only the host can do. Drained by the container.
    ///
    /// **The reader's buttons are carried out here**, by this page's own
    /// thread to the Store, and never reach the container: they touch nothing
    /// the container owns — *Turn on*, *Stop*, *Turn off*, *Remove*, and *Read
    /// again* and *Read all pages* on a listed item (OCR Plan 3.5). *Show* on
    /// an item does reach it, because it navigates.
    pub fn take_requests(&mut self) -> Vec<Request> {
        let mut rest = Vec::new();
        for request in self.surface.take_requests() {
            let command = match request {
                Request::TurnOnReader => reader_link::Command::TurnOn,
                Request::StopReaderInstall => reader_link::Command::Stop,
                Request::TurnOffReader => reader_link::Command::TurnOff,
                Request::RemoveReader => reader_link::Command::Remove,
                Request::ReadReaderItemAgain(key) => match reader_link::item_request(&key) {
                    Some((workspace, hash)) => reader_link::Command::ReadAgain { workspace, hash },
                    None => continue,
                },
                Request::ReadAllReaderPages(key) => match reader_link::item_request(&key) {
                    Some((workspace, hash)) => reader_link::Command::ReadAll { workspace, hash },
                    None => continue,
                },
                other => {
                    rest.push(other);
                    continue;
                }
            };
            self.ask_reader(command);
        }
        rest
    }

    fn ask_reader(&mut self, command: reader_link::Command) {
        if self.reader.as_ref().is_some_and(|link| link.send(command)) {
            self.reader_asked_at = Some(std::time::Instant::now());
            self.reader_pending += 1;
        } else {
            // Disconnected or absent reader thread: clear pending deadlines so
            // `reader_deadline` cannot spin on a stale timestamp.
            self.reader_asked_at = None;
            self.reader_pending = 0;
        }
    }

    /// Take the reader's newest answer into the card. `true` when it moved.
    fn take_reader_answer(&mut self) -> bool {
        let Some(answer) = self.reader.as_ref().and_then(reader_link::ReaderLink::take) else {
            return false;
        };
        // `take` keeps the newest of what was waiting, which answers every
        // command sent before it.
        self.reader_pending = 0;
        if answer.state.is_none() {
            // The Store did not answer: the card keeps what it showed.
            return false;
        }
        let row = reader_link::row(&answer);
        self.reader_requested = reader_link::reading_requested(&answer.items);
        self.reader_state = answer.state;
        let changed = self.surface.set_reader(row);
        if self.reader_scroll_pending {
            self.reader_scroll_pending = false;
            return self.surface.scroll_to_reader() || changed;
        }
        changed
    }

    fn reader_deadline(&self) -> Option<std::time::Instant> {
        if self.reader_pending > 0 {
            return Some(std::time::Instant::now() + std::time::Duration::from_millis(50));
        }
        let at = self.reader_asked_at?;
        if reader_link::running(self.reader_state.as_ref()) {
            return Some(at + READER_POLL);
        }
        // A person's request on a listed item: how far it got, and the row
        // going when it finishes (OCR Plan 3.5). Never while none waits.
        if self.reader_requested {
            return Some(at + READER_REQUEST_POLL);
        }
        // A few more reads while the catalog is fetched, then none: a
        // settled card is never polled.
        (reader_link::catalog_pending(self.reader_state.as_ref())
            && self.reader_catalog_polls < READER_CATALOG_POLLS)
            .then(|| at + READER_CATALOG_POLL)
    }

    pub fn scroll_to_reader(&mut self) -> bool {
        self.surface.clear_search();
        self.reader_scroll_pending = true;
        self.ask_reader(reader_link::Command::Refresh);
        self.surface.scroll_to_reader()
    }

    /// *Turn on*, pressed for the person: the welcome page's *turn on text
    /// recognition* starts the download rather than pointing at the button.
    /// Turning on what is on already changes nothing.
    pub fn turn_on_reader(&mut self) {
        self.ask_reader(reader_link::Command::TurnOn);
    }

    /// The coding agents *Agent providers* lists. Answers whether one moved.
    pub fn set_agent_providers(&mut self, rows: Vec<koru_settings_ui::AgentProviderRow>) -> bool {
        self.surface.set_agent_providers(rows)
    }

    /// Each agent's accounts. Answers whether they moved.
    pub fn set_agent_accounts(&mut self, accounts: Vec<koru_settings_ui::AgentAccounts>) -> bool {
        self.surface.set_agent_accounts(accounts)
    }

    /// Which agent's accounts drawer is currently open on *Agent providers*.
    pub fn open_agent_accounts_kind(&self) -> Option<&str> {
        self.surface.open_agent_accounts_kind()
    }

    pub fn set_bots_capacity(&mut self, value: Option<u32>) -> bool {
        self.surface.set_bots_capacity(value)
    }

    /// What the window's Global link holds for the switches this page hands
    /// it to save.
    pub fn adopt_host_switches(&mut self, section: &koru_settings::GlobalSettings) -> bool {
        self.surface.adopt_host_switches(section)
    }

    /// *Link previews* as the window holds it. Answers whether the switch
    /// moved.
    pub fn set_link_previews(&mut self, on: bool) -> bool {
        self.surface.set_link_previews(on)
    }

    #[cfg(test)]
    pub fn link_previews(&self) -> bool {
        self.surface.link_previews()
    }

    /// Where a new chat starts, as *Agent providers* shows it. Answers
    /// whether it moved.
    pub fn set_agent_defaults(&mut self, defaults: koru_settings_ui::AgentDefaults) -> bool {
        self.surface.set_agent_defaults(defaults)
    }

    /// The defaults as the page holds them.
    #[cfg(test)]
    pub fn agent_defaults(&self) -> &koru_settings_ui::AgentDefaults {
        self.surface.agent_defaults()
    }

    /// The account page it shows in place of one of its own.
    pub(crate) fn manage_page(&self) -> Option<crate::manage::Page> {
        self.manage_shown
    }

    /// The page showing.
    pub fn page(&self) -> koru_settings_ui::PageId {
        self.surface.page()
    }

    /// The rows as the page holds them.
    #[cfg(test)]
    pub fn agent_providers(&self) -> &[koru_settings_ui::AgentProviderRow] {
        self.surface.agent_providers()
    }

    /// Show one page from its top — a document's *Global settings* link
    /// lands on Editor.
    pub(crate) fn navigation_scroll(&self) -> f32 {
        self.surface.content_y(0.0)
    }
    pub(crate) fn restore_scroll(&mut self, scroll: f32) {
        self.surface.restore_scroll(scroll);
    }

    pub fn show_page(&mut self, page: koru_settings_ui::PageId) -> bool {
        self.surface.clear_search();
        let changed = self.surface.show_page(page);
        self.layout_manage();
        changed
    }

    /// The keyboard into the search box, its query selected — where `Ctrl+,`
    /// lands.
    pub fn focus_search(&mut self) {
        self.surface.focus_search();
    }

    pub(crate) fn dismiss_menu(&mut self) {
        self.surface.dismiss_menu();
    }

    /// Whether the search box has the keyboard — what the container's test
    /// of the chord reads.
    #[cfg(test)]
    pub fn search_focused(&self) -> bool {
        self.surface.search_focused()
    }

    /// Copy controller-owned reminder state into Koru's host section. This is
    /// presentation only; Store and Agent effects stay in `MainView`.
    pub(crate) fn set_reminder_preferences(
        &mut self,
        model: &crate::reminder_settings::ReminderPreferences,
    ) -> bool {
        self.reminders.set_model(&mut self.reminder_engine, model)
    }

    /// The next typed reminder action for MainView's controller to apply.
    pub(crate) fn take_reminder_intent(&mut self) -> Option<crate::reminder_settings::Intent> {
        self.reminders.take_intent()
    }

    /// Reveal and focus the profile's End of day control after a reminder
    /// expression discovers that the setting is absent.
    pub(crate) fn reveal_reminder_end_of_day(&mut self) -> bool {
        self.surface.show_page(koru_settings_ui::PageId::Reminders);
        self.layout_reminders();
        self.surface.relayout();
        let Some(rect) = self.reminders.focus_end_of_day(&mut self.reminder_engine) else {
            return false;
        };
        self.surface.reveal_content_rect(rect);
        true
    }

    /// Whether the reminder rows are the ones on screen. They are the
    /// Reminders page's, so on any other page — or under an open dropdown
    /// list, which is drawn above them — their last layout is not what a
    /// person sees, and nothing may reach it.
    fn reminders_live(&self) -> bool {
        self.surface.page() == koru_settings_ui::PageId::Reminders && !self.surface.menu_open()
    }

    /// Measure Koru's host-owned section in the shared surface's content
    /// coordinates, then reserve exactly that height in the one scroll model.
    fn layout_reminders(&mut self) {
        self.surface.relayout();
        let Some(slot) = self.surface.host_section_rect() else {
            self.surface.set_host_section_height(0.0);
            return;
        };
        let (vw, vh) = self.surface.viewport();
        self.reminders.set_view(vw, self.surface.content_y(vh));
        let bottom = self.reminders.layout(
            &mut self.reminder_engine,
            slot,
            slot.y,
            crate::format::lang(),
        );
        self.surface
            .set_host_section_height((bottom - slot.y).max(0.0));
    }

    /// The host performed a spelling write, or the tab just opened; the
    /// surface's mirror follows `koru_workspace_host::spelling`'s globals.
    /// The chips are rebuilt with it — Automatic first, then each dictionary
    /// language by endonym — and the D6 sentence appears exactly when
    /// automatic resolves to no dictionary.
    /// Whether the profiling log is being written, as the shell last read
    /// it; `true` when the switch moved.
    pub fn set_profiling(&mut self, on: Option<bool>) -> bool {
        self.surface.set_profiling(on)
    }

    /// This device's telemetry answer, as the shell last read it; `true` when
    /// the switch moved.
    pub fn set_telemetry_consent(&mut self, granted: Option<bool>) -> bool {
        self.surface.set_telemetry_consent(granted)
    }

    /// Whether Koru's app-menu entry is there, as the host just read it.
    pub fn set_app_menu_entry(&mut self, added: Option<bool>) -> bool {
        // An initial read queued before this change must not overwrite it.
        self.app_menu_read = None;
        self.surface.set_app_menu_entry(added)
    }

    pub fn push_spelling_preferences(&mut self) {
        use koru_workspace_host::spelling;
        let ui =
            koru_i18n::Lang::for_system(koru_window::system_locale::system_locale().as_deref());
        let mut languages = vec![(
            koru_settings::LanguageChoice::Automatic,
            koru_i18n::t(ui, koru_i18n::Key::SpellingAutomatic).to_owned(),
        )];
        languages.extend(spelling::SpellLang::ALL.iter().map(|language| {
            (
                koru_settings::LanguageChoice::Tag(language.tag().to_owned()),
                language.endonym().to_owned(),
            )
        }));
        let enabled = spelling::enabled();
        let language = spelling::preferred()
            .map_or(koru_settings::LanguageChoice::Automatic, |l| {
                koru_settings::LanguageChoice::Tag(l.tag().to_owned())
            });
        let effective = spelling::effective_language();
        let note = if enabled && effective.is_none() {
            Some(koru_i18n::t(ui, koru_i18n::Key::SpellingNotAvailable).to_owned())
        } else {
            None
        };
        let missing = effective.filter(|lang| !spelling::dictionary_files_available(*lang));
        self.surface
            .set_spelling(enabled, language, languages, note);
        self.surface
            .set_dictionary(missing.map(|lang| dictionary_row(ui, lang)));
        self.surface
            .set_personal_dictionary_words(spelling::personal_word_count());
        self.dictionary_version = spelling::download::version();
        self.overlay_version = spelling::overlay_version();
        self.spelling_prefs_version = spelling::prefs_version();
    }

    /// The host performed one of the voice writes; the surface's mirror follows
    /// the globals rather than guessing.
    pub fn push_voice_preferences(&mut self) {
        self.surface.set_voice_preferences(
            DictationLanguage::parse(voice_prefs::language_token(voice_prefs::language())),
            DictationInput::parse(voice_prefs::input_token(&voice_prefs::input())),
            DictationTier::parse(voice_prefs::tier().as_str()),
            if voice_prefs::toggle() {
                DictationGesture::Toggle
            } else {
                DictationGesture::PushToTalk
            },
        );
    }

    /// **Take another reading of the model cache.** Called when the shell says a
    /// model was installed or deleted. The kill switch is re-read with it,
    /// deliberately: asking one predicate rather than caching half the answer is
    /// what keeps the four voice surfaces agreeing (Q-V44).
    pub fn refresh_voice(&mut self) {
        if let Some(off) = koru_dictation::off() {
            let off = match off {
                koru_dictation::Off::Switch => VoiceOff::Disabled,
                koru_dictation::Off::Platform => VoiceOff::Platform,
            };
            self.off = Some(off);
            self.surface.set_voice_facts(VoiceFacts {
                blocked: Some(off.line().to_owned()),
                ..VoiceFacts::default()
            });
            return;
        }
        if matches!(self.off, Some(VoiceOff::Disabled | VoiceOff::Platform)) {
            self.off = None;
        }
        let models = koru_workspace_host::voice_install::installed_models();
        self.surface.set_voice_facts(VoiceFacts {
            blocked: self.off.map(|off| off.line().to_owned()),
            languages: language_options(),
            inputs: input_options(),
            input_note: input_note(),
            tiers: ModelTier::ALL
                .iter()
                .map(|tier| (tier_of(*tier), quality_label(*tier).to_owned()))
                .collect(),
            tier_notes: ModelTier::ALL
                .iter()
                .map(|tier| (tier_of(*tier), quality_note(*tier)))
                .collect(),
            model_line: model_line(&models),
            model_action: if models.complete() {
                "Remove".to_owned()
            } else {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::SettingsDownload).to_owned()
            },
            model_removes: models.complete(),
            // **Stopped short, and recorded rather than faked.** The revoke row
            // is built and tested in `koru-settings-ui`; drawing it here needs
            // `koru_workspace_host::voice_install::read_consent` (today
            // `pub(crate)`) and a `revoke_consent` beside it, and SP-7 may not
            // change that crate. See the packet report.
            consent_granted: false,
            consent_line: String::new(),
            consent_action: String::new(),
            chord: koru_keys::show_hint(koru_keys::ShortcutId::Dictate, koru_keys::Section::Menu),
        });
    }

    /// **The worker would not start.** Recorded rather than asked, because
    /// asking means starting one. Only two codes mean *there is no worker*;
    /// every other refusal is about one dictation, and clears the flag so a
    /// machine that recovered does not keep an obsolete sentence.
    pub fn note_refusal(&mut self, code: koru_dictation::ErrorCode) -> bool {
        let broken = matches!(
            code,
            koru_dictation::ErrorCode::WorkerUnavailable
                | koru_dictation::ErrorCode::ProtocolMismatch
        );
        let was = self.off;
        self.off = match (self.off, broken) {
            // The kill switch outranks everything: with it set there is no
            // worker to have failed.
            (Some(VoiceOff::Disabled), _) => Some(VoiceOff::Disabled),
            // Nor with no runtime for this platform.
            (Some(VoiceOff::Platform), _) => Some(VoiceOff::Platform),
            (_, true) => Some(VoiceOff::WorkerUnavailable),
            (_, false) => None,
        };
        if was == self.off {
            return false;
        }
        if !cfg!(test) {
            self.refresh_voice();
        }
        true
    }

    /// **Read `renderer.conf` again** after the host wrote a pick, so the row
    /// shows what is stored rather than what was pressed: a write that failed
    /// leaves the old backend showing, which is the truth. One small file,
    /// read once per pick — the same moment the write already happens.
    pub(crate) fn refresh_renderer(&mut self) {
        self.surface.set_renderer(renderer_row());
    }

    /// The host cycled the canvas colour and hands back what it landed on.
    pub fn set_canvas_background(&mut self, background: Option<[u8; 4]>) {
        self.surface.set_canvas_background(background);
    }

    /// **The four values the container owns a copy of, read back.**
    ///
    /// Nothing in the running app asks: `capture` writes them into `Settings`
    /// and the surface is what draws them. They exist for the container's test
    /// that a Settings tab opened an hour into a session starts from what is
    /// stored rather than from the defaults — the failure that made a late tab
    /// write the defaults back over the real values.
    #[cfg(test)]
    pub fn canvas_background(&self) -> Option<[u8; 4]> {
        self.surface.canvas_background()
    }

    #[cfg(test)]
    pub fn view_mode(&self) -> koru_draw::theme::ViewMode {
        self.surface.view_mode()
    }

    #[cfg(test)]
    pub fn pinned_show_title(&self) -> bool {
        self.surface.pinned_show_title()
    }

    #[cfg(test)]
    pub fn close_behavior(&self) -> koru_window::CloseBehavior {
        close_behavior_of(self.surface.close_behavior())
    }

    #[cfg(test)]
    pub(crate) fn reminder_end_of_day_focused(&self) -> bool {
        self.reminders.end_of_day_focused()
    }

    /// Whether the End of day field is on the Reminders page and inside the
    /// visible part of it — what "revealed" means, whatever the scroll it took.
    #[cfg(test)]
    pub(crate) fn end_of_day_on_screen(&self) -> bool {
        let Some(rect) = self.reminders.end_of_day_rect() else {
            return false;
        };
        let top = self.surface.content_y(0.0);
        let (_, h) = self.surface.viewport();
        self.surface.page() == koru_settings_ui::PageId::Reminders
            && rect.y >= top
            && rect.y + rect.h <= top + h
    }

    // **No wake proxy here, deliberately.** `SettingsSurface::on_update` exists
    // for a host that has one; a pane inside Koru does not — the event-loop
    // proxy belongs to the shell. Convergence reaches this tab through
    // `maintenance_deadline` / `maintain` instead, which is a `try_recv` and a
    // clock comparison rather than a wake.

    #[cfg(test)]
    pub(crate) fn surface_mut(&mut self) -> &mut SettingsSurface {
        &mut self.surface
    }
}

impl View for SettingsView {
    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.manage_visible() && self.manage.modal_open() {
            return self.manage.key(_ws, key, text, mods);
        }
        if *key == Key::Named(winit::keyboard::NamedKey::Escape)
            && self.surface.key(key, text, mods)
        {
            return true;
        }
        if self.manage_visible() && !self.surface.search_focused() {
            return self.manage.key(_ws, key, text, mods);
        }
        (self.reminders_live()
            && self
                .reminders
                .key(&mut self.reminder_engine, key, text, mods))
            || self.surface.key(key, text, mods)
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        self.layout_manage();
        if self.manage_point(x, y) {
            self.surface.blur_search();
            return self.manage.mouse_down(_ws, x, y, _ctrl);
        }
        let content_y = self.surface.content_y(y);
        (self.reminders_live()
            && self
                .reminders
                .press(&mut self.reminder_engine, x, content_y))
            || {
                let changed = self.surface.mouse_down(x, y);
                self.layout_manage();
                changed
            }
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let manage_moved = self.manage_visible() && self.manage.mouse_move(x, y);
        let content_y = self.surface.content_y(y);
        let reminder_moved = self.reminders_live()
            && self
                .reminders
                .move_pointer(&mut self.reminder_engine, x, content_y);
        self.surface.mouse_move(x, y) || reminder_moved || manage_moved
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        let released = self.manage_visible() && self.manage.mouse_up(_ws);
        self.reminders.release() || self.surface.mouse_up() || released
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.manage_point(x, y) {
            return self.manage.mouse_double_click(_ws, x, y);
        }
        let content_y = self.surface.content_y(y);
        (self.reminders_live()
            && self
                .reminders
                .double_click(&mut self.reminder_engine, x, content_y))
            || self.surface.mouse_double_click(x, y)
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if self.manage_point(
            self.surface.pointer_position().0,
            self.surface.pointer_position().1,
        ) {
            self.manage.scroll_by(delta);
        } else {
            self.surface.scroll_by(delta);
        }
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.surface.set_viewport(w, h);
        self.layout_manage();
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.manage_point(
            self.surface.pointer_position().0,
            self.surface.pointer_position().1,
        ) {
            return self.manage.cursor_icon();
        }
        if self.reminders_live() && self.reminders.hot() {
            koru_ui::cursor::PRESS
        } else {
            self.surface.cursor_icon()
        }
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {
        // Settings names no document and no workspace, so a workspace switch
        // invalidates nothing here — which is exactly what the charter says.
    }

    fn invalidate(&mut self) {
        self.surface.invalidate();
        self.manage.invalidate();
        self.reminder_engine.clear_pill_cache();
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
        self.manage.set_client(_workspace.store_client());
        self.sync_navigation();
        self.layout_reminders();
        self.layout_manage();
        self.surface.draw(scene, root);
        if self.manage_visible() {
            self.manage
                .draw(scene, _workspace, _images, root, _caret_on, _pointer);
            return;
        }
        let reminders = &mut self.reminders;
        let engine = &mut self.reminder_engine;
        self.surface
            .draw_host_section(scene, root, |scene, root, slot| {
                reminders.draw(scene, root, engine, slot, crate::format::lang());
            });
    }

    fn restore(&mut self, _ws: &Workspace, settings: &Settings) {
        self.manage.restore(_ws, settings);
        self.adopt_preferences(settings);
        theme::set_caret_color_for(false, settings.caret_color);
        theme::set_caret_color_for(true, settings.caret_color_dark);
        koru_draw::icons::set_icon_pack_setting(settings.icon_pack);
        theme::set_caret_width(settings.caret_width);
        theme::set_caret_height(settings.caret_height);
    }

    /// **The four values this surface keeps a field of.** Everything else it
    /// draws reads a process global and repaints itself. Without this the next
    /// `capture` would write the stale copy straight back over an authoritative
    /// change — in two windows, forever, each undoing the other.
    fn adopt_preferences(&mut self, settings: &Settings) {
        self.surface.adopt_preferences(
            settings.view_mode,
            settings.canvas_bg,
            settings.pinned_show_title,
            close_behavior_to(settings.close_behavior),
        );
        // Not captured back: the window holds it, and its press reaches the
        // window as a request.
        self.surface.set_link_previews(settings.link_previews);
        self.push_voice_preferences();
    }

    fn capture(&self, settings: &mut Settings) {
        self.manage.capture(settings);
        settings.view_mode = self.surface.view_mode();
        settings.pinned_show_title = self.surface.pinned_show_title();
        settings.canvas_bg = self.surface.canvas_background();
        settings.caret_color = theme::caret_color_for(false);
        settings.caret_color_dark = theme::caret_color_for(true);
        settings.icon_pack = koru_draw::icons::chosen_pack();
        settings.caret_width = theme::caret_width();
        settings.caret_height = theme::caret_height();
    }

    fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        self.maintenance_clock().map(|(at, _)| at)
    }

    fn maintenance_clock(&self) -> Option<(std::time::Instant, &'static str)> {
        [
            self.surface
                .maintenance_deadline()
                .map(|at| (at, "settings:links")),
            self.manage.maintenance_clock(),
            self.reader_deadline().map(|at| (at, "settings:reader")),
            self.app_menu_read.as_ref().map(|_| {
                (
                    std::time::Instant::now() + std::time::Duration::from_millis(50),
                    "settings:app_menu",
                )
            }),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|(at, _)| *at)
    }

    fn maintain(&mut self, _ws: &mut WorkspaceDoc, _now: std::time::Instant) -> bool {
        let manage_changed = self.manage.maintain(_ws, _now);
        self.sync_navigation();
        // A dictionary download moved (progress, finished, failed): re-read
        // the spelling row. An atomic compare when nothing moved.
        // …or the personal dictionary or spell-check preference changed (e.g.
        // a word taught, cleared, or *Disable spell check* from a document menu).
        let downloaded = koru_workspace_host::spelling::download::version()
            != self.dictionary_version
            || koru_workspace_host::spelling::overlay_version() != self.overlay_version
            || koru_workspace_host::spelling::prefs_version() != self.spelling_prefs_version;
        if downloaded {
            self.push_spelling_preferences();
        }
        // The Agent said again what it holds for dictation into other apps.
        let said = crate::global_dictation::said();
        let other_apps = said != self.other_apps_said;
        if other_apps {
            self.other_apps_said = said;
            self.surface.set_other_apps(crate::global_dictation::get());
        }
        // The Terminal section's link, and the liveness the read-only state
        // reads off it. Never blocks: a `try_recv` and a clock comparison.
        let app_menu = self
            .app_menu_read
            .as_ref()
            .and_then(|reply| match reply.try_recv() {
                Ok(outcome) => Some(outcome.added),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        let app_menu_changed = app_menu.is_some_and(|added| self.set_app_menu_entry(added));
        if self
            .reader_deadline()
            .is_some_and(|due| due <= std::time::Instant::now())
        {
            if !reader_link::running(self.reader_state.as_ref()) {
                self.reader_catalog_polls += 1;
            }
            self.ask_reader(reader_link::Command::Refresh);
        }
        let reader_moved = self.take_reader_answer();
        let polled = self.surface.poll();
        // What this page shows is what open terminals should draw — a press
        // here reaches them now, not after the authority's round trip.
        crate::terminal_prefs::adopt(self.surface.terminal());
        polled || downloaded || other_apps || app_menu_changed || reader_moved || manage_changed
    }

    fn dictation_refused(&mut self, refusal: koru_dictation::Refusal) -> bool {
        self.note_refusal(refusal.code)
    }

    fn voice_models_changed(&mut self) -> bool {
        if cfg!(test) {
            return false;
        }
        self.refresh_voice();
        true
    }
}

// ------------------------------------------------------------ the readings

/// **The renderer passthrough, in this process's own tokens.**
///
/// `renderer.conf` is exempt from the settings authority (ADR-266) and
/// `koru-window` is its sole writer, so the surface is handed opaque strings
/// and hands one back. macOS has one backend — Metal — so the row is absent
/// there rather than being a control with nothing to control.
fn renderer_row() -> RendererRow {
    if cfg!(target_os = "macos") {
        return RendererRow::none();
    }
    RendererRow {
        label: "Graphics renderer".to_owned(),
        note: "Only change if you see drawing glitches. Applies next time Koru starts.".to_owned(),
        options: koru_window::RendererBackend::ALL
            .iter()
            .map(|backend| (backend.key().to_owned(), backend_label(*backend).to_owned()))
            .collect(),
        current: koru_window::RendererBackend::load().key().to_owned(),
    }
}

/// The names people know these by, not the tokens they are stored as.
fn backend_label(backend: koru_window::RendererBackend) -> &'static str {
    match backend {
        koru_window::RendererBackend::Auto => "Auto",
        koru_window::RendererBackend::Dx12 => "DirectX 12",
        koru_window::RendererBackend::Vulkan => "Vulkan",
        koru_window::RendererBackend::Gl => "OpenGL",
    }
}

/// **Write it, and say so both ways.** This is the one setting whose effect
/// arrives a whole launch later: when the next start draws on a different
/// backend — or crashes on one — the log has to say that somebody asked for it,
/// and a write that failed has to be distinguishable from a choice that never
/// took. Whether a different backend was recorded: what makes a restart worth
/// offering.
pub(crate) fn set_renderer_backend(token: &str) -> bool {
    let wanted = koru_window::RendererBackend::ALL
        .iter()
        .copied()
        .find(|backend| backend.key() == token);
    let Some(backend) = wanted else {
        return false;
    };
    let previous = koru_window::RendererBackend::load();
    if backend == previous {
        return false;
    }
    match backend.store() {
        Ok(()) => {
            tracing::info!(
                target: "koru::settings",
                from = previous.key(),
                to = backend.key(),
                "renderer backend changed; it applies on the next launch"
            );
            true
        }
        Err(error) => {
            tracing::error!(
                target: "koru::settings",
                to = backend.key(),
                %error,
                "the renderer backend could not be recorded; the next launch keeps the old one"
            );
            false
        }
    }
}

/// The AI section's slot. The provider rows live in `koru-ai-ui`, where they
/// are private to `ChatSurface` and drawn at fixed offsets into its own
/// viewport; moving them would change where an AI provider is configured, and
/// this packet changes no behavior beyond the re-homing. So Settings names the
/// section and offers the way in.
fn ai_slot() -> AiSlot {
    AiSlot {
        note: "Managed in Koru AI. Koru works fine without it.".to_owned(),
        action: Some("Open Koru AI…".to_owned()),
    }
}

/// Every language a picker offers: *detect it* first, then the eight in
/// `koru_i18n::Lang::ALL`'s order, each named in itself. A person who has
/// expressed no preference is not saying English.
fn language_options() -> Vec<(DictationLanguage, String)> {
    let mut out = vec![(
        DictationLanguage::parse(DictationLanguage::AUTO),
        "Detect automatically".to_owned(),
    )];
    out.extend(VoiceLanguage::ALL.into_iter().map(|language| {
        (
            DictationLanguage::parse(voice_prefs::language_token(Requested::Fixed(language))),
            language.endonym().to_owned(),
        )
    }));
    out
}

/// *System default* first, then what the worker last said it could see, then —
/// if it is not among them — the device somebody remembered. The remembered one
/// is kept precisely *because* it is missing: dropping it would move the
/// selection with nothing to put it back with.
fn input_options() -> Vec<(DictationInput, String)> {
    let mut out = vec![(
        DictationInput::parse(DictationInput::SYSTEM_DEFAULT),
        "System default".to_owned(),
    )];
    let known = koru_workspace_host::voice_devices::known();
    out.extend(known.iter().map(|device| {
        (
            DictationInput::parse(voice_prefs::input_token(&InputChoice::named(&device.name))),
            device.name.clone(),
        )
    }));
    if let Some(wanted) = voice_prefs::input().name()
        && !known.iter().any(|device| device.name == wanted)
    {
        out.push((
            DictationInput::parse(voice_prefs::input_token(&InputChoice::named(wanted))),
            wanted.to_owned(),
        ));
    }
    out
}

/// Exactly one situation produces a sentence: a remembered device the worker
/// has looked for and not found. Not an error, and not a correction — the
/// choice is left where it was, so a headset that wakes up is used again.
fn input_note() -> Option<String> {
    let missing = koru_workspace_host::voice_devices::resolution()
        .missing()?
        .to_owned();
    Some(format!(
        "{missing} is not connected. Using the system default until it is."
    ))
}

fn quality_label(tier: ModelTier) -> &'static str {
    match tier {
        ModelTier::Compact => "Compact",
        ModelTier::HighAccuracy => "High accuracy",
    }
}

/// **The size is the descriptor's, never a literal**, and the live-versus-final
/// difference is the substance: Whisper transcribes a finished utterance, so
/// words appear when you stop, while Nemotron revises as you speak. Nothing
/// here claims either is more accurate.
fn quality_note(tier: ModelTier) -> String {
    let behaviour = match tier {
        ModelTier::Compact => "Words appear when you finish speaking.",
        ModelTier::HighAccuracy => "Words appear as you speak.",
    };
    match koru_workspace_host::voice_install::tier_megabytes(tier) {
        Some(megabytes) => format!("{} — {} MB. {behaviour}", quality_label(tier), megabytes),
        // No size rather than a guessed one: nothing has read a descriptor yet.
        None => format!("{} — {behaviour}", quality_label(tier)),
    }
}

/// The missing-dictionary row: what is missing and its size, how far a
/// download has got, or why the last one stopped.
fn dictionary_row(
    ui: koru_i18n::Lang,
    lang: koru_workspace_host::spelling::SpellLang,
) -> koru_settings_ui::DictionaryRow {
    use koru_workspace_host::spelling::download::{self, State};
    let megabytes = |bytes: u64| format!("{:.1}", bytes as f64 / 1_000_000.0);
    let size = koru_workspace_host::spelling::sources::download_bytes(lang);
    match download::state() {
        State::Running {
            lang: running,
            received,
            total,
        } if running == lang => koru_settings_ui::DictionaryRow {
            line: koru_i18n::fill(
                koru_i18n::t(ui, koru_i18n::Key::SettingsDictionaryProgress),
                &[lang.endonym(), &megabytes(received), &megabytes(total)],
            ),
            action: None,
        },
        State::Failed { lang: failed, .. } if failed == lang => koru_settings_ui::DictionaryRow {
            line: koru_i18n::fill(
                koru_i18n::t(ui, koru_i18n::Key::SettingsDictionaryDownloadFailed),
                &[lang.endonym()],
            ),
            action: Some(koru_i18n::t(ui, koru_i18n::Key::TryAgain).to_owned()),
        },
        _ => koru_settings_ui::DictionaryRow {
            line: format!(
                "{} \u{2014} {} ({} MB).",
                koru_i18n::t(ui, koru_i18n::Key::SpellingDictionaryFilesMissing),
                lang.endonym(),
                megabytes(size)
            ),
            action: Some(koru_i18n::t(ui, koru_i18n::Key::SettingsDictionaryDownload).to_owned()),
        },
    }
}

/// Derived, every time it is drawn, from the reading — never from a stored flag.
fn model_line(models: &koru_workspace_host::voice_install::VoiceModels) -> String {
    if !models.installed() {
        return "Not downloaded yet — download it to use voice input.".to_owned();
    }
    if !models.complete() {
        return format!(
            "Partly installed · {} MB; one model still needed",
            koru_voice_consent::megabytes(models.bytes)
        );
    }
    format!(
        "Installed · {} MB",
        koru_voice_consent::megabytes(models.bytes)
    )
}

fn tier_of(tier: ModelTier) -> DictationTier {
    DictationTier::parse(tier.as_str())
}

pub(crate) fn tier_from(tier: DictationTier) -> ModelTier {
    voice_prefs::parse_tier(tier.token())
}

pub(crate) fn language_from(language: &DictationLanguage) -> Requested {
    voice_prefs::parse_language(language.token())
}

pub(crate) fn input_from(input: &DictationInput) -> InputChoice {
    voice_prefs::parse_input(input.token())
}

pub(crate) fn close_behavior_of(choice: CloseBehaviorChoice) -> koru_window::CloseBehavior {
    match choice {
        CloseBehaviorChoice::Ask => koru_window::CloseBehavior::Ask,
        CloseBehaviorChoice::Background => koru_window::CloseBehavior::Background,
        CloseBehaviorChoice::Quit => koru_window::CloseBehavior::Quit,
    }
}

fn close_behavior_to(behavior: koru_window::CloseBehavior) -> CloseBehaviorChoice {
    match behavior {
        koru_window::CloseBehavior::Ask => CloseBehaviorChoice::Ask,
        koru_window::CloseBehavior::Background => CloseBehaviorChoice::Background,
        koru_window::CloseBehavior::Quit => CloseBehaviorChoice::Quit,
    }
}

/// The Settings sections this build shows: Koru's, minus the Koru AI
/// providers card without Koru AI and the Reminders page without reminders
/// (`koru_features`, guide/contributing/FEATURE-FLAGS.md). The host decides; the
/// settings crate only draws what it is given.
pub(crate) fn sections() -> Sections {
    Sections {
        ai: koru_features::ai(),
        reminders: koru_features::reminders(),
        ..Sections::koru()
    }
}

/// Whether the profiling log is on, or `None` when there is no logs folder to
/// keep it in.
pub(crate) fn profiling() -> Option<bool> {
    logs_store_root().map(|root| koru_log::profile::enabled(&root))
}

/// Turn the profiling log on or off for every Koru process, and answer what
/// the switch now reads: a write that failed leaves it where it was.
pub(crate) fn set_profiling(on: bool) -> Option<bool> {
    let root = logs_store_root()?;
    if let Err(error) = koru_log::profile::set_enabled(&root, on) {
        tracing::warn!(%error, on, "the profiling switch could not be written");
    } else {
        tracing::info!(on, "profiling switched");
    }
    Some(koru_log::profile::enabled(&root))
}

/// The store folder this launch logs under: inside the root it was started
/// with, or the channel's own. The same choice `main` makes for `koru.log`,
/// so the profiling switch and a report's logs come from the folder the
/// running processes actually write to.
pub(crate) fn logs_store_root() -> Option<std::path::PathBuf> {
    koru_workspace_host::cli::store_root_from_args().or_else(koru_channel::store_root)
}
