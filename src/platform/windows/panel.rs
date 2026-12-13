use super::STATE;
use crate::core::{Brush, InkSelection, Tool};
use std::{io, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::ClientToScreen,
    System::Threading::GetCurrentThreadId,
    UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[path = "panel_layout.rs"]
mod layout;
pub(super) use layout::{CARD_HORIZONTAL_MARGIN, CARD_SIDE_GAP, CARD_VERTICAL_GAP, CARD_VERTICAL_MARGIN, scale, toolbar_origin};

fn finish_modal_escape() -> bool {
    let pending = STATE.with_borrow_mut(|s| std::mem::take(&mut s.modal_escape) && s.active);
    if pending {
        let input = STATE.with_borrow(|s| s.input);
        unsafe {
            SendMessageW(input, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        }
    }
    pending
}

thread_local! {
    static COLOR_AFFINITY_ERROR: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// Returns whether the caller should restore the palette focus immediately.
pub(super) unsafe fn choose_color(panel: HWND) -> bool {
    // SAFETY: The modal API uses the custom color array only until it returns.
    // No model borrow crosses the modal message loop.
    unsafe {
        let session = super::ink_windows::session();
        let [r, g, b] = STATE.with_borrow(|s| s.style.rgb);
        let mut colors = [0u32; 16];
        let mut dialog = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: panel,
            rgbResult: u32::from_le_bytes([r, g, b, 0]),
            lpCustColors: colors.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN | CC_ENABLEHOOK,
            lpfnHook: Some(color_hook),
            ..Default::default()
        };
        let key_filter = SetWindowsHookExW(
            WH_MSGFILTER,
            Some(color_key_filter),
            null_mut(),
            GetCurrentThreadId(),
        );
        if key_filter.is_null() {
            super::show_rgb_notice(&io::Error::last_os_error(), session);
            return false;
        }
        let input = STATE.with_borrow(|s| s.input);
        // The common dialog disables its owner, not the separate drawing veil.
        let restore_input = IsWindowEnabled(input) != 0;
        if restore_input {
            EnableWindow(input, 0);
        }
        COLOR_AFFINITY_ERROR.set(None);
        let chosen = read_color_dialog(&mut dialog)
            .map_err(|code| io::Error::other(format!("ChooseColorW (0x{code:04X})")));
        let chosen = COLOR_AFFINITY_ERROR.take().map_or(chosen, |code| {
            Err(io::Error::other(format!("ChooseColorW capture exclusion: {}", io::Error::from_raw_os_error(code))))
        });
        UnhookWindowsHookEx(key_filter);
        finish_color_dialog(input, restore_input, chosen, session)
    }
}
unsafe fn finish_color_dialog(
    input: HWND,
    restore_input: bool,
    chosen: io::Result<Option<[u8; 3]>>,
    session: isize,
) -> bool {
    unsafe {
        let close_overlay = STATE.with_borrow_mut(|s| {
            s.color_dialog = null_mut();
            std::mem::take(&mut s.close_after_color_dialog)
        });
        if restore_input {
            EnableWindow(input, 1);
        }
        if finish_modal_escape() {
            return false;
        }
        if close_overlay {
            SendMessageW(input, super::CLOSE, 0, 0);
            return false;
        }
        if session != super::ink_windows::session() {
            return false;
        }
        match chosen {
            Ok(Some(rgb)) => super::select_ink(InkSelection::Custom(rgb)),
            Ok(None) => {},
            Err(error) => {
                super::show_rgb_notice(&error, session);
                return false;
            }
        }
        true
    }
}

// The caller keeps the owner, hook, and custom color buffers valid during tracking.
unsafe fn read_color_dialog(dialog: &mut CHOOSECOLORW) -> Result<Option<[u8; 3]>, u32> {
    // SAFETY: The caller supplies a valid dialog configuration. Read the common
    // dialog error immediately, before unhooking or reenabling any window.
    unsafe {
        if ChooseColorW(dialog) != 0 {
            let [r, g, b, _] = dialog.rgbResult.to_le_bytes();
            Ok(Some([r, g, b]))
        } else {
            match CommDlgExtendedError() {
                0 => Ok(None),
                code => Err(code),
            }
        }
    }
}

#[cfg(test)]
#[test]
fn color_dialog_reports_bad_structure_as_failure_not_cancellation() {
    let mut invalid = CHOOSECOLORW::default();
    // SAFETY: The structure is writable and has no borrowed pointers. Its
    // deliberately invalid size causes immediate validation without a UI.
    assert_eq!(
        unsafe { read_color_dialog(&mut invalid) },
        Err(CDERR_STRUCTSIZE)
    );
}

unsafe extern "system" fn color_key_filter(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: WH_MSGFILTER supplies a live MSG for nonnegative codes. This
    // hook runs only on our GUI thread while the native color picker is open.
    unsafe {
        if code == MSGF_DIALOGBOX as i32
            && let Some(key) = (l as *const MSG).as_ref()
            && key.message == WM_KEYDOWN
            && key.wParam == VK_ESCAPE as usize
        {
            let (input, dialog) = STATE.with_borrow(|s| (s.input, s.color_dialog));
            if !dialog.is_null()
                && (key.hwnd == dialog || IsChild(dialog, key.hwnd) != 0)
                && super::request_overlay_close(input)
            {
                STATE.with_borrow_mut(|s| s.modal_escape = true);
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, w, l)
    }
}

fn register_color_dialog(hwnd: HWND) -> u32 {
    STATE.with_borrow_mut(|s| {
        s.color_dialog = hwnd;
        s.capture_privacy.markup_controls_affinity()
    })
}

#[test]
fn rgb_dialog_registration_uses_current_markup_capture_policy() {
    let hwnd = 1usize as HWND; // Identity only; no native window is accessed.
    assert_eq!(register_color_dialog(hwnd), WDA_EXCLUDEFROMCAPTURE);
    STATE.with_borrow_mut(|s| {
        assert_eq!(s.color_dialog, hwnd);
        s.capture_privacy = super::capture_privacy::CapturePrivacy::including_controls_for_test();
    });
    assert_eq!(register_color_dialog(hwnd), WDA_NONE);
    STATE.with_borrow_mut(|s| {
        s.color_dialog = null_mut();
        s.capture_privacy = Default::default();
    });
    assert_eq!(register_color_dialog(hwnd), WDA_EXCLUDEFROMCAPTURE);
    STATE.with_borrow_mut(|s| s.color_dialog = null_mut());
}

unsafe extern "system" fn color_hook(hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> usize {
    if msg == WM_INITDIALOG {
        let affinity = register_color_dialog(hwnd);
        // SAFETY: hwnd is the top-level dialog in this process. Abort opening
        // if the OS rejects the requested policy. No STATE borrow crosses Win32.
        unsafe {
            if let Err(error) = super::capture_privacy::apply_control(
                hwnd, super::capture_privacy::CaptureControl::Markup, affinity,
            ) {
                COLOR_AFFINITY_ERROR.set(Some(error.raw_os_error().unwrap_or(ERROR_GEN_FAILURE as i32)));
                if EndDialog(hwnd, 0) == 0 {
                    ShowWindow(hwnd, SW_HIDE);
                    PostMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0);
                }
                return 1;
            }
        }
    }
    0
}

pub(super) unsafe fn check_document_pick(input: HWND) -> io::Result<()> {
    unsafe {
        use crate::core::{Button, Point};
        let mut origin = POINT { x: 0, y: 0 };
        assert_ne!(ClientToScreen(input, &mut origin), 0);
        let saved = STATE.with_borrow_mut(|s| {
            s.active = true;
            let prev = (s.style, s.ink_selection);
            for (x, brush) in [(1, Brush::Pen), (2, Brush::Marker)] {
                let p = Point { x, y: 0 };
                let mut style = s.style;
                style.brush = brush;
                style.rgb = [0, 64, 0];
                s.drawing.begin(Button::Primary, Tool::Freehand, style, p);
                s.drawing.release(Button::Primary, p);
            }
            prev
        });
        let (veil, marks) = STATE.with_borrow(|s| (s.veil, s.marks));
        for hwnd in [veil, marks] {
            if SetWindowPos(
                hwnd,
                null_mut(),
                -30000,
                -30000,
                3,
                1,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        super::PICK_CHECK.set(true);
        super::PICK_FAILED.set(false);
        let result = super::eyedropper::with_check_scene(origin, veil, marks, || {
            for (x, expected) in [[0x12, 0x34, 0x56], [0x78, 0x9a, 0xbc], [0xc0, 0x80, 0x40]]
                .into_iter()
                .enumerate()
            {
                let prior =
                    STATE.with_borrow(|s| format!("{:?}", s.drawing.marks().collect::<Vec<_>>()));
                // This addressed sampling probe does not acquire the foreground.
                STATE.with_borrow_mut(|s| s.picking = true);
                SendMessageW(input, WM_LBUTTONDOWN, 0, x as LPARAM);
                SendMessageW(input, WM_LBUTTONUP, 0, x as LPARAM);
                STATE.with_borrow_mut(|s| {
                    assert_eq!(s.style.rgb, expected);
                    assert_eq!(
                        format!("{:?}", s.drawing.marks().collect::<Vec<_>>()),
                        prior
                    );
                    let p = Point {
                        x: 10 + x as i32,
                        y: 5,
                    };
                    s.drawing.begin(Button::Primary, Tool::Freehand, s.style, p);
                    s.drawing.release(Button::Primary, p);
                    assert_eq!(s.drawing.marks().last().unwrap().style.rgb, expected);
                });
            }
            assert!(!super::PICK_FAILED.get());
            let before = STATE.with_borrow(|s| {
                (
                    s.ink_selection,
                    s.style,
                    format!("{:?}", s.drawing.marks().collect::<Vec<_>>()),
                )
            });
            // This addressed sampling probe does not acquire the foreground.
            STATE.with_borrow_mut(|s| s.picking = true);
            SendMessageW(input, WM_LBUTTONDOWN, 0, 3);
            assert!(super::PICK_FAILED.replace(false));
            assert_eq!(
                before,
                STATE.with_borrow(|s| (
                    s.ink_selection,
                    s.style,
                    format!("{:?}", s.drawing.marks().collect::<Vec<_>>())
                ))
            );
            Ok(())
        });
        super::PICK_CHECK.set(false);
        for hwnd in [marks, veil] {
            ShowWindow(hwnd, SW_HIDE);
        }
        STATE.with_borrow_mut(|s| {
            s.active = false;
            s.drawing = Default::default();
            (s.style, s.ink_selection) = saved;
        });
        result
    }
}
