// SPDX-License-Identifier: MPL-2.0
use super::super::Popup;
use super::*;
use muda::ContextMenu;

#[test]
fn bubble_directories_search_and_preserve_the_native_commands() {
    if system_contrast() {
        return;
    }
    let popup = Popup::new(&[("Open chats", 1)])
        .with_directory(
            "Bots",
            "Search",
            "No results",
            &[("GROKY", 7), ("Claudio", 8)],
        )
        .with_directory("Rooms", "Search", "No results", &[("Claudio", 9)])
        .with_final_action("Close bubble", 2);
    let menu = popup.menu.hpopupmenu() as HMENU;
    let layout = Layout::new(
        menu,
        1.25,
        &[
            icons::CHAT_CIRCLE,
            icons::ROBOT,
            icons::CHATS_CIRCLE,
            icons::WINDOW_CLOSE,
        ],
    )
    .unwrap();
    assert_eq!(layout.submenus.len(), 2);
    let bots = &layout.submenus[0];
    let rooms = &layout.submenus[1];
    assert_eq!(bots.type_to_find('l').unwrap() & 0xffff, 2);
    assert_eq!(bots.type_to_find('A').unwrap() & 0xffff, 2);
    assert_eq!(bots.type_to_find('\u{8}').unwrap() & 0xffff, 2);
    assert!(rooms.query.borrow().is_empty());
    // SAFETY: both submenu handles are owned by the live popup.
    unsafe {
        let tag = |command| popup.command_id(command).and_then(|id| popup.tag_of(id));
        assert_eq!(tag(GetMenuItemID(bots.menu, 2)), Some(8));
        assert_eq!(tag(GetMenuItemID(rooms.menu, 1)), Some(9));
        assert_eq!(tag(GetMenuItemID(menu, 4)), Some(2));
    }
}

#[test]
fn avatar_choices_use_the_parent_style_and_only_mark_the_selected_item() {
    if system_contrast() {
        return;
    }
    let popup = Popup::new(&[("Open", 1)]).with_choices(
        "Change avatar",
        &[("Automatic", 2, false), ("Claudio", 3, true)],
    );
    let menu = popup.menu.hpopupmenu() as HMENU;
    let root = Layout::new(menu, 1.25, &[icons::HOUSE, icons::IMAGE]).unwrap();
    let child = &root.submenus[0];
    assert!(child.choices);
    assert_eq!(child.type_to_find('a'), None);
    assert_eq!(child.height, root.height);
    assert_eq!(child.padding(0), root.padding(0));
    assert_eq!(child.padding(1), root.padding(1));
    // SAFETY: the popup owns both menu handles. The bitmap stays selected
    // in our private DC for the duration of the two draws.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let h = child.height + child.pad;
        let bitmap = CreateBitmap(child.width, 2 * h, 1, 32, std::ptr::null());
        let old = SelectObject(dc, bitmap);
        let mut ink = [false; 2];
        for (i, marked) in ink.iter_mut().enumerate() {
            let mut row: DRAWITEMSTRUCT = zeroed();
            row.hDC = dc;
            row.rcItem = RECT {
                left: 0,
                top: i as i32 * h,
                right: child.width,
                bottom: (i as i32 + 1) * h,
            };
            if GetMenuState(child.menu, i as u32, MF_BYPOSITION) & MF_CHECKED != 0 {
                row.itemState = ODS_CHECKED;
            }
            child.draw(i, &row);
            let x = child.pad + child.inset;
            let side = child.rows[i].icon.as_ref().unwrap().side;
            let y = row.rcItem.top + child.padding(i).0 + (child.height - side) / 2;
            *marked = (x..x + side)
                .any(|x| (y..y + side).any(|y| GetPixel(dc, x, y) != rgb(theme::p().panel_bg)));
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        assert_eq!(ink, [false, true]);
    }
}

#[test]
fn bubble_glyphs_have_visible_ink_and_background() {
    for icon in [
        icons::HOUSE,
        icons::ROBOT,
        icons::SEARCH,
        icons::CHAT_CIRCLE,
        icons::CHATS_CIRCLE,
        icons::WINDOW_CLOSE,
        icons::EYE_SLASH,
        icons::IMAGE,
    ] {
        let mask = glyph::Mask::new(icon, 18).unwrap();
        assert!(mask.alpha.iter().any(|&a| a > 0));
        assert!(mask.alpha.contains(&0));
    }
}

#[test]
fn rounded_shadow_is_clear_over_menu_rows_and_fades_outside_the_frame() {
    let size = SIZE { cx: 270, cy: 238 };
    let mut pixels = vec![[0; 4]; (size.cx * size.cy) as usize];
    shadow::paint(&mut pixels, size, 29, 1.25);
    let alpha = |x: usize, y: usize| pixels[y * size.cx as usize + x][3];
    assert_eq!(alpha(135, 90), 0);
    assert_eq!(alpha(135, 29), 255);
    assert!(alpha(29, 29) < alpha(32, 32));
    assert!(alpha(135, 212) > alpha(135, 224));
    assert_eq!(alpha(135, 237), 0);
    for [b, g, r, a] in pixels {
        assert!(b <= a && g <= a && r <= a);
    }
}

#[test]
fn popup_clip_excludes_the_square_nonclient_frame() {
    // SAFETY: this private, invisible window has a real nonclient border.
    unsafe {
        let owner = CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            std::ptr::null(),
            WS_POPUP | WS_BORDER,
            32,
            64,
            210,
            136,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!owner.is_null());
        let clip = client_region(owner, 8).unwrap();
        let mut bounds = zeroed();
        let mut client = zeroed();
        GetRgnBox(clip, &mut bounds);
        GetClientRect(owner, &mut client);
        let corner = PtInRegion(clip, bounds.left, bounds.top);
        DeleteObject(clip);
        DestroyWindow(owner);
        assert!(bounds.left > 0 && bounds.top > 0);
        assert_eq!(bounds.right - bounds.left, client.right);
        assert_eq!(bounds.bottom - bounds.top, client.bottom);
        assert_eq!(corner, 0);
    }
}

#[test]
fn native_popup_keeps_commands_and_paints_one_continuous_frame() {
    let popup = Popup::new(&[("Open Groky", 1), ("Hide until activity", 3)])
        .with_final_action("Close bubble", 2);
    let menu = popup.menu.hpopupmenu() as HMENU;
    // SAFETY: a private invisible owner and memory DC on this test's thread.
    // No menu is displayed. Every native resource is released below.
    unsafe {
        let owner = CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!owner.is_null());
        let glyphs = [icons::CHAT_CIRCLE, icons::EYE_SLASH, icons::WINDOW_CLOSE];
        let command = GetMenuItemID(menu, 3);
        let paint = Paint::install(owner, menu, 1.25, &glyphs);
        if system_contrast() {
            assert!(paint.is_none());
            DestroyWindow(owner);
            return;
        }
        let guard = paint.expect("custom menu");
        assert_eq!(
            popup.command_id(command).and_then(|id| popup.tag_of(id)),
            Some(2)
        );
        let dc = CreateCompatibleDC(null_mut());
        let mut rows = Vec::new();
        let mut w = 0;
        let mut h = 0;
        for i in 0..4 {
            let mut info: MENUITEMINFOW = zeroed();
            info.cbSize = size_of::<MENUITEMINFOW>() as u32;
            info.fMask = MIIM_FTYPE | MIIM_DATA;
            assert_ne!(GetMenuItemInfoW(menu, i, 1, &mut info), 0);
            assert_ne!(info.fType & MFT_OWNERDRAW, 0);
            let mut m: MEASUREITEMSTRUCT = zeroed();
            m.CtlType = ODT_MENU;
            m.itemData = info.dwItemData;
            assert_eq!(
                SendMessageW(owner, WM_MEASUREITEM, 0, (&raw mut m) as isize),
                1
            );
            w = m.itemWidth as i32;
            let mut row: DRAWITEMSTRUCT = zeroed();
            row.hDC = dc;
            row.CtlType = ODT_MENU;
            row.itemData = m.itemData;
            row.itemState = if i == 1 { ODS_SELECTED } else { 0 };
            row.rcItem = RECT {
                left: 0,
                top: h,
                right: w,
                bottom: h + m.itemHeight as i32,
            };
            h = row.rcItem.bottom;
            rows.push(row);
        }
        assert!(w > 150 && w < 300 && h > 100 && h < 180);
        let bitmap = CreateBitmap(w, h, 1, 32, std::ptr::null());
        let prev = SelectObject(dc, bitmap);
        for row in &rows {
            assert_eq!(
                SendMessageW(owner, WM_DRAWITEM, 0, std::ptr::from_ref(row) as isize),
                1
            );
        }
        let p = theme::p();
        for y in 10..h - 10 {
            assert_eq!(GetPixel(dc, 0, y), rgb(p.panel_border));
            assert_eq!(GetPixel(dc, w - 1, y), rgb(p.panel_border));
        }
        let mut extent: SIZE = zeroed();
        CURRENT.with_borrow(|active| {
            let layout = active.as_ref().unwrap();
            let old = SelectObject(dc, layout.font);
            assert!(layout.rows[2].icon.is_none());
            for row in &layout.rows {
                let Some(icon) = &row.icon else { continue };
                GetTextExtentPoint32W(dc, row.label.as_ptr(), row.label.len() as i32, &mut extent);
                assert!(extent.cx <= w - 2 * (layout.pad + layout.inset) - layout.gap - icon.side);
            }
            SelectObject(dc, old);
        });
        assert_eq!(GetPixel(dc, w / 2, 0), rgb(p.panel_border));
        assert_eq!(GetPixel(dc, w / 2, h - 1), rgb(p.panel_border));
        assert_eq!(GetPixel(dc, w - 14, h / 2), rgb(p.row_selected));
        assert_eq!(GetPixel(dc, w - 14, 16), rgb(p.panel_bg));
        SelectObject(dc, prev);
        DeleteObject(bitmap);
        DeleteDC(dc);
        drop(guard);
        assert_eq!(GetMenuItemID(menu, 3), command);
        DestroyWindow(owner);
    }
}
