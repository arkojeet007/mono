// SPDX-License-Identifier: MPL-2.0

//! The menu, [`tray_menu`], held as a value.
//!
//! The tray is a surface no test can open, so everything it says is decided by
//! a pure function and asserted here, on every platform: the function has no
//! platform code, and a drift found on one CI is still a drift.

use super::menu::*;
use super::*;
use crate::event::TrayAsk;
use crate::registry::{ConnectionId, OpenWorkspace};
use koru_network_iroh::RelayConnectionStatus;
use koru_url_scheme::Registration;

/// A menu with everything switched on and something in every list: the
/// fixture each test below starts from, so what a test is about is the one
/// field it changes.
fn full() -> MenuState {
    MenuState {
        lang: koru_i18n::Lang::En,
        surfaces: Surfaces {
            reminders: true,
            backup: true,
            links: true,
            // Off here so the layout tests below hold the menu as drawn;
            // `the_folder_menu_rows_*` turn it on.
            folders: false,
        },
        shortcut: Shortcut::Chord("Ctrl+Shift+K".to_owned()),
        store_running: Some(true),
        voice: VoiceMenu {
            row: VoiceRow::Installed,
            installed: vec![koru_voice_models::ModelTier::Compact],
            worker: Some(VoiceWorker {
                state: koru_voice::State::Idle,
                model_loaded: true,
                last_error: None,
            }),
            devices: vec![koru_voice::InputDevice::new("USB_Headset", true)],
            input: koru_voice::InputChoice::SystemDefault,
        },
        dictation_shortcut: Shortcut::Chord("Ctrl+Alt+D".to_owned()),
        workspaces: vec![OpenWorkspace {
            connection: ConnectionId(7),
            label: "Notes · Personal".to_owned(),
        }],
        relay: Some(true),
        relay_status: RelayConnectionStatus::Connected {
            host: "relay.example".to_owned(),
        },
        links: Registration::ThisBuild,
        folders: None,
        folders_busy: false,
        about: about_line("0.3.1", 42, "release"),
        about_enabled: true,
    }
}

fn voice(row: VoiceRow) -> VoiceMenu {
    VoiceMenu {
        row,
        installed: Vec::new(),
        worker: None,
        devices: Vec::new(),
        input: koru_voice::InputChoice::SystemDefault,
    }
}

/// Every ask in the menu, submenus included, with whether its row is
/// pressable.
fn asks(rows: &[MenuRow]) -> Vec<(TrayAsk, bool)> {
    let mut out = Vec::new();
    for row in rows {
        match row {
            MenuRow::Separator | MenuRow::Item { ask: None, .. } => {}
            MenuRow::Item {
                ask: Some(ask),
                enabled,
                ..
            } => out.push((ask.clone(), *enabled)),
            MenuRow::Check { ask, enabled, .. } => out.push((ask.clone(), *enabled)),
            MenuRow::Submenu { rows, .. } => out.extend(asks(rows)),
        }
    }
    out
}

fn offers(state: &MenuState, ask: &TrayAsk) -> bool {
    asks(&tray_menu(state))
        .iter()
        .any(|(offered, _)| offered == ask)
}

/// The row or submenu whose label starts with this, searched depth first.
fn find<'a>(rows: &'a [MenuRow], wanted: &str) -> Option<&'a MenuRow> {
    rows.iter().find_map(|row| match row {
        MenuRow::Item { label, .. } | MenuRow::Check { label, .. } if label.starts_with(wanted) => {
            Some(row)
        }
        MenuRow::Submenu { label, .. } if label.starts_with(wanted) => Some(row),
        MenuRow::Submenu { rows, .. } => find(rows, wanted),
        _ => None,
    })
}

fn submenu<'a>(rows: &'a [MenuRow], wanted: &str) -> &'a [MenuRow] {
    match find(rows, wanted) {
        Some(MenuRow::Submenu { rows, .. }) => rows,
        other => panic!("no submenu {wanted:?}: {other:?}"),
    }
}

fn labels(rows: &[MenuRow]) -> Vec<&str> {
    rows.iter()
        .map(|row| match row {
            MenuRow::Separator => "-",
            MenuRow::Item { label, .. }
            | MenuRow::Check { label, .. }
            | MenuRow::Submenu { label, .. } => label.as_str(),
        })
        .collect()
}

/// **The rule.** Quit is the last row whatever else is switched off, because
/// an agent with no window is stoppable from here or from nowhere.
#[test]
fn quit_is_last_and_offered_in_every_state() {
    let mut bare = full();
    bare.surfaces = Surfaces {
        reminders: false,
        backup: false,
        links: false,
        folders: false,
    };
    bare.voice = voice(VoiceRow::Unavailable(koru_voice::Off::Platform));
    bare.workspaces.clear();
    bare.relay = None;
    bare.about_enabled = false;
    for state in [full(), bare] {
        assert_eq!(
            tray_menu(&state).last(),
            Some(&MenuRow::action("Quit Koru Agent", TrayAsk::Quit))
        );
    }
}

/// The everyday rows first, the machine under *Advanced*, the build and the
/// way out last.
#[test]
fn the_menu_is_laid_out_as_it_was_drawn() {
    let rows = tray_menu(&full());
    assert_eq!(
        labels(&rows),
        [
            "Open Launcher",
            "Open Koru",
            "All Reminders",
            "Workspaces",
            "Voice",
            "-",
            "Advanced",
            "-",
            "Check for updates",
            "Send feedback",
            "Koru 0.3.1 · build 42",
            "-",
            "Quit Koru Agent",
        ]
    );
    assert_eq!(
        labels(submenu(&rows, "Advanced")),
        [
            "Store · Running",
            "Open store stats",
            "Back up Store…",
            "-",
            "Use relay (relay.example · connected)",
            "-",
            "API Gateway docs",
            "-",
            "Data folders",
            "-",
            "koru:// links · This build",
            "Unregister koru:// links",
        ]
    );
    assert_eq!(
        labels(submenu(&rows, "Data folders")),
        ["Koru root", "Store folder", "Local data", "Remote data"]
    );
}

/// Everything the loop answers for is offered by some row, so a handler
/// cannot be left with no way to reach it.
#[test]
fn every_ask_the_menu_can_raise_is_offered() {
    let mut unregistered = full();
    unregistered.links = Registration::Absent;
    for ask in [
        TrayAsk::Search,
        TrayAsk::Restore,
        TrayAsk::Reminders,
        TrayAsk::NewWindow,
        TrayAsk::OpenWorkspace(ConnectionId(7)),
        TrayAsk::Voice,
        TrayAsk::VoiceSettings,
        TrayAsk::ChooseVoiceInput(koru_voice::InputChoice::SystemDefault),
        TrayAsk::OpenStoreStats,
        TrayAsk::BackupStore,
        TrayAsk::ToggleRelay,
        TrayAsk::OpenGatewayDocs,
        TrayAsk::OpenLocation,
        TrayAsk::OpenStoreLocation,
        TrayAsk::OpenLocalDataLocation,
        TrayAsk::OpenSharedLocation,
        TrayAsk::UnregisterUrlScheme,
        TrayAsk::CheckForUpdates,
        TrayAsk::SendFeedback,
        TrayAsk::About,
        TrayAsk::Quit,
    ] {
        assert!(offers(&full(), &ask), "{ask:?}");
    }
    assert!(offers(&unregistered, &TrayAsk::RegisterUrlScheme));
}

/// A row that could do nothing here is left out, never shown dead.
#[test]
fn what_cannot_be_done_here_has_no_row() {
    let mut state = full();
    state.surfaces = Surfaces {
        reminders: false,
        backup: false,
        links: false,
        folders: false,
    };
    let rows = tray_menu(&state);
    assert!(!offers(&state, &TrayAsk::Reminders));
    assert!(!offers(&state, &TrayAsk::BackupStore));
    assert!(!offers(&state, &TrayAsk::UnregisterUrlScheme));
    assert!(find(&rows, "koru:// links").is_none());
    assert_eq!(
        submenu(&rows, "Advanced").last(),
        find(&rows, "Data folders"),
        "no divider is left hanging"
    );

    // And where links could be registered but the platform says they cannot.
    let mut unsupported = full();
    unsupported.links = Registration::Unsupported;
    assert!(find(&tray_menu(&unsupported), "koru:// links").is_none());
}

/// The chord beside *Open Launcher* is the one that was registered: none
/// before the registration answers, and a plain sentence when there is none.
#[test]
fn the_launcher_row_says_what_was_registered() {
    let row = |shortcut| {
        let mut state = full();
        state.shortcut = shortcut;
        tray_menu(&state).remove(0)
    };
    let item = |label: &str, shortcut: Option<&str>| MenuRow::Item {
        label: label.to_owned(),
        enabled: true,
        ask: Some(TrayAsk::Search),
        shortcut: shortcut.map(str::to_owned),
    };
    assert_eq!(row(Shortcut::Unknown), item("Open Launcher", None));
    assert_eq!(
        row(Shortcut::Chord("Ctrl+Alt+Space".to_owned())),
        item("Open Launcher", Some("Ctrl+Alt+Space"))
    );
    assert_eq!(
        row(Shortcut::Absent),
        item("Open Launcher (no global shortcut)", None)
    );
}

/// **The seam where the menu and the hotkey used to drift**, Linux's half:
/// every chord the hotkey module can register is one the DBusMenu property can
/// carry.
#[test]
fn every_shortcut_the_hotkey_can_register_is_one_dbusmenu_can_carry() {
    for action in crate::hotkey::ACTIONS {
        for label in crate::hotkey::candidates(*action) {
            assert!(dbus_shortcut(label).is_some(), "{label}");
        }
    }
    assert_eq!(dbus_shortcut("K"), None, "a key alone is not a chord");
    assert_eq!(dbus_shortcut("Ctrl+"), None);
}

/// *New window* is always there; the open workspaces follow it.
#[test]
fn open_workspaces_follow_new_window() {
    let rows = tray_menu(&full());
    assert_eq!(
        submenu(&rows, "Workspaces"),
        [
            MenuRow::action("New window", TrayAsk::NewWindow),
            MenuRow::Separator,
            MenuRow::action("Notes · Personal", TrayAsk::OpenWorkspace(ConnectionId(7))),
        ]
    );
    let mut none = full();
    none.workspaces.clear();
    assert_eq!(
        submenu(&tray_menu(&none), "Workspaces"),
        [MenuRow::action("New window", TrayAsk::NewWindow)]
    );
}

/// Before Voice is set up there is one line and the way to set it up: no
/// microphone, no shortcut, nothing about a worker.
#[test]
fn voice_before_setup_offers_setup_and_nothing_dead() {
    let mut state = full();
    state.voice = voice(VoiceRow::NotInstalled {
        megabytes: Some(508),
    });
    assert_eq!(
        submenu(&tray_menu(&state), "Voice"),
        [
            MenuRow::reading("Not set up — 508 MB local download"),
            MenuRow::Separator,
            MenuRow::action("Set up Voice…", TrayAsk::Voice),
            MenuRow::action("Voice settings…", TrayAsk::VoiceSettings),
        ]
    );
    state.voice = voice(VoiceRow::NotInstalled { megabytes: None });
    assert_eq!(
        submenu(&tray_menu(&state), "Voice")[0],
        MenuRow::reading("Not set up — needs a local download")
    );
    state.voice = voice(VoiceRow::Downloading { percent: 42 });
    assert_eq!(
        labels(submenu(&tray_menu(&state), "Voice")),
        [
            "Downloading… 42%",
            "-",
            "Show the download",
            "Voice settings…"
        ]
    );
}

/// Set up, Voice says what is installed by its quality, whether it is in
/// memory, the chord that is bound, and which microphone listens.
#[test]
fn voice_when_ready_says_what_it_holds_and_how_to_start() {
    let rows = tray_menu(&full());
    let voice = submenu(&rows, "Voice");
    assert_eq!(
        labels(voice),
        [
            "Ready · Compact · in memory",
            "Shortcut: Ctrl+Alt+D",
            "-",
            "Start dictation",
            "Voice settings…",
            "-",
            "Microphone: System default",
        ]
    );
    assert_eq!(
        submenu(voice, "Microphone"),
        [
            MenuRow::Check {
                label: "System default".to_owned(),
                enabled: true,
                checked: true,
                ask: TrayAsk::ChooseVoiceInput(koru_voice::InputChoice::SystemDefault),
            },
            MenuRow::Check {
                label: "USB_Headset".to_owned(),
                enabled: true,
                checked: false,
                ask: TrayAsk::ChooseVoiceInput(koru_voice::InputChoice::named("USB_Headset")),
            },
        ]
    );

    // No worker, both qualities, no chord bound.
    let mut cold = full();
    cold.voice.worker = None;
    cold.voice.installed = koru_voice_models::ModelTier::ALL.to_vec();
    cold.dictation_shortcut = Shortcut::Absent;
    assert_eq!(
        labels(submenu(&tray_menu(&cold), "Voice"))[..2],
        ["Ready · Compact + High accuracy", "-"]
    );
}

/// The line of a dictation in progress and the sentence of an error stand
/// there only while there is one.
#[test]
fn a_dictation_and_an_error_each_get_a_line_while_they_last() {
    let mut state = full();
    let worker = state.voice.worker.as_mut().expect("a worker");
    worker.state = koru_voice::State::Listening;
    worker.last_error = Some(koru_voice::ErrorCode::ALL[0]);
    let sentence = koru_i18n::t(
        koru_i18n::Lang::En,
        koru_voice::ErrorCode::ALL[0].sentence_key(),
    );
    assert_eq!(
        labels(submenu(&tray_menu(&state), "Voice"))[..4],
        [
            "Listening…",
            "Ready · Compact · in memory",
            "Shortcut: Ctrl+Alt+D",
            sentence
        ]
    );
}

/// A microphone that is remembered and not connected is still offered, ticked,
/// and says so: dictation will not hear it.
#[test]
fn a_remembered_microphone_that_is_gone_says_so() {
    let mut state = full();
    state.voice.input = koru_voice::InputChoice::named("Desk mic");
    let rows = tray_menu(&state);
    let inputs = submenu(&rows, "Microphone: Desk mic (not connected)");
    let ticked: Vec<&str> = inputs
        .iter()
        .filter_map(|row| match row {
            MenuRow::Check {
                label,
                checked: true,
                ..
            } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ticked, ["Desk mic (not connected)"]);
    assert_eq!(inputs.len(), 3);
}

/// A switched-off installation says so in one line and offers nothing.
#[test]
fn a_switched_off_voice_submenu_says_so_and_offers_nothing() {
    let mut state = full();
    state.voice = voice(VoiceRow::Unavailable(koru_voice::Off::Switch));
    assert_eq!(
        submenu(&tray_menu(&state), "Voice"),
        [MenuRow::reading(
            "Voice is switched off on this installation"
        )]
    );
    assert!(!offers(&state, &TrayAsk::Voice));
}

/// On Linux the reading itself is switched off, whatever the disk holds.
#[cfg(target_os = "linux")]
#[test]
fn linux_reads_voice_as_switched_off() {
    let state = voice_state(None, koru_voice::InputChoice::SystemDefault);
    assert_eq!(
        state,
        voice(VoiceRow::Unavailable(koru_voice::Off::Platform))
    );
}

/// The Store's line follows supervision, and is a reading.
#[test]
fn the_store_line_follows_supervision() {
    for (running, wanted) in [
        (None, "Store · Checking…"),
        (Some(true), "Store · Running"),
        (Some(false), "Store · Stopped"),
    ] {
        let mut state = full();
        state.store_running = running;
        let rows = tray_menu(&state);
        assert_eq!(
            submenu(&rows, "Advanced")[0],
            MenuRow::reading(wanted),
            "{running:?}"
        );
    }
}

/// The relay switch is ticked while relays are in use, names the relay only
/// then, and is greyed when there is no device network to switch.
#[test]
fn the_relay_switch_follows_the_network_state() {
    let row = |relay, status| {
        let mut state = full();
        state.relay = relay;
        state.relay_status = status;
        find(&tray_menu(&state), "Use relay").cloned()
    };
    let check = |label: &str, enabled, checked| {
        Some(MenuRow::Check {
            label: label.to_owned(),
            enabled,
            checked,
            ask: TrayAsk::ToggleRelay,
        })
    };
    let host = || "relay.example".to_owned();
    assert_eq!(
        row(
            Some(true),
            RelayConnectionStatus::Connecting { host: host() }
        ),
        check("Use relay (relay.example · connecting)", true, true)
    );
    assert_eq!(
        row(Some(true), RelayConnectionStatus::Off),
        check("Use relay", true, true)
    );
    assert_eq!(
        row(
            Some(false),
            RelayConnectionStatus::Disconnected { host: host() }
        ),
        check("Use relay", true, false)
    );
    assert_eq!(
        row(None, RelayConnectionStatus::Off),
        check("Use relay", false, false)
    );
}

/// The link rows name who opens `koru://` links, and offer to give back only
/// what this build holds. Another program's registration is not Koru's to
/// remove.
#[test]
fn the_link_rows_name_the_owner_and_offer_what_is_ours_to_do() {
    let rows = |links| {
        let mut state = full();
        state.links = links;
        let all = tray_menu(&state);
        let advanced = submenu(&all, "Advanced");
        advanced[advanced.len() - 2..].to_vec()
    };
    let action = |label: &str, enabled, ask| MenuRow::Item {
        label: label.to_owned(),
        enabled,
        ask: Some(ask),
        shortcut: None,
    };
    assert_eq!(
        rows(Registration::Absent),
        [
            MenuRow::reading("koru:// links · Not registered"),
            action("Register koru:// links", true, TrayAsk::RegisterUrlScheme),
        ]
    );
    assert_eq!(
        rows(Registration::Other {
            exe: r"C:\Programs\Koru Nightly\koru-agent.exe".to_owned()
        }),
        [
            MenuRow::reading("koru:// links · Koru Nightly/koru-agent.exe"),
            action("Register koru:// links", true, TrayAsk::RegisterUrlScheme),
        ]
    );
    assert_eq!(
        rows(Registration::Foreign {
            command: "other.exe %1".to_owned()
        }),
        [
            MenuRow::reading("koru:// links · Another program"),
            action("Register koru:// links", false, TrayAsk::RegisterUrlScheme),
        ]
    );
}

/// A build with no release-notes page still says which build it is.
#[test]
fn the_about_row_is_greyed_without_a_page() {
    let mut state = full();
    state.about_enabled = false;
    assert_eq!(
        find(&tray_menu(&state), "Koru 0.3.1"),
        Some(&MenuRow::Item {
            label: state.about.clone(),
            enabled: false,
            ask: Some(TrayAsk::About),
            shortcut: None,
        })
    );
}

/// The menu speaks the language it was given, in every row that is Koru's to
/// word.
#[test]
fn the_menu_is_worded_in_its_language() {
    let mut state = full();
    state.lang = koru_i18n::Lang::De;
    let rows = tray_menu(&state);
    assert_eq!(labels(&rows)[..2], ["Launcher öffnen", "Koru öffnen"]);
    assert_eq!(
        labels(submenu(&rows, "Sprache"))[0],
        "Bereit · Kompakt · im Speicher"
    );
    assert_eq!(
        rows.last(),
        Some(&MenuRow::action("Koru Agent beenden", TrayAsk::Quit))
    );
}

/// `my_notes` must not draw as `mynotes` with an access key on `n`.
#[cfg(target_os = "linux")]
#[test]
fn an_underscore_in_a_label_survives_dbusmenu() {
    assert_eq!(linux::escape("my_notes"), "my__notes");
    assert_eq!(linux::escape("Search"), "Search");
}

#[test]
fn directory_rows_preserve_unknown_state_and_disable_isolated_roots() {
    use koru_url_scheme::directory_integration::{Handler, State};
    let state = Ok(State {
        path_present: true,
        path_owned: false,
        path_needed: true,
        folders: [Handler::Absent, Handler::Absent],
        file: Handler::Absent,
    });
    let isolated = directory_integration_rows(koru_i18n::Lang::En, false, &state);
    assert!(!isolated.enable && !isolated.disable);
    let external_path = directory_integration_rows(koru_i18n::Lang::En, true, &state);
    assert!(external_path.enable && !external_path.disable);
    assert!(external_path.path.contains("included"));
    let failed =
        directory_integration_rows(koru_i18n::Lang::En, true, &Err("access denied".into()));
    assert!(failed.path.contains("access denied"));
    assert!(failed.enable && !failed.disable);
    let owned = Ok(State {
        path_present: true,
        path_owned: true,
        path_needed: true,
        folders: [Handler::ThisBuild, Handler::ThisBuild],
        file: Handler::ThisBuild,
    });
    let owned = directory_integration_rows(koru_i18n::Lang::En, true, &owned);
    assert!(!owned.enable && owned.disable);
    // An isolated agent: the menus are its to switch, PATH is not its line.
    let rooted = Ok(State {
        path_present: false,
        path_owned: false,
        path_needed: false,
        folders: [Handler::Absent, Handler::Absent],
        file: Handler::Absent,
    });
    let rooted = directory_integration_rows(koru_i18n::Lang::En, true, &rooted);
    assert!(rooted.enable && !rooted.disable);
    assert!(
        rooted.path.contains("isolated data root"),
        "{}",
        rooted.path
    );
}

fn folder_rows(state: &MenuState) -> Vec<(String, bool, Option<TrayAsk>)> {
    let rows = tray_menu(state);
    let advanced = rows
        .iter()
        .find_map(|row| match row {
            MenuRow::Submenu { label, rows } if label == "Advanced" => Some(rows.clone()),
            _ => None,
        })
        .expect("an Advanced submenu");
    advanced
        .into_iter()
        .filter_map(|row| match row {
            MenuRow::Item {
                label,
                enabled,
                ask,
                ..
            } => Some((label, enabled, ask)),
            _ => None,
        })
        .skip_while(|(label, ..)| label != "Terminal and right-click menus")
        .collect()
}

#[test]
fn the_folder_menu_rows_wait_for_the_registry_and_then_offer_the_switch() {
    let mut state = full();
    state.surfaces.folders = true;
    let loading = folder_rows(&state);
    assert!(!loading.is_empty(), "the rows are under Advanced");
    assert!(
        loading
            .iter()
            .filter(|(_, _, ask)| ask.is_some())
            .all(|(_, enabled, _)| !enabled),
        "nothing to switch before the registry answers: {loading:?}"
    );
    use koru_url_scheme::directory_integration::{Handler, State};
    state.folders = Some(Ok(State {
        path_present: true,
        path_owned: false,
        path_needed: true,
        folders: [Handler::Absent, Handler::Absent],
        file: Handler::Absent,
    }));
    let read = folder_rows(&state);
    assert!(read.iter().any(|(_, enabled, ask)| {
        *enabled && *ask == Some(TrayAsk::RegisterDirectoryIntegration)
    }));
    state.folders_busy = true;
    assert!(
        folder_rows(&state)
            .iter()
            .filter(|(_, _, ask)| ask.is_some())
            .all(|(_, enabled, _)| !enabled)
    );
    state.surfaces.folders = false;
    assert!(folder_rows(&state).is_empty());
}
