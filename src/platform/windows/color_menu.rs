use crate::core::InkSelection;
use std::io;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Accessibility::{MSAA_MENU_SIG, MSAAMENUINFO},
            Controls::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

// Distinct from panel controls and the plain-text shape menu.
const FIRST: u32 = 100;
const CUSTOM: u32 = FIRST + InkSelection::SWATCHES.len() as u32;
const MORE: u32 = 120;
const NAMES: [&str; 5] = [
    "Автоматический цвет",
    "Карминовый",
    "Синий",
    "Зелёный",
    "Янтарный",
];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Swatch(InkSelection),
    Pick,
    Custom,
}

fn swatch(id: u32) -> Option<InkSelection> {
    InkSelection::SWATCHES
        .get(id.checked_sub(FIRST)? as usize)
        .copied()
}

fn choice(id: i32) -> Option<Choice> {
    let id = u32::try_from(id).ok()?;
    if id == CUSTOM + 1 {
        return Some(Choice::Pick);
    }
    if id == CUSTOM {
        Some(Choice::Custom)
    } else {
        swatch(id).map(Choice::Swatch)
    }
}

struct Menu {
    more_background: super::super::menu_theme::Background,
    background: super::super::menu_theme::Background,
    handle: HMENU,
    // Win32 borrows each descriptor and its UTF-16 text while tracking.
    _names: [Vec<u16>; 5],
    accessibility: *mut [MSAAMENUINFO; 5],
}

impl Menu {
    fn new(selected: InkSelection) -> io::Result<Self> {
        let mut names = NAMES.map(|name| name.encode_utf16().chain([0]).collect::<Vec<_>>());
        let accessibility = Box::new(std::array::from_fn(|i| MSAAMENUINFO {
            dwMSAASignature: MSAA_MENU_SIG as u32,
            cchWText: (names[i].len() - 1) as u32,
            pszWText: names[i].as_mut_ptr(),
        }));
        // SAFETY: The guard owns the popup and keeps its descriptors alive until destruction.
        unsafe {
            let handle = CreatePopupMenu();
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut menu = Self {
                more_background: Default::default(),
                background: Default::default(),
                handle,
                _names: names,
                accessibility: Box::into_raw(accessibility),
            };
            for (i, selection) in InkSelection::SWATCHES.into_iter().enumerate() {
                let item = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_DATA,
                    fType: MFT_OWNERDRAW | if i == 0 { 0 } else { MFT_MENUBREAK },
                    fState: if selected == selection {
                        MFS_CHECKED
                    } else {
                        MFS_UNCHECKED
                    },
                    wID: FIRST + i as u32,
                    dwItemData: menu
                        .accessibility
                        .cast::<MSAAMENUINFO>()
                        .add(i)
                        .expose_provenance(),
                    ..Default::default()
                };
                if InsertMenuItemW(handle, i as u32, 1, &item) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            let more = CreatePopupMenu();
            if more.is_null() {
                return Err(io::Error::last_os_error());
            }
            if AppendMenuW(
                more,
                MF_STRING,
                (CUSTOM + 1) as usize,
                w!("Пипетка: цвет документа"),
            ) == 0
                || AppendMenuW(more, MF_STRING, CUSTOM as usize, w!("Другой цвет…")) == 0
                || AppendMenuW(
                    handle,
                    MF_POPUP | MF_MENUBREAK,
                    more as usize,
                    w!("Дополнительные цвета"),
                ) == 0
            {
                DestroyMenu(more);
                return Err(io::Error::last_os_error());
            }
            let info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID,
                wID: MORE,
                ..Default::default()
            };
            if SetMenuItemInfoW(handle, 5, 1, &info) == 0 {
                return Err(io::Error::last_os_error());
            }
            if !super::super::menu_theme::prepare(more, &mut menu.more_background) {
                return Err(io::Error::last_os_error());
            }
            if !super::super::menu_theme::prepare(handle, &mut menu.background) {
                return Err(io::Error::last_os_error());
            }
            Ok(menu)
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: This menu has a single owner and is not attached to a window.
        // Reclaim its descriptors only after Windows has released the menu.
        unsafe {
            DestroyMenu(self.handle);
            drop(Box::from_raw(self.accessibility));
        }
    }
}

pub(super) unsafe fn choose(
    panel: HWND,
    button: HWND,
    selected: InkSelection,
) -> io::Result<Option<Choice>> {
    let menu = Menu::new(selected)?;
    // SAFETY: The caller owns both windows on this thread and menu outlives tracking.
    unsafe { super::shape_menu::track_popup(panel, button, menu.handle) }.map(choice)
}

fn scaled(px: i32, dpi: u32) -> i32 {
    // Window DPI is positive; use the 96-DPI baseline if the query failed.
    let dpi = if dpi == 0 { 96 } else { dpi };
    ((i64::from(px) * i64::from(dpi) + 48) / 96) as i32
}

pub(super) unsafe fn measure(data: LPARAM, dpi: u32) -> bool {
    // SAFETY: The panel routes a synchronous WM_MEASUREITEM payload here.
    unsafe {
        let Some(item) = (data as *mut MEASUREITEMSTRUCT).as_mut() else {
            return false;
        };
        if item.CtlType != ODT_MENU || swatch(item.itemID).is_none() && item.itemID != MORE {
            return false;
        }
        item.itemWidth = scaled(34, dpi) as u32;
        item.itemHeight = scaled(38, dpi) as u32;
        true
    }
}

pub(super) unsafe fn draw(data: LPARAM, light_apps: bool, dpi: u32) -> bool {
    // SAFETY: The live DRAWITEMSTRUCT and its DC belong to the synchronous menu callback.
    unsafe {
        let Some(item) = (data as *const DRAWITEMSTRUCT).as_ref() else {
            return false;
        };
        if item.CtlType != ODT_MENU {
            return false;
        }
        if item.itemID == MORE {
            let dc = item.hDC;
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            let p = super::super::panel_theme::current();
            SetDCBrushColor(
                dc,
                if item.itemState & ODS_SELECTED != 0 {
                    p.hover
                } else {
                    p.surface
                },
            );
            FillRect(dc, &item.rcItem, GetStockObject(DC_BRUSH) as HBRUSH);
            SetTextColor(dc, p.text);
            SetBkMode(dc, TRANSPARENT as i32);
            let mut r = item.rcItem;
            DrawTextW(
                dc,
                w!("＋"),
                1,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            RestoreDC(dc, saved);
            return true;
        }
        let Some(swatch) = swatch(item.itemID) else {
            return false;
        };
        let saved = SaveDC(item.hDC);
        if saved == 0 {
            return false;
        }
        let highlighted = item.itemState & ODS_SELECTED != 0;
        let palette = super::super::panel_theme::current();
        let background = if highlighted {
            palette.hover
        } else {
            palette.surface
        };
        let foreground = if highlighted {
            palette.accent
        } else {
            palette.text
        };
        let shared = GetStockObject(DC_BRUSH) as HBRUSH;
        SetDCBrushColor(item.hDC, background);
        let rect = item.rcItem;
        FillRect(item.hDC, &rect, shared);
        let y = rect.top + (rect.bottom - rect.top) / 2;
        let px = |value| scaled(value, dpi);
        let cx = (rect.left + rect.right) / 2;
        let [r, g, b] = swatch.rgb(light_apps);
        SelectObject(item.hDC, GetStockObject(DC_PEN));
        SelectObject(item.hDC, shared);
        SetDCPenColor(item.hDC, palette.text);
        SetDCBrushColor(item.hDC, u32::from_le_bytes([r, g, b, 0]));
        Ellipse(item.hDC, cx - px(14), y - px(14), cx + px(14), y + px(14));
        SetDCBrushColor(item.hDC, foreground);
        if highlighted {
            FrameRect(item.hDC, &rect, shared);
        }
        if item.itemState & ODS_CHECKED != 0 {
            // Use the same system foreground as the frame, including when highlighted.
            let pen = CreatePen(
                PS_SOLID,
                px(2).max(1),
                if (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) > 140000 {
                    0
                } else {
                    0xffffff
                },
            );
            if !pen.is_null() {
                let previous = SelectObject(item.hDC, pen);
                if !previous.is_null() {
                    let points = [(-6, 0), (-2, 4), (7, -5)].map(|(x, dy)| POINT {
                        x: cx + x * px(1),
                        y: if dy < 0 { y - px(-dy) } else { y + px(dy) },
                    });
                    Polyline(item.hDC, points.as_ptr(), points.len() as i32);
                    SelectObject(item.hDC, previous);
                }
                DeleteObject(pen);
            }
        }
        RestoreDC(item.hDC, saved);
        true
    }
}

#[cfg(test)]
pub(super) fn assert_panel_routes_swatch_messages(panel: HWND, open: bool) {
    use super::super::paint::Surface;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

    // SAFETY: Both queries read the live panel/system without dispatching input.
    let (dpi, menu_color) = unsafe { (GetDpiForWindow(panel), GetSysColor(COLOR_MENU)) };
    let light = super::STATE.with_borrow(|s| s.light_apps);
    let (index, [r, g, b]) = InkSelection::SWATCHES
        .into_iter()
        .map(|ink| ink.rgb(light))
        .enumerate()
        .find(|(_, [r, g, b])| u32::from_le_bytes([*r, *g, *b, 0]) != menu_color)
        .expect("at least one swatch must differ from the menu background");
    let id = FIRST + index as u32;
    let mut measure_item = MEASUREITEMSTRUCT {
        CtlType: ODT_MENU,
        itemID: id,
        ..Default::default()
    };
    // SAFETY: The test panel and message payload stay live through dispatch.
    let measured =
        unsafe { SendMessageW(panel, WM_MEASUREITEM, 0, (&raw mut measure_item) as LPARAM) };
    assert_eq!(measured, isize::from(open));
    assert_eq!(measure_item.itemHeight != 0, open);
    assert_eq!(measure_item.itemWidth != 0, open);
    let (width, height) = if open {
        let size = (
            measure_item.itemWidth as i32,
            measure_item.itemHeight as i32,
        );
        assert_eq!(size, (scaled(34, dpi), scaled(38, dpi)));
        size
    } else {
        (68, 28)
    };
    let mut target = Surface::new(width, height).unwrap();
    let item = DRAWITEMSTRUCT {
        CtlType: ODT_MENU,
        itemID: id,
        hDC: target.dc,
        rcItem: RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
        ..Default::default()
    };
    // SAFETY: The live test panel is on this thread. Both message payloads
    // and the memory DC remain valid through the synchronous dispatch.
    unsafe {
        let drawn = SendMessageW(panel, WM_DRAWITEM, 0, (&raw const item) as LPARAM);
        assert_eq!(drawn, isize::from(open));
        assert_ne!(GdiFlush(), 0);
    }
    let expected = if open {
        u32::from_le_bytes([b, g, r, 0])
    } else {
        0
    };
    assert_eq!(
        target.pixels()[(height / 2 * width + width / 2) as usize] & 0x00ff_ffff,
        expected
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swatches_measure_and_draw_at_double_dpi() {
        use super::super::super::paint::Surface;

        let mut measure_item = MEASUREITEMSTRUCT {
            CtlType: ODT_MENU,
            itemID: FIRST,
            ..Default::default()
        };
        // SAFETY: Test-owned Win32 structures and a live memory DC; flush before reading.
        unsafe {
            assert!(measure(
                (&mut measure_item as *mut MEASUREITEMSTRUCT) as LPARAM,
                192
            ));
            assert_eq!((measure_item.itemWidth, measure_item.itemHeight), (68, 76));
            let mut target = Surface::new(68, 76).unwrap();
            let mut item = DRAWITEMSTRUCT {
                CtlType: ODT_MENU,
                itemID: FIRST,
                hDC: target.dc,
                rcItem: RECT {
                    left: 0,
                    top: 0,
                    right: 68,
                    bottom: 76,
                },
                ..Default::default()
            };
            for (light, expected) in [(true, 0x0039_3939), (false, 0x00e6_e6e6)] {
                item.itemState = ODS_SELECTED;
                SetDCBrushColor(item.hDC, 0x123456);
                assert!(draw((&raw const item) as LPARAM, light, 192));
                assert_eq!(GetDCBrushColor(item.hDC), 0x123456);
                assert_ne!(GdiFlush(), 0);
                assert_eq!(target.pixels()[38 * 68 + 45] & 0x00ff_ffff, expected);
                let before = target.pixels().to_vec();
                item.itemState |= ODS_CHECKED;
                assert!(draw((&raw const item) as LPARAM, light, 192));
                assert_ne!(GdiFlush(), 0);
                let after = target.pixels();
                if GetSysColor(COLOR_HIGHLIGHT) != GetSysColor(COLOR_HIGHLIGHTTEXT) {
                    assert!((0..56).any(|y| {
                        (0..52).any(|x| (after[y * 68 + x] ^ before[y * 68 + x]) & 0x00ff_ffff != 0)
                    }));
                }
                assert_eq!(after[38 * 68 + 45] & 0x00ff_ffff, expected);
            }
        }
    }

    #[test]
    fn menu_has_named_swatches_in_order_and_only_checks_selected_source() {
        for selected in InkSelection::SWATCHES
            .into_iter()
            .chain([InkSelection::Custom(InkSelection::Carmine.rgb(true))])
        {
            let menu = Menu::new(selected).unwrap();
            // SAFETY: The menu and its descriptors are live for these queries.
            unsafe {
                assert_eq!(GetMenuItemCount(menu.handle), 6);
                for (i, expected) in InkSelection::SWATCHES.into_iter().enumerate() {
                    let id = FIRST + i as u32;
                    assert_eq!(GetMenuItemID(menu.handle, i as i32), id);
                    assert_eq!(choice(id as i32), Some(Choice::Swatch(expected)));
                    let state = GetMenuState(menu.handle, id, MF_BYCOMMAND);
                    assert_ne!(state, u32::MAX);
                    assert_eq!(state & MF_CHECKED != 0, expected == selected);
                    let mut item = MENUITEMINFOW {
                        cbSize: size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_DATA,
                        ..Default::default()
                    };
                    assert_ne!(GetMenuItemInfoW(menu.handle, id, 0, &mut item), 0);
                    assert_eq!(
                        item.dwItemData,
                        menu.accessibility.cast::<MSAAMENUINFO>().add(i).addr()
                    );
                    let info = &*std::ptr::with_exposed_provenance::<MSAAMENUINFO>(item.dwItemData);
                    assert_eq!(info.dwMSAASignature, MSAA_MENU_SIG as u32);
                    assert_eq!(
                        String::from_utf16(std::slice::from_raw_parts(
                            info.pszWText,
                            info.cchWText as usize
                        ))
                        .unwrap(),
                        NAMES[i]
                    );
                }
                assert_eq!(GetMenuItemID(GetSubMenu(menu.handle, 5), 0), CUSTOM + 1);
                assert_eq!(GetMenuItemID(GetSubMenu(menu.handle, 5), 1), CUSTOM);
            }
            assert_eq!(choice(CUSTOM as i32), Some(Choice::Custom));
            assert_eq!(choice(0), None);
        }
    }
}
