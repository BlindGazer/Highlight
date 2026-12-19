//! GUI-thread bridge. GPUI owns the HWND and converts client DIP to physical points.
use super::{STATE, UI, ink_windows, settings_window};
use crate::{
    core::{Button, Outline, Point, Tool},
    ui::{
        canvas::{CanvasAction, MarkupCanvas},
        toolbar::Button as ToolbarButton,
    },
};
use gpui::{AppContext, WindowBackgroundAppearance, WindowHandle, WindowKind, WindowOptions};
use std::{cell::Cell, io};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const WORK: u32 = WM_APP + 61;

#[cfg(test)]
#[test]
#[ignore = "opens a synthetic GPUI canvas; no system input or capture"]
fn gpui_canvas_keyboard_undo_before_and_after_release() {
    use gpui::{Bounds, Keystroke, WindowBounds, px, size};
    use std::rc::Rc;

    let passed = Rc::new(Cell::new(false));
    let result = passed.clone();
    gpui::Application::new().run(move |cx| {
        UI.replace(Some(cx.to_async()));
        cx.open_window(
            WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None, size(px(240.), px(160.)), cx,
                ))),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| MarkupCanvas::new(action, window, cx));
                window.on_next_frame(move |window, cx| {
                    let hwnd = settings_window::hwnd(window).expect("fixture HWND");
                    let handle = window.window_handle().downcast::<MarkupCanvas>().unwrap();
                    // SAFETY: Attach only to the fixture on its own GUI thread.
                    assert_ne!(unsafe { SetWindowSubclass(hwnd, Some(proc), 1, 0) }, 0);
                    VIEW.set(Some((handle, hwnd)));
                    let a = Point { x: 10, y: 20 };
                    let b = Point { x: 45, y: 20 };
                    let c = Point { x: 70, y: 30 };
                    let d = Point { x: 120, y: 35 };
                    let begin = |start, end| STATE.with_borrow_mut(|s| {
                        assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, start));
                        assert!(s.drawing.drag(end));
                    });
                    STATE.with_borrow_mut(|s| {
                        s.input = hwnd;
                        s.active = true;
                    });
                    begin(a, b);
                    action(CanvasAction::Up(Button::Primary, b, false));
                    begin(c, d);
                    let snapshot = || STATE.with_borrow(|s| {
                        (s.drawing.has_gesture(), s.drawing.marks().map(|m| m.geometry.clone()).collect::<Vec<_>>())
                    });
                    let stroke = |start, end| crate::core::Geometry::Stroke(vec![start, end]);
                    let press = |window: &mut gpui::Window, cx: &mut gpui::App, key| {
                        assert!(window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx), "{key}");
                    };
                    assert_eq!(snapshot(), (true, vec![stroke(a, b), stroke(c, d)]));
                    press(window, cx, "ctrl-z");
                    assert_eq!(snapshot(), (false, vec![stroke(a, b)]));
                    action(CanvasAction::Up(Button::Primary, d, false));
                    assert_eq!(snapshot(), (false, vec![stroke(a, b)]));
                    begin(c, d);
                    action(CanvasAction::Up(Button::Primary, d, false));
                    assert_eq!(snapshot(), (false, vec![stroke(a, b), stroke(c, d)]));
                    press(window, cx, "ctrl-z");
                    assert_eq!(snapshot(), (false, vec![stroke(a, b)]));
                    press(window, cx, "ctrl-y");
                    assert_eq!(snapshot(), (false, vec![stroke(a, b), stroke(c, d)]));
                    STATE.with_borrow_mut(|s| {
                        s.input = std::ptr::null_mut();
                        s.active = false;
                        s.drawing = Default::default();
                    });
                    window.remove_window();
                    result.set(true);
                    cx.quit();
                });
                view
            },
        ).unwrap();
    });
    UI.replace(None);
    assert!(passed.get());
}
thread_local! {
 static VIEW:Cell<Option<(WindowHandle<MarkupCanvas>, HWND)>>=const{Cell::new(None)};
 static OWNER:Cell<Option<Button>>=const{Cell::new(None)};
 static IN_UP:Cell<bool>=const{Cell::new(false)};
 static DIRTY:Cell<bool>=const{Cell::new(false)};
 static PICK:Cell<Option<Point>>=const{Cell::new(None)};
}
pub(super) fn create() -> gpui::Result<HWND> {
    if VIEW.get().is_some() {
        return Err(io::Error::other("Previous canvas is still registered").into());
    }
    let session = ink_windows::session();
    let mut cx = UI
        .with_borrow(Clone::clone)
        .ok_or_else(|| io::Error::other("Canvas context unavailable"))?;
    let view = cx.open_window(
        WindowOptions {
            show: false,
            focus: false,
            titlebar: None,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        move |w, cx| {
            w.on_window_should_close(cx, |_, _| false);
            cx.new(|cx| {
                // A toolbar or popup is a separate GPUI window. Route history even
                // when its background has focus and no button receives key events.
                let keys = cx.intercept_keystrokes(move |event, window, app| {
                    let Some(command) = crate::ui::canvas::history_action(&event.keystroke) else { return };
                    if session != ink_windows::session() || !settings_window::hwnd(window).is_some_and(ink_windows::history_control)
                        || settings_window::picker_open() || !VIEW.get().is_some_and(|(_, h)| active(h))
                        || STATE.with_borrow(|s| s.picking)
                    {
                        return;
                    }
                    action(command);
                    window.prevent_default();
                    app.stop_propagation();
                });
                cx.on_release(move |_, _| drop(keys)).detach();
                MarkupCanvas::new(move |event| {
                    if ink_windows::session() == session {
                        action(event);
                    }
                }, w, cx)
            })
        },
    )?;
    let hwnd = view
        .update(&mut cx, |_, w, _| settings_window::hwnd(w))
        .ok()
        .flatten();
    if let Some(h) = hwnd
        && unsafe { SetWindowSubclass(h, Some(proc), 1, 0) } != 0
    {
        VIEW.set(Some((view, h)));
        return Ok(h);
    }
    let _ = view.update(&mut cx, |_, w, _| w.remove_window());
    Err(io::Error::other("Could not attach canvas HWND").into())
}
fn post(h: HWND, code: usize) -> bool {
    unsafe { PostMessageW(h, WORK, code, ink_windows::session()) != 0 }
}
fn active(h: HWND) -> bool {
    STATE.with_borrow(|s| {
        s.active
            && s.input == h
            && !s.screenshot_busy
            && s.color_dialog.is_null()
    })
}
fn action(a: CanvasAction) {
    let Some((_, h)) = VIEW.get() else { return };
    if !active(h) {
        return;
    }
    if STATE.with_borrow(|s| s.picking) {
        match a {
            CanvasAction::Down(Button::Primary, p) if PICK.get().is_none() => {
                if post(h, 3) {
                    PICK.set(Some(p))
                }
            }
            CanvasAction::Escape => {
                post(h, 1);
            }
            _ => {}
        }
        return;
    }
    let changed = STATE.with_borrow_mut(|s| match a {
        CanvasAction::Down(b, p) => {
            let tool = if b == Button::Primary {
                s.tool
            } else {
                Tool::Outline(Outline::Rectangle)
            };
            let started = s.drawing.begin(b, tool, s.style, p);
            if started {
                if unsafe { GetCapture() } == h {
                    OWNER.set(Some(b))
                } else {
                    s.drawing.finish()
                }
            }
            started
        }
        CanvasAction::Move(p, shift) => s.drawing.drag_with_aspect(p, shift),
        CanvasAction::Up(b, p, shift) => {
            let r = s.drawing.release_with_aspect(b, p, shift);
            if r.is_some() {
                OWNER.set(None);
                if b == Button::Primary {
                    super::observe_markup("release", &s.drawing);
                }
            }
            r.unwrap_or(false)
        }
        CanvasAction::Aspect(shift) => s.drawing.update_aspect(shift),
        CanvasAction::Undo => s.drawing.undo(),
        CanvasAction::Redo => s.drawing.redo_completed(),
        _ => false,
    });
    if a == CanvasAction::Undo && OWNER.take().is_some() && unsafe { GetCapture() } == h {
        unsafe { ReleaseCapture() };
    }
    if changed {
        STATE.with_borrow_mut(|s| s.pending_frame = None);
        if !DIRTY.get() {
            DIRTY.set(post(h, 0));
        }
    }
    match a {
        CanvasAction::Escape => {
            post(h, 2);
        }
        CanvasAction::FocusPanel => {
            post(h, 4);
        }
        _ => {}
    }
}
pub(super) fn refresh() -> gpui::Result<()> {
    if let (Some((v, _)), Some(mut cx)) = (VIEW.get(), UI.with_borrow(Clone::clone)) {
        let marks = STATE.with_borrow(|s| s.drawing.marks().cloned().collect());
        v.update(&mut cx, |v, _, cx| v.replace_marks(marks, cx))?;
    }
    Ok(())
}
#[cfg(test)]
pub(super) fn handle() -> Option<WindowHandle<MarkupCanvas>> {
    VIEW.get().map(|(view, _)| view)
}

#[cfg(test)]
pub(super) fn send_retired_escape(hwnd: HWND, generation: isize) {
    // SAFETY: The lifecycle test targets only its own registered canvas.
    unsafe { SendMessageW(hwnd, WORK, 2, generation) };
}

pub(super) fn owns(hwnd: HWND) -> bool {
    VIEW.get().is_some_and(|(_, h)| h == hwnd)
}
pub(super) fn shutdown() {
    OWNER.set(None);
    PICK.set(None);
    DIRTY.set(false);
    if let Some((view, hwnd)) = VIEW.take() {
        // SAFETY: This HWND belongs to the retiring view on the GUI thread.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        if let Some(mut cx) = UI.with_borrow(Clone::clone) {
            if let Err(error) = view.update(&mut cx, |_, window, _| window.remove_window()) {
                eprintln!("Could not remove canvas: {error}");
            }
        }
    }
}
fn sample(h: HWND, p: Point, session: isize) {
    let layers = STATE.with_borrow_mut(|s| {
        s.picking = false;
        [
            h,
            s.veil,
            s.panel,
            s.tip,
            ink_windows::focus_hint_hwnd(),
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
    if active(h) && ink_windows::session() == session {
        let mut point = POINT { x: p.x, y: p.y };
        let result = if unsafe { ClientToScreen(h, &mut point) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            super::eyedropper::sample(point, &layers)
        };
        super::finish_eyedropper_sample(session, result);
    }
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: usize, l: isize, id: usize, _: usize) -> isize {
    unsafe {
        // A retired HWND can still receive native callbacks until GPUI drops it.
        // Those callbacks must not touch the next canvas's shared bridge state.
        if m != WM_NCDESTROY && !owns(h) {
            if matches!(m, WORK | super::CLOSE | WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYFIRST..=WM_KEYLAST) {
                return 0;
            }
            return DefSubclassProc(h, m, w, l);
        }
        match m {
            WORK => {
                if l != ink_windows::session() || !active(h) {
                    if w == 0 && l == ink_windows::session() {
                        DIRTY.set(false);
                    }
                    return 0;
                }
                if w != 0 && (GetForegroundWindow() != h || GetFocus() != h) {
                    if w == 3 {
                        PICK.set(None)
                    }
                    return 0;
                }
                match w {
                    0 => {
                        DIRTY.set(false);
                        if let Err(e) = refresh() {
                            eprintln!("Canvas update: {e}");
                        }
                    }
                    1 => {
                        STATE.with_borrow_mut(|s| s.picking = false);
                        ink_windows::hide_picker_hint();
                    }
                    2 => {
                        super::exit_markup_after_save(h, l, super::save_before_escape);
                    }
                    3 => {
                        if let Some(p) = PICK.take()
                            && STATE.with_borrow(|s| s.picking)
                        {
                            sample(h, p, l);
                        }
                    }
                    4 => {
                        ink_windows::focus_toolbar(ToolbarButton::Pen);
                    }
                    _ => {}
                }
                return 0;
            }
            super::CLOSE => {
                let (active, marks, panel, tip) =
                    STATE.with_borrow(|s| (s.active && s.input == h, s.marks, s.panel, s.tip));
                if active {
                    super::hide_overlay(h, marks, panel, tip)
                }
                return 0;
            }
            WM_DISPLAYCHANGE if STATE.with_borrow(|s| s.active && s.input == h) => {
                super::request_overlay_close(h);
            }
            WM_SETFOCUS => ink_windows::hide_focus_hint(),
            WM_KILLFOCUS => {
                PICK.set(None);
                if STATE.with_borrow_mut(|s| std::mem::take(&mut s.picking)) {
                    ink_windows::hide_picker_hint();
                }
            }
            WM_KEYDOWN
                if l & (1 << 30) != 0
                    && (w == VK_ESCAPE as usize
                        || ((w == b'Z' as usize || w == b'Y' as usize)
                            && GetKeyState(VK_CONTROL as i32) < 0)) =>
            {
                return 0;
            }
            // GPUI releases native capture before delivering MouseUp to the view.
            // Let the owning release commit its final point; a foreign button
            // must not tear down capture for the live gesture.
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
                let b = match m {
                    WM_LBUTTONUP => Some(Button::Primary),
                    WM_RBUTTONUP => Some(Button::Secondary),
                    _ => None,
                };
                if OWNER.get().is_some() && OWNER.get() != b {
                    return 0;
                }
                IN_UP.set(true);
                let r = DefSubclassProc(h, m, w, l);
                IN_UP.set(false);
                if owns(h) && OWNER.take().is_some() {
                    STATE.with_borrow_mut(|s| s.drawing.finish());
                }
                return r;
            }
            WM_CAPTURECHANGED | WM_CANCELMODE if !IN_UP.get() => {
                if OWNER.take().is_some() {
                    STATE.with_borrow_mut(|s| s.drawing.finish());
                }
            }
            WM_NCDESTROY => {
                if VIEW.get().is_some_and(|(_, v)| v == h) {
                    VIEW.set(None);
                    OWNER.set(None);
                    DIRTY.set(false);
                    PICK.set(None);
                }
                RemoveWindowSubclass(h, Some(proc), id);
            }
            _ => {}
        }
        DefSubclassProc(h, m, w, l)
    }
}
