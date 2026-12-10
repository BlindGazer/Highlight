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
thread_local! {
 static VIEW:Cell<Option<(WindowHandle<MarkupCanvas>, HWND)>>=const{Cell::new(None)};
 static OWNER:Cell<Option<Button>>=const{Cell::new(None)};
 static IN_UP:Cell<bool>=const{Cell::new(false)};
 static DIRTY:Cell<bool>=const{Cell::new(false)};
 static PICK:Cell<Option<Point>>=const{Cell::new(None)};
}
pub(super) fn create() -> gpui::Result<HWND> {
    if let Some((_, h)) = VIEW.get() {
        return Ok(h);
    }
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
        |w, cx| {
            w.on_window_should_close(cx, |_, _| false);
            cx.new(|cx| MarkupCanvas::new(action, w, cx))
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
            && !s.camera_notice
            && s.color_dialog.is_null()
            && !s.style_menu_open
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
                OWNER.set(None)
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
pub(super) fn owns(hwnd: HWND) -> bool {
    VIEW.get().is_some_and(|(_, h)| h == hwnd)
}
pub(super) fn reset() {
    OWNER.set(None);
    PICK.set(None);
    DIRTY.set(false);
    let _ = refresh();
}
pub(super) fn shutdown() {
    if let Some((v, h)) = VIEW.take() {
        unsafe { ShowWindow(h, SW_HIDE) };
        if let Some(mut cx) = UI.with_borrow(Clone::clone) {
            let _ = v.update(&mut cx, |_, w, _| w.remove_window());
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
                        if super::save_before_escape(h) && active(h) && ink_windows::session() == l
                        {
                            super::request_overlay_close(h);
                        }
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
                if OWNER.take().is_some() {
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
