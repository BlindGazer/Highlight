use super::{OwnedWindow, SETTINGS_DIM, STATE, settings};
use std::{io, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::*,
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const DIM: i32 = 1;
const TRACKBAR: *const u16 = w!("msctls_trackbar32");
const TBM_GETPOS: u32 = WM_USER;

struct UiFont(HFONT);
impl UiFont {
    fn new(height: i32, weight: i32) -> io::Result<Self> {
        let font = unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                CLEARTYPE_QUALITY.into(),
                0,
                w!("Segoe UI"),
            )
        };
        if font.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(font))
        }
    }
}
impl Drop for UiFont {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}
// Destroy the window and its children before releasing the borrowed fonts.
fn layout(id: i32) -> Option<[i32; 4]> {
    Some(match id {
        28 => [16, 8, 420, 31],
        27 => [16, 45, 420, 22],
        29 => [32, 78, 388, 32],
        20 => [32, 112, 388, 26],
        21 => [32, 145, 140, 29],
        22 => [181, 145, 102, 29],
        24 => [32, 193, 300, 23],
        23 => [387, 187, 33, 29],
        25 => [16, 232, 420, 24],
        26 => [16, 416, 180, 30],
        DIM => [196, 420, 239, 34],
        _ => return None,
    })
}
struct Metrics {
    dpi: i32,
    fonts: [UiFont; 3],
}
pub(super) struct Preferences(OwnedWindow, Box<Metrics>);

// The lowest gallery navigation button ends at 410 DIP. When the work area
// is shorter, keep native controls reachable with the standard vertical bar.
pub(super) unsafe fn reveal_focus(hwnd: HWND) {
    unsafe {
        let focus = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
        if IsChild(hwnd, focus) == 0 {
            return;
        }
        let mut r = RECT::default();
        let mut c = RECT::default();
        if GetWindowRect(focus, &mut r) == 0 || GetClientRect(hwnd, &mut c) == 0 {
            return;
        }
        MapWindowPoints(null_mut(), hwnd, (&mut r as *mut RECT).cast(), 2);
        let delta = if r.top < 0 {
            r.top
        } else {
            (r.bottom - c.bottom).max(0)
        };
        if delta != 0 {
            scroll_to(hwnd, 0, Some(GetScrollPos(hwnd, SB_VERT) + delta));
        }
    }
}
pub(super) unsafe fn scroll_view(hwnd: HWND, command: u32) {
    unsafe { scroll_to(hwnd, command, None) }
}
unsafe fn scroll_to(hwnd: HWND, command: u32, target: Option<i32>) {
    unsafe {
        let m = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Metrics;
        if m.is_null() {
            return;
        }
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        let dpi = (*m).dpi;
        let mut si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..Default::default()
        };
        GetScrollInfo(hwnd, SB_VERT, &mut si);
        let old = si.nPos;
        let page = (r.bottom - r.top).max(1);
        let line = (24 * dpi / 96).max(1);
        let p = match command {
            x if x == SB_LINEUP as u32 => old - line,
            x if x == SB_LINEDOWN as u32 => old + line,
            x if x == SB_PAGEUP as u32 => old - page,
            x if x == SB_PAGEDOWN as u32 => old + page,
            x if x == SB_THUMBTRACK as u32 || x == SB_THUMBPOSITION as u32 => si.nTrackPos,
            x if x == SB_TOP as u32 => 0,
            x if x == SB_BOTTOM as u32 => i32::MAX,
            _ => old,
        };
        si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
        si.nMin = 0;
        si.nMax = 480 * dpi / 96 - 1;
        si.nPage = page as u32;
        si.nPos = target.unwrap_or(p);
        let pos = SetScrollInfo(hwnd, SB_VERT, &si, 1);
        if pos != old {
            ScrollWindowEx(
                hwnd,
                0,
                old - pos,
                std::ptr::null(),
                std::ptr::null(),
                null_mut(),
                null_mut(),
                SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
            );
        }
    }
}
// WM_DPICHANGED supplies a suggested outer rect. Move all existing native
// children and switch every borrowed font before disposing of the old pair.
pub(super) unsafe fn dpi_changed(hwnd: HWND, dpi: i32, rect: &RECT) -> io::Result<()> {
    unsafe {
        let metrics = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Metrics;
        if metrics.is_null() || dpi <= 0 {
            return Ok(());
        }
        scroll_view(hwnd, SB_TOP as u32);
        let scale = |v: i32| (v * dpi + 48) / 96;
        let fonts = [
            UiFont::new((14 * dpi + 48) / 96, 400)?,
            UiFont::new((16 * dpi + 48) / 96, 600)?,
            UiFont::new((23 * dpi + 48) / 96, 600)?,
        ];
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            let next = GetWindow(child, GW_HWNDNEXT);
            let id = GetDlgCtrlID(child);
            let Some(layout) = layout(id) else {
                child = next;
                continue;
            };
            let [x, y, width, height] = layout.map(scale);
            if SetWindowPos(
                child,
                null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            child = next;
        }
        let mut desired = *rect;
        let mut mon = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST), &mut mon) != 0 {
            let work = mon.rcWork;
            let height = (desired.bottom - desired.top).clamp(1, (work.bottom - work.top).max(1));
            desired.top = desired.top.clamp(work.top, work.bottom - height);
            desired.bottom = desired.top + height;
        }
        if SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            desired.left,
            desired.top,
            desired.right - desired.left,
            desired.bottom - desired.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        (*metrics).dpi = dpi;
        let gallery_result = super::gallery::rebuild_for_dpi(hwnd, dpi as u32).or_else(|_| {
            super::gallery::destroy(hwnd);
            refresh(hwnd)
        });
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            let next = GetWindow(child, GW_HWNDNEXT);
            let id = GetDlgCtrlID(child);
            SendMessageW(
                child,
                WM_SETFONT,
                fonts[if id == 28 {
                    2
                } else {
                    usize::from((25..=27).contains(&id))
                }]
                .0 as usize,
                0,
            );
            child = next;
        }
        (*metrics).fonts = fonts;
        scroll_view(hwnd, SB_TOP as u32);
        reveal_focus(hwnd);
        RedrawWindow(
            hwnd,
            std::ptr::null(),
            std::ptr::null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN,
        );
        gallery_result
    }
}
pub(super) fn layout_dpi(hwnd: HWND) -> u32 {
    unsafe {
        if STATE.with_borrow(|s| s.preferences == hwnd) {
            let m = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Metrics;
            if !m.is_null() {
                return (*m).dpi as u32;
            }
        }
        windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96)
    }
}
pub(super) fn refresh(hwnd: HWND) -> io::Result<()> {
    if hwnd.is_null() {
        return Ok(());
    }
    let folder = STATE.with_borrow(|s| s.draft_folder.clone());
    let list = folder
        .as_ref()
        .map(|p| super::drafts::list(&settings::settings_dir()?, p))
        .transpose();
    let valid = list.is_ok();
    let files = list
        .as_ref()
        .ok()
        .and_then(|x| x.as_deref())
        .unwrap_or_default();
    let count = if valid {
        format!("Черновиков: {}", files.len())
    } else {
        "Не удалось прочитать черновики".into()
    };
    let label: Vec<_> = count.encode_utf16().chain([0]).collect();
    unsafe {
        SetDlgItemTextW(hwnd, 24, label.as_ptr());
        SetDlgItemTextW(
            hwnd,
            29,
            if folder.is_some() {
                w!("Esc сохраняет разметку в выбранной папке.")
            } else {
                w!("Чтобы сохранять разметку по Esc, выберите папку.")
            },
        );
        EnableWindow(GetDlgItem(hwnd, 22), folder.is_some() as i32);
        EnableWindow(GetDlgItem(hwnd, 23), (!files.is_empty()) as i32);
    }
    super::gallery::refresh(hwnd, files)?;
    if !valid {
        unsafe {
            SetDlgItemTextW(hwnd, 608, w!("Предпросмотр недоступен."));
        }
    }
    list.map(|_| ())
}
fn refresh_folder(hwnd: HWND) {
    use std::os::windows::ffi::OsStrExt;
    let text: Vec<u16> = STATE.with_borrow(|s| match s.draft_folder.as_ref() {
        Some(path) => path.as_os_str().encode_wide().chain([0]).collect(),
        None => "Сохранение черновиков отключено"
            .encode_utf16()
            .chain([0])
            .collect(),
    });
    unsafe {
        SetDlgItemTextW(hwnd, 20, text.as_ptr());
        let edit = GetDlgItem(hwnd, 20);
        SendMessageW(
            edit,
            EM_SETSEL,
            (text.len() - 1) as WPARAM,
            (text.len() - 1) as LPARAM,
        );
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    }
}
#[cfg(test)]
thread_local! {pub(super) static TEST_CONFIRM:std::cell::Cell<Option<bool>>=const{std::cell::Cell::new(None)}; static TEST_PICK:std::cell::RefCell<Option<Option<std::path::PathBuf>>>=const{std::cell::RefCell::new(None)};}
fn confirm_clear(hwnd: HWND, message: &[u16]) -> bool {
    #[cfg(test)]
    if let Some(answer) = TEST_CONFIRM.take() {
        return answer;
    }
    unsafe {
        MessageBoxW(
            hwnd,
            message.as_ptr(),
            w!("Удалить черновики"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
}
pub(super) fn folder_command(hwnd: HWND, id: usize) -> bool {
    if !(21..=23).contains(&id) {
        return false;
    }
    let result = (|| -> io::Result<()> {
        if id == 23 {
            let Some(folder) = STATE.with_borrow(|s| s.draft_folder.clone()) else {
                return Ok(());
            };
            let count = super::drafts::list(&settings::settings_dir()?, &folder)?.len();
            let message: Vec<u16> = format!(
                "Удалить черновики Highlight ({count}) в папке «{}»? Остальные файлы сохранятся.",
                folder.display()
            )
            .encode_utf16()
            .chain([0])
            .collect();
            if confirm_clear(hwnd, &message) {
                super::drafts::clear_confirmed(&settings::settings_dir()?, &folder)?;
                refresh(hwnd)?;
            }
            return Ok(());
        }
        let selected = if id == 22 {
            None
        } else {
            let initial = STATE.with_borrow(|s| s.draft_folder.clone());
            #[cfg(not(test))]
            let picked = super::folder_picker::pick(hwnd, initial.as_deref())?;
            #[cfg(test)]
            let picked = if let Some(value) = TEST_PICK.take() {
                value
            } else {
                super::folder_picker::pick(hwnd, initial.as_deref())?
            };
            let Some(path) = picked else {
                return Ok(());
            };
            if !path.is_absolute() || !path.is_dir() {
                return Err(io::Error::other("Укажите существующую папку полным путём"));
            };
            Some(path)
        };
        settings::store_folder(selected.as_deref())?;
        STATE.with_borrow_mut(|s| s.draft_folder = selected);
        refresh_folder(hwnd);
        refresh(hwnd)
    })();
    if let Err(e) = result {
        super::show_error(hwnd, "Не удалось изменить черновики.", &e)
    }
    true
}

#[cfg(test)]
pub(super) fn check_folder_commands(hwnd: HWND) {
    use std::{fs, os::windows::ffi::OsStrExt};
    let root = std::env::temp_dir().join(format!(
        "highlight-folder-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let (db, a, b) = (root.join("state"), root.join("A"), root.join("B"));
    fs::create_dir(&b).unwrap();
    fs::create_dir(&a).unwrap();
    settings::TEST_DIR.replace(Some(db.clone()));
    super::TEST_ERRORS.replace(Some(Vec::new()));
    let click = |id: i32| unsafe {
        SendMessageW(GetDlgItem(hwnd, id), BM_CLICK, 0, 0);
    };
    unsafe {
        for (notice, sender) in [
            (BN_DOUBLECLICKED as usize, GetDlgItem(hwnd, 21)),
            (BN_CLICKED as usize, GetDlgItem(hwnd, 22)),
            (BN_CLICKED as usize, null_mut()),
        ] {
            TEST_PICK.replace(Some(None));
            SendMessageW(hwnd, WM_COMMAND, (notice << 16) | 21, sender as LPARAM);
            assert_eq!(TEST_PICK.take(), Some(None));
        }
    }
    let select = |path: &std::path::Path| {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            SetDlgItemTextW(hwnd, 20, wide.as_ptr());
        }
        TEST_PICK.replace(Some(Some(path.to_owned())));
        click(21);
        assert_eq!(settings::load_folder().unwrap().as_deref(), Some(path));
    };
    let counter = |n| unsafe {
        let mut text = [0u16; 64];
        let len = GetDlgItemTextW(hwnd, 24, text.as_mut_ptr(), 64);
        assert_eq!(
            String::from_utf16_lossy(&text[..len as usize]),
            format!("Черновиков: {n}")
        );
        assert_eq!(
            windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(GetDlgItem(hwnd, 23))
                != 0,
            n > 0
        );
    };
    select(&b);
    counter(0);
    let keep = super::drafts::save(&db, &b, 1, 1, &[0x123456]).unwrap();
    let saved = fs::read(&keep).unwrap();
    refresh(hwnd).unwrap();
    counter(1);
    select(&a);
    counter(0);
    let own = super::drafts::save(&db, &a, 1, 1, &[0xaabbcc]).unwrap();
    refresh(hwnd).unwrap();
    let before = fs::read(&own).unwrap();
    let foreign = a.join("Highlight-example.bmp");
    let shot = a.join("capture.bmp");
    fs::write(&foreign, b"foreign").unwrap();
    fs::write(&shot, b"finished").unwrap();
    for yes in [false, true] {
        TEST_CONFIRM.set(Some(yes));
        click(23);
        assert!(TEST_CONFIRM.get().is_none());
        counter(if yes { 0 } else { 1 });
        if yes {
            assert!(!own.exists())
        } else {
            assert_eq!(fs::read(&own).unwrap(), before)
        }
        assert_eq!(fs::read(&keep).unwrap(), saved);
        assert_eq!(fs::read(&foreign).unwrap(), b"foreign");
        assert_eq!(fs::read(&shot).unwrap(), b"finished");
    }
    // A is still selected. Remove its last registered image externally; do
    // not reopen the window or commit the text the user is currently editing.
    let removed = super::drafts::save(&db, &a, 1, 1, &[0x112233]).unwrap();
    refresh(hwnd).unwrap();
    counter(1);
    unsafe {
        SetDlgItemTextW(hwnd, 20, w!("Путь в процессе ввода"));
    }
    fs::remove_file(removed).unwrap();
    unsafe {
        SendMessageW(hwnd, WM_ACTIVATE, WA_ACTIVE as usize, 0);
    }
    counter(0);
    unsafe {
        assert!(GetDlgItem(hwnd, 600).is_null());
        assert!(!GetDlgItem(hwnd, 608).is_null());
        let mut edit = [0u16; 64];
        let n = GetDlgItemTextW(hwnd, 20, edit.as_mut_ptr(), 64);
        assert_eq!(
            String::from_utf16_lossy(&edit[..n as usize]),
            "Путь в процессе ввода"
        );
    }
    assert_eq!(
        settings::load_folder().unwrap().as_deref(),
        Some(a.as_path())
    );
    let stale = super::drafts::save(&db, &a, 1, 1, &[0x332211]).unwrap();
    refresh(hwnd).unwrap();
    counter(1);
    fs::remove_file(stale).unwrap();
    click(600);
    counter(0);
    let reports = super::TEST_ERRORS.replace(Some(Vec::new())).unwrap();
    assert_eq!(reports.len(), 1);
    unsafe {
        let mut edit = [0u16; 64];
        let n = GetDlgItemTextW(hwnd, 20, edit.as_mut_ptr(), 64);
        assert_eq!(
            String::from_utf16_lossy(&edit[..n as usize]),
            "Путь в процессе ввода"
        );
    }
    click(22);
    assert!(settings::load_folder().unwrap().is_none());
    assert!(super::TEST_ERRORS.take().unwrap().is_empty());
    settings::TEST_DIR.take();
    fs::remove_dir_all(root).unwrap();
}
#[cfg(test)]
#[test]
fn controlled_settings_dpi_message() {
    unsafe {
        // The external runner owns this desktop until the entire suite exits.
        // A normal cargo test on Default must refuse, not open a GUI or silently skip.
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetThreadDesktop(tid: u32) -> HANDLE;
            fn GetUserObjectInformationW(
                obj: HANDLE,
                index: i32,
                buf: *mut std::ffi::c_void,
                size: u32,
                needed: *mut u32,
            ) -> i32;
        }
        let expected = std::env::var("HIGHLIGHT_TEST_DESKTOP")
            .expect("use tests/run_private_rust_suite.py from an ordinary token");
        assert!(
            expected
                .strip_prefix("HighlightRust")
                .is_some_and(|v| v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        );
        let desktop = GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let mut name = [0u16; 128];
        let mut used = 0;
        assert_ne!(
            GetUserObjectInformationW(desktop, 2, name.as_mut_ptr().cast(), 256, &mut used),
            0
        );
        assert_eq!(
            String::from_utf16(&name[..name.iter().position(|&v| v == 0).unwrap()]).unwrap(),
            expected
        );
        let instance =
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(super::window_proc),
            lpszClassName: super::CLASS,
            ..Default::default()
        };
        let atom = RegisterClassW(&class);
        if atom == 0 {
            let err = GetLastError();
            assert_eq!(err, ERROR_CLASS_ALREADY_EXISTS, "RegisterClassW: {err}");
        }
        let prefs = Preferences::create(instance, null_mut(), 14).unwrap();
        let h = prefs.hwnd();
        let root = std::env::temp_dir().join(format!(
            "highlight-dpi-{}-{}",
            std::process::id(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId()
        ));
        std::fs::create_dir(&root).unwrap();
        let db = root.join("db");
        let folder = root.join("drafts");
        std::fs::create_dir(&folder).unwrap();
        settings::TEST_DIR.replace(Some(db.clone()));
        for n in 0..7 {
            super::drafts::save(&db, &folder, 2, 2, &[n + 1, 2, 3, 4]).unwrap();
        }
        STATE.with_borrow_mut(|s| {
            s.preferences = h;
            s.draft_folder = Some(folder);
        });
        refresh(h).unwrap();
        assert!(super::gallery::command(h, 607, GetDlgItem(h, 607)));
        ShowWindow(h, SW_SHOWNOACTIVATE);
        SetFocus(GetDlgItem(h, 600));
        assert_eq!(
            windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus(),
            GetDlgItem(h, 600)
        );
        // Controlled high-contrast role mapping: use the actual focusable button's
        // draw handler with a private DC and sentinel attributes. No system theme change.
        let palette = super::panel_theme::Palette {
            surface: 0,
            text: 0xffffff,
            hover: 0x808080,
            accent: 0x00ffff,
        };
        super::panel_theme::test_palette(Some(palette));
        let surface = super::paint::Surface::new(120, 40).unwrap();
        for id in [21, 22, 23] {
            let item = DRAWITEMSTRUCT {
                CtlType: ODT_BUTTON,
                CtlID: id,
                hwndItem: GetDlgItem(h, id as i32),
                itemState: ODS_FOCUS,
                hDC: surface.dc,
                rcItem: RECT {
                    left: 0,
                    top: 0,
                    right: 120,
                    bottom: 40,
                },
                ..Default::default()
            };
            SetDCBrushColor(surface.dc, 0x112233);
            SetTextColor(surface.dc, 0xaabbcc);
            SetBkMode(surface.dc, OPAQUE as i32);
            assert_eq!(
                SendMessageW(h, WM_DRAWITEM, id as usize, (&raw const item) as LPARAM),
                1
            );
            assert_eq!(GetPixel(surface.dc, 0, 0), palette.accent);
            assert_eq!(GetPixel(surface.dc, 2, 2), palette.surface);
            assert_eq!(GetDCBrushColor(surface.dc), 0x112233);
            assert_eq!(GetTextColor(surface.dc), 0xaabbcc);
            assert_eq!(GetBkMode(surface.dc), OPAQUE as i32);
        }
        super::panel_theme::test_palette(None);
        drop(surface);
        let mut previous = None;
        for dpi in [216, 96, 216] {
            let rect = RECT {
                left: 32,
                top: 32,
                right: 32 + 464 * dpi / 96,
                bottom: 32 + 530 * dpi / 96,
            };
            SendMessageW(
                h,
                WM_DPICHANGED,
                (dpi as usize) * 65537,
                (&raw const rect) as LPARAM,
            );
            let tile = GetDlgItem(h, 600);
            assert_eq!(
                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus(),
                tile
            );
            assert!(!GetDlgItem(h, 606).is_null());
            assert!(GetDlgItem(h, 601).is_null());
            let mut r = RECT::default();
            assert_ne!(GetWindowRect(tile, &mut r), 0);
            let mut b = BITMAP::default();
            assert!(
                GetObjectW(
                    SendMessageW(tile, BM_GETIMAGE, IMAGE_BITMAP as usize, 0) as HBITMAP,
                    size_of::<BITMAP>() as i32,
                    (&mut b as *mut BITMAP).cast()
                ) > 0
            );
            let scale = |v| super::panel::scale(v, dpi as u32);
            assert_eq!(
                (r.right - r.left, r.bottom - r.top, b.bmWidth, b.bmHeight),
                (scale(132), scale(55), scale(45), scale(45))
            );
            if dpi == 216 {
                let coords = [r.left, r.top, r.right, r.bottom];
                if let Some(old) = previous {
                    assert_eq!(old, coords);
                }
                previous = Some(coords);
            }
        }
        // A short client still offers the last page command through the native bar.
        assert_ne!(
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                1044,
                430,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
            ),
            0
        );
        SendMessageW(h, WM_VSCROLL, SB_BOTTOM as usize, 0);
        assert!(GetScrollPos(h, SB_VERT) > 0);
        let back = GetDlgItem(h, 606);
        let mut br = RECT::default();
        assert_ne!(GetWindowRect(back, &mut br), 0);
        MapWindowPoints(null_mut(), h, (&mut br as *mut RECT).cast(), 2);
        let mut client = RECT::default();
        GetClientRect(h, &mut client);
        assert!(
            br.top >= 0 && br.bottom <= client.bottom,
            "{}..{} vs {}",
            br.top,
            br.bottom,
            client.bottom
        );
        assert!(super::gallery::command(h, 606, back));
        let offset = GetScrollPos(h, SB_VERT);
        let tile = GetDlgItem(h, 600);
        assert_ne!(GetWindowRect(tile, &mut br), 0);
        MapWindowPoints(null_mut(), h, (&mut br as *mut RECT).cast(), 2);
        assert_eq!(br.top, super::panel::scale(260, 216) - offset);
        SendMessageW(h, WM_VSCROLL, SB_TOP as usize, 0);
        assert_eq!(GetScrollPos(h, SB_VERT), 0);
        SetFocus(tile);
        let mut tab = MSG {
            hwnd: tile,
            message: WM_KEYDOWN,
            wParam: 9,
            ..Default::default()
        };
        assert_ne!(IsDialogMessageW(h, &mut tab), 0);
        reveal_focus(h);
        let focused = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
        assert_ne!(focused, tile);
        assert_ne!(GetWindowRect(focused, &mut br), 0);
        MapWindowPoints(null_mut(), h, (&mut br as *mut RECT).cast(), 2);
        assert!(br.top >= 0 && br.bottom <= client.bottom);
        {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
            struct Keys([u8; 256]);
            impl Drop for Keys {
                fn drop(&mut self) {
                    unsafe {
                        SetKeyboardState(self.0.as_ptr());
                    }
                }
            }
            let mut original = [0; 256];
            assert_ne!(GetKeyboardState(original.as_mut_ptr()), 0);
            let guard = Keys(original);
            let mut keys = original;
            keys[VK_SHIFT as usize] |= 128;
            assert_ne!(SetKeyboardState(keys.as_ptr()), 0);
            tab.hwnd = focused;
            assert_ne!(IsDialogMessageW(h, &mut tab), 0);
            reveal_focus(h);
            assert_eq!(GetFocus(), tile);
            drop(guard);
        }
        let short = RECT {
            left: 32,
            top: 32,
            right: 496,
            bottom: 242,
        };
        SendMessageW(h, WM_DPICHANGED, 96 * 65537, (&raw const short) as LPARAM);
        let tile = GetDlgItem(h, 600);
        assert_eq!(
            windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus(),
            tile
        );
        GetWindowRect(tile, &mut br);
        MapWindowPoints(null_mut(), h, (&mut br as *mut RECT).cast(), 2);
        GetClientRect(h, &mut client);
        assert!(br.top >= 0 && br.bottom <= client.bottom);
        let folder = STATE.with_borrow(|s| s.draft_folder.clone().unwrap());
        let files = super::drafts::list(&db, &folder).unwrap();
        std::fs::remove_file(&files[0]).unwrap();
        SendMessageW(h, WM_DPICHANGED, 216 * 65537, (&raw const short) as LPARAM);
        assert_eq!(
            (*(GetWindowLongPtrW(h, GWLP_USERDATA) as *const Metrics)).dpi,
            216
        );
        assert!(GetDlgItem(h, 607).is_null());
        assert!(!GetDlgItem(h, 600).is_null());
        super::gallery::destroy(h);
        STATE.with_borrow_mut(|s| {
            s.preferences = null_mut();
            s.draft_folder = None;
        });
        settings::TEST_DIR.take();
        drop(prefs);
        if atom != 0 && UnregisterClassW(super::CLASS, instance) == 0 {
            let err = GetLastError();
            panic!("UnregisterClassW: {err}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
impl Preferences {
    pub(super) fn create(instance: HINSTANCE, _host: HWND, dim: u8) -> io::Result<Self> {
        // SAFETY: The app owns the host on the current thread; text and classes are static.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_CONTROLPARENT | WS_EX_APPWINDOW,
                super::CLASS,
                w!("Настройки"),
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN | WS_VSCROLL,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                320,
                132,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let window = OwnedWindow(hwnd);
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
            let scale = |dip| (dip * dpi + 48) / 96;
            let fonts = [
                UiFont::new(scale(14), 400)?,
                UiFont::new(scale(16), 600)?,
                UiFont::new(scale(23), 600)?,
            ];
            let mut preferences = Self(window, Box::new(Metrics { dpi, fonts }));
            SetLastError(0);
            if SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                std::ptr::from_mut(&mut *preferences.1) as isize,
            ) == 0
                && GetLastError() != 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut pos = RECT::default();
            GetWindowRect(hwnd, &mut pos);
            let mut height = scale(530);
            if GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) != 0
            {
                let work = monitor.rcWork;
                height = height.min(work.bottom - work.top);
                pos.top = pos.top.clamp(work.top, work.bottom - height);
                pos.left = pos
                    .left
                    .clamp(work.left, (work.right - scale(464)).max(work.left));
            }
            if SetWindowPos(
                hwnd,
                null_mut(),
                pos.left,
                pos.top,
                scale(464),
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            for (class, text, id, style) in [
                (w!("STATIC"), w!("Настройки"), 28, 0),
                (w!("STATIC"), w!("Черновики"), 27, 0),
                (
                    w!("STATIC"),
                    w!("Esc сохраняет разметку в выбранной папке."),
                    29,
                    0,
                ),
                (
                    w!("EDIT"),
                    w!(""),
                    20,
                    WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32 | ES_READONLY as u32,
                ),
                (
                    w!("BUTTON"),
                    w!("Выбрать папку…"),
                    21,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                ),
                (
                    w!("BUTTON"),
                    w!("Отключить"),
                    22,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                ),
                (w!("STATIC"), w!("Черновиков: 0"), 24, 0),
                (
                    w!("BUTTON"),
                    w!("Удалить все черновики"),
                    23,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                ),
                (w!("STATIC"), w!("Предпросмотр"), 25, 0),
                (w!("STATIC"), w!("Затемнение экрана"), 26, 0),
                (
                    TRACKBAR,
                    w!("Затемнение экрана"),
                    DIM,
                    WS_TABSTOP | TBS_NOTICKS,
                ),
            ] {
                let [x, y, width, height] = layout(id).unwrap().map(scale);
                let control = CreateWindowExW(
                    0,
                    class,
                    text,
                    WS_CHILD | WS_VISIBLE | style,
                    x,
                    y,
                    width,
                    height,
                    hwnd,
                    id as usize as HMENU,
                    instance,
                    null_mut(),
                );
                if control.is_null() {
                    return Err(io::Error::last_os_error());
                }
                SendMessageW(
                    control,
                    WM_SETFONT,
                    preferences.1.fonts[if id == 28 {
                        2
                    } else {
                        usize::from((25..=27).contains(&id))
                    }]
                    .0 as usize,
                    1,
                );
            }
            SendDlgItemMessageW(
                hwnd,
                DIM,
                TBM_SETRANGE,
                1,
                (i32::from(settings::MAX) << 16 | i32::from(settings::MIN)) as isize,
            );
            let tips = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                TOOLTIPS_CLASSW,
                null_mut(),
                WS_POPUP | TTS_ALWAYSTIP,
                0,
                0,
                0,
                0,
                hwnd,
                null_mut(),
                instance,
                null_mut(),
            );
            if tips.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut tool = TTTOOLINFOW {
                cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
                uFlags: TTF_IDISHWND | TTF_SUBCLASS,
                hwnd,
                uId: GetDlgItem(hwnd, 23) as usize,
                lpszText: w!("Удалить все черновики").cast_mut(),
                ..Default::default()
            };
            if SendMessageW(tips, TTM_ADDTOOLW, 0, &mut tool as *mut _ as LPARAM) == 0 {
                return Err(io::Error::other("TTM_ADDTOOLW"));
            }
            if SetWindowDisplayAffinity(tips, WDA_EXCLUDEFROMCAPTURE) == 0 {
                return Err(io::Error::last_os_error());
            }
            scroll_view(hwnd, SB_TOP as u32);
            set_dim(hwnd, dim);
            refresh_folder(hwnd);
            Ok(preferences)
        }
    }

    pub(super) fn hwnd(&self) -> HWND {
        self.0.0
    }
}

pub(super) fn set_dim(hwnd: HWND, dim: u8) {
    if !hwnd.is_null() {
        // SAFETY: The caller runs on the thread that owns the preferences window.
        unsafe { SendDlgItemMessageW(hwnd, DIM, TBM_SETPOS, 1, dim.into()) };
    }
}

pub(super) fn set_above_overlay(hwnd: HWND, active: bool) -> io::Result<()> {
    // SAFETY: The preferences window belongs to the calling GUI thread.
    let positioned = unsafe {
        // Ordinary settings are capturable, unlike controls over an active annotation.
        if SetWindowDisplayAffinity(
            hwnd,
            if active {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            },
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        SetWindowPos(
            hwnd,
            if active { HWND_TOPMOST } else { HWND_NOTOPMOST },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    };
    if positioned == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn show(hwnd: HWND) -> io::Result<()> {
    let (dim, active) = STATE.with_borrow(|state| (state.applied_dim, state.active));
    refresh_folder(hwnd);
    // A disconnected draft folder must not prevent opening settings to change it.
    if let Err(e) = refresh(hwnd) {
        eprintln!("Не удалось обновить предпросмотр: {e}");
    }
    set_above_overlay(hwnd, active)?;
    set_dim(hwnd, dim);
    // SAFETY: Both windows belong to the current GUI thread.
    unsafe {
        ShowWindow(
            hwnd,
            if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        if SetForegroundWindow(hwnd) != 0 {
            SetFocus(GetDlgItem(hwnd, 21));
        }
    }
    Ok(())
}

pub(super) fn scroll(hwnd: HWND, sender: HWND, code: u32) {
    // Apply on keyboard/page changes or thumb release, not on every drag pixel.
    // SAFETY: Both HWNDs were created on the app's GUI thread.
    unsafe {
        let slider = GetDlgItem(hwnd, DIM);
        if slider.is_null() || !super::slider_notification(slider, sender, code) {
            return;
        }
        let dim = SendMessageW(slider, TBM_GETPOS, 0, 0) as u8;
        let host = STATE.with_borrow(|s| s.host);
        SendMessageW(host, SETTINGS_DIM, dim.into(), 0);
    }
}

pub(super) fn draw_trash(data: LPARAM) -> bool {
    unsafe {
        let Some(item) = (data as *const DRAWITEMSTRUCT).as_ref() else {
            return false;
        };
        if item.CtlType != ODT_BUTTON || !(21..=23).contains(&item.CtlID) {
            return false;
        }
        let dc = item.hDC;
        let entry_dc = SaveDC(dc);
        if entry_dc == 0 {
            return false;
        }
        let mut r = item.rcItem;
        let palette = super::panel_theme::current();
        let brush = GetStockObject(DC_BRUSH) as HBRUSH;
        SetDCBrushColor(
            dc,
            if item.itemState & ODS_SELECTED != 0 {
                palette.hover
            } else {
                palette.surface
            },
        );
        FillRect(dc, &r, brush);
        SetDCBrushColor(
            dc,
            if item.itemState & ODS_FOCUS != 0 {
                palette.accent
            } else {
                palette.hover
            },
        );
        FrameRect(dc, &r, brush);
        if item.CtlID != 23 {
            let mut title = [0u16; 96];
            let n = GetWindowTextW(item.hwndItem, title.as_mut_ptr(), title.len() as i32);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(
                dc,
                if item.itemState & ODS_DISABLED != 0 {
                    GetSysColor(COLOR_GRAYTEXT)
                } else {
                    palette.text
                },
            );
            DrawTextW(
                dc,
                title.as_ptr(),
                n,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            if item.itemState & ODS_FOCUS != 0 {
                InflateRect(&mut r, -3, -3);
                DrawFocusRect(dc, &r);
            }
            RestoreDC(dc, entry_dc);
            return true;
        }
        let x = (r.right + r.left) / 2;
        let y = (r.bottom + r.top) / 2;
        let u = ((r.bottom - r.top) / 8).max(1);
        let saved = SaveDC(dc);
        if saved != 0 {
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(
                dc,
                if item.itemState & ODS_DISABLED != 0 {
                    GetSysColor(COLOR_GRAYTEXT)
                } else {
                    palette.text
                },
            );
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            Rectangle(dc, x - u, y - u, x + u + 1, y + 2 * u);
            MoveToEx(dc, x - 2 * u, y - u - 1, null_mut());
            LineTo(dc, x + 2 * u, y - u - 1);
            MoveToEx(dc, x - u / 2, y - u - 3, null_mut());
            LineTo(dc, x + u / 2 + 1, y - u - 3);
            RestoreDC(dc, saved);
        }
        if item.itemState & ODS_FOCUS != 0 {
            InflateRect(&mut r, -3, -3);
            DrawFocusRect(dc, &r);
        }
        RestoreDC(dc, entry_dc);
        true
    }
}
pub(super) fn control_color(dc: HDC, hwnd: HWND) -> LRESULT {
    let p = super::panel_theme::current();
    unsafe {
        let color = if matches!(GetDlgCtrlID(hwnd), 24 | 29) {
            p.hover
        } else {
            p.surface
        };
        SetTextColor(dc, p.text);
        SetBkColor(dc, color);
        SetDCBrushColor(dc, color);
        GetStockObject(DC_BRUSH) as LRESULT
    }
}
pub(super) fn paint(hwnd: HWND) {
    // SAFETY: Invoked for WM_PAINT on this live window. PAINTSTRUCT is output storage.
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut paint);
        if !dc.is_null() {
            let palette = super::panel_theme::current();
            let brush = GetStockObject(DC_BRUSH) as HBRUSH;
            SetDCBrushColor(dc, palette.surface);
            FillRect(dc, &paint.rcPaint, brush);
            let dpi = layout_dpi(hwnd) as i32;
            let scaled = |v| v * dpi / 96;
            let card = RECT {
                left: scaled(16),
                top: scaled(70) - GetScrollPos(hwnd, SB_VERT),
                right: scaled(436),
                bottom: scaled(222) - GetScrollPos(hwnd, SB_VERT),
            };
            SetDCBrushColor(dc, palette.hover);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(dc, palette.hover);
            RoundRect(
                dc,
                card.left,
                card.top,
                card.right,
                card.bottom,
                scaled(12),
                scaled(12),
            );
            SetDCPenColor(dc, palette.surface);
            let line = card.top + scaled(113);
            MoveToEx(dc, scaled(32), line, null_mut());
            LineTo(dc, scaled(420), line);
        }
        EndPaint(hwnd, &paint);
    }
}
