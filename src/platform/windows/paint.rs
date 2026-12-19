#[path = "renderer.rs"]
mod renderer;

// Test-only bridge to compare the existing software rasterizer with GPUI paths.
#[cfg(test)]
pub(crate) fn render_comparison_layer(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    marks: &[crate::core::Mark],
) -> std::io::Result<()> {
    renderer::render(pixels, width, height, marks)
}

use super::STATE;
use std::{fmt, io, mem::size_of, ptr, slice};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{GetClientRect, ULW_ALPHA, UpdateLayeredWindow},
};

/// Validate the paint region. The drawing window gets its pixels from the
/// layered upload, not from its paint DC.
pub(super) unsafe fn window(hwnd: HWND, black_background: bool) {
    // SAFETY: hwnd is the live WM_PAINT window. BeginPaint is always paired with
    // EndPaint; the caller handles layered upload and recovery.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        if black_background && !dc.is_null() {
            let mut rect = RECT::default();
            if GetClientRect(hwnd, &mut rect) != 0 {
                FillRect(dc, &rect, GetStockObject(BLACK_BRUSH));
            }
        }
        EndPaint(hwnd, &ps);
    }
}

/// Publish a fresh marks surface, even when the drawing is empty. Call before
/// the initial show or when a cleared, hidden window needs to be shown again.
/// The caller must not hold a STATE borrow.
pub(super) struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}
// For diagnostic capture, the caller selected controls using this exact crop.
pub(super) fn checked_capture_area(current: RECT, expected: Option<RECT>) -> io::Result<RECT> {
    let edges = |r: RECT| (r.left, r.top, r.right, r.bottom);
    if expected.is_some_and(|area| edges(area) != edges(current)) {
        return Err(io::Error::other("Область разметки изменилась до захвата кадра"));
    }
    Ok(current)
}

// Called by the draft and camera commands, never from paint processing.
#[cfg(not(test))]
pub(super) fn capture_frame(input: HWND, expected: Option<RECT>) -> io::Result<Frame> {
    unsafe {
        let mut r = RECT::default();
        checked_window_call(
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(input, &mut r),
            "GetWindowRect",
        )?;
        let r = checked_capture_area(r, expected)?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut surface = Surface::new(w, h)?;
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err(io::Error::last_os_error());
        }
        let copied = checked_window_call(
            BitBlt(
                surface.dc,
                0,
                0,
                w,
                h,
                screen,
                r.left,
                r.top,
                SRCCOPY | CAPTUREBLT,
            ),
            "BitBlt",
        );
        ReleaseDC(std::ptr::null_mut(), screen);
        copied?;
        checked_window_call(GdiFlush(), "GdiFlush")?;
        Ok(Frame {
            width: w as u32,
            height: h as u32,
            pixels: surface.pixels().iter().map(|p| p & 0xffffff).collect(),
        })
    }
}
#[cfg(test)]
thread_local! {pub(super) static TEST_FRAME:std::cell::RefCell<Option<Frame>>=const{std::cell::RefCell::new(None)};}
#[cfg(test)]
pub(super) fn capture_frame(_: HWND, _: Option<RECT>) -> io::Result<Frame> {
    TEST_FRAME
        .take()
        .ok_or_else(|| io::Error::other("Захват рабочего стола отключён в тестах"))
}
pub(super) unsafe fn refresh_marks(hwnd: HWND) -> io::Result<()> {
    // SAFETY: hwnd is a live borderless layered window. Surface owns the DIB and
    // memory DC. Release the State borrow before UpdateLayeredWindow, which may
    // dispatch window messages on the GUI thread.
    unsafe {
        let mut rect = RECT::default();
        checked_window_call(GetClientRect(hwnd, &mut rect), "GetClientRect")?;
        let (width, height) = (rect.right, rect.bottom);
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        let mut surface = Surface::new(width, height)?;
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
        let scale = if dpi == 0 { 1. } else { f64::from(dpi) / 96. };
        STATE.with_borrow(|state| {
            // Fresh Surface storage is already initialized to transparent black.
            renderer::render_cleared(
                surface.pixels(),
                width as usize,
                height as usize,
                state.drawing.marks(),
                scale,
            )
        })?;

        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let uploaded = UpdateLayeredWindow(
            hwnd,
            ptr::null_mut(),
            ptr::null(), // Preserve the window's screen position.
            &SIZE {
                cx: width,
                cy: height,
            },
            surface.dc,
            &POINT { x: 0, y: 0 },
            0,
            &blend,
            ULW_ALPHA,
        );
        checked_window_call(uploaded, "UpdateLayeredWindow")
    }
}

#[derive(Debug)]
struct WindowCallError {
    operation: &'static str,
    source: io::Error,
}

impl fmt::Display for WindowCallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.operation, self.source)
    }
}

impl std::error::Error for WindowCallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn checked_window_call(ok: i32, operation: &'static str) -> io::Result<()> {
    if ok == 0 {
        let source = io::Error::last_os_error();
        Err(io::Error::new(
            source.kind(),
            WindowCallError { operation, source },
        ))
    } else {
        Ok(())
    }
}

pub(super) struct Surface {
    pub(super) dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    count: usize,
}

impl Surface {
    pub(super) fn new(width: i32, height: i32) -> io::Result<Self> {
        if width <= 0 || height <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Размеры слоя разметки должны быть положительными",
            ));
        }
        let count = (width as usize)
            .checked_mul(height as usize)
            .filter(|&count| count <= isize::MAX as usize / size_of::<u32>())
            .ok_or_else(|| io::Error::other("Слой разметки слишком велик"))?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // Top-down, matching model coordinates.
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Dimensions are positive and the pixel count fits a Rust slice. A null
        // parent DC creates a screen-compatible memory DC; the 32-bit DIB has
        // one DWORD per pixel with no additional row padding.
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            if dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut bits = ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            let surface = Self {
                dc,
                bitmap,
                bits: bits.cast(),
                count,
            };
            if bitmap.is_null() {
                return Err(io::Error::last_os_error());
            }
            if bits.is_null() {
                return Err(io::Error::other("DIB не предоставил буфер пикселей"));
            }
            // SelectObject returns NULL on failure for bitmaps (HGDI_ERROR is
            // the documented failure sentinel for regions).
            if SelectObject(dc, bitmap).is_null() {
                return Err(io::Error::other("Не удалось выбрать DIB в контекст GDI"));
            }
            // Initialize every element before making a Rust slice, and give
            // the renderer a transparent starting buffer without relying on GDI.
            surface.bits.write_bytes(0, count);
            Ok(surface)
        }
    }

    pub(super) fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: The owned DIB has count initialized u32 pixels. No pending GDI
        // drawing overlaps CPU access; tests flush after drawing into a DIB.
        // The slice is no longer used when GDI reads the DIB for upload.
        unsafe { slice::from_raw_parts_mut(self.bits, self.count) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: Both handles are owned here. Destroying the DC deselects the
        // bitmap before deletion, even on partial construction failure.
        unsafe {
            DeleteDC(self.dc);
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{
        Brush, Button, Geometry, Mark, Outline, Point, ShapeContour, ShapeFill, ShapeStyle, Style,
        Tool,
    };
    use std::num::NonZeroU8;
    use windows_sys::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsWindowVisible, LWA_ALPHA, SetLayeredWindowAttributes,
            WS_EX_LAYERED, WS_POPUP,
        },
        w,
    };

    struct TestWindow(HWND);

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: The test owns this window and runs on its creating thread.
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn hidden_layered_window_refreshes_with_populated_and_empty_models_then_fails() {
        // SAFETY: STATIC is a built-in class. The popup has no owner, menu or
        // creation data and omits WS_VISIBLE; its handle stays on this thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                23,
                17,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "{}", io::Error::last_os_error());
        let window = TestWindow(hwnd);
        // SAFETY: The test owns the hidden layered window, and no STATE borrow
        // spans a call to refresh_marks or another Win32 operation here.
        unsafe {
            assert_eq!(IsWindowVisible(window.0), 0);
            STATE.with_borrow_mut(|state| {
                let point = Point { x: 8, y: 5 };
                assert!(state.drawing.begin(
                    Button::Primary,
                    Tool::Freehand,
                    Style::default(),
                    point
                ));
                assert_eq!(state.drawing.release(Button::Primary, point), Some(false));
                assert_eq!(state.drawing.marks().count(), 1);
            });
            refresh_marks(window.0).unwrap();
            STATE.with_borrow_mut(|state| assert!(state.drawing.undo()));
            assert_eq!(STATE.with_borrow(|state| state.drawing.marks().count()), 0);
            refresh_marks(window.0).unwrap();
            assert_eq!(IsWindowVisible(window.0), 0);

            // Setting constant alpha makes UpdateLayeredWindow fail until the
            // layered style is removed and reapplied. Never do this to the app's window.
            checked_window_call(
                SetLayeredWindowAttributes(window.0, 0, 255, LWA_ALPHA),
                "SetLayeredWindowAttributes",
            )
            .unwrap();
            assert_window_call_error(refresh_marks(window.0).unwrap_err(), "UpdateLayeredWindow");
        }
    }

    #[test]
    fn null_window_client_rect_failure_keeps_operation_and_os_error() {
        let mut rect = RECT::default();
        // SAFETY: rect is writable. GetClientRect rejects a null HWND.
        let ok = unsafe { GetClientRect(ptr::null_mut(), &mut rect) };
        let error = checked_window_call(ok, "GetClientRect").unwrap_err();
        assert_window_call_error(error, "GetClientRect");
    }

    fn assert_window_call_error(error: io::Error, operation: &str) {
        let detail = error
            .get_ref()
            .unwrap()
            .downcast_ref::<WindowCallError>()
            .unwrap();
        assert_eq!(detail.operation, operation);
        assert_eq!(error.kind(), detail.source.kind());
        assert!(detail.source.raw_os_error().is_some_and(|code| code != 0));
        let source = std::error::Error::source(&error)
            .and_then(|source| source.downcast_ref::<io::Error>())
            .unwrap();
        assert_eq!(source.raw_os_error(), detail.source.raw_os_error());
        assert_eq!(error.to_string(), format!("{operation}: {source}"));
    }

    #[test]
    fn gdi_blends_shape_preview_over_checkerboard() {
        const WIDTH: usize = 32;
        const HEIGHT: usize = 30;
        let mut source = Surface::new(WIDTH as i32, HEIGHT as i32).unwrap();
        let mut destination = Surface::new(WIDTH as i32, HEIGHT as i32).unwrap();
        let background = |x: usize, y: usize| {
            if (x / 4 + y / 4).is_multiple_of(2) {
                240
            } else {
                160
            }
        };
        let ink = [240, 120, 20];
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            for contour in [ShapeContour::Dashed, ShapeContour::Solid] {
                for (fill, fill_alpha) in [
                    (ShapeFill::None, 0),
                    (ShapeFill::Translucent, 41),
                    (ShapeFill::Solid, 255),
                ] {
                    let mark = Mark {
                        style: Style {
                            rgb: ink,
                            shape: ShapeStyle { contour, fill },
                            ..Style::default()
                        },
                        geometry: Geometry::Outline {
                            shape,
                            anchor: Point { x: 5, y: 3 },
                            end: Point { x: 27, y: 21 },
                        },
                    };
                    source.pixels().fill(0);
                    renderer::render_cleared(source.pixels(), WIDTH, HEIGHT, [&mark], 1.).unwrap();
                    for (i, pixel) in destination.pixels().iter_mut().enumerate() {
                        let gray = background(i % WIDTH, i / WIDTH);
                        *pixel = u32::from_le_bytes([gray, gray, gray, 255]);
                    }
                    // SAFETY: The two separate memory DCs have 32-bit DIBs selected.
                    // No pixel slices are borrowed. Flush on this thread before reading bits.
                    unsafe {
                        let (w, h) = (WIDTH as i32, HEIGHT as i32);
                        let result =
                            GdiAlphaBlend(destination.dc, 0, 0, w, h, source.dc, 0, 0, w, h, blend);
                        let flushed = GdiFlush();
                        assert_ne!(result, 0);
                        assert_ne!(flushed, 0);
                    }
                    // Outside the fill, on the first dash or the solid outline.
                    let (edge_x, edge_y) = match shape {
                        Outline::Rectangle => (9, 2),
                        Outline::Ellipse => (28, 12),
                    };
                    for (x, y, alpha) in [
                        (16, 11, fill_alpha),
                        (16, 12, fill_alpha),
                        (0, 29, 0),
                        (
                            edge_x,
                            edge_y,
                            if contour == ShapeContour::Solid {
                                255
                            } else {
                                204
                            },
                        ),
                    ] {
                        let gray = u16::from(background(x, y));
                        let remaining = (gray * (255 - alpha) + 127) / 255;
                        let actual = destination.pixels()[y * WIDTH + x].to_le_bytes();
                        let tolerance = u8::from(alpha != 0 && alpha != 255);
                        for (channel, component) in actual[..3].iter().zip(ink.into_iter().rev()) {
                            let expected =
                                ((u16::from(component) * alpha + 127) / 255 + remaining) as u8;
                            assert!(
                                channel.abs_diff(expected) <= tolerance,
                                "{shape:?}/{contour:?}/{fill:?} at ({x}, {y}): {channel} vs {expected}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn capture_crop_composes_known_document_veil_and_ink_offscreen() {
        use crate::core::{Geometry, Mark, Point, Style};
        let mut scene = Surface::new(9, 7).unwrap();
        let mut veil = Surface::new(9, 7).unwrap();
        let mut ink = Surface::new(9, 7).unwrap();
        let mut crop = Surface::new(5, 3).unwrap();
        let mark = Mark {
            style: Style {
                rgb: [240, 32, 16],
                width: std::num::NonZeroU8::new(1).unwrap(),
                ..Default::default()
            },
            geometry: Geometry::Stroke(vec![Point { x: 4, y: 3 }]),
        };
        renderer::render_cleared(ink.pixels(), 9, 7, [&mark], 1.).unwrap();
        veil.pixels().fill(0xff000000);
        for (level, bg) in [(0, 0xc08040), (25, 0x916030), (60, 0x4d331a)] {
            scene.pixels().fill(0xffbbaadd);
            for y in 2..5 {
                scene.pixels()[y * 9 + 2..y * 9 + 7].fill(0xffc08040);
            }
            let blend = |dc, opacity, format| unsafe {
                GdiAlphaBlend(
                    scene.dc,
                    0,
                    0,
                    9,
                    7,
                    dc,
                    0,
                    0,
                    9,
                    7,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: opacity,
                        AlphaFormat: format,
                    },
                )
            };
            assert_ne!(blend(veil.dc, super::super::settings::opacity(level), 0), 0);
            assert_ne!(blend(ink.dc, 255, AC_SRC_ALPHA as u8), 0);
            unsafe {
                assert_ne!(BitBlt(crop.dc, 0, 0, 5, 3, scene.dc, 2, 2, SRCCOPY), 0);
                assert_ne!(GdiFlush(), 0);
            }
            for (i, p) in crop.pixels().iter().enumerate() {
                let expected: u32 = if i == 7 { 0xf02010 } else { bg };
                for (actual, want) in p.to_le_bytes()[..3].iter().zip(expected.to_le_bytes()) {
                    assert!(
                        actual.abs_diff(want) <= u8::from(level != 0),
                        "level={level} pixel={i} actual={p:X} want={expected:X}"
                    );
                }
            }
        }
    }

    #[test]
    fn surface_rejects_invalid_dimensions() {
        for (width, height) in [(0, 2), (2, 0), (-1, 2), (2, i32::MIN)] {
            let result = Surface::new(width, height);
            assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
        }
        assert!(Surface::new(i32::MAX, i32::MAX).is_err());
    }

    #[test]
    fn gdi_surface_receives_top_down_premultiplied_bgra() {
        let mut surface = Surface::new(13, 9).unwrap();
        assert!(surface.pixels().iter().all(|&pixel| pixel == 0));
        // SAFETY: The owned bitmap is live and the buffer fits a DIBSECTION.
        let mut dib = DIBSECTION::default();
        let bytes = size_of::<DIBSECTION>() as i32;
        assert_eq!(
            unsafe { GetObjectW(surface.bitmap, bytes, (&mut dib as *mut DIBSECTION).cast()) },
            bytes
        );
        let bitmap = dib.dsBm;
        assert_eq!(
            (
                bitmap.bmWidth,
                bitmap.bmHeight,
                bitmap.bmWidthBytes,
                bitmap.bmBitsPixel
            ),
            (13, 9, 52, 32)
        );
        assert_eq!(bitmap.bmBits, surface.bits.cast());

        let mark = Mark {
            style: Style {
                brush: Brush::Marker,
                rgb: [200, 100, 50],
                width: NonZeroU8::new(1).unwrap(),
                ..Style::default()
            },
            geometry: Geometry::Stroke(vec![Point { x: 3, y: 2 }]),
        };
        let mut reference = [u32::MAX; 13 * 9];
        renderer::render(&mut reference, 13, 9, [&mark]).unwrap();
        renderer::render_cleared(surface.pixels(), 13, 9, [&mark], 1.).unwrap();
        assert_eq!(surface.pixels(), &reference);
        assert_eq!(
            surface.pixels()[2 * 13 + 3].to_le_bytes(),
            [21, 42, 84, 107]
        );
        assert_eq!(surface.pixels()[6 * 13 + 3], 0);
        // SAFETY: The live DC still has this DIB selected, both coordinates
        // lie inside it, and there is no outstanding Rust borrow of the bits.
        let (top, bottom) = unsafe { (GetPixel(surface.dc, 3, 2), GetPixel(surface.dc, 3, 6)) };
        assert_eq!(top, u32::from_le_bytes([84, 42, 21, 0]));
        assert_eq!(bottom, 0);
        renderer::render(surface.pixels(), 13, 9, []).unwrap();
        assert!(surface.pixels().iter().all(|&pixel| pixel == 0));
    }
}
