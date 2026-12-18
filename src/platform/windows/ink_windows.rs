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

use super::{STATE, UI, capture_privacy::{CaptureControl, apply_control}, panel, settings_window};
use crate::ui::{
    toolbar::{Action, Button, InputSource, Toolbar, ToolbarItem, ToolbarState},
    ink_menu::{Choice, InkAutomationItem, InkMenu, Menu, StrokeWidth},
    picker_hint::PickerHint,
    draft_error::{Cause, DraftError},
};

pub(super) const BUTTON: u32 = WM_APP + 8;
pub(super) const OPEN_RGB_DIALOG: u32 = WM_APP + 9;
pub(super) const RESET_EXPANDED: u32 = WM_APP + 13;
pub(super) const AUTOMATION_FOCUS: u32 = WM_APP + 14;
const KEYBOARD_COMMAND: usize = 0x100;
const AUTOMATION_COMMAND: usize = 0x200;
pub(super) const BUTTONS_INVOKE: u32 = WM_APP + 16;
pub(super) type InkSnapshot = Arc<Mutex<Option<Vec<InkAutomationItem>>>>;
pub(super) type ButtonsSnapshot = Arc<Mutex<Option<Vec<ToolbarItem>>>>;
pub(super) const BUTTONS_FOCUS: u32 = WM_APP + 15;
thread_local! {
    static BUTTON_ITEMS: RefCell<Option<ButtonsSnapshot>> = const { RefCell::new(None) };
    static BUTTON_SERIAL: Cell<usize> = const { Cell::new(0) };
    static BUTTON_REQUEST: Cell<Option<(usize, HWND, isize, Button)>> = const { Cell::new(None) };
    static BUTTONS_FOCUS_PENDING: Cell<Option<isize>> = const { Cell::new(None) };
    static BUTTONS: Cell<Option<(WindowHandle<Toolbar>, HWND)>> = const { Cell::new(None) };
    static AUTOMATION: RefCell<Option<(usize, InkSnapshot)>> = const { RefCell::new(None) };
    static AUTOMATION_HWND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static PENDING_AUTOMATION_FOCUS: Cell<Option<(usize, isize)>> = const { Cell::new(None) };
    static POPUP: Cell<Option<(WindowHandle<InkMenu>, usize, Button)>> = const { Cell::new(None) };
    static GENERATION: Cell<usize> = const { Cell::new(0) };
    static PENDING: Cell<Option<(usize, Choice)>> = const { Cell::new(None) };
    static FADING: Cell<Option<(usize, WindowHandle<InkMenu>, HWND)>> = const { Cell::new(None) };
    static HINT: Cell<Option<(WindowHandle<PickerHint>, HWND)>> = const { Cell::new(None) };
    static DRAFT_ERROR: Cell<Option<(WindowHandle<DraftError>, HWND)>> = const { Cell::new(None) };
    static SESSION: Cell<isize> = const { Cell::new(0) };
    static WORK_REFLOW: Cell<Option<(isize, bool)>> = const { Cell::new(None) };
    static TOOLBAR_WORK: Cell<Option<RECT>> = const { Cell::new(None) };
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
    if BUTTONS.get().is_some() {
        return Err(io::Error::other("Previous markup toolbar is still registered").into());
    }
    let session = SESSION.get();
    let snapshot: ButtonsSnapshot = Arc::new(Mutex::new(None));
    let output = snapshot.clone();
    let handle = cx.open_window(options(), move |window, cx| {
        window.on_window_should_close(cx, |_, _| false);
        cx.new(|cx| {
            cx.observe_window_appearance(window, |_: &mut Toolbar, _, cx| cx.notify()).detach();
            let mut toolbar = Toolbar::new(
                settings_window::language(), toolbar_state(None), settings_window::automation_client_size,
                move |items| {
                    if SESSION.get() != session { return; }
                    let focus = |items: &Vec<ToolbarItem>| items.iter().find(|i| i.focused).map(|i| i.button);
                    let (focus_changed, row_changed) = if let Ok(mut slot) = output.lock() {
                        let focus_changed = slot.as_ref().and_then(focus) != focus(&items);
                        let row_changed = slot.as_ref().is_some_and(|previous| {
                            previous.iter().map(|i| i.button).ne(items.iter().map(|i| i.button))
                        });
                        *slot = Some(items);
                        (focus_changed, row_changed)
                    } else { (false, false) };
                    if focus_changed { queue_native_buttons_focus(buttons_hwnd()); }
                    if row_changed || WORK_REFLOW.get().is_some() { queue_overflow_reflow(session); }
                },
                move |command, source| {
                    let flag = if source == InputSource::Keyboard { KEYBOARD_COMMAND } else { 0 };
                    post(BUTTON, action_code(command) | flag, session);
                },
                cx,
            );
            toolbar.hover_hint = Some(hover_hint);
            toolbar.keyboard_hint = Some(keyboard_hint);
            cx.observe_window_activation(window, move |_: &mut Toolbar, window, _| {
                if SESSION.get() == session {
                    if window.is_window_active() { hide_focus_hint(); } else { clear_hover_hint(); }
                }
            }).detach();
            toolbar
        })
    })?;
    let hwnd = hidden_hwnd(&mut cx, handle, "Missing toolbar command HWND")?;
    if unsafe { windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(buttons_lifecycle), 1, 0) } == 0 {
        let error = io::Error::last_os_error();
        let _ = handle.update(&mut cx, |_, window, _| window.remove_window());
        return Err(error.into());
    }
    BUTTONS.set(Some((handle, hwnd)));
    BUTTON_ITEMS.replace(Some(snapshot.clone()));
    // An owned top-level toolbar stays above the canvas even when a stroke
    // reactivates the canvas. Z-order at initial placement alone is not enough.
    let canvas = STATE.with_borrow(|s| s.input);
    if canvas.is_null() { return Err(io::Error::other("Missing canvas owner").into()); }
    set_owner(hwnd, canvas)?;
    refresh_toolbar();
    super::uia_provider::attach_buttons(hwnd, "Highlight", snapshot, SESSION.get())?;
    if let Err(error) = place_toolbar_client(hwnd, origin, width, height) {
        BUTTON_REQUEST.set(None);
        BUTTONS_FOCUS_PENDING.set(None);
        super::uia_provider::detach_buttons(hwnd);
        return Err(error.into());
    }
    Ok(())
}

fn set_owner(hwnd: HWND, owner: HWND) -> io::Result<()> {
    // SAFETY: This top-level window and any non-null owner belong to our GUI thread.
    unsafe {
        windows_sys::Win32::Foundation::SetLastError(0);
        if SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner as isize) == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(0) { return Err(error); }
        }
    }
    Ok(())
}

const TOOLBAR_BUTTONS: [Button; 10] = [Button::Pen, Button::Marker, Button::Rectangle, Button::Ellipse,
    Button::Shape, Button::Palette, Button::Width, Button::Dim, Button::Camera, Button::More];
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
fn shape_menu_origin(code: usize) -> Option<Button> {
    match code {
        32 => Some(Button::Rectangle),
        33 => Some(Button::Ellipse),
        _ => None,
    }
}

#[test]
fn context_menu_messages_keep_the_invoking_figure() {
    for button in [Button::Rectangle, Button::Ellipse] {
        let code = action_code(Action::ShapeMenu(button));
        assert_eq!(shape_menu_origin(code), Some(button));
        assert_eq!(shape_menu_origin(action_code(Action::Activate(button))), None);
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
pub(super) fn refresh_toolbar() {
    if let (Some(mut cx), Some((view,_))) = (UI.with_borrow(Clone::clone), BUTTONS.get()) {
        let state = toolbar_state(POPUP.get().map(|(_, _, anchor)| anchor).or_else(super::toolbar_options::expanded));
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

fn window_rectangles(hwnd: HWND) -> io::Result<(RECT, RECT)> {
    let (mut outer, mut client) = (RECT::default(), RECT::default());
    // SAFETY: The HWND belongs to this thread and both outputs are writable.
    if unsafe { GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 } {
        return Err(io::Error::last_os_error());
    }
    Ok((outer, client))
}

fn position_hidden(hwnd: HWND, x: i32, y: i32, width: i32, height: i32) -> io::Result<()> {
    // SAFETY: The caller owns this HWND. Do not expose or activate it while measuring.
    if unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, SWP_NOACTIVATE | SWP_NOZORDER) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn place_toolbar_client(hwnd: HWND, origin: POINT, width: i32, height: i32) -> io::Result<()> {
    if width <= 0 || height <= 0 {
        return Err(io::Error::other("Invalid toolbar client size"));
    }
    // SAFETY: This is the retained toolbar on its GUI thread.
    unsafe { ShowWindow(hwnd, SW_HIDE); }
    position_hidden(hwnd, origin.x, origin.y, width, height)?;
    let (outer, client) = window_rectangles(hwnd)?;
    let measured = screen_point(hwnd, 0, 0)?;
    // GPUI applies its own WM_NCCALCSIZE insets. The native style alone does
    // not predict them, so measure after moving to the target monitor.
    let dx = measured.x - outer.left;
    let dy = measured.y - outer.top;
    let outer_width = width + (outer.right - outer.left) - client.right;
    let outer_height = height + (outer.bottom - outer.top) - client.bottom;
    position_hidden(hwnd, origin.x - dx, origin.y - dy, outer_width, outer_height)?;
    let (_, client) = window_rectangles(hwnd)?;
    let positioned = screen_point(hwnd, 0, 0)?;
    if (positioned.x, positioned.y, client.right, client.bottom) != (origin.x, origin.y, width, height) {
        return Err(io::Error::other("Could not place toolbar at the requested client bounds"));
    }
    reveal_positioned(hwnd, false)
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_PASSIVE_POPUPS: Cell<bool> = const { Cell::new(false) };
}

fn reveal_positioned(hwnd: HWND, activate: bool) -> io::Result<()> {
    #[cfg(test)]
    let activate = activate && !TEST_PASSIVE_POPUPS.get();
    let affinity = STATE.with_borrow(|state| state.capture_privacy.markup_controls_affinity());
    // SAFETY: The positioned HWND is hidden and belongs to this thread.
    unsafe {
        if let Err(error) = apply_control(hwnd, CaptureControl::Markup, affinity) {
            ShowWindow(hwnd, SW_HIDE);
            return Err(error);
        }
        if SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE) == 0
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

pub(super) fn client_screen_rect(hwnd: HWND) -> io::Result<RECT> {
    let (_, client) = window_rectangles(hwnd)?;
    let origin = screen_point(hwnd, 0, 0)?;
    Ok(RECT { left: origin.x, top: origin.y, right: origin.x + client.right, bottom: origin.y + client.bottom })
}

#[derive(Clone, Copy)]
enum MenuPlacement { Vertical, Palette, CustomColor }

impl MenuPlacement {
    fn for_menu(menu: Menu) -> Self {
        match menu {
            Menu::Palette(_) => Self::Palette,
            Menu::Custom => Self::CustomColor,
            _ => Self::Vertical,
        }
    }
}

/// Calculate the drawn surface independently of the invisible window frame.
fn menu_card_rect(button: RECT, row: RECT, work: RECT, dpi: u32,
    nominal: (i32, i32), placement: MenuPlacement,
) -> io::Result<(RECT, bool)> {
    let px = |value| panel::scale(value, dpi);
    let margin = px(panel::CARD_HORIZONTAL_MARGIN);
    let (min_x, max_x) = (work.left + margin, work.right - margin);
    let vertical_margin = px(panel::CARD_VERTICAL_MARGIN);
    let (min_y, max_y) = (work.top + vertical_margin, work.bottom - vertical_margin);
    let (nominal_width, nominal_height) = nominal;
    let vertical_gap = px(panel::CARD_VERTICAL_GAP);
    let (above, below) = (row.top - vertical_gap - min_y, max_y - row.bottom - vertical_gap);
    let palette = matches!(placement, MenuPlacement::Palette);
    if !matches!(placement, MenuPlacement::Vertical)
        && above.max(below) < nominal_height && nominal_height <= max_y - min_y
    {
        let side_gap = px(panel::CARD_SIDE_GAP);
        let right = row.right + side_gap;
        let left = row.left - side_gap - nominal_width;
        let x = if right >= min_x && right + nominal_width <= max_x { Some(right) }
            else if left >= min_x && left + nominal_width <= max_x { Some(left) } else { None };
        if let Some(x) = x {
            let y = (row.top + (row.bottom - row.top - nominal_height).div_euclid(2)).clamp(min_y, max_y - nominal_height);
            return Ok((RECT { left: x, top: y, right: x + nominal_width, bottom: y + nominal_height }, true));
        }
    }
    let compact = palette && above.max(below) < nominal_height;
    let gap = if compact { px(4) } else { vertical_gap };
    let top_edge = (row.top - gap).min(max_y);
    let bottom_edge = (row.bottom + gap).max(min_y);
    let above = top_edge - min_y;
    let below = max_y - bottom_edge;
    let min_width = if palette { nominal_width } else { px(112) };
    let place_below = below >= nominal_height || (above < nominal_height && below >= above);
    let width = (if compact { px(224) } else { nominal_width }).min(max_x - min_x);
    let height = nominal_height.min(if place_below { below } else { above });
    if width < min_width || height < px(34) {
        return Err(io::Error::other("Menu controls do not fit next to the toolbar"));
    }
    let left = (button.left + (button.right - button.left - width) / 2).clamp(min_x, max_x - width);
    let top = if place_below { bottom_edge } else { top_edge - height };
    Ok((RECT { left, top, right: left + width, bottom: top + height }, place_below))
}

fn position_menu_card(hwnd: HWND, button: RECT, row: RECT, work: RECT, dpi: u32,
    nominal: (i32, i32), placement: MenuPlacement,
) -> io::Result<bool> {
    let (card, below) = menu_card_rect(button, row, work, dpi, nominal, placement)?;
    position_exact_client(hwnd, card)?;
    Ok(below)
}

fn position_exact_client(hwnd: HWND, card: RECT) -> io::Result<()> {
    position_hidden(hwnd, card.left, card.top, card.right - card.left, card.bottom - card.top)?;
    position_using_current_frame(hwnd, card)
}

pub(super) fn reflow_toolbar_client(hwnd: HWND, card: RECT, work: RECT) -> io::Result<()> {
    let current = client_screen_rect(hwnd)?;
    let edges = |r: RECT| (r.left, r.top, r.right, r.bottom);
    let moved = edges(current) != edges(card);
    let work_changed = TOOLBAR_WORK.get().is_none_or(|old| edges(old) != edges(work));
    if !moved && !work_changed { return Ok(()); }
    let session = SESSION.get();
    let restore_hint = HINT_TARGET.get().is_some_and(|(_, source)| source == InputSource::Keyboard)
        || WORK_REFLOW.get() == Some((session, true));
    clear_hover_hint();
    // The surviving toolbar must keep its native focus; resize it in one move.
    if moved { position_using_current_frame(hwnd, card)?; }
    if SESSION.get() != session { return Ok(()); }
    TOOLBAR_WORK.set(Some(work));
    WORK_REFLOW.set(Some((session, restore_hint)));
    if let (Some(mut cx), Some((view, _))) = (UI.with_borrow(Clone::clone), BUTTONS.get()) {
        let _ = view.update(&mut cx, |_, w, _| w.refresh());
    }
    Ok(())
}

fn position_using_current_frame(hwnd: HWND, card: RECT) -> io::Result<()> {
    let (width, height) = (card.right - card.left, card.bottom - card.top);
    let (outer, client) = window_rectangles(hwnd)?;
    let origin = screen_point(hwnd, 0, 0)?;
    position_hidden(hwnd, card.left - (origin.x - outer.left), card.top - (origin.y - outer.top),
        width + outer.right - outer.left - client.right, height + outer.bottom - outer.top - client.bottom)?;
    let actual = client_screen_rect(hwnd)?;
    if (actual.left, actual.top, actual.right, actual.bottom) != (card.left, card.top, card.right, card.bottom) {
        return Err(io::Error::other("Popup did not reach its requested client rectangle"));
    }
    Ok(())
}

fn dimming_card_rect(button: RECT, row: RECT, work: RECT, width: i32, height: i32, dpi: u32) -> io::Result<RECT> {
    let (card, _) = menu_card_rect(button, row, work, dpi, (width, height), MenuPlacement::Vertical)?;
    // Unlike an ink menu, the slider has no scroll viewport. Do not show a
    // clipped control or overlap the row when the full height cannot fit.
    if card.bottom - card.top != height {
        return Err(io::Error::other("Dimming does not fit above or below the toolbar"));
    }
    Ok(card)
}

pub(super) fn place_dimming_client(
    hwnd: HWND, toolbar: HWND, button: RECT, width: i32, height: i32, dpi: u32,
) -> io::Result<()> {
    position_dimming_client(hwnd, client_screen_rect(toolbar)?, button, toolbar_popup_work(button)?, width, height, dpi)?;
    reveal_positioned(hwnd, true)
}

fn position_dimming_client(
    hwnd: HWND, toolbar: RECT, button: RECT, work: RECT, width: i32, height: i32, dpi: u32,
) -> io::Result<()> {
    position_exact_client(hwnd, dimming_card_rect(button, toolbar, work, width, height, dpi)?)
}

pub(super) fn reflow_dimming_client(hwnd: HWND, toolbar: HWND, button: RECT, work: RECT, dpi: u32) -> io::Result<()> {
    use crate::ui::toolbar_options::{DIMMING_HEIGHT, DIMMING_WIDTH};
    let card = dimming_card_rect(button, client_screen_rect(toolbar)?, work,
        panel::scale(DIMMING_WIDTH, dpi), panel::scale(DIMMING_HEIGHT, dpi), dpi)?;
    position_using_current_frame(hwnd, card)
}

#[test]
#[ignore = "positions an owned GPUI popup without showing it or capturing pixels"]
fn dimming_popup_measures_client_and_preserves_narrow_margins() {
    use crate::ui::{settings::Language, toolbar_options::{DIMMING_HEIGHT, DIMMING_WIDTH, Options}};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};

    // SAFETY: The DPI context applies only to this fixture's thread.
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!previous.is_null());
    gpui::Application::new().run(|cx| {
        let handle = cx.open_window(options(), |w, cx| cx.new(|cx| Options::new(30, Language(false), false, |_| Some(0.), |_| {}, w, cx))).unwrap();
        let hwnd = handle.update(cx, |_, w, _| settings_window::hwnd(w).unwrap()).unwrap();
        let (original, _) = window_rectangles(hwnd).unwrap();
        let work = popup_work_area(original).unwrap();
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        assert_ne!(dpi, 0);
        let scale = |value| panel::scale(value, dpi);
        let toolbar = RECT { left: work.left + scale(20), right: work.left + scale(160), top: work.top + scale(20), bottom: work.top + scale(66) };
        let button = RECT { left: toolbar.left + scale(82), right: toolbar.left + scale(118), ..toolbar };
        let target = (scale(DIMMING_WIDTH), scale(DIMMING_HEIGHT));
        position_hidden(hwnd, toolbar.left, toolbar.bottom, target.0, target.1).unwrap();
        let (_, baseline) = window_rectangles(hwnd).unwrap();
        let frame_width = target.0 - baseline.right;
        let frame_height = target.1 - baseline.bottom;
        assert!(frame_width > 0 || frame_height > 0, "outer sizing did not reproduce the defect");
        position_dimming_client(hwnd, toolbar, button, work, target.0, target.1, dpi).unwrap();
        let client = client_screen_rect(hwnd).unwrap();
        assert_eq!((client.right - client.left, client.bottom - client.top), target);
        assert_eq!(client.top, toolbar.bottom + scale(6));
        let narrow = RECT { right: work.left + scale(222), ..work };
        position_dimming_client(hwnd, toolbar, button, narrow, target.0, target.1, dpi).unwrap();
        let (_, client) = window_rectangles(hwnd).unwrap();
        let origin = screen_point(hwnd, 0, 0).unwrap();
        let margin = scale(4);
        assert_eq!((origin.x, origin.x + client.right), (narrow.left + margin, narrow.right - margin));
        assert_eq!((client.right, client.bottom), (narrow.right - narrow.left - 2 * margin, target.1));
        if dpi == 216 {
            assert_eq!(client.right, 482);
            let rail = f64::from(client.right) * 96. / f64::from(dpi) - 58.;
            assert!((rail - 156.).abs() < 0.5, "unexpected rail width: {rail} DIP");
        }
        assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
        eprintln!("dimming dpi={dpi} baseline={}x{} full={}x{} narrow={}x{} frame={}x{}", baseline.right, baseline.bottom, target.0, target.1, client.right, client.bottom, frame_width, frame_height);
        cx.quit();
    });
    unsafe { SetThreadDpiAwarenessContext(previous) };
}

#[cfg(test)]
pub(super) fn open_dimming_endpoint_fixture(
    cx: &mut AsyncApp,
    emit: impl Fn(crate::ui::toolbar_options::Event) + 'static,
) -> io::Result<(WindowHandle<crate::ui::toolbar_options::Options>, HWND)> {
    use crate::ui::toolbar_options::{DIMMING_HEIGHT, DIMMING_WIDTH, Options};
    let view = cx.open_window(options(), move |w, cx| cx.new(|cx| Options::new(
        1, settings_window::language(), true,
        |w| client_screen_rect(settings_window::hwnd(w)?).ok().map(|r| r.left as f32),
        emit, w, cx,
    ))).map_err(io::Error::other)?;
    let hwnd = view.update(cx, |_, w, _| settings_window::hwnd(w)).map_err(io::Error::other)?
        .ok_or_else(|| io::Error::other("fixture Dimming HWND unavailable"))?;
    let work = popup_work_area(client_screen_rect(hwnd)?)?;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let px = |n| panel::scale(n, dpi);
    let width = px(DIMMING_WIDTH);
    let height = px(DIMMING_HEIGHT);
    let x = work.left + (work.right - work.left - width) / 2;
    let y = work.top + (work.bottom - work.top - height) / 2;
    if dpi == 0 || width > work.right - work.left || height > work.bottom - work.top {
        return Err(io::Error::other("fixture Dimming does not fit the work area"));
    }
    position_exact_client(hwnd, RECT { left: x, top: y, right: x + width, bottom: y + height })?;
    reveal_positioned(hwnd, true)?;
    Ok((view, hwnd))
}

#[test]
#[ignore = "addresses mouse messages to an owned slider; does not write settings"]
fn dimming_stationary_release_survives_a_client_move_and_resize() {
    use crate::ui::{settings::Language, toolbar_options::{DIMMING_HEIGHT, DIMMING_WIDTH, Event, Options}};
    use std::{cell::RefCell, rc::Rc, time::Duration};

    let result = Rc::new(RefCell::new(None));
    let observed = result.clone();
    gpui::Application::new().run(move |cx| {
        let saves = Rc::new(RefCell::new(Vec::new()));
        let previews = Rc::new(RefCell::new(Vec::new()));
        let output = saves.clone();
        let live = previews.clone();
        let view = cx.open_window(options(), move |w, cx| cx.new(|cx| Options::new(
            30, Language(false), false,
            |w| client_screen_rect(settings_window::hwnd(w)?).ok().map(|rect| rect.left as f32),
            move |event| match event {
                Event::Save(n) => output.borrow_mut().push(n),
                Event::Preview(n) => live.borrow_mut().push(n),
                _ => (),
            }, w, cx,
        ))).unwrap();
        let hwnd = view.update(cx, |_, w, _| settings_window::hwnd(w).unwrap()).unwrap();
        let work = popup_work_area(client_screen_rect(hwnd).unwrap()).unwrap();
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let px = move |n| panel::scale(n, dpi);
        let initial = RECT { left: work.left + px(120), top: work.top + px(115),
            right: work.left + px(120) + px(DIMMING_WIDTH), bottom: work.top + px(115) + px(DIMMING_HEIGHT) };
        position_exact_client(hwnd, initial).unwrap();
        reveal_positioned(hwnd, true).unwrap();
        cx.spawn(async move |cx| {
            let send = |msg, x: i32, y: i32| {
                let packed = (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize;
                // Only the fixture HWND is addressed; the physical cursor is untouched.
                unsafe { SendMessageW(hwnd, msg, usize::from(matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE)), packed); }
            };
            let shifted = RECT { left: initial.left + px(40), right: initial.right + px(40), ..initial };
            let narrowed = RECT { right: initial.left + px(214), ..initial };
            let mut gestures = Vec::new();
            for (card, endpoint, direction) in [
                (shifted, None, 0), (narrowed, None, 0),
                (narrowed, Some(185), 0), (narrowed, Some(29), 0),
                (shifted, None, -1), (shifted, None, 1),
                (narrowed, None, -1), (narrowed, None, 1),
            ] {
                position_using_current_frame(hwnd, initial).unwrap();
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let (x, y) = (px(125), px(57));
                send(WM_LBUTTONDOWN, x, y);
                position_using_current_frame(hwnd, card).unwrap();
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let stationary_x = x + initial.left - card.left;
                let first_preview = previews.borrow().len();
                send(WM_MOUSEMOVE, stationary_x, y);
                let release_x = if let Some(endpoint) = endpoint {
                    let endpoint = px(endpoint);
                    send(WM_MOUSEMOVE, endpoint, y);
                    endpoint
                } else if direction != 0 {
                    send(WM_MOUSEMOVE, stationary_x + direction * px(1), y);
                    let end = stationary_x + direction * px(8);
                    send(WM_MOUSEMOVE, end, y);
                    end
                } else { stationary_x };
                send(WM_LBUTTONUP, release_x, y);
                gestures.push((saves.borrow().last().copied(), previews.borrow()[first_preview..].to_vec()));
            }
            observed.replace(Some(gestures));
            let _ = cx.update(|app| app.quit());
        }).detach();
    });
    let gestures = result.take().expect("fixture did not finish");
    assert_eq!(&gestures[..4], &[(Some(30), vec![]), (Some(30), vec![]),
        (Some(60), vec![60]), (Some(0), vec![0])]);
    for ((saved, previews), direction) in gestures[4..].iter().zip([-1, 1, -1, 1]) {
        assert!(!previews.is_empty(), "no preview after continued movement");
        let mut previous = 30;
        for &value in previews {
            assert!(if direction < 0 { value <= previous } else { value >= previous });
            previous = value;
        }
        assert_eq!(*saved, Some(previous));
    }
}

#[test]
fn side_palette_preserves_dimming_below_the_same_toolbar() {
    use crate::ui::{ink_menu::{PALETTE_WIDTH, PALETTE_HEIGHT}, toolbar_options::{DIMMING_WIDTH, DIMMING_HEIGHT}};
    for (dpi, width, heights) in [(96, 636, 145..148), (216, 1431, 328..334)] {
        let px = |n| panel::scale(n, dpi);
        for height in heights {
            let work = RECT { left: -width, top: -20, right: 0, bottom: height - 20 };
            let row = super::toolbar_rect(work, dpi).unwrap();
            assert_eq!((row.left - work.left, row.top - work.top), (px(12), px(6)));
            let button = |x| RECT { left: row.left + px(x), right: row.left + px(x + 36), ..row };
            let (palette, _) = menu_card_rect(button(208), row, work, dpi,
                (px(PALETTE_WIDTH), px(PALETTE_HEIGHT)), MenuPlacement::Palette).unwrap();
            assert_eq!((palette.left - row.right, palette.right - palette.left, palette.bottom - palette.top),
                (px(8), px(202), px(89)));
            assert!(palette.right <= work.right - px(4) && palette.top >= work.top + px(1) && palette.bottom <= work.bottom - px(1));
            let dim = dimming_card_rect(button(288), row, work, px(DIMMING_WIDTH), px(DIMMING_HEIGHT), dpi).unwrap();
            assert_eq!((dim.top - row.bottom, dim.right - dim.left, dim.bottom - dim.top), (px(6), px(250), px(86)));
            assert!(dim.bottom <= work.bottom - px(1));
        }
    }
}

#[test]
fn dimming_card_centers_under_button_but_clears_the_toolbar() {
    let button = RECT { left: 448, top: 205, right: 484, bottom: 241 };
    let toolbar = RECT { left: 155, top: 198, right: 538, bottom: 244 };
    let work = RECT { left: 0, top: 0, right: 800, bottom: 600 };
    let edges = |r: RECT| (r.left, r.top, r.right, r.bottom);
    let card = |work| dimming_card_rect(button, toolbar, work, 250, 86, 96).map(edges);
    assert_eq!(card(work).unwrap(), (341, 250, 591, 336));
    assert_eq!(card(RECT { bottom: 280, ..work }).unwrap(), (341, 106, 591, 192));
    assert_eq!(card(RECT { right: 500, ..work }).unwrap(), (246, 250, 496, 336));
    let shallow = RECT { bottom: 220, ..work };
    let compact_row = RECT { left: 8, top: 2, right: 791, bottom: 97 };
    let tall = RECT { bottom: 325, ..work };
    let card = dimming_card_rect(button, compact_row, tall, 563, 194, 216).unwrap();
    assert_eq!((card.top - compact_row.bottom, card.bottom - card.top), (14, 194));
    assert!(dimming_card_rect(button, compact_row, shallow, 563, 194, 216).is_err());
}

pub(super) fn place(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, activate: bool) -> io::Result<()> {
    let affinity = STATE.with_borrow(|state| state.capture_privacy.markup_controls_affinity());
    // SAFETY: The top-level GPUI window is owned by this thread. Set affinity before exposing it.
    unsafe {
        // GPUI uses DirectComposition rather than WS_EX_LAYERED. The getter
        // cannot verify this HWND; the actual capture must be checked separately.
        if let Err(error) = apply_control(hwnd, CaptureControl::Markup, affinity) {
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

// A changed row is published during toolbar rendering. Reconcile the floating
// menu after that render, outside both root-view borrows. A queued reflow must
// never act on a replacement menu or reactivate one after focus left it.
fn queue_overflow_reflow(session: isize) {
    let reflow = WORK_REFLOW.take().filter(|(origin, _)| *origin == session);
    let restore_hint = reflow.is_some_and(|(_, restore)| restore);
    let menu_generation = POPUP.get().map(|(_, id, _)| id);
    let dim_generation = super::toolbar_options::generation();
    if reflow.is_none() && menu_generation.is_none() && dim_generation.is_none() { return; }
    let hint_revision = HOVER_REVISION.get();
    let Some(cx) = UI.with_borrow(Clone::clone) else { return };
    cx.spawn(async move |cx| {
        if SESSION.get() != session { return; }
        let work = reflow.and_then(|_| TOOLBAR_WORK.get());
        let Some((toolbar, hwnd)) = BUTTONS.get() else { return };
        let Ok(hidden) = toolbar.update(cx, |view, window, _| view.overflow(window)) else { return };
        if let Some(id) = dim_generation {
            super::toolbar_options::reflow(cx, id, hwnd, &hidden, work);
        }
        let Some((menu, generation, anchor)) = POPUP.get() else {
            if restore_hint && HOVER_REVISION.get() == hint_revision
                && unsafe { GetForegroundWindow() == hwnd && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() == hwnd }
            {
                let focused = BUTTON_ITEMS.with_borrow(|slot| {
                    slot.as_ref()?.lock().ok()?.as_ref()?.iter().find(|i| i.focused).map(|i| i.button)
                });
                if let Some(button) = focused {
                    let _ = cx.update(|app| keyboard_hint(button, app));
                }
            }
            return;
        };
        if menu_generation != Some(generation) || unsafe { GetForegroundWindow() != AUTOMATION_HWND.get() } { return; }
        let Ok((kind, commands, focused, parent)) = menu.update(cx, |view, window, _| {
            (view.menu(), view.overflow_commands(), view.focused_choice(window), view.overflow_parent)
        }) else { return };
        let focus = match (commands, focused, parent) {
            (Some(commands), choice, _) if !commands.into_iter().flatten().eq(hidden.iter().copied()) => {
                match choice { Some(Choice::Overflow(button)) => Some(button), _ => None }
            }
            (None, _, Some(button)) if !hidden.contains(&button) => Some(button),
            (None, _, None) if hidden.contains(&anchor) => Some(anchor),
            _ => {
                let Some(work) = work else { return };
                let Ok(button) = toolbar_anchor(hwnd, anchor) else { return };
                let popup_hwnd = AUTOMATION_HWND.get();
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let (width, height) = kind.nominal_size();
                let result = client_screen_rect(hwnd).and_then(|row| {
                    let (card, _) = menu_card_rect(button, row, work, dpi,
                        (panel::scale(width, dpi), panel::scale(height, dpi)), MenuPlacement::for_menu(kind))?;
                    position_using_current_frame(popup_hwnd, card)
                });
                if SESSION.get() != session || !POPUP.get().is_some_and(|(_, id, _)| id == generation) { return; }
                if let Err(error) = result {
                    eprintln!("Could not reflow ink menu: {error}");
                    if close_popup(cx) && SESSION.get() == session && GENERATION.get() == generation {
                        focus_toolbar(anchor);
                    }
                } else {
                    let _ = menu.update(cx, |view, window, _| view.reveal_focused_row(window));
                }
                return;
            }
        };
        let target = focus.filter(|button| !hidden.contains(button))
            .or_else(|| hidden.is_empty().then_some(Button::Shape));
        if toolbar_anchor(hwnd, target.unwrap_or(Button::More)).is_err() { return; }
        if !close_popup(cx) || SESSION.get() != session || GENERATION.get() != generation { return; }
        if let Some(button) = target {
            focus_toolbar(button);
        } else if let Err(error) = open_overflow(cx, focus) {
            super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, Button::More);
        }
    }).detach();
}

pub(super) fn open_overflow(cx: &mut AsyncApp, focus: Option<Button>) -> gpui::Result<()> {
    let Some((toolbar, _)) = BUTTONS.get() else { return Ok(()) };
    let hidden = toolbar.update(cx, |view, w, _| view.overflow(w))?;
    if hidden.is_empty() || focus.is_some_and(|button| !hidden.contains(&button)) {
        if let Some(button) = focus { focus_toolbar(button); }
        return Ok(());
    }
    let commands = std::array::from_fn(|i| hidden.get(i).copied());
    let dim_enabled = STATE.with_borrow(|s| !s.veil_muted);
    popup(cx, Button::More, Menu::Overflow { commands, dim_enabled, focus })
}

fn popup(cx: &mut AsyncApp, anchor: Button, menu: Menu) -> gpui::Result<()> {
    popup_with_parent(cx, anchor, menu, None)
}

fn popup_with_parent(cx: &mut AsyncApp, anchor: Button, menu: Menu, parent: Option<Button>) -> gpui::Result<()> {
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
            let mut view = InkMenu::new(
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
            );
            view.overflow_parent = parent;
            view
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
            Menu::Width(_) => language.text("Меню толщины", "Stroke width menu"),
            Menu::Overflow { .. } => Button::More.spec(language).1,
        };
        super::uia_provider::attach_ink(popup_hwnd, name, snapshot, generation, session)?;
        AUTOMATION_HWND.set(popup_hwnd);
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let bounds = toolbar_anchor(hwnd, anchor)?;
        let (width, height) = menu.nominal_size();
        let nominal = (panel::scale(width, dpi), panel::scale(height, dpi));
        let below = position_menu_card(popup_hwnd, bounds, client_screen_rect(hwnd)?, toolbar_popup_work(bounds)?, dpi,
            nominal, MenuPlacement::for_menu(menu))?;
        if animate {
            handle.update(cx, |menu, _, cx| menu.start_entrance(below, cx))?;
        }
        buttons.update(cx, |buttons, _, cx| buttons.set_state(toolbar_state(Some(anchor)), cx))?;
        let current = || SESSION.get() == session && POPUP.get().is_some_and(|(_, id, _)| id == generation);
        if current() {
            reveal_positioned(popup_hwnd, true)?;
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
    place_in_work_area(anchor, popup_work_area(anchor)?, width, height)
}

fn toolbar_popup_work(anchor: RECT) -> io::Result<RECT> {
    TOOLBAR_WORK.get().map_or_else(|| popup_work_area(anchor), Ok)
}

fn popup_work_area(anchor: RECT) -> io::Result<RECT> {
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
        Ok(info.rcWork)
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

pub(super) fn close_popup(cx: &mut AsyncApp) -> bool {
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

fn is_repeated_escape(message: u32, key: usize, flags: isize) -> bool {
    message == WM_KEYDOWN
        && key == windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE as usize
        && flags & (1 << 30) != 0
}

unsafe extern "system" fn popup_lifecycle(hwnd: HWND, message: u32, w: usize, l: isize, id: usize, generation: usize) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    // GPUI's unfocused keystroke interceptor does not expose the repeat flag.
    if is_repeated_escape(message, w, l) { return 0; }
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

#[cfg(test)]
pub(super) fn test_resize_toolbar(available: i32) -> io::Result<()> {
    use crate::ui::toolbar_layout::ToolbarLayout;
    let hwnd = buttons_hwnd();
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let layout = ToolbarLayout::for_width(available, dpi, toolbar_state(None).tool)
        .ok_or_else(|| io::Error::other("fixture toolbar does not fit"))?;
    // Resize the already visible fixture without hiding or activating it.
    let (outer, client) = window_rectangles(hwnd)?;
    let width = panel::scale(layout.width(), dpi) + outer.right - outer.left - client.right;
    let height = panel::scale(layout.height(), dpi) + outer.bottom - outer.top - client.bottom;
    position_hidden(hwnd, outer.left, outer.top, width, height)
}

#[cfg(test)]
pub(super) fn test_toolbar_items() -> Option<Vec<crate::ui::toolbar::ToolbarItem>> {
    BUTTON_ITEMS.with_borrow(|slot| slot.as_ref()?.lock().ok()?.clone())
}

#[cfg(test)]
pub(super) fn test_toolbar_has_focus(button: Button) -> bool {
    (unsafe { GetForegroundWindow() == buttons_hwnd() })
        && BUTTON_ITEMS.with_borrow(|slot| {
            slot.as_ref().and_then(|items| items.lock().ok()).is_some_and(|items| {
                items.as_ref().is_some_and(|items| items.iter().any(|item| item.button == button && item.focused))
            })
        })
}

#[cfg(test)]
pub(super) fn test_popup_work_area(anchor: RECT) -> io::Result<RECT> {
    toolbar_popup_work(anchor)
}

#[cfg(test)]
pub(super) fn test_popup_handle() -> Option<WindowHandle<InkMenu>> {
    POPUP.get().map(|(view, _, _)| view)
}

#[cfg(test)]
pub(super) fn buttons_handle() -> Option<WindowHandle<Toolbar>> {
    BUTTONS.get().map(|(view, _)| view)
}

pub(super) fn buttons_hwnd() -> HWND {
    BUTTONS.get().map_or(std::ptr::null_mut(), |(_, hwnd)| hwnd)
}

pub(super) fn history_control(hwnd: HWND) -> bool {
    !hwnd.is_null() && (hwnd == buttons_hwnd() || hwnd == AUTOMATION_HWND.get() || super::toolbar_options::owns(hwnd))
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

use crate::ui::toolbar::Hint;
thread_local! {
    static TOOL_HINT: Cell<Option<(WindowHandle<Hint>, HWND)>> = const { Cell::new(None) };
    static FOCUS_HINT: Cell<Option<(WindowHandle<Hint>, HWND)>> = const { Cell::new(None) };
    static HINT_TARGET: Cell<Option<(Button, InputSource)>> = const { Cell::new(None) };
    static HOVER_REVISION: Cell<u64> = const { Cell::new(0) };
}
#[cfg(test)]
pub(super) fn test_visible_toolbar_hint(cx: &AsyncApp) -> Option<&'static str> {
    let (view, hwnd) = TOOL_HINT.get()?;
    if unsafe { IsWindowVisible(hwnd) } == 0 { return None; }
    view.update(&mut cx.clone(), |hint, _, _| hint.0).ok()
}

fn clear_hover_hint() {
    HOVER_REVISION.set(HOVER_REVISION.get().wrapping_add(1));
    HINT_TARGET.set(None);
    if let Some((_, hwnd)) = TOOL_HINT.get() { unsafe { ShowWindow(hwnd, SW_HIDE); } }
}
fn hover_hint(button: Button, over: bool, cx: &mut gpui::App) {
    if over {
        queue_hint(button, InputSource::Mouse, cx);
    } else if HINT_TARGET.get() == Some((button, InputSource::Mouse)) {
        clear_hover_hint();
    }
}
fn keyboard_hint(button: Button, cx: &mut gpui::App) {
    queue_hint(button, InputSource::Keyboard, cx);
}
fn queue_hint(button: Button, source: InputSource, cx: &mut gpui::App) {
    clear_hover_hint();
    let ticket = begin_hover(button, source);
    let session = SESSION.get();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
        if !hover_current(button, ticket) || SESSION.get() != session { return; }
        if let Err(e) = display_hover_hint(cx, button) { eprintln!("Toolbar hint: {e}"); }
    }).detach();
}
fn begin_hover(button: Button, source: InputSource) -> u64 {
    HINT_TARGET.set(Some((button, source)));
    HOVER_REVISION.get()
}
fn hover_current(button: Button, ticket: u64) -> bool {
    HINT_TARGET.get().is_some_and(|(target, _)| target == button) && HOVER_REVISION.get() == ticket
}
#[test]
fn toolbar_hint_reentry_rejects_first_timer_for_same_button() {
    let a = Button::Pen;
    let first = begin_hover(a, InputSource::Mouse);
    clear_hover_hint();
    let second = begin_hover(a, InputSource::Keyboard);
    assert!(!hover_current(a, first));
    assert!(hover_current(a, second));
    clear_hover_hint();
    assert!(!hover_current(a, second));
}
#[cfg(test)]
thread_local! {
    // Restrict an owned fixture's work area without changing monitor settings.
    static HINT_TEST_WORK_AREA: Cell<Option<RECT>> = const { Cell::new(None) };
}

fn display_hover_hint(cx: &mut AsyncApp, button: Button) -> gpui::Result<()> {
    let toolbar = buttons_hwnd();
    if unsafe { IsWindowVisible(toolbar) } == 0 { return Ok(()); }
    let row = client_screen_rect(toolbar)?;
    let b = toolbar_anchor(toolbar, button)?;
    let name = button.spec(settings_window::language()).1;
    let dpi = unsafe { GetDpiForWindow(toolbar) }.max(96);
    let work = toolbar_popup_work(b)?;
    #[cfg(test)]
    let work = HINT_TEST_WORK_AREA.get().unwrap_or(work);
    let (view, hwnd) = if let Some(pair) = TOOL_HINT.get() { pair } else {
        let view = cx.open_window(options(), |window, cx| cx.new(|cx| {
            cx.observe_window_appearance(window, |_: &mut Hint, _, cx| cx.notify()).detach();
            Hint(name)
        }))?;
        let hwnd = hidden_hwnd(cx, view, "Missing toolbar hint HWND")?;
        if let Err(e) = make_passive(hwnd) {
            let _ = view.update(cx, |_, window, _| window.remove_window());
            return Err(e.into());
        }
        TOOL_HINT.set(Some((view, hwnd)));
        (view, hwnd)
    };
    let (width, height) = view.update(cx, |v, window, cx| {
        v.0 = name;
        cx.notify();
        v.size(window)
    })?;
    let nominal = (panel::scale(width, dpi), panel::scale(height, dpi));
    // SAFETY: Only the retained tooltip on this GUI thread is hidden.
    unsafe { ShowWindow(hwnd, SW_HIDE); }
    let Some(card) = hint_card_rect(row, b, work, dpi, nominal) else { return Ok(()) };
    position_exact_client(hwnd, card)?;
    reveal_positioned(hwnd, false)?;
    Ok(())
}

fn hint_card_rect(row: RECT, button: RECT, work: RECT, dpi: u32, (width, height): (i32, i32)) -> Option<RECT> {
    let margin = panel::scale(4, dpi);
    let gap = panel::scale(6, dpi);
    let min_x = work.left + margin;
    let max_x = work.right - margin - width;
    if min_x > max_x { return None; }
    let fits = |top| top >= work.top + margin && top + height <= work.bottom - margin;
    let top = [row.bottom + gap, row.top - gap - height].into_iter().find(|&top| fits(top))?;
    let left = (button.left + (button.right - button.left - width) / 2).clamp(min_x, max_x);
    Some(RECT { left, top, right: left + width, bottom: top + height })
}
#[test]
fn toolbar_hint_clears_entire_row_at_both_edges_and_middle() {
    let work = RECT { left: -500, right: 0, top: 0, bottom: 400 };
    for top in [10, 340] {
        let row = RECT { left: -500, right: 0, top, bottom: top+50 };
        for left in [-490,-270,-45] {
            let button = RECT { left, right: left+36, top: top+7, bottom: top+43 };
            let tip = hint_card_rect(row, button, work, 96, (200, 30)).unwrap();
            assert!(tip.left >= work.left + 4 && tip.right <= work.right - 4);
            assert!(tip.top >= work.top + 4 && tip.bottom <= work.bottom - 4);
            assert!(tip.top == row.bottom + 6 || tip.bottom == row.top - 6);
        }
    }
}

#[test]
#[ignore = "uses only owned GPUI toolbar and hint windows; no desktop input or capture"]
fn toolbar_hint_window_stays_outside_row_and_passes_hit_test() {
    use crate::ui::settings::Language;
    use crate::ui::toolbar::{TOOLBAR_HEIGHT, TOOLBAR_WIDTH};
    use std::{rc::Rc, time::{Duration, Instant}};

    fn window_rect(hwnd: HWND) -> io::Result<RECT> {
        let mut rect = RECT::default();
        // SAFETY: These rectangles are queried only for this probe's own windows.
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(rect)
    }

    type Commands = Rc<RefCell<Vec<(Action, InputSource)>>>;

    async fn check(cx: &mut AsyncApp, hwnd: HWND, commands: Commands) -> gpui::Result<()> {
        let row = window_rect(hwnd)?;
        let mut work = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let (width, height) = (row.right - row.left, row.bottom - row.top);
        // SAFETY: Monitor queries read the fixture's rectangle and write stack data.
        if unsafe { GetMonitorInfoW(MonitorFromRect(&row, MONITOR_DEFAULTTONEAREST), &mut work) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let work = work.rcWork;
        let require = |ok, why| if ok { Ok(()) } else { Err(io::Error::other(why)) };
        require(work.right - work.left >= width && work.bottom - work.top > 2 * height,
            "fixture does not fit in work area")?;
        for (button, neighbor, x, y, below) in [
            (Button::Pen, Button::Marker, work.left, work.top, true),
            (Button::Palette, Button::Width, work.left + (work.right - work.left - width) / 2, work.top, true),
            (Button::Camera, Button::Dim, work.right - width, work.bottom - height, false),
        ] {
            place(hwnd, x, y, width, height, false)?;
            let started = Instant::now();
            loop {
                if toolbar_anchor(hwnd, button).is_ok() { break; }
                require(started.elapsed() < Duration::from_secs(3), "GPUI did not publish toolbar bounds")?;
                cx.background_executor().timer(Duration::from_millis(16)).await;
            }
            // Pass the same addressed callback the toolbar supplies on hover;
            // no WM_MOUSEMOVE, pointer positioning, or system input is used.
            cx.update(|cx| hover_hint(button, true, cx))?;
            let started = Instant::now();
            let (view, hint) = loop {
                if let Some((view, hint)) = TOOL_HINT.get() {
                    if unsafe { IsWindowVisible(hint) } != 0 { break (view, hint); }
                }
                require(started.elapsed() < Duration::from_secs(3), "toolbar hint was not shown")?;
                cx.background_executor().timer(Duration::from_millis(16)).await;
            };
            let row = client_screen_rect(hwnd)?;
            let tip = client_screen_rect(hint)?;
            let name = button.spec(settings_window::language()).1;
            require(view.update(cx, |v, _, _| v.0 == name)?, "wrong toolbar hint label")?;
            let margin = panel::scale(4, dpi);
            let gap = panel::scale(6, dpi);
            let size = view.update(cx, |v, w, _| v.size(w))?;
            require((tip.right - tip.left, tip.bottom - tip.top) == (panel::scale(size.0, dpi), panel::scale(size.1, dpi)),
                "toolbar hint client does not match shaped text and padding")?;
            require(tip.left >= work.left + margin && tip.right <= work.right - margin
                && tip.top >= work.top + margin && tip.bottom <= work.bottom - margin,
                "toolbar hint missed the work area margins")?;
            if !(if below { tip.top == row.bottom + gap } else { tip.bottom == row.top - gap }) {
                return Err(io::Error::other(format!("hint overlaps toolbar: {button:?}, dpi={dpi}, row=[{},{},{},{}], hint=[{},{},{},{}]",
                    row.left, row.top, row.right, row.bottom, tip.left, tip.top, tip.right, tip.bottom)).into());
            }
            let styles = unsafe { GetWindowLongPtrW(hint, GWL_EXSTYLE) };
            let passive = (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) as isize;
            require(styles & passive == passive && unsafe { GetForegroundWindow() } != hint, "hint is not passive")?;
            // SAFETY: Send only this read-only hit-test message to our own hint.
            require(unsafe { SendMessageW(hint, WM_NCHITTEST, 0, 0) } == HTTRANSPARENT as isize, "hint intercepts hit-test")?;
            eprintln!("hint={button:?} dpi={dpi} side={} row=[{},{},{},{}] hint=[{},{},{},{}]",
                if below { "below" } else { "above" }, row.left, row.top, row.right, row.bottom,
                tip.left, tip.top, tip.right, tip.bottom);
            let (toolbar, _) = BUTTONS.get().ok_or_else(|| io::Error::other("fixture toolbar missing"))?;
            toolbar.update(cx, |view, window, _| view.focus_command(neighbor, window))?;
            commands.borrow_mut().clear();
            // Update the window without borrowing its root entity across event dispatch.
            gpui::AnyWindowHandle::from(toolbar).update(cx, |_, window, cx| {
                window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
            })?;
            require(commands.borrow().as_slice() == [(Action::Activate(neighbor), InputSource::Keyboard)],
                "addressed GPUI key did not issue exactly the neighboring command")?;
            require(unsafe { IsWindowVisible(hint) } != 0, "hint disappeared during addressed key dispatch")?;
            eprintln!("hint={button:?} addressed Enter on neighbor={neighbor:?} issued one command");
            cx.update(|cx| hover_hint(button, false, cx))?;
            require(unsafe { IsWindowVisible(hint) } == 0, "hint stayed visible after leave")?;
        }

        let button = Button::Camera;
        let (_, hint) = TOOL_HINT.get().ok_or_else(|| io::Error::other("no retained hint"))?;
        let room = panel::scale(30, dpi) + panel::scale(6, dpi) + panel::scale(4, dpi);
        place(hwnd, work.right - width, work.top + (work.bottom - work.top - height) / 2, width, height, false)?;
        let row = client_screen_rect(hwnd)?;
        let limited_area = |above, below| RECT {
            left: work.left,
            right: work.right,
            top: row.top - above,
            bottom: row.bottom + below,
        };
        let mut display_in = |area: RECT| -> gpui::Result<()> {
            require(area.top >= work.top && area.bottom <= work.bottom, "test area exceeds real work area")?;
            HINT_TEST_WORK_AREA.set(Some(area));
            let result = display_hover_hint(cx, button);
            HINT_TEST_WORK_AREA.set(None);
            result
        };
        let flip = limited_area(room, room - 1);
        display_in(flip)?;
        let tip = client_screen_rect(hint)?;
        require(unsafe { IsWindowVisible(hint) } != 0, "hint did not appear on the other side")?;
        require(tip.bottom == row.top - panel::scale(6, dpi) && tip.top == flip.top + panel::scale(4, dpi),
            "hint missed the gap or margin after flipping sides")?;
        display_in(limited_area(room - 1, room - 1))?;
        require(unsafe { IsWindowVisible(hint) } == 0, "hint shown although the card fits on neither side")?;
        eprintln!("hint flips at {room}px of clearance and stays hidden with one pixel less on both sides");
        Ok(())
    }

    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let snapshot: ButtonsSnapshot = Arc::new(Mutex::new(None));
        let published = snapshot.clone();
        let mut opts = options();
        opts.window_bounds = Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(None,
            gpui::size(gpui::px(TOOLBAR_WIDTH as f32), gpui::px(TOOLBAR_HEIGHT as f32)), cx)));
        let commands: Commands = Rc::default();
        let issued = commands.clone();
        let handle = cx.open_window(opts, |_, cx| cx.new(|cx| Toolbar::new(
            Language(false), toolbar_state(None), settings_window::automation_client_size,
            move |items| *published.lock().unwrap() = Some(items),
            move |action, source| issued.borrow_mut().push((action, source)), cx,
        ))).unwrap();
        let hwnd = handle.update(cx, |_, w, _| settings_window::hwnd(w).unwrap()).unwrap();
        // Keep the fixture non-activating. This does not alter DPI or the work area.
        let rect = window_rect(hwnd).unwrap();
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        place(hwnd, rect.left, rect.top, panel::scale(TOOLBAR_WIDTH, dpi), panel::scale(TOOLBAR_HEIGHT, dpi), false).unwrap();
        BUTTONS.set(Some((handle, hwnd)));
        BUTTON_ITEMS.replace(Some(snapshot));
        let address = hwnd as usize;
        cx.spawn(async move |cx| {
            let result = check(cx, address as HWND, commands).await.map_err(|e| format!("{e:#}"));
            clear_hover_hint();
            if let Some((hint, _)) = TOOL_HINT.take() {
                let _ = hint.update(cx, |_, w, _| w.remove_window());
            }
            BUTTONS.set(None);
            BUTTON_ITEMS.replace(None);
            *output.borrow_mut() = Some(result);
            let _ = cx.update(|cx| cx.quit());
        }).detach();
    });
    assert_eq!(result.borrow().as_ref(), Some(&Ok(())));
}

#[test]
#[ignore = "opens an owned GPUI toolbar without input or capture"]
fn toolbar_client_size_matches_layout_after_measured_frame_compensation() {
    use crate::ui::{settings::Language, toolbar::{TOOLBAR_HEIGHT, TOOLBAR_WIDTH}};
    use std::{rc::Rc, time::{Duration, Instant}};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};

    fn measure(hwnd: HWND) -> io::Result<(RECT, RECT)> {
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        // SAFETY: The fixture belongs to this GUI thread and the outputs are writable.
        if unsafe { GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 } {
            return Err(io::Error::last_os_error());
        }
        Ok((outer, client))
    }

    async fn check(cx: &mut AsyncApp, view: WindowHandle<Toolbar>, hwnd: HWND, snapshot: ButtonsSnapshot, target: (i32, i32)) -> gpui::Result<()> {
        let (outer, client) = measure(hwnd)?;
        let origin = screen_point(hwnd, 0, 0)?;
        let frame = [origin.x - outer.left, origin.y - outer.top,
            outer.right - origin.x - client.right, outer.bottom - origin.y - client.bottom];
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if (client.right, client.bottom) == target || frame.iter().any(|&v| v < 0) {
            return Err(io::Error::other("fixture did not reproduce a smaller client rectangle").into());
        }
        place_toolbar_client(hwnd, POINT { x: outer.left, y: outer.top }, target.0, target.1)?;
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return Err(io::Error::other("corrected toolbar was not shown").into());
        }
        let (_, corrected) = measure(hwnd)?;
        let corrected_origin = screen_point(hwnd, 0, 0)?;
        if (corrected.right, corrected.bottom) != target || corrected_origin.x != outer.left || corrected_origin.y != outer.top {
            return Err(io::Error::other("measured compensation did not preserve the target client rectangle").into());
        }
        let bounds = await_bounds(cx, &snapshot, target, dpi).await?;
        check_nominal(&bounds, target, dpi)?;
        eprintln!("dpi={dpi} baseline={}x{} frame={frame:?} corrected={target:?} nine squares with 4 DIP padding + 1 DIP border", client.right, client.bottom);

        if std::env::var_os("HIGHLIGHT_TEST_TOOLBAR_NARROW").is_some() {
            if dpi != 216 {
                return Err(io::Error::other(format!("narrow control requires 216 DPI, got {dpi}")).into());
            }
            let layout = crate::ui::toolbar_layout::ToolbarLayout::full_row_for_width(800, dpi)
                .ok_or_else(|| io::Error::other("all nine commands must fit at 800 px"))?;
            let narrow = (panel::scale(layout.width(), dpi), panel::scale(layout.height(), dpi));
            assert_eq!(narrow, (783, 95));
            place_toolbar_client(hwnd, corrected_origin, narrow.0, narrow.1)?;
            let (_, client) = window_rectangles(hwnd)?;
            if (client.right, client.bottom) != narrow || unsafe { GetDpiForWindow(hwnd) } != dpi {
                return Err(io::Error::other("narrow control changed the DPI or missed its target size").into());
            }
            let small = await_bounds(cx, &snapshot, narrow, dpi).await?;
            let widths: Vec<_> = small.iter().map(|b| b[2] - b[0]).collect();
            let actual_gaps = gaps(&small);
            eprintln!("available_px=800 compact_client={narrow:?} dpi={dpi} widths_px={widths:?} gaps_px={actual_gaps:?}");
            let near_px = |a: f64, b: f64| (a - b).abs() <= 1.0;
            if small.len() != 9
                || !small.iter().all(|b| near_px(b[2] - b[0], 72.) && near_px(b[3] - b[1], 72.)
                    && near_px(b[1], 11.25) && near_px(f64::from(narrow.1) - b[3], 11.25))
                || !near_px(small[0][0], 11.25)
                || !near_px(f64::from(narrow.0) - small[8][2], 11.25)
                || !actual_gaps.iter().zip(gaps(&bounds)).all(|(&a, b)| near_px(a, b))
            {
                return Err(io::Error::other(format!("compact toolbar clips targets or changes gaps: {small:?}")).into());
            }

            view.update(cx, |toolbar, window, _| toolbar.focus_command(Button::Dim, window))?;
            for (available, expected) in [(782, vec![Button::Shape, Button::Dim]),
                (701, vec![Button::Shape, Button::Dim, Button::Camera]),
                (500, vec![Button::Shape, Button::Dim, Button::Camera, Button::Ellipse, Button::Rectangle])]
            {
                let layout = crate::ui::toolbar_layout::ToolbarLayout::for_width(available, dpi, Button::Pen).unwrap();
                let size = (panel::scale(layout.width(), dpi), panel::scale(layout.height(), dpi));
                place_toolbar_client(hwnd, corrected_origin, size.0, size.1)?;
                let compact = await_bounds(cx, &snapshot, size, dpi).await?;
                {
                    let snapshot = snapshot.lock().unwrap();
                    let items = snapshot.as_ref().unwrap();
                    assert_eq!(items.iter().map(|i| i.button).collect::<Vec<_>>(), layout.buttons().collect::<Vec<_>>());
                    assert_eq!(items.iter().find(|i| i.focused).map(|i| i.button), Some(Button::More));
                    assert!(compact.iter().all(|b| near_px(b[2] - b[0], 72.) && near_px(b[3] - b[1], 72.)));
                }
                assert_eq!(view.update(cx, |toolbar, window, _| toolbar.overflow(window))?, expected);
            }
            place_toolbar_client(hwnd, corrected_origin, target.0, target.1)?;
            let restored = await_bounds(cx, &snapshot, target, dpi).await?;
            assert_eq!(snapshot.lock().unwrap().as_ref().unwrap().iter().find(|i| i.focused).map(|i| i.button), Some(Button::Dim));
            check_nominal(&restored, target, dpi)?;
            if restored != bounds {
                return Err(io::Error::other("restoring width did not restore all button geometry").into());
            }
            eprintln!("restored client={target:?} gaps_px={:?}", gaps(&restored));
        }
        Ok(())
    }

    async fn await_bounds(cx: &AsyncApp, snapshot: &ButtonsSnapshot, target: (i32, i32), dpi: u32) -> io::Result<Vec<[f64; 4]>> {
        let started = Instant::now();
        loop {
            let edges = snapshot.lock().unwrap().as_ref().and_then(|items| {
                items.iter().map(|item| {
                    let painted = (*item.bounds.lock().unwrap())?;
                    (painted.client_size == [target.0 as f64, target.1 as f64]
                        && (painted.dpi - f64::from(dpi)).abs() < 0.1).then_some(painted.edges)
                }).collect::<Option<Vec<_>>>()
            });
            if let Some(edges) = edges { return Ok(edges); }
            if started.elapsed() > Duration::from_secs(3) {
                return Err(io::Error::other("no paint at the requested client size"));
            }
            cx.background_executor().timer(Duration::from_millis(16)).await;
        }
    }

    fn gaps(bounds: &[[f64; 4]]) -> Vec<f64> {
        bounds.windows(2).map(|pair| pair[1][0] - pair[0][2]).collect()
    }

    fn check_nominal(bounds: &[[f64; 4]], target: (i32, i32), dpi: u32) -> io::Result<()> {
        let scale = f64::from(dpi) / 96.;
        let near_px = |actual: f64, expected: f64| (actual - expected).abs() <= 1.0;
        if bounds.len() != 9 || !bounds.iter().all(|b| near_px(b[2] - b[0], 36. * scale)
            && near_px(b[3] - b[1], 36. * scale) && near_px(b[1], 5. * scale)
            && near_px(f64::from(target.1) - b[3], 5. * scale))
            || !near_px(bounds[0][0], 5. * scale)
            || !near_px(f64::from(target.0) - bounds[8][2], 5. * scale)
        {
            return Err(io::Error::other(format!("incorrect layout at {dpi} DPI: {bounds:?}")));
        }
        let actual = gaps(bounds);
        for (gap, expected) in actual.iter().zip([4., 4., 4., 13., 4., 4., 4., 13.]) {
            if !near_px(*gap, expected * scale) {
                return Err(io::Error::other(format!("incorrect toolbar gaps at {dpi} DPI: {actual:?}")));
            }
        }
        Ok(())
    }

    // SAFETY: Change only the test thread's DPI context before creating owned HWNDs.
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!previous.is_null());
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let snapshot: ButtonsSnapshot = Arc::new(Mutex::new(None));
        let published = snapshot.clone();
        let handle = cx.open_window(options(), move |_, cx| cx.new(|cx| Toolbar::new(
            Language(false), toolbar_state(None), settings_window::automation_client_size,
            move |items| *published.lock().unwrap() = Some(items), |_, _| {}, cx,
        ))).unwrap();
        let hwnd = handle.update(cx, |_, w, _| settings_window::hwnd(w).unwrap()).unwrap();
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        assert_ne!(dpi, 0);
        let target = (panel::scale(TOOLBAR_WIDTH, dpi), panel::scale(TOOLBAR_HEIGHT, dpi));
        let (outer, _) = measure(hwnd).unwrap();
        place(hwnd, outer.left, outer.top, target.0, target.1, false).unwrap();
        cx.spawn(async move |cx| {
            *output.borrow_mut() = Some(check(cx, handle, hwnd, snapshot, target).await.map_err(|e| format!("{e:#}")));
            let _ = cx.update(|cx| cx.quit());
        }).detach();
    });
    unsafe { SetThreadDpiAwarenessContext(previous) };
    assert_eq!(result.borrow().as_ref(), Some(&Ok(())));
}

#[test]
#[ignore = "opens owned GPUI style and overflow windows without input or capture"]
fn narrow_menu_cards_keep_margins_and_show_last_row() {
    use crate::ui::settings::Language;
    use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};

    async fn check(cx: &mut AsyncApp) -> gpui::Result<()> {
        let style = crate::core::Style::default().shape;
        let commands = [Some(Button::Shape), Some(Button::Dim), Some(Button::Camera),
            Some(Button::Ellipse), Some(Button::Rectangle), None];
        for (menu, last) in [
            (Menu::Shape(style), Choice::Fill(crate::core::ShapeFill::None)),
            (Menu::Overflow { commands, dim_enabled: true, focus: None }, Choice::Overflow(Button::Rectangle)),
        ] {
            let snapshot: InkSnapshot = Arc::new(Mutex::new(None));
            let published = snapshot.clone();
            let handle = cx.open_window(WindowOptions {
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                ..options()
            }, move |w, cx| cx.new(|cx| InkMenu::new(menu, false, Language(true),
                settings_window::automation_client_size, move |items| *published.lock().unwrap() = items,
                |_| {}, w, cx)))?;
            let hwnd = handle.update(cx, |_, w, _| settings_window::hwnd(w))?
                .ok_or_else(|| io::Error::other("missing fixture HWND"))?;
            let (outer, _) = window_rectangles(hwnd)?;
            let monitor = popup_work_area(outer)?;
            if unsafe { GetDpiForWindow(hwnd) } != 216 {
                return Err(io::Error::other("F500 menu fixture requires 216 DPI").into());
            }
            let (x, y) = (monitor.left, monitor.top);
            let work = RECT { left: x, top: y, right: x + 500, bottom: y + 738 };
            let row = RECT { left: x + 31, top: y + 14, right: x + 470, bottom: y + 109 };
            let button = RECT { left: x + 386, right: x + 458, ..row };
            let (width, height) = menu.nominal_size();
            let nominal = (panel::scale(width, 216), panel::scale(height, 216));
            position_menu_card(hwnd, button, row, work, 216, nominal, MenuPlacement::Vertical)?;
            let card = client_screen_rect(hwnd)?;
            let expected_height = if matches!(menu, Menu::Overflow { .. }) { 434 } else { 493 };
            if (card.left - x, work.right - card.right, card.top - row.bottom, card.bottom - card.top)
                != (9, 9, 14, expected_height)
            {
                return Err(io::Error::other("F500 menu missed its client margins, row gap or reference height").into());
            }
            reveal_positioned(hwnd, false)?;
            let start = Instant::now();
            loop {
                let measurements = snapshot.lock().unwrap().as_ref().and_then(|items| {
                    let bounds = |choice| items.iter().find(|item| item.choice == choice)
                        .and_then(|item| *item.bounds.lock().unwrap());
                    Some((bounds(last)?, bounds(Choice::Overflow(Button::Camera))))
                });
                if let Some((last_row, camera)) = measurements
                    && last_row.client_size[0] == 482. && last_row.edges[3] - last_row.edges[1] >= 71.
                    && (!matches!(menu, Menu::Overflow { .. }) || camera.is_some_and(|camera| {
                        camera.edges[3] - camera.edges[1] >= 38. * 2.25 - 1.
                    }))
                {
                    break;
                }
                if start.elapsed() > Duration::from_secs(3) {
                    return Err(io::Error::other(format!("last menu row {last:?} was not fully visible")).into());
                }
                cx.background_executor().timer(Duration::from_millis(16)).await;
            }
            eprintln!("F500 {last:?}: client={}x{}, margins=9/9px gap=14px", card.right - card.left, card.bottom - card.top);
            handle.update(cx, |_, w, _| w.remove_window())?;
        }
        Ok(())
    }

    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!previous.is_null());
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        cx.spawn(async move |cx| {
            *output.borrow_mut() = Some(check(cx).await.map_err(|e| format!("{e:#}")));
            let _ = cx.update(|app| app.quit());
        }).detach();
    });
    unsafe { SetThreadDpiAwarenessContext(previous) };
    assert_eq!(result.borrow().as_ref(), Some(&Ok(())));
}

#[test]
#[ignore = "opens an owned GPUI palette without input or capture"]
fn palette_popup_compares_outer_size_to_client_size() {
    use crate::{core::InkSelection, ui::settings::Language};
    use std::{rc::Rc, time::{Duration, Instant}};
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};

    async fn check(cx: &mut AsyncApp, handle: WindowHandle<InkMenu>, hwnd: HWND, snapshot: &InkSnapshot,
        dispatched: &Cell<Option<Choice>>,
    ) -> io::Result<()> {
        // SAFETY: The window is owned by this test's GUI thread.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 { return Err(io::Error::last_os_error()); }
        let scale = f64::from(dpi) / 96.;
        let (width, height) = Menu::Palette(InkSelection::Automatic).nominal_size();
        let target = (panel::scale(width, dpi), panel::scale(height, dpi));
        let (outer, _) = window_rectangles(hwnd)?;
        let origin = POINT { x: outer.left, y: outer.top };
        let mut uncorrected = None;
        for compensate in [false, true] {
            if compensate {
                // Run the production placement near the lower right. The
                // measured frame must be included when choosing either side.
                let work = popup_work_area(outer)?;
                let anchor = RECT {
                    left: work.right - 40, right: work.right,
                    top: work.bottom - 40 - target.1, bottom: work.bottom - target.1,
                };
                // SAFETY: This test owns the popup on its GUI thread.
                unsafe { ShowWindow(hwnd, SW_HIDE); }
                let below = position_menu_card(hwnd, anchor, anchor, work, dpi, target, MenuPlacement::Palette)?;
                let positioned = client_screen_rect(hwnd)?;
                if below || positioned.bottom != anchor.top - panel::scale(6, dpi)
                    || positioned.right != work.right - panel::scale(4, dpi)
                    || positioned.left < work.left || positioned.top < work.top
                    || unsafe { IsWindowVisible(hwnd) } != 0
                {
                    return Err(io::Error::other("palette did not fit above the anchor while hidden"));
                }
                reveal_positioned(hwnd, false)?;
            } else {
                // Reproduce the old outer-size placement without activating the fixture.
                place(hwnd, origin.x, origin.y, target.0, target.1, false)?;
            }
            let (_, client) = window_rectangles(hwnd)?;
            let size = [f64::from(client.right), f64::from(client.bottom)];
            let started = Instant::now();
            let bounds = loop {
                let edges = snapshot.lock().unwrap().as_ref().and_then(|items| {
                    items.iter().map(|item| {
                        let painted = (*item.bounds.lock().unwrap())?;
                        (painted.client_size == size && (painted.dpi - f64::from(dpi)).abs() < 0.1)
                            .then_some(painted.edges)
                    }).collect::<Option<Vec<_>>>()
                });
                if let Some(edges) = edges { break edges; }
                if started.elapsed() > Duration::from_secs(3) {
                    return Err(io::Error::other(format!("no palette paint at client size {size:?}")));
                }
                cx.background_executor().timer(Duration::from_millis(16)).await;
            };
            if bounds.len() != 6 { return Err(io::Error::other("expected five swatches and one separate command")); }
            let margins = [bounds[0][0], bounds[0][1], size[0] - bounds[4][2], size[1] - bounds[5][3]];
            let widths = bounds[..5].iter().map(|b| b[2] - b[0]).collect::<Vec<_>>();
            eprintln!("palette compensated={compensate} dpi={dpi} target_px={target:?} client_px={size:?} margins_px={margins:?} swatch_widths_px={widths:?}");
            if !compensate {
                uncorrected = Some((size, margins));
                continue;
            }
            let near = |a: f64, b: f64| (a - b).abs() <= 1.;
            if (client.right, client.bottom) != target
                || !margins.iter().all(|&m| near(m, 9. * scale))
                || !bounds[..5].iter().all(|b| near(b[2] - b[0], 32. * scale) && near(b[3] - b[1], 32. * scale))
                || !bounds[..5].windows(2).all(|pair| near(pair[1][0] - pair[0][2], 6. * scale))
                || bounds[5][1] <= bounds[0][3]
            {
                return Err(io::Error::other(format!("compensated palette geometry mismatch: {bounds:?}")));
            }
            let (baseline_size, baseline_margins) = uncorrected.unwrap();
            if dpi == 216 && (baseline_size == size || baseline_margins.iter().all(|&m| near(m, 9. * scale))) {
                return Err(io::Error::other("baseline did not distinguish outer and client placement at 216 DPI"));
            }
        }
        if std::env::var_os("HIGHLIGHT_TEST_TIGHT_PALETTE").is_some() {
            if dpi != 216 {
                return Err(io::Error::other(format!("tight palette control requires 216 DPI, got {dpi}")));
            }
            check_tight_work_area(cx, handle, hwnd, popup_work_area(outer)?, snapshot, target, dispatched).await.map_err(io::Error::other)?;
            if dispatched.get().is_some() {
                return Err(io::Error::other("palette navigation unexpectedly invoked a command"));
            }
        }
        Ok(())
    }

    async fn check_tight_work_area(cx: &mut AsyncApp, handle: WindowHandle<InkMenu>, hwnd: HWND,
        monitor: RECT, snapshot: &InkSnapshot, target: (i32, i32), dispatched: &Cell<Option<Choice>>,
    ) -> gpui::Result<()> {
        let (x, y) = (monitor.left, monitor.top);
        for height in [325, 220, 205, 204, 203] {
            let work = RECT { left: x, top: y, right: x + 1431, bottom: y + height };
            let (left, top) = panel::toolbar_origin(work, 216, (864, 104), target);
            let row = RECT { left, top, right: left + 864, bottom: top + 104 };
            let button = RECT { left: row.left + 468, right: row.left + 549, ..row };
            unsafe { ShowWindow(hwnd, SW_HIDE); }
            position_menu_card(hwnd, button, row, work, 216, target, MenuPlacement::Palette)?;
            let card = client_screen_rect(hwnd)?;
            let margin = panel::scale(panel::CARD_VERTICAL_MARGIN, 216);
            if height == 203 {
                assert_eq!((row.top - y, card.top - row.bottom, card.right - card.left, card.bottom - card.top),
                    (2, 9, 504, 86));
                assert_eq!(work.bottom - card.bottom, margin);
                reveal_positioned(hwnd, false)?;
                let targets = InkSelection::SWATCHES.map(Choice::Ink).into_iter()
                    .chain([Choice::Custom, Choice::Ink(InkSelection::Automatic)]);
                for (index, target) in targets.enumerate() {
                    if index != 0 {
                        gpui::AnyWindowHandle::from(handle).update(cx, |_, w, cx| {
                            assert!(w.dispatch_keystroke(gpui::Keystroke::parse("tab").unwrap(), cx));
                        })?;
                    }
                    let start = Instant::now();
                    loop {
                        let fully_focused = snapshot.lock().unwrap().as_ref().is_some_and(|items| {
                            items.iter().filter(|item| item.focused).count() == 1
                                && items.iter().all(|item| item.selected == Some(item.choice == Choice::Ink(InkSelection::Automatic)))
                                && items.iter().any(|item| item.choice == target && item.focused
                                    && item.bounds.lock().unwrap().is_some_and(|rect|
                                        rect.client_size == [504., 86.] && (rect.edges[3] - rect.edges[1] - 72.).abs() <= 1.))
                        });
                        if fully_focused { break; }
                        if start.elapsed() > Duration::from_secs(3) {
                            let details = snapshot.lock().unwrap().as_ref().map(|items| items.iter()
                                .map(|i| (i.choice, i.focused, i.selected, *i.bounds.lock().unwrap())).collect::<Vec<_>>());
                            return Err(io::Error::other(format!("203px palette did not reveal focused {target:?}: {details:?}")).into());
                        }
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                }
                assert!(dispatched.get().is_none(), "keyboard traversal invoked a choice");
                let pack = |x: i32, y: i32| (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize;
                // Address only the fixture. Wheel coordinates are screen-relative;
                // clicks below use the client coordinates from the painted snapshot.
                let wheel = |delta: i16| unsafe {
                    SendMessageW(hwnd, WM_MOUSEWHEEL, usize::from(delta as u16) << 16,
                        pack(card.left + 50, card.top + 40));
                };
                let targets = InkSelection::SWATCHES.map(Choice::Ink).into_iter()
                    .chain([Choice::Custom, Choice::Ink(InkSelection::Automatic)]);
                for target in targets {
                    let delta = if target == Choice::Custom { -120 } else { 120 };
                    let start = Instant::now();
                    let edges = loop {
                        let bounds = snapshot.lock().unwrap().as_ref().and_then(|items| {
                            let item = items.iter().find(|item| item.choice == target)?;
                            (*item.bounds.lock().unwrap()).filter(|rect| rect.client_size == [504., 86.]
                                && (rect.edges[3] - rect.edges[1] - 72.).abs() <= 1.)
                        });
                        if let Some(bounds) = bounds { break bounds.edges; }
                        if start.elapsed() > Duration::from_secs(3) {
                            return Err(io::Error::other(format!("203px wheel did not reveal {target:?}")).into());
                        }
                        wheel(delta);
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                    };
                    assert!(dispatched.get().is_none(), "wheel unexpectedly invoked a choice");
                    let point = pack(((edges[0] + edges[2]) / 2.) as i32, ((edges[1] + edges[3]) / 2.) as i32);
                    unsafe {
                        SendMessageW(hwnd, WM_MOUSEMOVE, 0, point);
                        SendMessageW(hwnd, WM_LBUTTONDOWN, 1, point);
                        SendMessageW(hwnd, WM_LBUTTONUP, 0, point);
                    }
                    assert_eq!(dispatched.take(), Some(target), "addressed click selected the wrong choice");
                }
                eprintln!("palette scroll fallback: work=1431x{height}, client=504x86; six full keyboard targets, addressed wheel and clicks");
                unsafe { ShowWindow(hwnd, SW_HIDE); }
                continue;
            }
            if (card.left - x, card.right - card.left, card.bottom - card.top) != (909, target.0, target.1)
                || card.top < work.top + margin || card.bottom > work.bottom - margin
                || (card.top - y - (height - target.1) / 2).abs() > 1
            {
                return Err(io::Error::other(format!("incorrect side palette for {height}px: {:?}", (card.left - x, card.top - y, card.right - card.left, card.bottom - card.top))).into());
            }
            let (outer, _) = window_rectangles(hwnd)?;
            assert!(outer.left >= row.right && unsafe { IsWindowVisible(hwnd) } == 0);
            eprintln!("palette side: work=1431x{height}, client={}x{}, gap={}px", target.0, target.1, card.left - row.right);
        }
        let work = RECT { left: x, top: y, right: x + 800, bottom: y + 220 };
        let row = RECT { left: x + 8, top: y + 2, right: x + 791, bottom: y + 97 };
        let button = RECT { left: x + 440, right: x + 512, ..row };
        assert!(position_menu_card(hwnd, button, row, work, 216, target, MenuPlacement::Palette)?);
        let card = client_screen_rect(hwnd)?;
        assert_eq!((card.top - row.bottom, card.right - card.left, card.bottom - card.top), (9, 504, 112));
        reveal_positioned(hwnd, false)?;
        let keys = [("down", Choice::Custom), ("up", Choice::Ink(InkSelection::Automatic))];
        for (key, choice) in keys {
            let rendered = |item: Choice| snapshot.lock().unwrap().as_ref().and_then(|items| {
                let selection = Some(item == Choice::Ink(InkSelection::Automatic));
                items.iter().find(|i| i.choice == item && i.focused && i.selected == selection)
                    .and_then(|i| *i.bounds.lock().unwrap())
                    .filter(|rect| rect.client_size == [504., 112.] && (rect.edges[3] - rect.edges[1] - 72.).abs() <= 1.)
            });
            let previous = if key == "down" { Choice::Ink(InkSelection::Automatic) } else { Choice::Custom };
            let start = Instant::now();
            while rendered(previous).is_none() {
                if start.elapsed() > Duration::from_secs(3) { return Err(io::Error::other("palette focus not fully visible before navigation").into()); }
                cx.background_executor().timer(Duration::from_millis(16)).await;
            }
            gpui::AnyWindowHandle::from(handle).update(cx, |_, w, cx| {
                assert!(w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx));
            })?;
            let start = Instant::now();
            while rendered(choice).is_none() {
                if start.elapsed() > Duration::from_secs(3) { return Err(io::Error::other(format!("palette did not reveal focused {choice:?}")).into()); }
                cx.background_executor().timer(Duration::from_millis(16)).await;
            }
        }
        eprintln!("palette compact: client=504x112, full-height automatic swatch and custom command after focus navigation");
        Ok(())
    }

    // SAFETY: Change only this test thread's context; the display configuration is unchanged.
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!previous.is_null());
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let snapshot: InkSnapshot = Arc::new(Mutex::new(None));
        let published = snapshot.clone();
        let dispatched = Rc::new(Cell::new(None));
        let observed = dispatched.clone();
        let handle = cx.open_window(WindowOptions {
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..options()
        }, move |window, cx| cx.new(|cx| InkMenu::new(
            Menu::Palette(InkSelection::Automatic), false, Language(false),
            settings_window::automation_client_size,
            move |items| *published.lock().unwrap() = items, move |choice| observed.set(Some(choice)), window, cx,
        ))).unwrap();
        let hwnd = handle.update(cx, |_, w, _| settings_window::hwnd(w).unwrap()).unwrap();
        cx.spawn(async move |cx| {
            *output.borrow_mut() = Some(check(cx, handle, hwnd, &snapshot, &dispatched).await.map_err(|e| format!("{e:#}")));
            let _ = cx.update(|cx| cx.quit());
        }).detach();
    });
    unsafe { SetThreadDpiAwarenessContext(previous) };
    assert_eq!(result.borrow().as_ref(), Some(&Ok(())));
}

pub(super) fn focus_hint_hwnd() -> HWND {
    FOCUS_HINT.get().map_or(std::ptr::null_mut(), |(_, hwnd)| hwnd)
}

pub(super) fn hide_focus_hint() {
    if let Some((_, hwnd)) = FOCUS_HINT.get() {
        // SAFETY: This retained hint belongs to the GUI thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

fn markup_owns_keyboard(foreground: HWND, focused: HWND, canvas: HWND, toolbar: HWND) -> bool {
    !focused.is_null() && focused == foreground && (focused == canvas || focused == toolbar)
}

#[test]
fn foreground_without_keyboard_focus_still_needs_markup_hint() {
    let (canvas, toolbar, other) = (1usize as HWND, 2usize as HWND, 3usize as HWND);
    for target in [canvas, toolbar] {
        assert!(markup_owns_keyboard(target, target, canvas, toolbar));
        assert!(!markup_owns_keyboard(target, std::ptr::null_mut(), canvas, toolbar));
        assert!(!markup_owns_keyboard(target, other, canvas, toolbar));
        assert!(!markup_owns_keyboard(other, target, canvas, toolbar));
    }
}

pub(super) fn show_focus_hint(cx: &mut AsyncApp, session: isize) -> gpui::Result<()> {
    let current = || {
        let (active, canvas) = STATE.with_borrow(|s| (s.active && !s.screenshot_busy, s.input));
        // SAFETY: Both calls query window identity; GetFocus is local to this GUI thread.
        let (foreground, focused) = unsafe { (GetForegroundWindow(), super::GetFocus()) };
        SESSION.get() == session && active && !markup_owns_keyboard(foreground, focused, canvas, buttons_hwnd())
    };
    if !current() { return Ok(()); }
    let hwnd = if let Some((_, hwnd)) = FOCUS_HINT.get() { hwnd } else {
        let name = settings_window::language().text("Нет фокуса. Выход: Ctrl+Win+Z", "Markup is not focused. Press Ctrl+Win+Z to exit.");
        let view = cx.open_window(options(), |window, cx| {
            window.on_window_should_close(cx, |_, _| false);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_: &mut Hint, _, cx| cx.notify()).detach();
                Hint(name)
            })
        })?;
        let hwnd = hidden_hwnd(cx, view, "Missing focus hint HWND")?;
        if let Err(error) = make_passive(hwnd) {
            let _ = view.update(cx, |_, window, _| window.remove_window());
            return Err(error.into());
        }
        FOCUS_HINT.set(Some((view, hwnd)));
        hwnd
    };
    let toolbar = buttons_hwnd();
    let mut anchor = RECT::default();
    // SAFETY: The toolbar belongs to this session and the output is valid.
    if unsafe { GetWindowRect(toolbar, &mut anchor) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let dpi = unsafe { GetDpiForWindow(toolbar) }.max(96);
    let ((x, y, width, height), _) = popup_position(anchor, panel::scale(360, dpi), panel::scale(44, dpi))?;
    if current() {
        place(hwnd, x, y, width, height, false)?;
        if !current() { hide_focus_hint(); }
    }
    Ok(())
}

pub(super) fn picker_hint_hwnd() -> HWND {
    HINT.get().map_or(std::ptr::null_mut(), |(_, hwnd)| hwnd)
}

pub(super) fn hide_picker_hint() {
    if let Some((_, hwnd)) = HINT.get() {
        // SAFETY: The hint window is owned by the GUI thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

fn show_picker_hint(cx: &mut AsyncApp, input: HWND, session: isize) -> gpui::Result<()> {
    let hwnd = if let Some((_, hwnd)) = HINT.get() {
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
        HINT.set(Some((view, hwnd)));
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

pub(super) const WM_MOUSELEAVE: u32 = 0x02a3;

fn dismiss_hint_on_message(message: u32, w: usize) {
    // A queued leave ends pointer tracking, not the current keyboard focus.
    let pointer_left = message == WM_MOUSELEAVE
        && matches!(HINT_TARGET.get(), Some((_, InputSource::Mouse)));
    if pointer_left || matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCDESTROY)
        || (message == WM_SHOWWINDOW && w == 0)
    {
        clear_hover_hint();
    }
}

#[test]
fn toolbar_hint_leave_only_ends_pointer_tracking() {
    let button = Button::Shape;
    let mouse = begin_hover(button, InputSource::Mouse);
    dismiss_hint_on_message(WM_MOUSELEAVE, 0);
    assert!(!hover_current(button, mouse));
    for (message, w) in [(WM_LBUTTONDOWN, 1), (WM_RBUTTONDOWN, 2), (WM_SHOWWINDOW, 0), (WM_NCDESTROY, 0)] {
        let keyboard = begin_hover(button, InputSource::Keyboard);
        dismiss_hint_on_message(WM_MOUSELEAVE, 0);
        assert!(hover_current(button, keyboard), "pointer leave cancelled keyboard focus hint");
        dismiss_hint_on_message(message, w);
        assert!(!hover_current(button, keyboard));
    }
}

unsafe extern "system" fn buttons_lifecycle(hwnd: HWND, message: u32, w: usize, l: isize, id: usize, _: usize) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if buttons_hwnd() == hwnd {
        dismiss_hint_on_message(message, w);
    } else if matches!(message, WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYFIRST..=WM_KEYLAST | WM_MOUSELEAVE) {
        // GPUI may still be waiting to destroy the hidden window. Do not let
        // its native input handlers acquire/release capture or process a click.
        return 0;
    }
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

fn button_target(hwnd: HWND, session: isize, command: Button) -> bool {
    !hwnd.is_null() && buttons_hwnd() == hwnd && toolbar_anchor(hwnd, command).is_ok()
        && SESSION.get() == session && POPUP.get().is_none() && !settings_window::picker_open()
        && STATE.with_borrow(|s| s.active && !s.screenshot_busy && !s.picking && s.color_dialog.is_null())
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
        button(action_code(Action::Activate(command)) | AUTOMATION_COMMAND, session);
    }
}

pub(super) fn focus_button(hwnd: HWND, session: isize, command: Button) -> bool {
    if !button_target(hwnd, session, command) || !super::uia_provider::has_native_focus(hwnd as usize) { return false; }
    let Some((view, _)) = BUTTONS.get() else { return false; };
    let Some(mut cx) = UI.with_borrow(Clone::clone) else { return false; };
    view.update(&mut cx, |buttons, window, _| buttons.focus_command(command, window)).is_ok()
}

fn retire_window<V: gpui::Render + 'static>(
    cx: &mut AsyncApp, window: Option<(WindowHandle<V>, HWND)>,
) {
    if let Some((view, hwnd)) = window {
        // SAFETY: This window is still owned by the GUI thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        if let Err(error) = view.update(cx, |_, window, _| window.remove_window()) {
            eprintln!("Could not remove markup control: {error}");
        }
    }
}

pub(super) fn end_session(anchor: HWND) {
    SESSION.set(SESSION.get().wrapping_add(1));
    WORK_REFLOW.set(None);
    TOOLBAR_WORK.set(None);
    BUTTON_REQUEST.set(None);
    BUTTONS_FOCUS_PENDING.set(None);
    PENDING.set(None);
    clear_hover_hint();
    super::toolbar_options::hide();
    let Some(mut cx) = UI.with_borrow(Clone::clone) else { return };
    close_popup(&mut cx);
    retire_window(&mut cx, HINT.take());
    retire_window(&mut cx, FOCUS_HINT.take());
    retire_window(&mut cx, TOOL_HINT.take());
    retire_window(&mut cx, DRAFT_ERROR.take());
    if let Some((view, hwnd)) = BUTTONS.get() {
        buttons_destroyed(hwnd);
        super::uia_provider::detach_buttons(hwnd);
        // SAFETY: Release only capture held by the retiring toolbar on this thread.
        unsafe {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture};
            if GetCapture() == hwnd { ReleaseCapture(); }
            ShowWindow(hwnd, SW_HIDE);
        }
        // GPUI schedules native destruction. Detach the owner before requesting
        // removal so Windows cannot destroy the toolbar behind GPUI's back.
        if let Err(error) = set_owner(hwnd, anchor) {
            eprintln!("Could not detach retiring toolbar from canvas: {error}");
        }
        retire_window(&mut cx, Some((view, hwnd)));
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

pub(super) fn restore_ink_focus(session: isize, anchor: Button, notice: Option<HWND>) {
    if markup_has_foreground(notice) && session == SESSION.get()
        && POPUP.get().is_none()
        && STATE.with_borrow(|s| s.active && !s.picking && !s.screenshot_busy && s.color_dialog.is_null())
        && !settings_window::picker_open()
    {
        focus_toolbar(anchor);
    }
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
        if !focused { return false; }
        let Ok(target) = handle.update(&mut cx, |buttons, window, _| {
            buttons.focus_command(command, window)
        }) else { return false; };
        let _ = cx.update(|app| keyboard_hint(target, app));
        return true;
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
    let (active, input, ink, shape) =
        STATE.with_borrow(|s| (s.active, s.input, s.ink_selection, s.style.shape));
    if !active || STATE.with_borrow(|s| s.screenshot_busy || !s.color_dialog.is_null() || s.picking)
        || settings_window::picker_open()
    {
        return;
    }
    let keyboard = code & KEYBOARD_COMMAND != 0;
    let show_focus = code & (KEYBOARD_COMMAND | AUTOMATION_COMMAND) != 0;
    let code = code & !(KEYBOARD_COMMAND | AUTOMATION_COMMAND);
    // A queued key must not act after another window takes the foreground.
    if keyboard || matches!(code, 5 | 6) {
        let toolbar = buttons_hwnd();
        // SAFETY: These queries only read activation and focus on the GUI thread.
        if toolbar.is_null() || unsafe {
            GetForegroundWindow() != toolbar
                || windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() != toolbar
        } {
            return;
        }
    }
    let shape_origin = shape_menu_origin(code).unwrap_or(Button::Shape);
    let code = match code {
        16..=25 => match TOOLBAR_BUTTONS[code - 16] {
            Button::More => {
                if let Err(error) = open_overflow(&mut cx, None) {
                    super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, Button::More);
                }
                return;
            }
            Button::Shape => 1,
            Button::Dim => {
                if let Err(error) = super::toolbar_options::open(Button::Dim, show_focus) {
                    super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, Button::Dim);
                }
                return;
            }
            Button::Palette => 2,
            Button::Width => 7,
            button => {
                super::toolbar_action(Action::Activate(button));
                refresh_toolbar();
                return;
            }
        },
        32 | 33 => 1,
        34 => {
            super::toolbar_action(Action::ToggleDim);
            refresh_toolbar();
            return;
        }
        other => other,
    };
    let result = match code {
        1 => popup(&mut cx, shape_origin, Menu::Shape(shape)),
        2 => popup(&mut cx, Button::Palette, Menu::Palette(ink)),
        5 => {
            // The focused surface is the toolbar, not the canvas. Run the
            // same save-before-close operation without synthesizing a key.
            super::exit_markup_after_save(input, session, super::save_before_escape);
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
        7 => {
            let width = STATE.with_borrow(|s| StrokeWidth::from_value(s.style.width.get()));
            popup(&mut cx, Button::Width, Menu::Width(width))
        }
        _ => return,
    };
    if let Err(error) = result {
        let anchor = match code { 1 => shape_origin, 7 => Button::Width, _ => Button::Palette };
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
    if action == Choice::Overflow(Button::Camera) && !lost_foreground {
        // This menu is part of a diagnostic screenshot. Capture before hiding
        // it, then remove it synchronously so it cannot cover the save dialog.
        super::save_screenshot(|| {
            if session != SESSION.get() || !POPUP.get().is_some_and(|(_, id, _)| id == generation) {
                return Ok(false);
            }
            if !dismiss_popup(cx, false) {
                return Err(io::Error::other("Не удалось закрыть меню разметки"));
            }
            Ok(session == SESSION.get() && GENERATION.get() == generation)
        });
        refresh_toolbar();
        return;
    }
    let parent = handle.update(cx, |view, _, _| view.overflow_parent).ok().flatten();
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
        Choice::DimmingByPointer | Choice::Overflow(Button::Dim | Button::Shape)
        | Choice::OverflowContext(Button::Rectangle | Button::Ellipse) => {
            let result = match action {
                Choice::DimmingByPointer | Choice::Overflow(Button::Dim) => {
                    super::toolbar_options::open(Button::More, action != Choice::DimmingByPointer)
                }
                Choice::Overflow(button) | Choice::OverflowContext(button) => {
                    let style = STATE.with_borrow(|s| s.style.shape);
                    popup_with_parent(cx, Button::More, Menu::Shape(style), Some(button))
                }
                _ => unreachable!(),
            };
            if let Err(error) = result {
                super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, Button::More);
            }
            return;
        }
        Choice::OverflowContext(Button::Dim) => {
            super::toolbar_action(Action::ToggleDim);
            if let Err(error) = open_overflow(cx, Some(Button::Dim)) {
                super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, Button::More);
            }
            return;
        }
        Choice::Overflow(button @ (Button::Pen | Button::Marker | Button::Rectangle | Button::Ellipse)) => {
            super::toolbar_action(Action::Activate(button));
            refresh_toolbar();
            if session == SESSION.get() {
                focus_toolbar(button);
            }
            return;
        }
        Choice::Overflow(_) | Choice::OverflowContext(_) => return,
        Choice::Custom => {
            if let Err(error) = popup(cx, anchor, Menu::Custom) {
                super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, anchor);
            }
            return;
        }
        Choice::Ink(ink) => super::select_ink(ink),
        Choice::Contour(contour) => STATE.with_borrow_mut(|s| s.style.shape.contour = contour),
        Choice::Fill(fill) => STATE.with_borrow_mut(|s| s.style.shape.fill = fill),
        Choice::Width(width) => {
            STATE.with_borrow_mut(|s| s.style.width = width.value());
            refresh_toolbar();
        }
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
        Choice::Dismiss if anchor == Button::More => {
            if let Some(button) = parent {
                if let Err(error) = open_overflow(cx, Some(button)) {
                    super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, session, Button::More);
                }
                return;
            }
        }
        Choice::Dismiss | Choice::LostActivation => {}
    }
    if session == SESSION.get() && STATE.with_borrow(|s| s.active) {
        focus_toolbar(anchor);
    }
}
