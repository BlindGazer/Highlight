use super::{STATE, launch_capture, settings};
use crate::core::{Brush, InkSelection, Outline, Tool};
#[cfg(test)]
#[path = "color_menu.rs"]
mod color_menu;
#[cfg(test)]
#[path = "shape_menu.rs"]
mod shape_menu;
use std::{io, num::NonZeroU8, ptr::null_mut};
#[cfg(test)]
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Threading::GetCurrentThreadId,
        UI::{
            Controls::{Dialogs::*, *},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

#[path = "panel_layout.rs"]
mod layout;
pub(super) use layout::{HEIGHT, WIDTH, fit, ink_group, scale};
const DIM: usize = 10;
const PEN: usize = 11;
const MARKER: usize = 12;
const RECT: usize = 13;
const OVAL: usize = 14;
const COLOR: usize = 15;
const SIZE_3: usize = 16;
const SIZE_5: usize = 19;
const SIZE_8: usize = 20;

const CAMERA: usize = 17;
const SETTINGS: usize = 18;
const SHAPE_STYLE: usize = 22;
const WIDTHS: [(usize, u8); 3] = [(SIZE_3, 3), (SIZE_5, 5), (SIZE_8, 8)];
const ROW: [usize; 11] = [
    PEN,
    MARKER,
    RECT,
    OVAL,
    SHAPE_STYLE,
    COLOR,
    SIZE_3,
    SIZE_5,
    SIZE_8,
    SETTINGS,
    CAMERA,
];
pub(super) const HOVER_TIMER: usize = 1;
// Trackbar message from CommCtrl.h not exposed by windows-sys.
const TBM_GETPOS: u32 = WM_USER;

pub(super) fn create(panel: HWND, instance: HINSTANCE, dim: u8) -> io::Result<()> {
    // SAFETY: All controls belong to the live panel and are destroyed with it.
    unsafe {
        let common = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        if InitCommonControlsEx(&common) == 0 {
            return Err(io::Error::other("Не удалось загрузить элементы панели"));
        }
        let labels = [
            w!("Перо"),
            w!("Маркер"),
            w!("Прямоугольник"),
            w!("Эллипс"),
            w!("Контур и заливка фигуры"),
            w!("Цвет"),
            w!("Толщина 3 пикселя"),
            w!("Толщина 5 пикселей"),
            w!("Толщина 8 пикселей"),
            w!("Затемнение"),
            w!("Сделать снимок экрана"),
            w!("Затемнение экрана"),
        ];
        for (index, id) in ROW.into_iter().chain([DIM]).enumerate() {
            // Legacy controls exist only in the native regression fixture.
            if !cfg!(test) && matches!(id, SHAPE_STYLE | COLOR) { continue; }
            let label = labels[index];
            let (class, style) = if id == DIM {
                (TRACKBAR_CLASSW, WS_TABSTOP | TBS_NOTICKS)
            } else {
                (w!("BUTTON"), WS_TABSTOP | BS_OWNERDRAW as u32)
            };
            let (x, y, width, height) = if id == DIM {
                (6, 44, 180, 32)
            } else {
                layout::command(index, 96)
            };
            let control = CreateWindowExW(
                0,
                class,
                label,
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                width,
                height,
                panel,
                id as HMENU,
                instance,
                null_mut(),
            );
            if control.is_null() {
                return Err(io::Error::last_os_error());
            }
            SendMessageW(
                control,
                WM_SETFONT,
                GetStockObject(DEFAULT_GUI_FONT) as usize,
                1,
            );
        }
        SendDlgItemMessageW(
            panel,
            DIM as i32,
            TBM_SETRANGE,
            1,
            (i32::from(settings::MAX) << 16 | i32::from(settings::MIN)) as isize,
        );
        SendDlgItemMessageW(panel, DIM as i32, TBM_SETPOS, 1, dim.into());
        ShowWindow(GetDlgItem(panel, DIM as i32), SW_HIDE);
    }
    STATE.with_borrow_mut(|s| {
        s.style.rgb = s.ink_selection.rgb(s.light_apps);
        s.style.width = NonZeroU8::new(5).unwrap();
    });
    Ok(())
}

pub(super) unsafe fn arrange(panel: HWND, dpi: u32) {
    unsafe {
        for (index, id) in ROW.into_iter().enumerate() {
            let control = GetDlgItem(panel, id as i32);
            if !control.is_null() {
                let (x, y, w, h) = layout::command(index, dpi);
                MoveWindow(control, x, y, w, h, 1);
            }
        }
        MoveWindow(
            GetDlgItem(panel, DIM as i32),
            scale(6, dpi),
            scale(44, dpi),
            scale(180, dpi),
            scale(32, dpi),
            1,
        );
        ShowWindow(GetDlgItem(panel, DIM as i32), SW_HIDE);
    }
}
pub(super) fn focus_ink_neighbor(panel: HWND, backwards: bool) -> bool {
    // SAFETY: The panel and adjacent controls are owned by this GUI thread.
    unsafe {
        let target = GetDlgItem(panel, if backwards { OVAL } else { SIZE_3 } as i32);
        if target.is_null() || IsWindowEnabled(target) == 0 || IsWindowVisible(target) == 0 {
            return false;
        }
        SetForegroundWindow(panel);
        if GetForegroundWindow() != panel {
            return false;
        }
        SetFocus(target);
        GetForegroundWindow() == panel && GetFocus() == target
    }
}

pub(super) unsafe fn keyboard(msg: &MSG, input: HWND, panel: HWND) -> bool {
    if !STATE.with_borrow(|s| s.active) {
        return false;
    }
    // SAFETY: The queue message is live and these focus changes stay within Highlight.
    unsafe {
        let in_panel = msg.hwnd == panel || IsChild(panel, msg.hwnd) != 0;
        if msg.message == WM_KEYDOWN {
            #[cfg(not(test))]
            if in_panel && msg.wParam == VK_TAB as usize
                && [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().all(|key| GetKeyState(key as i32) >= 0)
            {
                let backwards = GetKeyState(VK_SHIFT as i32) < 0;
                let id = GetDlgCtrlID(msg.hwnd) as usize;
                if (id == OVAL && !backwards) || (id == SIZE_3 && backwards) {
                    use crate::ui::ink_buttons::Command;
                    if super::ink_windows::focus(if backwards { Command::Palette } else { Command::Shape }) {
                        return true;
                    }
                }
            }
            if (msg.hwnd == input || in_panel) && msg.wParam == VK_F6 as usize {
                if in_panel {
                    SetFocus(input);
                } else {
                    SetFocus(GetDlgItem(panel, PEN as i32));
                }
                return true;
            }
            if in_panel && msg.wParam == VK_ESCAPE as usize {
                SendMessageW(input, WM_KEYDOWN, VK_ESCAPE as usize, 0);
                return true;
            }
            if msg.hwnd == input && msg.wParam == VK_TAB as usize {
                let last = GetKeyState(VK_SHIFT as i32) < 0;
                SetFocus(GetDlgItem(panel, if last { CAMERA } else { PEN } as i32));
                return true;
            }
        }
        if in_panel && msg.message == WM_KEYDOWN && msg.wParam == VK_RETURN as usize {
            let id = GetDlgCtrlID(msg.hwnd) as usize;
            if ROW.contains(&id) {
                SendMessageW(msg.hwnd, BM_CLICK, 0, 0);
                return true;
            }
        }
        in_panel && IsDialogMessageW(panel, msg) != 0
    }
}

pub(super) unsafe fn command(panel: HWND, id: usize) {
    // SAFETY: This handles notifications from the panel's own child controls.
    unsafe {
        match id {
            SETTINGS => {
                let slider = GetDlgItem(panel, DIM as i32);
                let expand = IsWindowVisible(slider) == 0;
                let mut bounds = RECT::default();
                GetClientRect(panel, &mut bounds);
                let dpi = ((bounds.right * 96 + WIDTH / 2) / WIDTH).max(1) as u32;
                SetWindowPos(
                    panel,
                    null_mut(),
                    0,
                    0,
                    scale(WIDTH, dpi),
                    scale(if expand { 80 } else { HEIGHT }, dpi),
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                ShowWindow(slider, if expand { SW_SHOWNA } else { SW_HIDE });
                // Reposition on the next hover tick even if the pointer did not move.
                let tip = STATE.with_borrow(|s| s.tip);
                if !tip.is_null() {
                    ShowWindow(tip, SW_HIDE);
                }
            }
            PEN | MARKER | RECT | OVAL => {
                STATE.with_borrow_mut(|s| match id {
                    PEN => {
                        s.tool = Tool::Freehand;
                        s.style.brush = Brush::Pen;
                    }
                    MARKER => {
                        s.tool = Tool::Freehand;
                        s.style.brush = Brush::Marker;
                    }
                    RECT => {
                        s.tool = Tool::Outline(Outline::Rectangle);
                        s.style.brush = Brush::Pen;
                    }
                    _ => {
                        s.tool = Tool::Outline(Outline::Ellipse);
                        s.style.brush = Brush::Pen;
                    }
                });
                for button in [PEN, MARKER, RECT, OVAL] {
                    SendDlgItemMessageW(
                        panel,
                        button as i32,
                        BM_SETCHECK,
                        if button == id {
                            BST_CHECKED
                        } else {
                            BST_UNCHECKED
                        } as usize,
                        0,
                    );
                }
            }

            SIZE_3 | SIZE_5 | SIZE_8 => {
                for (button, width) in WIDTHS {
                    if button == id {
                        STATE.with_borrow_mut(|s| s.style.width = NonZeroU8::new(width).unwrap());
                    }
                    SendDlgItemMessageW(
                        panel,
                        button as i32,
                        BM_SETCHECK,
                        if button == id {
                            BST_CHECKED
                        } else {
                            BST_UNCHECKED
                        } as usize,
                        0,
                    );
                }
            }
            CAMERA => launch_capture(panel),
            _ => {}
        }
    }
}

#[cfg(test)]
pub(super) unsafe fn verify_widgets(panel: HWND) {
    unsafe {
        for dpi in [96, 144, 216] {
            arrange(panel, dpi);
            let mut right = i32::MIN;
            let mut top = None;
            for id in ROW {
                let h = GetDlgItem(panel, id as i32);
                let mut bounds = RECT::default();
                assert!(!h.is_null() && GetWindowRect(h, &mut bounds) != 0);
                assert!(bounds.left >= right && bounds.right > bounds.left);
                assert_eq!(*top.get_or_insert(bounds.top), bounds.top);
                assert!(GetWindowTextLengthW(h) > 0 && !tooltip_text(id).is_null());
                right = bounds.right;
            }
        }
        let input = STATE.with_borrow(|s| s.input);
        STATE.with_borrow_mut(|s| s.active = true);
        ShowWindow(panel, SW_SHOWNOACTIVATE);
        let tip = STATE.with_borrow(|s| s.tip);
        STATE.with_borrow_mut(|s| {
            s.hover = (
                SETTINGS,
                Some(std::time::Instant::now() - std::time::Duration::from_secs(1)),
            )
        });
        ShowWindow(tip, SW_SHOWNOACTIVATE);
        assert_ne!(IsWindowVisible(tip), 0);
        command(panel, SETTINGS);
        assert_eq!(IsWindowVisible(tip), 0);
        assert_ne!(IsWindowVisible(GetDlgItem(panel, DIM as i32)), 0);
        assert_eq!(STATE.with_borrow(|s| s.hover.0), SETTINGS);
        command(panel, SETTINGS);
        STATE.with_borrow_mut(|s| s.hover = (0, None));
        super::TEST_CAPTURE_URI.replace(Some(Vec::new()));
        SendMessageW(GetDlgItem(panel, CAMERA as i32), BM_CLICK, 0, 0);
        assert_eq!(
            super::TEST_CAPTURE_URI.take().unwrap(),
            ["ms-screenclip://capture/image?rectangle&api-version=1.2&user-agent=Highlight"]
        );
        let veil = STATE.with_borrow(|s| s.input);
        let sys_key = MSG {
            hwnd: veil,
            message: WM_KEYDOWN,
            wParam: b'S' as usize,
            ..Default::default()
        };
        assert!(!keyboard(&sys_key, veil, panel));
        assert!(!super::canvas_history_key(
            &sys_key,
            veil,
            STATE.with_borrow(|s| s.marks)
        ));
        assert!(!super::is_open_shortcut(
            1,
            ((b'S' as isize) << 16) | ((MOD_WIN | MOD_SHIFT) as isize)
        ));
        let veil = STATE.with_borrow(|s| s.veil);
        let alpha = || {
            let mut n = 0;
            assert_ne!(
                GetLayeredWindowAttributes(veil, null_mut(), &mut n, null_mut()),
                0
            );
            n
        };
        let dim_button = GetDlgItem(panel, SETTINGS as i32);
        let slider = GetDlgItem(panel, DIM as i32);
        for dim in [0, 14, 30, 60] {
            SendMessageW(slider, TBM_SETPOS, 1, dim);
            SendMessageW(panel, WM_HSCROLL, TB_THUMBTRACK as usize, slider as isize);
            assert_eq!(alpha(), settings::opacity(dim as u8));
        }
        SendMessageW(panel, WM_CONTEXTMENU, dim_button as usize, 0);
        assert_eq!(alpha(), 0);
        SendMessageW(panel, WM_CONTEXTMENU, dim_button as usize, 0);
        assert_eq!(alpha(), settings::opacity(60));
        SendMessageW(slider, TBM_SETPOS, 1, 14);
        SendMessageW(panel, WM_HSCROLL, TB_THUMBTRACK as usize, slider as isize);
        let key = |hwnd, vk| MSG {
            hwnd,
            message: WM_KEYDOWN,
            wParam: vk as usize,
            ..Default::default()
        };
        assert!(keyboard(&key(input, VK_F6), input, panel));
        assert_eq!(GetFocus(), GetDlgItem(panel, PEN as i32));
        let marker = GetDlgItem(panel, MARKER as i32);
        let pen = GetDlgItem(panel, PEN as i32);
        let mut keys = [0u8; 256];
        assert_ne!(GetKeyboardState(keys.as_mut_ptr()), 0);
        let mut test_keys = keys;
        test_keys[VK_SHIFT as usize] = 0;
        SetKeyboardState(test_keys.as_ptr());
        assert!(keyboard(&key(pen, VK_TAB), input, panel));
        assert_eq!(GetFocus(), marker);
        test_keys[VK_SHIFT as usize] = 0x80;
        SetKeyboardState(test_keys.as_ptr());
        assert!(keyboard(&key(marker, VK_TAB), input, panel));
        assert_eq!(GetFocus(), pen);
        SetKeyboardState(keys.as_ptr());
        SetFocus(marker);
        assert!(STATE.with_borrow(|s| s.style.brush == Brush::Pen));
        SendMessageW(marker, WM_KEYDOWN, VK_SPACE as usize, 0);
        SendMessageW(marker, WM_KEYUP, VK_SPACE as usize, 0);
        assert!(STATE.with_borrow(|s| s.style.brush == Brush::Marker));
        command(panel, PEN);
        assert!(keyboard(&key(marker, VK_RETURN), input, panel));
        ShowWindow(panel, SW_HIDE);
        STATE.with_borrow_mut(|s| s.active = false);
        assert!(STATE.with_borrow(|s| s.style.brush == Brush::Marker));
        command(panel, PEN);
        assert!(STATE.with_borrow(|s| s.style.brush == Brush::Pen));
    }
}
#[cfg(test)]
unsafe fn with_style_menu<T>(run: impl FnOnce() -> T) -> Option<T> {
    let tip = STATE.with_borrow_mut(|s| {
        if !s.active || s.style_menu_open || !s.color_dialog.is_null() {
            return None;
        }
        s.style_menu_open = true;
        s.hover = (0, None);
        Some(s.tip)
    })?;
    // SAFETY: The tooltip belongs to the current GUI thread and is live when set.
    if !tip.is_null() {
        unsafe { ShowWindow(tip, SW_HIDE) };
    }
    // Hiding the tooltip can dispatch messages before the menu starts.
    let active = STATE.with_borrow(|s| s.active);
    let result = active.then(run);
    STATE.with_borrow_mut(|s| s.style_menu_open = false);
    if finish_modal_escape() {
        return None;
    }
    STATE.with_borrow(|s| if s.active { result } else { None })
}

fn finish_modal_escape() -> bool {
    let pending = STATE.with_borrow_mut(|s| std::mem::take(&mut s.modal_escape) && s.active);
    if pending {
        let input = STATE.with_borrow(|s| s.input);
        unsafe {
            SendMessageW(input, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        }
    }
    pending
}
#[cfg(test)]
pub(super) unsafe fn check_modal_draft(input: HWND, dialog: HWND) {
    unsafe {
        use crate::core::{Button, Point};
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "highlight-modal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let db = root.join("state");
        super::settings::TEST_DIR.replace(Some(db.clone()));
        for color in [false, true] {
            let folder = root.join(if color { "color" } else { "menu" });
            fs::write(&folder, b"block").unwrap();
            STATE.with_borrow_mut(|s| {
                s.active = true;
                s.draft_folder = Some(folder.clone());
                s.drawing = Default::default();
                let p = Point { x: 1, y: 1 };
                s.drawing.begin(Button::Primary, Tool::Freehand, s.style, p);
                s.drawing.release(Button::Primary, p);
            });
            super::TEST_ERRORS.replace(Some(Vec::new()));
            super::paint::TEST_FRAME.replace(Some(super::paint::Frame {
                width: 1,
                height: 1,
                pixels: vec![0x123456],
            }));
            let key = MSG {
                hwnd: dialog,
                message: WM_KEYDOWN,
                wParam: VK_ESCAPE as usize,
                ..Default::default()
            };
            let arg = &key as *const _ as LPARAM;
            let dispatch = || {
                if color {
                    STATE.with_borrow_mut(|s| s.color_dialog = dialog);
                    assert_eq!(color_key_filter(MSGF_DIALOGBOX as i32, 0, arg), 1);
                    let mut cancel = MSG::default();
                    assert_ne!(
                        PeekMessageW(&mut cancel, dialog, WM_COMMAND, WM_COMMAND, PM_REMOVE),
                        0
                    );
                    assert_eq!(cancel.wParam, IDCANCEL as usize);
                    assert!(STATE.with_borrow(|s| s.active));
                    finish_color_dialog(input, false, Ok(None), super::ink_windows::session());
                } else {
                    let value = with_style_menu(|| {
                        assert_eq!(shape_menu::menu_key_filter(MSGF_MENU as i32, 0, arg), 1);
                        assert!(STATE.with_borrow(|s| s.active));
                    });
                    assert!(value.is_none());
                }
            };
            dispatch();
            assert!(STATE.with_borrow(|s| s.active
                && s.drawing.marks().count() == 1
                && s.pending_frame.is_some()));
            assert_eq!(super::TEST_ERRORS.take().unwrap().len(), 1);
            fs::remove_file(&folder).unwrap();
            fs::create_dir(&folder).unwrap();
            dispatch();
            assert!(!STATE.with_borrow(|s| s.active));
            assert_eq!(super::drafts::list(&db, &folder).unwrap().len(), 1);
        }
        STATE.with_borrow_mut(|s| s.draft_folder = None);
        super::settings::TEST_DIR.take();
        fs::remove_dir_all(root).unwrap();
    }
}
#[cfg(test)]
unsafe fn run_shape_style(
    panel: HWND,
    track: impl FnOnce(crate::core::ShapeStyle) -> io::Result<i32>,
) {
    // SAFETY: The panel and tooltip, when set, belong to this GUI thread.
    let result = unsafe {
        with_style_menu(|| {
            let style = STATE.with_borrow(|s| s.style.shape);
            track(style)
        })
    };
    match result {
        Some(Ok(command)) => {
            let changed = STATE.with_borrow_mut(|s| {
                let old = s.style.shape;
                shape_menu::apply(&mut s.style.shape, command);
                s.style.shape != old
            });
            if changed {
                invalidate_samples(panel, &[SHAPE_STYLE]);
            }
        }
        Some(Err(error)) => eprintln!("Не удалось открыть настройки фигуры: {error}"),
        None => {}
    }
}

#[cfg(test)]
unsafe fn run_palette(
    track: impl FnOnce(InkSelection) -> io::Result<Option<color_menu::Choice>>,
    open_custom: impl FnOnce(),
) {
    // SAFETY: The caller runs on the GUI thread with a live tooltip if one is set.
    let result = unsafe {
        with_style_menu(|| {
            let selected = STATE.with_borrow(|s| s.ink_selection);
            track(selected)
        })
    };
    match result {
        Some(Ok(Some(color_menu::Choice::Swatch(selection)))) => super::select_ink(selection),
        // The popup is destroyed and its Escape hook removed before opening the dialog.
        Some(Ok(Some(color_menu::Choice::Pick))) => {
            let input = STATE.with_borrow_mut(|s| {
                s.picking = true;
                s.input
            });
            unsafe {
                SetFocus(input);
            }
        }
        Some(Ok(Some(color_menu::Choice::Custom))) => open_custom(),
        Some(Err(error)) => eprintln!("Не удалось открыть палитру: {error}"),
        _ => {}
    }
}

#[cfg(test)]
pub(super) unsafe fn measure_menu(panel: HWND, data: LPARAM) -> bool {
    // SAFETY: This only handles synchronous measurements while our style menu is live.
    STATE.with_borrow(|s| s.style_menu_open)
        && unsafe { color_menu::measure(data, GetDpiForWindow(panel)) }
}

thread_local! {
    static COLOR_AFFINITY_ERROR: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// Returns whether the caller should restore the palette focus immediately.
pub(super) unsafe fn choose_color(panel: HWND) -> bool {
    // SAFETY: The modal API uses the custom color array only until it returns.
    // No model borrow crosses the modal message loop.
    unsafe {
        let session = super::ink_windows::session();
        let [r, g, b] = STATE.with_borrow(|s| s.style.rgb);
        let mut colors = [0u32; 16];
        let mut dialog = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: panel,
            rgbResult: u32::from_le_bytes([r, g, b, 0]),
            lpCustColors: colors.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN | CC_ENABLEHOOK,
            lpfnHook: Some(color_hook),
            ..Default::default()
        };
        let key_filter = SetWindowsHookExW(
            WH_MSGFILTER,
            Some(color_key_filter),
            null_mut(),
            GetCurrentThreadId(),
        );
        if key_filter.is_null() {
            super::show_rgb_notice(&io::Error::last_os_error(), session);
            return false;
        }
        let input = STATE.with_borrow(|s| s.input);
        // The common dialog disables its owner, not the separate drawing veil.
        let restore_input = IsWindowEnabled(input) != 0;
        if restore_input {
            EnableWindow(input, 0);
        }
        COLOR_AFFINITY_ERROR.set(None);
        let chosen = read_color_dialog(&mut dialog)
            .map_err(|code| io::Error::other(format!("ChooseColorW (0x{code:04X})")));
        let chosen = COLOR_AFFINITY_ERROR.take().map_or(chosen, |code| {
            Err(io::Error::other(format!("ChooseColorW capture exclusion: {}", io::Error::from_raw_os_error(code))))
        });
        UnhookWindowsHookEx(key_filter);
        finish_color_dialog(input, restore_input, chosen, session)
    }
}
unsafe fn finish_color_dialog(
    input: HWND,
    restore_input: bool,
    chosen: io::Result<Option<[u8; 3]>>,
    session: isize,
) -> bool {
    unsafe {
        let close_overlay = STATE.with_borrow_mut(|s| {
            s.color_dialog = null_mut();
            std::mem::take(&mut s.close_after_color_dialog)
        });
        if restore_input {
            EnableWindow(input, 1);
        }
        if finish_modal_escape() {
            return false;
        }
        if close_overlay {
            SendMessageW(input, super::CLOSE, 0, 0);
            return false;
        }
        if session != super::ink_windows::session() {
            return false;
        }
        match chosen {
            Ok(Some(rgb)) => super::select_ink(InkSelection::Custom(rgb)),
            Ok(None) => {},
            Err(error) => {
                super::show_rgb_notice(&error, session);
                return false;
            }
        }
        true
    }
}

// The caller keeps the owner, hook, and custom color buffers valid during tracking.
unsafe fn read_color_dialog(dialog: &mut CHOOSECOLORW) -> Result<Option<[u8; 3]>, u32> {
    // SAFETY: The caller supplies a valid dialog configuration. Read the common
    // dialog error immediately, before unhooking or reenabling any window.
    unsafe {
        if ChooseColorW(dialog) != 0 {
            let [r, g, b, _] = dialog.rgbResult.to_le_bytes();
            Ok(Some([r, g, b]))
        } else {
            match CommDlgExtendedError() {
                0 => Ok(None),
                code => Err(code),
            }
        }
    }
}

#[cfg(test)]
#[test]
fn color_dialog_reports_bad_structure_as_failure_not_cancellation() {
    let mut invalid = CHOOSECOLORW::default();
    // SAFETY: The structure is writable and has no borrowed pointers. Its
    // deliberately invalid size causes immediate validation without a UI.
    assert_eq!(
        unsafe { read_color_dialog(&mut invalid) },
        Err(CDERR_STRUCTSIZE)
    );
}

unsafe extern "system" fn color_key_filter(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: WH_MSGFILTER supplies a live MSG for nonnegative codes. This
    // hook runs only on our GUI thread while the native color picker is open.
    unsafe {
        if code == MSGF_DIALOGBOX as i32
            && let Some(key) = (l as *const MSG).as_ref()
            && key.message == WM_KEYDOWN
            && key.wParam == VK_ESCAPE as usize
        {
            let (input, dialog) = STATE.with_borrow(|s| (s.input, s.color_dialog));
            if !dialog.is_null()
                && (key.hwnd == dialog || IsChild(dialog, key.hwnd) != 0)
                && super::request_overlay_close(input)
            {
                STATE.with_borrow_mut(|s| s.modal_escape = true);
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}

unsafe extern "system" fn color_hook(hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> usize {
    if msg == WM_INITDIALOG {
        STATE.with_borrow_mut(|s| s.color_dialog = hwnd);
        // SAFETY: hwnd is the top-level dialog in this process. Never show the
        // picker if the OS does not let us exclude it from screenshots.
        unsafe {
            if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                COLOR_AFFINITY_ERROR.set(Some(GetLastError() as i32));
                if EndDialog(hwnd, 0) == 0 {
                    ShowWindow(hwnd, SW_HIDE);
                    PostMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0);
                }
                return 1;
            }
        }
    }
    0
}

#[cfg(test)]
pub(super) fn invalidate_color_samples(panel: HWND) {
    invalidate_samples(panel, &[COLOR, SHAPE_STYLE]);
}

#[cfg(test)]
fn invalidate_samples(panel: HWND, ids: &[usize]) {
    if !panel.is_null() {
        // SAFETY: The panel and its child controls belong to the calling GUI thread.
        unsafe {
            for &id in ids {
                let button = GetDlgItem(panel, id as i32);
                if !button.is_null() {
                    InvalidateRect(button, std::ptr::null(), 0);
                }
            }
        }
    }
}

pub(super) fn set_dim(panel: HWND, dim: u8) {
    if !panel.is_null() {
        // SAFETY: The panel belongs to the calling GUI thread.
        unsafe { SendDlgItemMessageW(panel, DIM as i32, TBM_SETPOS, 1, dim.into()) };
    }
}

pub(super) unsafe fn toggle_veil(panel: HWND, source: HWND) -> bool {
    unsafe {
        if source != GetDlgItem(panel, SETTINGS as i32) || source.is_null() {
            return false;
        }
        let (input, muted, dim) = STATE.with_borrow(|s| (s.veil, s.veil_muted, s.applied_dim));
        if SetLayeredWindowAttributes(
            input,
            0,
            if muted { settings::opacity(dim) } else { 0 },
            LWA_ALPHA,
        ) != 0
        {
            STATE.with_borrow_mut(|s| s.veil_muted = !muted);
            InvalidateRect(source, std::ptr::null(), 1);
        }
        true
    }
}

pub(super) unsafe fn scroll(panel: HWND, _input: HWND, sender: HWND, code: u32) {
    // SAFETY: The slider belongs to the live panel on this GUI thread.
    unsafe {
        let slider = GetDlgItem(panel, DIM as i32);
        if slider.is_null() || !super::slider_notification(slider, sender, code) {
            return;
        }
        let dim = SendMessageW(slider, TBM_GETPOS, 0, 0) as u8;
        if code == TB_THUMBTRACK {
            let result = if SetLayeredWindowAttributes(
                STATE.with_borrow(|s| s.veil),
                0,
                super::active_opacity(dim),
                LWA_ALPHA,
            ) == 0
            {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            };
            complete_dim_change(slider, dim, result);
        } else {
            super::change_preferred_dim(panel, dim);
        }
    }
}

unsafe fn complete_dim_change(slider: HWND, dim: u8, result: io::Result<()>) -> bool {
    if let Err(error) = result {
        eprintln!("Не удалось изменить затемнение: {error}");
        let applied = STATE.with_borrow(|s| s.applied_dim);
        // SAFETY: The caller supplies the live trackbar; no State borrow is held.
        unsafe { SendMessageW(slider, TBM_SETPOS, 1, applied.into()) };
        return false;
    }
    STATE.with_borrow_mut(|s| s.applied_dim = dim);
    true
}

#[cfg(test)]
pub(super) fn assert_palette_dispatch_and_close(panel: HWND, input: HWND) {
    // SAFETY: Live windows on the GUI thread. Substitute a synchronous closure
    // for the popup loop; no keyboard hook or foreground change is needed.
    unsafe {
        color_menu::assert_panel_routes_swatch_messages(panel, false);
        assert_eq!(
            with_style_menu(|| {
                color_menu::assert_panel_routes_swatch_messages(panel, true);
                assert_eq!(with_style_menu(|| panic!("nested menu opened")), None::<()>);
                17
            }),
            Some(17)
        );
        color_menu::assert_panel_routes_swatch_messages(panel, false);
        let before = STATE.with_borrow(|s| s.ink_selection);
        let result = with_style_menu(|| {
            SendMessageW(input, super::CLOSE, 0, 0);
            InkSelection::Amber
        });
        assert_eq!(result, None);
        STATE.with_borrow(|s| {
            assert!(!s.active && !s.style_menu_open);
            assert_eq!(s.ink_selection, before);
        });
        color_menu::assert_panel_routes_swatch_messages(panel, false);
        assert_eq!(
            with_style_menu(|| panic!("inactive menu opened")),
            None::<()>
        );
    }
}

#[cfg(test)]
pub(super) fn assert_palette_selection_preserves_history(input: HWND) {
    use crate::core::{Button, Geometry, Mark, Point};

    let initial = STATE.with_borrow(|s| (s.ink_selection, s.style));
    let record = |point| {
        STATE.with_borrow_mut(|s| {
            assert!(
                s.drawing
                    .begin(Button::Primary, Tool::Freehand, s.style, point)
            );
            s.drawing.finish();
            Mark {
                style: s.style,
                geometry: Geometry::Stroke(vec![point]),
            }
        })
    };
    let first = record(Point { x: 5, y: 7 });
    let second = record(Point { x: 19, y: 23 });
    STATE.with_borrow_mut(|s| assert!(s.drawing.undo()));

    // SAFETY: The fixture runs on the GUI thread with its live input and tooltip.
    // The callbacks replace tracking and dialog display, not choice application.
    unsafe {
        run_palette(
            |selected| {
                assert_eq!(selected, initial.0);
                Ok(None)
            },
            || panic!("cancellation opened the custom dialog"),
        );
        STATE.with_borrow(|s| {
            assert_eq!(s.ink_selection, initial.0);
            assert_eq!(s.style, initial.1);
        });
        run_palette(
            |selected| {
                assert_eq!(selected, initial.0);
                Ok(Some(color_menu::Choice::Swatch(InkSelection::Amber)))
            },
            || panic!("swatch opened the custom dialog"),
        );
        run_palette(
            |selected| {
                assert_eq!(selected, InkSelection::Amber);
                Ok(None)
            },
            || panic!("cancellation opened the custom dialog"),
        );
        let custom = [9, 21, 48];
        run_palette(
            |selected| {
                assert_eq!(selected, InkSelection::Amber);
                Ok(Some(color_menu::Choice::Custom))
            },
            || {
                STATE.with_borrow(|s| {
                    assert!(s.active && !s.style_menu_open);
                    assert_eq!(s.style.rgb, InkSelection::Amber.rgb(s.light_apps));
                });
                super::select_ink(InkSelection::Custom(custom));
            },
        );
        STATE.with_borrow_mut(|s| {
            assert_eq!(s.ink_selection, InkSelection::Custom(custom));
            assert_eq!(s.style.rgb, custom);
            assert!(s.drawing.redo_completed());
            assert!(s.drawing.marks().eq([&first, &second]));
        });
        let third = record(Point { x: 11, y: 13 });
        assert_eq!(third.style.rgb, custom);
        STATE.with_borrow_mut(|s| {
            assert!(s.drawing.marks().eq([&first, &second, &third]));
            assert!(s.drawing.undo()); // Seed redo before closing the overlay.
        });

        run_palette(
            |_| {
                SendMessageW(input, super::CLOSE, 0, 0);
                Ok(Some(color_menu::Choice::Swatch(InkSelection::Blue)))
            },
            || panic!("closing the overlay opened the custom dialog"),
        );
        STATE.with_borrow_mut(|s| {
            assert!(!s.active && !s.style_menu_open);
            assert_eq!(s.ink_selection, InkSelection::Custom(custom));
            assert_eq!(s.style.rgb, custom);
            assert_eq!(s.drawing.marks().count(), 0);
            assert!(!s.drawing.redo_completed());
            s.ink_selection = initial.0;
            s.style = initial.1;
        });
    }
}

#[cfg(test)]
pub(super) fn assert_shape_menu_preserves_figure_history(panel: HWND) {
    use crate::core::{Button, Geometry, Mark, Point, ShapeContour, ShapeFill, ShapeStyle, Style};

    let original = STATE.with_borrow(|s| s.style);
    assert_eq!(original.shape, ShapeStyle::default());
    let start = Point { x: 5, y: 7 };
    let end = Point { x: 19, y: 23 };
    let tool = Tool::Outline(Outline::Rectangle);
    let shape = |style, anchor, end| Mark {
        style,
        geometry: Geometry::Outline {
            shape: Outline::Rectangle,
            anchor,
            end,
        },
    };
    STATE.with_borrow_mut(|s| {
        assert!(!s.drawing.has_gesture() && s.drawing.marks().count() == 0);
        assert!(s.drawing.begin(Button::Primary, tool, original, start));
        assert!(s.drawing.drag(end));
    });
    let first = shape(original, start, end);
    let solid = ShapeStyle {
        contour: ShapeContour::Solid,
        ..original.shape
    };
    let next = Style {
        shape: ShapeStyle {
            fill: ShapeFill::None,
            ..solid
        },
        ..original
    };
    // SAFETY: The caller supplies the live test panel on its own thread. Only
    // the returned menu command is injected; no native menu or input is used.
    unsafe {
        run_shape_style(panel, |style| {
            assert_eq!(style, original.shape);
            Ok(shape_menu::SOLID_CONTOUR)
        });
        run_shape_style(panel, |style| {
            assert_eq!(style, solid);
            Ok(shape_menu::NO_FILL)
        });
    }
    STATE.with_borrow_mut(|s| {
        assert_eq!(s.style, next);
        assert!(s.drawing.has_gesture());
        assert!(s.drawing.marks().eq([&first]));
        assert_eq!(s.drawing.release(Button::Primary, end), Some(false));
        assert!(s.drawing.undo());
        assert_eq!(s.drawing.marks().count(), 0);
    });
    // SAFETY: Same test panel. Zero simulates dismissal without a selection.
    unsafe {
        run_shape_style(panel, |style| {
            assert_eq!(style, next.shape);
            Ok(0)
        });
    }
    STATE.with_borrow_mut(|s| {
        assert_eq!(s.style, next);
        assert!(s.drawing.redo_completed());
        assert!(s.drawing.marks().eq([&first]));
        assert!(s.drawing.begin(Button::Primary, tool, s.style, end));
        assert_eq!(s.drawing.release(Button::Primary, start), Some(true));
        assert!(s.drawing.marks().eq([&first, &shape(next, end, start)]));
        s.drawing = Default::default();
        s.style = original;
    });
}

#[cfg(test)]
pub(super) fn assert_theme_notification_invalidates_samples(panel: HWND, notify: impl FnOnce()) {
    // SAFETY: These children belong to the test's live, transparent panel on this thread.
    unsafe {
        let buttons = [COLOR, SHAPE_STYLE].map(|id| GetDlgItem(panel, id as i32));
        for button in buttons {
            assert!(!button.is_null());
            assert_ne!(ValidateRect(button, std::ptr::null()), 0);
            assert_eq!(GetUpdateRect(button, null_mut(), 0), 0);
        }
        notify();
        for button in buttons {
            assert_ne!(GetUpdateRect(button, null_mut(), 0), 0);
        }
    }
}

pub(super) unsafe fn check_document_pick(input: HWND) -> io::Result<()> {
    unsafe {
        use crate::core::{Button, Point};
        let mut origin = POINT { x: 0, y: 0 };
        assert_ne!(ClientToScreen(input, &mut origin), 0);
        let saved = STATE.with_borrow_mut(|s| {
            s.active = true;
            let prev = (s.style, s.ink_selection);
            for (x, brush) in [(1, Brush::Pen), (2, Brush::Marker)] {
                let p = Point { x, y: 0 };
                let mut style = s.style;
                style.brush = brush;
                style.rgb = [0, 64, 0];
                s.drawing.begin(Button::Primary, Tool::Freehand, style, p);
                s.drawing.release(Button::Primary, p);
            }
            prev
        });
        let (veil, marks) = STATE.with_borrow(|s| (s.veil, s.marks));
        for hwnd in [veil, marks] {
            if SetWindowPos(
                hwnd,
                null_mut(),
                -30000,
                -30000,
                3,
                1,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        super::PICK_CHECK.set(true);
        super::PICK_FAILED.set(false);
        let result = super::eyedropper::with_check_scene(origin, veil, marks, || {
            for (x, expected) in [[0x12, 0x34, 0x56], [0x78, 0x9a, 0xbc], [0xc0, 0x80, 0x40]]
                .into_iter()
                .enumerate()
            {
                let prior =
                    STATE.with_borrow(|s| format!("{:?}", s.drawing.marks().collect::<Vec<_>>()));
                // This addressed sampling probe does not acquire the foreground.
                STATE.with_borrow_mut(|s| s.picking = true);
                SendMessageW(input, WM_LBUTTONDOWN, 0, x as LPARAM);
                SendMessageW(input, WM_LBUTTONUP, 0, x as LPARAM);
                STATE.with_borrow_mut(|s| {
                    assert_eq!(s.style.rgb, expected);
                    assert_eq!(
                        format!("{:?}", s.drawing.marks().collect::<Vec<_>>()),
                        prior
                    );
                    let p = Point {
                        x: 10 + x as i32,
                        y: 5,
                    };
                    s.drawing.begin(Button::Primary, Tool::Freehand, s.style, p);
                    s.drawing.release(Button::Primary, p);
                    assert_eq!(s.drawing.marks().last().unwrap().style.rgb, expected);
                });
            }
            assert!(!super::PICK_FAILED.get());
            let before = STATE.with_borrow(|s| {
                (
                    s.ink_selection,
                    s.style,
                    format!("{:?}", s.drawing.marks().collect::<Vec<_>>()),
                )
            });
            // This addressed sampling probe does not acquire the foreground.
            STATE.with_borrow_mut(|s| s.picking = true);
            SendMessageW(input, WM_LBUTTONDOWN, 0, 3);
            assert!(super::PICK_FAILED.replace(false));
            assert_eq!(
                before,
                STATE.with_borrow(|s| (
                    s.ink_selection,
                    s.style,
                    format!("{:?}", s.drawing.marks().collect::<Vec<_>>())
                ))
            );
            Ok(())
        });
        super::PICK_CHECK.set(false);
        for hwnd in [marks, veil] {
            ShowWindow(hwnd, SW_HIDE);
        }
        STATE.with_borrow_mut(|s| {
            s.active = false;
            s.drawing = Default::default();
            (s.style, s.ink_selection) = saved;
        });
        result
    }
}
#[cfg(test)]
pub(super) fn assert_style_commands_preserve_marks(panel: HWND) {
    use crate::core::{Button, Geometry, Point};

    let select = |id| {
        // SAFETY: These are live child buttons of the test panel on this thread.
        unsafe {
            let button = GetDlgItem(panel, id as i32);
            assert!(!button.is_null());
            SendMessageW(panel, WM_COMMAND, id, button as LPARAM);
        }
    };
    let check_selection = |group: &[usize], selected| {
        for &id in group {
            assert!(!unsafe { GetDlgItem(panel, id as i32) }.is_null());
            assert_eq!(
                selected_button(id),
                id == selected,
                "owner-drawn selection {id}"
            );
        }
    };
    let tools = [PEN, MARKER, RECT, OVAL];
    let widths = [SIZE_3, SIZE_5, SIZE_8];
    let start = Point { x: 2, y: 3 };
    let middle = Point { x: 5, y: 4 };
    let end = Point { x: 8, y: 9 };

    select(PEN);
    select(SIZE_5);
    let pen = STATE.with_borrow_mut(|s| {
        assert!(s.active);
        assert_eq!(s.drawing.marks().count(), 0);
        assert!(matches!(s.tool, Tool::Freehand));
        assert_eq!((s.style.brush, s.style.width.get()), (Brush::Pen, 5));
        // Start directly: a hidden window cannot acquire desktop mouse capture.
        assert!(s.drawing.begin(Button::Primary, s.tool, s.style, start));
        s.style
    });
    select(MARKER);
    select(SIZE_8);
    check_selection(&tools, MARKER);
    check_selection(&widths, SIZE_8);
    let marker = STATE.with_borrow_mut(|s| {
        assert!(matches!(s.tool, Tool::Freehand));
        assert_eq!((s.style.brush, s.style.width.get()), (Brush::Marker, 8));
        assert_eq!(s.drawing.release(Button::Primary, middle), Some(true));
        assert_eq!(s.drawing.marks().next().unwrap().style, pen);
        assert!(s.drawing.begin(Button::Primary, s.tool, s.style, middle));
        assert_eq!(s.drawing.release(Button::Primary, end), Some(true));
        assert!(s.drawing.undo());
        s.style
    });
    select(OVAL);
    select(SIZE_3);
    check_selection(&tools, OVAL);
    check_selection(&widths, SIZE_3);
    STATE.with_borrow_mut(|s| {
        assert!(matches!(s.tool, Tool::Outline(Outline::Ellipse)));
        assert_eq!((s.style.brush, s.style.width.get()), (Brush::Pen, 3));
        assert!(
            s.drawing.redo_completed(),
            "selecting a style must not discard redo"
        );
        let marks: Vec<_> = s.drawing.marks().collect();
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].style, pen);
        assert_eq!(marks[0].geometry, Geometry::Stroke(vec![start, middle]));
        assert_eq!(marks[1].style, marker);
        assert_eq!(marks[1].geometry, Geometry::Stroke(vec![middle, end]));
        s.drawing = Default::default();
    });
    select(RECT);
    check_selection(&tools, RECT);
    STATE.with_borrow(|s| assert!(matches!(s.tool, Tool::Outline(Outline::Rectangle))));
    select(PEN);
    select(SIZE_5);
    check_selection(&tools, PEN);
    check_selection(&widths, SIZE_5);
    STATE.with_borrow(|s| {
        assert!(matches!(s.tool, Tool::Freehand));
        assert_eq!((s.style.brush, s.style.width.get()), (Brush::Pen, 5));
    });
}

#[cfg(test)]
pub(super) unsafe fn test_dim_result(panel: HWND, dim: u8, result: io::Result<()>) -> (bool, u8) {
    // SAFETY: The test passes the live panel with its native trackbar.
    unsafe {
        let slider = GetDlgItem(panel, DIM as i32);
        SendMessageW(slider, TBM_SETPOS, 1, dim.into());
        let accepted = complete_dim_change(slider, dim, result);
        (accepted, SendMessageW(slider, TBM_GETPOS, 0, 0) as u8)
    }
}

fn tooltip_text(id: usize) -> *const u16 {
    match id {
        SETTINGS => w!("Настройки затемнения"),
        DIM => w!("Затемнение экрана"),
        PEN => w!("Перо"),
        MARKER => w!("Полупрозрачный маркер"),
        RECT => w!("Контурный прямоугольник"),
        OVAL => w!("Контурный эллипс"),
        SHAPE_STYLE => w!("Контур и заливка фигуры"),
        COLOR => w!("Выбрать цвет"),
        SIZE_3 => w!("Толщина 3 пикселя"),
        SIZE_5 => w!("Толщина 5 пикселей"),
        SIZE_8 => w!("Толщина 8 пикселей"),
        CAMERA => w!("Сделать снимок экрана (Win+Shift+S)"),
        _ => std::ptr::null(),
    }
}

pub(super) unsafe fn tooltip(panel: HWND, tip: HWND) {
    // SAFETY: Both top-level windows are owned by this thread; cursor and rect are stack values.
    unsafe {
        let mut cursor: POINT = std::mem::zeroed();
        let mut rect: RECT = std::mem::zeroed();
        if GetCursorPos(&mut cursor) == 0
            || GetWindowRect(panel, &mut rect) == 0
            || PtInRect(&rect, cursor) == 0
        {
            ShowWindow(tip, SW_HIDE);
            let previous = STATE.with_borrow_mut(|s| std::mem::take(&mut s.hover).0);
            if previous != 0 {
                InvalidateRect(GetDlgItem(panel, previous as i32), std::ptr::null(), 1);
            }
            return;
        }
        let child = WindowFromPoint(cursor);
        let id = if GetParent(child) == panel {
            GetDlgCtrlID(child) as usize
        } else {
            0
        };
        let text = tooltip_text(id);
        let (changed, ready) = STATE.with_borrow_mut(|s| {
            let now = std::time::Instant::now();
            if s.hover.0 != id {
                s.hover = (id, Some(now));
                return (true, false);
            }
            (
                false,
                s.hover
                    .1
                    .is_some_and(|start| now.duration_since(start).as_millis() >= 400),
            )
        });
        if changed {
            RedrawWindow(
                panel,
                std::ptr::null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
            ShowWindow(tip, SW_HIDE);
        }
        if ready && !text.is_null() && IsWindowVisible(tip) == 0 {
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut box_ = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) == 0
                || GetWindowRect(tip, &mut box_) == 0
            {
                return;
            }
            let y = layout::tip_y(
                rect.bottom,
                rect.top,
                monitor.rcMonitor.top,
                monitor.rcMonitor.bottom,
                box_.bottom - box_.top,
            );
            SetWindowPos(
                tip,
                null_mut(),
                box_.left,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            SetWindowTextW(tip, text);
            InvalidateRect(tip, std::ptr::null(), 1);
            ShowWindow(tip, SW_SHOWNOACTIVATE);
        }
    }
}

fn selected_button(id: usize) -> bool {
    STATE.with_borrow(|s| match id {
        PEN => matches!(s.tool, Tool::Freehand) && s.style.brush == Brush::Pen,
        MARKER => matches!(s.tool, Tool::Freehand) && s.style.brush == Brush::Marker,
        RECT => matches!(s.tool, Tool::Outline(Outline::Rectangle)),
        OVAL => matches!(s.tool, Tool::Outline(Outline::Ellipse)),
        _ => WIDTHS
            .iter()
            .any(|&(button, w)| button == id && s.style.width.get() == w),
    })
}

pub(super) unsafe fn draw_button(data: LPARAM) -> bool {
    // SAFETY: WM_DRAWITEM supplies a synchronous DRAWITEMSTRUCT for an owner-drawn control.
    unsafe {
        let Some(item) = (data as *const DRAWITEMSTRUCT).as_ref() else {
            return false;
        };
        #[cfg(test)]
        if item.CtlType == ODT_MENU {
            let (open, light, panel) =
                STATE.with_borrow(|s| (s.style_menu_open, s.light_apps, s.panel));
            return open && color_menu::draw(data, light, GetDpiForWindow(panel));
        }
        let id = item.CtlID as usize;
        if !ROW.contains(&id) || (!cfg!(test) && matches!(id, COLOR | SHAPE_STYLE)) {
            return false;
        }
        let dc = item.hDC;
        let area = item.rcItem;
        let selected = selected_button(id);
        let pressed = item.itemState & ODS_SELECTED != 0;
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        let theme = super::panel_theme::current();
        let hovered = STATE.with_borrow(|s| s.hover.0 == id);
        SetDCBrushColor(
            dc,
            if pressed {
                theme.text
            } else if hovered {
                theme.hover
            } else {
                theme.surface
            },
        );
        FillRect(dc, &area, GetStockObject(DC_BRUSH));
        let fg = if pressed {
            theme.surface
        } else if selected {
            theme.accent
        } else {
            theme.text
        };
        let x = (area.right + area.left) / 2;
        let y = (area.bottom + area.top) / 2;
        let u = ((area.right - area.left) / 8).max(1);
        let stroke = if let Some((_, w)) = WIDTHS.iter().find(|(n, _)| *n == id) {
            (i32::from(*w) * u / 5).max(1)
        } else {
            (u / 2).max(1)
        };
        let pen = CreatePen(PS_SOLID, stroke, fg);
        if !pen.is_null() {
            SelectObject(dc, pen);
        }
        SelectObject(dc, GetStockObject(NULL_BRUSH));
        let line = |ax, ay, bx, by| {
            MoveToEx(dc, ax, ay, null_mut());
            LineTo(dc, bx, by);
        };
        match id {
            PEN | MARKER => {
                let d = if id == MARKER { u } else { u / 2 };
                let pts = [
                    POINT {
                        x: x - 2 * u,
                        y: y + 2 * u,
                    },
                    POINT { x: x - u, y },
                    POINT {
                        x: x + u,
                        y: y - 2 * u,
                    },
                    POINT {
                        x: x + u + d,
                        y: y - 2 * u + d,
                    },
                    POINT {
                        x: x - u + d,
                        y: y + d,
                    },
                ];
                Polygon(dc, pts.as_ptr(), pts.len() as i32);
            }
            RECT => {
                Rectangle(dc, x - 2 * u, y - u, x + 2 * u, y + u);
            }
            OVAL => {
                Ellipse(dc, x - 2 * u, y - u, x + 2 * u, y + u);
            }
            SHAPE_STYLE => {
                let (style, light) = STATE.with_borrow(|s| (s.style, s.light_apps));
                let (style, bg) = if super::ink_color::high_contrast_enabled() {
                    super::paint::contrast_sample(
                        style,
                        GetSysColor(COLOR_WINDOWTEXT),
                        GetSysColor(COLOR_WINDOW),
                    )
                } else {
                    (style, super::paint::sample_background(light))
                };
                let sample = RECT {
                    left: x - 2 * u,
                    top: y - 2 * u,
                    right: x + 2 * u,
                    bottom: y + 2 * u,
                };
                let _ = super::paint::shape_sample(dc, sample, style, bg);
            }
            CAMERA => {
                Rectangle(dc, x - 2 * u, y - u, x + 2 * u, y + 2 * u);
                Ellipse(dc, x - u, y - u, x + u, y + u);
                line(x - u, y - u - 2, x + u, y - u - 2);
            }
            COLOR => {
                let [r, g, b] = STATE.with_borrow(|s| s.style.rgb);
                SetDCBrushColor(dc, u32::from_le_bytes([r, g, b, 0]));
                SelectObject(dc, GetStockObject(DC_BRUSH));
                Ellipse(dc, x - 2 * u, y - 2 * u, x + 2 * u, y + 2 * u);
            }
            SETTINGS => {
                Ellipse(dc, x - u, y - u, x + u, y + u);
                if STATE.with_borrow(|s| s.veil_muted) {
                    line(x - 2 * u, y + 2 * u, x + 2 * u, y - 2 * u);
                }
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    line(
                        x + dx * (u + 2),
                        y + dy * (u + 2),
                        x + dx * 2 * u,
                        y + dy * 2 * u,
                    );
                }
            }
            _ => line(x - 2 * u, y, x + 2 * u, y),
        }
        if hovered && !pressed {
            SetDCBrushColor(dc, theme.text);
            let edge = RECT {
                left: area.left + 2,
                top: area.top + 2,
                right: area.right - 2,
                bottom: area.bottom - 2,
            };
            FrameRect(dc, &edge, GetStockObject(DC_BRUSH));
        }
        if selected {
            line(x - u, area.bottom - 3, x + u, area.bottom - 3);
        }
        if item.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(dc, &area);
        }
        RestoreDC(dc, saved);
        if !pen.is_null() {
            DeleteObject(pen);
        }
        true
    }
}
