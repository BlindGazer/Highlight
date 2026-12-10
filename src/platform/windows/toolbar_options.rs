//! GPUI owns option windows; only placement and foreground detection use HWND.
use super::{STATE, UI, ink_windows as ink, panel, settings_window};
use crate::ui::{
    toolbar::Button,
    toolbar_options::{Event, Options},
};
use gpui::{AppContext, WindowHandle, WindowKind, WindowOptions};
use std::{cell::Cell, io, num::NonZeroU8};
use windows_sys::Win32::UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::GetForegroundWindow};
thread_local! {
 static ID:Cell<u64>=const{Cell::new(0)};
 static LIVE:Cell<Option<(Button,WindowHandle<Options>)>>=const{Cell::new(None)};
 static EXPLICIT:Cell<bool>=const{Cell::new(false)};
}
pub(super) fn expanded() -> Option<Button> {
    LIVE.get().map(|(b, _)| b)
}
pub(super) fn hide() {
    ID.set(ID.get().wrapping_add(1));
    EXPLICIT.set(false);
    if let Some((_, h)) = LIVE.take() {
        if let Some(mut cx) = UI.with_borrow(Clone::clone) {
            let _ = h.update(&mut cx, |_, w, _| w.remove_window());
        }
    }
}
fn queue(id: u64, e: Event) {
    if ID.get() != id || LIVE.get().is_none() {
        return;
    }
    if matches!(e, Event::Width(_) | Event::Close) {
        EXPLICIT.set(true)
    }
    let Some(cx) = UI.with_borrow(Clone::clone) else {
        return;
    };
    cx.spawn(async move |cx| {
        if ID.get() != id || !STATE.with_borrow(|s| s.active) {
            return;
        }
        let Some((b, h)) = LIVE.get() else { return };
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
            Event::Width(n) => {
                if let Some(n) = NonZeroU8::new(n) {
                    STATE.with_borrow_mut(|s| s.style.width = n)
                }
            }
            Event::Preview(n) => {
                super::preview_toolbar_dim(n);
                return;
            }
            Event::Save(n) => {
                let owner = STATE.with_borrow(|s| s.panel);
                super::change_preferred_dim(owner, n);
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
            ink::focus_toolbar(b);
        }
    })
    .detach();
}
pub(super) fn open(button: Button) -> gpui::Result<()> {
    let value = STATE.with_borrow(|s| match button {
        Button::Width if s.active => Some(s.style.width.get()),
        Button::Dim if s.active => Some(s.applied_dim),
        _ => None,
    });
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
    let ((x, y, width, height), _) =
        ink::popup_position(anchor, panel::scale(204, dpi), panel::scale(92, dpi))?;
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
                cx.observe_window_activation(w, move |_: &mut Options, w, _| {
                    if !w.is_window_active() {
                        queue(id, Event::Blur)
                    }
                })
                .detach();
                Options::new(button, value, lang, move |e| queue(id, e), w, cx)
            })
        },
    )?;
    if ID.get() != id {
        let _ = h.update(&mut cx, |_, w, _| w.remove_window());
        return Ok(());
    }
    LIVE.set(Some((button, h)));
    let result = (|| -> gpui::Result<()> {
        let hwnd = h
            .update(&mut cx, |_, w, _| settings_window::hwnd(w))?
            .ok_or_else(|| io::Error::other("Missing GPUI window"))?;
        ink::place(hwnd, x, y, width, height, true)?;
        Ok(())
    })();
    if result.is_err() && ID.get() == id {
        hide()
    }
    ink::refresh_toolbar();
    result
}
