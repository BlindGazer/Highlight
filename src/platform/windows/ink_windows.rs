//! Window integration for the GPUI toolbar commands and their popups.
use std::{cell::{Cell, RefCell}, io, sync::{Arc, Mutex}};

use gpui::{AppContext, AsyncApp, WindowHandle, WindowKind, WindowOptions};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
    },
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

use super::{STATE, UI, panel, settings_window};
use crate::ui::{
    ink_buttons::Command,
    toolbar::{Action, Button, InputSource, Toolbar, ToolbarItem, ToolbarState},
    ink_menu::{Choice, InkAutomationItem, InkMenu, Menu},
    picker_hint::PickerHint,
    draft_error::{Cause, DraftError},
};

pub(super) const BUTTON: u32 = WM_APP + 8;
pub(super) const OPEN_RGB_DIALOG: u32 = WM_APP + 9;
pub(super) const RESET_EXPANDED: u32 = WM_APP + 13;
pub(super) const AUTOMATION_FOCUS: u32 = WM_APP + 14;
const KEYBOARD_COMMAND: usize = 0x100;
pub(super) const BUTTONS_INVOKE: u32 = WM_APP + 16;
pub(super) type InkSnapshot = Arc<Mutex<Option<Vec<InkAutomationItem>>>>;
pub(super) type ButtonsSnapshot = Arc<Mutex<Option<Vec<ToolbarItem>>>>;
pub(super) const BUTTONS_FOCUS: u32 = WM_APP + 15;
thread_local! {
    static SHAPE_ORIGIN: Cell<Button> = const { Cell::new(Button::Shape) };
    static BUTTON_ITEMS: RefCell<Option<ButtonsSnapshot>> = const { RefCell::new(None) };
    static BUTTON_SERIAL: Cell<usize> = const { Cell::new(0) };
    static BUTTON_REQUEST: Cell<Option<(usize, HWND, isize, Button)>> = const { Cell::new(None) };
    static BUTTONS_FOCUS_PENDING: Cell<Option<isize>> = const { Cell::new(None) };
    static BUTTONS: Cell<Option<(WindowHandle<Toolbar>, HWND)>> = const { Cell::new(None) };
    static AUTOMATION: RefCell<Option<(usize, InkSnapshot)>> = const { RefCell::new(None) };
    static AUTOMATION_HWND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static PENDING_AUTOMATION_FOCUS: Cell<Option<(usize, isize)>> = const { Cell::new(None) };
    static POPUP: Cell<Option<(WindowHandle<InkMenu>, usize, Command)>> = const { Cell::new(None) };
    static GENERATION: Cell<usize> = const { Cell::new(0) };
    static PENDING: Cell<Option<(usize, Choice)>> = const { Cell::new(None) };
    static FADING: Cell<Option<(usize, WindowHandle<InkMenu>, HWND)>> = const { Cell::new(None) };
    static HINT: Cell<Option<HWND>> = const { Cell::new(None) };
    static DRAFT_ERROR: Cell<Option<(WindowHandle<DraftError>, HWND)>> = const { Cell::new(None) };
    static SESSION: Cell<isize> = const { Cell::new(0) };
}

fn post(message: u32, value: usize, session: isize) -> bool {
    let host = STATE.with_borrow(|state| state.host);
    // SAFETY: The host belongs to this GUI thread; post to leave the GPUI callback first.
    !host.is_null() && unsafe { PostMessageW(host, message, value, session) } != 0
}

fn options() -> WindowOptions {
    WindowOptions {
        kind: WindowKind::PopUp,
        show: false,
        focus: false,
        titlebar: None,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    }
}

pub(super) fn show(panel_hwnd: HWND, _dpi: u32) -> gpui::Result<()> {
    let Some(mut cx) = UI.with_borrow(Clone::clone) else {
        return Err(io::Error::other("GPUI toolbar context is unavailable").into());
    };
    let mut rect = RECT::default();
    if unsafe { GetClientRect(panel_hwnd, &mut rect) } == 0 { return Err(io::Error::last_os_error().into()); }
    let (x, y, width, height) = (0, 0, rect.right, rect.bottom);
    let origin = screen_point(panel_hwnd, x, y)?;
    let (hwnd, snapshot) = if let Some((_, hwnd)) = BUTTONS.get() {
        (hwnd, BUTTON_ITEMS.with_borrow(Clone::clone).ok_or_else(|| io::Error::other("Missing toolbar metadata"))?)
    } else {
        let snapshot: ButtonsSnapshot = Arc::new(Mutex::new(None));
        let output = snapshot.clone();
        let handle = cx.open_window(options(), move |window, cx| {
            window.on_window_should_close(cx, |_, _| false);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_: &mut Toolbar, _, cx| cx.notify())
                    .detach();
                Toolbar::new(
                    settings_window::language(), toolbar_state(None), settings_window::automation_client_size,
                    move |items| {
                        let focus = |items: &Vec<ToolbarItem>| items.iter().position(|i| i.focused);
                        let changed = if let Ok(mut slot) = output.lock() {
                            let changed = slot.as_ref().and_then(focus) != focus(&items);
                            *slot = Some(items);
                            changed
                        } else { false };
                        if changed { queue_native_buttons_focus(buttons_hwnd()); }
                    },
                    |command, source| {
                        let code = action_code(command);
                         let flag = if source == InputSource::Keyboard { KEYBOARD_COMMAND } else { 0 };
                        post(BUTTON, code | flag, SESSION.get());
                    },
                    cx,
                )
            })
        })?;
        let hwnd = hidden_hwnd(&mut cx, handle, "Missing toolbar command HWND")?;
        // Keep observing destruction even when the hidden window has no UIA provider.
        if unsafe { windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(buttons_lifecycle), 1, 0) } == 0 {
            let error = io::Error::last_os_error();
            let _ = handle.update(&mut cx, |_, window, _| window.remove_window());
            return Err(error.into());
        }
        BUTTONS.set(Some((handle, hwnd)));
        BUTTON_ITEMS.with_borrow_mut(|slot| *slot = Some(snapshot.clone()));
        (hwnd, snapshot)
    };
    // An owned top-level toolbar stays above the canvas even when a stroke
    // reactivates the canvas. Z-order at initial placement alone is not enough.
    let canvas = STATE.with_borrow(|s| s.input);
    if canvas.is_null() { return Err(io::Error::other("Missing canvas owner").into()); }
    unsafe {
        windows_sys::Win32::Foundation::SetLastError(0);
        if SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, canvas as isize) == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(0) { return Err(err.into()); }
        }
    }
    refresh_toolbar();
    super::uia_provider::attach_buttons(hwnd, "Highlight", snapshot, SESSION.get())?;
    if let Err(error) = place(hwnd, origin.x, origin.y, width, height, false) {
        BUTTON_REQUEST.set(None);
        BUTTONS_FOCUS_PENDING.set(None);
        super::uia_provider::detach_buttons(hwnd);
        return Err(error.into());
    }
    Ok(())
}

const TOOLBAR_BUTTONS: [Button; 9] = [Button::Pen, Button::Marker, Button::Rectangle, Button::Ellipse,
    Button::Shape, Button::Palette, Button::Width, Button::Dim, Button::Camera];
fn action_code(action: Action) -> usize {
    match action {
        Action::Activate(b) => 16 + b as usize,
        Action::ShapeMenu(Button::Rectangle) => 32,
        Action::ShapeMenu(Button::Ellipse) => 33,
        Action::ShapeMenu(_) => 0,
        Action::ToggleDim => 34,
        Action::Canvas => 6,
        Action::Dismiss => 5,
    }
}
#[test]
fn toolbar_messages_preserve_button_identity_and_keyboard_flag() {
    for button in TOOLBAR_BUTTONS {
        let code = action_code(Action::Activate(button));
        assert_eq!(TOOLBAR_BUTTONS[((code | KEYBOARD_COMMAND) & !KEYBOARD_COMMAND) - 16], button);
    }
}
fn toolbar_state(expanded: Option<Button>) -> ToolbarState {
    use crate::core::{Brush, Outline, Tool};
    STATE.with_borrow(|s| {
        let [r,g,b] = s.style.rgb;
        ToolbarState { tool: match s.tool {
            Tool::Freehand if s.style.brush == Brush::Marker => Button::Marker,
            Tool::Freehand => Button::Pen,
            Tool::Outline(Outline::Rectangle) => Button::Rectangle,
            Tool::Outline(Outline::Ellipse) => Button::Ellipse,
        }, expanded, width: s.style.width.get(), dim_enabled: !s.veil_muted, color: u32::from_be_bytes([0,r,g,b]) }
    })
}
fn legacy_button(command: Command) -> Option<Button> {
    match command { Command::Shape => Some(Button::Shape), Command::Palette => Some(Button::Palette), _ => None }
}
pub(super) fn refresh_toolbar() {
    if let (Some(mut cx), Some((view,_))) = (UI.with_borrow(Clone::clone), BUTTONS.get()) {
        let state = toolbar_state(POPUP.get().and_then(|(_,_,cmd)| legacy_button(cmd)).or_else(super::toolbar_options::expanded));
        let _ = view.update(&mut cx, |v,_,cx| v.set_state(state,cx));
    }
}
fn hidden_hwnd<V: gpui::Render + 'static>(
    cx: &mut AsyncApp,
    view: WindowHandle<V>,
    missing: &'static str,
) -> gpui::Result<HWND> {
    let result = view.update(cx, |_, window, _| settings_window::hwnd(window))
        .and_then(|hwnd| hwnd.ok_or_else(|| io::Error::other(missing).into()));
    if result.is_err() {
        let _ = view.update(cx, |_, window, _| window.remove_window());
    }
    result
}

fn screen_point(hwnd: HWND, x: i32, y: i32) -> io::Result<POINT> {
    let mut point = POINT { x, y };
    // SAFETY: This converts one initialized point for a live window.
    if unsafe { ClientToScreen(hwnd, &mut point) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(point)
}

pub(super) fn place(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, activate: bool) -> io::Result<()> {
    // SAFETY: The top-level GPUI window is owned by this thread. Set affinity before exposing it.
    unsafe {
        // GPUI uses DirectComposition rather than WS_EX_LAYERED. The getter
        // cannot verify this HWND; the actual capture must be checked separately.
        if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
            let error = io::Error::last_os_error();
            ShowWindow(hwnd, SW_HIDE);
            return Err(error);
        }
        if SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        ) == 0
        {
            let error = io::Error::last_os_error();
            ShowWindow(hwnd, SW_HIDE);
            return Err(error);
        }
        if activate {
            SetForegroundWindow(hwnd);
            if GetForegroundWindow() != hwnd {
                ShowWindow(hwnd, SW_HIDE);
                return Err(io::Error::other("Could not activate ink popup"));
            }
        }
    }
    Ok(())
}

fn popup(cx: &mut AsyncApp, anchor: Command, menu: Menu) -> gpui::Result<()> {
    super::toolbar_options::hide();
    let Some((buttons, hwnd)) = BUTTONS.get() else {
        return Ok(());
    };
    if POPUP.get().is_some() && !dismiss_popup(cx, false) {
        return Err(io::Error::other("Existing ink popup could not close").into());
    }
    let generation = GENERATION.get().wrapping_add(1);
    let animate = super::tray_window::animations_enabled();
    let automation: InkSnapshot = Arc::new(Mutex::new(None));
    let painted = automation.clone();
    let session = SESSION.get();
    let handle = cx.open_window(WindowOptions {
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..options()
    }, move |window, cx| {
        window.on_window_should_close(cx, move |_, _| {
            queue(generation, Choice::Dismiss);
            false
        });
        cx.new(|cx| {
            cx.observe_window_appearance(window, |_: &mut InkMenu, _, cx| cx.notify())
                .detach();
            cx.observe_window_activation(window, move |_: &mut InkMenu, window, _| {
                if !window.is_window_active() {
                    queue(generation, Choice::LostActivation);
                }
            })
            .detach();
            InkMenu::new(
                menu,
                animate,
                settings_window::language(),
                settings_window::automation_client_size,
                move |snapshot| {
                    let focused = |items: &Option<Vec<InkAutomationItem>>| items.as_ref()?.iter().find(|item| item.focused).map(|item| item.choice);
                    let changed = if let Ok(mut current) = painted.lock() {
                        let changed = focused(&snapshot).is_some() && focused(&snapshot) != focused(&current);
                        *current = snapshot;
                        changed
                    } else { false };
                    if changed { queue_automation_focus(generation, session); }
                },
                move |choice| queue(generation, choice),
                window,
                cx,
            )
        })
    })?;
    // Preserve the previous generation's deferred reset if open_window fails.
    GENERATION.set(generation);
    AUTOMATION.with_borrow_mut(|slot| *slot = Some((generation, automation)));
    POPUP.set(Some((handle, generation, anchor)));
    let result = (|| -> gpui::Result<()> {
        let popup_hwnd = handle
            .update(cx, |_, window, _| settings_window::hwnd(window))?
            .ok_or_else(|| io::Error::other("Missing ink popup HWND"))?;
        // SAFETY: The popup HWND belongs to the current GUI thread.
        if unsafe { windows_sys::Win32::UI::Shell::SetWindowSubclass(popup_hwnd, Some(popup_lifecycle), 1, generation) } == 0 {
            return Err(io::Error::other("Could not install ink popup lifecycle hook").into());
        }
        let snapshot = AUTOMATION.with_borrow(|slot| slot.as_ref().filter(|(id, _)| *id == generation).map(|(_, snapshot)| snapshot.clone()))
            .ok_or_else(|| io::Error::other("Missing ink automation snapshot"))?;
        let language = settings_window::language();
        let name = match menu {
            Menu::Palette(_) => language.text("Палитра", "Color palette"),
            Menu::Custom => language.text("Свой цвет…", "Custom color…"),
            Menu::Shape(_) => language.text("Контур и заливка фигуры", "Shape outline and fill"),
        };
        super::uia_provider::attach_ink(popup_hwnd, name, snapshot, generation, session)?;
        AUTOMATION_HWND.set(popup_hwnd);
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let bounds = toolbar_anchor(hwnd, legacy_button(anchor).ok_or_else(|| io::Error::other("Unknown toolbar anchor"))?)?;
        let (width, height) = match menu {
            Menu::Palette(_) => (204, 96),
            Menu::Custom => (200, 94),
            Menu::Shape(_) => (260, 238),
        };
        let ((x, y, width, height), below) =
            popup_position(bounds, panel::scale(width, dpi), panel::scale(height, dpi))?;
        if animate {
            handle.update(cx, |menu, _, cx| menu.start_entrance(below, cx))?;
        }
        buttons.update(cx, |buttons, _, cx| buttons.set_state(toolbar_state(legacy_button(anchor)), cx))?;
        let current = || SESSION.get() == session && POPUP.get().is_some_and(|(_, id, _)| id == generation);
        if current() {
            place(popup_hwnd, x, y, width, height, true)?;
        }
        if !current() {
            // Activation/layout can dispatch a nested exit. Only touch this
            // handle, never a replacement popup from a newer session.
            if let Ok(Some(live)) = handle.update(cx, |_, window, _| settings_window::hwnd(window)) {
                unsafe { ShowWindow(live, SW_HIDE) };
            }
            if POPUP.get().is_some_and(|(_, id, _)| id == generation) {
                dismiss_popup(cx, false);
            }
        }
        Ok(())
    })();
    if result.is_err() && POPUP.get().is_some_and(|(_, id, _)| id == generation) {
        dismiss_popup(cx, false);
    }
    result
}

pub(super) fn toolbar_anchor(hwnd: HWND, button: Button) -> io::Result<RECT> {
    let painted = BUTTON_ITEMS.with_borrow(|slot| {
        let snapshot = slot.as_ref()?.lock().ok()?;
        *snapshot.as_ref()?.iter().find(|item| item.button == button)?.bounds.lock().ok()?
    }).ok_or_else(|| io::Error::other("Toolbar button has not been painted"))?;
    let mut client = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut client) } == 0
        || painted.client_size != [client.right as f64, client.bottom as f64]
        || (painted.dpi - unsafe { GetDpiForWindow(hwnd) } as f64).abs() > 0.1
    { return Err(io::Error::other("Toolbar layout changed")); }
    let origin = screen_point(hwnd,0,0)?;
    let [l,t,r,b] = painted.edges.map(|edge| edge.round() as i32);
    Ok(RECT {left:origin.x+l,top:origin.y+t,right:origin.x+r,bottom:origin.y+b})
}

pub(super) type PopupPlacement = ((i32, i32, i32, i32), bool);

pub(super) fn popup_position(anchor: RECT, width: i32, height: i32) -> io::Result<PopupPlacement> {
    // SAFETY: The monitor calls read and write only these stack values.
    unsafe {
        let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        place_in_work_area(anchor, info.rcWork, width, height)
    }
}

pub(super) fn place_in_work_area(anchor: RECT, work: RECT, width: i32, height: i32) -> io::Result<PopupPlacement> {
    if work.right <= work.left || work.bottom <= work.top || width <= 0 || height <= 0 {
        return Err(io::Error::other("Invalid popup or monitor bounds"));
    }
    let width = width.min(work.right - work.left);
    let height = height.min(work.bottom - work.top);
    let top_edge = anchor.top.clamp(work.top, work.bottom);
    let bottom_edge = anchor.bottom.clamp(work.top, work.bottom);
    let space_below = work.bottom - bottom_edge;
    let space_above = top_edge - work.top;
    // Prefer a fully visible menu below. If neither side fits, keep the whole
    // menu on screen and use the roomier side for the entrance direction.
    let below = space_below >= height || (space_above < height && space_below >= space_above);
    let y = if below { bottom_edge } else { top_edge - height };
    Ok(((anchor.left.clamp(work.left, work.right - width), y.clamp(work.top, work.bottom - height), width, height), below))
}

#[cfg(test)]
#[test]
fn popup_placement_respects_work_area_and_preserves_side() {
    let work = RECT { left: -320, top: -100, right: -20, bottom: 100 };
    let anchor = |top| RECT { left: -40, right: -10, top, bottom: top + 20 };
    assert_eq!(place_in_work_area(anchor(-80), work, 100, 90).unwrap(), ((-120, -60, 100, 90), true));
    assert_eq!(place_in_work_area(anchor(60), work, 100, 90).unwrap(), ((-120, -30, 100, 90), false));
    assert_eq!(place_in_work_area(anchor(-30), work, 450, 170).unwrap(), ((-320, -70, 300, 170), true));
    assert_eq!(place_in_work_area(anchor(10), work, 450, 170).unwrap(), ((-320, -100, 300, 170), false));
    assert_eq!(place_in_work_area(anchor(-10), work, 100, 50).unwrap(), ((-120, 10, 100, 50), true));
    assert_eq!(place_in_work_area(anchor(30), work, 100, 50).unwrap(), ((-120, 50, 100, 50), true));
    assert!(place_in_work_area(anchor(0), work, 0, 90).is_err());
}

fn queue_automation_focus(generation: usize, session: isize) {
    if SESSION.get() != session || !POPUP.get().is_some_and(|(_, id, _)| id == generation) { return; }
    let marker = (generation, session);
    if PENDING_AUTOMATION_FOCUS.get() != Some(marker) && post(AUTOMATION_FOCUS, generation, session) {
        PENDING_AUTOMATION_FOCUS.set(Some(marker));
    }
}

pub(super) fn queue_native_automation_focus(hwnd: HWND) {
    if !hwnd.is_null() && AUTOMATION_HWND.get() == hwnd {
        if let Some((_, generation, _)) = POPUP.get() { queue_automation_focus(generation, SESSION.get()); }
    }
}

pub(super) fn automation_focus_changed(generation: usize, session: isize) {
    if PENDING_AUTOMATION_FOCUS.get() != Some((generation, session)) { return; }
    PENDING_AUTOMATION_FOCUS.set(None);
    if SESSION.get() == session && POPUP.get().is_some_and(|(_, id, _)| id == generation) {
        super::uia_provider::raise_ink_focus();
    }
}

fn same_popup(request: (HWND, usize, isize), current: (HWND, usize, isize)) -> bool {
    !request.0.is_null() && request == current
}

#[test]
fn automation_request_requires_the_same_window_generation_and_session() {
    // Opaque identities only: no OS function receives these pointers.
    let hwnd = 1usize as HWND;
    let current = (hwnd, 7, 42);
    assert!(same_popup(current, current));
    for stale in [(2usize as HWND, 7, 42), (hwnd, 6, 42), (hwnd, 7, 41)] {
        assert!(!same_popup(stale, current));
    }
    let absent = (std::ptr::null_mut(), 7, 42);
    assert!(!same_popup(absent, absent));
}

fn automation_target(hwnd: HWND, generation: usize, session: isize) -> Option<WindowHandle<InkMenu>> {
    let (handle, current, _) = POPUP.get()?;
    if !same_popup((hwnd, generation, session), (AUTOMATION_HWND.get(), current, SESSION.get())) {
        return None;
    }
    // SAFETY: This is the popup HWND registered on this GUI thread.
    if unsafe { GetForegroundWindow() != hwnd || IsWindowVisible(hwnd) == 0
        || windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd) == 0 }
    { return None; }
    Some(handle)
}

pub(super) fn invoke_automation(hwnd: HWND, generation: usize, session: isize, choice: Choice) -> bool {
    if automation_target(hwnd, generation, session).is_none() || matches!(choice, Choice::Dismiss | Choice::LostActivation) {
        return false;
    }
    let was_pending = PENDING.get().is_some_and(|(id, action)| id == generation && action != Choice::LostActivation);
    if was_pending { return false; }
    queue(generation, choice);
    PENDING.get() == Some((generation, choice))
}

pub(super) fn focus_automation(hwnd: HWND, generation: usize, session: isize, choice: Choice) -> bool {
    let Some(handle) = automation_target(hwnd, generation, session) else { return false; };
    if !super::uia_provider::has_native_focus(hwnd as usize) { return false; }
    let Some(mut cx) = UI.with_borrow(Clone::clone) else { return false; };
    handle.update(&mut cx, |menu, window, _| menu.focus_automation_item(choice, window)).unwrap_or(false)
}

fn queue(generation: usize, choice: Choice) {
    if !POPUP.get().is_some_and(|(_, id, _)| id == generation) {
        return;
    }
    if PENDING
        .get()
        .is_some_and(|(id, action)| id == generation && action != Choice::LostActivation)
    {
        return;
    }
    let session = SESSION.get();
    if choice == Choice::PickRgb {
        // The modal system dialog pumps native messages. Open it from the host,
        // never from a GPUI update or while the menu entity is borrowed.
        if post(OPEN_RGB_DIALOG, generation, session) {
            PENDING.set(Some((generation, choice)));
        }
    } else if let Some(cx) = UI.with_borrow(Clone::clone) {
        PENDING.set(Some((generation, choice)));
        cx.spawn(async move |cx| run_choice(cx, generation, session, choice)).detach();
    }
}

fn close_popup(cx: &mut AsyncApp) -> bool {
    clear_fade(cx);
    dismiss_popup(cx, false)
}

fn clear_fade(cx: &mut AsyncApp) {
    if let Some((_, handle, hwnd)) = FADING.take() {
        // popup_lifecycle clears this slot on WM_NCDESTROY. Hide independently
        // of GPUI access, before requesting deferred destruction.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

unsafe extern "system" fn fading_hit_test(hwnd: HWND, message: u32, w: usize, l: isize, id: usize, _: usize) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    // SAFETY: The subclass is installed only on our GUI-thread popup.
    unsafe {
        match message {
            WM_NCHITTEST => return HTTRANSPARENT as isize,
            WM_NCDESTROY => { RemoveWindowSubclass(hwnd, Some(fading_hit_test), id); }
            _ => {}
        }
        DefSubclassProc(hwnd, message, w, l)
    }
}

/// Make a live popup passive while its fade completes. HTTRANSPARENT only
/// guarantees hit-test forwarding to windows on this thread.
pub(super) unsafe fn disable_popup_input(hwnd: HWND) -> bool {
    // SAFETY: The caller owns this live popup on the GUI thread.
    unsafe {
        if windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(fading_hit_test), 1, 0) == 0 {
            ShowWindow(hwnd, SW_HIDE);
            return false;
        }
        windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, 0);
        true
    }
}

fn retire_popup_generation(generation: usize) {
    if POPUP.get().is_some_and(|(_, id, _)| id == generation) {
        POPUP.set(None);
        AUTOMATION_HWND.set(std::ptr::null_mut());
    }
    if PENDING_AUTOMATION_FOCUS.get().is_some_and(|(id, _)| id == generation) {
        PENDING_AUTOMATION_FOCUS.set(None);
    }
    if PENDING.get().is_some_and(|(id, _)| id == generation) { PENDING.set(None); }
    let retired = AUTOMATION.with_borrow_mut(|slot| {
        if slot.as_ref().is_some_and(|(id, _)| *id == generation) { slot.take() } else { None }
    });
    if let Some((_, snapshot)) = retired {
        if let Ok(mut items) = snapshot.lock() { *items = None; }
    }
}

unsafe extern "system" fn popup_lifecycle(hwnd: HWND, message: u32, w: usize, l: isize, id: usize, generation: usize) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        let was_current = POPUP.get().is_some_and(|(_, id, _)| id == generation);
        retire_popup_generation(generation);
        if was_current { post(RESET_EXPANDED, generation, SESSION.get()); }
        if FADING.get().is_some_and(|(current, _, old)| current == generation && old == hwnd) {
            FADING.set(None);
        }
        // SAFETY: Remove only this installed GUI-thread subclass.
        unsafe { RemoveWindowSubclass(hwnd, Some(popup_lifecycle), id) };
    }
    // SAFETY: Preserve the Win32 subclass chain.
    unsafe { DefSubclassProc(hwnd, message, w, l) }
}

pub(super) fn reset_expanded(generation: usize, session: isize) {
    if SESSION.get() != session || GENERATION.get() != generation || POPUP.get().is_some() { return; }
    let Some((handle, _)) = BUTTONS.get() else { return; };
    let Some(mut cx) = UI.with_borrow(Clone::clone) else { return; };
    let _ = handle.update(&mut cx, |buttons, _, cx| buttons.set_state(toolbar_state(None), cx));
}

fn dismiss_popup(cx: &mut AsyncApp, animate: bool) -> bool {
    if let Some((handle, generation, _)) = POPUP.get() {
        let session = SESSION.get();
        let result = handle.update(cx, |menu, window, cx| {
            let hwnd = settings_window::hwnd(window);
            menu.retire_automation();
            let fading = animate && hwnd.is_some() && menu.start_exit(cx);
            (hwnd, fading)
        });
        let Ok((hwnd, fading)) = result else { return false };
        retire_popup_generation(generation);
        if let Some(hwnd) = hwnd { super::uia_provider::detach_ink(hwnd); }
        if fading && session == SESSION.get() { clear_fade(cx); }
        // UIA unregister and old-fade cleanup may dispatch native callbacks.
        let hwnd = hwnd.and_then(|previous| handle.update(cx, |_, window, _| settings_window::hwnd(window))
            .ok().flatten().filter(|&current| current == previous));
        if let Some(hwnd) = hwnd.filter(|_| fading && session == SESSION.get()) {
            // SAFETY: This popup belongs to this thread. It must not retain input during the fade.
            // Track it before EnableWindow: disabling a focused HWND dispatches
            // synchronous messages, and a nested markup exit must see this fade.
            FADING.set(Some((generation, handle, hwnd)));
            if !unsafe { disable_popup_input(hwnd) } {
                if FADING.get().is_some_and(|(id, _, _)| id == generation) {
                    clear_fade(cx);
                }
            } else {
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(crate::ui::menu_motion::FADE).await;
                    if FADING.get().is_some_and(|(id, _, _)| id == generation) {
                        clear_fade(cx);
                    }
                }).detach();
            }
        } else {
            if let Some(hwnd) = hwnd {
                // SAFETY: The live popup belongs to this GUI thread. Hide it
                // before GPUI schedules asynchronous native destruction.
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
    if let Some((handle, _)) = BUTTONS.get() {
        let _ = handle.update(cx, |buttons, _, cx| buttons.set_state(toolbar_state(None), cx));
    }
    true
}

pub(super) fn fading_hwnd() -> HWND {
    FADING.get().map_or(std::ptr::null_mut(), |(_, _, hwnd)| hwnd)
}

pub(super) fn buttons_hwnd() -> HWND {
    BUTTONS.get().map_or(std::ptr::null_mut(), |(_, hwnd)| hwnd)
}

fn make_passive(hwnd: HWND) -> io::Result<()> {
    // SAFETY: The hidden top-level window belongs to this thread.
    unsafe {
        let styles = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let required = (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, styles | required);
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & required != required {
            return Err(io::Error::other("Could not set non-interactive popup styles"));
        }
        if windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(fading_hit_test), 1, 0) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn show_draft_error(input: HWND, cause: Cause) -> gpui::Result<()> {
    let Some(mut cx) = UI.with_borrow(Clone::clone) else {
        return Err(io::Error::other("GPUI runtime unavailable").into());
    };
    let (view, hwnd) = if let Some(pair) = DRAFT_ERROR.get() {
        pair
    } else {
        let view = cx.open_window(options(), |window, cx| {
            window.on_window_should_close(cx, |_, _| false);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_: &mut DraftError, _, cx| cx.notify()).detach();
                DraftError(settings_window::language(), cause)
            })
        })?;
        let hwnd = hidden_hwnd(&mut cx, view, "Missing draft notice HWND")?;
        if let Err(error) = make_passive(hwnd) {
            let _ = view.update(&mut cx, |_, window, _| window.remove_window());
            return Err(error.into());
        }
        DRAFT_ERROR.set(Some((view, hwnd)));
        (view, hwnd)
    };
    view.update(&mut cx, |view, _, cx| { view.1 = cause; cx.notify(); })?;
    let mut canvas = RECT::default();
    // SAFETY: The canvas and notification are owned by this thread.
    if unsafe { GetWindowRect(input, &mut canvas) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let dpi = unsafe { GetDpiForWindow(input) }.max(96);
    let width = panel::scale(440, dpi).min(canvas.right - canvas.left);
    let height = panel::scale(96, dpi).min(canvas.bottom - canvas.top);
    if width <= 0 || height <= 0 {
        return Err(io::Error::other("Invalid draft notice bounds").into());
    }
    let x = canvas.left + (canvas.right - canvas.left - width) / 2;
    let y = canvas.top + panel::scale(76, dpi).min(canvas.bottom - canvas.top - height);
    place(hwnd, x, y, width, height, false)?;
    Ok(())
}

pub(super) fn draft_error_hwnd() -> HWND {
    DRAFT_ERROR.get().map_or(std::ptr::null_mut(), |(_, hwnd)| hwnd)
}

pub(super) fn hide_draft_error() {
    if let Some((_, hwnd)) = DRAFT_ERROR.get() {
        // SAFETY: This retained view belongs to the GUI thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

pub(super) fn picker_hint_hwnd() -> HWND {
    HINT.get().unwrap_or(std::ptr::null_mut())
}

pub(super) fn hide_picker_hint() {
    if let Some(hwnd) = HINT.get() {
        // SAFETY: The hint window is owned by the GUI thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

fn show_picker_hint(cx: &mut AsyncApp, input: HWND, session: isize) -> gpui::Result<()> {
    let hwnd = if let Some(hwnd) = HINT.get() {
        hwnd
    } else {
        let view = cx.open_window(options(), |window, cx| {
            window.on_window_should_close(cx, |_, _| false);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_: &mut PickerHint, _, cx| cx.notify()).detach();
                PickerHint(settings_window::language())
            })
        })?;
        let hwnd = hidden_hwnd(cx, view, "Missing eyedropper hint HWND")?;
        if let Err(error) = make_passive(hwnd) {
            let _ = view.update(cx, |_, window, _| window.remove_window());
            return Err(error.into());
        }
        HINT.set(Some(hwnd));
        hwnd
    };
    let mut canvas = RECT::default();
    // SAFETY: The canvas HWND is live and the buffer is writable.
    if unsafe { GetWindowRect(input, &mut canvas) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let dpi = unsafe { GetDpiForWindow(input) }.max(96);
    let (canvas_width, canvas_height) = (canvas.right - canvas.left, canvas.bottom - canvas.top);
    if canvas_width <= 0 || canvas_height <= 0 {
        return Err(io::Error::other("Invalid eyedropper canvas bounds").into());
    }
    let width = panel::scale(340, dpi).min(canvas_width);
    let height = panel::scale(78, dpi).min(canvas_height);
    let left = canvas.left + (canvas.right - canvas.left - width) / 2;
    let top = canvas.top + panel::scale(76, dpi).min(canvas.bottom - canvas.top - height);
    let still_picking = || SESSION.get() == session && STATE.with_borrow(|s| s.active && s.picking && s.input == input);
    if still_picking() {
        place(hwnd, left, top, width, height, false)?;
        if !still_picking() && !STATE.with_borrow(|s| s.active && s.picking) {
            hide_picker_hint();
        }
    }
    Ok(())
}

unsafe extern "system" fn buttons_lifecycle(hwnd: HWND, message: u32, w: usize, l: isize, id: usize, _: usize) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        buttons_destroyed(hwnd);
        // SAFETY: Remove our observer while its owning HWND is still in destruction.
        unsafe { RemoveWindowSubclass(hwnd, Some(buttons_lifecycle), id) };
    }
    unsafe { DefSubclassProc(hwnd, message, w, l) }
}

pub(super) fn buttons_destroyed(hwnd: HWND) {
    if hwnd.is_null() || buttons_hwnd() != hwnd { return; }
    BUTTONS.set(None);
    BUTTON_ITEMS.with_borrow_mut(|s| *s = None);
    BUTTON_REQUEST.set(None);
    BUTTONS_FOCUS_PENDING.set(None);
}

pub(super) fn queue_native_buttons_focus(hwnd: HWND) {
    let session = SESSION.get();
    if !hwnd.is_null() && hwnd == buttons_hwnd() && BUTTONS_FOCUS_PENDING.get() != Some(session)
        && post(BUTTONS_FOCUS, hwnd as usize, session) { BUTTONS_FOCUS_PENDING.set(Some(session)); }
}

pub(super) fn buttons_focus_changed(hwnd: HWND, session: isize) {
    if session != SESSION.get() || hwnd != buttons_hwnd() || BUTTONS_FOCUS_PENDING.get() != Some(session) { return; }
    BUTTONS_FOCUS_PENDING.set(None);
    super::uia_provider::raise_buttons_focus();
}

fn button_target(hwnd: HWND, session: isize, _command: Button) -> bool {
    !hwnd.is_null() && buttons_hwnd() == hwnd
        && SESSION.get() == session && POPUP.get().is_none() && !settings_window::picker_open()
        && STATE.with_borrow(|s| s.active && !s.camera_notice && !s.picking && s.color_dialog.is_null())
        && unsafe { IsWindowVisible(hwnd) != 0 && windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd) != 0 }
}

pub(super) fn invoke_button(hwnd: HWND, session: isize, command: Button) -> bool {
    if !button_target(hwnd, session, command) || !markup_has_foreground(None) { return false; }
    if BUTTON_REQUEST.get().is_some() { return false; }
    let serial = BUTTON_SERIAL.get().wrapping_add(1);
    BUTTON_SERIAL.set(serial);
    if !post(BUTTONS_INVOKE, serial, session) { return false; }
    BUTTON_REQUEST.set(Some((serial, hwnd, session, command)));
    true
}

pub(super) fn dispatch_button_request(serial: usize, session: isize) {
    let Some((id, hwnd, origin, command)) = BUTTON_REQUEST.get() else { return; };
    if id != serial || origin != session { return; }
    BUTTON_REQUEST.set(None);
    if button_target(hwnd, session, command) && markup_has_foreground(None) {
        button(action_code(Action::Activate(command)), session);
    }
}

pub(super) fn focus_button(hwnd: HWND, session: isize, command: Button) -> bool {
    if !button_target(hwnd, session, command) || !super::uia_provider::has_native_focus(hwnd as usize) { return false; }
    let Some((view, _)) = BUTTONS.get() else { return false; };
    let Some(mut cx) = UI.with_borrow(Clone::clone) else { return false; };
    view.update(&mut cx, |buttons, window, _| buttons.focus_command(command, window)).is_ok()
}

pub(super) fn hide() {
    BUTTON_REQUEST.set(None);
    BUTTONS_FOCUS_PENDING.set(None);
    SESSION.set(SESSION.get().wrapping_add(1));
    super::toolbar_options::hide();
    // Do not depend on a GPUI window update to remove a visible surface.
    // Resolve each HWND after the previous synchronous native call.
    let hide_native = |hwnd: HWND| {
        if !hwnd.is_null() { unsafe { ShowWindow(hwnd, SW_HIDE) }; }
    };
    hide_native(fading_hwnd());
    hide_native(AUTOMATION_HWND.get());
    super::uia_provider::detach_buttons(buttons_hwnd());
    hide_picker_hint();
    hide_draft_error();
    PENDING.set(None);
    if let Some(mut cx) = UI.with_borrow(Clone::clone) {
        close_popup(&mut cx);
    }
    if let Some((_, hwnd)) = BUTTONS.get() {
        // SAFETY: The GPUI toolbar window remains live for the GUI thread's lifetime.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

pub(super) fn session() -> isize {
    SESSION.get()
}

pub(super) fn markup_has_foreground(notice: Option<HWND>) -> bool {
    // SAFETY: Reading the foreground HWND neither activates it nor changes state.
    let foreground = unsafe { GetForegroundWindow() };
    !foreground.is_null() && (notice == Some(foreground)
        || foreground == buttons_hwnd()
        || STATE.with_borrow(|s| foreground == s.input || foreground == s.panel))
}

pub(super) fn restore_ink_focus(session: isize, anchor: Command, notice: Option<HWND>) {
    if markup_has_foreground(notice) && session == SESSION.get()
        && POPUP.get().is_none()
        && STATE.with_borrow(|s| s.active && !s.picking && !s.camera_notice && s.color_dialog.is_null())
        && !settings_window::picker_open()
    {
        focus(anchor);
    }
}

pub(super) fn focus(command: Command) -> bool {
    legacy_button(command).is_some_and(focus_toolbar)
}
pub(super) fn focus_toolbar(command: Button) -> bool {
    if let (Some(mut cx), Some((handle, hwnd))) = (UI.with_borrow(Clone::clone), BUTTONS.get()) {
        // SAFETY: hwnd is the live toolbar window, owned by this thread. Do not
        // borrow GPUI across synchronous window activation and focus messages.
        let focused = unsafe {
            SetForegroundWindow(hwnd);
            if GetForegroundWindow() != hwnd {
                return false;
            }
            SetFocus(hwnd);
            GetForegroundWindow() == hwnd
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() == hwnd
        };
        return focused && handle.update(&mut cx, |buttons, window, _| {
            buttons.focus_command(command, window)
        }).is_ok();
    }
    false
}

pub(super) fn button(code: usize, session: isize) {
    if session != SESSION.get() {
        return;
    }
    let Some(mut cx) = UI.with_borrow(Clone::clone) else {
        return;
    };
    let (active, input, panel_hwnd, ink, shape) =
        STATE.with_borrow(|s| (s.active, s.input, s.panel, s.ink_selection, s.style.shape));
    if !active || STATE.with_borrow(|s| s.camera_notice || !s.color_dialog.is_null() || s.picking)
        || settings_window::picker_open()
    {
        return;
    }
    let keyboard = code & KEYBOARD_COMMAND != 0;
    let code = code & !KEYBOARD_COMMAND;
    // A queued key must not act after another window takes the foreground.
    if keyboard || (3..=6).contains(&code) {
        let toolbar = buttons_hwnd();
        // SAFETY: These queries only read activation and focus on the GUI thread.
        if toolbar.is_null() || unsafe {
            GetForegroundWindow() != toolbar
                || windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() != toolbar
        } {
            return;
        }
    }
    let shape_origin = match code { 32 => Button::Rectangle, 33 => Button::Ellipse, _ => Button::Shape };
    let code = match code {
        16..=24 => match TOOLBAR_BUTTONS[code - 16] {
            Button::Shape => 1,
            Button::Palette => 2,
            button => {
                super::toolbar_action(Action::Activate(button));
                refresh_toolbar();
                return;
            }
        },
        32 | 33 => {
            let shape = if code == 32 { Button::Rectangle } else { Button::Ellipse };
            super::toolbar_action(Action::Activate(shape));
            1
        }
        34 => {
            super::toolbar_action(Action::ToggleDim);
            refresh_toolbar();
            return;
        }
        other => other,
    };
    let result = match code {
        1 => { SHAPE_ORIGIN.set(shape_origin); popup(&mut cx, Command::Shape, Menu::Shape(shape)) },
        2 => popup(&mut cx, Command::Palette, Menu::Palette(ink)),
        3 | 4 => {
            if !panel::focus_ink_neighbor(panel_hwnd, code == 4) {
                eprintln!("Не удалось передать фокус соседней кнопке панели.");
            }
            Ok(())
        }
        5 => {
            // The focused surface is the toolbar, not the canvas. Run the
            // same save-before-close operation without synthesizing a key.
            if super::save_before_escape(input) && session == self::session()
                && STATE.with_borrow(|s| s.active && s.input == input) {
                // SAFETY: the active session still owns this exact canvas HWND.
                unsafe { super::request_overlay_close(input) };
            }
            Ok(())
        }
        6 => {
            // SAFETY: The live canvas input window belongs to this GUI thread.
            unsafe {
                SetForegroundWindow(input);
                if GetForegroundWindow() == input {
                    SetFocus(input);
                }
                if GetForegroundWindow() != input
                    || windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() != input
                {
                    eprintln!("Не удалось передать фокус холсту.");
                }
            }
            Ok(())
        }
        _ => return,
    };
    if let Err(error) = result {
        let anchor = if code == 1 { Command::Shape } else { Command::Palette };
        super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, anchor);
    }
}

pub(super) fn start_picker(input: HWND) -> bool {
    let session = SESSION.get();
    // SAFETY: The drawing input window belongs to this GUI thread.
    let focused = unsafe {
        SetForegroundWindow(input);
        SetFocus(input);
        GetForegroundWindow() == input
            && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() == input
    };
    STATE.with_borrow_mut(|s| {
        if !s.active || s.input != input || SESSION.get() != session { return false; }
        s.picking = focused;
        focused
    })
}

pub(super) fn open_rgb_dialog(generation: usize, session: isize) {
    if let Some(mut cx) = UI.with_borrow(Clone::clone) {
        run_choice(&mut cx, generation, session, Choice::PickRgb);
    }
}

fn accepts_queued_choice(request: (usize, isize, Choice), current: (usize, isize), pending: Option<(usize, Choice)>) -> bool {
    let (generation, session, choice) = request;
    (generation, session) == current && pending == Some((generation, choice))
}

#[cfg(test)]
#[test]
fn stale_queued_ink_choice_cannot_consume_replacement() {
    let request = (7, 3, Choice::LostActivation);
    let pending = Some((7, Choice::LostActivation));
    assert!(accepts_queued_choice(request, (7, 3), pending));
    assert!(!accepts_queued_choice(request, (7, 4), pending));
    assert!(!accepts_queued_choice(request, (8, 3), pending));
    assert!(!accepts_queued_choice(request, (7, 3), Some((7, Choice::PickRgb))));
    assert!(!accepts_queued_choice(request, (7, 3), None));
}

fn run_choice(cx: &mut AsyncApp, generation: usize, session: isize, action: Choice) {
    let Some((handle, id, anchor)) = POPUP.get() else { return; };
    if !accepts_queued_choice((generation, session, action), (id, SESSION.get()), PENDING.get()) {
        return;
    }
    PENDING.set(None);
    // Between accepting a click/Invoke and draining the queue the foreground
    // may have moved to another app. Close without applying or restoring focus.
    let hwnd = AUTOMATION_HWND.get();
    // SAFETY: GetForegroundWindow only reads the current foreground identity.
    let lost_foreground = hwnd.is_null() || unsafe { GetForegroundWindow() != hwnd };
    if action == Choice::LostActivation && !lost_foreground
        && !matches!(handle.update(cx, |_, window, _| window.is_window_active()), Ok(false))
    {
        return;
    }
    let fade = super::tray_window::animations_enabled();
    if !dismiss_popup(cx, fade) {
        return;
    }
    let (active, panel_hwnd, input) = STATE.with_borrow(|s| (s.active, s.panel, s.input));
    if !active || session != SESSION.get() || GENERATION.get() != generation
        || lost_foreground || action == Choice::LostActivation {
        return;
    }
    match action {
        Choice::Custom => {
            if let Err(error) = popup(cx, anchor, Menu::Custom) {
                super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, anchor);
            }
            return;
        }
        Choice::Ink(ink) => super::select_ink(ink),
        Choice::Contour(contour) => STATE.with_borrow_mut(|s| s.style.shape.contour = contour),
        Choice::Fill(fill) => STATE.with_borrow_mut(|s| s.style.shape.fill = fill),
        Choice::PickRgb => {
            // Errors restore focus after their GPUI notice instead.
            if !unsafe { panel::choose_color(panel_hwnd) } {
                return;
            }
        }
        Choice::Eyedropper => {
            if start_picker(input) {
                match show_picker_hint(cx, input, session) {
                    Ok(()) => return,
                    Err(_) if session != SESSION.get() || !STATE.with_borrow(|s| s.active && s.picking) => return,
                    Err(error) => {
                        STATE.with_borrow_mut(|s| s.picking = false);
                        hide_picker_hint();
                        super::show_ink_notice(crate::ui::startup_notice::Notice::EyedropperStart, &error, session, anchor);
                        return;
                    }
                }
            } else {
                if session != SESSION.get() || !STATE.with_borrow(|s| s.active) { return; }
                super::show_ink_notice(crate::ui::startup_notice::Notice::EyedropperStart, &io::Error::other("Could not focus the eyedropper canvas"), session, anchor);
                return;
            }
        }
        Choice::Dismiss | Choice::LostActivation => {}
    }
    if session == SESSION.get() && STATE.with_borrow(|s| s.active) {
        if matches!(anchor, Command::Shape) { focus_toolbar(SHAPE_ORIGIN.get()); } else { focus(anchor); }
    }
}
