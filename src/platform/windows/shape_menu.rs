use crate::core::{ShapeContour, ShapeFill, ShapeStyle};
use std::{io, ptr::null};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::VK_ESCAPE, WindowsAndMessaging::*},
    },
    core::w,
};

const DASHED: i32 = 1;
pub(super) const SOLID_CONTOUR: i32 = 2;
const LIGHT_FILL: i32 = 3;
const SOLID_FILL: i32 = 4;
pub(super) const NO_FILL: i32 = 5;

pub(super) fn apply(style: &mut ShapeStyle, command: i32) {
    match command {
        DASHED => style.contour = ShapeContour::Dashed,
        SOLID_CONTOUR => style.contour = ShapeContour::Solid,
        LIGHT_FILL => style.fill = ShapeFill::Translucent,
        SOLID_FILL => style.fill = ShapeFill::Solid,
        NO_FILL => style.fill = ShapeFill::None,
        _ => (),
    }
}

struct Menu(HMENU, super::super::menu_theme::Background);

impl Menu {
    fn new(style: ShapeStyle) -> io::Result<Self> {
        // SAFETY: The guard owns the menu, and all labels are static UTF-16 strings.
        unsafe {
            let handle = CreatePopupMenu();
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut menu = Self(handle, Default::default());
            for (id, label, checked) in [
                (
                    DASHED,
                    w!("Контур: полупрозрачный пунктир"),
                    style.contour == ShapeContour::Dashed,
                ),
                (
                    SOLID_CONTOUR,
                    w!("Контур: сплошной"),
                    style.contour == ShapeContour::Solid,
                ),
                (0, null(), false),
                (
                    LIGHT_FILL,
                    w!("Заливка: полупрозрачная"),
                    style.fill == ShapeFill::Translucent,
                ),
                (
                    SOLID_FILL,
                    w!("Заливка: сплошная"),
                    style.fill == ShapeFill::Solid,
                ),
                (NO_FILL, w!("Без заливки"), style.fill == ShapeFill::None),
            ] {
                let flags = if id == 0 {
                    MF_SEPARATOR
                } else {
                    MF_STRING | if checked { MF_CHECKED } else { 0 }
                };
                if AppendMenuW(handle, flags, id as usize, label) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if !super::super::menu_theme::prepare(handle, &mut menu.1) {
                return Err(io::Error::last_os_error());
            }
            Ok(menu)
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: The popup is not attached to a window and has a single owner.
        unsafe { DestroyMenu(self.0) };
    }
}

pub(super) unsafe fn choose(panel: HWND, button: HWND, style: ShapeStyle) -> io::Result<i32> {
    let menu = Menu::new(style)?;
    // SAFETY: The menu guard and the caller's windows live through tracking.
    unsafe { track_popup(panel, button, menu.0) }
}

pub(super) unsafe fn track_popup(panel: HWND, button: HWND, menu: HMENU) -> io::Result<i32> {
    let mut rect = RECT::default();
    // SAFETY: The caller owns the live windows on this GUI thread. Menu and
    // exclusion rectangle live through the modal call; no State borrow crosses it.
    unsafe {
        if GetWindowRect(button, &mut rect) == 0 {
            return Err(io::Error::last_os_error());
        }
        let placement = TPMPARAMS {
            cbSize: size_of::<TPMPARAMS>() as u32,
            rcExclude: rect,
        };
        let filter = SetWindowsHookExW(
            WH_MSGFILTER,
            Some(menu_key_filter),
            std::ptr::null_mut(),
            GetCurrentThreadId(),
        );
        if filter.is_null() {
            return Err(io::Error::last_os_error());
        }
        let command = TrackPopupMenuEx(
            menu,
            TPM_NONOTIFY | TPM_RETURNCMD | TPM_VERTICAL,
            rect.left,
            rect.bottom,
            panel,
            &placement,
        );
        UnhookWindowsHookEx(filter);
        // TPM_RETURNCMD deliberately uses zero for both cancellation and failure.
        Ok(command)
    }
}

pub(super) unsafe extern "system" fn menu_key_filter(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: WH_MSGFILTER supplies a live MSG for MSGF_MENU on this thread.
    unsafe {
        if code == MSGF_MENU as i32
            && let Some(key) = (l as *const MSG).as_ref()
            && key.message == WM_KEYDOWN
            && key.wParam == VK_ESCAPE as usize
        {
            let input = super::STATE.with_borrow(|s| {
                if s.active && s.style_menu_open {
                    s.input
                } else {
                    std::ptr::null_mut()
                }
            });
            if !input.is_null() {
                super::STATE.with_borrow_mut(|s| s.modal_escape = true);
                EndMenu();
                return 1;
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_menu_checks_one_option_per_group_and_commands_keep_the_other_group() {
        for (contour, contour_id) in [
            (ShapeContour::Dashed, DASHED),
            (ShapeContour::Solid, SOLID_CONTOUR),
        ] {
            for (fill, fill_id) in [
                (ShapeFill::Translucent, LIGHT_FILL),
                (ShapeFill::Solid, SOLID_FILL),
                (ShapeFill::None, NO_FILL),
            ] {
                let mut style = ShapeStyle { contour, fill };
                let menu = Menu::new(style).unwrap();
                for id in [DASHED, SOLID_CONTOUR, LIGHT_FILL, SOLID_FILL, NO_FILL] {
                    // SAFETY: This test owns the live menu and uses command identifiers.
                    let state = unsafe { GetMenuState(menu.0, id as u32, MF_BYCOMMAND) };
                    assert_ne!(state, u32::MAX);
                    assert_eq!(state & MF_CHECKED != 0, id == contour_id || id == fill_id);
                }
                apply(&mut style, 0);
                assert_eq!(style, ShapeStyle { contour, fill });
                let (next_contour, next_contour_id) = if contour == ShapeContour::Dashed {
                    (ShapeContour::Solid, SOLID_CONTOUR)
                } else {
                    (ShapeContour::Dashed, DASHED)
                };
                apply(&mut style, next_contour_id);
                assert_eq!(
                    style,
                    ShapeStyle {
                        contour: next_contour,
                        fill
                    }
                );
                for (next_fill, next_fill_id) in [
                    (ShapeFill::Translucent, LIGHT_FILL),
                    (ShapeFill::Solid, SOLID_FILL),
                    (ShapeFill::None, NO_FILL),
                ] {
                    apply(&mut style, next_fill_id);
                    assert_eq!(
                        style,
                        ShapeStyle {
                            contour: next_contour,
                            fill: next_fill
                        }
                    );
                }
            }
        }
    }
}
