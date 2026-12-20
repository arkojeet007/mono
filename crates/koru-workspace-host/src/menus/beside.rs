// SPDX-License-Identifier: MPL-2.0

//! A passive bubble is clipped to its face. Keep the native popup outside
//! that clip and let Windows own tracking, keyboard navigation and submenus.
//! Paint the root and all its submenus during the synchronous tracking call.

use koru_draw::{icons, scene, theme};
use koru_ui::menu;
use std::{
    cell::{Cell, RefCell},
    mem::zeroed,
    ptr::null_mut,
};
use vello::peniko::Color;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_CHECKED, ODS_SELECTED, ODT_MENU},
        HiDpi::SystemParametersInfoForDpi,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

mod glyph;
mod shadow;

struct Row {
    label: Vec<u16>,
    icon: Option<std::rc::Rc<glyph::Mask>>,
    original: MENUITEMINFOW,
}

struct Layout {
    menu: HMENU,
    submenus: Vec<Layout>,
    choices: bool,
    query: RefCell<String>,
    popup: Cell<HWND>,
    framed: Cell<bool>,
    shadow: Cell<Option<shadow::Shadow>>,
    scale: f64,
    rows: Vec<Row>,
    font: HFONT,
    width: i32,
    height: i32,
    pad: i32,
    inset: i32,
    gap: i32,
}

impl Drop for Layout {
    fn drop(&mut self) {
        // SAFETY: created for this menu and never left selected in a DC.
        unsafe {
            DeleteObject(self.font);
        }
    }
}

fn rgb(c: Color) -> u32 {
    let [r, g, b, _] = c.to_rgba8().to_u8_array();
    u32::from_le_bytes([r, g, b, 0])
}

fn system_contrast() -> bool {
    // SAFETY: HIGHCONTRASTW carries its own size. Leave the native menu
    // untouched if Windows can't report the user's contrast preference.
    unsafe {
        let mut contrast: HIGHCONTRASTW = zeroed();
        contrast.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        ) == 0
            || contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

impl Layout {
    fn new(menu: HMENU, scale: f64, glyphs: &[char]) -> Option<Self> {
        let px = |v: f32| (f64::from(v) * scale).round() as i32;
        // SAFETY: all buffers have the documented sizes. The menu is owned
        // by the caller throughout. Use native rendering if setup fails.
        unsafe {
            if system_contrast() {
                return None;
            }
            let mut metrics: NONCLIENTMETRICSW = zeroed();
            metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
            if SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast(),
                0,
                (96. * scale).round() as u32,
            ) == 0
            {
                return None;
            }
            // Keep larger Windows text sizes and match the chat row at normal scale.
            metrics.lfMenuFont.lfHeight = -metrics
                .lfMenuFont
                .lfHeight
                .abs()
                .max(px(theme::role::row().metrics.size));
            let font = CreateFontIndirectW(&metrics.lfMenuFont);
            if font.is_null() {
                return None;
            }
            let mut layout = Self {
                menu,
                submenus: Vec::new(),
                choices: false,
                query: RefCell::default(),
                popup: Cell::new(null_mut()),
                framed: Cell::new(false),
                shadow: Cell::new(None),
                scale,
                rows: Vec::with_capacity(glyphs.len()),
                font,
                width: px(menu::MIN_W),
                height: px(theme::ROW_H + 6.),
                pad: px(theme::NAV_PAD),
                inset: px(menu::ROW_PAD_X),
                gap: px(theme::NAV_PAD),
            };
            let side = px(theme::CAPTION_ICON);
            let mut icons = glyphs.iter();
            // Every destination in a directory uses the same vector glyph.
            let mut masks = std::collections::HashMap::<char, std::rc::Rc<glyph::Mask>>::new();
            for i in 0..GetMenuItemCount(menu) {
                let mut original: MENUITEMINFOW = zeroed();
                original.cbSize = size_of::<MENUITEMINFOW>() as u32;
                original.fMask = MIIM_FTYPE | MIIM_DATA;
                if GetMenuItemInfoW(menu, i as u32, 1, &mut original) == 0 {
                    return None;
                }
                if original.fType & MFT_SEPARATOR != 0 {
                    layout.rows.push(Row {
                        label: Vec::new(),
                        original,
                        icon: None,
                    });
                    continue;
                }
                let len = GetMenuStringW(menu, i as u32, null_mut(), 0, MF_BYPOSITION);
                if len <= 0 {
                    return None;
                }
                let mut label = vec![0; len as usize + 1];
                let read =
                    GetMenuStringW(menu, i as u32, label.as_mut_ptr(), len + 1, MF_BYPOSITION);
                if read <= 0 {
                    return None;
                }
                label.truncate(read as usize);
                let glyph = *icons.next()?;
                let group = GetSubMenu(menu, i);
                if !group.is_null()
                    && let Ok(n) = usize::try_from(GetMenuItemCount(group))
                    && n > 0
                {
                    // with_directory starts with a disabled search or empty
                    // row. Every row in with_choices is a real command.
                    let directory =
                        GetMenuState(group, 0, MF_BYPOSITION) & (MF_DISABLED | MF_GRAYED) != 0;
                    let mut marks = vec![if directory { glyph } else { icons::CHECK }; n];
                    if directory {
                        marks[0] = icons::SEARCH;
                    }
                    let mut child = Self::new(group, scale, &marks)?;
                    child.choices = !directory;
                    let mut info: MENUINFO = zeroed();
                    info.cbSize = size_of::<MENUINFO>() as u32;
                    info.fMask = MIM_MAXHEIGHT;
                    info.cyMax = (child.height * 10 + 2 * child.pad) as u32;
                    SetMenuInfo(group, &info);
                    layout.submenus.push(child);
                }
                let icon = match masks.entry(glyph) {
                    std::collections::hash_map::Entry::Occupied(e) => e.get().clone(),
                    std::collections::hash_map::Entry::Vacant(e) => e
                        .insert(std::rc::Rc::new(glyph::Mask::new(glyph, side)?))
                        .clone(),
                };
                layout.rows.push(Row {
                    label: String::from_utf16_lossy(&label)
                        .replace("&&", "&")
                        .encode_utf16()
                        .collect(),
                    original,
                    icon: Some(icon),
                });
            }
            if icons.next().is_some() || layout.rows.is_empty() {
                return None;
            }
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let before = SelectObject(dc, font);
            for row in &layout.rows {
                if row.icon.is_none() {
                    continue;
                }
                let mut extent: SIZE = zeroed();
                GetTextExtentPoint32W(dc, row.label.as_ptr(), row.label.len() as i32, &mut extent);
                let margins = 2 * (layout.pad + layout.inset);
                layout.width = layout
                    .width
                    .max(extent.cx + margins + side + layout.gap + 2);
                layout.height = layout.height.max(extent.cy + layout.gap);
            }
            SelectObject(dc, before);
            DeleteDC(dc);
            layout.width = layout.width.min(px(menu::MAX_W));
            Some(layout)
        }
    }

    fn menus(&self) -> impl Iterator<Item = &Layout> {
        std::iter::once(self).chain(&self.submenus)
    }

    // Select a match through Windows so the native menu scrolls and Enter
    // still uses the original command ID, including for duplicate names.
    fn type_to_find(&self, ch: char) -> Option<LRESULT> {
        if self.choices {
            return None;
        }
        let mut query = self.query.borrow_mut();
        match ch {
            '\u{8}' => {
                query.pop();
            }
            c if !c.is_control() && query.len() < 128 => query.push(c),
            _ => return None,
        }
        let needle = query.to_lowercase();
        let found = self
            .rows
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, row)| {
                String::from_utf16_lossy(&row.label)
                    .to_lowercase()
                    .contains(&needle)
            })
            .map(|(index, _)| index);
        if found.is_none() {
            query.pop();
        }
        drop(query);
        let window = self.popup.get();
        if !window.is_null() {
            // SAFETY: a borrowed menu window during its tracking call.
            unsafe {
                InvalidateRect(window, std::ptr::null(), 0);
            }
        }
        found.map(|index| ((MNC_SELECT as isize) << 16) | index as isize)
    }

    fn item(&self, data: usize) -> Option<usize> {
        // Compare opaque cookies. Never dereference item data from another menu.
        self.rows
            .iter()
            .position(|r| std::ptr::from_ref(r) as usize == data)
    }

    fn padding(&self, index: usize) -> (i32, i32) {
        (
            if index == 0 { self.pad } else { 0 },
            if index + 1 == self.rows.len() {
                self.pad
            } else {
                0
            },
        )
    }

    // Owner drawing controls only the client area. Windows still puts a
    // square frame around it. The first draw can use a memory DC with no
    // HWND. WM_ENTERIDLE supplies the actual popup even in that case.
    fn clip_frame(&self, popup: HWND) {
        if self.framed.get() {
            return;
        }
        // SAFETY: only touch the menu window for this layout. A submenu
        // can be on either side and can overlap its parent.
        unsafe {
            let mut info: MENUBARINFO = zeroed();
            info.cbSize = size_of::<MENUBARINFO>() as u32;
            if popup.is_null()
                || GetMenuBarInfo(popup, OBJID_CLIENT, 0, &mut info) == 0
                || info.hMenu != self.menu
            {
                return;
            }
            if let Some(clip) = client_region(popup, self.pad) {
                // SetWindowRgn can reenter drawing and takes ownership on success.
                self.framed.set(true);
                if SetWindowRgn(popup, clip, 1) == 0 {
                    self.framed.set(false);
                    DeleteObject(clip);
                } else {
                    self.popup.set(popup);
                    self.shadow.set(shadow::Shadow::show(popup, self.scale));
                }
            }
        }
    }

    fn draw(&self, index: usize, item: &DRAWITEMSTRUCT) {
        let dc = item.hDC;
        // SAFETY: the DC is borrowed for this WM_DRAWITEM.
        if !self.framed.get() {
            self.clip_frame(unsafe { WindowFromDC(dc) });
        }
        let rect = item.rcItem;
        let (top, bottom) = self.padding(index);
        let palette = theme::p();
        let row = &self.rows[index];
        let hot = item.itemState & ODS_SELECTED != 0;
        // SAFETY: Windows lends this DC and row clip for WM_DRAWITEM. Stock
        // objects stay owned by GDI and RestoreDC deselects our menu font.
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            IntersectClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
            let brush = GetStockObject(DC_BRUSH);
            SelectObject(dc, brush);
            SelectObject(dc, GetStockObject(DC_PEN));
            let panel = scene::Panel::popover(theme::NAV_PAD);
            SetDCBrushColor(dc, rgb(panel.fill));
            SetDCPenColor(dc, rgb(panel.border.unwrap_or(panel.fill)));
            // Extend through adjacent rows so selection repaints never
            // leave horizontal seams in the continuous one-pixel outline.
            FillRect(dc, &rect, brush);
            let radius = self.pad;
            RoundRect(
                dc,
                rect.left,
                rect.top - if top == 0 { radius } else { 0 },
                rect.right,
                rect.bottom + if bottom == 0 { radius } else { 0 },
                radius * 2,
                radius * 2,
            );
            let y = rect.top + top;
            let end = rect.bottom - bottom;
            let Some(icon) = &row.icon else {
                let middle = (y + end) / 2;
                SetDCBrushColor(dc, rgb(palette.panel_border));
                FillRect(
                    dc,
                    &RECT {
                        left: rect.left + self.pad,
                        top: middle,
                        right: rect.right - self.pad,
                        bottom: middle + 1,
                    },
                    brush,
                );
                RestoreDC(dc, saved);
                return;
            };
            if hot {
                let color = rgb(palette.row_selected);
                SetDCBrushColor(dc, color);
                SetDCPenColor(dc, color);
                RoundRect(
                    dc,
                    rect.left + self.pad,
                    y,
                    rect.right - self.pad,
                    end,
                    self.gap,
                    self.gap,
                );
            }
            let x = rect.left + self.pad + self.inset;
            let background = if hot {
                palette.row_selected
            } else {
                palette.panel_bg
            };
            if !self.choices || item.itemState & ODS_CHECKED != 0 {
                icon.draw(
                    dc,
                    x,
                    (y + end - icon.side) / 2,
                    palette.text_dim,
                    background,
                );
            }
            let mut text = RECT {
                left: x + icon.side + self.gap,
                top: y,
                right: rect.right - self.inset - self.pad,
                bottom: end,
            };
            SelectObject(dc, self.font);
            SetTextColor(dc, rgb(palette.text));
            SetBkMode(dc, TRANSPARENT as i32);
            let query = self.query.borrow();
            let typed;
            let label = if index == 0 && !query.is_empty() {
                typed = query.encode_utf16().collect::<Vec<_>>();
                &typed
            } else {
                &row.label
            };
            DrawTextW(
                dc,
                label.as_ptr(),
                label.len() as i32,
                &mut text,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            RestoreDC(dc, saved);
        }
    }
}

// The returned region belongs to the caller until SetWindowRgn succeeds.
fn client_region(popup: HWND, radius: i32) -> Option<HRGN> {
    // SAFETY: each output is initialized by its respective window query.
    unsafe {
        let mut window = zeroed();
        let mut client = zeroed();
        let mut origin = zeroed();
        if GetWindowRect(popup, &mut window) == 0
            || GetClientRect(popup, &mut client) == 0
            || ClientToScreen(popup, &mut origin) == 0
            || client.right <= 0
            || client.bottom <= 0
        {
            return None;
        }
        let x = origin.x - window.left;
        let y = origin.y - window.top;
        // Match GDI RoundRect's exclusive right and bottom edges.
        let clip = CreateRoundRectRgn(
            x,
            y,
            x + client.right + 1,
            y + client.bottom + 1,
            2 * radius,
            2 * radius,
        );
        (!clip.is_null()).then_some(clip)
    }
}

// Only one popup tracks on this thread. Never hand a pointer to a Rust
// stack frame to a native window that might outlive it.
thread_local! {
    static CURRENT: RefCell<Option<Layout>> = const { RefCell::new(None) };
}

pub(super) struct Paint(HWND);

impl Paint {
    pub(super) fn install(hwnd: HWND, menu: HMENU, scale: f64, glyphs: &[char]) -> Option<Self> {
        let layout = Layout::new(menu, scale, glyphs)?;
        // SAFETY: installed and removed synchronously on the owner thread.
        // Keep the menu's strings, command ids and submenu handles intact.
        unsafe {
            if CURRENT.with_borrow(Option::is_some)
                || SetWindowSubclass(hwnd, Some(dispatch), 1, 0) == 0
            {
                return None;
            }
            let guard = Self(hwnd);
            CURRENT.set(Some(layout));
            CURRENT.with_borrow(|active| {
                for layout in active.as_ref()?.menus() {
                    for (index, row) in layout.rows.iter().enumerate() {
                        let mut info = row.original;
                        info.fType |= MFT_OWNERDRAW;
                        info.dwItemData = std::ptr::from_ref(row) as usize;
                        if SetMenuItemInfoW(layout.menu, index as u32, 1, &info) == 0 {
                            return None;
                        }
                    }
                }
                Some(())
            })?;
            Some(guard)
        }
    }
}

impl Drop for Paint {
    fn drop(&mut self) {
        // SAFETY: the popup outlives the tracking call and this guard.
        unsafe {
            RemoveWindowSubclass(self.0, Some(dispatch), 1);
            if let Some(layout) = CURRENT.take() {
                for layout in layout.menus() {
                    for (i, row) in layout.rows.iter().enumerate() {
                        SetMenuItemInfoW(layout.menu, i as u32, 1, &row.original);
                    }
                }
            }
        }
    }
}

unsafe extern "system" fn dispatch(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: the two owner-draw messages supply their respective structs
    // for this call only. Forward unrelated messages to the original owner.
    unsafe {
        if msg == WM_MENUCHAR
            && let Some(result) = CURRENT.with_borrow(|active| {
                let directory = active
                    .as_ref()?
                    .submenus
                    .iter()
                    .find(|d| d.menu == l as HMENU)?;
                directory.type_to_find(char::from_u32((w & 0xffff) as u32)?)
            })
        {
            return result;
        }
        if msg == WM_UNINITMENUPOPUP {
            CURRENT.with_borrow(|active| {
                if let Some(directory) = active
                    .as_ref()
                    .and_then(|a| a.submenus.iter().find(|d| d.menu == w as HMENU))
                {
                    directory.query.borrow_mut().clear();
                    directory.popup.set(null_mut());
                    directory.framed.set(false);
                    directory.shadow.set(None);
                }
            });
        }
        if msg == WM_ENTERIDLE && w == MSGF_MENU as usize && l != 0 {
            CURRENT.with_borrow(|active| {
                if let Some(layout) = active {
                    // A hover-opened submenu can be painted entirely into a
                    // memory DC until the pointer enters it.
                    for menu in layout.menus() {
                        menu.clip_frame(l as HWND);
                    }
                }
            });
        }
        if w == 0
            && l != 0
            && matches!(msg, WM_MEASUREITEM | WM_DRAWITEM)
            && CURRENT
                .with_borrow(|active| {
                    let layout = active.as_ref()?;
                    if msg == WM_MEASUREITEM {
                        let m = &mut *(l as *mut MEASUREITEMSTRUCT);
                        if m.CtlType != ODT_MENU {
                            return None;
                        }
                        let (layout, index) = layout
                            .menus()
                            .find_map(|a| Some((a, a.item(m.itemData)?)))?;
                        let (before, after) = layout.padding(index);
                        let height = if layout.rows[index].icon.is_some() {
                            layout.height
                        } else {
                            layout.gap + 1
                        };
                        m.itemWidth = layout.width as u32;
                        m.itemHeight = (height + before + after) as u32;
                    } else {
                        let d = &*(l as *const DRAWITEMSTRUCT);
                        if d.CtlType != ODT_MENU {
                            return None;
                        }
                        let (layout, index) = layout
                            .menus()
                            .find_map(|a| Some((a, a.item(d.itemData)?)))?;
                        layout.draw(index, d);
                    }
                    Some(())
                })
                .is_some()
        {
            return 1;
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[cfg(test)]
mod tests;
