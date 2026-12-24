// SPDX-License-Identifier: MPL-2.0

//! The notification area, and the one way back to Koru from it.
//!
//! ## The rule this module exists to keep
//!
//! **An agent you cannot see is an agent you cannot stop.** It has no window
//! most of the time and no console under `windows_subsystem`, so without an
//! icon it is a process holding a global hotkey that only Task Manager can end.
//! So the menu always offers **Quit**, and the tooltip names the version and the
//! channel (or an explicit root) plus an internal build's branch — two agents
//! can run at once and two identical icons would be worse than one.
//!
//! For the same reason the menu carries **About Koru** and **Check for
//! updates**: with several channels installed side by side, *which build is
//! this* and *is there a newer one* have to be answerable from the notification
//! area, because for an agent with no window open there is nowhere else to ask.
//!
//! ## It is created on the winit thread, and it must **wake** the loop
//!
//! `tray-icon` registers the icon against a hidden window and delivers clicks
//! as window messages, so something has to pump for it. `apps/koru-store-server` runs
//! its own `GetMessageW` loop on a dedicated thread precisely because a daemon
//! has none; the agent has winit's, so the icon is created here, on that
//! thread, which is what the crate's documentation asks for.
//!
//! **But polling is not available to us, and that is the part that is easy to
//! get wrong.** This loop is `ControlFlow::Wait` with no clock at all — a
//! tray-resident agent must sit at zero CPU — so a menu click left in a polled
//! channel would never be seen. The handlers therefore **raise an event through
//! the [`Waker`]**, which is the whole reason the loop has a wake path.
//!
//! `set_event_handler`'s closure must be `Send`, which is what stopped the
//! store using it: that one wanted to read a `CheckMenuItem`'s state inside the
//! handler, and those hold `Rc` internals. Here the handler only carries an id
//! and wakes; the loop, which owns the [`Tray`] on the winit thread, is what
//! reads anything.
//!
//! ## Failure is never fatal
//!
//! No icon resource, no shell, another process holding the notification area —
//! the agent carries on without one. An agent that refused to run because it
//! could not draw a picture would be a worse outcome than the one it was
//! avoiding.
//!
//! ## One menu, three ways to show it
//!
//! What the menu says is decided in one place, [`menu::tray_menu`], a pure
//! function of what the tray has been told. Windows and macOS show it through
//! `tray-icon` (`native`): on macOS the crate wraps `NSStatusItem` and needs
//! neither gtk nor libxdo, which is Linux's weight
//! ([ADR-118](../../../docs/decisions/ADR-101-125.md#adr-118--the-tray-is-windows-and-macos-the-gtk-objection-was-linuxs)).
//! Linux speaks the StatusNotifierItem D-Bus protocol through `ksni`
//! (`linux`), which needs no gtk either. With no notification-area host on the
//! session bus (GNOME without the AppIndicator extension) the icon waits for
//! one: `show` still answers `Some`, `Tray::present` says `false`, and the
//! windows are told, so none hides behind an icon nobody can see.
//!
//! The loop tells the tray what it knows after every wake and then calls
//! `Tray::draw` once, which changes the menu only when something moved.
//!
//! Two rows are Windows-only and are **left out** elsewhere, never shown dead:
//! *Back up Store…* (its folder picker is `rfd`, which this crate links on
//! Windows only) and the `koru://` link rows (registration is bundle work on
//! macOS and desktop-file work on Linux). And one click differs: on macOS the
//! **menu** opens on left click, the platform's convention, so the left-click
//! gesture (bring back the workspace window in use, or the Launcher when there
//! is none) belongs to Windows and Linux.

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
mod menu;
#[cfg(any(windows, target_os = "macos"))]
mod native;

#[cfg(any(windows, target_os = "macos"))]
pub use native::Tray;

#[cfg(target_os = "linux")]
pub use linux::Tray;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub use stub::Tray;

/// The tray picture on macOS and Linux, compiled in — tracked in git, not a
/// fetched asset, so a fresh clone builds. See the icon note in
/// `imp::Tray::show`.
#[cfg(test)]
pub(crate) const ICON_PNG: &[u8] = include_bytes!("../../../assets/logo.png");

/// **Linux: a StatusNotifierItem**, served over D-Bus by `ksni`.
///
/// [`super::menu::tray_menu`]'s rows, derived from the state the setters keep.
/// [`Tray::draw`] pushes that state to the service only when it moved; the
/// host asks for the layout when it opens the menu.
///
/// **Shown even when no host is listening yet**, and [`Tray::present`] says
/// whether one is. Vanilla GNOME has no StatusNotifierWatcher until the
/// AppIndicator extension is turned on, and a watcher can also restart (GNOME
/// on Xorg) or be switched off. So the service is spawned with
/// `assume_sni_available`, which turns *no watcher* from a spawn failure into
/// a `watcher_offline` call, and `ksni` registers the icon whenever a watcher
/// appears. `watcher_online` and `watcher_offline` keep [`Tray::present`]
/// true to the screen and raise [`AgentEvent::NotificationArea`], so the
/// windows — which may hide behind the icon only while there is one — follow.
/// `None` is left for a session with no D-Bus at all.
///
/// ## Three things that differ from `tray-icon`
///
/// **Clicks arrive on `ksni`'s own thread.** Its service runs on a thread it
/// spawns, and an item's `activate` closure runs there with the service's lock
/// held — so, as on the other platforms, a click only carries its ask through the [`Waker`]
/// and the loop does the work. Nothing here may block in a closure: the menu
/// would freeze until it returned.
///
/// **An underscore is a mnemonic.** DBusMenu reads `_x` as *x is the access
/// key* and drops the underscore, the way Windows reads `&`; a workspace named
/// `my_notes` would show as `mynotes`. Every label is escaped on its way out —
/// see [`escape`] — which is the `&` → `&&` rule of the other platforms in this
/// protocol's spelling.
///
/// **Left click is `activate`**, and it raises [`TrayAsk::IconClick`] — the
/// Windows gesture: bring back the workspace window in use, or Search. Hosts
/// decide whether a left click activates or opens the menu; GNOME's
/// AppIndicator extension may open the menu, which is a host's convention the
/// Agent does not fight.
#[cfg(target_os = "linux")]
mod linux {
    use super::menu::{MenuRow, MenuState, Surfaces, tray_menu};
    use super::{Shortcut, VoiceMenu};
    use crate::event::{AgentEvent, TrayAsk, Waker};
    use crate::registry::OpenWorkspace;
    use ksni::blocking::TrayMethods;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// What the service thread owns: the state the menu is derived from, and
    /// what a click needs to raise its ask.
    struct Item {
        state: MenuState,
        tooltip: String,
        icon: Option<ksni::Icon>,
        waker: Waker,
        /// Whether a watcher has the icon. Written on the service thread,
        /// read by [`Tray::present`] on the loop's.
        present: Arc<AtomicBool>,
    }

    impl Item {
        /// Record what the watcher just did and tell the loop, which tells the
        /// windows. Only on a change: `ksni` calls `watcher_offline` again for
        /// a registration that fails after the watcher came back.
        fn watcher(&self, present: bool) {
            if self.present.swap(present, Ordering::AcqRel) != present {
                self.waker.wake(AgentEvent::NotificationArea { present });
            }
        }
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "koru-agent".into()
        }
        fn title(&self) -> String {
            "Koru Agent".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.iter().cloned().collect()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: self.tooltip.clone(),
                ..Default::default()
            }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            self.waker.wake(AgentEvent::Tray(TrayAsk::IconClick));
        }
        /// A watcher appeared — the AppIndicator extension was switched on, or
        /// GNOME restarted. `ksni` registers the icon with it next.
        fn watcher_online(&self) {
            self.watcher(true);
        }
        /// No watcher, or it would not take the icon. **`true` keeps the
        /// service running**, so the icon comes back with the next watcher.
        fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
            tracing::info!(?reason, "the notification-area host went away");
            self.watcher(false);
            true
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            tray_menu(&self.state).into_iter().map(native).collect()
        }
    }

    /// One [`MenuRow`] as a `ksni` item. A pressable row gets a closure that
    /// raises its ask and nothing else; a reading or a greyed row gets one
    /// that does nothing — see [`raise`].
    fn native(row: MenuRow) -> ksni::MenuItem<Item> {
        match row {
            MenuRow::Separator => ksni::MenuItem::Separator,
            MenuRow::Item {
                label,
                enabled,
                ask,
                shortcut,
            } => {
                // The chord is DBusMenu's `shortcut` property. One the property
                // cannot carry is written into the text. Whether the host
                // draws the property is the host's business; not every one
                // does.
                let (label, shortcut) = match shortcut {
                    None => (label, Vec::new()),
                    Some(chord) => match super::dbus_shortcut(&chord) {
                        Some(press) => (label, vec![press]),
                        None => (format!("{label} ({chord})"), Vec::new()),
                    },
                };
                ksni::menu::StandardItem {
                    label: escape(&label),
                    enabled,
                    shortcut,
                    activate: raise(ask.filter(|_| enabled)),
                    ..Default::default()
                }
                .into()
            }
            // **The tick is not flipped here.** `ksni` leaves `checked` to the
            // tray, and the loop answers the ask by reading the real state
            // fresh — `imp`'s read-back rule — so the tick changes when the
            // next setter reports it, never on the strength of the click.
            MenuRow::Check {
                label,
                enabled,
                checked,
                ask,
            } => ksni::menu::CheckmarkItem {
                label: escape(&label),
                enabled,
                checked,
                activate: raise(Some(ask).filter(|_| enabled)),
                ..Default::default()
            }
            .into(),
            MenuRow::Submenu { label, rows } => ksni::menu::SubMenu {
                label: escape(&label),
                submenu: rows.into_iter().map(native).collect(),
                ..Default::default()
            }
            .into(),
        }
    }

    /// The closure a row carries: wake the loop with its ask, or do nothing.
    ///
    /// **A greyed row is given nothing to raise**, rather than trusted not to
    /// be clicked: `ksni` passes a `clicked` event to the closure whatever the
    /// item's `enabled` says, so the guarantee `tray-icon` gives on the other platforms, that a
    /// disabled row raises no event, is made here, not left to the host.
    fn raise(ask: Option<TrayAsk>) -> Box<dyn Fn(&mut Item) + Send> {
        match ask {
            Some(ask) => {
                Box::new(move |item: &mut Item| item.waker.wake(AgentEvent::Tray(ask.clone())))
            }
            None => Box::new(|_: &mut Item| {}),
        }
    }

    /// A label as DBusMenu should draw it: every `_` doubled, so none is read
    /// as an access-key marker. See the module note.
    pub(super) fn escape(label: &str) -> String {
        label.replace('_', "__")
    }

    /// The Koru mark for the active Appearance logo tone, as the ARGB32
    /// big-endian pixmap the protocol carries.
    fn icon(logo_color: Option<u32>) -> Option<ksni::Icon> {
        let (mut data, width, height) = koru_draw::brand::logo_icon_rgba(64, logo_color);
        for pixel in data.chunks_exact_mut(4) {
            pixel.rotate_right(1);
        }
        Some(ksni::Icon {
            width: i32::try_from(width).ok()?,
            height: i32::try_from(height).ok()?,
            data,
        })
    }

    /// A live icon. **Dropping it removes the icon.**
    pub struct Tray {
        handle: ksni::blocking::Handle<Item>,
        /// What the setters have reported.
        state: MenuState,
        /// What the service was last given.
        ///
        /// **A guard, not a nicety.** Each `Handle::update` is a blocking
        /// round trip to the service thread that derives the menu again and
        /// diffs it; nothing here should cost a D-Bus conversation when
        /// nothing changed.
        shown: MenuState,
        logo_color: Option<u32>,
        shown_logo_color: Option<u32>,
        /// Shared with the service's [`Item`]; see [`Tray::present`].
        present: Arc<AtomicBool>,
    }

    impl Tray {
        pub fn show(segment: &str, root: Option<&std::path::Path>, waker: Waker) -> Option<Self> {
            let info = koru_update::build_info();
            let lang =
                koru_i18n::Lang::for_system(koru_window::system_locale::system_locale().as_deref());
            let logo_color = koru_draw::theme::logo_color(koru_draw::theme::is_dark());
            let state = MenuState {
                lang,
                surfaces: Surfaces::here(),
                shortcut: Shortcut::Unknown,
                store_running: None,
                voice: super::voice_state(root, koru_voice::InputChoice::SystemDefault),
                dictation_shortcut: Shortcut::Unknown,
                workspaces: Vec::new(),
                relay: super::relay_state(),
                relay_status: super::relay_connection(),
                links: super::url_scheme_state(),
                folders: None,
                folders_busy: false,
                about: super::about_line(info.version, info.build_number, info.build_label()),
                about_enabled: super::release_notes_url().is_some(),
            };
            let present = Arc::new(AtomicBool::new(true));
            let item = Item {
                state: state.clone(),
                tooltip: super::tooltip(info.version, segment, root, super::branch()),
                icon: icon(logo_color),
                waker,
                present: Arc::clone(&present),
            };
            match item.assume_sni_available(true).spawn() {
                Ok(handle) => Some(Self {
                    handle,
                    shown: state.clone(),
                    state,
                    logo_color,
                    shown_logo_color: logo_color,
                    present,
                }),
                Err(error) => {
                    tracing::info!(%error, "no session bus; running without an icon");
                    None
                }
            }
        }

        /// Whether a notification-area host has the icon right now. False on
        /// GNOME until the AppIndicator extension is on.
        pub fn present(&self) -> bool {
            self.present.load(Ordering::Acquire)
        }

        /// Hand the service what the setters reported. Called once after each
        /// wake; it does nothing when nothing moved.
        pub fn draw(&mut self) {
            let state_moved = self.state != self.shown;
            let logo_moved = self.logo_color != self.shown_logo_color;
            if !state_moved && !logo_moved {
                return;
            }
            let state = state_moved.then(|| self.state.clone());
            let next_icon = logo_moved.then(|| icon(self.logo_color));
            let _ = self.handle.update(move |item| {
                if let Some(state) = state {
                    item.state = state;
                }
                if let Some(next_icon) = next_icon {
                    item.icon = next_icon;
                }
            });
            if state_moved {
                self.shown = self.state.clone();
            }
            self.shown_logo_color = self.logo_color;
        }

        pub fn set_logo_color(&mut self, color: Option<u32>) {
            self.logo_color = color;
        }

        pub fn set_workspaces(&mut self, rows: &[OpenWorkspace]) {
            if self.state.workspaces != rows {
                self.state.workspaces = rows.to_vec();
            }
        }

        pub fn set_store_running(&mut self, running: bool) {
            self.state.store_running = Some(running);
        }

        pub fn set_voice(&mut self, state: &VoiceMenu) {
            if &self.state.voice != state {
                self.state.voice = state.clone();
            }
        }

        pub fn set_relay(&mut self, state: Option<bool>) {
            self.state.relay = state;
        }

        pub fn set_relay_status(&mut self, state: koru_network_iroh::RelayConnectionStatus) {
            self.state.relay_status = state;
        }

        /// `Unknown` leaves the row as it was: saying anything before the
        /// hotkey thread answers is guessing.
        pub fn set_shortcut(&mut self, shortcut: &Shortcut) {
            if *shortcut != Shortcut::Unknown && &self.state.shortcut != shortcut {
                self.state.shortcut = shortcut.clone();
            }
        }

        pub fn set_dictation_shortcut(&mut self, shortcut: &Shortcut) {
            if &self.state.dictation_shortcut != shortcut {
                self.state.dictation_shortcut = shortcut.clone();
            }
        }

        /// Kept, though Linux shows no link rows: the loop calls every
        /// platform's tray the same way.
        pub fn set_url_scheme(&mut self, state: &koru_url_scheme::Registration) {
            if &self.state.links != state {
                self.state.links = state.clone();
            }
        }
        /// Kept, though Linux shows no folder menu rows: the loop calls
        /// every platform's tray the same way.
        pub fn set_directory_integration(
            &mut self,
            state: &Result<koru_url_scheme::directory_integration::State, String>,
        ) {
            self.state.folders = Some(state.clone());
            self.state.folders_busy = false;
        }
        pub fn directory_integration_pending(&mut self) {
            self.state.folders_busy = true;
        }
    }

    impl Drop for Tray {
        /// Unregister from the host, so the icon goes when the Agent does
        /// rather than when its D-Bus connection happens to close. Not waited
        /// for: a quitting Agent has nothing to gain from blocking on it.
        fn drop(&mut self) {
            let _ = self.handle.shutdown();
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod stub {
    use crate::event::Waker;
    use crate::registry::OpenWorkspace;

    /// No notification area here. `None` is not a degraded mode: it is a
    /// platform where an agent simply runs headless.
    pub struct Tray;

    impl Tray {
        pub fn show(
            _segment: &str,
            _root: Option<&std::path::Path>,
            _waker: Waker,
        ) -> Option<Self> {
            None
        }

        pub fn present(&self) -> bool {
            false
        }
        pub fn draw(&mut self) {}
        pub fn set_logo_color(&mut self, _color: Option<u32>) {}
        pub fn set_workspaces(&mut self, _rows: &[OpenWorkspace]) {}
        pub fn set_store_running(&mut self, _running: bool) {}
        pub fn set_voice(&mut self, _state: &super::VoiceMenu) {}
        pub fn set_relay(&mut self, _state: Option<bool>) {}
        pub fn set_relay_status(&mut self, _state: koru_network_iroh::RelayConnectionStatus) {}
        pub fn set_shortcut(&mut self, _shortcut: &super::Shortcut) {}
        pub fn set_dictation_shortcut(&mut self, _shortcut: &super::Shortcut) {}
        pub fn set_url_scheme(&mut self, _state: &koru_url_scheme::Registration) {}
        pub fn set_directory_integration(
            &mut self,
            _state: &Result<koru_url_scheme::directory_integration::State, String>,
        ) {
        }
        pub fn directory_integration_pending(&mut self) {}
    }
}

/// What is known about the global shortcut, which is three things and not two.
///
/// **`Absent` and `Unknown` must not collapse into one.** Registration happens
/// on its own thread and the menu is built before it answers, so for a moment
/// there genuinely is no answer — and drawing *Search (no global shortcut)*
/// then, only to correct it a heartbeat later, is a flicker that reads as a
/// bug. An `Option` would have made those two states the same value, which is
/// the mistake the previous hardcoded accelerator made in the other direction:
/// it was never unsure, and it was often wrong.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Shortcut {
    /// The hotkey thread has not reported yet. Draw nothing, say nothing.
    #[default]
    Unknown,
    /// It reported that there is none — every candidate was taken, or this
    /// agent has an explicit `--root` and never asked for one.
    Absent,
    /// This chord opens Search, and it is what was actually registered.
    Chord(String),
}

/// Who opens `koru://` links, as this executable sees it.
///
/// The agent is what a registration names, because the agent is what routes a
/// target to a window -- see `route.rs`. A shell launched with the target on
/// its command line would bypass window reuse entirely.
pub(crate) fn url_scheme_state() -> koru_url_scheme::Registration {
    match std::env::current_exe() {
        Ok(exe) => koru_url_scheme::state(&exe),
        // Nothing can be said about a registration without knowing which
        // executable is asking, and guessing would name the wrong build.
        Err(_) => koru_url_scheme::Registration::Unsupported,
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn directory_integration_state(
    root: Option<&std::path::Path>,
) -> Result<koru_url_scheme::directory_integration::State, String> {
    std::env::current_exe()
        .and_then(|exe| {
            koru_url_scheme::directory_integration::state(
                &exe.with_file_name("koru.exe"),
                koru_channel::segment(),
                root,
            )
        })
        .map_err(|error| error.to_string())
}

pub(crate) struct DirectoryIntegrationRows {
    pub(crate) path: String,
    pub(crate) owner: String,
    pub(crate) enable: bool,
    pub(crate) disable: bool,
}

/// Pure projection: unavailable is never drawn as an absent registration.
pub(crate) fn directory_integration_rows(
    lang: koru_i18n::Lang,
    available: bool,
    state: &Result<koru_url_scheme::directory_integration::State, String>,
) -> DirectoryIntegrationRows {
    use koru_i18n::{Key, t};
    use koru_url_scheme::directory_integration::Handler;
    if !available {
        return DirectoryIntegrationRows {
            path: t(lang, Key::DirectoryIntegrationIsolated).into(),
            owner: String::new(),
            enable: false,
            disable: false,
        };
    }
    let state = match state {
        Ok(state) => state,
        Err(error) => {
            return DirectoryIntegrationRows {
                path: t(lang, Key::DirectoryIntegrationUnavailable).replace("{}", error),
                owner: String::new(),
                enable: true,
                disable: false,
            };
        }
    };
    let owner = |handler: &Handler| match handler {
        Handler::Absent => t(lang, Key::DirectoryIntegrationAbsent).into(),
        Handler::ThisBuild => t(lang, Key::DirectoryIntegrationThisBuild).into(),
        Handler::Other {
            channel,
            executable,
        } => t(lang, Key::DirectoryIntegrationOther)
            .replace("{}", &format!("{channel} ({executable})")),
        Handler::Foreign => t(lang, Key::DirectoryIntegrationForeign).into(),
    };
    DirectoryIntegrationRows {
        path: t(
            lang,
            if !state.path_needed {
                Key::DirectoryIntegrationRootMenus
            } else if state.path_present {
                Key::DirectoryIntegrationPathPresent
            } else {
                Key::DirectoryIntegrationPathAbsent
            },
        )
        .into(),
        owner: if state.handlers().iter().all(|h| **h == state.folders[0]) {
            owner(&state.folders[0])
        } else {
            format!(
                "{} / {} / {}",
                owner(&state.folders[0]),
                owner(&state.folders[1]),
                owner(&state.file)
            )
        },
        enable: !state.enabled() && !state.handlers().contains(&&Handler::Foreign),
        disable: state.owns_anything(),
    }
}

/// How the *Use relay* row is drawn for a state.
///
/// `Some(enabled)` is the network's cached preference; `None` is an agent
/// whose device network never started — a device with no sync identity yet.
/// There is nothing to switch then, so the row is greyed rather than left
/// out (the About row's rule), and a greyed native row raises no menu event,
/// which is what makes the unpressable state safe.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) struct RelayRow {
    pub(crate) checked: bool,
    pub(crate) enabled: bool,
}

/// The tick and the pressability, as a pure function a test can hold.
pub(crate) fn relay_row(state: Option<bool>) -> RelayRow {
    RelayRow {
        checked: state == Some(true),
        enabled: state.is_some(),
    }
}

/// The relay preference as this process is applying it **now** — the
/// network's cached answer ([`crate::network::AgentNetwork::relay_enabled`]),
/// never a disk read, so it is safe on every path that refreshes the menu.
pub(crate) fn relay_state() -> Option<bool> {
    crate::network::current().map(crate::network::AgentNetwork::relay_enabled)
}

/// The relay connection as the runtime reads it **now** — the network
/// status snapshot's relay field, tracked event-driven inside
/// `koru-network-iroh` from the endpoint's own home-relay watcher. The
/// snapshot clone is a cheap read taken once per wake; nothing here polls
/// or dials. An agent whose device network never started has no relay
/// connection to speak of, which is what `Off` (the default) says.
pub(crate) fn relay_connection() -> koru_network_iroh::RelayConnectionStatus {
    crate::network::current()
        .map(|network| network.runtime().status().relay)
        .unwrap_or_default()
}

/// **What the notification area can say about dictation.**
///
/// The tray is the one surface that is there when no window is, which is what
/// makes it the place a model gets installed from — and the row is both the way
/// in and an honest status display, so the state has to be a value rather than
/// a sentence assembled at the menu.
///
/// Four states and no fifth. `Unavailable` is `koru_voice::off()` — the
/// `KORU_VOICE_DISABLED` switch, or a platform with no voice yet (Linux) — the
/// one predicate the worker's supervisor, the welcome hint and the `/dictate`
/// row also ask, so the four surfaces cannot answer it four ways (Q-V44). It
/// carries which, because the two are different sentences.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum VoiceRow {
    /// This installation offers no dictation. The submenu says so and offers
    /// nothing; nothing is dialled and no worker is started.
    Unavailable(koru_voice::Off),
    /// Nothing is installed yet.
    ///
    /// `megabytes` is what the download costs, when that is known — it comes
    /// from a catalog entry, and a build that has not read one says *Download
    /// model…* with no figure rather than inventing a plausible number.
    NotInstalled { megabytes: Option<u64> },
    /// An install is running. Percent, not bytes: a menu row is not a progress
    /// bar and `koru_voice_models::InstallProgress` is already coalesced to at
    /// most one report per whole percent.
    Downloading { percent: u8 },
    /// A model is on the disk and a dictation can begin.
    Installed,
}

/// **Everything the *Voice input* submenu draws**, as one value.
///
/// Three readings of different things, kept apart because they are taken at
/// different moments and by different means:
///
/// - [`VoiceMenu::row`] and [`VoiceMenu::installed`] come off the **disk**,
///   offline, and are what [`voice_state`] answers.
/// - [`VoiceMenu::worker`] comes off the **socket**, and only if something is
///   already listening on it. It is `None` when nothing is.
///
/// Keeping them in one struct is what makes every label below a pure function
/// of a value a test can build by hand.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VoiceMenu {
    pub row: VoiceRow,
    /// Which quality tiers have verified bytes on this machine, cheapest
    /// first. Derived from the cache every time it is read, for the reason
    /// `koru_voice_models::anything_installed` gives at length: a stored flag
    /// eventually answers *installed* for a directory another channel pruned.
    pub installed: Vec<koru_voice_models::ModelTier>,
    /// What a running worker last said about itself, or `None` when there is
    /// no worker. **`None` is not a failure**: nothing here starts one.
    pub worker: Option<VoiceWorker>,
    /// **Which microphones a running worker said it can see**, and empty when
    /// none has said. Read off the socket beside [`VoiceMenu::worker`] and
    /// never enumerated in this process: `cpal` is linked in exactly one
    /// binary in this workspace and this is not it.
    ///
    /// **Empty is *nothing has said*, not *there are no microphones*.** The
    /// submenu draws *System default* and whatever name is remembered, and no
    /// sentence about hardware it has not been told about.
    pub devices: Vec<koru_voice::InputDevice>,
    /// Which microphone the person chose, read from the roaming preferences
    /// the shell writes.
    ///
    /// **Read, never written.** `koru_window::user_preferences` is explicit
    /// that the shell is the only writer of `preferences.conf`, so pressing a
    /// row here routes `Push::VoiceInput` to a window rather than editing the
    /// file behind it.
    pub input: koru_voice::InputChoice,
}

/// The three things a running worker tells the menu, and nothing else.
///
/// **Not the status report.** `koru-voice-worker status` answers with ring overruns, a
/// sample rate, stage timings, sessions this run and the capture device's
/// category, and none of those belongs on a menu somebody opened to find out
/// whether dictation works: they are diagnostics, and
/// [PRINCIPLES](../../../guide/contributing/PRINCIPLES.md) says a line a reader could have
/// predicted without reading it does not earn its place. The device's *name* is
/// not even in the report — `docs/contributing/operations/LOGGING.md` keeps a person's
/// hardware out of everything — and nothing here would have made it visible.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VoiceWorker {
    /// Which of the four states the session machine is in. `Idle` is a worker
    /// sitting there; anything else is a dictation somebody is in the middle
    /// of.
    pub state: koru_voice::State,
    /// Whether the weights are resident **now**. This is what *Release model
    /// from memory* acts on, and what greys it when there is nothing to
    /// release.
    pub model_loaded: bool,
    /// The last code this worker produced, or `None` when it has produced
    /// none. See [`voice_menu`]: silent when healthy.
    pub last_error: Option<koru_voice::ErrorCode>,
}

impl VoiceMenu {
    /// A fresh reading of the disk, keeping what the worker last said.
    ///
    /// The two are re-read on different events — the disk whenever something
    /// could have changed it, the worker only when the agent is already
    /// dialling it — so a disk read must not silently claim there is no
    /// worker. `Unavailable` is the exception and drops it: an installation
    /// with dictation switched off has nothing to say about a worker, and
    /// carrying a stale one would let the submenu offer *Stop* on a build that
    /// may not start anything.
    pub fn keeping_worker(mut self, worker: Option<VoiceWorker>) -> VoiceMenu {
        if !matches!(self.row, VoiceRow::Unavailable(_)) {
            self.worker = worker;
        }
        self
    }

    /// A fresh reading of the disk, keeping the device list too.
    ///
    /// Same reasoning as [`keeping_worker`](Self::keeping_worker) and the same
    /// exception: a disk read says nothing about what is plugged in, so
    /// blanking the list on one would empty the picker every time a model was
    /// installed.
    pub fn keeping_devices(mut self, devices: Vec<koru_voice::InputDevice>) -> VoiceMenu {
        if !matches!(self.row, VoiceRow::Unavailable(_)) {
            self.devices = devices;
        }
        self
    }
}

/// What the submenu should say **now**, asked of the switch and the model
/// cache — and of nothing else.
///
/// Two questions and no third: whether this installation offers dictation at
/// all, and what is on the disk. [`VoiceRow::Downloading`] is not reachable
/// from here — the install runs in a window, not in the agent (Q-V67).
///
/// **Nothing here starts a worker, and nothing here can.** The cache is read
/// through `DiskModelStore::offline`, which builds no HTTP client, and the
/// worker is not dialled at all: [`VoiceMenu::worker`] is filled in separately,
/// by a caller that connects to whatever is *already* listening. A menu drawn
/// when nothing is running has to be answerable when nothing is running.
///
/// **Installed state is derived from the disk, every time.** There is no flag
/// beside the consent record saying a model is here, deliberately: a `prune`
/// from another channel or a person with a file manager would leave it
/// answering *installed* for a cache that is gone, and nothing would fail until
/// a dictation did. The tiers and the installed/not-installed answer come off
/// **one** walk of that cache, because they are two readings of the same list —
/// `koru_voice_models::anything_installed` is `installed()` non-empty, and
/// asking twice would walk the directory twice to learn the same thing.
/// `input` is **the authority's answer, handed in** — it used to be read here,
/// out of `preferences.conf`, by a fourth parser of that file which tolerated
/// neither a byte-order mark, nor a comment, nor a space before the `=`. The
/// caller holds a live settings link; this walks the model cache and nothing
/// else. See ADR-266.
pub(crate) fn voice_state(
    root: Option<&std::path::Path>,
    input: koru_voice::InputChoice,
) -> VoiceMenu {
    if let Some(off) = koru_voice::off() {
        return VoiceMenu {
            row: VoiceRow::Unavailable(off),
            installed: Vec::new(),
            worker: None,
            devices: Vec::new(),
            input: koru_voice::InputChoice::SystemDefault,
        };
    }
    let installed = installed_tiers(root);
    let row = if installed.is_empty() {
        VoiceRow::NotInstalled { megabytes: None }
    } else {
        VoiceRow::Installed
    };
    VoiceMenu {
        row,
        installed,
        worker: None,
        // Filled from the socket, separately and off this thread -- see
        // `VoiceMenu::devices`.
        devices: Vec::new(),
        input,
    }
}

/// Which tiers have verified bytes here, cheapest first.
///
/// A cache that cannot be read at all answers *nothing installed*, which is the
/// same reading `anything_installed` takes and is what a person can act on; the
/// specific failure belongs in the log beside it.
fn installed_tiers(root: Option<&std::path::Path>) -> Vec<koru_voice_models::ModelTier> {
    use koru_voice_models::ModelStore;
    let Ok(paths) = koru_voice_models::ModelPaths::resolve(root) else {
        return Vec::new();
    };
    let Ok(models) = koru_voice_models::DiskModelStore::offline(paths).installed() else {
        return Vec::new();
    };
    koru_voice_models::ModelTier::ALL
        .into_iter()
        .filter(|tier| models.iter().any(|model| model.descriptor.tier == *tier))
        .collect()
}

/// How the About row names this build.
///
/// **`build 0` is a number nobody allocated.** A local cargo build has no build
/// number and never had one, so it names what it actually is — the commit when
/// `koru-release` stamped one, otherwise `debug` / `release` — which is
/// `BuildInfo::build_label`, the same fallback Welcome's "Current:" line uses.
/// The two therefore agree, which is the point of not spelling it a second time
/// here.
fn about_line(version: &str, build_number: u64, label: &str) -> String {
    match build_number {
        0 => format!("Koru {version} · {label}"),
        n => format!("Koru {version} · build {n}"),
    }
}

/// This build's immutable release-notes page, or `None` when it has none.
///
/// **Nothing is fetched to work this out.** `koru-release` uploads
/// `releases/<version>/index.html` beside the package for every release and
/// refuses to replace one that exists, so the page for a version is fixed the
/// moment that version is — and the URL follows from the version alone, with no
/// manifest to consult and no network call on a menu click. (The `+build` in a
/// nightly version is literal in a URL *path*; `+` only means a space in a query
/// string, so there is nothing to encode.)
///
/// **A build that was never published has no page**, and this answers `None`
/// there rather than a URL that would 404. Two questions are asked because they
/// are two different ones: `updates_enabled` is *was this built by the release
/// tool* — a cargo build has no build number and no public key — and
/// `has_update_feed` is *does this channel publish anywhere at all*, which
/// Internal does not.
///
/// Public because the tray only decides *whether* to offer the row; opening a
/// URL is the agent's, and it is the caller that knows how this platform does
/// that.
pub fn release_notes_url() -> Option<String> {
    let info = koru_update::build_info();
    let published =
        info.updates_enabled() && koru_channel::ReleaseChannel::of_this_build().has_update_feed();
    notes_url(info.version, published)
}

/// The testable half of [`release_notes_url`], with the two build questions
/// already answered.
fn notes_url(version: &str, published: bool) -> Option<String> {
    let version = version.trim();
    (published && !version.is_empty())
        .then(|| format!("https://updates.koru.do/releases/{version}/index.html"))
}

fn branch() -> Option<&'static str> {
    option_env!("KORU_BRANCH")
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// What hovering the icon says: the build, then where this agent is running.
///
/// **The version leads.** Everything after it answers *which agent* — an
/// explicit root, or the channel, plus an internal build's branch — and those
/// arms are unchanged; what is new is that the icon now also answers *which
/// build*, which is a question somebody with stable and nightly installed side
/// by side asks far more often than they open a menu.
fn tooltip(
    version: &str,
    segment: &str,
    root: Option<&std::path::Path>,
    branch: Option<&str>,
) -> String {
    let base = match root {
        Some(root) => format!("Koru Agent {version} — {}", root.display()),
        None => format!("Koru Agent {version} — {segment}"),
    };
    match branch.filter(|_| segment.starts_with("internal-")) {
        Some(branch) => format!("{base} — {branch}"),
        None => base,
    }
}

/// A chord label (`Ctrl+Shift+K`) as one DBusMenu key press — modifiers
/// first, then the key, with the modifiers spelled the way the property
/// requires (`Control`, `Alt`, `Shift`, `Super`).
///
/// `None` for anything that is not modifiers-then-one-key, so the caller can
/// say the chord in the text instead of drawing a wrong one.
#[cfg(any(target_os = "linux", test))]
fn dbus_shortcut(label: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = label.split('+').map(str::trim).collect();
    let (key, modifiers) = parts.split_last()?;
    if key.is_empty() || modifiers.is_empty() {
        return None;
    }
    let mut press = modifiers
        .iter()
        .map(|modifier| match *modifier {
            "Ctrl" | "Control" => Some("Control"),
            "Alt" => Some("Alt"),
            "Shift" => Some("Shift"),
            "Win" | "Super" | "Cmd" => Some("Super"),
            _ => None,
        })
        .map(|modifier| modifier.map(str::to_owned))
        .collect::<Option<Vec<String>>>()?;
    press.push((*key).to_owned());
    Some(press)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The seam where the two used to drift.** `hotkey.rs` decides which
    /// chord is registered and reports it as a label; this menu renders that
    /// label. They live in different files, so nothing but this test stops a
    /// candidate being added there that the menu cannot draw — which would
    /// silently leave *Search* with no accelerator on exactly the machines
    /// where the fall-back mattered.
    ///
    /// Gated like `tray-icon` itself, which is where `Accelerator` lives.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn every_shortcut_the_hotkey_can_register_is_one_this_menu_can_draw() {
        use tray_icon::menu::accelerator::Accelerator;

        for action in crate::hotkey::ACTIONS {
            for label in crate::hotkey::candidates(*action) {
                assert!(
                    label.parse::<Accelerator>().is_ok(),
                    "{label} is registered by hotkey.rs but cannot be drawn in the menu"
                );
            }
        }
    }

    /// **The tick is the state, and only a live network can be switched.**
    /// Checked follows the network's cached answer; an agent whose device
    /// network never started draws the row greyed rather than dropping it —
    /// the About row's rule — and never ticked, because a tick on a switch
    /// that does nothing would claim relays are in use.
    #[test]
    fn the_relay_row_follows_the_network_state() {
        assert_eq!(
            relay_row(Some(true)),
            RelayRow {
                checked: true,
                enabled: true
            }
        );
        assert_eq!(
            relay_row(Some(false)),
            RelayRow {
                checked: false,
                enabled: true
            }
        );
        assert_eq!(
            relay_row(None),
            RelayRow {
                checked: false,
                enabled: false
            }
        );
    }

    /// The compiled-in macOS picture decodes into a real image — asserted on
    /// every platform, because the bytes are in the binary either way and a
    /// broken PNG would otherwise be found by the first Mac to show an icon.
    #[test]
    fn the_macos_icon_decodes() {
        let rgba = image::load_from_memory(ICON_PNG)
            .expect("assets/logo.png decodes")
            .to_rgba8();
        assert!(rgba.width() > 0 && rgba.height() > 0);
    }

    /// Three states, not two: *not yet answered* is not *there is none*.
    #[test]
    fn the_menu_starts_out_saying_nothing_about_the_shortcut() {
        assert_eq!(Shortcut::default(), Shortcut::Unknown);
        assert_ne!(Shortcut::Unknown, Shortcut::Absent);
    }

    /// An installation with a model on the disk, a compact one, and nothing
    /// else. The fixture every test below starts from, so what each one is
    /// about is the *one field it changes*.
    fn ready() -> VoiceMenu {
        VoiceMenu {
            row: VoiceRow::Installed,
            installed: vec![koru_voice_models::ModelTier::Compact],
            worker: None,
            devices: Vec::new(),
            input: koru_voice::InputChoice::SystemDefault,
        }
    }

    /// A state with nothing installed and no worker — the shape every
    /// not-yet-set-up fixture starts from.
    fn menu(row: VoiceRow) -> VoiceMenu {
        VoiceMenu {
            row,
            installed: Vec::new(),
            worker: None,
            devices: Vec::new(),
            input: koru_voice::InputChoice::SystemDefault,
        }
    }

    /// A worker sitting there with the weights resident and nothing wrong.
    fn idle_worker() -> VoiceWorker {
        VoiceWorker {
            state: koru_voice::State::Idle,
            model_loaded: true,
            last_error: None,
        }
    }

    /// The disk and the worker are read on different events, so re-reading one
    /// must not blank the other — except on a switched-off installation, which
    /// has nothing true to say about a worker at all.
    #[test]
    fn a_fresh_disk_reading_keeps_what_the_worker_said() {
        let kept = ready().keeping_worker(Some(idle_worker()));
        assert_eq!(kept.worker, Some(idle_worker()));
        let off = menu(VoiceRow::Unavailable(koru_voice::Off::Switch))
            .keeping_worker(Some(idle_worker()));
        assert_eq!(off.worker, None);
    }

    #[test]
    fn a_rooted_tray_names_its_running_location() {
        assert_eq!(
            tooltip(
                "0.3.1",
                "internal-debug",
                Some(std::path::Path::new("C:/koru/root")),
                Some("dev")
            ),
            "Koru Agent 0.3.1 — C:/koru/root — dev"
        );
    }

    #[test]
    fn every_internal_build_names_its_branch() {
        for segment in ["internal-debug", "internal-release"] {
            assert_eq!(
                tooltip("0.3.1", segment, None, Some("dev")),
                format!("Koru Agent 0.3.1 — {segment} — dev")
            );
        }
        assert_eq!(
            tooltip("0.3.1", "internal-debug", None, None),
            "Koru Agent 0.3.1 — internal-debug"
        );
    }

    #[test]
    fn a_public_release_does_not_show_a_branch() {
        assert_eq!(
            tooltip("0.3.1", "stable", None, Some("left-over-local-branch")),
            "Koru Agent 0.3.1 — stable"
        );
    }

    #[test]
    fn the_about_row_names_the_build_number_when_one_was_allocated() {
        assert_eq!(
            about_line("0.0.4-nightly.20260815+abc1234", 16, "abc1234"),
            "Koru 0.0.4-nightly.20260815+abc1234 · build 16"
        );
    }

    #[test]
    fn a_cargo_build_says_what_it_is_rather_than_build_zero() {
        // `build 0` is a number nobody allocated, and it reads like a release.
        assert_eq!(about_line("0.3.1", 0, "debug"), "Koru 0.3.1 · debug");
    }

    #[test]
    fn a_published_build_points_at_its_own_immutable_page() {
        // The shape `koru-release` uploads: `releases/<version>/index.html`,
        // written once per version and never replaced, which is what makes it
        // derivable from the version with nothing fetched.
        assert_eq!(
            notes_url("0.0.4", true).as_deref(),
            Some("https://updates.koru.do/releases/0.0.4/index.html")
        );
    }

    /// **Right-click belongs to the menu, and the left button is the one icon
    /// gesture.**
    ///
    /// What the click opens takes the focus when it opens, which dismisses the
    /// menu — so a right click that also answered left the agent unreachable
    /// from the one place it is reachable from. Asserted per button *and* per
    /// button state, because `Click` is emitted for both and matching the
    /// button alone asked twice per click.
    #[cfg(windows)]
    #[test]
    fn only_releasing_the_left_button_is_an_icon_click() {
        use super::native::is_icon_click;
        use tray_icon::dpi::{PhysicalPosition, PhysicalSize};
        use tray_icon::{MouseButton, MouseButtonState, Rect, TrayIconEvent, TrayIconId};

        let click = |button, button_state| TrayIconEvent::Click {
            id: TrayIconId::new("test"),
            position: PhysicalPosition::new(0.0, 0.0),
            rect: Rect {
                size: PhysicalSize::new(16, 16),
                position: PhysicalPosition::new(0.0, 0.0),
            },
            button,
            button_state,
        };

        assert!(is_icon_click(&click(
            MouseButton::Left,
            MouseButtonState::Up
        )));
        // The press is the same click arriving twice; only the release counts.
        assert!(!is_icon_click(&click(
            MouseButton::Left,
            MouseButtonState::Down
        )));
        // The menu's button, in both states.
        assert!(!is_icon_click(&click(
            MouseButton::Right,
            MouseButtonState::Up
        )));
        assert!(!is_icon_click(&click(
            MouseButton::Right,
            MouseButtonState::Down
        )));
        assert!(!is_icon_click(&click(
            MouseButton::Middle,
            MouseButtonState::Up
        )));
    }

    #[test]
    fn an_unpublished_build_has_no_page_and_is_not_given_one() {
        // **The row goes inert instead.** Opening a URL that 404s is worse than
        // a version somebody can read and not click, and every developer build
        // in the tree lands here.
        assert_eq!(notes_url("0.3.1", false), None);
        // And a version that is somehow blank names no page either, rather than
        // pointing at the directory listing of every release.
        assert_eq!(notes_url("  ", true), None);
    }
}

#[cfg(test)]
mod menu_tests;
