use super::{CLEAR, STATE};
use crate::core::Mark;
use std::{mem::zeroed, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::GetClientRect,
};
use windows_sys::core::w;

/// Paint the selected layer; marks are color-keyed, not dimmed.
pub(super) unsafe fn window(hwnd: HWND, input: HWND, marks: HWND, tip: HWND) {
    // SAFETY: hwnd is the live window from WM_PAINT. BeginPaint is paired with
    // EndPaint, and the compatible bitmap is deselected before being deleted.
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        if !dc.is_null() {
            let mut rect: RECT = zeroed();
            if GetClientRect(hwnd, &mut rect) != 0 {
                let memory = CreateCompatibleDC(dc);
                if !memory.is_null() {
                    let bitmap = CreateCompatibleBitmap(dc, rect.right, rect.bottom);
                    if !bitmap.is_null() {
                        let previous = SelectObject(memory, bitmap);
                        if !previous.is_null() {
                            paint_layer(memory, hwnd, input, marks, tip, &rect);
                            BitBlt(dc, 0, 0, rect.right, rect.bottom, memory, 0, 0, SRCCOPY);
                            SelectObject(memory, previous);
                        }
                        DeleteObject(bitmap);
                    }
                    DeleteDC(memory);
                }
            }
        }
        EndPaint(hwnd, &ps);
    }
}

unsafe fn paint_layer(dc: HDC, hwnd: HWND, input: HWND, marks: HWND, tip: HWND, area: &RECT) {
    // SAFETY: dc and area are valid for the duration of painting. Stock objects
    // are borrowed; created brushes and pens are deleted after deselection.
    unsafe {
        if hwnd == input {
            FillRect(dc, area, GetStockObject(BLACK_BRUSH));
            return;
        }
        if hwnd == marks {
            let background = CreateSolidBrush(CLEAR);
            if background.is_null() {
                return;
            }
            FillRect(dc, area, background);
            DeleteObject(background);
            let pen = CreatePen(PS_SOLID, 4, 0x004040ed);
            if pen.is_null() {
                return;
            }
            let old_pen = SelectObject(dc, pen);
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            STATE.with_borrow(|state| {
                for mark in state.drawing.marks() {
                    match mark {
                        Mark::Stroke(points) => {
                            if let Some(first) = points.first() {
                                MoveToEx(dc, first.x, first.y, null_mut());
                                if points.len() == 1 {
                                    LineTo(dc, first.x + 1, first.y);
                                }
                                for point in &points[1..] {
                                    LineTo(dc, point.x, point.y);
                                }
                            }
                        }
                        Mark::Frame { from, to } => {
                            Rectangle(
                                dc,
                                from.x.min(to.x),
                                from.y.min(to.y),
                                from.x.max(to.x) + 1,
                                from.y.max(to.y) + 1,
                            );
                        }
                    }
                }
            });
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(pen);
            return;
        }
        if hwnd == tip {
            FillRect(dc, area, GetSysColorBrush(COLOR_INFOBK));
            SetBkMode(dc, TRANSPARENT as i32);
            let text = w!("Сделать снимок экрана (Win+Shift+S)");
            let mut bounds = *area;
            DrawTextW(
                dc,
                text,
                -1,
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            return;
        }
        // Minimal camera glyph; the actual toolbar is outside this experiment.
        FillRect(dc, area, GetSysColorBrush(COLOR_WINDOW));
        let old_pen = SelectObject(dc, GetStockObject(BLACK_PEN));
        let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        Rectangle(dc, 10, 15, 34, 31);
        Rectangle(dc, 17, 11, 27, 16);
        Ellipse(dc, 17, 17, 27, 28);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
    }
}
