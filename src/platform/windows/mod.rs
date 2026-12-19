mod capture_privacy;
mod draft_capture;
mod drafts;
mod eyedropper;
mod folder_picker;
mod ink_color;
mod ink_windows;
mod toolbar_options;
mod canvas_window;
#[cfg(test)]
mod mouse_route_test;
#[cfg(test)]
mod markup_session_test;
mod paint;
#[cfg(test)]
pub(crate) use paint::render_comparison_layer;
mod panel;
mod panel_theme;
mod png_frame;
mod screenshot;
mod settings_window;
#[cfg(test)]
mod settings_pixels_test;
mod settings;
mod tray;
mod tray_window;
mod uia_fragment;
mod uia_properties;
mod uia_provider;
mod uia_tree;
mod uninstall;
mod window_cloak;

use crate::core::{Button, Drawing, InkSelection, Outline, Point, Style, Tool};
use std::{cell::RefCell, io, mem::zeroed, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::*,
            Input::KeyboardAndMouse::*,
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
const REFRESH_SETTINGS: u32 = WM_APP + 5;
const RESTORE_TRAY: u32 = WM_APP + 4;
const TIP_WIDTH: i32 = 300;
const TIP_HEIGHT: i32 = 32;
const FIRST_MARKS_RETRY_TIMER: usize = 2;
const CLASS: *const u16 = w!("HighlightExperiment");

struct State {
    drawing: Drawing,
    picking: bool,
    draft_folder: Option<std::path::PathBuf>,
    draft_folder_read_error: Option<io::ErrorKind>,
    capture_privacy: capture_privacy::CapturePrivacy,
    pending_frame: Option<paint::Frame>,
    style: Style,
    ink_selection: InkSelection,
    light_apps: bool,
    tool: Tool,
    applied_dim: u8,
    saved_dim: u8,
    veil_muted: bool,
    active: bool,
    screenshot_busy: bool,
    close_after_screenshot_busy: bool,
    retry_timer: Option<usize>,
    next_retry_timer: usize,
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
        drawing: Drawing::default(),picking:false, draft_folder:None,draft_folder_read_error:None,pending_frame:None,style: Style::default(), tool: Tool::Freehand,
        capture_privacy: capture_privacy::CapturePrivacy::default(),
        ink_selection: InkSelection::Automatic, light_apps: true,
        applied_dim: settings::DEFAULT, saved_dim: settings::DEFAULT, veil_muted:false, active: false,
        screenshot_busy: false, close_after_screenshot_busy: false,
        retry_timer: None, next_retry_timer: FIRST_MARKS_RETRY_TIMER,
        color_dialog: null_mut(), close_after_color_dialog: false,modal_escape:false,
        host: null_mut(), preferences: null_mut(), taskbar_created: 0,
        input: null_mut(), veil:null_mut(), marks: null_mut(), panel: null_mut(), tip: null_mut(),
    });
}

#[cfg(test)]
thread_local! {
    static TEST_TOOLBAR_WORK_AREA: std::cell::Cell<Option<RECT>> = const { std::cell::Cell::new(None) };
}

fn toolbar_work_area(info: &MONITORINFO) -> RECT {
    #[cfg(test)]
    if let Some(work) = TEST_TOOLBAR_WORK_AREA.get() { return work; }
    info.rcWork
}

fn toolbar_rect(work: RECT, dpi: u32) -> io::Result<RECT> {
    use crate::ui::{ink_menu::{PALETTE_HEIGHT, PALETTE_WIDTH}, toolbar::Button as Item, toolbar_layout::ToolbarLayout};
    let selected = STATE.with_borrow(|s| match s.tool {
        Tool::Outline(Outline::Rectangle) => Item::Rectangle,
        Tool::Outline(Outline::Ellipse) => Item::Ellipse,
        Tool::Freehand if s.style.brush == crate::core::Brush::Marker => Item::Marker,
        Tool::Freehand => Item::Pen,
    });
    let layout = ToolbarLayout::for_width(work.right - work.left, dpi, selected)
        .ok_or_else(|| io::Error::other("Недостаточно места для панели разметки"))?;
    let px = |value| panel::scale(value, dpi);
    let (width, height) = (px(layout.width()), px(layout.height()));
    let (left, top) = panel::toolbar_origin(work, dpi, (width, height), (px(PALETTE_WIDTH), px(PALETTE_HEIGHT)));
    Ok(RECT { left, top, right: left + width, bottom: top + height })
}

fn reflow_toolbar_work_area(session: isize) -> io::Result<()> {
    let input = STATE.with_borrow(|s| if s.active { s.input } else { null_mut() });
    let toolbar = ink_windows::buttons_hwnd();
    if input.is_null() || toolbar.is_null() || session != ink_windows::session() { return Ok(()); }
    // SAFETY: These are the current GUI-thread windows. Query the canvas monitor,
    // not the pointer, and leave display-resolution or DPI changes to their own routes.
    unsafe {
        let monitor = MonitorFromWindow(input, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut screen = RECT::default();
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 || GetWindowRect(input, &mut screen) == 0 {
            return Err(io::Error::last_os_error());
        }
        let edges = |rect: RECT| (rect.left, rect.top, rect.right, rect.bottom);
        let dpi = GetDpiForWindow(input);
        if edges(screen) != edges(info.rcMonitor) || dpi == 0 || dpi != GetDpiForWindow(toolbar) {
            return Ok(());
        }
        let work = toolbar_work_area(&info);
        ink_windows::reflow_toolbar_client(toolbar, toolbar_rect(work, dpi)?, work)
    }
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
thread_local! {
    static UI: RefCell<Option<gpui::AsyncApp>> = const { RefCell::new(None) };
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
    static MARKUP_TRANSITION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MARKUP_RETIRING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MARKUP_NOTICES: RefCell<Vec<(gpui::WindowHandle<crate::ui::startup_notice::StartupNotice>, HWND)>> = const { RefCell::new(Vec::new()) };
}

fn remove_markup_notices() {
    let notices = MARKUP_NOTICES.take();
    if let Some(mut cx) = UI.with_borrow(Clone::clone) {
        for (view, hwnd) in notices {
            let live = view.update(&mut cx, |_, window, _| settings_window::hwnd(window))
                .is_ok_and(|current| current == Some(hwnd));
            if live {
                // SAFETY: The GPUI handle still refers to this HWND on this thread.
                unsafe { ShowWindow(hwnd, SW_HIDE) };
                let _ = view.update(&mut cx, |_, window, _| window.remove_window());
            }
        }
    }
}

fn track_markup_notice(
    cx: &mut gpui::AsyncApp,
    view: gpui::WindowHandle<crate::ui::startup_notice::StartupNotice>,
    hwnd: HWND,
) {
    // Prune notices already closed by the user without probing raw HWND identity.
    let mut notices = MARKUP_NOTICES.take();
    notices.retain(|(view, _)| view.update(cx, |_, _, _| ()).is_ok());
    notices.push((view, hwnd));
    MARKUP_NOTICES.replace(notices);
}

struct Runtime {
    _keys: KeyboardHook,
    _open: Option<Hotkey>,
    _tray: tray::Tray,
    windows: std::rc::Rc<Windows>,
    _host: OwnedWindow,
}

pub fn run() -> io::Result<()> {
    // SAFETY: Set process DPI awareness before GPUI creates its first HWND.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let result = std::rc::Rc::new(RefCell::new(Ok(())));
    let startup_result = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let mut stage = "GPUI";
        let startup = (|| {
            update_contrast(cx);
            settings_window::create(cx).map_err(|e| io::Error::other(format!("{e:#}")))?;
            stage = "Win32";
            RUNTIME.replace(Some(start_native(cx)?));
            UI.replace(Some(cx.to_async()));
            Ok(())
        })();
        if let Err(error) = startup {
            // start_native has unwound its OwnedWindows. No destroyed HWND may
            // remain published during the fatal GPUI notice's message loop.
            STATE.with_borrow_mut(|s| {
                s.taskbar_created = 0;
                s.host = null_mut();
                s.input = null_mut();
                s.veil = null_mut();
                s.marks = null_mut();
                s.panel = null_mut();
                s.tip = null_mut();
            });
            eprintln!("Не удалось запустить Highlight: {error}");
            let detail = format!("{stage}: {error}");
            let _ = startup_result.replace(Err(error));
            match open_startup_notice(cx, crate::ui::startup_notice::Notice::Startup, true, false) {
                Ok(handle) => {
                    let _ = handle.update(cx, |notice, _, cx| { notice.set_diagnostic(detail); cx.notify(); });
                }
                Err(_) => cx.quit(),
            }
        }
    });
    UI.replace(None);
    RUNTIME.replace(None);
    result.replace(Ok(()))
}

struct KeyboardHook(HHOOK);

impl KeyboardHook {
    fn install() -> io::Result<Self> {
        // SAFETY: The hook callback is static and its scope is the current GUI thread.
        let hook = unsafe {
            SetWindowsHookExW(WH_GETMESSAGE, Some(filter_keys), null_mut(),
                windows_sys::Win32::System::Threading::GetCurrentThreadId())
        };
        if hook.is_null() { Err(io::Error::last_os_error()) } else { Ok(Self(hook)) }
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        // SAFETY: This is the live hook installed by KeyboardHook::install.
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

unsafe extern "system" fn filter_keys(code: i32, remove: WPARAM, data: LPARAM) -> LRESULT {
    // SAFETY: WH_GETMESSAGE provides a writable MSG for nonnegative hook codes.
    unsafe {
        if code >= 0 && remove == PM_REMOVE as WPARAM && data != 0 {
            let event = *(data as *const MSG);
            if !event.hwnd.is_null() && matches!(event.message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP) {
                let (input, marks) = STATE.with_borrow(|s| (s.input, s.marks));
                // GPUI keystroke interceptors omit the native repeat bit. Only
                // discard repeats or stale deliveries, never perform undo here.
                let skip = event.message == WM_KEYDOWN && matches!(event.wParam, 0x5A | 0x59)
                    && ink_windows::history_control(event.hwnd) && control_only()
                    && !fresh_history_press(&event, GetForegroundWindow(), GetFocus());
                if skip || (event.hwnd == input && !canvas_window::owns(event.hwnd)
                    && canvas_history_key(&event, input, marks)) {
                    (*(data as *mut MSG)).message = WM_NULL;
                }
            }
        }
        CallNextHookEx(null_mut(), code, remove, data)
    }
}

fn open_startup_notice(cx: &mut gpui::App, notice: crate::ui::startup_notice::Notice, fatal: bool, over_markup: bool) -> gpui::Result<gpui::WindowHandle<crate::ui::startup_notice::StartupNotice>> {
    use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, px, size};
    let bounds = Bounds::centered(None, size(px(440.), px(210.)), cx);
    let language = settings_window::language();
    let handle = cx.open_window(WindowOptions {
        show: !over_markup,
        focus: !over_markup,
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(language.text("Сообщения Highlight", "Highlight messages").into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    }, |window, cx| {
        if fatal {
            window.on_window_should_close(cx, |_, cx| { cx.quit(); false });
        }
        cx.new(|cx| crate::ui::startup_notice::StartupNotice::new(notice, settings_window::language(), fatal, window, cx))
    })?;
    Ok(handle)
}

fn show_markup_notice(hwnd: HWND) -> io::Result<()> {
    // GPUI defers native placement for windows created hidden.
    settings_window::place_initial(hwnd, 440, 210)?;
    let affinity = STATE.with_borrow(|state| state.capture_privacy.markup_controls_affinity());
    // SAFETY: The hidden HWND belongs to this thread; no GPUI borrow is held.
    unsafe {
        capture_privacy::apply_control(hwnd, capture_privacy::CaptureControl::Markup, affinity)?;
        if SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) == 0
        {
            let error = io::Error::last_os_error();
            ShowWindow(hwnd, SW_HIDE);
            return Err(error);
        }
        SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            ShowWindow(hwnd, SW_HIDE);
            return Err(io::Error::other("Windows refused to activate the notice"));
        }
    }
    Ok(())
}

fn start_native(cx: &mut gpui::App) -> io::Result<Runtime> {
    use crate::ui::startup_notice::Notice;
    // SAFETY: All HWNDs and callbacks belong to this thread. Strings passed to Win32
    // are static nul-terminated UTF-16 pointers; stack structs live through each call.
    unsafe {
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
        let mut settings_read_failed = false;
        let dim = settings::load().unwrap_or_else(|error| {
            eprintln!("Не удалось прочитать настройки: {error}");
            settings_read_failed = true;
            settings::DEFAULT
        });
        update_ink_theme(ink_color::apps_use_light_theme());
        let windows = Windows::create(instance, dim).map_err(|e| io::Error::other(format!("Overlay: {e}")))?;
        let folder = settings::load_folder();
        if let Err(error) = &folder {
            eprintln!("Не удалось прочитать папку черновиков: {error}");
            settings_read_failed = true;
        }
        STATE.with_borrow_mut(|s| {
            s.draft_folder_read_error = folder.as_ref().err().map(io::Error::kind);
            s.draft_folder = folder.ok().flatten();
        });
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar_created == 0 {
            return Err(io::Error::last_os_error());
        }
        STATE.with_borrow_mut(|state| {
            state.host = host.0;
            state.taskbar_created = taskbar_created;
        });
        let _tray = tray::add(host.0).map_err(|e| io::Error::other(format!("Tray: {e}")))?;
        let _keys = KeyboardHook::install().map_err(|e| io::Error::other(format!("KeyboardHook: {e}")))?;
        let _open = match Hotkey::register(host.0, OPEN, OPEN_MODIFIERS | MOD_NOREPEAT, OPEN_KEY) {
            Ok(hotkey) => Some(hotkey),
            Err(error) => {
                eprintln!("Не удалось зарегистрировать {OPEN_LABEL}: {error}");
                let notice = if error.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_HOTKEY_ALREADY_REGISTERED as i32) {
                    Notice::ShortcutInUse
                } else {
                    Notice::ShortcutUnavailable
                };
                open_startup_notice(cx, notice, false, false)
                    .map_err(|error| io::Error::other(error.to_string()))?;
                None
            }
        };
        if settings_read_failed {
            if let Err(error) = open_startup_notice(cx, Notice::SettingsRead, false, false) {
                eprintln!("Не удалось показать уведомление о настройках: {error}");
            }
        }
        Ok(Runtime { _keys, _open, _tray, windows: std::rc::Rc::new(windows), _host: host })
    }
}
#[cfg(test)]
thread_local! {static TEST_ERRORS:std::cell::RefCell<Option<Vec<String>>>=const{std::cell::RefCell::new(None)};}
fn show_error(notice: crate::ui::startup_notice::Notice, error: &io::Error) {
    show_gpui_notice(notice, error);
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
    ink_windows::hide_draft_error();
    let mut capture_failed = false;
    match attempt_draft(
        || {
            let (veil, cloak_controls) = STATE.with_borrow(|s| {
                (s.veil, s.capture_privacy.draft_needs_cloaking())
            });
            let result = draft_capture::capture(input, veil, cloak_controls);
            capture_failed = result.is_err();
            result
        },
        |folder, frame| {
            drafts::save(
                &settings::settings_dir()?,
                folder,
                frame.width,
                frame.height,
                &frame.pixels,
            )
            .map(|_| {
                let host = STATE.with_borrow(|s| s.host);
                if !host.is_null() {
                    // SAFETY: host belongs to this GUI thread.
                    unsafe { PostMessageW(host, REFRESH_SETTINGS, 0, 0) };
                }
            })
        },
    ) {
        Ok(()) => true,
        Err(e) => {
            let cause = crate::ui::draft_error::Cause::classify(capture_failed, &e);
            #[cfg(test)]
            if TEST_ERRORS.with_borrow_mut(|slot| {
                if let Some(events) = slot {
                    events.push(format!("Draft save error ({cause:?}): {e}"));
                    true
                } else {
                    false
                }
            }) {
                return false;
            }
            eprintln!("Не удалось сохранить черновик: {e}");
            if let Err(error) = ink_windows::show_draft_error(input, cause) {
                eprintln!("Не удалось показать уведомление GPUI: {error}");
            }
            false
        }
    }
}
fn exit_markup_after_save(input: HWND, session: isize, save: impl FnOnce(HWND) -> bool) {
    let current = || session == ink_windows::session()
        && STATE.with_borrow(|s| s.active && s.input == input && !s.screenshot_busy);
    if current() && save(input) && current() {
        // SAFETY: The same active session still owns this HWND on the GUI thread.
        unsafe { request_overlay_close(input) };
    }
}

// Only the launching process opts in; never persist this switch or inspect geometry.
fn observe_markup(event: &str, drawing: &Drawing) {
    use std::{io::Write, sync::OnceLock};
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if *ENABLED.get_or_init(|| std::env::var_os("HIGHLIGHT_MARKUP_DIAGNOSTICS").as_deref() == Some(std::ffi::OsStr::new("1"))) {
        let _ = writeln!(io::stderr(), "{}", markup_observation(event, drawing));
    }
}

fn markup_observation(event: &str, drawing: &Drawing) -> String {
    let has_gesture = drawing.has_gesture();
    // marks() appends the provisional mark, which is not completed history.
    let completed = drawing.marks().count() - usize::from(has_gesture);
    let mut styles = drawing.marks().take(completed).map(|m| match m.style.brush {
        crate::core::Brush::Pen => "Pen",
        crate::core::Brush::Marker => "Marker",
    });
    let first = styles.next().unwrap_or("none");
    let second = styles.next().unwrap_or("none");
    format!("event={event} marks={completed} has_gesture={has_gesture} first={first} second={second}")
}

#[test]
fn passive_markup_observation_excludes_unfinished_mark() {
    let mut drawing = Drawing::default();
    let p = Point { x: 12, y: 34 };
    for (brush, expected) in [(crate::core::Brush::Marker, "marks=1 has_gesture=false first=Marker second=none"), (crate::core::Brush::Pen, "marks=2 has_gesture=false first=Marker second=Pen")] {
        drawing.begin(Button::Primary, Tool::Freehand, Style { brush, ..Style::default() }, p);
        if brush == crate::core::Brush::Marker {
            assert_eq!(markup_observation("probe", &drawing), "event=probe marks=0 has_gesture=true first=none second=none");
        }
        drawing.release(Button::Primary, Point { x: 17, y: 39 });
        assert_eq!(markup_observation("release", &drawing), format!("event=release {expected}"));
    }
}

fn toolbar_action(action: crate::ui::toolbar::Action) {
    use crate::ui::toolbar::{Action, Button as B};
    use crate::core::Brush;
    if !STATE.with_borrow(|s| s.active) { return; }
    match action {
        Action::Activate(b @ (B::Pen | B::Marker | B::Rectangle | B::Ellipse)) => STATE.with_borrow_mut(|s| {
            s.tool = match b { B::Rectangle => Tool::Outline(Outline::Rectangle), B::Ellipse => Tool::Outline(Outline::Ellipse), _ => Tool::Freehand };
            s.style.brush = if b == B::Marker { Brush::Marker } else { Brush::Pen };
            match b {
                B::Marker => observe_markup("select-marker", &s.drawing),
                B::Pen => observe_markup("select-pen", &s.drawing),
                _ => (),
            }
        }),
        Action::Activate(B::Camera) => save_screenshot(|| Ok(true)),
        Action::ToggleDim => {
            let (veil, muted, dim) = STATE.with_borrow(|s| (s.veil,s.veil_muted,s.applied_dim));
            if unsafe { SetLayeredWindowAttributes(veil, 0, if muted { settings::opacity(dim) } else { 0 }, LWA_ALPHA) } != 0 { STATE.with_borrow_mut(|s| s.veil_muted = !muted); }
        }
        _ => (),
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
fn preview_toolbar_dim(dim: u8) {
    let veil = STATE.with_borrow(|s| s.veil);
    if unsafe { SetLayeredWindowAttributes(veil, 0, active_opacity(dim), LWA_ALPHA) } != 0 { update_dim_controls(dim); }
}
fn change_preferred_dim(dim: u8) {
    let (input, applied, saved) =
        STATE.with_borrow(|state| (state.veil, state.applied_dim, state.saved_dim));
    if saved == dim && applied == dim {
        return;
    }
    // SAFETY: The overlay HWND is live and belongs to the current GUI thread.
    if unsafe { SetLayeredWindowAttributes(input, 0, active_opacity(dim), LWA_ALPHA) } == 0 {
        let error = io::Error::last_os_error();
        update_dim_controls(applied);
        show_error(crate::ui::startup_notice::Notice::DimmingUnavailable, &error);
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
        show_error(crate::ui::startup_notice::Notice::DimmingSave, &error);
        return;
    }
    STATE.with_borrow_mut(|state| state.saved_dim = dim);
    update_dim_controls(dim);
}

fn show_gpui_notice(notice: crate::ui::startup_notice::Notice, error: &dyn std::fmt::Display) {
    #[cfg(test)]
    if TEST_ERRORS.with_borrow_mut(|slot| {
        slot.as_mut().is_some_and(|events| {
            events.push(format!("{}: {error}", notice.copy(settings_window::language()).0));
            true
        })
    }) { return; }
    queue_gpui_notice(notice, error, None);
}

fn show_rgb_notice(error: &io::Error, session: isize) {
    show_ink_notice(crate::ui::startup_notice::Notice::RgbDialog, error, session, crate::ui::toolbar::Button::Palette);
}

fn show_ink_notice(notice: crate::ui::startup_notice::Notice, error: &dyn std::fmt::Display, session: isize, anchor: crate::ui::toolbar::Button) {
    queue_gpui_notice(notice, error, Some((session, anchor)));
}

fn queue_gpui_notice(notice: crate::ui::startup_notice::Notice, error: &dyn std::fmt::Display, return_to: Option<(isize, crate::ui::toolbar::Button)>) {
    eprintln!("{}: {error:#}", notice.copy(settings_window::language()).0);
    let source_session = ink_windows::session();
    let over_markup = STATE.with_borrow(|s| s.active);
    if let Some(cx) = UI.with_borrow(Clone::clone) {
        cx.spawn(async move |cx| {
            let current = ink_windows::session();
            if (over_markup && source_session != current) || return_to.is_some_and(|(session, _)| {
                session != current || !ink_windows::markup_has_foreground(None)
            }) {
                return;
            }
            let result = (|| -> gpui::Result<()> {
                let handle = cx.update(|app| open_startup_notice(app, notice, false, over_markup))??;
                let shown = (|| -> gpui::Result<Option<HWND>> {
                    let hwnd = handle.update(cx, |_, window, _| settings_window::hwnd(window))?;
                    if over_markup {
                        show_markup_notice(hwnd.ok_or_else(|| io::Error::other("Missing notice HWND"))?)?;
                    }
                    Ok(hwnd)
                })();
                let hwnd = match shown {
                    Ok(hwnd) => hwnd,
                    Err(error) => {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                        return Err(error);
                    }
                };
                if over_markup && let Some(hwnd) = hwnd {
                    track_markup_notice(cx, handle, hwnd);
                }
                if let Some((session, anchor)) = return_to {
                    let id = gpui::AnyWindowHandle::from(handle).window_id();
                    cx.update(|app| {
                        let subscription = std::rc::Rc::new(RefCell::new(None));
                        let own_subscription = subscription.clone();
                        *subscription.borrow_mut() = Some(app.on_window_closed(move |app| {
                            if app.windows().iter().any(|window| window.window_id() == id) {
                                return;
                            }
                            own_subscription.borrow_mut().take();
                            // Drop the GPUI window before scheduling the native focus handoff.
                            app.defer(move |app| {
                                app.spawn(async move |_| {
                                    ink_windows::restore_ink_focus(session, anchor, hwnd);
                                }).detach();
                            });
                        }));
                    })?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Не удалось показать уведомление GPUI: {error}");
                if let Some((session, anchor)) = return_to {
                    cx.spawn(async move |_| {
                        ink_windows::restore_ink_focus(session, anchor, None);
                    }).detach();
                }
            }
        }).detach();
    }
}

fn update_contrast(cx: &mut gpui::App) {
    if let Some(colors) = panel_theme::contrast() {
        cx.set_global(colors);
    } else if cx.try_global::<crate::ui::contrast::Contrast>().is_some() {
        cx.remove_global::<crate::ui::contrast::Contrast>();
    }
    cx.refresh_windows();
}

fn update_ink_theme(light: Option<bool>) {
    STATE.with_borrow_mut(|state| {
        if let Some(light) = light {
            state.light_apps = light;
        }
    });
    refresh_ink_color();
}

fn finish_eyedropper_sample(session: isize, sampled: io::Result<u32>) {
    if session != ink_windows::session() || !STATE.with_borrow(|s| s.active) {
        return;
    }
    match sampled {
        Ok(rgb) => {
            let [b, g, r, _] = rgb.to_le_bytes();
            select_ink(InkSelection::Custom([r, g, b]));
        }
        Err(_) if PICK_CHECK.get() => PICK_FAILED.set(true),
        Err(error) => show_ink_notice(
            crate::ui::startup_notice::Notice::PickColor,
            &error,
            session,
            crate::ui::toolbar::Button::Palette,
        ),
    }
}

fn select_ink(selection: InkSelection) {
    STATE.with_borrow_mut(|state| state.ink_selection = selection);
    refresh_ink_color();
}

fn refresh_ink_color() {
    STATE.with_borrow_mut(|state| state.style.rgb = state.ink_selection.rgb(state.light_apps));
    ink_windows::refresh_toolbar();
}

fn update_dim_controls(dim: u8) {
    STATE.with_borrow_mut(|state| state.applied_dim = dim);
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
                (0, 0, crate::ui::toolbar::TOOLBAR_WIDTH, crate::ui::toolbar::TOOLBAR_HEIGHT),
            )?;
            let tip = OwnedWindow::new(
                instance,
                passive | WS_EX_TRANSPARENT,
                panel.0,
                false,
                (0, 0, TIP_WIDTH, TIP_HEIGHT),
            )?;
            // The native panel is now a hidden positioning anchor; controls live in GPUI.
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

    fn layout_current_screen(&self) -> io::Result<u32> {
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
            let dpi = tip_dpi as u32;
            let row = toolbar_rect(toolbar_work_area(&info), dpi)?;
            let (panel_left, panel_top) = (row.left, row.top);
            let (panel_width, panel_height) = (row.right - row.left, row.bottom - row.top);
            // GPUI lays out its buttons; only position the native anchor below.
            let tip_top = (panel_top - top + 4 + panel_height).min(height - tip_height);
            for (hwnd, x, y, w, h) in [
                (STATE.with_borrow(|s| s.input), left, top, width, height),
                (self.veil.0, left, top, width, height),
                (self.marks.0, left, top, width, height),
                (
                    self.panel.0,
                    panel_left,
                    panel_top,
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
            Ok(dpi)
        }
    }

    fn toggle(&self) {
        self.toggle_with(
            || self.layout_current_screen(), canvas_window::refresh,
            |dpi| ink_windows::show(self.panel.0, dpi),
        );
    }

    fn toggle_with(
        &self,
        layout: impl FnOnce() -> io::Result<u32>,
        refresh: impl FnOnce() -> gpui::Result<()>,
        show_toolbar: impl FnOnce(u32) -> gpui::Result<()>,
    ) {
        // Native show/hide operations can dispatch messages synchronously. A nested
        // toggle must not start a new session while this one is being retired.
        if MARKUP_RETIRING.get() || MARKUP_TRANSITION.replace(true) { return; }
        struct Transition;
        impl Drop for Transition {
            fn drop(&mut self) { MARKUP_TRANSITION.set(false); }
        }
        let _transition = Transition;
        if STATE.with_borrow(|state| state.active) {
            self.hide();
            return;
        }
        if let Err(error) = restore_saved_veil(self.veil.0) {
            show_error(crate::ui::startup_notice::Notice::MarkupOpen, &error);
            return;
        }
        let canvas = match canvas_window::create() {
            Ok(h) => h,
            Err(error) => { show_gpui_notice(crate::ui::startup_notice::Notice::InkControlsOpen, &error); return; }
        };
        STATE.with_borrow_mut(|s| s.input = canvas);
        let dpi = match layout() {
            Ok(dpi) => dpi,
            Err(error) => {
                self.hide();
                show_error(crate::ui::startup_notice::Notice::MarkupOpen, &error);
                return;
            }
        };
        if let Err(error) = refresh() {
            self.hide();
            show_gpui_notice(crate::ui::startup_notice::Notice::InkControlsOpen, &error);
            return;
        }
        STATE.with_borrow_mut(|state| state.active = true);
        for (hwnd, layer) in [
            (self.veil.0, "вуаль"),
            (canvas, "разметка"),
            // Never reveal the native toolbar anchor.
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
                eprintln!("Could not show overlay layer {layer}: {error}");
                show_error(crate::ui::startup_notice::Notice::MarkupOpen, &error);
                return;
            }
        }
        complete_markup_open(
            || show_toolbar(dpi),
            || self.hide(),
            show_gpui_notice,
            || self.finish_open(canvas),
        );
    }

    fn finish_open(&self, canvas: HWND) {
        let prefs = STATE.with_borrow(|state| state.preferences);
        // SAFETY: The overlay and preferences HWNDs belong to the main GUI thread.
        unsafe {
            // Preferences may have been opened from the tray before entering annotation.
            if !prefs.is_null() && IsWindowVisible(prefs) != 0 {
                if let Err(error) = settings_window::set_above_overlay(prefs, true) {
                    self.hide();
                    show_gpui_notice(crate::ui::startup_notice::Notice::SettingsOpen, &error);
                    return;
                }
            } else if SetForegroundWindow(canvas) == 0 {
                show_focus_hint();
            }
        }
        capture_privacy::refresh_tray_for_markup_mode();
        // GPUI owns toolbar hover feedback.
    }

    fn hide(&self) {
        // SAFETY: All HWNDs are live and on this GUI thread.
        let input = STATE.with_borrow(|s| s.input);
        unsafe { hide_overlay(input, self.marks.0, self.panel.0, self.tip.0) };
    }
}

/// Complete the opening after the overlay layers become visible. The toolbar
/// must succeed before the caller restores focus or publishes the active tray state.
fn complete_markup_open(
    show_toolbar: impl FnOnce() -> gpui::Result<()>,
    hide_overlay: impl FnOnce(),
    notify: impl FnOnce(crate::ui::startup_notice::Notice, &dyn std::fmt::Display),
    finish_open: impl FnOnce(),
) {
    match show_toolbar() {
        Ok(()) => finish_open(),
        Err(error) => {
            hide_overlay();
            notify(crate::ui::startup_notice::Notice::InkControlsOpen, &error);
        }
    }
}

#[test]
fn toolbar_show_failure_hides_before_notice_and_allows_retry() {
    use crate::ui::startup_notice::Notice;
    use std::cell::Cell;

    let calls = RefCell::new(Vec::new());
    let layers_visible = Cell::new(false);
    for succeeds in [false, true] {
        assert!(!layers_visible.replace(true)); // Layers have just been shown.
        complete_markup_open(
            || {
                assert!(layers_visible.get());
                calls.borrow_mut().push("show toolbar");
                if succeeds {
                    Ok(())
                } else {
                    Err(io::Error::other("injected toolbar failure").into())
                }
            },
            || {
                assert!(layers_visible.replace(false));
                calls.borrow_mut().push("hide markup");
            },
            |notice, error| {
                assert!(!layers_visible.get());
                assert!(matches!(notice, Notice::InkControlsOpen));
                assert_eq!(error.to_string(), "injected toolbar failure");
                calls.borrow_mut().push("notify");
            },
            || {
                assert!(layers_visible.get());
                calls.borrow_mut().push("finish opening");
            },
        );
        assert_eq!(layers_visible.get(), succeeds);
    }
    assert_eq!(
        calls.into_inner(),
        ["show toolbar", "hide markup", "notify", "show toolbar", "finish opening"],
    );
}

fn show_focus_hint() {
    let Some(cx) = UI.with_borrow(Clone::clone) else { return };
    let session = ink_windows::session();
    cx.spawn(async move |cx| {
        if let Err(error) = ink_windows::show_focus_hint(cx, session) {
            eprintln!("Markup focus hint: {error}");
        }
    }).detach();
}

fn retire_markup_state(state: &mut State, owns_input: bool) -> Option<usize> {
    state.active = false;
    state.picking = false;
    state.modal_escape = false;
    state.screenshot_busy = false;
    state.close_after_screenshot_busy = false;
    state.close_after_color_dialog = false;
    state.drawing = Drawing::default();
    state.pending_frame = None;
    if owns_input { state.input = null_mut(); }
    state.retry_timer.take()
}

#[test]
fn retiring_markup_discards_live_completed_and_redoable_marks_and_cached_frame() {
    STATE.with_borrow_mut(|s| {
        let a = Point { x: 8, y: 12 };
        let b = Point { x: 31, y: 50 };
        s.active = true;
        for tool in [Tool::Freehand, Tool::Outline(Outline::Rectangle)] {
            assert!(s.drawing.begin(Button::Primary, tool, s.style, a));
            assert_eq!(s.drawing.release(Button::Primary, b), Some(true));
        }
        assert!(s.drawing.undo());
        assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, b));
        s.pending_frame = Some(png_frame::sample());
        s.retry_timer = Some(44);
        s.close_after_screenshot_busy = true;
        assert_eq!(retire_markup_state(s, true), Some(44));
        assert!(!s.active && !s.close_after_screenshot_busy && s.pending_frame.is_none() && s.retry_timer.is_none());
        s.active = true;
        assert!(!s.drawing.has_gesture() && s.drawing.marks().next().is_none());
        assert!(!s.drawing.undo() && !s.drawing.redo_completed());
        assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, b));
        assert_eq!(s.drawing.release(Button::Primary, a), Some(true));
        assert_eq!(s.drawing.marks().count(), 1);
        assert!(s.drawing.undo() && s.drawing.marks().next().is_none());
        assert_eq!(retire_markup_state(s, true), None);
    });
}

unsafe fn hide_overlay(input: HWND, marks: HWND, panel: HWND, tip: HWND) {
    if MARKUP_RETIRING.replace(true) { return; }
    struct Retiring;
    impl Drop for Retiring {
        fn drop(&mut self) { MARKUP_RETIRING.set(false); }
    }
    let _retiring = Retiring;
    let retry = STATE.with_borrow_mut(|state| retire_markup_state(state, canvas_window::owns(input)));
    ink_windows::end_session(panel);
    remove_markup_notices();
    capture_privacy::refresh_tray_for_markup_mode();
    // SAFETY: All HWNDs are live; no State borrow crosses Win32 calls.
    unsafe {
        if !input.is_null() && GetCapture() == input {
            ReleaseCapture();
        }
        if let Some(id) = retry {
            KillTimer(marks, id);
        }
        let veil = STATE.with_borrow(|s| s.veil);
        for hwnd in [input, tip, panel, marks, veil] {
            if !hwnd.is_null() { ShowWindow(hwnd, SW_HIDE); }
        }
        canvas_window::shutdown();
        let prefs = STATE.with_borrow(|state| state.preferences);
        if !prefs.is_null() {
            let _ = settings_window::set_above_overlay(prefs, false);
        }
        if let Err(error) = restore_saved_veil(veil) {
            show_error(crate::ui::startup_notice::Notice::DimmingUnavailable, &error);
        }
    }
}

// Defer a separate close request while the screenshot dialog owns input.
unsafe fn request_overlay_close(input: HWND) -> bool {
    let dialog = STATE.with_borrow_mut(|state| {
        if state.screenshot_busy {
            state.close_after_screenshot_busy = true;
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

fn fresh_history_press(msg: &MSG, foreground: HWND, focus: HWND) -> bool {
    msg.lParam & (1 << 30) == 0 && msg.hwnd == foreground && msg.hwnd == focus
}

#[test]
fn toolbar_history_requires_a_fresh_press_in_the_focused_window() {
    let toolbar = 1usize as HWND;
    let other = 2usize as HWND;
    let mut msg = MSG { hwnd: toolbar, lParam: 1, ..Default::default() };
    assert!(fresh_history_press(&msg, toolbar, toolbar));
    assert!(!fresh_history_press(&msg, other, toolbar));
    assert!(!fresh_history_press(&msg, toolbar, other));
    msg.lParam |= 1 << 30;
    assert!(!fresh_history_press(&msg, toolbar, toolbar));
}

fn control_only() -> bool {
    // SAFETY: GetKeyState reads the current GUI thread's message queue.
    let down = |key| unsafe { GetKeyState(i32::from(key)) < 0 };
    down(VK_CONTROL) && ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(down)
}

unsafe fn canvas_history_key(msg: &MSG, input: HWND, marks: HWND) -> bool {
    if msg.hwnd != input || msg.message != WM_KEYDOWN {
        return false;
    }
    // SAFETY: These windows are owned by this GUI thread. Read modifiers from its message queue.
    unsafe {
        let (active, gesture) = STATE.with_borrow(|s| {
            (
                s.active && !s.screenshot_busy && s.color_dialog.is_null(),
                s.drawing.has_gesture(),
            )
        });
        let Some(command) = canvas_history_command(
            msg,
            input,
            GetFocus(),
            control_only(),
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
        active,
        screenshot_busy,
        taskbar_created,
    ) = STATE.with_borrow(|s| {
        (
            s.input,
            s.marks,
            s.panel,
            s.tip,
            s.host,
            s.active,
            s.screenshot_busy,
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
                    show_gpui_notice(crate::ui::startup_notice::Notice::TrayRestore, &error);
                }
                0
            }
            tray::CALLBACK
                if hwnd == host && !screenshot_busy
                    && !settings_window::picker_open()
                    && STATE.with_borrow(|s| s.color_dialog.is_null()) =>
            {
                if tray::opens_settings(l as WPARAM) {
                    if let Some(mut cx) = UI.with_borrow(Clone::clone) {
                        // Activating Settings also dismisses the tray popup via its focus-loss handler.
                        if let Err(error) = settings_window::show(&mut cx) {
                            show_gpui_notice(crate::ui::startup_notice::Notice::SettingsOpen, &error);
                        }
                    }
                } else if let Some(anchor) = tray::anchor(host, l as WPARAM, w) {
                    if let Some(mut cx) = UI.with_borrow(Clone::clone) {
                        if let Err(error) = tray_window::show(&mut cx, anchor) {
                            tray_window::restore_focus();
                            show_gpui_notice(
                                crate::ui::startup_notice::Notice::TrayOpen,
                                &error,
                            );
                        }
                    }
                }
                0
            }
            tray_window::AUTOMATION_FOCUS if hwnd == host => {
                tray_window::automation_focus_changed(l);
                0
            }
            ink_windows::BUTTON if hwnd == host => {
                ink_windows::button(w, l);
                0
            }
            ink_windows::BUTTONS_INVOKE if hwnd == host => {
                ink_windows::dispatch_button_request(w, l);
                0
            }
            ink_windows::BUTTONS_FOCUS if hwnd == host => {
                ink_windows::buttons_focus_changed(w as HWND, l);
                0
            }
            ink_windows::AUTOMATION_FOCUS if hwnd == host => {
                ink_windows::automation_focus_changed(w, l);
                0
            }
            ink_windows::RESET_EXPANDED if hwnd == host => {
                ink_windows::reset_expanded(w, l);
                0
            }
            ink_windows::OPEN_RGB_DIALOG if hwnd == host => {
                ink_windows::open_rgb_dialog(w, l);
                0
            }
            settings_window::AUTOMATION_FOCUS_CHANGED if hwnd == host => {
                settings_window::automation_focus_changed(l);
                0
            }
            settings_window::AUTOMATION_ACTION if hwnd == host => {
                if let Some(mut cx) = UI.with_borrow(Clone::clone) {
                    settings_window::automation_action(&mut cx, w, l);
                }
                0
            }
            settings_window::SELECT_FOLDER if hwnd == host => {
                if let Some(mut cx) = UI.with_borrow(Clone::clone) {
                    settings_window::folder_command(&mut cx, w, l);
                }
                0
            }
            settings_window::HIDE_SETTINGS if hwnd == host => {
                settings_window::close(l);
                0
            }
            REFRESH_SETTINGS if hwnd == host => {
                if let Some(mut cx) = UI.with_borrow(Clone::clone) {
                    settings_window::refresh(&mut cx);
                }
                0
            }
            uninstall::REQUEST if hwnd == host && !host.is_null() => {
                uninstall::request(w, l, || {
                    if active {
                        hide_overlay(input, marks, panel, tip);
                    }
                    // A queued hotkey must not open another canvas before WM_QUIT.
                    MARKUP_RETIRING.set(true);
                    PostQuitMessage(0);
                })
            }
            WM_CLOSE if hwnd == host => {
                if active {
                    hide_overlay(input, marks, panel, tip);
                }
                PostQuitMessage(0);
                0
            }
            WM_PAINT if STATE.with_borrow(|s| hwnd == s.veil) => {
                paint::window(hwnd, true);
                0
            }
            WM_PAINT if hwnd == input || hwnd == marks || hwnd == panel || hwnd == tip => {
                paint::window(hwnd, hwnd == input);
                if hwnd == marks && active && !canvas_window::owns(input)
                    && STATE.with_borrow(|s| s.retry_timer.is_none())
                {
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
                if settings_window::picker_open() {
                    return 0;
                }
                if screenshot_busy || STATE.with_borrow(|s| !s.color_dialog.is_null()) {
                    if active { request_overlay_close(input); }
                } else if let Some(windows) = RUNTIME.with_borrow(|r| r.as_ref().map(|r| r.windows.clone())) {
                    windows.toggle();
                }
                0
            }
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
                if active && !screenshot_busy && hwnd == input && w == VK_SHIFT as usize =>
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
            WM_KILLFOCUS if active && hwnd == input && STATE.with_borrow(|s| s.picking) => {
                STATE.with_borrow_mut(|s| s.picking = false);
                ink_windows::hide_picker_hint();
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KEYDOWN
                if active
                    && hwnd == input
                    && w == VK_ESCAPE as usize
                    && STATE.with_borrow(|s| s.picking) =>
            {
                STATE.with_borrow_mut(|s| s.picking = false);
                ink_windows::hide_picker_hint();
                0
            }
            WM_LBUTTONDOWN if active && hwnd == input && STATE.with_borrow(|s| s.picking) => {
                let ink_session = ink_windows::session();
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
                        ink_windows::buttons_hwnd(),
                        ink_windows::fading_hwnd(),
                        ink_windows::picker_hint_hwnd(),
                        ink_windows::draft_error_hwnd(),
                    ]
                });
                ink_windows::hide_picker_hint();
                if ink_session != ink_windows::session() || !STATE.with_borrow(|s| s.active) {
                    return 0;
                }
                let p = point(l);
                let mut screen = POINT { x: p.x, y: p.y };
                let sampled = if ClientToScreen(input, &mut screen) == 0 {
                    Err(io::Error::last_os_error())
                } else {
                    eyedropper::sample(screen, &layers)
                };
                finish_eyedropper_sample(ink_session, sampled);
                0
            }
            WM_KEYDOWN if active && hwnd == input && w == VK_ESCAPE as usize => {
                exit_markup_after_save(hwnd, ink_windows::session(), save_before_escape);
                0
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE
                if !panel.is_null() && hwnd == host =>
            {
                update_ink_theme(ink_color::apps_use_light_theme());
                let reflow = (msg == WM_SETTINGCHANGE && active).then(ink_windows::session);
                if let Some(cx) = UI.with_borrow(Clone::clone) {
                    cx.spawn(async move |cx| {
                        let _ = cx.update(update_contrast);
                        if let Some(session) = reflow {
                            if let Err(error) = reflow_toolbar_work_area(session) {
                                eprintln!("Could not reflow markup toolbar: {error}");
                            }
                        }
                    }).detach();
                }
                0
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN if active && !screenshot_busy && hwnd == input => {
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
            WM_MOUSEMOVE if active && !screenshot_busy && hwnd == input => {
                let equal_sides = w & MOUSE_SHIFT != 0;
                if STATE.with_borrow_mut(|s| s.drawing.drag_with_aspect(point(l), equal_sides)) {
                    InvalidateRect(marks, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP | WM_RBUTTONUP if active && !screenshot_busy && hwnd == input => {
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

fn save_screenshot(retire_source: impl FnOnce() -> io::Result<bool>) {
    use crate::ui::startup_notice::Notice;
    use crate::ui::toolbar::Button::Camera;
    use screenshot::Failure;

    if settings_window::picker_open() { return; }
    let session = ink_windows::session();
    let Some((input, veil, privacy)) = STATE.with_borrow_mut(|s| {
        if !s.active || s.screenshot_busy || s.picking || !s.color_dialog.is_null() { return None; }
        s.screenshot_busy = true;
        Some((s.input, s.veil, s.capture_privacy.setting_state()))
    }) else { return };

    let current = || session == ink_windows::session() && STATE.with_borrow(|s| s.active && s.input == input);
    let result = screenshot::save(
        || {
            let (include_controls, uncertain) = privacy;
            if include_controls && uncertain {
                return Err(io::Error::other("Не подтверждена видимость элементов в снимке"));
            }
            draft_capture::screenshot(input, veil, include_controls)
        },
        retire_source,
        || {
            if !current() { return Ok(None); }
            let owner = ink_windows::buttons_hwnd();
            if owner.is_null() { return Err(io::Error::other("Панель разметки недоступна")); }
            ink_windows::hide_focus_hint();
            let initial = settings::load_screenshot_folder().unwrap_or_else(|error| {
                eprintln!("Не удалось прочитать папку снимков: {error}");
                None
            });
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default().as_millis();
            // SAFETY: Both windows belong to this GUI thread. The native dialog
            // disables its toolbar owner; separately disable the drawing surface.
            let was_enabled = unsafe { IsWindowEnabled(input) != 0 };
            if was_enabled { unsafe { EnableWindow(input, 0) }; }
            let chosen = folder_picker::pick_screenshot_path(owner, initial.as_deref(), &format!("Highlight-{stamp}.png"));
            if current() && was_enabled { unsafe { EnableWindow(input, 1) }; }
            if current() { chosen } else { Ok(None) }
        },
        screenshot::write_png,
        settings::store_screenshot_folder,
    );
    if !finish_screenshot(session) { return; }

    match result {
        Ok(()) => ink_windows::restore_ink_focus(session, Camera, None),
        Err(failure) => {
            let (notice, error) = match failure {
                Failure::Capture(error) => (Notice::ScreenshotCapture, error),
                Failure::Dialog(error) => (Notice::ScreenshotDialog, error),
                Failure::Save(error) => (Notice::ScreenshotSave, error),
                Failure::Remember(error) => (Notice::ScreenshotFolder, error),
            };
            show_ink_notice(notice, &error, session, Camera);
        }
    }
}

fn resolve_screenshot(s: &mut State) -> Option<(HWND, bool)> {
    if !std::mem::take(&mut s.screenshot_busy) { return None; }
    let close = std::mem::take(&mut s.close_after_screenshot_busy);
    s.active.then_some((s.input, close))
}

#[test]
fn screenshot_resolves_once_and_only_honors_a_separate_close() {
    for pending in [false, true] {
        STATE.with_borrow_mut(|s| {
            s.active = true;
            s.screenshot_busy = true;
            s.close_after_screenshot_busy = pending;
            assert_eq!(resolve_screenshot(s), Some((s.input, pending)));
            assert_eq!(resolve_screenshot(s), None);
            assert!(!s.close_after_screenshot_busy);
        });
    }
    STATE.with_borrow_mut(|s| s.active = false);
}

#[test]
fn screenshot_busy_blocks_canvas_escape_and_ignores_a_stale_completion() {
    let session = ink_windows::session();
    let input = STATE.with_borrow_mut(|s| {
        s.active = true;
        s.screenshot_busy = true;
        s.input
    });
    exit_markup_after_save(input, session, |_| panic!("modal Escape must not save a draft"));
    assert!(!finish_screenshot(session.wrapping_sub(1)));
    assert!(STATE.with_borrow(|s| s.active && s.screenshot_busy));
    assert!(finish_screenshot(session));
    assert!(STATE.with_borrow(|s| s.active && !s.screenshot_busy));
    assert!(!finish_screenshot(session));
    STATE.with_borrow_mut(|s| s.active = false);
}

fn finish_screenshot(session: isize) -> bool {
    if session != ink_windows::session() { return false; }
    let next = STATE.with_borrow_mut(resolve_screenshot);
    match next {
        Some((input, true)) => {
            // SAFETY: The current session still owns this canvas.
            unsafe { request_overlay_close(input); }
            false
        }
        Some((_, false)) => true,
        None => false,
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn eyedropper_completion_requires_the_original_active_session() {
        let session = ink_windows::session();
        let original = STATE.with_borrow_mut(|state| {
            let original = (state.active, state.ink_selection, state.style.rgb);
            state.active = true;
            state.ink_selection = InkSelection::Automatic;
            original
        });
        let check_before = PICK_CHECK.replace(true);
        let failed_before = PICK_FAILED.replace(false);
        finish_eyedropper_sample(session.wrapping_sub(1), Ok(0x0012_3456));
        finish_eyedropper_sample(session.wrapping_sub(1), Err(io::Error::other("stale sample")));
        let stale = STATE.with_borrow(|state| state.ink_selection);
        let stale_reported = PICK_FAILED.get();
        STATE.with_borrow_mut(|state| state.active = false);
        finish_eyedropper_sample(session, Ok(0x0012_3456));
        let inactive = STATE.with_borrow(|state| state.ink_selection);
        STATE.with_borrow_mut(|state| state.active = true);
        finish_eyedropper_sample(session, Ok(0x0012_3456));
        let accepted = STATE.with_borrow_mut(|state| {
            let accepted = (state.ink_selection, state.style.rgb);
            (state.active, state.ink_selection, state.style.rgb) = original;
            accepted
        });
        PICK_FAILED.set(failed_before);
        PICK_CHECK.set(check_before);
        assert_eq!(stale, InkSelection::Automatic);
        assert!(!stale_reported);
        assert_eq!(inactive, InkSelection::Automatic);
        assert_eq!(accepted, (InkSelection::Custom([0x12, 0x34, 0x56]), [0x12, 0x34, 0x56]));
    }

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
    fn draft_capture_failure_preserves_drawing_and_allows_retry_in_memory() {
        let folder = std::path::PathBuf::from("unused-in-memory-draft-folder");
        let point = Point { x: 1, y: 0 };
        STATE.with_borrow_mut(|s| {
            s.draft_folder = Some(folder.clone());
            s.drawing = Drawing::default();
            s.pending_frame = None;
            assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, point));
            assert_eq!(s.drawing.release(Button::Primary, point), Some(false));
        });
        let original: Vec<_> = STATE.with_borrow(|s| s.drawing.marks().cloned().collect());
        assert_eq!(original.len(), 1);
        let error = attempt_draft(
            || Err(io::Error::other("simulated compositor failure")),
            |_, _| panic!("capture failure must not reach storage"),
        ).unwrap_err();
        assert_eq!(error.to_string(), "simulated compositor failure");
        STATE.with_borrow(|s| {
            assert!(s.pending_frame.is_none());
            assert!(s.drawing.marks().eq(&original));
        });
        let frame = || paint::Frame { width: 1, height: 1, pixels: vec![0x123456] };
        let error = attempt_draft(
            || Ok(frame()),
            |_, _| Err(io::Error::other("simulated storage failure")),
        ).unwrap_err();
        assert_eq!(error.to_string(), "simulated storage failure");
        attempt_draft(|| panic!("retry must not recapture a valid frame"), |path, cached| {
            assert_eq!(path, folder.as_path());
            assert_eq!((cached.width, cached.height, cached.pixels.as_slice()), (1, 1, &[0x123456][..]));
            Ok(())
        }).unwrap();
        STATE.with_borrow_mut(|s| {
            assert!(s.pending_frame.is_none());
            assert!(s.drawing.marks().eq(&original));
            s.draft_folder = None;
            s.drawing = Drawing::default();
        });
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
        assert!(errors[0].contains("(Other)"));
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
        assert_eq!(files[0].extension().unwrap(), "png");
        png_frame::assert_frame(&bytes, 2, 1, &pixels);
        STATE.with_borrow_mut(|s| {
            s.draft_folder = None;
            s.drawing = Drawing::default();
        });
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn startup_keyboard_hook_is_thread_local_and_preserves_unrelated_messages() {
        // Uses only this test thread's message queue: no HWND, global shortcut,
        // system input, tray registration, or access to the interactive desktop.
        unsafe {
            let mut msg: MSG = zeroed();
            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            let hook = KeyboardHook::install().expect("install WH_GETMESSAGE on our own thread");
            let probe = WM_APP + 177;
            let thread = windows_sys::Win32::System::Threading::GetCurrentThreadId();
            assert_ne!(PostThreadMessageW(thread, probe, 17, 23), 0);
            assert_ne!(PeekMessageW(&mut msg, null_mut(), probe, probe, PM_REMOVE), 0);
            assert_eq!((msg.message, msg.wParam, msg.lParam), (probe, 17, 23));
            drop(hook);
        }
    }

    // Run alone: other Win32 fixtures register the same application class.
    #[test]
    #[ignore = "isolated startup check; creates only hidden native windows"]
    fn startup_native_layers_remain_hidden() {
        let _class_guard = RECOVERY_CLASS.lock().unwrap_or_else(|err| err.into_inner());
        unsafe {
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS,
                hCursor: LoadCursorW(null_mut(), IDC_CROSS), ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0, "{}", io::Error::last_os_error());
            let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0)).unwrap();
            let layers = Windows::create(instance, settings::DEFAULT).unwrap();
            for hwnd in [host.0, layers.input.0, layers.veil.0, layers.marks.0, layers.panel.0, layers.tip.0] {
                assert_eq!(IsWindowVisible(hwnd), 0);
            }
            drop(layers);
            drop(host);
            assert_ne!(UnregisterClassW(CLASS, instance), 0);
        }
    }

    // Each test creates and destroys its own native window class and HWNDs.
    static RECOVERY_CLASS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn veil_recovers_saved_dim_without_native_controls() {
        let _class_guard = RECOVERY_CLASS.lock().unwrap_or_else(|err| err.into_inner());
        // SAFETY: The fixture owns all HWNDs and keeps them hidden throughout.
        unsafe {
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(window_proc),
                lpszClassName: CLASS,
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0, "{}", io::Error::last_os_error());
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
                assert!(GetWindow(windows.panel.0, GW_CHILD).is_null(), "native anchor must not contain controls");
                assert_eq!(IsWindowVisible(windows.veil.0), 0);
            };
            assert!(restore_saved_veil(null_mut()).is_err());
            check_restore(true, 0);
            restore_saved_veil(windows.veil.0).unwrap();
            check_restore(false, settings::opacity(30));
            STATE.with_borrow_mut(|s| s.saved_dim = saved_before);
            restore_saved_veil(windows.veil.0).unwrap();
            // The GPUI slider's Preview changes the overlay without persisting.
            preview_toolbar_dim(27);
            let mut alpha = 0;
            assert_ne!(GetLayeredWindowAttributes(windows.veil.0, null_mut(), &mut alpha, null_mut()), 0);
            assert_eq!(alpha, settings::opacity(27));
            STATE.with_borrow(|s| assert_eq!((s.applied_dim, s.saved_dim), (27, saved_before)));

            // The GPUI Save route rejects a failed Win32 apply before persistence.
            // Even if that route regresses, the running EXE cannot be used as a settings directory.
            let blocked_settings = std::env::current_exe().unwrap();
            assert!(blocked_settings.is_file());
            let previous_settings = settings::TEST_DIR.replace(Some(blocked_settings));
            TEST_ERRORS.replace(Some(Vec::new()));
            STATE.with_borrow_mut(|s| s.veil = null_mut());
            preview_toolbar_dim(31);
            change_preferred_dim(31);
            STATE.with_borrow_mut(|s| {
                assert_eq!((s.applied_dim, s.saved_dim), (27, saved_before));
                s.veil = windows.veil.0;
            });
            // With a live veil, a rejected save must restore the previously saved alpha.
            change_preferred_dim(31);
            settings::TEST_DIR.replace(previous_settings);
            let errors = TEST_ERRORS.take().unwrap();
            use crate::ui::startup_notice::Notice;
            let language = settings_window::language();
            assert_eq!(errors.len(), 2);
            assert!(errors[0].starts_with(Notice::DimmingUnavailable.copy(language).0));
            assert!(errors[1].starts_with(Notice::DimmingSave.copy(language).0));
            assert_ne!(GetLayeredWindowAttributes(windows.veil.0, null_mut(), &mut alpha, null_mut()), 0);
            assert_eq!(alpha, settings::opacity(saved_before));
            STATE.with_borrow(|s| assert_eq!((s.applied_dim, s.saved_dim, s.veil_muted), (saved_before, saved_before, false)));
            drop(windows);
            assert_ne!(UnregisterClassW(CLASS, instance), 0);
        }
    }

    #[test]
    fn overlay_recovers_from_native_upload_failures_and_preserves_history() {
        let _class_guard = RECOVERY_CLASS.lock().unwrap_or_else(|err| err.into_inner());
        // SAFETY: Messages and appearance changes address only owned fixture HWNDs.
        unsafe {
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(window_proc),
                lpszClassName: CLASS,
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0, "{}", io::Error::last_os_error());
            let windows = Windows::create(instance, settings::DEFAULT).unwrap();
            let failure = || Err(io::Error::other("injected Win32 failure"));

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
            // Drive modal completion and request deferral on fixture HWNDs,
            // without opening the native save dialog.
            let session = ink_windows::session();
            STATE.with_borrow_mut(|s| s.screenshot_busy = true);
            assert!(finish_screenshot(session));
            assert!(STATE.with_borrow(|s| s.active && !s.screenshot_busy));
            STATE.with_borrow_mut(|s| s.screenshot_busy = true);
            assert!(request_overlay_close(input));
            assert!(STATE.with_borrow(|s| s.active));
            assert!(!finish_screenshot(session));
            assert!(!STATE.with_borrow(|s| s.active || s.screenshot_busy));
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
            for message in [WM_SETTINGCHANGE, WM_THEMECHANGED, WM_SYSCOLORCHANGE] {
                SendMessageW(host.0, message, 0, 0);
                assert_eq!(STATE.with_borrow(|s| s.style.rgb), manual);
            }
            select_ink(InkSelection::Automatic);

            // Settings lifecycle now runs through the GPUI surface, not this native fixture.
            SendMessageW(input, WM_KEYDOWN, VK_ESCAPE as usize, 0);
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

            drop(host);
            drop(windows);
            assert_ne!(UnregisterClassW(CLASS, instance), 0);
        }
    }
}
