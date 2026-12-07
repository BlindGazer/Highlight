use std::{io, ptr::null};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT, S_OK, WPARAM},
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NIM_SETFOCUS, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu,
                GetCursorPos, GetForegroundWindow, GetSystemMetrics, HICON, HMENU, LR_DEFAULTCOLOR,
                MF_SEPARATOR, MF_STRING, PostMessageW, SM_MENUDROPALIGNMENT, SetForegroundWindow,
                TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_RIGHTBUTTON,
                TPM_VERTICAL, TPMPARAMS, TrackPopupMenuEx, WM_APP, WM_CONTEXTMENU, WM_NULL,
            },
        },
    },
    core::w,
};

pub(super) const CALLBACK: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
// shellapi.h defines NIN_KEYSELECT as NIN_SELECT | NINF_KEY (0x1).
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;
const SETTINGS: i32 = 1;
const EXIT: i32 = 2;

pub(super) enum Action {
    Settings,
    Exit,
}

/// Keep one registration per hidden top-level host, on its GUI thread. Drop it before the host.
pub(super) struct Tray(HWND);

pub(super) fn add(hwnd: HWND) -> io::Result<Tray> {
    publish(hwnd, false)?;
    Ok(Tray(hwnd))
}

/// Republish the icon for the live GUI host on Explorer's `TaskbarCreated` broadcast.
pub(super) fn restore(hwnd: HWND) -> io::Result<()> {
    publish(hwnd, true)
}

impl Drop for Tray {
    fn drop(&mut self) {
        notify(self.0, NIM_DELETE);
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn notify(hwnd: HWND, message: u32) {
    // SAFETY: Shell reads the initialized identifier synchronously; there are no borrowed handles.
    unsafe { Shell_NotifyIconW(message, &icon_data(hwnd)) };
}

fn publish(hwnd: HWND, restoring: bool) -> io::Result<()> {
    let icon = Glyph::new()?;
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = CALLBACK;
    data.hIcon = icon.0;
    for (dest, code) in data.szTip.iter_mut().zip("Highlight".encode_utf16()) {
        *dest = code;
    }
    // SAFETY: The icon and initialized buffers live until both synchronous Shell calls finish.
    unsafe {
        // TaskbarCreated can also follow a DPI change, when the registration might still exist.
        if restoring && Shell_NotifyIconW(NIM_MODIFY, &data) != 0 {
            return Ok(());
        }
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            return Err(io::Error::other(
                "Не удалось добавить значок Highlight в область уведомлений",
            ));
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if Shell_NotifyIconW(NIM_SETVERSION, &data) == 0 {
            notify(hwnd, NIM_DELETE);
            return Err(io::Error::other(
                "Не удалось включить события трея Highlight версии 4",
            ));
        }
    }
    Ok(())
}

/// On `CALLBACK`, pass `lParam as WPARAM`, not the message's `wParam`. In VERSION_4,
/// the event is in the low word and the tray icon ID is in the high word.
pub(super) fn menu(hwnd: HWND, event: WPARAM) -> Option<Action> {
    let event = event as u32;
    if event >> 16 != ICON_ID || !matches!(event & 0xffff, WM_CONTEXTMENU | NIN_KEYSELECT) {
        return None;
    }

    let id = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    };
    let mut rect = RECT::default();
    let mut anchor = POINT::default();
    let popup = Popup::new()?;
    // SAFETY: The caller supplies the live, activatable top-level host on its GUI thread.
    // `popup` and all local buffers survive the modal menu call, including message dispatch.
    let command = unsafe {
        let mut placement = None;
        let mut flags = TPM_NONOTIFY | TPM_RETURNCMD | TPM_RIGHTBUTTON;
        let align_right = GetSystemMetrics(SM_MENUDROPALIGNMENT) != 0;
        flags |= if align_right {
            TPM_RIGHTALIGN
        } else {
            TPM_LEFTALIGN
        };
        // WM_CONTEXTMENU's callback coordinates aren't documented; locate the icon ourselves.
        if Shell_NotifyIconGetRect(&id, &mut rect) == S_OK {
            anchor.x = if align_right { rect.right } else { rect.left };
            anchor.y = rect.top;
            flags |= TPM_VERTICAL;
            placement = Some(TPMPARAMS {
                cbSize: size_of::<TPMPARAMS>() as u32,
                rcExclude: rect,
            });
        } else if GetCursorPos(&mut anchor) == 0 {
            return None;
        }

        // Without foreground ownership Windows may leave the menu open on an outside click.
        if GetForegroundWindow() != hwnd && SetForegroundWindow(hwnd) == 0 {
            return None;
        }
        let command = TrackPopupMenuEx(
            popup.0,
            flags,
            anchor.x,
            anchor.y,
            hwnd,
            placement.as_ref().map_or(null(), std::ptr::from_ref),
        );
        // The task-switch workaround must be queued after the modal call, even on cancellation.
        PostMessageW(hwnd, WM_NULL, 0, 0);
        command
    };

    match command {
        SETTINGS => Some(Action::Settings),
        EXIT => Some(Action::Exit),
        _ => {
            notify(hwnd, NIM_SETFOCUS);
            None
        }
    }
}

struct Popup(HMENU, super::menu_theme::Background);

impl Popup {
    fn new() -> Option<Self> {
        // SAFETY: Own the menu immediately and pass static NUL-terminated UTF-16 labels.
        unsafe {
            let handle = CreatePopupMenu();
            if handle.is_null() {
                return None;
            }
            let mut popup = Self(handle, Default::default());
            if AppendMenuW(handle, MF_STRING, SETTINGS as usize, w!("Настройки")) == 0
                || AppendMenuW(handle, MF_SEPARATOR, 0, null()) == 0
                || AppendMenuW(handle, MF_STRING, EXIT as usize, w!("Выход")) == 0
            {
                return None;
            }
            super::menu_theme::prepare(handle, &mut popup.1).then_some(popup)
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: This unattached menu is owned exclusively by this guard.
        unsafe { DestroyMenu(self.0) };
    }
}

struct Glyph(HICON);

impl Glyph {
    fn new() -> io::Result<Self> {
        // SAFETY: ICON is a DWORD-aligned, complete RT_ICON DIB: header, BGRA XOR bitmap,
        // and a 1-bit AND mask. The API reads it synchronously and returns a non-shared icon.
        let icon = unsafe {
            CreateIconFromResourceEx(
                ICON.as_ptr().cast(),
                size_of_val(&ICON) as u32,
                1,
                0x0003_0000,
                0,
                0,
                LR_DEFAULTCOLOR,
            )
        };
        if icon.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(icon))
        }
    }
}

impl Drop for Glyph {
    fn drop(&mut self) {
        // SAFETY: CreateIconFromResourceEx was called without LR_SHARED; Shell copied the icon.
        unsafe { DestroyIcon(self.0) };
    }
}

// An amber marker stroke on a rounded graphite tile, with transparent corners.
const PIXELS: [&[u8; 16]; 16] = [
    b"..############..",
    b".##############.",
    b"################",
    b"###########oo###",
    b"##########oooo##",
    b"#########ooooo##",
    b"########ooooo###",
    b"#######ooooo####",
    b"######ooooo#####",
    b"#####ooooo######",
    b"####ooooo#######",
    b"###ooooo########",
    b"###oooo#########",
    b"###oo###########",
    b".##############.",
    b"..############..",
];
const SIDE: usize = 32;
const HEADER_WORDS: usize = 10;
const MASK_OFFSET: usize = HEADER_WORDS + SIDE * SIDE;
static ICON: [u32; MASK_OFFSET + SIDE] = {
    let mut bits = [0; MASK_OFFSET + SIDE];
    bits[0] = 40; // BITMAPINFOHEADER, BI_RGB
    bits[1] = SIDE as u32;
    bits[2] = (SIDE * 2) as u32; // Combined height of the XOR and AND bitmaps.
    bits[3] = (32 << 16) | 1; // 32 bits per pixel, one plane.
    let mut y = 0;
    while y < SIDE {
        let mut x = 0;
        while x < SIDE {
            let row = SIDE - 1 - y; // Positive DIB height means bottom-up.
            bits[HEADER_WORDS + row * SIDE + x] = match PIXELS[y / 2][x / 2] {
                b'o' => 0xffff_c64d,
                b'#' => 0xff26_3145,
                _ => {
                    // One DWORD per mask row, MSB first in each byte.
                    bits[MASK_OFFSET + row] |= 1 << (x / 8 * 8 + 7 - x % 8);
                    0
                }
            };
            x += 1;
        }
        y += 1;
    }
    bits
};
