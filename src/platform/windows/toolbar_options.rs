//! GPUI owns option windows; HWND identifies the live target for placement and keyboard routing.
use super::{STATE, UI, ink_windows as ink, panel, settings_window};
use crate::ui::{
    toolbar::Button,
    toolbar_options::{DIMMING_HEIGHT, DIMMING_WIDTH, Event, Options},
};
use gpui::{AppContext, WindowHandle, WindowKind, WindowOptions};
use std::{cell::Cell, io};
use windows_sys::Win32::{Foundation::HWND, UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetForegroundWindow}};
thread_local! {
 static ID:Cell<u64>=const{Cell::new(0)};
 static LIVE:Cell<Option<(Button,WindowHandle<Options>,HWND)>>=const{Cell::new(None)};
 static EXPLICIT:Cell<bool>=const{Cell::new(false)};
}
#[cfg(test)]
pub(super) fn test_handle() -> Option<WindowHandle<Options>> {
    LIVE.get().map(|(_, handle, _)| handle)
}

pub(super) fn owns(hwnd: HWND) -> bool {
    LIVE.get().is_some_and(|(_, _, current)| current == hwnd)
}

pub(super) fn expanded() -> Option<Button> {
    LIVE.get().map(|(b, _, _)| b)
}

pub(super) fn generation() -> Option<u64> {
    LIVE.get().map(|_| ID.get())
}

pub(super) fn reflow(cx: &mut gpui::AsyncApp, generation: u64, toolbar: windows_sys::Win32::Foundation::HWND,
    hidden: &[Button], work: Option<windows_sys::Win32::Foundation::RECT>,
) {
    let Some((anchor, handle, _)) = LIVE.get() else { return };
    if ID.get() != generation || EXPLICIT.get() { return; }
    let Some(hwnd) = handle.update(cx, |_, window, _| settings_window::hwnd(window)).ok().flatten() else { return };
    if unsafe { GetForegroundWindow() != hwnd } || ID.get() != generation { return; }
    let session = ink::session();
    let anchor_changed = (anchor == Button::More) != hidden.contains(&Button::Dim);
    if !anchor_changed {
        let Some(work) = work else { return };
        let Ok(button) = ink::toolbar_anchor(toolbar, anchor) else { return };
        let dpi = unsafe { GetDpiForWindow(toolbar) };
        let result = ink::reflow_dimming_client(hwnd, toolbar, button, work, dpi);
        if result.is_ok() {
            if ink::session() == session && ID.get() == generation && !EXPLICIT.get()
                && let Ok(rect) = ink::client_screen_rect(hwnd)
            {
                let _ = handle.update(cx, |view, window, cx| {
                    view.reflow_drag(rect.left as f32, (rect.right - rect.left) as f32, window.scale_factor(), cx);
                });
            }
            return;
        }
    }
    if ink::session() != session || ID.get() != generation || EXPLICIT.get() { return; }
    hide();
    if ink::session() == session && STATE.with_borrow(|s| s.active) {
        ink::refresh_toolbar();
        ink::focus_toolbar(Button::Dim);
    }
}
pub(super) fn hide() {
    ID.set(ID.get().wrapping_add(1));
    EXPLICIT.set(false);
    if let Some((_, h, _)) = LIVE.take() {
        if let Some(mut cx) = UI.with_borrow(Clone::clone) {
            let _ = h.update(&mut cx, |_, w, _| w.remove_window());
        }
    }
}
fn queue(id: u64, e: Event) {
    if ID.get() != id || LIVE.get().is_none() {
        return;
    }
    if matches!(e, Event::Close) {
        EXPLICIT.set(true)
    }
    let Some(cx) = UI.with_borrow(Clone::clone) else {
        return;
    };
    cx.spawn(async move |cx| {
        if ID.get() != id || !STATE.with_borrow(|s| s.active) {
            return;
        }
        let Some((b, h, _)) = LIVE.get() else { return };
        if matches!(e, Event::Blur)
            && (EXPLICIT.get()
                || h.update(cx, |_, w, _| {
                    settings_window::hwnd(w)
                        .is_some_and(|hwnd| unsafe { GetForegroundWindow() == hwnd })
                })
                .unwrap_or(false))
        {
            return;
        }
        match e {
            Event::Preview(n) => {
                super::preview_toolbar_dim(n);
                return;
            }
            Event::Save(n) => {
                super::change_preferred_dim(n);
                return;
            }
            _ => (),
        }
        let restore = !matches!(e, Event::Blur)
            && h.update(cx, |_, w, _| {
                settings_window::hwnd(w)
                    .is_some_and(|hwnd| unsafe { GetForegroundWindow() == hwnd })
            })
            .unwrap_or(false);
        hide();
        ink::refresh_toolbar();
        if restore && STATE.with_borrow(|s| s.active) {
            if b == Button::More {
                if let Err(error) = ink::open_overflow(cx, Some(Button::Dim)) {
                    super::show_ink_notice(crate::ui::startup_notice::Notice::InkMenuOpen, &error, ink::session(), b);
                }
            } else {
                ink::focus_toolbar(b);
            }
        }
    })
    .detach();
}
pub(super) fn open(button: Button, keyboard_focus: bool) -> gpui::Result<()> {
    let value = STATE.with_borrow(|s| s.active.then_some(s.applied_dim));
    let Some(value) = value else { return Ok(()) };
    let toggle = expanded() == Some(button);
    hide();
    if toggle {
        ink::refresh_toolbar();
        return Ok(());
    }
    let id = ID.get();
    let anchor_hwnd = ink::buttons_hwnd();
    let anchor = ink::toolbar_anchor(anchor_hwnd, button)?;
    let dpi = unsafe { GetDpiForWindow(anchor_hwnd) }.max(96);
    let width = panel::scale(DIMMING_WIDTH, dpi);
    let height = panel::scale(DIMMING_HEIGHT, dpi);
    let mut cx = UI
        .with_borrow(Clone::clone)
        .ok_or_else(|| io::Error::other("GPUI unavailable"))?;
    let lang = settings_window::language();
    let h = cx.open_window(
        WindowOptions {
            kind: WindowKind::PopUp,
            show: false,
            focus: false,
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            is_movable: false,
            ..Default::default()
        },
        move |w, cx| {
            w.on_window_should_close(cx, move |_, _| {
                queue(id, Event::Close);
                false
            });
            cx.new(|cx| {
                cx.observe_window_appearance(w, |_: &mut Options, _, cx| cx.notify()).detach();
                cx.observe_window_activation(w, move |_: &mut Options, w, _| {
                    if !w.is_window_active() {
                        queue(id, Event::Blur)
                    }
                })
                .detach();
                Options::new(value, lang, keyboard_focus, |window| {
                    let hwnd = settings_window::hwnd(window)?;
                    ink::client_screen_rect(hwnd).ok().map(|rect| rect.left as f32)
                }, move |e| queue(id, e), w, cx)
            })
        },
    )?;
    if ID.get() != id {
        let _ = h.update(&mut cx, |_, w, _| w.remove_window());
        return Ok(());
    }
    LIVE.set(Some((button, h, std::ptr::null_mut())));
    let result = (|| -> gpui::Result<()> {
        let hwnd = h
            .update(&mut cx, |_, w, _| settings_window::hwnd(w))?
            .ok_or_else(|| io::Error::other("Missing GPUI window"))?;
        if ID.get() != id { return Ok(()); }
        LIVE.set(Some((button, h, hwnd)));
        ink::place_dimming_client(hwnd, anchor_hwnd, anchor, width, height, dpi)?;
        Ok(())
    })();
    if result.is_err() && ID.get() == id {
        hide()
    }
    ink::refresh_toolbar();
    result
}
