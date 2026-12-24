// SPDX-License-Identifier: MPL-2.0

//! The icon and its menu on Windows and macOS, through `tray-icon`.
//!
//! **The menu is [`tray_menu`]'s rows, kept as native items.** `tray-icon` has
//! no *the menu is about to open* hook, so the items are brought up to date
//! whenever what they are drawn from has moved ([`Tray::draw`]). A level whose
//! rows are of the same kinds as before is changed in place, so an open menu
//! does not lose the row under the pointer when a status line changes; a
//! level whose rows came or went is built again.
//!
//! **A press carries an ask and nothing else.** The handler must be `Send`,
//! and native items hold `Rc`s, so it looks the pressed id up in a map and
//! wakes the loop, which owns the [`Tray`] on the winit thread and is what
//! reads or changes anything.

use super::menu::{MenuRow, MenuState, Surfaces, tray_menu};
use super::{Shortcut, VoiceMenu, branch, tooltip};
use crate::event::{AgentEvent, TrayAsk, Waker};
use crate::registry::OpenWorkspace;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
// `Code` and `Modifiers` are deliberately not imported: an accelerator is
// *parsed* from the label the registration reported, never assembled here from
// parts. Building one by hand is what let the menu name a chord this agent had
// not registered.
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
    accelerator::Accelerator,
};
use tray_icon::{Icon, TrayIconBuilder};
#[cfg(windows)]
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

/// Whether a notification-area event is the icon's left button.
///
/// **Exactly one gesture: releasing the left button.** Two things make that
/// narrower than it looks, and both have been wrong here before.
///
/// **The button has to be named.** `Click { .. }` matches every button, so
/// a right click opened the overlay *as well as* the menu — and the overlay
/// takes the focus, which dismisses the menu before anyone can reach Quit.
/// The agent then could not be stopped from the notification area at all,
/// which is the one place it is reachable from. The same pairing in the
/// other direction is why the builder opts out of
/// `menu_on_left_click` on Windows: the crate's default is `true`, so a
/// left click showed the context menu *as well as* answering the click.
///
/// **And the button state has to be named too.** `Click` carries a
/// `button_state` and is emitted for the press *and* the release, so
/// matching on the button alone asks twice per click — once
/// under the pointer going down and again coming up. Opening on the
/// release is also the convention every other menu on the platform follows.
///
/// Pure, and tested, because this is the third time the predicate has been
/// the bug and a comment has twice not been enough.
#[cfg(windows)]
pub(super) fn is_icon_click(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } | TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        }
    )
}

/// What a pressed row raises.
#[derive(Clone)]
struct Route {
    ask: TrayAsk,
    /// A ticked row. The platform flips its tick when it is pressed, before
    /// anyone has agreed to the change.
    check: bool,
}

type Routes = HashMap<String, Route>;

/// Where rows go: the menu itself, or a submenu.
trait Parent {
    fn add(&self, item: &dyn IsMenuItem);
    /// Take the first row out. `false` when there is none.
    fn take_first(&self) -> bool;
}

impl Parent for Menu {
    fn add(&self, item: &dyn IsMenuItem) {
        let _ = self.append(item);
    }
    fn take_first(&self) -> bool {
        self.remove_at(0).is_some()
    }
}

impl Parent for Submenu {
    fn add(&self, item: &dyn IsMenuItem) {
        let _ = self.append(item);
    }
    fn take_first(&self) -> bool {
        self.remove_at(0).is_some()
    }
}

/// One native row. **Held for as long as it is in the menu**: an item dropped
/// while it is still there is a row that stops raising events.
enum Native {
    Separator(PredefinedMenuItem),
    Item(MenuItem),
    Check(CheckMenuItem),
    Submenu(Submenu, Level),
}

impl Native {
    fn item(&self) -> &dyn IsMenuItem {
        match self {
            Native::Separator(item) => item,
            Native::Item(item) => item,
            Native::Check(item) => item,
            Native::Submenu(item, _) => item,
        }
    }

    /// Stop answering for this row and everything under it.
    fn forget(&self, routes: &mut Routes) {
        match self {
            Native::Separator(_) => {}
            Native::Item(item) => {
                routes.remove(&item.id().0);
            }
            Native::Check(item) => {
                routes.remove(&item.id().0);
            }
            Native::Submenu(_, level) => level.forget(routes),
        }
    }
}

/// The rows of the menu or of one submenu, and the native items showing them.
#[derive(Default)]
struct Level {
    rows: Vec<MenuRow>,
    items: Vec<Native>,
}

impl Level {
    /// Make `parent` show `wanted`.
    fn show(&mut self, parent: &dyn Parent, wanted: &[MenuRow], routes: &mut Routes) {
        let same_kinds =
            self.rows.len() == wanted.len()
                && self.rows.iter().zip(wanted).all(|(shown, row)| {
                    std::mem::discriminant(shown) == std::mem::discriminant(row)
                });
        if !same_kinds {
            while parent.take_first() {}
            self.forget(routes);
            self.items.clear();
            for row in wanted {
                let item = build(row, routes);
                parent.add(item.item());
                self.items.push(item);
            }
            self.rows = wanted.to_vec();
            return;
        }
        for ((shown, item), row) in self.rows.iter_mut().zip(&mut self.items).zip(wanted) {
            if shown != row {
                change(item, row, routes);
                *shown = row.clone();
            }
        }
    }

    fn forget(&self, routes: &mut Routes) {
        for item in &self.items {
            item.forget(routes);
        }
    }

    /// Put every tick back where the rows say it is. A press flips the tick
    /// natively, also when what was asked for did not happen.
    fn tick(&self) {
        for (row, item) in self.rows.iter().zip(&self.items) {
            match (row, item) {
                (MenuRow::Check { checked, .. }, Native::Check(item)) => {
                    item.set_checked(*checked);
                }
                (MenuRow::Submenu { .. }, Native::Submenu(_, level)) => level.tick(),
                _ => {}
            }
        }
    }
}

/// A native item for `row`, answering for it in `routes`.
fn build(row: &MenuRow, routes: &mut Routes) -> Native {
    match row {
        MenuRow::Separator => Native::Separator(PredefinedMenuItem::separator()),
        MenuRow::Item {
            label,
            enabled,
            ask,
            shortcut,
        } => {
            let (text, accelerator) = drawn(label, shortcut.as_deref());
            let item = MenuItem::new(text, *enabled, accelerator);
            route(routes, &item.id().0, ask.clone(), false);
            Native::Item(item)
        }
        MenuRow::Check {
            label,
            enabled,
            checked,
            ask,
        } => {
            let item = CheckMenuItem::new(escape(label), *enabled, *checked, None);
            route(routes, &item.id().0, Some(ask.clone()), true);
            Native::Check(item)
        }
        MenuRow::Submenu { label, rows } => {
            // Enabled whatever it holds: a line saying why there is nothing
            // here cannot be read behind a submenu nobody can open.
            let submenu = Submenu::new(escape(label), true);
            let mut level = Level::default();
            level.show(&submenu, rows, routes);
            Native::Submenu(submenu, level)
        }
    }
}

/// Make `item` show `row`, which is of the kind it already shows.
fn change(item: &mut Native, row: &MenuRow, routes: &mut Routes) {
    match (item, row) {
        (
            Native::Item(item),
            MenuRow::Item {
                label,
                enabled,
                ask,
                shortcut,
            },
        ) => {
            let (text, accelerator) = drawn(label, shortcut.as_deref());
            item.set_text(text);
            item.set_enabled(*enabled);
            let _ = item.set_accelerator(accelerator);
            route(routes, &item.id().0, ask.clone(), false);
        }
        (
            Native::Check(item),
            MenuRow::Check {
                label,
                enabled,
                checked,
                ask,
            },
        ) => {
            item.set_text(escape(label));
            item.set_enabled(*enabled);
            item.set_checked(*checked);
            route(routes, &item.id().0, Some(ask.clone()), true);
        }
        (Native::Submenu(submenu, level), MenuRow::Submenu { label, rows }) => {
            submenu.set_text(escape(label));
            level.show(submenu, rows, routes);
        }
        _ => {}
    }
}

fn route(routes: &mut Routes, id: &str, ask: Option<TrayAsk>, check: bool) {
    match ask {
        Some(ask) => {
            routes.insert(id.to_owned(), Route { ask, check });
        }
        None => {
            routes.remove(id);
        }
    }
}

/// A label as the platform should draw it: every `&` doubled, so none is read
/// as the marker of an access key. A workspace called *R&D* keeps its name.
fn escape(label: &str) -> String {
    label.replace('&', "&&")
}

/// The text and the accelerator of a row with a chord. A chord the platform
/// cannot draw as an accelerator is written into the text, so the row never
/// hides the one that is registered.
fn drawn(label: &str, chord: Option<&str>) -> (String, Option<Accelerator>) {
    let Some(chord) = chord else {
        return (escape(label), None);
    };
    match chord.parse::<Accelerator>() {
        Ok(accelerator) => (escape(label), Some(accelerator)),
        Err(error) => {
            koru_ipc::ipc_debug!("tray: {chord} is not a menu accelerator: {error}");
            (escape(&format!("{label} ({chord})")), None)
        }
    }
}

/// Render the Koru mark at 64 px for the notification area, following the
/// active theme's Appearance logo tone (`None` = untinted colorful).
fn tray_icon_for(logo_color: Option<u32>) -> Option<Icon> {
    let (pixels, width, height) = koru_draw::brand::logo_icon_rgba(64, logo_color);
    Icon::from_rgba(pixels, width, height).ok()
}

/// A live icon. **Dropping it removes the icon**, which is why the agent holds
/// one.
pub struct Tray {
    icon: tray_icon::TrayIcon,
    menu: Menu,
    level: Level,
    routes: Arc<Mutex<Routes>>,
    /// A ticked row was pressed since the last [`Tray::draw`].
    ticked: Arc<AtomicBool>,
    /// What the setters have reported.
    state: MenuState,
    /// What the native items show.
    shown: MenuState,
    /// The logo tone reported by the host (`None` = colorful).
    logo_color: Option<u32>,
    /// The logo tone currently shown by the notification-area icon.
    shown_logo_color: Option<u32>,
}

impl Tray {
    /// Put an icon in the notification area for `segment`.
    ///
    /// **Must be called on the winit thread.** `None` means there is none and
    /// the agent carries on without it.
    pub fn show(segment: &str, root: Option<&std::path::Path>, waker: Waker) -> Option<Self> {
        let logo_color = koru_draw::theme::logo_color(koru_draw::theme::is_dark());
        #[cfg(windows)]
        let icon = tray_icon_for(logo_color).or_else(|| Icon::from_resource(1, None).ok())?;
        #[cfg(target_os = "macos")]
        let icon = tray_icon_for(logo_color)?;
        let info = koru_update::build_info();
        let state = MenuState {
            lang: koru_i18n::Lang::for_system(
                koru_window::system_locale::system_locale().as_deref(),
            ),
            surfaces: Surfaces::here(),
            // Which chord this agent holds is not known here: the hotkey
            // thread registers against whatever else on the machine wants the
            // same combination. [`Tray::set_shortcut`] fills it in.
            shortcut: Shortcut::Unknown,
            store_running: None,
            // The microphone starts on *follow the system* and is corrected by
            // the agent's first `set_voice`: this runs before a window exists
            // and holds no settings.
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
        // The registry read for the folder menus is off this thread; its
        // answer comes back as an event. An isolated agent owns the menus
        // too, with its `--root` in them, so a right-click opens its own
        // stack (the user's note of 2026-12-03).
        if state.surfaces.folders && !cfg!(test) {
            let waker = waker.clone();
            let root = root.map(std::path::Path::to_path_buf);
            std::thread::spawn(move || {
                waker.wake(AgentEvent::DirectoryIntegrationChanged(
                    super::directory_integration_state(root.as_deref()),
                ))
            });
        }
        let menu = Menu::new();
        let mut level = Level::default();
        let mut routes = Routes::new();
        level.show(&menu, &tray_menu(&state), &mut routes);
        let routes = Arc::new(Mutex::new(routes));
        let ticked = Arc::new(AtomicBool::new(false));

        let built = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip(tooltip(info.version, segment, root, branch()))
            // The crate's default is `true`, which on Windows shows the menu
            // *as well as* answering the click. On macOS the menu opening on
            // left click is the platform's convention.
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .with_icon(icon)
            .build()
            .ok()?;

        {
            let waker = waker.clone();
            let routes = Arc::clone(&routes);
            let ticked = Arc::clone(&ticked);
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                let Some(route) = routes
                    .lock()
                    .ok()
                    .and_then(|routes| routes.get(&event.id().0).cloned())
                else {
                    return;
                };
                if route.check {
                    ticked.store(true, Ordering::Release);
                }
                waker.wake(AgentEvent::Tray(route.ask));
            }));
        }
        #[cfg(windows)]
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if is_icon_click(&event) {
                waker.wake(AgentEvent::Tray(TrayAsk::IconClick));
            }
        }));
        #[cfg(target_os = "macos")]
        drop(waker);

        Some(Self {
            icon: built,
            menu,
            level,
            routes,
            ticked,
            shown: state.clone(),
            state,
            logo_color,
            shown_logo_color: logo_color,
        })
    }

    /// Whether a notification area has the icon. Here it always does.
    pub fn present(&self) -> bool {
        true
    }

    /// Bring the native items and tray icon up to what the setters reported.
    /// Called once after each wake; it does nothing when nothing moved.
    pub fn draw(&mut self) {
        let ticked = self.ticked.swap(false, Ordering::AcqRel);
        if self.logo_color != self.shown_logo_color {
            if let Some(icon) = tray_icon_for(self.logo_color) {
                let _ = self.icon.set_icon(Some(icon));
            }
            self.shown_logo_color = self.logo_color;
        }
        if self.state != self.shown {
            if let Ok(mut routes) = self.routes.lock() {
                self.level
                    .show(&self.menu, &tray_menu(&self.state), &mut routes);
            }
            self.shown = self.state.clone();
        }
        if ticked {
            self.level.tick();
        }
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

    /// `Unknown` leaves the row as it was: saying anything before the hotkey
    /// thread answers is guessing.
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

    pub fn set_url_scheme(&mut self, state: &koru_url_scheme::Registration) {
        if &self.state.links != state {
            self.state.links = state.clone();
        }
    }

    pub fn set_directory_integration(
        &mut self,
        state: &Result<koru_url_scheme::directory_integration::State, String>,
    ) {
        self.state.folders = Some(state.clone());
        self.state.folders_busy = false;
    }

    /// An enable or disable was asked for: both rows wait for its answer.
    pub fn directory_integration_pending(&mut self) {
        self.state.folders_busy = true;
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn texts(level: &Level) -> Vec<String> {
        level
            .items
            .iter()
            .map(|item| match item {
                Native::Separator(_) => "-".to_owned(),
                Native::Item(item) => item.text(),
                Native::Check(item) => item.text(),
                Native::Submenu(item, _) => item.text(),
            })
            .collect()
    }

    fn ids(level: &Level) -> Vec<String> {
        level
            .items
            .iter()
            .map(|item| item.item().id().0.clone())
            .collect()
    }

    /// A line that changes keeps its native row, so an open menu keeps the row
    /// under the pointer; a row that comes or goes builds the level again.
    #[test]
    fn a_changed_line_keeps_its_row_and_a_new_row_builds_the_level_again() {
        let menu = Menu::new();
        let mut level = Level::default();
        let mut routes = Routes::new();
        let first = [
            MenuRow::reading("Store · Checking…"),
            MenuRow::action("R&D", TrayAsk::Restore),
        ];
        level.show(&menu, &first, &mut routes);
        assert_eq!(texts(&level), ["Store · Checking…", "R&&D"]);
        let before = ids(&level);
        assert_eq!(routes.len(), 1, "a reading answers for nothing");

        let second = [
            MenuRow::reading("Store · Running"),
            MenuRow::action("R&D", TrayAsk::Quit),
        ];
        level.show(&menu, &second, &mut routes);
        assert_eq!(texts(&level), ["Store · Running", "R&&D"]);
        assert_eq!(ids(&level), before);
        assert_eq!(routes[&before[1]].ask, TrayAsk::Quit);

        let third = [second[0].clone(), MenuRow::Separator, second[1].clone()];
        level.show(&menu, &third, &mut routes);
        assert_eq!(menu.items().len(), 3);
        assert_eq!(routes.len(), 1, "the rows that went answer for nothing");
        assert!(!routes.contains_key(&before[1]));
    }

    /// A press flips a tick natively. The rows say where it belongs.
    #[test]
    fn a_tick_goes_back_to_what_the_rows_say() {
        let menu = Menu::new();
        let mut level = Level::default();
        let mut routes = Routes::new();
        let rows = [MenuRow::Submenu {
            label: "Advanced".into(),
            rows: vec![MenuRow::Check {
                label: "Use relay".into(),
                enabled: true,
                checked: true,
                ask: TrayAsk::ToggleRelay,
            }],
        }];
        level.show(&menu, &rows, &mut routes);
        let Native::Submenu(_, inner) = &level.items[0] else {
            panic!("a submenu");
        };
        let Native::Check(tick) = &inner.items[0] else {
            panic!("a ticked row");
        };
        assert!(routes[&tick.id().0].check);
        tick.set_checked(false);
        level.tick();
        assert!(tick.is_checked());
    }

    /// A chord the platform can draw is an accelerator; one it cannot is
    /// written into the text.
    #[test]
    fn a_chord_is_an_accelerator_or_is_written_out() {
        let (text, accelerator) = drawn("Open Launcher", Some("Ctrl+Shift+K"));
        assert_eq!(text, "Open Launcher");
        assert!(accelerator.is_some());
        let (text, accelerator) = drawn("Open Launcher", Some("Hyper+Nope"));
        assert_eq!(text, "Open Launcher (Hyper+Nope)");
        assert!(accelerator.is_none());
    }
}
