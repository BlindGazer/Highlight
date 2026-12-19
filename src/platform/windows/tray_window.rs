//! Positions the GPUI tray popup at the Windows notification icon.
use std::{cell::{Cell, RefCell}, io, sync::{Arc, Mutex}};

use gpui::{
    AppContext, AsyncApp, WindowBackgroundAppearance, WindowHandle, WindowKind, WindowOptions,
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
    UI::{HiDpi::GetDpiForMonitor, HiDpi::MDT_EFFECTIVE_DPI, Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
};

use super::{STATE, settings_window, tray};
use crate::ui::tray_menu::{Action, TrayAutomationItem, TrayMenu};

pub(super) type TraySnapshot = Arc<Mutex<Option<[TrayAutomationItem; 2]>>>;

pub(super) const AUTOMATION_FOCUS: u32 = WM_APP + 12;

fn queue_automation_focus(generation: isize) {
    if !MENU.get().is_some_and(|(current, _)| current == generation) { return; }
    if PENDING_FOCUS.get() == Some(generation) { return; }
    let host = STATE.with_borrow(|state| state.host);
    // SAFETY: Post to the GUI owner rather than calling UIA inside GPUI.
    if !host.is_null() && unsafe { PostMessageW(host, AUTOMATION_FOCUS, 0, generation) } != 0 {
        PENDING_FOCUS.set(Some(generation));
    }
}

pub(super) fn queue_native_automation_focus(hwnd: HWND) {
    if MENU_HWND.get() == hwnd {
        if let Some((generation, _)) = MENU.get() { queue_automation_focus(generation); }
    }
}

pub(super) fn automation_focus_changed(generation: isize) {
    if PENDING_FOCUS.get() != Some(generation) { return; }
    PENDING_FOCUS.set(None);
    if MENU.get().is_some_and(|(current, _)| current == generation) {
        super::uia_provider::raise_tray_focus();
    }
}
thread_local! {
    static AUTOMATION: RefCell<Option<TraySnapshot>> = const { RefCell::new(None) };
    static MENU_HWND: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    static MENU: Cell<Option<(isize, WindowHandle<TrayMenu>)>> = const { Cell::new(None) };
    static PENDING_FOCUS: Cell<Option<isize>> = const { Cell::new(None) };
    static GENERATION: Cell<isize> = const { Cell::new(0) };
    static EXPLICIT: Cell<Option<isize>> = const { Cell::new(None) };
    static EXIT_PENDING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn invoke_automation(hwnd: HWND, generation: isize, action: Action) -> bool {
    if hwnd.is_null() || MENU_HWND.get() != hwnd
        || !MENU.get().is_some_and(|(current, _)| current == generation)
        || EXPLICIT.get() == Some(generation)
        || unsafe { GetForegroundWindow() != hwnd || IsWindowVisible(hwnd) == 0 || IsWindowEnabled(hwnd) == 0 }
    { return false; }
    dispatch(generation, action);
    EXPLICIT.get() == Some(generation)
}

pub(super) fn focus_automation(hwnd: HWND, generation: isize, action: Action) -> bool {
    let Some((current, handle)) = MENU.get() else { return false; };
    if hwnd.is_null() || MENU_HWND.get() != hwnd || current != generation
        || EXPLICIT.get() == Some(generation) || !super::uia_provider::has_native_focus(hwnd as usize)
        || unsafe { IsWindowEnabled(hwnd) == 0 }
    { return false; }
    let Some(mut cx) = super::UI.with_borrow(Clone::clone) else { return false; };
    handle.update(&mut cx, |menu, window, _| menu.focus_automation_item(action, window)).unwrap_or(false)
}

fn dispatch(generation: isize, action: Action) {
    if !MENU.get().is_some_and(|(current, _)| current == generation)
        || EXPLICIT.get() == Some(generation)
    {
        return;
    }
    let Some(cx) = super::UI.with_borrow(Clone::clone) else { return; };
    EXPLICIT.set(Some(generation));
    cx.spawn(async move |cx| {
        if !close(cx, generation, Some(action)) { return; }
        match action {
            Action::Settings => {
                if let Err(error) = settings_window::show(cx) {
                    super::show_gpui_notice(crate::ui::startup_notice::Notice::SettingsOpen, &error);
                }
            }
            Action::Dismiss => restore_focus(),
            Action::Exit => {} // close finishes the exit after the optional fade.
        }
    }).detach();
}

pub(super) fn show(cx: &mut AsyncApp, anchor: RECT) -> gpui::Result<()> {
    if EXIT_PENDING.get() { return Ok(()); }
    discard_destroyed_menu();
    if MENU.get().is_some() { return Ok(()); }
    let generation = GENERATION.get().wrapping_add(1);
    GENERATION.set(generation);
    let language = settings_window::language();
    let animate = animations_enabled();
    let automation: TraySnapshot = Arc::new(Mutex::new(None));
    let painted = automation.clone();
    let handle = cx.open_window(
        WindowOptions {
            kind: WindowKind::PopUp,
            show: false,
            focus: false,
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        },
        move |window, cx| {
            window.on_window_should_close(cx, move |_, _| {
                dispatch(generation, Action::Dismiss);
                false
            });
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_: &mut TrayMenu, _, cx| cx.notify())
                    .detach();
                cx.observe_window_activation(window, move |_: &mut TrayMenu, window, _| {
                    if !window.is_window_active() {
                        if let Some(cx) = super::UI.with_borrow(Clone::clone) {
                            cx.spawn(async move |cx| { close(cx, generation, None); }).detach();
                        }
                    }
                })
                .detach();
                TrayMenu::new(
                    language,
                    animate,
                    settings_window::automation_client_size,
                    move |snapshot| {
                        let focused = |items: &Option<[TrayAutomationItem; 2]>| {
                            items.as_ref()?.iter().find(|item| item.focused).map(|item| item.item.action)
                        };
                        let changed = if let Ok(mut current) = painted.lock() {
                            let changed = focused(&snapshot).is_some() && focused(&current) != focused(&snapshot);
                            *current = snapshot;
                            changed
                        } else { false };
                        if changed { queue_automation_focus(generation); }
                    },
                    move |action| dispatch(generation, action),
                    window,
                    cx,
                )
            })
        },
    )?;
    AUTOMATION.with_borrow_mut(|slot| *slot = Some(automation));
    MENU.set(Some((generation, handle)));
    let positioned = handle
        .update(cx, |_, window, _| {
            settings_window::hwnd(window).ok_or_else(|| io::Error::other("Missing tray popup HWND"))
        })
        .and_then(|hwnd| {
            let hwnd = hwnd?;
            MENU_HWND.set(hwnd);
            let below = position(hwnd, anchor)?;
            let snapshot = AUTOMATION.with_borrow(Clone::clone)
                .ok_or_else(|| io::Error::other("Missing tray automation snapshot"))?;
            super::uia_provider::attach_tray(hwnd, "Highlight", snapshot, generation)?;
            if animate {
                handle.update(cx, |menu, _, cx| menu.start_entrance(below, cx))?;
            }
            show_positioned(hwnd)?;
            Ok(())
        });
    if positioned.is_err() {
        if MENU.get().is_some_and(|(current, _)| current == generation) {
            MENU.set(None);
            if EXPLICIT.get() == Some(generation) { EXPLICIT.set(None); }
            retire_automation_snapshot();
        }
        let _ = handle.update(cx, |menu, window, _| {
            menu.retire_automation();
            window.remove_window();
        });
    }
    positioned
}

// Called by the installed tray subclass before Windows can recycle the HWND.
pub(super) fn automation_hwnd_destroyed(hwnd: HWND) {
    if MENU_HWND.get() != hwnd { return; }
    MENU_HWND.set(std::ptr::null_mut());
    let retired = MENU.replace(None);
    if retired.is_some_and(|(generation, _)| EXPLICIT.get() == Some(generation)) {
        EXPLICIT.set(None);
    }
    if let Some(snapshot) = AUTOMATION.with_borrow_mut(Option::take) {
        if let Ok(mut items) = snapshot.lock() { *items = None; }
    }
}

fn discard_destroyed_menu() {
    let hwnd = MENU_HWND.get();
    // SAFETY: Query a stored GUI-thread HWND without dereferencing it.
    if !hwnd.is_null() && unsafe { IsWindow(hwnd) } == 0 {
        let retired = MENU.replace(None);
        if retired.is_some_and(|(generation, _)| EXPLICIT.get() == Some(generation)) {
            EXPLICIT.set(None);
        }
        retire_automation_snapshot();
    }
}

fn retire_automation_snapshot() {
    let hwnd = MENU_HWND.replace(std::ptr::null_mut());
    let retired = AUTOMATION.with_borrow_mut(Option::take);
    if let Some(snapshot) = retired {
        if let Ok(mut items) = snapshot.lock() { *items = None; }
    }
    if !hwnd.is_null() { super::uia_provider::detach_tray(hwnd); }
}

fn accepts_close(current: isize, requested: isize, explicit: Option<isize>, action: Option<Action>) -> bool {
    current == requested && (action.is_some() == (explicit == Some(current)))
}

fn close(cx: &mut AsyncApp, generation: isize, action: Option<Action>) -> bool {
    let only_inactive = action.is_none();
    let exit = action == Some(Action::Exit);
    let Some((current, handle)) = MENU.get() else {
        return false;
    };
    if !accepts_close(current, generation, EXPLICIT.get(), action) {
        return false;
    }
    let animate = animations_enabled();
    let result = handle.update(cx, |menu, window, cx| {
        if only_inactive && window.is_window_active() {
            return None;
        }
        let hwnd = settings_window::hwnd(window);
        menu.retire_automation();
        let fading = animate && hwnd.is_some() && menu.start_exit(cx);
        Some((hwnd, fading))
    });
    let (hwnd, fading) = match result {
        Ok(Some(result)) => result,
        Ok(None) => return false,
        Err(_) => {
            if EXPLICIT.get() == Some(generation) { EXPLICIT.set(None); }
            discard_destroyed_menu();
            return false;
        }
    };
    if exit {
        EXIT_PENDING.set(true);
    }
    MENU.set(None);
    retire_automation_snapshot();
    if EXPLICIT.get() == Some(generation) {
        EXPLICIT.set(None);
    }
    // UIA unregister can dispatch callbacks. Resolve the old GPUI handle again
    // before touching native input or visibility, never a cached HWND.
    let hwnd = hwnd.and_then(|previous| handle.update(cx, |_, window, _| settings_window::hwnd(window))
        .ok().flatten().filter(|&current| current == previous));
    // SAFETY: The fading HWND was just resolved from the live GPUI window.
    if fading && hwnd.is_some_and(|hwnd| unsafe { super::ink_windows::disable_popup_input(hwnd) }) {
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(crate::ui::menu_motion::FADE)
                .await;
            // Resolve the HWND again: the window may have been closed during the wait.
            if let Ok(Some(hwnd)) = handle.update(cx, |_, window, _| settings_window::hwnd(window)) {
                // SAFETY: This GUI-thread HWND was just retrieved from the live window.
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            if exit {
                // SAFETY: GPUI and the application host run on this same thread.
                unsafe { PostQuitMessage(0) };
            }
        })
        .detach();
    } else {
        if let Some(hwnd) = hwnd {
            // SAFETY: Hide before GPUI schedules asynchronous native destruction.
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        if exit {
            // SAFETY: A synchronous close needs no further animation frames.
            unsafe { PostQuitMessage(0) };
        }
    }
    true
}

fn position(hwnd: HWND, anchor: RECT) -> io::Result<bool> {
    // SAFETY: The popup is owned by this GUI thread and anchor is the shell's screen rectangle.
    unsafe {
        let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mut dx, mut dy) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
            dx = 96;
        }
        let ((x, y, width, height), below) = bounds(info.rcWork, anchor, dx)?;
        if SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(below)
    }
}

fn show_positioned(hwnd: HWND) -> io::Result<()> {
    let affinity = STATE.with_borrow(|state| state.capture_privacy.tray_popup_affinity(state.active));
    // Track the popup independently of the automation slot during exit fade.
    super::capture_privacy::apply_control(hwnd, super::capture_privacy::CaptureControl::Tray, affinity)?;
    // SAFETY: The popup remains live on this thread and no GPUI or STATE borrow spans the calls.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            ShowWindow(hwnd, SW_HIDE);
            return Err(io::Error::other("Could not activate tray popup"));
        }
    }
    Ok(())
}

pub(super) fn animations_enabled() -> bool {
    let mut enabled = 0i32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL into the supplied storage.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok != 0 && enabled != 0
}

fn bounds(work: RECT, anchor: RECT, dpi: u32) -> io::Result<super::ink_windows::PopupPlacement> {
    super::ink_windows::place_in_work_area(
        anchor,
        work,
        super::panel::scale(204, dpi),
        super::panel::scale(82, dpi),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_tray_close_preserves_explicit_command_and_new_menu() {
        for command in [Action::Settings, Action::Exit, Action::Dismiss] {
            assert!(accepts_close(2, 2, Some(2), Some(command)));
            assert!(!accepts_close(2, 2, None, Some(command)));
            assert!(!accepts_close(3, 2, Some(3), Some(command)));
        }
        assert!(!accepts_close(2, 2, Some(2), None));
        assert!(accepts_close(2, 2, None, None));
        assert!(!accepts_close(3, 2, None, None));
    }

    #[test]
    fn popup_flips_and_clamps_on_scaled_secondary_monitor() {
        let work = RECT {
            left: -1600,
            top: 0,
            right: 0,
            bottom: 850,
        };
        let top_anchor = RECT {
            left: -30,
            top: 0,
            right: -10,
            bottom: 40,
        };
        let bottom_anchor = RECT {
            top: 850,
            bottom: 900,
            ..top_anchor
        };
        assert_eq!(bounds(work, top_anchor, 144).unwrap(), ((-306, 40, 306, 123), true));
        assert_eq!(bounds(work, bottom_anchor, 144).unwrap(), ((-306, 727, 306, 123), false));
        let short_work = RECT { bottom: 150, ..work };
        let short_anchor = RECT { top: 20, ..top_anchor };
        // Clamping lifts the menu above the bottom of the anchor but does not change its side.
        assert_eq!(bounds(short_work, short_anchor, 144).unwrap(), ((-306, 27, 306, 123), true));
        assert!(bounds(RECT::default(), top_anchor, 96).is_err());
        assert!(bounds(work, top_anchor, 0).is_err());
    }
}

pub(super) fn restore_focus() {
    tray::restore_focus(STATE.with_borrow(|state| state.host));
}
