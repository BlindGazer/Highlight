mod drafts;
mod eyedropper;
mod folder_picker;
mod gallery;
mod ink_color;
mod menu_theme;
mod paint;
mod panel;
mod panel_theme;
mod preferences;
mod settings;
mod tray;

use crate::core::{Button, Drawing, InkSelection, Outline, Point, Style, Tool};
use std::{cell::RefCell, io, mem::zeroed, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{TB_THUMBPOSITION, TB_THUMBTRACK},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const OPEN: i32 = 1;
const OPEN_MODIFIERS: u32 = MOD_CONTROL | MOD_WIN;
const OPEN_KEY: u32 = b'Z' as u32;
// MK_SHIFT in the wParam of WM_MOUSEMOVE and button messages (winuser.h).
const MOUSE_SHIFT: WPARAM = 0x0004;
const OPEN_LABEL: &str = "Ctrl+Win+Z";
const CLOSE: u32 = WM_APP + 1;
const SETTINGS_DIM: u32 = WM_APP + 3;
const RESTORE_TRAY: u32 = WM_APP + 4;
const TIP_WIDTH: i32 = 300;
const TIP_HEIGHT: i32 = 32;
const FIRST_MARKS_RETRY_TIMER: usize = 2;
const CLASS: *const u16 = w!("HighlightExperiment");

struct State {
    drawing: Drawing,
    picking: bool,
    draft_folder: Option<std::path::PathBuf>,
    pending_frame: Option<paint::Frame>,
    style: Style,
    ink_selection: InkSelection,
    light_apps: bool,
    tool: Tool,
    applied_dim: u8,
    saved_dim: u8,
    veil_muted: bool,
    hover: (usize, Option<std::time::Instant>),
    active: bool,
    focus_hint: bool,
    camera_notice: bool,
    close_after_camera_notice: bool,
    retry_timer: Option<usize>,
    next_retry_timer: usize,
    style_menu_open: bool,
    color_dialog: HWND,
    close_after_color_dialog: bool,
    modal_escape: bool,
    host: HWND,
    preferences: HWND,
    taskbar_created: u32,
    // Native windows are owned by the GUI thread and live through its message loop.
    input: HWND,
    veil: HWND,
    marks: HWND,
    panel: HWND,
    tip: HWND,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        drawing: Drawing::default(),picking:false, draft_folder:None,pending_frame:None,style: Style::default(), tool: Tool::Freehand,
        ink_selection: InkSelection::Automatic, light_apps: true,
        applied_dim: settings::DEFAULT, saved_dim: settings::DEFAULT, veil_muted:false, hover: (0, None), active: false,
        focus_hint: false, camera_notice: false, close_after_camera_notice: false,
        retry_timer: None, next_retry_timer: FIRST_MARKS_RETRY_TIMER,
        style_menu_open: false, color_dialog: null_mut(), close_after_color_dialog: false,modal_escape:false,
        host: null_mut(), preferences: null_mut(), taskbar_created: 0,
        input: null_mut(), veil:null_mut(), marks: null_mut(), panel: null_mut(), tip: null_mut(),
    });
}

thread_local! {static PICK_CHECK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};static PICK_FAILED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
pub fn check_document_pick() -> io::Result<()> {
    unsafe {
        let instance = GetModuleHandleW(null_mut());
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(window_proc),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let windows = Windows::create(instance, settings::DEFAULT)?;
        panel::check_document_pick(windows.input.0)
    }
}
pub fn run() -> io::Result<()> {
    // SAFETY: All HWNDs and callbacks belong to this thread. Strings passed to Win32
    // are static nul-terminated UTF-16 pointers; stack structs live through each call.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            ..zeroed()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }

        let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
        let dim = settings::load().unwrap_or_else(|error| {
            show_error(
                host.0,
                "Не удалось прочитать настройки. Использовано значение по умолчанию.",
                &error,
            );
            settings::DEFAULT
        });
        update_ink_theme(ink_color::apps_use_light_theme());
        let windows = Windows::create(instance, dim)?;
        STATE.with_borrow_mut(|s| {
            s.draft_folder = settings::load_folder().unwrap_or_else(|e| {
                eprintln!("Не удалось прочитать папку черновиков: {e}");
                None
            })
        });
        let preferences = preferences::Preferences::create(instance, host.0, dim)?;
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar_created == 0 {
            return Err(io::Error::last_os_error());
        }
        STATE.with_borrow_mut(|state| {
            state.host = host.0;
            state.preferences = preferences.hwnd();
            state.taskbar_created = taskbar_created;
        });
        let _tray = tray::add(host.0)?;
        let _open = match Hotkey::register(host.0, OPEN, OPEN_MODIFIERS | MOD_NOREPEAT, OPEN_KEY) {
            Ok(hotkey) => Some(hotkey),
            Err(error) => {
                show_error(
                    host.0,
                    &format!(
                        "Не удалось зарегистрировать {OPEN_LABEL}. Если сочетание занято Windows или другой программой, Highlight не перехватывает его. Приложение остаётся в трее; перезапустите его, когда сочетание освободится."
                    ),
                    &error,
                );
                None
            }
        };
        let mut msg: MSG = zeroed();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 => return Ok(()),
                _ if msg.hwnd == host.0
                    && msg.message == WM_HOTKEY
                    && is_open_shortcut(msg.wParam, msg.lParam) =>
                {
                    windows.toggle()
                }
                _ if canvas_history_key(&msg, windows.input.0, windows.marks.0) => {}
                _ if gallery::key(&msg) => {}
                _ if panel::keyboard(&msg, windows.input.0, windows.panel.0) => {}
                _ if IsWindowVisible(preferences.hwnd()) != 0
                    && (msg.hwnd == preferences.hwnd()
                        || IsChild(preferences.hwnd(), msg.hwnd) != 0)
                    && IsDialogMessageW(preferences.hwnd(), &msg) != 0 =>
                {
                    preferences::reveal_focus(preferences.hwnd());
                }
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

pub fn report_startup_error(error: &io::Error) {
    show_error(null_mut(), "Не удалось запустить Highlight.", error);
}

#[cfg(test)]
thread_local! {static TEST_ERRORS:std::cell::RefCell<Option<Vec<String>>>=const{std::cell::RefCell::new(None)};}
fn show_error(owner: HWND, context: &str, error: &io::Error) {
    #[cfg(test)]
    if TEST_ERRORS.with_borrow_mut(|slot| {
        if let Some(events) = slot {
            events.push(format!("{context}\n{error}"));
            true
        } else {
            false
        }
    }) {
        return;
    }
    error_message(owner, context, error, MB_OK);
}

fn error_message(owner: HWND, context: &str, error: &io::Error, buttons: u32) -> i32 {
    let text: Vec<_> = format!("{context}\n\n{error}")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: The message buffer and optional owner are valid for the modal call.
    unsafe {
        MessageBoxW(
            owner,
            text.as_ptr(),
            w!("Highlight"),
            buttons | MB_ICONERROR,
        )
    }
}

fn active_opacity(dim: u8) -> u8 {
    STATE.with_borrow(|s| {
        if s.veil_muted {
            0
        } else {
            settings::opacity(dim)
        }
    })
}
fn attempt_draft(
    capture: impl FnOnce() -> io::Result<paint::Frame>,
    save: impl FnOnce(&std::path::Path, &paint::Frame) -> io::Result<()>,
) -> io::Result<()> {
    let Some(folder) = STATE.with_borrow(|s| {
        if s.drawing.marks().next().is_some() {
            s.draft_folder.clone()
        } else {
            None
        }
    }) else {
        return Ok(());
    };
    let frame = match STATE.with_borrow_mut(|s| s.pending_frame.take()) {
        Some(frame) => frame,
        None => capture()?,
    };
    if let Err(e) = save(&folder, &frame) {
        STATE.with_borrow_mut(|s| s.pending_frame = Some(frame));
        return Err(e);
    }
    Ok(())
}
fn save_before_escape(input: HWND) -> bool {
    match attempt_draft(
        || paint::capture_frame(input),
        |folder, frame| {
            drafts::save(
                &settings::settings_dir()?,
                folder,
                frame.width,
                frame.height,
                &frame.pixels,
            )
            .map(|_| {
                let hwnd = STATE.with_borrow(|s| s.preferences);
                if !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } != 0 {
                    let _ = preferences::refresh(hwnd);
                }
            })
        },
    ) {
        Ok(()) => true,
        Err(e) => {
            show_error(
                input,
                "Не удалось сохранить черновик. Рисунок остался в памяти. Проверьте доступ к папке или выберите другую локальную папку на NTFS в настройках и повторите Esc.",
                &e,
            );
            false
        }
    }
}
fn restore_saved_veil(veil: HWND) -> io::Result<()> {
    let (applied, saved, muted) = STATE.with_borrow(|s| (s.applied_dim, s.saved_dim, s.veil_muted));
    if applied == saved && !muted {
        return Ok(());
    }
    if unsafe { SetLayeredWindowAttributes(veil, 0, settings::opacity(saved), LWA_ALPHA) } == 0 {
        return Err(io::Error::last_os_error());
    }
    STATE.with_borrow_mut(|s| s.veil_muted = false);
    update_dim_controls(saved);
    Ok(())
}
fn change_preferred_dim(hwnd: HWND, dim: u8) {
    let (input, applied, saved) =
        STATE.with_borrow(|state| (state.veil, state.applied_dim, state.saved_dim));
    if saved == dim && applied == dim {
        return;
    }
    // SAFETY: The overlay HWND is live and belongs to the current GUI thread.
    if unsafe { SetLayeredWindowAttributes(input, 0, active_opacity(dim), LWA_ALPHA) } == 0 {
        let error = io::Error::last_os_error();
        update_dim_controls(applied);
        show_error(hwnd, "Не удалось изменить затемнение.", &error);
        return;
    }
    if let Err(error) = settings::save(dim) {
        // SAFETY: The overlay HWND is still live; restore what was last applied.
        if unsafe { SetLayeredWindowAttributes(input, 0, active_opacity(saved), LWA_ALPHA) } == 0 {
            // Keep the controls consistent with the last known applied level.
            update_dim_controls(dim);
        } else {
            update_dim_controls(saved);
        }
        show_error(
            hwnd,
            "Не удалось сохранить настройку. Проверьте доступ к папке настроек.",
            &error,
        );
        return;
    }
    STATE.with_borrow_mut(|state| state.saved_dim = dim);
    update_dim_controls(dim);
}

fn show_preferences(host: HWND, prefs: HWND) {
    if let Err(error) = preferences::show(prefs) {
        show_error(host, "Не удалось открыть настройки.", &error);
    }
}

fn update_ink_theme(light: Option<bool>) {
    STATE.with_borrow_mut(|state| {
        if let Some(light) = light {
            state.light_apps = light;
        }
    });
    // Theme and system colors affect the shape sample even for fixed RGB ink.
    refresh_ink_color(true);
}

fn select_ink(selection: InkSelection) {
    STATE.with_borrow_mut(|state| state.ink_selection = selection);
    refresh_ink_color(false);
}

fn refresh_ink_color(theme_changed: bool) {
    let (panel, changed) = STATE.with_borrow_mut(|state| {
        let rgb = state.ink_selection.rgb(state.light_apps);
        let changed = state.style.rgb != rgb;
        state.style.rgb = rgb;
        (state.panel, changed)
    });
    if changed || theme_changed {
        panel::invalidate_color_samples(panel);
    }
}

fn update_dim_controls(dim: u8) {
    let (panel, preferences) = STATE.with_borrow_mut(|state| {
        state.applied_dim = dim;
        (state.panel, state.preferences)
    });
    panel::set_dim(panel, dim);
    preferences::set_dim(preferences, dim);
}

struct Hotkey(HWND, i32);

impl Hotkey {
    fn register(hwnd: HWND, id: i32, modifiers: u32, key: u32) -> io::Result<Self> {
        // SAFETY: The caller owns this live window on the current GUI thread.
        (unsafe { RegisterHotKey(hwnd, id, modifiers, key) } != 0)
            .then(|| Self(hwnd, id))
            .ok_or_else(io::Error::last_os_error)
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        // SAFETY: Drop runs on the thread that registered this identifier.
        unsafe { UnregisterHotKey(self.0, self.1) };
    }
}

struct OwnedWindow(HWND);

impl OwnedWindow {
    fn new(
        instance: HINSTANCE,
        style: u32,
        owner: HWND,
        clip_children: bool,
        (x, y, width, height): (i32, i32, i32, i32),
    ) -> io::Result<Self> {
        // SAFETY: The class was registered on this thread; no borrowed creation data is passed.
        let hwnd = unsafe {
            CreateWindowExW(
                style,
                CLASS,
                w!("Highlight"),
                WS_POPUP | if clip_children { WS_CLIPCHILDREN } else { 0 },
                x,
                y,
                width,
                height,
                owner,
                null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(hwnd))
        }
    }
}

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        // SAFETY: This window is still owned by the calling thread.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Windows {
    // Drop owned popups before their owner, which would otherwise destroy them.
    tip: OwnedWindow,
    panel: OwnedWindow,
    marks: OwnedWindow,
    veil: OwnedWindow,
    input: OwnedWindow,
}

impl Windows {
    fn create(instance: HINSTANCE, dim: u8) -> io::Result<Self> {
        // SAFETY: Calls use live HWNDs, and both protected windows are still hidden.
        unsafe {
            // Fullscreen geometry is selected immediately before each entry.
            let common = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
            let passive = common | WS_EX_NOACTIVATE;
            let input = OwnedWindow::new(instance, common, null_mut(), false, (0, 0, 1, 1))?;
            let veil = OwnedWindow::new(
                instance,
                passive | WS_EX_TRANSPARENT,
                input.0,
                false,
                (0, 0, 1, 1),
            )?;
            let marks = OwnedWindow::new(
                instance,
                passive | WS_EX_TRANSPARENT,
                input.0,
                false,
                (0, 0, 1, 1),
            )?;
            let panel = OwnedWindow::new(
                instance,
                common | WS_EX_CONTROLPARENT,
                input.0,
                true,
                (0, 0, panel::WIDTH, panel::HEIGHT),
            )?;
            let tip = OwnedWindow::new(
                instance,
                passive | WS_EX_TRANSPARENT,
                panel.0,
                false,
                (0, 0, TIP_WIDTH, TIP_HEIGHT),
            )?;
            panel::create(panel.0, instance, dim)?;
            for (hwnd, alpha) in [
                (input.0, 1),
                (veil.0, settings::opacity(dim)),
                (panel.0, 255),
                (tip.0, 255),
            ] {
                if SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            // The dimming veil and marks belong in the snip. Only UI is private.
            for hwnd in [input.0, panel.0, tip.0] {
                let mut affinity = 0;
                if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0
                    || GetWindowDisplayAffinity(hwnd, &mut affinity) == 0
                    || affinity != WDA_EXCLUDEFROMCAPTURE
                {
                    return Err(io::Error::other(
                        "Не удалось исключить слой Highlight из захвата",
                    ));
                }
            }
            STATE.with_borrow_mut(|state| {
                state.applied_dim = dim;
                state.saved_dim = dim;
                state.input = input.0;
                state.veil = veil.0;
                state.marks = marks.0;
                state.panel = panel.0;
                state.tip = tip.0;
            });
            Ok(Self {
                input,
                veil,
                marks,
                panel,
                tip,
            })
        }
    }

    fn layout_current_screen(&self) -> io::Result<()> {
        // SAFETY: Origin lies on the primary monitor. All windows are live and hidden.
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(io::Error::last_os_error());
            }
            let RECT {
                left,
                top,
                right,
                bottom,
            } = info.rcMonitor;
            let (width, height) = (right - left, bottom - top);
            if width <= 0 || height <= 0 {
                return Err(io::Error::other("Недопустимый размер экрана"));
            }
            // The system tooltip font grows with DPI; keep the shortcut legible too.
            let (mut dx, mut dy) = (96, 96);
            let tip_dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 {
                dx as i32
            } else {
                GetDpiForWindow(self.tip.0).max(96) as i32
            };
            let tip_width = (TIP_WIDTH * tip_dpi / 96).min(width);
            let tip_height = (TIP_HEIGHT * tip_dpi / 96).min(height);
            let dpi = panel::fit(tip_dpi as u32, width);
            let panel_width = panel::scale(panel::WIDTH, dpi);
            let panel_height = panel::scale(panel::HEIGHT, dpi);
            panel::arrange(self.panel.0, dpi);
            let tip_top = (24 + panel_height).min(height - tip_height);
            for (hwnd, x, y, w, h) in [
                (self.input.0, left, top, width, height),
                (self.veil.0, left, top, width, height),
                (self.marks.0, left, top, width, height),
                (
                    self.panel.0,
                    left + ((width - panel_width) / 2).max(0),
                    top + 20,
                    panel_width,
                    panel_height,
                ),
                (
                    self.tip.0,
                    left + (width - tip_width) / 2,
                    top + tip_top,
                    tip_width,
                    tip_height,
                ),
            ] {
                if SetWindowPos(
                    hwnd,
                    null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }

    fn toggle(&self) {
        if STATE.with_borrow(|state| state.active) {
            self.hide();
            return;
        }
        let host = STATE.with_borrow(|state| state.host);
        if let Err(error) = restore_saved_veil(self.veil.0) {
            show_error(
                host,
                "Не удалось восстановить сохранённое затемнение перед открытием.",
                &error,
            );
            return;
        }
        if let Err(error) = self.layout_current_screen() {
            show_error(host, "Не удалось разместить окна разметки.", &error);
            return;
        }
        // SAFETY: The marks window is live, and no state borrow crosses the upload.
        if let Err(error) = unsafe { paint::refresh_marks(self.marks.0) } {
            show_error(host, "Не удалось подготовить слой разметки.", &error);
            return;
        }
        STATE.with_borrow_mut(|state| state.active = true);
        for (hwnd, layer) in [
            (self.input.0, "ввод"),
            (self.veil.0, "вуаль"),
            (self.marks.0, "разметка"),
            (self.panel.0, "кнопка"),
        ] {
            // SAFETY: All HWNDs are live; their callbacks may run, with no State borrow held.
            let shown = unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            if shown == 0 {
                let error = io::Error::last_os_error();
                self.hide();
                show_error(
                    host,
                    &format!("Не удалось показать слой «{layer}»."),
                    &error,
                );
                return;
            }
        }
        let prefs = STATE.with_borrow(|state| state.preferences);
        // SAFETY: The overlay and preferences HWNDs belong to the main GUI thread.
        unsafe {
            // Preferences may have been opened from the tray before entering annotation.
            if !prefs.is_null() && IsWindowVisible(prefs) != 0 {
                if let Err(error) = preferences::set_above_overlay(prefs, true) {
                    self.hide();
                    show_error(
                        host,
                        "Не удалось разместить настройки поверх разметки.",
                        &error,
                    );
                    return;
                }
            } else if SetForegroundWindow(self.input.0) == 0 {
                show_focus_hint(self.tip.0);
            }
        }
        // SAFETY: The panel is live and owns this timer.
        unsafe { SetTimer(self.panel.0, panel::HOVER_TIMER, 100, None) };
    }

    fn hide(&self) {
        // SAFETY: All HWNDs are live and on this GUI thread.
        unsafe { hide_overlay(self.input.0, self.marks.0, self.panel.0, self.tip.0) };
    }
}

unsafe fn show_focus_hint(tip: HWND) {
    let text: Vec<_> = format!("Нет фокуса. Выход: {OPEN_LABEL}")
        .encode_utf16()
        .chain([0])
        .collect();
    STATE.with_borrow_mut(|state| state.focus_hint = true);
    // SAFETY: tip is the existing live transparent, no-activate tooltip window.
    unsafe {
        SetWindowTextW(tip, text.as_ptr());
        InvalidateRect(tip, std::ptr::null(), 1);
        ShowWindow(tip, SW_SHOWNOACTIVATE);
    }
}

unsafe fn update_tip(input: HWND, panel: HWND, tip: HWND) {
    // SAFETY: These are the live windows of the annotation overlay.
    unsafe {
        let (focus_hint, camera_notice) =
            STATE.with_borrow(|state| (state.focus_hint, state.camera_notice));
        if camera_notice {
            return;
        }
        if focus_hint {
            let foreground = GetForegroundWindow();
            if foreground != input && foreground != panel {
                return;
            }
            STATE.with_borrow_mut(|state| state.focus_hint = false);
            ShowWindow(tip, SW_HIDE);
        }
        panel::tooltip(panel, tip);
    }
}

unsafe fn hide_overlay(input: HWND, marks: HWND, panel: HWND, tip: HWND) {
    let retry = STATE.with_borrow_mut(|state| {
        state.active = false;
        state.focus_hint = false;
        state.hover = (0, None);
        state.picking = false;
        state.modal_escape = false;
        state.drawing = Drawing::default();
        state.pending_frame = None;
        state.retry_timer.take()
    });
    // SAFETY: All HWNDs are live; no State borrow crosses Win32 calls.
    unsafe {
        if STATE.with_borrow(|state| state.style_menu_open) {
            EndMenu();
        }
        let capture = GetCapture();
        if capture == input || IsChild(panel, capture) != 0 {
            ReleaseCapture();
        }
        KillTimer(panel, panel::HOVER_TIMER);
        if let Some(id) = retry {
            KillTimer(marks, id);
        }
        let veil = STATE.with_borrow(|s| s.veil);
        for hwnd in [tip, panel, marks, veil, input] {
            ShowWindow(hwnd, SW_HIDE);
        }
        let prefs = STATE.with_borrow(|state| state.preferences);
        if !prefs.is_null() {
            let _ = preferences::set_above_overlay(prefs, false);
        }
        if let Err(error) = restore_saved_veil(veil) {
            let host = STATE.with_borrow(|s| s.host);
            show_error(
                host,
                "Не удалось восстановить сохранённое затемнение.",
                &error,
            );
        }
    }
}

// Close after the camera warning is acknowledged; dismiss the picker before hiding its owner.
unsafe fn request_overlay_close(input: HWND) -> bool {
    let dialog = STATE.with_borrow_mut(|state| {
        if state.camera_notice {
            state.close_after_camera_notice = true;
            None
        } else {
            Some(state.color_dialog)
        }
    });
    let Some(dialog) = dialog else { return true };
    // SAFETY: Both HWNDs, when set, belong to this thread and the current overlay.
    if dialog.is_null() {
        unsafe { SendMessageW(input, CLOSE, 0, 0) };
        return true;
    }
    // Cancel normally: IDABORT can make ChooseColorW report CDERR_DIALOGFAILURE.
    let posted = unsafe { PostMessageW(dialog, WM_COMMAND, IDCANCEL as usize, 0) };
    if posted == 0 {
        eprintln!(
            "Не удалось закрыть разметку: {}",
            io::Error::last_os_error()
        );
        return false;
    }
    STATE.with_borrow_mut(|s| s.close_after_color_dialog = true);
    true
}

unsafe fn upload_marks(marks: HWND, is_retry: bool) {
    // SAFETY: Called for the live marks HWND on the GUI thread with no model borrow.
    unsafe {
        handle_upload_result(marks, is_retry, paint::refresh_marks(marks));
    }
}

unsafe fn handle_upload_result(marks: HWND, is_retry: bool, result: io::Result<()>) {
    let Err(error) = result else { return };
    eprintln!("Не удалось обновить слой разметки: {error}");
    // SAFETY: The timer and visibility change apply only to our live marks window.
    unsafe {
        if !is_retry {
            let id = STATE.with_borrow_mut(|s| {
                let id = s.next_retry_timer;
                // Never reuse an ID while a queued WM_TIMER could still refer to it.
                s.next_retry_timer = id.checked_add(1).unwrap_or(FIRST_MARKS_RETRY_TIMER);
                id
            });
            if SetTimer(marks, id, 30, None) != 0 {
                STATE.with_borrow_mut(|s| s.retry_timer = Some(id));
                return;
            }
        }
        let input = STATE.with_borrow(|s| s.input);
        // Do not leave a visibly stale drawing on screen after repeated failure.
        ShowWindow(marks, SW_HIDE);
        if !request_overlay_close(input) {
            let (panel, tip) = STATE.with_borrow(|s| (s.panel, s.tip));
            hide_overlay(input, marks, panel, tip);
        }
    }
}

fn slider_notification(slider: HWND, sender: HWND, code: u32) -> bool {
    // The Win32 UI Automation trackbar proxy sends TB_THUMBPOSITION without a sender.
    sender == slider || (sender.is_null() && code == TB_THUMBPOSITION)
}

fn is_open_shortcut(id: WPARAM, chord: LPARAM) -> bool {
    id == OPEN as usize && (chord as u32 & !MOD_NOREPEAT) == (OPEN_KEY << 16 | OPEN_MODIFIERS)
}

#[derive(Clone, Copy)]
enum HistoryKey {
    Undo,
    Redo,
}

fn canvas_history_command(
    msg: &MSG,
    input: HWND,
    focus: HWND,
    ctrl_only: bool,
    active: bool,
    gesture: bool,
) -> Option<HistoryKey> {
    if !active
        || !ctrl_only
        || input.is_null()
        || msg.hwnd != input
        || focus != input
        || msg.message != WM_KEYDOWN
    {
        return None;
    }
    match msg.wParam {
        key if key == usize::from(b'Z') => Some(HistoryKey::Undo),
        key if key == usize::from(b'Y') && !gesture => Some(HistoryKey::Redo),
        _ => None,
    }
}

unsafe fn canvas_history_key(msg: &MSG, input: HWND, marks: HWND) -> bool {
    if msg.hwnd != input || msg.message != WM_KEYDOWN {
        return false;
    }
    // SAFETY: These windows are owned by this GUI thread. Read modifiers from its message queue.
    unsafe {
        let down = |key| GetKeyState(i32::from(key)) < 0;
        let ctrl_only =
            down(VK_CONTROL) && ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(down);
        let (active, gesture) = STATE.with_borrow(|s| {
            (
                s.active && !s.camera_notice && s.color_dialog.is_null(),
                s.drawing.has_gesture(),
            )
        });
        let Some(command) = canvas_history_command(
            msg,
            input,
            GetFocus(),
            ctrl_only,
            active && GetForegroundWindow() == input,
            gesture,
        ) else {
            return false;
        };
        apply_canvas_history(input, marks, command, msg.lParam);
        true
    }
}

unsafe fn apply_canvas_history(input: HWND, marks: HWND, command: HistoryKey, key_flags: LPARAM) {
    // Holding Undo must not remove A immediately after canceling live B. A held Redo
    // pressed during a gesture must not activate after the mouse button is released.
    if key_flags & (1 << 30) != 0 {
        return;
    }
    let (changed, canceled_gesture) = STATE.with_borrow_mut(|s| match command {
        HistoryKey::Undo => {
            let gesture = s.drawing.has_gesture();
            (s.drawing.undo(), gesture)
        }
        HistoryKey::Redo => (s.drawing.redo_completed(), false),
    });
    // SAFETY: Both HWNDs belong to this thread. Undo has removed the gesture before
    // ReleaseCapture sends WM_CAPTURECHANGED, which would otherwise finish it.
    unsafe {
        if canceled_gesture && GetCapture() == input {
            ReleaseCapture();
        }
        if changed {
            STATE.with_borrow_mut(|s| s.pending_frame = None);
            refresh_marks_after_history(marks);
        }
    }
}

unsafe fn refresh_marks_after_history(marks: HWND) {
    let Some(retry) = STATE.with_borrow_mut(|s| s.active.then(|| s.retry_timer.take())) else {
        return;
    };
    // SAFETY: marks belongs to this GUI thread; no State borrow crosses Win32 calls.
    unsafe {
        if let Some(id) = retry {
            retry_marks_upload(marks, id);
        } else {
            InvalidateRect(marks, std::ptr::null(), 0);
            UpdateWindow(marks);
        }
    }
}

unsafe fn retry_marks_upload(marks: HWND, id: usize) {
    // SAFETY: The caller just took this retry ID from STATE for the live marks
    // window on its owning thread. No model borrow spans the Win32 calls.
    unsafe {
        KillTimer(marks, id);
        // This upload replaces pending paint of the full marks surface. Validate
        // first so an invalidation during the upload is not lost.
        ValidateRect(marks, std::ptr::null());
        upload_marks(marks, true);
    }
}

#[cfg(test)]
thread_local! { static TEST_SHIFT_QUEUE: std::cell::Cell<Option<[bool;2]>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
thread_local! { static TEST_SHIFT_DECISION: std::cell::Cell<Option<(u32,[bool;2])>> = const {std::cell::Cell::new(None)}; }
fn queued_shift() -> [bool; 2] {
    #[cfg(test)]
    if let Some(keys) = TEST_SHIFT_QUEUE.get() {
        return keys;
    }
    // GetKeyState reads the GUI thread's queue, not global asynchronous input.
    [VK_LSHIFT, VK_RSHIFT].map(|key| unsafe { GetKeyState(i32::from(key)) < 0 })
}
fn point(l: LPARAM) -> Point {
    Point {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let (
        input,
        marks,
        panel,
        tip,
        host,
        prefs,
        active,
        camera_notice,
        style_menu_open,
        taskbar_created,
    ) = STATE.with_borrow(|s| {
        (
            s.input,
            s.marks,
            s.panel,
            s.tip,
            s.host,
            s.preferences,
            s.active,
            s.camera_notice,
            s.style_menu_open,
            s.taskbar_created,
        )
    });
    // SAFETY: Win32 supplies the parameters for a live window on this thread. No
    // RefCell borrow is held across calls that can dispatch further window messages.
    unsafe {
        match msg {
            _ if hwnd == host && taskbar_created != 0 && msg == taskbar_created => {
                // Return from Explorer's broadcast before calling back into the shell.
                PostMessageW(host, RESTORE_TRAY, 0, 0);
                0
            }
            RESTORE_TRAY if hwnd == host => {
                // Native dialogs also dispatch this message through the window procedure.
                if let Err(error) = tray::restore(host) {
                    show_error(host, "Не удалось восстановить значок в трее.", &error);
                }
                0
            }
            tray::CALLBACK if hwnd == host && !camera_notice && !style_menu_open => {
                match tray::menu(host, l as WPARAM) {
                    Some(tray::Action::Settings) => show_preferences(host, prefs),
                    Some(tray::Action::Exit) => PostQuitMessage(0),
                    None => {}
                }
                0
            }
            SETTINGS_DIM if hwnd == host && w <= usize::from(settings::MAX) => {
                change_preferred_dim(prefs, w as u8);
                0
            }
            WM_PAINT if hwnd == prefs => {
                preferences::paint(hwnd);
                0
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT if hwnd == prefs => {
                preferences::control_color(w as HDC, l as HWND)
            }
            WM_THEMECHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE if hwnd == prefs => {
                RedrawWindow(
                    prefs,
                    std::ptr::null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
                0
            }
            WM_DRAWITEM if hwnd == prefs && preferences::draw_trash(l) => 1,
            WM_DESTROY if hwnd == prefs => {
                gallery::destroy(hwnd);
                0
            }
            WM_COMMAND
                if hwnd == prefs
                    && (w >> 16) == 0
                    && gallery::command(hwnd, w & 0xffff, l as HWND) =>
            {
                0
            }
            WM_COMMAND
                if hwnd == prefs
                    && w >> 16 == BN_CLICKED as usize
                    && l != 0
                    && GetDlgItem(prefs, (w & 0xffff) as i32) == l as HWND
                    && preferences::folder_command(prefs, w & 0xffff) =>
            {
                0
            }
            WM_SIZE if hwnd == prefs && w != SIZE_MINIMIZED as usize => {
                preferences::scroll_view(hwnd, u32::MAX);
                0
            }
            WM_VSCROLL if hwnd == prefs && l == 0 => {
                preferences::scroll_view(hwnd, (w & 0xffff) as u32);
                0
            }
            WM_DPICHANGED if hwnd == prefs && l != 0 => {
                if let Err(e) =
                    preferences::dpi_changed(hwnd, (w & 0xffff) as i32, &*(l as *const RECT))
                {
                    eprintln!("Не удалось обновить масштаб настроек: {e}");
                }
                0
            }
            WM_SHOWWINDOW if hwnd == prefs && w != 0 => {
                // Covers every native show path, including shell-driven restoration.
                if let Err(err) = preferences::refresh(hwnd) {
                    eprintln!("Не удалось обновить предпросмотр: {err}");
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_ACTIVATE if hwnd == prefs && (w & 0xffff) != WA_INACTIVE as usize => {
                // Reload the committed folder, not the path being edited. Preserve
                // the default focus handling and gallery page when nothing changed.
                if let Err(error) = preferences::refresh(hwnd) {
                    eprintln!("Не удалось обновить черновики: {error}");
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_HSCROLL if hwnd == prefs => {
                let code = w as u32 & 0xffff;
                if code != TB_THUMBTRACK {
                    preferences::scroll(hwnd, l as HWND, code);
                }
                0
            }
            WM_CLOSE if hwnd == prefs => {
                let was_foreground = GetForegroundWindow() == prefs;
                ShowWindow(hwnd, SW_HIDE);
                if active && was_foreground && SetForegroundWindow(input) == 0 {
                    show_focus_hint(tip);
                }
                0
            }
            WM_CLOSE if hwnd == host => {
                PostQuitMessage(0);
                0
            }
            WM_PAINT if STATE.with_borrow(|s| hwnd == s.veil) => {
                paint::window(hwnd, hwnd, marks, tip);
                0
            }
            WM_PAINT if hwnd == input || hwnd == marks || hwnd == panel || hwnd == tip => {
                paint::window(hwnd, input, marks, tip);
                if hwnd == marks && active && STATE.with_borrow(|s| s.retry_timer.is_none()) {
                    upload_marks(marks, false);
                }
                0
            }
            WM_TIMER if hwnd == marks && active => {
                let retry = STATE.with_borrow_mut(|s| {
                    if s.retry_timer == Some(w) {
                        s.retry_timer.take()
                    } else {
                        None
                    }
                });
                if let Some(id) = retry {
                    retry_marks_upload(marks, id);
                }
                0
            }
            WM_DISPLAYCHANGE if hwnd == input && active => {
                eprintln!(
                    "Экран изменился. Разметка закрыта; откройте её снова через {OPEN_LABEL}."
                );
                if !request_overlay_close(input) {
                    hide_overlay(input, marks, panel, tip);
                }
                0
            }
            CLOSE if hwnd == input && active => {
                hide_overlay(input, marks, panel, tip);
                0
            }
            WM_CLOSE if hwnd == input || hwnd == panel || hwnd == marks || hwnd == tip => {
                PostQuitMessage(0);
                0
            }
            WM_HOTKEY if hwnd == host && is_open_shortcut(w, l) => {
                // The outer loop owns toggling; the modal loop can only close.
                if active {
                    request_overlay_close(input);
                }
                0
            }
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
                if active && !camera_notice && hwnd == input && w == VK_SHIFT as usize =>
            {
                // A key-up can release only one of the two Shift keys. Read
                // this thread's queued key state, not asynchronous device state.
                let sides = queued_shift();
                #[cfg(test)]
                if TEST_SHIFT_QUEUE.get().is_some() {
                    TEST_SHIFT_DECISION.set(Some((msg, sides)));
                }
                let equal_sides =
                    matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) || sides.into_iter().any(|down| down);
                if STATE.with_borrow_mut(|s| s.drawing.update_aspect(equal_sides)) {
                    InvalidateRect(marks, std::ptr::null(), 0);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KEYDOWN
                if active
                    && hwnd == input
                    && w == VK_ESCAPE as usize
                    && STATE.with_borrow(|s| s.picking) =>
            {
                STATE.with_borrow_mut(|s| s.picking = false);
                0
            }
            WM_LBUTTONDOWN if active && hwnd == input && STATE.with_borrow(|s| s.picking) => {
                let layers = STATE.with_borrow_mut(|s| {
                    s.picking = false;
                    [
                        s.input,
                        s.veil,
                        s.marks,
                        s.panel,
                        s.tip,
                        s.preferences,
                        s.color_dialog,
                        s.host,
                    ]
                });
                let p = point(l);
                let mut screen = POINT { x: p.x, y: p.y };
                let sampled = if ClientToScreen(input, &mut screen) == 0 {
                    Err(io::Error::last_os_error())
                } else {
                    eyedropper::sample(screen, &layers)
                };
                match sampled {
                    Ok(rgb) => {
                        let [b, g, r, _] = rgb.to_le_bytes();
                        select_ink(InkSelection::Custom([r, g, b]));
                    }
                    Err(_) if PICK_CHECK.get() => PICK_FAILED.set(true),
                    Err(e) => show_error(input, "Не удалось выбрать цвет документа.", &e),
                }
                0
            }
            WM_KEYDOWN if active && hwnd == input && w == VK_ESCAPE as usize => {
                if save_before_escape(hwnd) {
                    request_overlay_close(hwnd);
                }
                0
            }
            WM_TIMER
                if active
                    && !camera_notice
                    && !style_menu_open
                    && hwnd == panel
                    && w == panel::HOVER_TIMER =>
            {
                update_tip(input, panel, tip);
                0
            }
            WM_COMMAND
                if active
                    && !camera_notice
                    && !style_menu_open
                    && hwnd == panel
                    && l != 0
                    && (w >> 16) & 0xffff == 0 =>
            {
                panel::command(panel, w & 0xffff);
                0
            }
            WM_CONTEXTMENU
                if active
                    && !camera_notice
                    && hwnd == panel
                    && panel::toggle_veil(panel, w as HWND) =>
            {
                0
            }
            WM_HSCROLL if active && !camera_notice && hwnd == panel => {
                panel::scroll(panel, input, l as HWND, w as u32 & 0xffff);
                0
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE
                if !panel.is_null() && hwnd == host =>
            {
                update_ink_theme(ink_color::apps_use_light_theme());
                RedrawWindow(
                    panel,
                    std::ptr::null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
                InvalidateRect(tip, std::ptr::null(), 1);
                0
            }
            WM_MEASUREITEM
                if (hwnd == host || hwnd == panel)
                    && menu_theme::measure(hwnd, l, hwnd == host) =>
            {
                1
            }
            WM_DRAWITEM
                if (hwnd == host || hwnd == panel) && menu_theme::draw(hwnd, l, hwnd == host) =>
            {
                1
            }
            WM_MEASUREITEM if hwnd == panel && panel::measure_menu(hwnd, l) => 1,
            WM_DRAWITEM if hwnd == panel && panel::draw_button(l) => 1,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN if active && !camera_notice && hwnd == input => {
                if GetForegroundWindow() == hwnd && GetFocus() != hwnd {
                    SetFocus(hwnd);
                }
                let (button, tool) = if msg == WM_LBUTTONDOWN {
                    (Button::Primary, STATE.with_borrow(|s| s.tool))
                } else {
                    (Button::Secondary, Tool::Outline(Outline::Rectangle))
                };
                let started =
                    STATE.with_borrow_mut(|s| s.drawing.begin(button, tool, s.style, point(l)));
                if started {
                    STATE.with_borrow_mut(|s| s.pending_frame = None);
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        STATE.with_borrow_mut(|s| s.drawing.finish());
                    }
                    InvalidateRect(marks, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSEMOVE if active && !camera_notice && hwnd == input => {
                let equal_sides = w & MOUSE_SHIFT != 0;
                if STATE.with_borrow_mut(|s| s.drawing.drag_with_aspect(point(l), equal_sides)) {
                    InvalidateRect(marks, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP | WM_RBUTTONUP if active && !camera_notice && hwnd == input => {
                let button = if msg == WM_LBUTTONUP {
                    Button::Primary
                } else {
                    Button::Secondary
                };
                let equal_sides = w & MOUSE_SHIFT != 0;
                let released = STATE.with_borrow_mut(|s| {
                    s.drawing.release_with_aspect(button, point(l), equal_sides)
                });
                if let Some(changed) = released {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    if changed {
                        InvalidateRect(marks, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_CAPTURECHANGED | WM_CANCELMODE if hwnd == input => {
                STATE.with_borrow_mut(|s| s.drawing.finish());
                if msg == WM_CANCELMODE {
                    DefWindowProcW(hwnd, msg, w, l)
                } else {
                    0
                }
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
thread_local! {static TEST_CAPTURE_URI:std::cell::RefCell<Option<Vec<String>>>=const {std::cell::RefCell::new(None)};}
unsafe fn dispatch_capture(launch: &mut SHELLEXECUTEINFOW) -> bool {
    #[cfg(test)]
    if TEST_CAPTURE_URI.with_borrow_mut(|slot| {
        if let Some(calls) = slot {
            let mut n = 0;
            while unsafe { *launch.lpFile.add(n) } != 0 {
                n += 1
            }
            calls.push(String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(launch.lpFile, n)
            }));
            true
        } else {
            false
        }
    }) {
        return true;
    }
    unsafe { ShellExecuteExW(launch) != 0 }
}
unsafe fn launch_capture(hwnd: HWND) {
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        hwnd,
        lpVerb: w!("open"),
        lpFile: w!("ms-screenclip://capture/image?rectangle&api-version=1.2&user-agent=Highlight"),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: The panel and pointers are valid; the URI has no callback or auto-save option.
    if !unsafe { dispatch_capture(&mut launch) } {
        let error = io::Error::last_os_error();
        with_camera_notice(|| {
            error_message(
                hwnd,
                "Не удалось открыть «Ножницы». Проверьте, что они установлены.\n\nOK — вернуться к рисунку. Отмена или Esc — закрыть разметку и убрать пометки.",
                &error,
                MB_OKCANCEL,
            ) == IDCANCEL
        });
    }
}

fn with_camera_notice(show: impl FnOnce() -> bool) {
    let (input, tip) = STATE.with_borrow_mut(|state| {
        state.camera_notice = true;
        (state.input, state.tip)
    });
    // SAFETY: The overlay owns both windows for the lifetime of the main GUI loop.
    unsafe {
        let restore_input = IsWindowEnabled(input) != 0;
        if restore_input {
            EnableWindow(input, 0);
        }
        ShowWindow(tip, SW_HIDE);
        let dismissed_with_cancel = show();
        let (close, restore_hint) = STATE.with_borrow_mut(|state| {
            state.camera_notice = false;
            (
                std::mem::take(&mut state.close_after_camera_notice),
                state.active && state.focus_hint,
            )
        });
        if restore_input {
            EnableWindow(input, 1);
        }
        if close || dismissed_with_cancel {
            request_overlay_close(input);
        } else if restore_hint {
            show_focus_hint(tip);
        }
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn only_ctrl_win_z_toggles_annotation() {
        let chord = |key: u8, modifiers: u32| ((u32::from(key) << 16) | modifiers) as LPARAM;
        assert!(is_open_shortcut(
            OPEN as usize,
            chord(b'Z', MOD_CONTROL | MOD_WIN)
        ));
        assert!(!is_open_shortcut(OPEN as usize, chord(b'Z', MOD_CONTROL)));
        assert!(!is_open_shortcut(
            OPEN as usize,
            chord(b'S', MOD_CONTROL | MOD_WIN)
        ));
        assert!(!is_open_shortcut(
            OPEN as usize,
            chord(b'S', MOD_SHIFT | MOD_WIN)
        ));
        assert!(!is_open_shortcut(
            OPEN as usize,
            chord(b'H', MOD_CONTROL | MOD_ALT)
        ));
        assert!(!is_open_shortcut(2, chord(b'Z', MOD_CONTROL | MOD_WIN)));
    }

    #[test]
    fn theme_updates_only_future_automatic_ink() {
        update_ink_theme(Some(true));
        let point = Point { x: 2, y: 3 };
        STATE.with_borrow_mut(|s| {
            assert_eq!(s.style.rgb, [0x39; 3]);
            assert!(
                s.drawing
                    .begin(Button::Primary, Tool::Freehand, s.style, point)
            );
            s.drawing.finish();
            assert!(
                s.drawing
                    .begin(Button::Primary, Tool::Freehand, s.style, point)
            );
        });
        update_ink_theme(Some(false));
        update_ink_theme(None);
        STATE.with_borrow_mut(|s| {
            assert_eq!(s.style.rgb, [0xe6; 3]);
            assert!(s.drawing.marks().all(|mark| mark.style.rgb == [0x39; 3]));
            assert_eq!(s.drawing.marks().count(), 2);
            s.drawing.finish();
            assert!(
                s.drawing
                    .begin(Button::Primary, Tool::Freehand, s.style, point)
            );
            s.drawing.finish();
            assert_eq!(s.drawing.marks().last().unwrap().style.rgb, [0xe6; 3]);
        });
        select_ink(InkSelection::Custom([0xe6; 3]));
        update_ink_theme(Some(true));
        assert_eq!(STATE.with_borrow(|s| s.style.rgb), [0xe6; 3]);
        let mut expected = vec![[0x39; 3], [0x39; 3], [0xe6; 3]];
        for swatch in InkSelection::SWATCHES {
            update_ink_theme(Some(true));
            select_ink(swatch);
            update_ink_theme(Some(false));
            STATE.with_borrow_mut(|s| {
                let rgb = swatch.rgb(false);
                assert_eq!(s.ink_selection, swatch);
                assert_eq!(s.style.rgb, rgb);
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, s.style, point)
                );
                s.drawing.finish();
                expected.push(rgb);
            });
        }
        select_ink(InkSelection::Custom([0xe6; 3]));
        select_ink(InkSelection::SWATCHES[0]); // Same RGB in dark mode, different source.
        assert_eq!(
            STATE.with_borrow(|s| s.ink_selection),
            InkSelection::Automatic
        );
        update_ink_theme(Some(true));
        STATE.with_borrow(|s| {
            assert_eq!(s.style.rgb, [0x39; 3]);
            assert!(s.drawing.marks().map(|mark| mark.style.rgb).eq(expected));
        });
    }

    #[test]
    fn history_routes_only_plain_control_to_the_focused_active_canvas() {
        let canvas = std::ptr::without_provenance_mut(1);
        let other = std::ptr::without_provenance_mut(2);
        let key = |letter, hwnd| MSG {
            hwnd,
            message: WM_KEYDOWN,
            wParam: usize::from(letter),
            ..MSG::default()
        };
        let z = key(b'Z', canvas);
        let y = key(b'Y', canvas);
        assert!(matches!(
            canvas_history_command(&z, canvas, canvas, true, true, true),
            Some(HistoryKey::Undo)
        ));
        assert!(matches!(
            canvas_history_command(&y, canvas, canvas, true, true, false),
            Some(HistoryKey::Redo)
        ));
        assert!(canvas_history_command(&y, canvas, canvas, true, true, true).is_none());
        assert!(canvas_history_command(&z, canvas, other, true, true, false).is_none());
        assert!(canvas_history_command(&z, canvas, canvas, false, true, false).is_none());
        assert!(canvas_history_command(&z, canvas, canvas, true, false, false).is_none());
        assert!(
            canvas_history_command(&key(b'Z', other), canvas, canvas, true, true, false).is_none()
        );
    }

    #[test]
    fn closing_overlay_queues_a_normal_cancel_for_the_color_dialog() {
        // SAFETY: The test owns both HWNDs on this thread and reads only a
        // message addressed to its own hidden stand-in for the color dialog.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(window_proc),
                lpszClassName: w!("HighlightColorCancelTest"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let make_window = || {
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.lpszClassName,
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    instance,
                    std::ptr::null(),
                );
                assert!(!hwnd.is_null());
                OwnedWindow(hwnd)
            };
            let input = make_window();
            let dialog = make_window();
            STATE.with_borrow_mut(|s| {
                s.input = input.0;
                s.color_dialog = dialog.0;
                s.active = true;
            });
            assert!(request_overlay_close(input.0));
            STATE.with_borrow(|s| {
                assert!(s.active && s.close_after_color_dialog);
                assert_eq!(s.color_dialog, dialog.0);
            });
            let mut message = MSG::default();
            assert_ne!(
                PeekMessageW(&mut message, dialog.0, WM_COMMAND, WM_COMMAND, PM_REMOVE),
                0
            );
            assert_eq!(
                (
                    message.hwnd,
                    message.message,
                    message.wParam,
                    message.lParam
                ),
                (dialog.0, WM_COMMAND, IDCANCEL as usize, 0)
            );
            assert_eq!(
                PeekMessageW(&mut message, input.0, CLOSE, CLOSE, PM_REMOVE),
                0,
                "the canvas must not receive CLOSE before the dialog returns"
            );
            STATE.with_borrow_mut(|s| {
                s.input = null_mut();
                s.color_dialog = null_mut();
                s.active = false;
                s.close_after_color_dialog = false;
            });
            drop(dialog);
            drop(input);
            assert_ne!(UnregisterClassW(class.lpszClassName, instance), 0);
        }
    }

    #[test]
    fn draft_retry_keeps_frame_and_drawing_without_recapture() {
        use std::fs;
        let root = std::env::temp_dir().join(format!(
            "highlight-escape-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let folder = root.join("frames");
        let db = root.join("state");
        fs::write(&folder, b"temporary blocker").unwrap();
        STATE.with_borrow_mut(|s| {
            s.draft_folder = Some(folder.clone());
            s.drawing = Drawing::default();
        });
        attempt_draft(|| panic!("empty capture"), |_, _| panic!("empty write")).unwrap();
        STATE.with_borrow_mut(|s| {
            let p = Point { x: 1, y: 0 };
            s.drawing.begin(Button::Primary, Tool::Freehand, s.style, p);
            s.drawing.release(Button::Primary, p);
        });
        let pixels = vec![0xc08040, 0x0011cc];
        settings::TEST_DIR.replace(Some(db.clone()));
        TEST_ERRORS.replace(Some(Vec::new()));
        paint::TEST_FRAME.replace(Some(paint::Frame {
            width: 2,
            height: 1,
            pixels: pixels.clone(),
        }));
        assert!(!save_before_escape(null_mut()));
        let errors = TEST_ERRORS.take().unwrap();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("повторите Esc"));
        assert_eq!(fs::read(&folder).unwrap(), b"temporary blocker");
        STATE.with_borrow(|s| {
            assert_eq!(s.drawing.marks().count(), 1);
            assert_eq!(s.pending_frame.as_ref().unwrap().pixels, pixels)
        });
        fs::remove_file(&folder).unwrap();
        fs::create_dir(&folder).unwrap();
        assert!(save_before_escape(null_mut()));
        let files = drafts::list(&db, &folder).unwrap();
        assert_eq!(files.len(), 1);
        let bytes = fs::read(&files[0]).unwrap();
        settings::TEST_DIR.take();
        let offset = u32::from_le_bytes(bytes[10..14].try_into().unwrap()) as usize;
        assert_eq!(i32::from_le_bytes(bytes[18..22].try_into().unwrap()), 2);
        assert_eq!(
            i32::from_le_bytes(bytes[22..26].try_into().unwrap()).abs(),
            1
        );
        let stride = u16::from_le_bytes(bytes[28..30].try_into().unwrap()) as usize / 8;
        for (i, p) in pixels.iter().enumerate() {
            assert_eq!(
                &bytes[offset + i * stride..offset + i * stride + 3],
                &p.to_le_bytes()[..3]
            );
        }
        STATE.with_borrow_mut(|s| {
            s.draft_folder = None;
            s.drawing = Drawing::default();
        });
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn overlay_recovers_from_render_dim_focus_and_camera_failures() {
        // SAFETY: The test owns these hidden GUI windows, registers no hotkey,
        // and exercises the same handlers with injected API results.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(window_proc),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                let err = GetLastError();
                panic!("RegisterClassW(recovery): {err}");
            }
            let windows = Windows::create(instance, settings::DEFAULT).unwrap();
            for (hwnd, expected) in [
                (windows.input.0, WDA_EXCLUDEFROMCAPTURE),
                (windows.veil.0, WDA_NONE),
                (windows.marks.0, WDA_NONE),
                (windows.panel.0, WDA_EXCLUDEFROMCAPTURE),
                (windows.tip.0, WDA_EXCLUDEFROMCAPTURE),
            ] {
                let mut actual = 999;
                assert_ne!(GetWindowDisplayAffinity(hwnd, &mut actual), 0);
                assert_eq!(actual, expected);
            }
            // Reproduce failed restore with a real Win32 rejection, not a changed desktop.
            let saved_before = STATE.with_borrow(|s| s.saved_dim);
            STATE.with_borrow_mut(|s| {
                s.saved_dim = 30;
                s.veil_muted = true;
            });
            update_dim_controls(30);
            assert_ne!(
                SetLayeredWindowAttributes(windows.veil.0, 0, 0, LWA_ALPHA),
                0
            );
            let check_restore = |muted, alpha: u8| {
                let mut actual = 255;
                assert_ne!(
                    GetLayeredWindowAttributes(windows.veil.0, null_mut(), &mut actual, null_mut()),
                    0
                );
                assert_eq!(actual, alpha);
                STATE.with_borrow(|s| {
                    assert_eq!(
                        (s.veil_muted, s.applied_dim, s.saved_dim, s.active),
                        (muted, 30, 30, false)
                    )
                });
                assert_eq!(SendDlgItemMessageW(windows.panel.0, 10, WM_USER, 0, 0), 30);
                assert_eq!(IsWindowVisible(windows.veil.0), 0);
            };
            assert!(restore_saved_veil(null_mut()).is_err());
            check_restore(true, 0);
            restore_saved_veil(windows.veil.0).unwrap();
            check_restore(false, settings::opacity(30));
            STATE.with_borrow_mut(|s| s.saved_dim = saved_before);
            restore_saved_veil(windows.veil.0).unwrap();
            panel::check_document_pick(windows.input.0).unwrap();
            panel::check_modal_draft(windows.input.0, windows.panel.0);
            panel::verify_widgets(windows.panel.0);
            paint::check_theme_pixels(
                windows.panel.0,
                windows.tip.0,
                GetDlgItem(windows.panel.0, 11),
            );
            windows.layout_current_screen().unwrap();
            let failure = || Err(io::Error::other("injected Win32 failure"));
            STATE.with_borrow_mut(|s| s.applied_dim = 14);
            assert_eq!(
                panel::test_dim_result(windows.panel.0, 27, failure()),
                (false, 14)
            );
            assert_eq!(
                panel::test_dim_result(windows.panel.0, 27, Ok(())),
                (true, 27)
            );
            assert_eq!(
                panel::test_dim_result(windows.panel.0, 40, failure()),
                (false, 27)
            );

            let marks = windows.marks.0;
            STATE.with_borrow_mut(|s| s.active = true);
            assert!(paint::refresh_marks(marks).is_ok());
            handle_upload_result(marks, false, failure());
            let first = STATE.with_borrow(|s| s.retry_timer).unwrap();
            SendMessageW(marks, WM_TIMER, first, 0);
            assert!(STATE.with_borrow(|s| s.retry_timer.is_none()));
            let mut message = MSG::default();
            assert_eq!(
                PeekMessageW(&mut message, windows.input.0, CLOSE, CLOSE, PM_REMOVE),
                0
            );

            handle_upload_result(marks, false, failure());
            let second = STATE.with_borrow(|s| s.retry_timer).unwrap();
            assert_ne!(first, second);
            SendMessageW(marks, WM_TIMER, first, 0);
            assert_eq!(STATE.with_borrow(|s| s.retry_timer), Some(second));
            // Inject a failed retry after the one-shot timer has been consumed.
            KillTimer(marks, second);
            STATE.with_borrow_mut(|s| {
                s.retry_timer.take();
            });
            handle_upload_result(marks, true, failure());
            assert!(STATE.with_borrow(|s| s.retry_timer.is_none()));
            assert!(!STATE.with_borrow(|s| s.active));
            assert_eq!(IsWindowVisible(windows.input.0), 0);

            let (input, panel, tip) = (windows.input.0, windows.panel.0, windows.tip.0);
            STATE.with_borrow_mut(|s| s.active = true);
            panel::assert_palette_dispatch_and_close(panel, input);
            STATE.with_borrow_mut(|s| s.active = true);
            panel::assert_palette_selection_preserves_history(input);
            STATE.with_borrow_mut(|s| s.active = true);
            panel::assert_shape_menu_preserves_figure_history(panel);
            panel::assert_style_commands_preserve_marks(panel);
            show_focus_hint(tip);
            let mut text = [0; 64];
            let len = GetWindowTextW(tip, text.as_mut_ptr(), text.len() as i32);
            assert!(String::from_utf16_lossy(&text[..len as usize]).contains(OPEN_LABEL));
            assert_ne!(IsWindowVisible(tip), 0);
            update_tip(input, panel, tip);
            assert_ne!(IsWindowVisible(tip), 0);

            with_camera_notice(|| {
                assert_eq!(IsWindowEnabled(input), 0);
                false
            });
            assert!(STATE.with_borrow(|s| s.active && !s.camera_notice));
            assert_ne!(IsWindowEnabled(input), 0);
            assert_ne!(IsWindowVisible(tip), 0);
            with_camera_notice(|| {
                assert_eq!(IsWindowEnabled(input), 0);
                assert_eq!(IsWindowVisible(tip), 0);
                SendMessageW(input, WM_LBUTTONDOWN, 0, 0);
                SendMessageW(input, WM_MOUSEMOVE, 0, 1);
                SendMessageW(input, WM_LBUTTONUP, 0, 1);
                assert_eq!(STATE.with_borrow(|s| s.drawing.marks().count()), 0);
                assert!(request_overlay_close(input));
                assert!(STATE.with_borrow(|s| s.active));
                false
            });
            assert!(!STATE.with_borrow(|s| s.active || s.focus_hint || s.camera_notice));
            STATE.with_borrow_mut(|s| s.active = true);
            with_camera_notice(|| true);
            assert!(!STATE.with_borrow(|s| s.active));
            assert_ne!(IsWindowEnabled(input), 0);
            assert_eq!(IsWindowVisible(tip), 0);
            assert_eq!(IsWindowVisible(panel), 0);

            // Seed the gesture directly: hidden test windows cannot reliably acquire capture.
            // Drive the real window procedure for preview and release, with no global input.
            let anchor = Point { x: 10, y: 10 };
            let corner = Point { x: 18, y: 13 };
            let packed_corner = (corner.x | (corner.y << 16)) as LPARAM;
            let square = Point { x: 18, y: 18 };
            for (shape, button, release, move_flags, release_flags, preview, final_corner) in [
                (
                    Outline::Ellipse,
                    Button::Primary,
                    WM_LBUTTONUP,
                    0,
                    MOUSE_SHIFT,
                    corner,
                    square,
                ),
                (
                    Outline::Rectangle,
                    Button::Secondary,
                    WM_RBUTTONUP,
                    MOUSE_SHIFT,
                    0,
                    square,
                    corner,
                ),
            ] {
                STATE.with_borrow_mut(|s| {
                    s.active = true;
                    assert!(
                        s.drawing
                            .begin(button, Tool::Outline(shape), s.style, anchor)
                    );
                });
                let assert_corner = |phase: &str, end| {
                    STATE.with_borrow(|s| {
                        assert_eq!(
                            s.drawing.marks().last().unwrap().geometry,
                            crate::core::Geometry::Outline { shape, anchor, end }, "phase={phase} msg_flags={move_flags} release_flags={release_flags} shift_queue={:?}", [VK_SHIFT,VK_LSHIFT,VK_RSHIFT].map(|k| GetKeyState(i32::from(k)))
                        );
                    });
                };
                SendMessageW(input, WM_MOUSEMOVE, move_flags, packed_corner);
                assert_corner("mouse move", preview);
                if move_flags == 0 {
                    // Use a transparent 1x1 layer: hidden windows may not retain
                    // an update region, and this test must not take focus.
                    assert_ne!(
                        SetWindowPos(marks, null_mut(), 0, 0, 1, 1, SWP_NOACTIVATE | SWP_NOZORDER),
                        0
                    );
                    paint::refresh_marks(marks).unwrap();
                    ShowWindow(marks, SW_SHOWNOACTIVATE);
                    let has_update_region = || GetUpdateRect(marks, null_mut(), 0) != 0;
                    assert_ne!(ValidateRect(marks, std::ptr::null()), 0);
                    assert!(!has_update_region());

                    SendMessageW(input, WM_KEYDOWN, VK_SHIFT as usize, 0);
                    assert_corner("shift down", square);
                    assert!(has_update_region());
                    assert_ne!(ValidateRect(marks, std::ptr::null()), 0);
                    SendMessageW(input, WM_KEYDOWN, VK_SHIFT as usize, 1 << 30);
                    assert!(!has_update_region());

                    // SendMessageW is not a hardware transition and cannot guarantee
                    // the OS key table across dispatch. Supply the two queue bits only;
                    // the real HWND, window procedure, model and invalidation are unchanged.
                    TEST_SHIFT_QUEUE.set(Some([false, true]));
                    SendMessageW(input, WM_KEYUP, VK_SHIFT as usize, 0);
                    assert_eq!(TEST_SHIFT_DECISION.take(), Some((WM_KEYUP, [false, true])));
                    assert_corner("left up/right held", square);
                    TEST_SHIFT_QUEUE.set(Some([true, false]));
                    SendMessageW(input, WM_KEYUP, VK_SHIFT as usize, 0);
                    assert_eq!(TEST_SHIFT_DECISION.take(), Some((WM_KEYUP, [true, false])));
                    assert_corner("right up/left held", square);
                    assert!(!has_update_region());
                    TEST_SHIFT_QUEUE.set(Some([false, false]));
                    SendMessageW(input, WM_KEYUP, VK_SHIFT as usize, 0);
                    TEST_SHIFT_QUEUE.set(None);
                    assert_eq!(TEST_SHIFT_DECISION.take(), Some((WM_KEYUP, [false, false])));
                    assert_corner("last shift up", corner);
                    assert!(has_update_region());
                }
                SendMessageW(input, release, release_flags, packed_corner);
                assert_corner("button release", final_corner);
                assert!(!STATE.with_borrow(|s| s.drawing.has_gesture()));
                windows.hide();
            }

            STATE.with_borrow_mut(|s| {
                s.active = true;
                let style = s.style;
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, style, anchor)
                );
                assert_eq!(s.drawing.release(Button::Primary, corner), Some(true));
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, style, corner)
                );
                assert!(s.drawing.drag(square));
                assert_eq!(s.drawing.marks().count(), 2);
            });
            handle_upload_result(marks, false, failure());
            let stale_retry = STATE.with_borrow(|s| s.retry_timer).unwrap();
            // A hidden window does not reliably retain an update region. Show a tiny
            // transparent marks window without taking focus, then simulate a mouse move.
            assert_ne!(
                SetWindowPos(marks, null_mut(), 0, 0, 1, 1, SWP_NOACTIVATE | SWP_NOZORDER),
                0
            );
            assert!(paint::refresh_marks(marks).is_ok());
            ShowWindow(marks, SW_SHOWNOACTIVATE);
            assert_ne!(InvalidateRect(marks, std::ptr::null(), 0), 0);
            assert_ne!(GetUpdateRect(marks, std::ptr::null_mut(), 0), 0);
            apply_canvas_history(input, marks, HistoryKey::Undo, 0);
            assert!(STATE.with_borrow(|s| s.retry_timer.is_none()));
            assert_eq!(GetUpdateRect(marks, std::ptr::null_mut(), 0), 0);
            SendMessageW(marks, WM_TIMER, stale_retry, 0);
            assert!(STATE.with_borrow(|s| s.active && s.retry_timer.is_none()));
            // A mouse move can invalidate the layer while a retry is pending.
            // Even if the timer runs before WM_PAINT, the full upload replaces it.
            handle_upload_result(marks, false, failure());
            let timer_retry = STATE.with_borrow(|s| s.retry_timer).unwrap();
            assert_ne!(InvalidateRect(marks, std::ptr::null(), 0), 0);
            assert_ne!(GetUpdateRect(marks, null_mut(), 0), 0);
            SendMessageW(marks, WM_TIMER, stale_retry, 0);
            assert_eq!(STATE.with_borrow(|s| s.retry_timer), Some(timer_retry));
            assert_ne!(GetUpdateRect(marks, null_mut(), 0), 0);
            SendMessageW(marks, WM_TIMER, timer_retry, 0);
            assert!(STATE.with_borrow(|s| s.active && s.retry_timer.is_none()));
            assert_eq!(GetUpdateRect(marks, null_mut(), 0), 0);

            let count = || STATE.with_borrow(|s| s.drawing.marks().count());
            assert_eq!(count(), 1);
            apply_canvas_history(input, marks, HistoryKey::Undo, 1 << 30);
            SendMessageW(input, WM_CAPTURECHANGED, 0, 0);
            SendMessageW(input, WM_LBUTTONUP, 0, packed_corner);
            assert_eq!(count(), 1);
            STATE.with_borrow(|s| {
                assert_eq!(
                    s.drawing.marks().next().unwrap().geometry,
                    crate::core::Geometry::Stroke(vec![anchor, corner])
                );
            });
            apply_canvas_history(input, marks, HistoryKey::Undo, 0);
            assert_eq!(count(), 0);
            apply_canvas_history(input, marks, HistoryKey::Redo, 1 << 30);
            assert_eq!(count(), 0);
            apply_canvas_history(input, marks, HistoryKey::Redo, 0);
            assert_eq!(count(), 1);
            windows.hide();
            let host =
                OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))
                    .unwrap();
            // Use the real registry reader without writing to Windows personalization.
            // Seed a deliberately stale color to detect a skipped notification even
            // on machines without the preference value (fallback to the last mode).
            STATE.with_borrow_mut(|s| s.host = host.0);
            assert_eq!(IsWindowVisible(host.0), 0);
            let light = ink_color::apps_use_light_theme();
            for (message, active) in [(WM_SETTINGCHANGE, false), (WM_THEMECHANGED, true)] {
                let dim = STATE.with_borrow_mut(|s| {
                    s.active = active;
                    s.light_apps = !light.unwrap_or(true);
                    s.ink_selection = InkSelection::Automatic;
                    s.style.rgb = [1, 2, 3];
                    s.applied_dim
                });
                SendMessageW(input, message, 0, 0);
                assert_eq!(STATE.with_borrow(|s| s.style.rgb), [1, 2, 3]);
                SendMessageW(host.0, message, 0, 0);
                STATE.with_borrow(|s| {
                    let expected_light = light.unwrap_or(false);
                    assert_eq!(s.light_apps, expected_light);
                    assert_eq!(s.style.rgb, InkSelection::Automatic.rgb(expected_light));
                    assert_eq!(s.applied_dim, dim);
                    assert_eq!(s.active, active);
                });
            }
            // The registry stays untouched. Start in the opposite app theme
            // when a preference exists, then let the host read the real value.
            let before = !light.unwrap_or_default();
            let old_rgb = InkSelection::Automatic.rgb(before);
            let next_rgb = InkSelection::Automatic.rgb(light.unwrap_or(before));
            update_ink_theme(Some(before));
            STATE.with_borrow_mut(|s| {
                assert!(s.active);
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, s.style, anchor)
                );
                s.drawing.finish();
                // Seed an in-progress gesture without acquiring desktop capture.
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, s.style, anchor)
                );
            });
            SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0);
            STATE.with_borrow(|s| {
                assert!(s.drawing.has_gesture());
                assert_eq!(s.style.rgb, next_rgb);
                assert!(
                    s.drawing
                        .marks()
                        .map(|mark| mark.style.rgb)
                        .eq([old_rgb; 2])
                );
            });
            SendMessageW(input, WM_MOUSEMOVE, 0, packed_corner);
            let packed_end = (square.x | (square.y << 16)) as LPARAM;
            SendMessageW(input, WM_LBUTTONUP, 0, packed_end);
            STATE.with_borrow_mut(|s| {
                assert!(!s.drawing.has_gesture());
                assert_eq!(
                    s.drawing.marks().last().unwrap().geometry,
                    crate::core::Geometry::Stroke(vec![anchor, corner, square])
                );
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, s.style, corner)
                );
                s.drawing.finish();
                assert!(
                    s.drawing
                        .marks()
                        .map(|mark| mark.style.rgb)
                        .eq([old_rgb, old_rgb, next_rgb])
                );
                s.drawing = Drawing::default();
            });

            let manual = [12, 34, 56];
            select_ink(InkSelection::Custom(manual));
            // Hidden children retain pending updates even after validation.
            // Show a separate, fully transparent panel without activating it.
            let probe = OwnedWindow::new(
                instance,
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                null_mut(),
                false,
                (0, 0, panel::WIDTH, panel::HEIGHT),
            )
            .unwrap();
            panel::create(probe.0, instance, settings::DEFAULT).unwrap();
            assert_ne!(SetLayeredWindowAttributes(probe.0, 0, 0, LWA_ALPHA), 0);
            let previously_active = GetActiveWindow();
            ShowWindow(probe.0, SW_SHOWNOACTIVATE);
            assert_ne!(IsWindowVisible(probe.0), 0);
            assert_eq!(GetActiveWindow(), previously_active);
            STATE.with_borrow_mut(|s| s.panel = probe.0);
            for message in [WM_SETTINGCHANGE, WM_THEMECHANGED, WM_SYSCOLORCHANGE] {
                panel::assert_theme_notification_invalidates_samples(probe.0, || {
                    SendMessageW(host.0, message, 0, 0);
                });
                assert_eq!(STATE.with_borrow(|s| s.style.rgb), manual);
            }
            STATE.with_borrow_mut(|s| s.panel = panel);
            drop(probe);
            select_ink(InkSelection::Automatic);

            let preferences =
                preferences::Preferences::create(instance, host.0, settings::DEFAULT).unwrap();
            let prefs = preferences.hwnd();
            STATE.with_borrow_mut(|s| s.preferences = prefs);
            preferences::check_folder_commands(prefs);
            STATE.with_borrow_mut(|s| {
                s.host = host.0;
                s.preferences = prefs;
                s.active = true;
                let style = s.style;
                assert!(s.drawing.begin(
                    Button::Primary,
                    Tool::Freehand,
                    style,
                    Point { x: 5, y: 5 }
                ));
                assert!(s.drawing.drag(Point { x: 30, y: 30 }));
                assert_eq!(
                    s.drawing.release(Button::Primary, Point { x: 30, y: 30 }),
                    Some(false)
                );
                let undone = Point { x: 40, y: 45 };
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, style, undone)
                );
                assert_eq!(s.drawing.release(Button::Primary, undone), Some(false));
                assert!(s.drawing.undo());
                assert_eq!(s.drawing.marks().count(), 1);
            });
            show_preferences(host.0, prefs);
            assert_ne!(IsWindowVisible(prefs), 0);
            assert!((GetWindowLongPtrW(prefs, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST) != 0);
            assert!(STATE.with_borrow(|s| s.active && s.drawing.marks().count() == 1));
            SendMessageW(prefs, WM_CLOSE, 0, 0);
            assert_eq!(IsWindowVisible(prefs), 0);
            assert!(STATE.with_borrow(|s| s.active && s.drawing.marks().count() == 1));
            // Restoring B is still possible here: closing Settings must not reset history.
            STATE.with_borrow_mut(|s| {
                assert!(s.drawing.redo_completed());
                let shapes = [
                    crate::core::Geometry::Stroke(vec![
                        Point { x: 5, y: 5 },
                        Point { x: 30, y: 30 },
                    ]),
                    crate::core::Geometry::Stroke(vec![Point { x: 40, y: 45 }]),
                ];
                assert!(s.drawing.marks().map(|mark| &mark.geometry).eq(&shapes));
                assert!(s.drawing.undo());
            });
            SendMessageW(input, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            assert_eq!(
                GetWindowLongPtrW(prefs, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                0
            );
            STATE.with_borrow_mut(|s| {
                assert!(!s.active);
                assert!(!s.drawing.has_gesture());
                assert_eq!(s.drawing.marks().count(), 0);
                assert!(!s.drawing.redo_completed());
                assert!(!s.drawing.undo());
            });
            // Constant alpha blocks further UpdateLayeredWindow calls until the
            // layered style is reset. Alpha zero lets us exercise a real window
            // visibility transition without putting any pixels on the desktop.
            assert_eq!(IsWindowVisible(marks), 0);
            assert_ne!(SetLayeredWindowAttributes(marks, 0, 0, LWA_ALPHA), 0);
            ShowWindow(marks, SW_SHOWNOACTIVATE);
            assert_ne!(IsWindowVisible(marks), 0);
            STATE.with_borrow_mut(|s| {
                s.active = true;
                assert!(
                    s.drawing
                        .begin(Button::Primary, Tool::Freehand, s.style, anchor)
                );
                s.drawing.finish();
            });
            upload_marks(marks, false);
            let failed_retry = STATE.with_borrow(|s| {
                assert!(s.active);
                assert_eq!(s.drawing.marks().count(), 1);
                s.retry_timer
                    .expect("first upload failure must schedule a retry")
            });
            assert_ne!(IsWindowVisible(marks), 0);
            SendMessageW(marks, WM_TIMER, failed_retry, 0);
            STATE.with_borrow(|s| {
                assert!(!s.active, "a second upload failure must close annotation");
                assert!(s.retry_timer.is_none());
                assert_eq!(s.drawing.marks().count(), 0);
            });
            assert_eq!(IsWindowVisible(marks), 0);

            drop(preferences);
            drop(host);
            drop(windows);
            assert_ne!(UnregisterClassW(CLASS, instance), 0);
        }
    }
}
