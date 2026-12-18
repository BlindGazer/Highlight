use std::io;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, S_OK, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{LIM_SMALL, LoadIconMetric},
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NIM_SETFOCUS, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
            NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{DestroyIcon, GetCursorPos, HICON, WM_APP, WM_CONTEXTMENU},
    },
};

pub(super) const CALLBACK: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
// Full Windows SDK NOTIFYICONDATAW layout for the shipped x64 application.
#[cfg(target_arch = "x86_64")]
const _: () = assert!(size_of::<NOTIFYICONDATAW>() == 976);
const NIN_KEYSELECT: u32 = NIN_SELECT | 0x1;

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
    register(data, restoring, |message, data| {
        // SAFETY: The owned icon and initialized buffers outlive the synchronous call.
        unsafe { Shell_NotifyIconW(message, data) != 0 }
    })
}

fn register(
    data: NOTIFYICONDATAW,
    restoring: bool,
    mut shell: impl FnMut(u32, &NOTIFYICONDATAW) -> bool,
) -> io::Result<()> {
    // TaskbarCreated can also follow a DPI change with the registration still intact.
    let (first, fallback) = if restoring {
        (NIM_MODIFY, NIM_ADD)
    } else {
        (NIM_ADD, NIM_MODIFY)
    };
    if !shell(first, &data) && !shell(fallback, &data) {
        return Err(io::Error::other(
            super::settings_window::language().text(
                "Область уведомлений отклонила значок Highlight (NIM_ADD, NIM_MODIFY)",
                "The notification area rejected the Highlight icon (NIM_ADD, NIM_MODIFY)",
            ),
        ));
    }
    let mut id = icon_data(data.hWnd);
    id.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    if shell(NIM_SETVERSION, &id) {
        return Ok(());
    }
    if !shell(NIM_DELETE, &id) {
        return Err(io::Error::other(
            super::settings_window::language().text(
                "Область уведомлений отклонила NIM_SETVERSION и NIM_DELETE",
                "The notification area rejected NIM_SETVERSION and NIM_DELETE",
            ),
        ));
    }
    Err(io::Error::other(super::settings_window::language().text(
        "Область уведомлений отклонила NIM_SETVERSION",
        "The notification area rejected NIM_SETVERSION",
    )))
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    fn check(restoring: bool, expected: &[(u32, bool)]) -> io::Result<()> {
        let hwnd = std::ptr::dangling_mut(); // Opaque mock identity; never dereferenced.
        let mut calls = expected.iter();
        let result = register(icon_data(hwnd), restoring, |message, data| {
            let &(next, accepted) = calls.next().expect("unexpected Shell call");
            assert_eq!(message, next);
            assert_eq!((data.hWnd, data.uID), (hwnd, ICON_ID));
            assert_eq!(data.cbSize as usize, size_of::<NOTIFYICONDATAW>());
            if message == NIM_SETVERSION {
                // SAFETY: register writes uVersion immediately before this call.
                assert_eq!(unsafe { data.Anonymous.uVersion }, NOTIFYICON_VERSION_4);
            }
            accepted
        });
        assert!(calls.next().is_none(), "missing Shell call");
        result
    }

    #[test]
    fn startup_adds_or_recovers_existing_registration() {
        check(false, &[(NIM_ADD, true), (NIM_SETVERSION, true)]).unwrap();
        check(false, &[(NIM_ADD, false), (NIM_MODIFY, true), (NIM_SETVERSION, true)]).unwrap();
    }

    #[test]
    fn restore_updates_or_recreates_registration() {
        check(true, &[(NIM_MODIFY, true), (NIM_SETVERSION, true)]).unwrap();
        check(true, &[(NIM_MODIFY, false), (NIM_ADD, true), (NIM_SETVERSION, true)]).unwrap();
    }

    #[test]
    fn total_refusal_is_an_error_without_deletion() {
        assert!(check(false, &[(NIM_ADD, false), (NIM_MODIFY, false)]).is_err());
        assert!(check(true, &[(NIM_MODIFY, false), (NIM_ADD, false)]).is_err());
    }

    #[test]
    fn version_refusal_rolls_back_and_reports_failed_deletion() {
        for deleted in [false, true] {
            let err = check(false, &[(NIM_ADD, false), (NIM_MODIFY, true),
                (NIM_SETVERSION, false), (NIM_DELETE, deleted)]).unwrap_err();
            assert_eq!(err.to_string().contains("NIM_DELETE"), !deleted);
        }
    }
}

/// Version 4 packs the icon ID above the mouse notification. A single click is not a shortcut.
pub(super) fn opens_settings(event: WPARAM) -> bool {
    event as u32 == (ICON_ID << 16 | windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONDBLCLK)
}

#[cfg(test)]
#[test]
fn only_our_primary_double_click_opens_settings() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDBLCLK, WM_LBUTTONUP};
    for (id, event, expected) in [(ICON_ID, WM_LBUTTONDBLCLK, true), (2, WM_LBUTTONDBLCLK, false),
        (ICON_ID, WM_LBUTTONUP, false), (ICON_ID, NIN_SELECT, false),
        (ICON_ID, WM_CONTEXTMENU, false), (ICON_ID, NIN_KEYSELECT, false)] {
        assert_eq!(opens_settings(((id << 16) | event) as WPARAM), expected);
    }
}

/// Decode the version-4 notification and resolve the shell's anchor in device pixels.
pub(super) fn anchor(hwnd: HWND, event: WPARAM, coordinates: WPARAM) -> Option<RECT> {
    let event = event as u32;
    let point_anchor = |point: POINT| RECT {
        left: point.x,
        right: point.x,
        top: point.y,
        bottom: point.y,
    };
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
    // SAFETY: The identity and output storage are initialized for the synchronous shell call.
    unsafe {
        if Shell_NotifyIconGetRect(&id, &mut rect) == S_OK {
            return Some(rect);
        }
        let mut point = POINT::default();
        if event & 0xffff == NIN_KEYSELECT {
            return Some(point_anchor(POINT {
                x: coordinates as i16 as i32,
                y: (coordinates >> 16) as i16 as i32,
            }));
        }
        (GetCursorPos(&mut point) != 0).then(|| point_anchor(point))
    }
}

pub(super) fn restore_focus(hwnd: HWND) {
    notify(hwnd, NIM_SETFOCUS);
}

struct Glyph(HICON);

impl Glyph {
    fn new() -> io::Result<Self> {
        // SAFETY: NULL requests the current EXE, which remains loaded for this call.
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        if module.is_null() {
            return Err(io::Error::last_os_error());
        }
        // GPUI and Explorer use the same group (ordinal 1 in packaging/highlight.rc).
        // SAFETY: MAKEINTRESOURCEW(1) is an ordinal, not a string to dereference.
        let mut icon = std::ptr::null_mut();
        let hr = unsafe { LoadIconMetric(module, 1usize as *const u16, LIM_SMALL, &mut icon) };
        if hr != S_OK || icon.is_null() {
            return Err(io::Error::other(format!("LoadIconMetric: HRESULT {hr:#010x}")));
        }
        Ok(Self(icon))
    }
}

#[cfg(test)]
#[test]
fn startup_tray_glyph_loads_without_shell_registration() {
    // Exercise the startup loader without registering with the shell.
    let glyph = Glyph::new().expect("Windows must accept Highlight's embedded RT_ICON");
    assert!(!glyph.0.is_null());
}

impl Drop for Glyph {
    fn drop(&mut self) {
        // SAFETY: LoadIconMetric returns an owned icon; Shell copied it synchronously.
        unsafe { DestroyIcon(self.0) };
    }
}
