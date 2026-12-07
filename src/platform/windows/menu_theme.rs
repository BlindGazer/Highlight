//! Paint native popup rows without replacing native navigation or command dispatch.
use super::panel_theme;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

// String commands retain their text in HMENU for accessibility. Their ids can
// overlap between menus, so the caller chooses the table by the popup owner.
const TRAY: &[(u32, &str)] = &[(1, "Настройки"), (2, "Выход")];
const PANEL: &[(u32, &str)] = &[
    (1, "Контур: полупрозрачный пунктир"),
    (2, "Контур: сплошной"),
    (3, "Заливка: полупрозрачная"),
    (4, "Заливка: сплошная"),
    (5, "Без заливки"),
    (105, "Другой цвет…"),
    (106, "Пипетка: цвет документа"),
];
fn label(id: u32, tray: bool) -> Option<&'static str> {
    (if tray { TRAY } else { PANEL })
        .iter()
        .find(|x| x.0 == id)
        .map(|x| x.1)
}

#[derive(Default)]
pub(super) struct Background(HBRUSH);
impl Drop for Background {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }
}
// Callers destroy the borrowing HMENU in Drop, before fields are released.
pub(super) unsafe fn prepare(menu: HMENU, background: &mut Background) -> bool {
    unsafe {
        let n = GetMenuItemCount(menu);
        if n < 0 {
            return false;
        }
        let brush = CreateSolidBrush(panel_theme::current().surface);
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND,
            hbrBack: brush,
            ..Default::default()
        };
        if brush.is_null() {
            return false;
        }
        if SetMenuInfo(menu, &info) == 0 {
            DeleteObject(brush);
            return false;
        }
        background.0 = brush;
        for idx in 0..n {
            let mut item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE,
                ..Default::default()
            };
            if GetMenuItemInfoW(menu, idx as u32, 1, &mut item) == 0 {
                return false;
            }
            if item.fType & (MFT_SEPARATOR | MFT_OWNERDRAW) == 0 {
                item.fType |= MFT_OWNERDRAW;
                if SetMenuItemInfoW(menu, idx as u32, 1, &item) == 0 {
                    return false;
                }
            }
        }
        true
    }
}
#[cfg(test)]
#[test]
fn popup_brush_released_after_menu_for_each_controlled_palette() {
    unsafe {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetGuiResources(process: HANDLE, flag: u32) -> u32;
        }
        let process = windows_sys::Win32::System::Threading::GetCurrentProcess();
        let mut first = 0;
        for i in 1..=256 {
            panel_theme::test_palette(Some(panel_theme::Palette {
                surface: i * 256,
                text: 0xffffff,
                hover: 0,
                accent: 0xffff,
            }));
            let h = CreatePopupMenu();
            assert!(!h.is_null());
            let mut bg = Background::default();
            assert!(prepare(h, &mut bg));
            let b = bg.0;
            assert_eq!(GetObjectType(b), OBJ_BRUSH as u32);
            assert_ne!(DestroyMenu(h), 0);
            drop(bg);
            GdiFlush();
            if i == 16 {
                first = GetGuiResources(process, 0);
            }
            if i == 256 {
                assert!(GetGuiResources(process, 0) <= first + 4);
            }
        }
        panel_theme::test_palette(None);
    }
}
pub(super) unsafe fn measure(hwnd: HWND, data: LPARAM, tray: bool) -> bool {
    unsafe {
        let Some(row) = (data as *mut MEASUREITEMSTRUCT).as_mut() else {
            return false;
        };
        if row.CtlType != ODT_MENU || label(row.itemID, tray).is_none() {
            return false;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        row.itemWidth = (if tray { 145 } else { 260 }) * dpi / 96;
        row.itemHeight = 32 * dpi / 96;
        true
    }
}
pub(super) unsafe fn draw(hwnd: HWND, data: LPARAM, tray: bool) -> bool {
    unsafe {
        let Some(row) = (data as *const DRAWITEMSTRUCT).as_ref() else {
            return false;
        };
        if row.CtlType != ODT_MENU {
            return false;
        }
        let Some(title) = label(row.itemID, tray) else {
            return false;
        };
        let colors = panel_theme::current();
        let dc = row.hDC;
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        let r = row.rcItem;
        let mut text = r;
        let scale = |v: i32| v * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        SetDCBrushColor(
            dc,
            if row.itemState & ODS_SELECTED != 0 {
                colors.hover
            } else {
                colors.surface
            },
        );
        FillRect(dc, &r, GetStockObject(DC_BRUSH) as HBRUSH);
        SetTextColor(dc, colors.text);
        SetBkMode(dc, TRANSPARENT as i32);
        if !tray && (1..=5).contains(&row.itemID) {
            let x = r.left + scale(27);
            let y = (r.top + r.bottom) / 2;
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(dc, colors.text);
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            match row.itemID {
                1 => {
                    for offset in [0, 6, 12] {
                        MoveToEx(dc, x + scale(offset), y, std::ptr::null_mut());
                        LineTo(dc, x + scale(offset + 3), y);
                    }
                }
                2 => {
                    MoveToEx(dc, x, y, std::ptr::null_mut());
                    LineTo(dc, x + scale(16), y);
                }
                id => {
                    if id != 5 {
                        SelectObject(dc, GetStockObject(DC_BRUSH));
                        SetDCBrushColor(dc, if id == 3 { colors.hover } else { colors.text });
                    }
                    Rectangle(dc, x, y - scale(6), x + scale(15), y + scale(6));
                    if id==3 {for dx in [4,9]{MoveToEx(dc,x+scale(dx-2),y+scale(3),std::ptr::null_mut());LineTo(dc,x+scale(dx+3),y-scale(3));}}
                }
            }
            text.left += scale(54);
        } else if tray {
            let mut icon = r;
            icon.left += scale(10);
            let glyph = if row.itemID == 1 { 0x2699 } else { 0x23fb };
            DrawTextW(dc, &glyph, 1, &mut icon, DT_VCENTER | DT_SINGLELINE);
            text.left += scale(36);
        } else {
            text.left += scale(26);
        }
        let value: Vec<_> = title.encode_utf16().collect();
        DrawTextW(
            dc,
            value.as_ptr(),
            value.len() as i32,
            &mut text,
            DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if row.itemState & ODS_CHECKED != 0 {
            let mut mark = r;
            mark.left += scale(8);
            let tick = [0x2713u16];
            DrawTextW(dc, tick.as_ptr(), 1, &mut mark, DT_VCENTER | DT_SINGLELINE);
        }
        if row.itemState & ODS_SELECTED != 0 {
            let mut edge = r;
            InflateRect(&mut edge, -1, -1);
            SetDCBrushColor(dc, colors.accent);
            FrameRect(dc, &edge, GetStockObject(DC_BRUSH) as HBRUSH);
        }
        RestoreDC(dc, saved);
        true
    }
}
