//! Windows services and lifecycle for the GPUI settings window.
use std::{cell::{Cell, RefCell}, io, ptr::null_mut, sync::{Arc, Mutex}};

use gpui::{
    App, AppContext, AsyncApp, Bounds, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    Globalization::GetUserDefaultUILanguage,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus}, WindowsAndMessaging::*},
};

use super::{STATE, drafts, folder_picker, settings};
use crate::ui::settings::{DraftFolder, DraftTile, FolderCommand, SettingsCommand, Language, Settings};
thread_local! { static REQUEST: RefCell<Option<(isize, SettingsCommand)>> = const { RefCell::new(None) }; }

pub(super) const SELECT_FOLDER: u32 = WM_APP + 3;
pub(super) const HIDE_SETTINGS: u32 = WM_APP + 6;
pub(super) const AUTOMATION_ACTION: u32 = WM_APP + 10;
pub(super) const AUTOMATION_FOCUS_CHANGED: u32 = WM_APP + 11;

type AutomationSnapshot = Arc<Mutex<Option<super::uia_tree::SettingsButtons>>>;

thread_local! {
    static BUTTONS: RefCell<Option<AutomationSnapshot>> = const { RefCell::new(None) };
    static VIEW: Cell<Option<WindowHandle<Settings>>> = const { Cell::new(None) };
    static PICKING: Cell<bool> = const { Cell::new(false) };
    static VISIBILITY_GENERATION: Cell<isize> = const { Cell::new(0) };
    static PENDING_AUTOMATION_FOCUS: Cell<Option<isize>> = const { Cell::new(None) };
}

pub(super) fn language() -> Language {
    // SAFETY: This query has no arguments or mutable state owned by the caller.
    language_from_ui_langid(unsafe { GetUserDefaultUILanguage() })
}

fn language_from_ui_langid(langid: u16) -> Language {
    // PRIMARYLANGID: the low ten bits identify the language, not the keyboard layout.
    Language(langid & 0x03ff == 0x19)
}

#[cfg(test)]
#[test]
fn language_uses_ui_langid_with_english_fallback() {
    for (langid, expected) in [
        (0x0419, "RU"), // ru-RU
        (0x0819, "RU"), // Russian with a different sublanguage
        (0x0409, "EN"), // en-US
        (0x0407, "EN"), // de-DE, unsupported
        (0, "EN"),      // neutral or unspecified
    ] {
        assert_eq!(language_from_ui_langid(langid).text("RU", "EN"), expected);
    }
}

fn snapshot() -> DraftFolder {
    let (path, error) = STATE.with_borrow(|s| (s.draft_folder.clone(), s.draft_folder_read_error));
    if let Some(error) = error {
        return DraftFolder::SettingUnreadable(error);
    }
    let Some(path) = path else {
        return DraftFolder::Disabled;
    };
    match settings::settings_dir().and_then(|state| drafts::gallery(&state, &path)) {
        Ok(files) => DraftFolder::Available(path, files.into_iter().map(|f| DraftTile { path: f.path, image: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Bmp, f.thumbnail_bmp)) }).collect()),
        Err(error) => DraftFolder::Unavailable(path, error.kind()),
    }
}

pub(super) fn hwnd(window: &Window) -> Option<HWND> {
    // GPUI also has an inherent window_handle() for its logical window ID.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

pub(super) fn automation_client_size(window: &Window) -> Option<[f64; 2]> {
    let hwnd = hwnd(window)?;
    let mut rect = windows_sys::Win32::Foundation::RECT::default();
    // SAFETY: The paint callback runs on the owner thread; rect is writable.
    (unsafe { GetClientRect(hwnd, &mut rect) } != 0)
        .then(|| [f64::from(rect.right), f64::from(rect.bottom)])
}

pub(super) fn create(cx: &mut App) -> gpui::Result<()> {
    // GPUI 0.2.2 posts WM_QUIT when its last platform window is destroyed.
    // Keep a never-shown empty root, not a previously presented Settings surface.
    let bounds = Bounds::centered(None, size(px(1.), px(1.)), cx);
    cx.open_window(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)), titlebar: None,
        show: false, focus: false, ..Default::default()
    }, |_, cx| cx.new(|_| gpui::EmptyView))?;
    Ok(())
}

fn create_settings(cx: &mut App) -> gpui::Result<()> {
    let generation = VISIBILITY_GENERATION.get();
    let language = language();
    let bounds = Bounds::centered(None, size(px(516.), px(350.)), cx);
    let buttons: AutomationSnapshot = Arc::new(Mutex::new(None));
    let painted_buttons = buttons.clone();
    let view = cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(language.text("Настройки", "Settings").into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(350.), px(200.))),
            show: false,
            focus: false,
            ..Default::default()
        },
        move |window, cx| {
            window.on_window_should_close(cx, move |_, _| {
                if picker_open() {
                    return false;
                }
                let host = STATE.with_borrow(|s| s.host);
                // SAFETY: Post to our live host; hiding can dispatch activation messages.
                if !host.is_null() {
                    unsafe { PostMessageW(host, HIDE_SETTINGS, 0, generation) };
                }
                false
            });
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify())
                    .detach();
                cx.observe_window_activation(window, |_: &mut Settings, window, _| {
                    if window.is_window_active() {
                        let host = STATE.with_borrow(|s| s.host);
                        // SAFETY: The host belongs to this GUI thread. Defer filesystem work.
                        if !host.is_null() {
                            unsafe { PostMessageW(host, super::REFRESH_SETTINGS, 0, 0) };
                        }
                    }
                })
                .detach();
                Settings::new(
                    language, DraftFolder::Disabled, dispatch,
                    Box::new(move |snapshot| {
                        let next = super::uia_tree::SettingsButtons::new(snapshot);
                        let changed = if let Ok(mut current) = painted_buttons.lock() {
                            let changed = current.as_ref().and_then(|old| old.focused_node(true)) != next.focused_node(true);
                            *current = Some(next);
                            changed
                        } else { false };
                        if changed { queue_automation_focus(); }
                    }),
                    automation_client_size, window, cx,
                )
            })
        },
    )?;
    BUTTONS.with_borrow_mut(|slot| *slot = Some(buttons));
    VIEW.set(Some(view));
    Ok(())
}

pub(super) fn queue_automation_focus() {
    let generation = VISIBILITY_GENERATION.get();
    if PENDING_AUTOMATION_FOCUS.get() == Some(generation) { return; }
    let host = STATE.with_borrow(|s| s.host);
    // SAFETY: The host is on this thread; PostMessage does not dispatch UIA recursively.
    if !host.is_null() && unsafe { PostMessageW(host, AUTOMATION_FOCUS_CHANGED, 0, generation) } != 0 {
        PENDING_AUTOMATION_FOCUS.set(Some(generation));
    }
}

pub(super) fn automation_focus_changed(generation: isize) {
    if PENDING_AUTOMATION_FOCUS.get() != Some(generation) { return; }
    PENDING_AUTOMATION_FOCUS.set(None);
    if generation == VISIBILITY_GENERATION.get() {
        super::uia_provider::raise_settings_focus();
    }
}

fn folder_code(command: FolderCommand) -> usize {
    match command {
        FolderCommand::Choose => 1,
        FolderCommand::Disable => 2,
        FolderCommand::RequestClear => 3,
    }
}

pub(super) fn post_automation_invoke(hwnd: HWND, command: FolderCommand) -> bool {
    let (host, owner, rgb_open) = STATE.with_borrow(|s| (s.host, s.preferences, !s.color_dialog.is_null()));
    // SAFETY: Both HWNDs belong to the GUI thread and a post does not enter GPUI.
    !host.is_null() && !hwnd.is_null() && hwnd == owner && !picker_open() && !rgb_open && unsafe {
        IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 && IsWindowEnabled(hwnd) != 0
            && PostMessageW(host, AUTOMATION_ACTION, folder_code(command), VISIBILITY_GENERATION.get()) != 0
    }
}

pub(super) fn automation_action(cx: &mut AsyncApp, code: usize, generation: isize) {
    if generation != VISIBILITY_GENERATION.get() || picker_open()
        || STATE.with_borrow(|s| !s.color_dialog.is_null())
    { return; }
    let command = match code {
        1 => FolderCommand::Choose,
        2 => FolderCommand::Disable,
        3 => FolderCommand::RequestClear,
        _ => return,
    };
    let owner = STATE.with_borrow(|s| s.preferences);
    if owner.is_null() || unsafe { IsWindowVisible(owner) == 0 || IsIconic(owner) != 0 || IsWindowEnabled(owner) == 0 } {
        return;
    }
    let Some(view) = VIEW.get() else { return; };
    let _ = view.update(cx, |settings, window, cx| settings.invoke(command, window, cx));
}

pub(super) fn automation_focus(owner: HWND, command: FolderCommand) -> bool {
    if owner.is_null() || picker_open()
        || !STATE.with_borrow(|s| s.preferences == owner && s.color_dialog.is_null())
    { return false; }
    // UIA focuses the native host. Never activate it from a provider callback.
    if unsafe { GetForegroundWindow() != owner || GetFocus() != owner
        || IsWindowVisible(owner) == 0 || IsIconic(owner) != 0 || IsWindowEnabled(owner) == 0 }
    { return false; }
    let Some(view) = VIEW.get() else { return false; };
    let Some(mut cx) = super::UI.with_borrow(Clone::clone) else { return false; };
    // The pinned AsyncApp::update_window uses try_borrow_mut; a busy App
    // fails without waiting or pumping. The closure only changes logical UI state.
    view.update(&mut cx, |settings, window, cx| settings.focus_folder_command(command, window, cx))
        .unwrap_or(false)
}

fn dispatch(command: SettingsCommand) -> bool {
    let host = STATE.with_borrow(|s| s.host);
    let generation = VISIBILITY_GENERATION.get();
    let code = match command {
        SettingsCommand::Choose => 1,
        SettingsCommand::Disable => 2,
        payload => { REQUEST.replace(Some((generation, payload))); 3 }
    };
    // SAFETY: The host is owned by this thread. A posted command leaves the GPUI
    // handler before the native folder dialog starts its modal message loop.
    unsafe { !host.is_null() && PostMessageW(host, SELECT_FOLDER, code, VISIBILITY_GENERATION.get()) != 0 }
}

pub(super) fn show(cx: &mut AsyncApp) -> gpui::Result<()> {
    if VIEW.get().is_none() {
        cx.update(create_settings)??;
    }
    let view = VIEW.get().ok_or_else(|| io::Error::other("Settings window is missing"))?;
    let folder = snapshot();
    let prefs = view.update(cx, |settings, window, cx| {
        settings.refresh(folder, window, cx);
        hwnd(window)
    })?;
    let prefs = prefs.ok_or_else(|| io::Error::other("Settings HWND is missing"))?;
    if STATE.with_borrow(|s| s.preferences.is_null()) {
        place_initial(prefs, 516, 350)?;
        let buttons = BUTTONS.with_borrow(Clone::clone)
            .ok_or_else(|| io::Error::other("Settings automation snapshot is missing"))?;
        super::uia_provider::attach_settings(prefs, language().text("Настройки", "Settings"), buttons)?;
    }
    STATE.with_borrow_mut(|s| s.preferences = prefs);
    let active = STATE.with_borrow(|s| s.active);
    set_above_overlay(prefs, active)?;
    // SAFETY: The GPUI window remains live; no GPUI borrow spans synchronous HWND calls.
    unsafe {
        if IsIconic(prefs) != 0 {
            ShowWindow(prefs, SW_RESTORE);
        } else {
            ShowWindow(prefs, SW_SHOW);
        }
        SetForegroundWindow(prefs);
        if GetForegroundWindow() != prefs {
            return Err(io::Error::other("Windows refused to activate Settings").into());
        }
    }
    Ok(())
}

pub(super) fn picker_open() -> bool {
    PICKING.get()
}

pub(super) fn place_initial(hwnd: HWND, width_dip: i32, height_dip: i32) -> io::Result<()> {
    // SAFETY: Monitor geometry is queried for the primary display; hwnd is our live window.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        let work = info.rcWork;
        let dpi = GetDpiForWindow(hwnd).max(96);
        let width = super::panel::scale(width_dip, dpi).min(work.right - work.left);
        let height = super::panel::scale(height_dip, dpi).min(work.bottom - work.top);
        if width <= 0 || height <= 0 {
            return Err(io::Error::other("Invalid initial window bounds"));
        }
        let x = work.left + (work.right - work.left - width) / 2;
        let y = work.top + (work.bottom - work.top - height) / 2;
        if SetWindowPos(hwnd, null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn close(generation: isize) {
    // Never let a posted close for an old Settings instance retire its successor.
    if generation != VISIBILITY_GENERATION.get() || picker_open() {
        return;
    }
    let Some(cx) = super::UI.with_borrow(Clone::clone) else { return; };
    let (prefs, active, input, tip) =
        STATE.with_borrow(|s| (s.preferences, s.active, s.input, s.tip));
    if prefs.is_null() {
        return;
    }
    let Some(view) = VIEW.take() else { return; };
    VISIBILITY_GENERATION.set(generation.wrapping_add(1));
    PENDING_AUTOMATION_FOCUS.set(None);
    STATE.with_borrow_mut(|s| s.preferences = null_mut());
    BUTTONS.with_borrow_mut(Option::take);
    let session = super::ink_windows::session();
    // The GPUI registry still owns the window until the deferred remove below.
    // SAFETY: These HWNDs are on the GUI thread; no borrow spans a native call.
    unsafe {
        // Transfer while Settings still owns the foreground. Hiding first
        // would let Windows select another app before we request activation.
        let restore_canvas = active && !input.is_null() && IsWindowEnabled(input) != 0
            && GetForegroundWindow() == prefs;
        if restore_canvas {
            SetForegroundWindow(input);
            if GetForegroundWindow() == input {
                SetFocus(input);
            }
        }
        ShowWindow(prefs, SW_HIDE);
        if restore_canvas && super::ink_windows::session() == session
            && STATE.with_borrow(|s| s.active && s.input == input)
            && (GetForegroundWindow() != input || GetFocus() != input)
        {
            super::show_focus_hint(tip);
        }
    }
    super::uia_provider::detach_settings(prefs);
    cx.spawn(async move |cx| {
        let _ = view.update(cx, |_, window, _| window.remove_window());
    }).detach();
}

pub(super) fn set_above_overlay(prefs: HWND, active: bool) -> io::Result<()> {
    if prefs.is_null() {
        return Ok(());
    }
    // SAFETY: The GPUI settings HWND belongs to this thread and is top-level.
    unsafe {
        let affinity = if active {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        if SetWindowDisplayAffinity(prefs, affinity) == 0
            || SetWindowPos(
                prefs,
                if active { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn refresh(cx: &mut AsyncApp) {
    if picker_open() {
        // The command completion takes a fresh snapshot after the modal call.
        return;
    }
    if let Some(view) = VIEW.get() {
        // A hidden or minimized window is refreshed on show or activation.
        let prefs = STATE.with_borrow(|s| s.preferences);
        if !prefs.is_null() && unsafe { IsWindowVisible(prefs) != 0 && IsIconic(prefs) == 0 } {
            let folder = snapshot();
            let _ = view.update(cx, |settings, window, cx| settings.refresh(folder, window, cx));
        }
    }
}

pub(super) fn folder_command(cx: &mut AsyncApp, code: usize, generation: isize) {
    // A stale post must not clear a pending command on a newly created view.
    if generation != VISIBILITY_GENERATION.get() { return; }
    let Some(view) = VIEW.get() else { return };
    if PICKING.replace(true) {
        return;
    }
    let owner = STATE.with_borrow(|s| s.preferences);
    // The view can post before the user closes Settings. Do not open a modal
    // dialog or persist a change for an owner that is no longer visible.
    let visible = !owner.is_null() && unsafe { IsWindowVisible(owner) != 0 && IsIconic(owner) == 0 };
    let current = generation == VISIBILITY_GENERATION.get()
        && STATE.with_borrow(|s| s.color_dialog.is_null());
    if !current || !visible {
        PICKING.set(false);
        let _ = view.update(cx, |settings, window, cx| settings.discard_pending_command(window, cx));
        return;
    }
    let result = if code == 3 {
        match REQUEST.take() {
            Some((g, cmd)) if g == generation => gallery_command(owner, cmd),
            _ => Err(io::Error::other("Expired gallery request")),
        }
    } else { edit_folder(code) };
    PICKING.set(false);
    let folder = snapshot();
    let _ = view.update(cx, |settings, window, cx| {
        settings.finish(folder, result, window, cx)
    });
}

fn gallery_command(owner: HWND, cmd: SettingsCommand) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let folder = STATE.with_borrow(|s| s.draft_folder.clone()).ok_or_else(|| io::Error::other("No active folder"))?;
    let state = settings::settings_dir()?;
    match cmd {
        SettingsCommand::Open(path) if path.parent() == Some(folder.as_path()) && drafts::list(&state, &folder)?.contains(&path) => {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let ret = unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(owner, windows_sys::w!("open"), wide.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) } as isize;
            if ret <= 32 { return Err(io::Error::other(format!("Shell open: {ret}"))); }
            Ok(())
        }
        SettingsCommand::Clear(expected, paths) if expected == folder => drafts::clear_selected(&state, &folder, &paths).map(|_| ()),
        _ => Err(io::Error::other("Gallery changed")),
    }
}

fn edit_folder(code: usize) -> io::Result<()> {
    let selected = match code {
        1 => {
            let (owner, initial) = STATE.with_borrow(|s| (s.preferences, s.draft_folder.clone()));
            if owner == null_mut() {
                return Err(io::Error::other("Settings HWND is missing"));
            }
            let Some(path) = folder_picker::pick(owner, initial.as_deref())? else {
                return Ok(());
            };
            if !path.is_absolute() || !path.metadata()?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Expected an absolute directory",
                ));
            }
            Some(path)
        }
        2 => None,
        _ => return Ok(()),
    };
    settings::store_folder(selected.as_deref())?;
    STATE.with_borrow_mut(|s| {
        s.draft_folder = selected;
        s.draft_folder_read_error = None;
    });
    Ok(())
}
