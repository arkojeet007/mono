// SPDX-License-Identifier: MPL-2.0

//! One transport for every native menu event: the macOS menu bar's rows and
//! a popup a window shows.
//!
//! `muda` delivers a chosen row either to an installed handler or to its
//! built-in receiver — never both: `set_event_handler` replaces the channel.
//! Two consumers draining the receiver would swallow each other's events, so
//! there is one consumer, here. The handler pushes the row's id into a queue
//! and wakes the loop; [`drain`] hands the ids out in order on the next pass,
//! in **both** loop paths (ordinary maintenance and the tray branch), so a
//! popup chosen from a floating icon while Koru is hidden still lands.
//!
//! Tests enter through [`ingest`], the same function the handler calls,
//! because muda's own `MenuEvent::send` is crate-private.
//!
//! **Linux has no native menu yet**, and `muda` is not linked there. Only the
//! muda calls are gated: the queue, [`ingest`], [`drain`], the row lookup and
//! their tests are one transport and one suite on every platform, and
//! [`MenuId`] is a local type with muda's shape so no caller reads it two ways.
//! A popup on Linux shows nothing and no row is ever chosen
//! (docs/features/linux/TECHNICAL.final.md, D2).

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

#[cfg(any(windows, target_os = "macos"))]
pub use muda::MenuId;
#[cfg(any(windows, target_os = "macos"))]
use muda::{ContextMenu, Menu, MenuEvent, MenuItem};
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

use crate::app::Wake;

#[cfg(windows)]
mod beside;

/// A menu row's id where muda is not linked: muda's shape, a string in `.0`,
/// which is what [`drain`]'s caller and [`Popup::tag_of_str`] read.
#[cfg(not(any(windows, target_os = "macos")))]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MenuId(pub String);

#[cfg(not(any(windows, target_os = "macos")))]
impl MenuId {
    pub fn new<S: AsRef<str>>(id: S) -> Self {
        Self(id.as_ref().to_owned())
    }
}

static QUEUE: OnceLock<Mutex<VecDeque<MenuId>>> = OnceLock::new();

fn queue() -> &'static Mutex<VecDeque<MenuId>> {
    QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Install the one handler. Before any menu exists — the menubar and every
/// popup are built after this — so no event can go to the receiver first.
pub fn install(proxy: EventLoopProxy<Wake>) {
    #[cfg(any(windows, target_os = "macos"))]
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        ingest(event.id, Some(&proxy));
    }));
    // Nothing to install: no native menu exists to deliver an event.
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = proxy;
}

/// Queue one chosen row and wake the loop. The handler's body, and the
/// tests' way in.
pub fn ingest(id: MenuId, proxy: Option<&EventLoopProxy<Wake>>) {
    if let Ok(mut q) = queue().lock() {
        q.push_back(id);
    }
    if let Some(proxy) = proxy {
        let _ = proxy.send_event(Wake::Menu);
    }
}

/// Every row chosen since the last drain, in order.
pub fn drain() -> Vec<MenuId> {
    queue()
        .lock()
        .map(|mut q| q.drain(..).collect())
        .unwrap_or_default()
}

/// A popup menu a window shows at the pointer: a list of rows, each with a
/// small integer the caller maps back to its own meaning. The rows stay
/// registered on this object until it is dropped, so a selection delivered
/// after the synchronous show call returns is still recognised.
pub struct Popup {
    #[cfg(any(windows, target_os = "macos"))]
    menu: Menu,
    rows: Vec<(MenuId, u32)>,
}

impl Popup {
    /// Append a separated action after any submenu. Keep the leaf IDs in
    /// native traversal order so choices and the final action stay distinct.
    pub fn with_final_action(mut self, label: &str, tag: u32) -> Self {
        #[cfg(any(windows, target_os = "macos"))]
        {
            if !self.rows.is_empty() {
                let _ = self.menu.append(&muda::PredefinedMenuItem::separator());
            }
            let item = MenuItem::new(label, true, None);
            if self.menu.append(&item).is_ok() {
                self.rows.push((item.id().clone(), tag));
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        self.rows.extend(Self::new(&[(label, tag)]).rows);
        self
    }

    /// `rows` are `(label, tag)`; the tag comes back from [`Popup::tag_of`].
    #[cfg(any(windows, target_os = "macos"))]
    pub fn new(rows: &[(&str, u32)]) -> Self {
        let menu = Menu::new();
        let mut ids = Vec::with_capacity(rows.len());
        for (label, tag) in rows {
            let item = MenuItem::new(*label, true, None);
            if menu.append(&item).is_ok() {
                ids.push((item.id().clone(), *tag));
            }
        }
        Self { menu, rows: ids }
    }

    /// The same rows with no menu behind them. Ids are minted the way muda
    /// mints its own, from a process-wide counter, so two popups never share
    /// one.
    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn new(rows: &[(&str, u32)]) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let rows = rows
            .iter()
            .map(|(_, tag)| {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                (MenuId(format!("popup-row-{n}")), *tag)
            })
            .collect();
        Self { rows }
    }

    /// A named list of destinations. The disabled first row is the Windows
    /// type-to-find prompt, or the empty state. It has no destination tag.
    pub fn with_directory(
        mut self,
        title: &str,
        search: &str,
        empty: &str,
        entries: &[(&str, u32)],
    ) -> Self {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let group = muda::Submenu::new(title, true);
            let mut rows = Vec::new();
            let header = if entries.is_empty() { empty } else { search };
            if entries.is_empty() || cfg!(windows) {
                let prompt = MenuItem::new(header, false, None);
                if group.append(&prompt).is_ok() {
                    rows.push((prompt.id().clone(), 0));
                }
            }
            for &(label, tag) in entries {
                let item = MenuItem::new(label.replace('&', "&&"), true, None);
                if group.append(&item).is_ok() {
                    rows.push((item.id().clone(), tag));
                }
            }
            if self.menu.append(&group).is_ok() {
                self.rows.extend(rows);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = (title, search, empty);
            self.rows.extend(Self::new(entries).rows);
        }
        self
    }

    /// Append one trailing group of mutually exclusive choices.
    pub fn with_choices(mut self, title: &str, choices: &[(&str, u32, bool)]) -> Self {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let group = muda::Submenu::new(title, true);
            for &(label, tag, checked) in choices {
                let item = muda::CheckMenuItem::new(label, true, checked, None);
                if group.append(&item).is_ok() {
                    self.rows.push((item.id().clone(), tag));
                }
            }
            let _ = self.menu.append(&group);
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = title;
            let rows: Vec<_> = choices
                .iter()
                .map(|&(label, tag, _)| (label, tag))
                .collect();
            self.rows.extend(Self::new(&rows).rows);
        }
        self
    }

    /// Show at the pointer and return at once; the choice arrives through
    /// [`drain`]. Windows and macOS; elsewhere a no-op.
    pub fn show(&self, window: &Window) {
        #[cfg(windows)]
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = window.window_handle()
                && let RawWindowHandle::Win32(h) = handle.as_raw()
            {
                // SAFETY: a live HWND of a window we own; muda only posts a
                // menu to it.
                unsafe {
                    self.menu.show_context_menu_for_hwnd(h.hwnd.get(), None);
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = window.window_handle()
                && let RawWindowHandle::AppKit(h) = handle.as_raw()
            {
                // SAFETY: the NSView of a window we own, alive for the call.
                unsafe {
                    self.menu
                        .show_context_menu_for_nsview(h.ns_view.as_ptr() as *const _, None);
                }
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = window;
    }

    /// Match leaf commands in append order. A submenu parent has no command.
    #[cfg(windows)]
    fn command_id(&self, command: u32) -> Option<&MenuId> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetMenuItemCount, GetMenuItemID, GetMenuState, GetSubMenu, MF_BYPOSITION, MF_SEPARATOR,
        };
        if command == 0 {
            return None;
        }
        let menu = self.menu.hpopupmenu() as *mut _;
        let mut rows = self.rows.iter();
        // SAFETY: the popup owns both native menus for the whole lookup.
        unsafe {
            for i in 0..GetMenuItemCount(menu) {
                let group = GetSubMenu(menu, i);
                let (parent, indices) = if group.is_null() {
                    (menu, i..i + 1)
                } else {
                    (group, 0..GetMenuItemCount(group))
                };
                for index in indices {
                    if GetMenuState(parent, index as u32, MF_BYPOSITION) & MF_SEPARATOR != 0 {
                        continue;
                    }
                    let (id, _) = rows.next()?;
                    if GetMenuItemID(parent, index) == command {
                        return Some(id);
                    }
                }
            }
        }
        None
    }

    /// Match the companion's edge and keep the icon clear if Windows
    /// needs to adjust the menu for the work area.
    pub fn show_beside(&self, host: &crate::native_surface::SurfaceHost, glyphs: &[char]) {
        let window = host.window();
        #[cfg(not(windows))]
        let _ = glyphs;
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowRect, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NOANIMATION,
                TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_VCENTERALIGN, TPM_VERTICAL, TPMPARAMS,
                TrackPopupMenuEx,
            };
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = window.window_handle()
                && let RawWindowHandle::Win32(h) = handle.as_raw()
            {
                let hwnd = h.hwnd.get() as *mut _;
                let menu = self.menu.hpopupmenu() as *mut _;
                // SAFETY: window and menu stay alive for this synchronous
                // call. Both the anchor and exclusion use screen pixels.
                unsafe {
                    let mut params = TPMPARAMS {
                        cbSize: size_of::<TPMPARAMS>() as u32,
                        rcExclude: std::mem::zeroed(),
                    };
                    if GetWindowRect(hwnd, &mut params.rcExclude) != 0 {
                        use crate::app::workspace_float::MenuEdge;
                        let (edge, gap) = host
                            .bubble_menu
                            .as_ref()
                            .and_then(|menu| menu.anchor(window))
                            .unwrap_or((MenuEdge::Above { align_right: true }, 0));
                        let r = params.rcExclude;
                        let (x, y, flags) = match edge {
                            MenuEdge::Above { align_right } | MenuEdge::Below { align_right } => {
                                let (x, align) = if align_right {
                                    (r.right, TPM_RIGHTALIGN)
                                } else {
                                    (r.left, 0)
                                };
                                if matches!(edge, MenuEdge::Above { .. }) {
                                    (x, r.top - gap, align | TPM_VERTICAL | TPM_BOTTOMALIGN)
                                } else {
                                    (x, r.bottom + gap, align | TPM_VERTICAL)
                                }
                            }
                            MenuEdge::Left => (
                                r.left - gap,
                                (r.top + r.bottom) / 2,
                                TPM_RIGHTALIGN | TPM_VCENTERALIGN,
                            ),
                            MenuEdge::Right => {
                                (r.right + gap, (r.top + r.bottom) / 2, TPM_VCENTERALIGN)
                            }
                        };
                        let paint =
                            beside::Paint::install(hwnd, menu, window.scale_factor(), glyphs);
                        // Windows may animate from a bitmap of the square native
                        // frame before the first owner draw can clip its corners.
                        let flags = flags | if paint.is_some() { TPM_NOANIMATION } else { 0 };
                        SetForegroundWindow(hwnd);
                        let command =
                            TrackPopupMenuEx(menu, TPM_RETURNCMD | flags, x, y, hwnd, &params);
                        // Dismissing a native popup menu can shift the passive
                        // bubble's Z-order behind the window that regained focus.
                        let _ = koru_window::non_activating::ensure_topmost(window);
                        if let Some(id) = self.command_id(command as u32) {
                            ingest(id.clone(), None);
                        }
                        return;
                    }
                }
            }
        }
        self.show(window);
    }

    /// The tag for a chosen row, if it is one of this popup's.
    pub fn tag_of(&self, id: &MenuId) -> Option<u32> {
        tag_in(&self.rows, |row| row == id)
    }

    /// The same, for the id as the host hands it to views (a string, so no
    /// muda type crosses the View trait).
    pub fn tag_of_str(&self, id: &str) -> Option<u32> {
        tag_in(&self.rows, |row| row.0 == id)
    }
}

/// The row→tag lookup, as a free function over the pair list.
///
/// **Split out so it can be tested at all on macOS.** `muda::Menu::new`
/// panics unless it is called on the main thread, and libtest runs every test
/// on a spawned one — so a test that builds a `Popup` to ask what its rows map
/// to cannot pass on a Mac, however correct the mapping is. The mapping is
/// plain data and owes AppKit nothing; this is the half worth asserting, and
/// the half a test can reach on both platforms.
fn tag_in(rows: &[(MenuId, u32)], is_match: impl Fn(&MenuId) -> bool) -> Option<u32> {
    rows.iter()
        .find(|(row, _)| is_match(row))
        .map(|(_, tag)| *tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both queue tests call the production drain, which consumes every id.
    // Distinct ids alone cannot isolate concurrent drains.
    static QUEUE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[cfg(windows)]
    #[test]
    fn native_choices_route_by_command_even_with_duplicate_names() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetMenuItemCount, GetMenuItemID, GetMenuState, GetSubMenu, MF_BYPOSITION, MF_SEPARATOR,
        };
        let popup = Popup::new(&[("Open chats", 1), ("Hide until activity", 3)])
            .with_choices(
                "Change avatar",
                &[("Automatic", 4, false), ("Bot", 5, true), ("Bot", 6, false)],
            )
            .with_final_action("Close bubble", 2);
        let menu = popup.menu.hpopupmenu() as *mut _;
        let tag = |command| popup.command_id(command).and_then(|id| popup.tag_of(id));
        assert_eq!(tag(0), None);
        // SAFETY: popup remains live while the handles are inspected.
        unsafe {
            assert_eq!(GetMenuItemCount(menu), 5);
            assert_eq!(tag(GetMenuItemID(menu, 1)), Some(3));
            let group = GetSubMenu(menu, 2);
            assert!(!group.is_null());
            for i in 0..3 {
                assert_eq!(tag(GetMenuItemID(group, i)), Some(4 + i as u32));
            }
            assert_ne!(GetMenuState(menu, 3, MF_BYPOSITION) & MF_SEPARATOR, 0);
            assert_eq!(tag(GetMenuItemID(menu, 4)), Some(2));
        }
    }

    #[test]
    fn ingest_then_drain_keeps_order_and_empties_the_queue() {
        let _guard = QUEUE_TEST_LOCK.lock().unwrap();
        let a = MenuId::new("menus-test-a");
        let b = MenuId::new("menus-test-b");
        ingest(a.clone(), None);
        ingest(b.clone(), None);
        let drained = drain();
        let ours: Vec<&MenuId> = drained.iter().filter(|id| **id == a || **id == b).collect();
        assert_eq!(ours, vec![&a, &b]);
        assert!(drain().iter().all(|id| *id != a && *id != b));
    }

    /// The rows a `Popup` would hold, without building the menu that holds
    /// them: `Popup::new` calls `muda::Menu::new`, which panics off the main
    /// thread on macOS, and libtest has no main thread to offer.
    fn rows() -> Vec<(MenuId, u32)> {
        [
            ("menus-test-open", 1),
            ("menus-test-close", 2),
            ("menus-test-end", 3),
        ]
        .into_iter()
        .map(|(id, tag)| (MenuId::new(id), tag))
        .collect()
    }

    #[test]
    fn a_popup_maps_its_rows_and_nothing_else() {
        let rows = rows();
        assert_eq!(tag_in(&rows, |row| *row == rows[2].0), Some(3));
        assert_eq!(
            tag_in(&rows, |row| *row == MenuId::new("menus-test-foreign")),
            None
        );
        // The string door the views use resolves the same row.
        assert_eq!(tag_in(&rows, |row| row.0 == "menus-test-end"), Some(3));
    }

    /// A selection ingested after the show call returned is still recognised:
    /// the queue holds it and the row list still maps it.
    #[test]
    fn a_row_chosen_after_the_show_call_is_still_mapped() {
        let _guard = QUEUE_TEST_LOCK.lock().unwrap();
        let rows = rows();
        ingest(rows[1].0.clone(), None);
        let chosen: Vec<u32> = drain()
            .iter()
            .filter_map(|id| tag_in(&rows, |row| row == id))
            .collect();
        assert_eq!(chosen, vec![2]);
    }
}
