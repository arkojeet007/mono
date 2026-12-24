// SPDX-License-Identifier: MPL-2.0

//! The menu, as a pure function of what the tray has been told.
//!
//! **One menu for every platform.** Windows and macOS keep native items equal
//! to these rows (`native`), and Linux answers its host with them (`linux`),
//! so no platform can say something the others do not. A test can hold the
//! whole menu as a value, which matters for a surface no test can open.
//!
//! ## What is where
//!
//! The first rows are what a person does every day: the Launcher, Koru's
//! window, the open workspaces, Voice. Everything that describes the machine
//! (the Store, the relay, where the data is, who opens `koru://` links) is
//! under **Advanced**. **Quit** is last and unconditional: an agent nobody can
//! see must still be stoppable.
//!
//! ## Readings and actions
//!
//! A row that only says something is drawn greyed and raises nothing
//! ([`MenuRow::reading`]). A row is left out when it could do nothing here,
//! and never shown dead: no backup without a folder picker, no link rows where
//! links cannot be registered, no microphone before Voice is set up.

use super::{RelayRow, Shortcut, VoiceMenu, VoiceRow, relay_row};
use crate::event::TrayAsk;
use crate::registry::OpenWorkspace;
use koru_i18n::tray::{Key as Word, t};
use koru_network_iroh::RelayConnectionStatus;
use koru_url_scheme::Registration;

/// Everything the menu is drawn from. Each field is what one of `Tray`'s
/// setters reports.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct MenuState {
    /// The menu's language, decided once when the icon is shown.
    pub(crate) lang: koru_i18n::Lang,
    pub(crate) surfaces: Surfaces,
    pub(crate) shortcut: Shortcut,
    /// `None` until supervision first reports.
    pub(crate) store_running: Option<bool>,
    pub(crate) voice: VoiceMenu,
    pub(crate) dictation_shortcut: Shortcut,
    pub(crate) workspaces: Vec<OpenWorkspace>,
    /// `None` while this agent has no device network to switch.
    pub(crate) relay: Option<bool>,
    pub(crate) relay_status: RelayConnectionStatus,
    /// Who opens `koru://` links.
    pub(crate) links: Registration,
    /// The `koru` terminal command and File Explorer's right-click menus:
    /// `None` until the first registry read answers.
    pub(crate) folders: Option<Result<koru_url_scheme::directory_integration::State, String>>,
    /// Turning those menus on or off is under way: both rows wait for it.
    pub(crate) folders_busy: bool,
    /// Which build this is, and whether it has a release-notes page to open.
    pub(crate) about: String,
    pub(crate) about_enabled: bool,
}

/// What this build and this platform can show, as a value, so a test can
/// build any of them without touching process state.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) struct Surfaces {
    /// `koru_features::reminders()`.
    pub(crate) reminders: bool,
    /// A folder can be chosen for a backup of the Store. Windows only: the
    /// picker is `rfd`, which this crate links there alone.
    pub(crate) backup: bool,
    /// `koru://` links can be registered from here. Windows only.
    pub(crate) links: bool,
    /// The terminal command and right-click menus can be switched from here.
    /// Windows only.
    pub(crate) folders: bool,
}

impl Surfaces {
    /// What this build shows on this platform.
    pub(crate) fn here() -> Surfaces {
        Surfaces {
            reminders: koru_features::reminders(),
            backup: cfg!(windows),
            links: cfg!(windows),
            folders: cfg!(windows),
        }
    }
}

/// One row of the menu, before it is a native item.
///
/// **`ask` is what pressing raises, and `None` is a reading.** A greyed row
/// raises nothing, whatever it carries.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum MenuRow {
    Separator,
    Item {
        label: String,
        enabled: bool,
        ask: Option<TrayAsk>,
        /// The registered chord, as the registration reported it
        /// (`Ctrl+Shift+K`). Each platform draws it its own way, and writes it
        /// into the text when it cannot.
        shortcut: Option<String>,
    },
    Check {
        label: String,
        enabled: bool,
        checked: bool,
        ask: TrayAsk,
    },
    Submenu {
        label: String,
        rows: Vec<MenuRow>,
    },
}

impl MenuRow {
    /// A pressable row.
    pub(crate) fn action(label: impl Into<String>, ask: TrayAsk) -> MenuRow {
        MenuRow::Item {
            label: label.into(),
            enabled: true,
            ask: Some(ask),
            shortcut: None,
        }
    }

    /// A row that says something and cannot be pressed.
    pub(crate) fn reading(label: impl Into<String>) -> MenuRow {
        MenuRow::Item {
            label: label.into(),
            enabled: false,
            ask: None,
            shortcut: None,
        }
    }

    fn submenu(label: impl Into<String>, rows: Vec<MenuRow>) -> MenuRow {
        MenuRow::Submenu {
            label: label.into(),
            rows,
        }
    }
}

/// The whole menu.
pub(crate) fn tray_menu(state: &MenuState) -> Vec<MenuRow> {
    let lang = state.lang;
    let mut rows = vec![
        launcher_row(state),
        MenuRow::action(t(lang, Word::OpenKoru), TrayAsk::Restore),
    ];
    if state.surfaces.reminders {
        rows.push(MenuRow::action(
            koru_i18n::t(lang, koru_i18n::Key::ReminderAll),
            TrayAsk::Reminders,
        ));
    }
    rows.push(MenuRow::submenu(
        t(lang, Word::Workspaces),
        workspace_rows(state),
    ));
    rows.push(MenuRow::submenu(t(lang, Word::Voice), voice_rows(state)));
    rows.push(MenuRow::Separator);
    rows.push(MenuRow::submenu(
        t(lang, Word::Advanced),
        advanced_rows(state),
    ));
    rows.push(MenuRow::Separator);
    rows.push(MenuRow::action(
        t(lang, Word::CheckForUpdates),
        TrayAsk::CheckForUpdates,
    ));
    rows.push(MenuRow::action(
        t(lang, Word::SendFeedback),
        TrayAsk::SendFeedback,
    ));
    // **A build with no page gets a row that cannot be pressed.** The version
    // is still readable, which is the point of the row, and there is no page
    // to open that would not be found.
    rows.push(MenuRow::Item {
        label: state.about.clone(),
        enabled: state.about_enabled,
        ask: Some(TrayAsk::About),
        shortcut: None,
    });
    rows.push(MenuRow::Separator);
    rows.push(MenuRow::action(t(lang, Word::Quit), TrayAsk::Quit));
    rows
}

/// *Open Launcher*, with the chord this agent holds.
///
/// **The chord comes from the registration**, never from a constant: the
/// second agent on a machine holds another one, and a menu that names a chord
/// nobody registered is a lie told by the only surface a person can consult.
/// Until the registration answers the row names none.
fn launcher_row(state: &MenuState) -> MenuRow {
    let (label, shortcut) = match &state.shortcut {
        Shortcut::Unknown => (Word::OpenLauncher, None),
        Shortcut::Chord(chord) => (Word::OpenLauncher, Some(chord.clone())),
        Shortcut::Absent => (Word::OpenLauncherNoShortcut, None),
    };
    MenuRow::Item {
        label: t(state.lang, label).to_owned(),
        enabled: true,
        ask: Some(TrayAsk::Search),
        shortcut,
    }
}

/// *New window*, then the workspaces that have a window.
fn workspace_rows(state: &MenuState) -> Vec<MenuRow> {
    let mut rows = vec![MenuRow::action(
        t(state.lang, Word::NewWindow),
        TrayAsk::NewWindow,
    )];
    if !state.workspaces.is_empty() {
        rows.push(MenuRow::Separator);
    }
    rows.extend(
        state
            .workspaces
            .iter()
            .map(|row| MenuRow::action(row.label.clone(), TrayAsk::OpenWorkspace(row.connection))),
    );
    rows
}

/// What Voice is doing, what it can do next, and its microphone.
///
/// **Only what applies.** Before Voice is set up there is one line and the way
/// to set it up. The line for a dictation in progress and the sentence of an
/// error stand there only while there is one.
fn voice_rows(state: &MenuState) -> Vec<MenuRow> {
    let lang = state.lang;
    let voice = &state.voice;
    let act = match voice.row {
        VoiceRow::Unavailable(off) => return vec![MenuRow::reading(unavailable_line(off, lang))],
        VoiceRow::NotInstalled { .. } => Word::VoiceSetUp,
        VoiceRow::Downloading { .. } => Word::VoiceShowDownload,
        VoiceRow::Installed => Word::VoiceStart,
    };
    let installed = matches!(voice.row, VoiceRow::Installed);
    let mut rows = Vec::new();
    if let Some(live) = voice.worker.as_ref().and_then(|w| live_line(w.state)) {
        rows.push(MenuRow::reading(t(lang, live)));
    }
    rows.push(MenuRow::reading(summary_line(voice, lang)));
    if installed && let Shortcut::Chord(chord) = &state.dictation_shortcut {
        rows.push(MenuRow::reading(koru_i18n::fill(
            t(lang, Word::VoiceShortcut),
            &[chord],
        )));
    }
    if let Some(code) = voice.worker.as_ref().and_then(|w| w.last_error) {
        rows.push(MenuRow::reading(koru_i18n::t(lang, code.sentence_key())));
    }
    rows.push(MenuRow::Separator);
    rows.push(MenuRow::action(t(lang, act), TrayAsk::Voice));
    rows.push(MenuRow::action(
        t(lang, Word::VoiceSettings),
        TrayAsk::VoiceSettings,
    ));
    if installed {
        rows.push(MenuRow::Separator);
        rows.push(MenuRow::submenu(
            koru_i18n::fill(t(lang, Word::Microphone), &[&input_name(voice, lang)]),
            input_rows(voice, lang),
        ));
    }
    rows
}

fn live_line(state: koru_voice::State) -> Option<Word> {
    match state {
        koru_voice::State::Idle => None,
        koru_voice::State::Loading => Some(Word::VoiceStarting),
        koru_voice::State::Listening => Some(Word::VoiceListening),
        koru_voice::State::Finalising => Some(Word::VoiceFinishing),
    }
}

fn unavailable_line(off: koru_voice::Off, lang: koru_i18n::Lang) -> String {
    match off {
        koru_voice::Off::Platform => koru_i18n::t(lang, koru_i18n::Key::VoiceNotOnLinuxYet),
        koru_voice::Off::Switch => t(lang, Word::VoiceSwitchedOff),
    }
    .to_owned()
}

/// The one line that says where Voice stands.
///
/// **A quality, never a model's name.** Settings offers *Compact* and *High
/// accuracy*, so that is what the menu says is installed; which model serves a
/// quality can change with a release.
fn summary_line(voice: &VoiceMenu, lang: koru_i18n::Lang) -> String {
    match &voice.row {
        VoiceRow::Unavailable(off) => unavailable_line(*off, lang),
        VoiceRow::NotInstalled { megabytes: None } => t(lang, Word::VoiceNotSetUp).to_owned(),
        VoiceRow::NotInstalled {
            megabytes: Some(megabytes),
        } => koru_i18n::fill(t(lang, Word::VoiceNotSetUpSize), &[&megabytes.to_string()]),
        VoiceRow::Downloading { percent } => {
            koru_i18n::fill(t(lang, Word::VoiceDownloading), &[&percent.to_string()])
        }
        VoiceRow::Installed => {
            let mut parts = vec![t(lang, Word::VoiceReady).to_owned()];
            if !voice.installed.is_empty() {
                let qualities: Vec<&str> = voice
                    .installed
                    .iter()
                    .map(|tier| {
                        t(
                            lang,
                            match tier {
                                koru_voice_models::ModelTier::Compact => Word::VoiceCompact,
                                koru_voice_models::ModelTier::HighAccuracy => {
                                    Word::VoiceHighAccuracy
                                }
                            },
                        )
                    })
                    .collect();
                parts.push(qualities.join(" + "));
            }
            if voice.worker.as_ref().is_some_and(|w| w.model_loaded) {
                parts.push(t(lang, Word::VoiceInMemory).to_owned());
            }
            parts.join(" · ")
        }
    }
}

/// The chosen microphone by name. One that is remembered and not connected
/// says so, because dictation will not hear it.
fn input_name(voice: &VoiceMenu, lang: koru_i18n::Lang) -> String {
    match voice.input.name() {
        None => t(lang, Word::SystemDefault).to_owned(),
        Some(name) if voice.devices.iter().any(|d| d.name == name) => name.to_owned(),
        Some(name) => koru_i18n::fill(t(lang, Word::NotConnected), &[name]),
    }
}

/// *System default*, every microphone that is connected, and the remembered
/// one when it is not. Exactly one is ticked.
fn input_rows(voice: &VoiceMenu, lang: koru_i18n::Lang) -> Vec<MenuRow> {
    let chosen = &voice.input;
    let check = |label: String, choice: koru_voice::InputChoice| MenuRow::Check {
        label,
        enabled: true,
        checked: &choice == chosen,
        ask: TrayAsk::ChooseVoiceInput(choice),
    };
    let mut rows = vec![check(
        t(lang, Word::SystemDefault).to_owned(),
        koru_voice::InputChoice::SystemDefault,
    )];
    for device in &voice.devices {
        rows.push(check(
            device.name.clone(),
            koru_voice::InputChoice::named(&device.name),
        ));
    }
    if let Some(wanted) = chosen.name()
        && !voice.devices.iter().any(|d| d.name == wanted)
    {
        rows.push(check(input_name(voice, lang), chosen.clone()));
    }
    rows
}

/// What describes the machine and not the day's work.
fn advanced_rows(state: &MenuState) -> Vec<MenuRow> {
    let lang = state.lang;
    let mut rows = vec![
        MenuRow::reading(t(
            lang,
            match state.store_running {
                None => Word::StoreChecking,
                Some(true) => Word::StoreRunning,
                Some(false) => Word::StoreStopped,
            },
        )),
        MenuRow::action(t(lang, Word::StoreStats), TrayAsk::OpenStoreStats),
    ];
    if state.surfaces.backup {
        rows.push(MenuRow::action(
            t(lang, Word::StoreBackup),
            TrayAsk::BackupStore,
        ));
    }
    rows.push(MenuRow::Separator);
    // **The relay switch**: on or off for this device, and nothing else. An
    // agent whose device network never started has nothing to switch, so the
    // row is greyed.
    let RelayRow { checked, enabled } = relay_row(state.relay);
    rows.push(MenuRow::Check {
        label: relay_label(state),
        enabled,
        checked,
        ask: TrayAsk::ToggleRelay,
    });
    rows.push(MenuRow::Separator);
    rows.push(MenuRow::action(
        t(lang, Word::GatewayDocs),
        TrayAsk::OpenGatewayDocs,
    ));
    rows.push(MenuRow::Separator);
    rows.push(MenuRow::submenu(
        t(lang, Word::DataFolders),
        vec![
            MenuRow::action(t(lang, Word::KoruRoot), TrayAsk::OpenLocation),
            MenuRow::action(t(lang, Word::StoreFolder), TrayAsk::OpenStoreLocation),
            MenuRow::action(t(lang, Word::LocalData), TrayAsk::OpenLocalDataLocation),
            MenuRow::action(t(lang, Word::RemoteData), TrayAsk::OpenSharedLocation),
        ],
    ));
    if state.surfaces.links && state.links != Registration::Unsupported {
        rows.push(MenuRow::Separator);
        rows.push(MenuRow::reading(links_line(&state.links, lang)));
        rows.push(links_action(&state.links, lang));
    }
    if state.surfaces.folders {
        rows.push(MenuRow::Separator);
        rows.extend(folder_rows(state));
    }
    rows
}

/// The terminal command and right-click menus: what they reach now, which build
/// owns them, and the switch. Until the registry has answered, the rows say
/// so and neither switch can be pressed.
fn folder_rows(state: &MenuState) -> Vec<MenuRow> {
    use koru_i18n::Key;
    let lang = state.lang;
    let mut rows = vec![MenuRow::reading(koru_i18n::t(
        lang,
        Key::DirectoryIntegrationTitle,
    ))];
    let (path, owner, enable, disable) = match &state.folders {
        None => (
            koru_i18n::t(lang, Key::DirectoryLoading).to_owned(),
            String::new(),
            false,
            false,
        ),
        Some(read) => {
            let shown = super::directory_integration_rows(lang, true, read);
            (shown.path, shown.owner, shown.enable, shown.disable)
        }
    };
    rows.push(MenuRow::reading(path));
    if !owner.is_empty() {
        rows.push(MenuRow::reading(owner));
    }
    for (key, enabled, ask) in [
        (
            Key::DirectoryIntegrationEnable,
            enable,
            TrayAsk::RegisterDirectoryIntegration,
        ),
        (
            Key::DirectoryIntegrationDisable,
            disable,
            TrayAsk::UnregisterDirectoryIntegration,
        ),
    ] {
        rows.push(MenuRow::Item {
            label: koru_i18n::t(lang, key).to_owned(),
            enabled: enabled && !state.folders_busy,
            ask: Some(ask),
            shortcut: None,
        });
    }
    rows
}

/// *Use relay*, with the relay's host and whether it is reached while relays
/// are in use.
fn relay_label(state: &MenuState) -> String {
    use RelayConnectionStatus as Status;
    let lang = state.lang;
    let plain = || koru_i18n::t(lang, koru_i18n::Key::RelayUse).to_owned();
    if state.relay != Some(true) {
        return plain();
    }
    let (host, word) = match &state.relay_status {
        Status::Off => return plain(),
        Status::Connecting { host } => (host, koru_i18n::Key::RelayStateConnecting),
        Status::Connected { host } => (host, koru_i18n::Key::RelayStateConnected),
        Status::Disconnected { host } => (host, koru_i18n::Key::RelayStateDisconnected),
    };
    koru_i18n::fill(
        t(lang, Word::UseRelayWith),
        &[host, koru_i18n::t(lang, word)],
    )
}

/// Who opens `koru://` links.
///
/// **Another Koru build is named.** With several channels installed side by
/// side, *another build* does not say which, so the row shows the folder the
/// build is in and its file.
fn links_line(links: &Registration, lang: koru_i18n::Lang) -> String {
    match links {
        Registration::ThisBuild => t(lang, Word::LinksThisBuild).to_owned(),
        Registration::Absent | Registration::Unsupported => {
            t(lang, Word::LinksNotRegistered).to_owned()
        }
        Registration::Foreign { .. } => t(lang, Word::LinksAnotherProgram).to_owned(),
        Registration::Other { exe } => {
            let path = std::path::Path::new(exe);
            let file = path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_else(|| exe.as_str().into());
            let build = match path
                .parent()
                .and_then(std::path::Path::file_name)
                .map(|name| name.to_string_lossy())
            {
                Some(parent) => format!("{parent}/{file}"),
                None => file.into_owned(),
            };
            koru_i18n::fill(t(lang, Word::LinksOtherBuild), &[&build])
        }
    }
}

/// Take the links, or give them back.
///
/// **Only this build's registration can be removed here.** Another program's
/// is not Koru's to remove, so against one the row is greyed.
fn links_action(links: &Registration, lang: koru_i18n::Lang) -> MenuRow {
    let (label, ask) = match links {
        Registration::ThisBuild => (Word::UnregisterLinks, TrayAsk::UnregisterUrlScheme),
        _ => (Word::RegisterLinks, TrayAsk::RegisterUrlScheme),
    };
    MenuRow::Item {
        label: t(lang, label).to_owned(),
        enabled: !matches!(links, Registration::Foreign { .. }),
        ask: Some(ask),
        shortcut: None,
    }
}
