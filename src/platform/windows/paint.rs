#[path = "renderer.rs"]
mod renderer;

use super::STATE;
use crate::core::{Geometry, Mark, Outline, Point, Style};
use std::{fmt, io, mem::size_of, ptr, slice};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{GetClientRect, GetWindowTextW, ULW_ALPHA, UpdateLayeredWindow},
};

/// Validate the paint region. The drawing window gets its pixels from the
/// layered upload, not from its paint DC.
pub(super) unsafe fn window(hwnd: HWND, input: HWND, marks: HWND, tip: HWND) {
    // SAFETY: hwnd is the live WM_PAINT window. BeginPaint is always paired with
    // EndPaint; the caller handles layered upload and recovery.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        if hwnd != marks && !dc.is_null() {
            let mut rect = RECT::default();
            if GetClientRect(hwnd, &mut rect) != 0 {
                paint_background(dc, hwnd, input, tip, &rect);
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
// Called only for an explicit Escape with marks and a configured folder. The
// platform capture policy removes input and UI; veil and marks remain visible.
#[cfg(not(test))]
pub(super) fn capture_frame(input: HWND) -> io::Result<Frame> {
    unsafe {
        let mut r = RECT::default();
        checked_window_call(
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(input, &mut r),
            "GetWindowRect",
        )?;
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
pub(super) fn capture_frame(_: HWND) -> io::Result<Frame> {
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
        STATE.with_borrow(|state| {
            // Fresh Surface storage is already initialized to transparent black.
            renderer::render_cleared(
                surface.pixels(),
                width as usize,
                height as usize,
                state.drawing.marks(),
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

pub(super) fn sample_background(light_apps: bool) -> [u32; 2] {
    // Neutral cells bracket the fill without competing with automatic ink.
    if light_apps {
        [0x00ef_efef, 0x00ce_cece]
    } else {
        [0x002b_2b2b, 0x004d_4d4d]
    }
}

/// Use the system text/window pair for the sample only. The color swatch and
/// new marks still use the actual selected ink.
pub(super) fn contrast_sample(mut style: Style, text: u32, window: u32) -> (Style, [u32; 2]) {
    let [r, g, b, _] = text.to_le_bytes();
    style.rgb = [r, g, b];
    (style, [window; 2])
}

/// Draw a compact figure sample with two COLORREF backgrounds. The caller
/// supplies the live paint DC and sample bounds.
pub(super) unsafe fn shape_sample(
    dc: HDC,
    area: RECT,
    mut style: Style,
    background: [u32; 2],
) -> io::Result<bool> {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width < 9 || height < 9 {
        return Ok(false);
    }
    let mut source = Surface::new(width, height)?;
    style.width = std::num::NonZeroU8::new(2).unwrap();
    let sample = Mark {
        style,
        geometry: Geometry::Outline {
            shape: Outline::Rectangle,
            anchor: Point { x: 2, y: 2 },
            end: Point {
                x: width - 3,
                y: height - 3,
            },
        },
    };
    renderer::render_cleared(source.pixels(), width as usize, height as usize, [&sample])?;
    let brushes = [
        SampleBrush::new(background[0])?,
        SampleBrush::new(background[1])?,
    ];
    // SAFETY: The target paint DC and brushes are live. The source DIB is
    // distinct and has no outstanding CPU slice.
    unsafe {
        for y in (area.top..area.bottom).step_by(4) {
            for x in (area.left..area.right).step_by(4) {
                let cell = RECT {
                    left: x,
                    top: y,
                    right: (x + 4).min(area.right),
                    bottom: (y + 4).min(area.bottom),
                };
                let parity = ((x - area.left) / 4 + (y - area.top) / 4) & 1;
                checked_window_call(FillRect(dc, &cell, brushes[parity as usize].0), "FillRect")?;
            }
        }
        checked_window_call(
            GdiAlphaBlend(
                dc,
                area.left,
                area.top,
                width,
                height,
                source.dc,
                0,
                0,
                width,
                height,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            ),
            "GdiAlphaBlend",
        )?;
    }
    Ok(true)
}

struct SampleBrush(HBRUSH);

impl SampleBrush {
    fn new(color: u32) -> io::Result<Self> {
        // SAFETY: color is a COLORREF; the returned brush is owned by this guard.
        let handle = unsafe { CreateSolidBrush(color) };
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for SampleBrush {
    fn drop(&mut self) {
        // SAFETY: FillRect borrows this brush without selecting it into a DC.
        unsafe { DeleteObject(self.0) };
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
pub(super) unsafe fn check_theme_pixels(panel: HWND, tip: HWND, button: HWND) {
    unsafe {
        let screen = GetDC(panel);
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 32, 32);
        let old = SelectObject(dc, bitmap);
        ReleaseDC(panel, screen);
        let area = RECT {
            left: 0,
            top: 0,
            right: 32,
            bottom: 32,
        };
        for light in [true, false] {
            super::panel_theme::test_light(Some(light));
            let palette = super::panel_theme::current();
            for hwnd in [panel, tip] {
                SetPixel(dc, 0, 0, 0xff00ff);
                paint_background(dc, hwnd, std::ptr::null_mut(), tip, &area);
                assert_eq!(GetPixel(dc, 0, 0), palette.surface);
            }
            super::STATE.with_borrow_mut(|s| s.hover.0 = 11);
            for (state, color) in [
                (0, palette.hover),
                (windows_sys::Win32::UI::Controls::ODS_SELECTED, palette.text),
            ] {
                let item = windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT {
                    CtlID: 11,
                    itemState: state,
                    hDC: dc,
                    hwndItem: button,
                    rcItem: area,
                    ..Default::default()
                };
                assert!(super::panel::draw_button((&item as *const _) as isize));
                assert_eq!(GetPixel(dc, 1, 1), color);
            }
        }
        let contrast = super::panel_theme::Palette {
            surface: 0,
            text: 0xffffff,
            hover: 0,
            accent: 0xffff,
        };
        super::panel_theme::test_palette(Some(contrast));
        for (hover, edge) in [
            (0, contrast.surface),
            (11, contrast.text),
            (0, contrast.surface),
        ] {
            super::STATE.with_borrow_mut(|s| s.hover.0 = hover);
            let item = windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT {
                CtlID: 11,
                hDC: dc,
                hwndItem: button,
                rcItem: area,
                ..Default::default()
            };
            assert!(super::panel::draw_button((&item as *const _) as isize));
            assert_eq!(GetPixel(dc, 2, 2), edge);
        }
        super::panel_theme::test_light(None);
        super::STATE.with_borrow_mut(|s| s.hover = (0, None));
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
}

unsafe fn paint_background(dc: HDC, hwnd: HWND, input: HWND, tip: HWND, area: &RECT) {
    // SAFETY: The paint DC and area are valid for this call. Stock and system
    // objects are borrowed. The tooltip text is retrieved into a local buffer.
    unsafe {
        if hwnd == input {
            FillRect(dc, area, GetStockObject(BLACK_BRUSH));
        } else if hwnd == tip {
            let theme = super::panel_theme::current();
            SetDCBrushColor(dc, theme.surface);
            FillRect(dc, area, GetStockObject(DC_BRUSH));
            let mut text = [0; 256];
            let len = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
            if len > 0 {
                let old_font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                SetTextColor(dc, theme.text);
                SetBkMode(dc, TRANSPARENT as i32);
                let mut bounds = *area;
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    len,
                    &mut bounds,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
                if !old_font.is_null() {
                    SelectObject(dc, old_font);
                }
            }
        } else {
            // Native children paint all toolbar controls, including the camera.
            SetDCBrushColor(dc, super::panel_theme::current().surface);
            FillRect(dc, area, GetStockObject(DC_BRUSH));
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
                    renderer::render_cleared(source.pixels(), WIDTH, HEIGHT, [&mark]).unwrap();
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
    fn automatic_dashed_outline_contrasts_with_both_theme_cells() {
        let luminance = |pixel: u32| {
            let [b, g, r, _] = pixel.to_le_bytes();
            let linear = |value: u8| {
                let srgb = f64::from(value) / 255.0;
                if srgb <= 0.04045 {
                    srgb / 12.92
                } else {
                    ((srgb + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        };
        let mut target = Surface::new(22, 18).unwrap();
        let area = RECT {
            left: 0,
            top: 0,
            right: 22,
            bottom: 18,
        };
        for light in [false, true] {
            let style = Style {
                rgb: crate::core::InkSelection::Automatic.rgb(light),
                shape: ShapeStyle {
                    contour: ShapeContour::Dashed,
                    fill: ShapeFill::None,
                },
                ..Style::default()
            };
            let background = sample_background(light);
            // SAFETY: The test owns the live target DC and flushes before reading its DIB.
            unsafe {
                assert!(shape_sample(target.dc, area, style, background).unwrap());
                assert_ne!(GdiFlush(), 0);
            }
            let pixels = target.pixels();
            // The first top dash crosses the boundary at x=4. Its centerline
            // (y=2) is fully covered; y=0 samples untouched cells above it.
            for (cell, x) in [3, 5].into_iter().enumerate() {
                assert_eq!(pixels[x] & 0x00ff_ffff, background[cell]);
                let (a, b) = (luminance(pixels[x]), luminance(pixels[2 * 22 + x]));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast >= 3.0, "light={light}, cell={cell}: {contrast}");
            }
        }
    }

    #[test]
    fn high_contrast_sample_uses_system_ink_when_selected_ink_matches_background() {
        let mut target = Surface::new(22, 18).unwrap();
        let area = RECT {
            left: 0,
            top: 0,
            right: 22,
            bottom: 18,
        };
        // Use both polarities and a non-gray COLORREF to cover channel order.
        for (window, text, text_pixel) in [
            (0_u32, 0x00ff_ffff, 0x00ff_ffff),
            (0x00ff_ffff, 0x0000_1840, 0x0040_1800),
        ] {
            let [r, g, b, _] = window.to_le_bytes();
            for contour in [ShapeContour::Solid, ShapeContour::Dashed] {
                for fill in [ShapeFill::None, ShapeFill::Translucent, ShapeFill::Solid] {
                    let selected = Style {
                        rgb: [r, g, b],
                        shape: ShapeStyle { contour, fill },
                        ..Style::default()
                    };
                    let (sample, background) = contrast_sample(selected, text, window);
                    assert_eq!(sample.shape, selected.shape);
                    // SAFETY: The test owns the destination DIB and flushes before CPU reads.
                    unsafe {
                        assert!(shape_sample(target.dc, area, sample, background).unwrap());
                        assert_ne!(GdiFlush(), 0);
                    }
                    let pixels = target.pixels();
                    let rgb = |index: usize| pixels[index] & 0x00ff_ffff;
                    assert_eq!(rgb(0), window);
                    // The point above the first top dash is outside the fill.
                    let edge = rgb(22 + 5);
                    assert_ne!(edge, window);
                    if fill == ShapeFill::None {
                        // The centerline is fully covered, without edge antialiasing.
                        let centerline = rgb(2 * 22 + 5);
                        if contour == ShapeContour::Solid {
                            assert_eq!(centerline, text_pixel);
                        } else {
                            assert_ne!(centerline, window);
                            assert_ne!(centerline, text_pixel);
                        }
                    }
                    let center = rgb(9 * 22 + 11);
                    match fill {
                        ShapeFill::None => assert_eq!(center, window),
                        ShapeFill::Solid => assert_eq!(center, text_pixel),
                        ShapeFill::Translucent => {
                            assert_ne!(center, window);
                            assert_ne!(center, text_pixel);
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
        renderer::render_cleared(ink.pixels(), 9, 7, [&mark]).unwrap();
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
    fn button_sample_changes_with_style_without_touching_pixels_outside_bounds() {
        let mut target = Surface::new(35, 32).unwrap();
        // SAFETY: The test owns the live target DC. An undersized sample must
        // exit without issuing any GDI writes.
        unsafe {
            let tiny = RECT {
                left: 3,
                top: 5,
                right: 11,
                bottom: 13,
            };
            assert!(
                !shape_sample(target.dc, tiny, Style::default(), sample_background(true)).unwrap()
            );
            assert_ne!(GdiFlush(), 0);
        }
        assert!(target.pixels().iter().all(|&pixel| pixel == 0));
        let area = RECT {
            left: 3,
            top: 5,
            right: 25,
            bottom: 23,
        };
        let mut draw = |style, light| {
            target.pixels().fill(0);
            // SAFETY: Only the test-owned DIB is drawn into. Flush before CPU reads.
            unsafe {
                assert!(shape_sample(target.dc, area, style, sample_background(light)).unwrap());
                assert_ne!(GdiFlush(), 0);
            }
            for (i, &pixel) in target.pixels().iter().enumerate() {
                if !(3..25).contains(&(i % 35)) || !(5..23).contains(&(i / 35)) {
                    assert_eq!(pixel & 0x00ff_ffff, 0);
                }
            }
            target
                .pixels()
                .iter()
                .map(|p| p & 0x00ff_ffff)
                .collect::<Vec<_>>()
        };
        let no_fill = Style {
            rgb: [246, 80, 36],
            shape: ShapeStyle {
                contour: ShapeContour::Dashed,
                fill: ShapeFill::None,
            },
            ..Style::default()
        };
        let solid = Style {
            shape: ShapeStyle {
                fill: ShapeFill::Solid,
                ..no_fill.shape
            },
            ..no_fill
        };
        let center = 14 * 35 + 14;
        let pixels = draw(solid, true);
        assert_eq!(pixels[center], 0xf65024);
        assert_eq!(draw(solid, false)[center], 0xf65024);
        let light = draw(no_fill, true);
        let dark = draw(no_fill, false);
        let adjacent_cell = 17 * 35 + 14;
        assert_eq!(light[center], 0xef_efef);
        assert_eq!(light[adjacent_cell], 0xce_cece);
        assert_eq!(dark[center], 0x2b_2b2b);
        assert_eq!(dark[adjacent_cell], 0x4d_4d4d);
        assert_ne!(
            draw(
                Style {
                    shape: ShapeStyle {
                        contour: ShapeContour::Solid,
                        ..no_fill.shape
                    },
                    ..no_fill
                },
                true
            ),
            light
        );
        let recolored = draw(
            Style {
                rgb: [29, 144, 223],
                ..solid
            },
            true,
        );
        assert_eq!(recolored[center], 0x1d90df);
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
        renderer::render_cleared(surface.pixels(), 13, 9, [&mark]).unwrap();
        assert_eq!(surface.pixels(), &reference);
        assert_eq!(
            surface.pixels()[2 * 13 + 3].to_le_bytes(),
            [25, 50, 100, 128]
        );
        assert_eq!(surface.pixels()[6 * 13 + 3], 0);
        // SAFETY: The live DC still has this DIB selected, both coordinates
        // lie inside it, and there is no outstanding Rust borrow of the bits.
        let (top, bottom) = unsafe { (GetPixel(surface.dc, 3, 2), GetPixel(surface.dc, 3, 6)) };
        assert_eq!(top, u32::from_le_bytes([100, 50, 25, 0]));
        assert_eq!(bottom, 0);
        renderer::render(surface.pixels(), 13, 9, []).unwrap();
        assert!(surface.pixels().iter().all(|&pixel| pixel == 0));
    }
}
