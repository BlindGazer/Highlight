//! Opt-in pixel check of a real canvas on a known opaque background.
use super::*;
use crate::core::{Drawing, Style, Tool};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use windows::{
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::HWND,
        Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::IDXGIDevice},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Interface, Result, factory},
};
#[path = "canvas_history_tiles_test.rs"]
mod history_tiles;
#[path = "canvas_partition_test.rs"]
mod partition;

const BG: u32 = 0x274863;
const INK: u32 = 0xed4040;
struct Stage {
    ink: gpui::Entity<MarkupCanvas>,
    contrast: bool,
}
impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full().bg(gpui::rgb(BG));
        if self.contrast {
            root = root.child(
                canvas(
                    |_, _, _| (),
                    |bounds, (), w, _| {
                        let center = bounds.center();
                        // A deterministic black H, independent of fonts and DPI.
                        for (x, y, width, height) in [
                            (-56., -4., 96., 8.),
                            (-56., -27., 8., 54.),
                            (32., -27., 8., 54.),
                        ] {
                            let dip = |physical| px(physical / w.scale_factor());
                            w.paint_quad(gpui::fill(
                                gpui::Bounds {
                                    origin: point(center.x + dip(x), center.y + dip(y)),
                                    size: gpui::size(dip(width), dip(height)),
                                },
                                gpui::rgb(0),
                            ));
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        root.child(self.ink.clone())
    }
}
struct Capture {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}
impl Capture {
    fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                    .CreateForWindow(hwnd)?;
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let dev = dev.unwrap();
            let dx: IDXGIDevice = dev.cast()?;
            let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dx)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &rt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                item.Size()?,
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.StartCapture()?;
            Ok(Self {
                dev,
                ctx: ctx.unwrap(),
                pool,
                session,
            })
        }
    }
    /// Exercise WGC frame checkout/return without opening the D3D surface.
    fn discard_frame(&self) -> Result<bool> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(error) if error.code().0 == 0 => return Ok(false),
            Err(error) => return Err(error),
        };
        let size = frame.ContentSize()?;
        frame.Close()?;
        Ok(size.Width > 0 && size.Height > 0)
    }

    fn sample<const N: usize>(
        &self,
        positions: impl FnOnce(i32, i32) -> [(i32, i32); N],
    ) -> Result<Option<(i32, i32, [u32; N])>> {
        unsafe {
            let f = match self.pool.TryGetNextFrame() {
                Ok(f) => f,
                Err(e) if e.code().0 == 0 => return Ok(None),
                Err(e) => return Err(e),
            };
            let sz = f.ContentSize()?;
            let access: IDirect3DDxgiInterfaceAccess = f.Surface()?.cast()?;
            let tex: ID3D11Texture2D = access.GetInterface()?;
            let mut desc = Default::default();
            tex.GetDesc(&mut desc);
            let (x, y) = (sz.Width / 2, sz.Height / 2);
            if x <= 0 || y <= 0 || x as u32 >= desc.Width || y as u32 >= desc.Height {
                return Ok(None);
            }
            let positions = positions(x, y);
            if positions.iter().any(|&(x, y)| {
                x < 0
                    || y < 0
                    || x >= sz.Width
                    || y >= sz.Height
                    || x as u32 >= desc.Width
                    || y as u32 >= desc.Height
            }) {
                return Ok(None);
            }
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            let mut staging = None;
            self.dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.unwrap();
            self.ctx.CopyResource(&staging, &tex);
            let mut map = Default::default();
            self.ctx
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let pixel = |(x, y): (i32, i32)| {
                map.pData
                    .cast::<u8>()
                    .add(y as usize * map.RowPitch as usize + x as usize * 4)
                    .cast::<u32>()
                    .read_unaligned()
                    & 0xffffff
            };
            let sample = (x, y, positions.map(pixel));
            self.ctx.Unmap(&staging, 0);
            f.Close()?;
            Ok(Some(sample))
        }
    }
}
fn trace_wgc_shutdown() -> bool {
    std::env::var_os("HIGHLIGHT_TEST_WGC_TRACE_CLOSE").is_some()
}

#[derive(Clone, Copy, Debug)]
enum FixtureExit {
    RemoveBeforeQuit,
    KeepUntilQuit,
}

impl FixtureExit {
    fn requested() -> Option<Self> {
        match std::env::var("HIGHLIGHT_TEST_WGC_FIXTURE_EXIT").as_deref() {
            Ok("remove") => Some(Self::RemoveBeforeQuit),
            Ok("keep") => Some(Self::KeepUntilQuit),
            Err(std::env::VarError::NotPresent) => None,
            value => panic!("expected remove or keep for WGC fixture exit, got {value:?}"),
        }
    }

    fn finish(self, w: &mut Window, cx: &mut gpui::App, passed: Rc<RefCell<bool>>) {
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
        let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else {
            unreachable!()
        };
        let hwnd = raw.hwnd.get();
        // SAFETY: this is the fixture we created on this GUI thread. No other
        // window is opened before the second check, so the handle is not reused.
        assert_ne!(unsafe { IsWindow(hwnd as _) }, 0);
        if matches!(self, Self::RemoveBeforeQuit) {
            w.remove_window();
        }
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let _ = cx.update(|cx| {
                let exists = unsafe { IsWindow(hwnd as _) } != 0;
                let expected = matches!(self, Self::KeepUntilQuit);
                eprintln!("wgc shutdown: {self:?}, fixture exists before quit={exists}, expected={expected}");
                *passed.borrow_mut() = exists == expected;
                cx.quit();
            });
        }).detach();
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let trace = trace_wgc_shutdown();
        if trace { eprintln!("wgc shutdown: closing session"); }
        let session = self.session.Close();
        if trace { eprintln!("wgc shutdown: session returned {session:?}; closing pool"); }
        let pool = self.pool.Close();
        if trace { eprintln!("wgc shutdown: pool returned {pool:?}"); }
    }
}
struct Probe {
    canvas: gpui::Entity<MarkupCanvas>,
    drawing: Drawing,
    cap: Capture,
    phase: usize,
    start: Instant,
    passed: Rc<RefCell<bool>>,
}
impl Probe {
    fn next(mut self, w: &mut Window) {
        w.on_next_frame(move |w, cx| {
            let sample = self
                .cap
                .sample(|x, y| [(x, y / 2), (x, y)])
                .expect("read test HWND");
            let expected = if self.phase == 1 { INK } else { BG };
            if let Some((x, y, [c, p])) = sample.filter(|s| s.2 == [BG, expected]) {
                eprintln!(
                    "WGC phase={} control=({x},{}) #{c:06X} work=({x},{y}) #{p:06X}",
                    self.phase,
                    y / 2
                );
                match self.phase {
                    0 => {
                        let bounds = w.viewport_size();
                        let physical = |fraction: f32| {
                            super::physical(
                                point(bounds.width * fraction, bounds.height * 0.5),
                                w.scale_factor(),
                            )
                        };
                        let style = Style {
                            width: 16.try_into().unwrap(),
                            ..Style::default()
                        };
                        assert!(self.drawing.begin(
                            Button::Primary,
                            Tool::Freehand,
                            style,
                            physical(0.25)
                        ));
                        assert_eq!(
                            self.drawing.release(Button::Primary, physical(0.75)),
                            Some(true)
                        );
                    }
                    1 => assert!(self.drawing.undo()),
                    _ => {
                        *self.passed.borrow_mut() = true;
                        cx.quit();
                        return;
                    }
                }
                self.canvas.update(cx, |v, cx| {
                    v.replace_marks(self.drawing.marks().cloned().collect(), cx)
                });
                self.phase += 1;
                self.start = Instant::now();
            } else if self.start.elapsed() > Duration::from_secs(6) {
                eprintln!("timeout phase={} sample={sample:?}", self.phase);
                cx.quit();
                return;
            }
            self.next(w);
        });
        w.refresh();
    }
}
fn run_canvas_probe(
    contrast: bool,
    start_probe: impl FnOnce(gpui::Entity<MarkupCanvas>, Capture, Rc<RefCell<bool>>, &mut Window)
    + 'static,
) {
    run_canvas_probe_with_guard(contrast, false, start_probe);
}

fn run_canvas_probe_with_guard(
    contrast: bool,
    keep_hidden_window: bool,
    start_probe: impl FnOnce(gpui::Entity<MarkupCanvas>, Capture, Rc<RefCell<bool>>, &mut Window)
    + 'static,
) {
    let passed = Rc::new(RefCell::new(false));
    let result = passed.clone();
    gpui::Application::new().run(move |cx| {
        if keep_hidden_window {
            // GPUI posts WM_QUIT when its last top-level window is destroyed.
            // Keep a hidden window in both arms to separate removal from quit.
            cx.open_window(gpui::WindowOptions { show: false, focus: false, ..Default::default() },
                |_, cx| cx.new(|_| gpui::EmptyView)).unwrap();
        }
        cx.open_window(
            gpui::WindowOptions {
                titlebar: None,
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    gpui::size(px(240.), px(160.)),
                    cx,
                ))),
                ..Default::default()
            },
            move |w, cx| {
                let canvas = cx.new(|cx| MarkupCanvas::new(|_| {}, w, cx));
                let probe = canvas.clone();
                w.on_next_frame(move |w, _| {
                    let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else {
                        unreachable!()
                    };
                    let capture = Capture::new(HWND(raw.hwnd.get() as _)).unwrap();
                    start_probe(probe, capture, result, w);
                });
                cx.new(|_| Stage {
                    ink: canvas,
                    contrast,
                })
            },
        )
        .unwrap();
    });
    if trace_wgc_shutdown() { eprintln!("wgc shutdown: GPUI run returned"); }
    assert!(
        *passed.borrow(),
        "did not observe all expected canvas states"
    );
}

#[test]
#[ignore = "opens a synthetic canvas window"]
fn wgc_canvas_stroke_undo() {
    run_canvas_probe(false, |canvas, cap, passed, w| {
        Probe {
            canvas,
            drawing: Drawing::default(),
            cap,
            phase: 0,
            start: Instant::now(),
            passed,
        }
        .next(w);
    });
}

struct StrokeProbe {
    canvas: gpui::Entity<MarkupCanvas>,
    cap: Capture,
    drawing: Drawing,
    phase: usize,
    violations: usize,
    last_pixels: Option<[u32; 5]>,
    deadline: Instant,
    passed: Rc<RefCell<bool>>,
}

impl StrokeProbe {
    fn next(mut self, w: &mut Window) {
        w.on_next_frame(move |w, cx| {
            let size = w.viewport_size();
            let center = physical(point(size.width / 2., size.height / 2.), w.scale_factor());
            let sample = self
                .cap
                .sample(|x, y| {
                    // The compositor can scale a DPI-virtualized viewport. Express
                    // sample offsets in canvas coordinates, not capture pixels.
                    let sample_at = |dx: i32, dy: i32| {
                        (
                            x + (dx as f32 * x as f32 / center.x as f32).round() as i32,
                            y + (dy as f32 * y as f32 / center.y as f32).round() as i32,
                        )
                    };
                    [sample_at(-34, 0), sample_at(0, 0), sample_at(0, -55), sample_at(0, -13), sample_at(50, 20)]
                })
                .expect("read test HWND");
            if let Some((_, _, pixels @ [straight, corner, end, outside, loop_interior])) = sample {
                self.last_pixels = Some(pixels);
                let at = |x, y| Point { x: center.x + x, y: center.y + y };
                let mut advance = true;
                match self.phase {
                    0 if (straight, corner, end, outside) == (0, 0, BG, BG) => {
                        let style = Style {
                            brush: Brush::Marker,
                            rgb: [255; 3],
                            width: 8.try_into().unwrap(),
                            ..Style::default()
                        };
                        assert!(self.drawing.begin(Button::Primary, Tool::Freehand, style, at(-75, 0)));
                        for (x, y) in [(75, 0), (75, 38), (0, 38), (0, -18)] {
                            assert!(self.drawing.drag(at(x, y)));
                        }
                    }
                    1 | 2 if straight != 0 && (end == BG) == (self.phase == 1) => {
                        eprintln!("marker phase={} straight=#{straight:06X} crossing=#{corner:06X} end=#{end:06X} loop-interior=#{loop_interior:06X}", self.phase);
                        // Both centers lie on the same black crossbar. One 42% white
                        // pass is gray, and overlapping segments must not lighten it.
                        if !(0x5b5b5b..=0x7b7b7b).contains(&straight)
                            || straight.abs_diff(corner) > 0x010101
                            || loop_interior != BG
                        {
                            self.violations += 1;
                        }
                        if self.phase == 1 {
                            assert_eq!(self.drawing.release(Button::Primary, at(0, -65)), Some(true));
                        } else {
                            self.drawing = Drawing::default();
                            let style = Style { width: 16.try_into().unwrap(), ..Style::default() };
                            assert!(self.drawing.begin(Button::Primary, Tool::Freehand, style, at(-20, 40)));
                            assert!(self.drawing.drag(at(0, 0)));
                            assert_eq!(self.drawing.release(Button::Primary, at(20, 40)), Some(true));
                        }
                    }
                    3 if corner == INK => {
                        eprintln!("pen apex=#{corner:06X} outside-radius=#{outside:06X}");
                        *self.passed.borrow_mut() = self.violations == 0 && outside == BG;
                        cx.quit();
                        return;
                    }
                    _ => advance = false,
                }
                if advance {
                    self.canvas.update(cx, |canvas, cx| {
                        canvas.replace_marks(self.drawing.marks().cloned().collect(), cx);
                    });
                    self.phase += 1;
                    self.deadline = Instant::now() + Duration::from_secs(6);
                }
            }
            if Instant::now() > self.deadline {
                eprintln!("stroke probe timed out at phase {}: {:?}", self.phase, self.last_pixels.map(|colors| colors.map(|c| format!("#{c:06X}"))));
                cx.quit();
                return;
            }
            self.next(w);
        });
        w.refresh();
    }
}

// Comparison-only representation: leave Drawing and the release renderer unchanged.
fn compact_straight_runs(points: &mut Vec<Point>) {
    let mut kept = 0;
    for read in 0..points.len() {
        let next = points[read];
        if kept > 0 && points[kept - 1] == next {
            continue;
        }
        while kept >= 2 {
            let (a, b) = (points[kept - 2], points[kept - 1]);
            let ab = (i128::from(b.x) - i128::from(a.x), i128::from(b.y) - i128::from(a.y));
            let bc = (i128::from(next.x) - i128::from(b.x), i128::from(next.y) - i128::from(b.y));
            // The middle point must lie on the segment, not just its supporting line.
            if ab.0 * bc.1 != ab.1 * bc.0 || ab.0 * bc.0 + ab.1 * bc.1 <= 0 {
                break;
            }
            kept -= 1;
        }
        points[kept] = next;
        kept += 1;
    }
    points.truncate(kept);
}

#[test]
fn comparison_compaction_keeps_turns_reversals_and_coordinate_limits() {
    let p = |x, y| Point { x, y };
    for (mut input, expected) in [
        (vec![], vec![]),
        (vec![p(4, 7), p(4, 7)], vec![p(4, 7)]),
        (vec![p(0, 0), p(1, 1), p(3, 3), p(2, 2), p(2, 3), p(2, 4)],
         vec![p(0, 0), p(3, 3), p(2, 2), p(2, 4)]),
        (vec![p(i32::MIN, i32::MIN), p(0, 0), p(i32::MAX, i32::MAX)],
         vec![p(i32::MIN, i32::MIN), p(i32::MAX, i32::MAX)]),
        (vec![p(0, 0), p(4, 0), p(4, 4), p(0, 4), p(0, 0)],
         vec![p(0, 0), p(4, 0), p(4, 4), p(0, 4), p(0, 0)]),
    ] {
        compact_straight_runs(&mut input);
        assert_eq!(input, expected);
    }
}

// In-memory BITMAPV4 with explicit alpha masks. GPUI expects straight BGRA,
// while the comparison rasterizer emits premultiplied BGRA.
fn comparison_bmp(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    const HEADER: usize = 14 + 108;
    assert_eq!(pixels.len(), (width as usize) * (height as usize));
    let bytes = pixels.len() * 4;
    let mut bmp = vec![0; HEADER];
    bmp[..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, (HEADER + bytes) as u32), (10, HEADER as u32), (14, 108),
        (18, width), (22, (-(height as i32)) as u32), (30, 3), (34, bytes as u32),
        (54, 0x00ff_0000), (58, 0x0000_ff00), (62, 0x0000_00ff), (66, 0xff00_0000),
        (70, 0x7352_4742), // LCS_sRGB
    ] {
        bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bmp[26] = 1;
    bmp[28] = 32;
    bmp.reserve_exact(bytes);
    for &pixel in pixels {
        let [b, g, r, a] = pixel.to_le_bytes();
        let straight = |c| if a == 0 { 0 } else {
            ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
        };
        bmp.extend_from_slice(&[straight(b), straight(g), straight(r), a]);
    }
    bmp
}

fn comparison_image(width: u32, height: u32, pixels: &[u32], cx: &gpui::App) -> std::sync::Arc<gpui::RenderImage> {
    gpui::Image::from_bytes(gpui::ImageFormat::Bmp, comparison_bmp(width, height, pixels))
        .to_image_data(cx.svg_renderer()).expect("decode synthetic history layer")
}

#[test]
fn comparison_layer_preserves_alpha_and_order_in_memory() {
    let dot = |brush, rgb| Mark {
        style: Style { brush, rgb, width: 8.try_into().unwrap(), ..Style::default() },
        geometry: Geometry::Stroke(vec![Point { x: 8, y: 8 }]),
    };
    let red = dot(Brush::Marker, [255, 0, 0]);
    let blue = dot(Brush::Marker, [0, 0, 255]);
    let mut pixels = vec![0; 32 * 32];
    let at = 8 * 32 + 8;
    let render = |pixels: &mut [u32], marks: &[Mark]| {
        crate::windows::render_comparison_layer(pixels, 32, 32, marks).unwrap();
    };
    render(&mut pixels, std::slice::from_ref(&red));
    assert_eq!(pixels[at], 0x6b6b_0000);
    let bmp = comparison_bmp(32, 32, &pixels);
    assert_eq!(bmp[122 + at * 4..][..4], [0, 0, 255, 107]);
    assert_eq!(bmp[bmp.len()-4..], [0; 4]);
    render(&mut pixels, &[red.clone(), blue.clone()]);
    assert_eq!(pixels[at], 0xa93e_006b);
    render(&mut pixels, &[blue, red]);
    assert_eq!(pixels[at], 0xa96b_003e);
    render(&mut pixels, &[]);
    assert!(pixels.iter().all(|pixel| *pixel == 0));
}

#[test]
#[ignore = "reports CPU cost of synthetic full-size history buffers"]
fn comparison_full_size_layer_rebuild_cost() {
    // Keep the history footprint fixed in physical pixels to isolate allocation,
    // clearing and image conversion from the cost of processing longer segments.
    let mut drawing = Drawing::default();
    let style = Style { width: 8.try_into().unwrap(), ..Style::default() };
    for i in 0..128 {
        let y = 72 + (i % 32) * 10;
        let point = |j: i32| Point {
            x: 60 + (j % 23) * 9,
            y: y + if j % 2 == 0 { 7 } else { -7 },
        };
        assert!(drawing.begin(Button::Primary, Tool::Freehand, style, point(0)));
        for j in 1..95 {
            assert!(drawing.drag(point(j)));
        }
        assert_eq!(drawing.release(Button::Primary, point(95)), Some(true));
    }
    let completed = drawing.marks().cloned().collect::<Vec<_>>();
    assert!(drawing.undo());
    let after_undo = drawing.marks().cloned().collect::<Vec<_>>();
    gpui::Application::headless().run(move |cx| {
        // Origin-aligned crop that contains this fixture, not a general tile cache.
        const CROP: (u32, u32) = (320, 400);
        for (step, marks) in [("commit", &completed), ("undo", &after_undo)] {
            let mut crop_reference: Option<Vec<u32>> = None;
            for (width, height) in [CROP, (1920, 1080), (3840, 2160)] {
                let mut times = Vec::new();
                for pass in 0..3 {
                    let started = Instant::now();
                    let mut pixels = vec![0; width as usize * height as usize];
                    crate::windows::render_comparison_layer(&mut pixels, width as usize, height as usize, marks).unwrap();
                    let raster = started.elapsed().as_micros();
                    let bytes = comparison_bmp(width, height, &pixels);
                    let encoded = started.elapsed().as_micros();
                    let image = gpui::Image::from_bytes(gpui::ImageFormat::Bmp, bytes)
                        .to_image_data(cx.svg_renderer()).unwrap();
                    let total = started.elapsed().as_micros();
                    assert_eq!(image.as_bytes(0).unwrap().len(), pixels.len() * 4);
                    times.push([raster, encoded, total]);
                    if pass == 0 {
                        if let Some(reference) = crop_reference.as_ref() {
                            for (y, full_row) in pixels.chunks_exact(width as usize).enumerate() {
                                if y < CROP.1 as usize {
                                    let start = y * CROP.0 as usize;
                                    let (inside, outside) = full_row.split_at(CROP.0 as usize);
                                    assert_eq!(inside, &reference[start..start + inside.len()]);
                                    assert!(outside.iter().all(|&pixel| pixel == 0));
                                } else {
                                    assert!(full_row.iter().all(|&pixel| pixel == 0));
                                }
                            }
                        } else {
                            crop_reference = Some(pixels);
                        }
                    }
                }
                for (metric, stage) in ["raster", "raster+encode", "raster+encode+decode"].into_iter().enumerate() {
                    let mut values = times.iter().map(|sample| sample[metric]).collect::<Vec<_>>();
                    values.sort_unstable();
                    eprintln!("{width}x{height} {step}, {stage}, median={}us", values[1]);
                }
            }
        }
        cx.quit();
    });
}

struct LayerProbe {
    cap: Capture,
    deadline: Instant,
    passed: Rc<RefCell<bool>>,
    canvas: gpui::Entity<MarkupCanvas>,
    drawing: Drawing,
    extent: (u32, u32),
    phase: usize,
}

fn set_comparison_history(
    canvas: &gpui::Entity<MarkupCanvas>,
    extent: (u32, u32),
    history: &[Mark],
    live: Vec<Mark>,
    cx: &mut gpui::App,
) {
    let (width, height) = extent;
    let mut pixels = vec![0; width as usize * height as usize];
    crate::windows::render_comparison_layer(&mut pixels, width as usize, height as usize, history).unwrap();
    let image = comparison_image(width, height, &pixels, cx);
    canvas.update(cx, |canvas, cx| {
        let probe = canvas.scene_probe.get_or_insert_with(Rc::default);
        probe.borrow_mut().history = Some(image);
        canvas.replace_marks(live, cx);
    });
}

impl LayerProbe {
    fn next(mut self, w: &mut Window) {
        w.on_next_frame(move |w, cx| {
            let frame = self.cap.sample(|x, y| [(x / 2, y), (x, y), (3 * x / 2, y), (x, y / 2)]).unwrap();
            let matches = |actual: u32, expected: u32| {
                actual.to_be_bytes().into_iter().zip(expected.to_be_bytes())
                    .all(|(a, b)| a.abs_diff(b) <= 2)
            };
            // Live pen disappears first; completed markers then undo and redo
            // independently of the live tail on successive raster layers.
            let (overlap, right) = match self.phase {
                0 => (0xb6c1ca, INK),
                1 => (0xb6c1ca, 0x8295a4),
                2 => (0xb6c1ca, BG),
                3 => (0x8295a4, BG),
                4 => (0xb6c1ca, BG),
                _ => unreachable!(),
            };
            if let Some((_, _, [single, middle, active, background])) = frame
                && matches(single, 0x8295a4) && matches(middle, overlap)
                && matches(active, right) && background == BG
            {
                eprintln!("layer phase={}: single={single:06x} overlap={middle:06x} right={active:06x}", self.phase);
                match self.phase {
                    0 => self.canvas.update(cx, |canvas, cx| canvas.replace_marks(Vec::new(), cx)),
                    1 | 2 | 3 => {
                        if self.phase == 3 {
                            assert!(self.drawing.redo_completed());
                        } else {
                            assert!(self.drawing.undo());
                        }
                        let marks = self.drawing.marks().cloned().collect::<Vec<_>>();
                        set_comparison_history(&self.canvas, self.extent, &marks, Vec::new(), cx);
                    }
                    4 => {
                        *self.passed.borrow_mut() = true;
                        cx.quit();
                        return;
                    }
                    _ => unreachable!(),
                }
                self.phase += 1;
                self.deadline = Instant::now() + Duration::from_secs(4);
            }
            if Instant::now() >= self.deadline {
                eprintln!("comparison layer WGC samples: {frame:x?}");
                cx.quit();
                return;
            }
            self.next(w);
        });
        w.refresh();
    }
}

#[test]
#[ignore = "opens a synthetic canvas window"]
fn wgc_comparison_layer_blends_markers_and_live_ink() {
    run_canvas_probe(false, |view, cap, passed, w| {
        let size = w.viewport_size();
        let at = |x: f32, y: f32| physical(point(size.width * x, size.height * y), w.scale_factor());
        let synthetic = |x, style| Mark {
            style,
            geometry: Geometry::Stroke(vec![at(x, 0.5)]),
        };
        let marker = Style { brush: Brush::Marker, rgb: [255; 3], width: 8.try_into().unwrap(), ..Style::default() };
        let mut drawing = Drawing::default();
        for x in [0.25, 0.5, 0.5, 0.75] {
            let p = at(x, 0.5);
            assert!(drawing.begin(Button::Primary, Tool::Freehand, marker, p));
            assert_eq!(drawing.release(Button::Primary, p), Some(false));
        }
        let live = synthetic(0.75, Style { width: 8.try_into().unwrap(), ..Style::default() });
        let extent = at(1., 1.);
        let extent = (u32::try_from(extent.x).unwrap(), u32::try_from(extent.y).unwrap());
        w.on_next_frame(move |w, cx| {
            let history = drawing.marks().cloned().collect::<Vec<_>>();
            set_comparison_history(&view, extent, &history, vec![live], cx);
            LayerProbe { cap, deadline: Instant::now() + Duration::from_secs(4), passed,
                canvas: view, drawing, extent, phase: 0 }.next(w);
        });
        w.refresh();
    });
}

struct HistoryProbe {
    fixture_exit: Option<FixtureExit>,
    discard_only: bool,
    discarded_frames: usize,
    raster_history: bool,
    compact: bool,
    dense_turns: bool,
    canvas: gpui::Entity<MarkupCanvas>,
    cap: Capture,
    drawing: Drawing,
    phase: usize,
    pending: Option<(Instant, Duration)>,
    samples: Vec<[Duration; 4]>,
    scene_probe: Rc<RefCell<SceneProbe>>,
    deadline: Instant,
    passed: Rc<RefCell<bool>>,
}

impl HistoryProbe {
    const CYCLES: usize = 8;
    const HISTORY: usize = 128;
    const POINTS: usize = 96;

    fn next(mut self, w: &mut Window) {
        w.on_next_frame(move |w, cx| {
            // Check that prior marks remain in the frame while the live mark
            // changes, and that undo removes only the live mark.
            let frame = if self.discard_only {
                if self.cap.discard_frame().unwrap() {
                    self.discarded_frames += 1;
                }
                None
            } else {
                self.cap.sample(|x, y| [(x, y), (x - x / 2, y), (x + 3 * x / 4, y + 3 * y / 4)]).unwrap()
            };
            let phases_per_history = Self::CYCLES * 2 + 1;
            let long = self.phase >= phases_per_history;
            let local_phase = self.phase % phases_per_history;
            let live = if local_phase % 2 == 1 { INK } else { BG };
            let retained = if long { INK } else { BG };
            let matched = frame.and_then(|(_, _, [work, control, marker])| {
                if (work, control) != (live, retained) { return None; }
                if self.pending.is_none() { return Some(None); }
                let [_, tag, phase, index] = marker.to_be_bytes();
                let probe = self.scene_probe.borrow();
                if tag != 0xa7 || phase != probe.phase { return None; }
                let (elapsed, prepared) = probe.samples.get(usize::from(index.checked_sub(1)?)).copied()?;
                Some(Some((index, elapsed, prepared)))
            });
            // Same model operations and at least one GPUI paint per phase,
            // but no claim that a particular phase reached the compositor.
            let matched = if self.discard_only {
                let painted = self.pending.is_none() || !self.scene_probe.borrow().samples.is_empty();
                painted.then_some(None)
            } else {
                matched
            };
            if let Some(matched) = matched {
                if let (Some((start, snapshot)), Some((index, scene, prepared))) = (self.pending.take(), matched) {
                    if local_phase != 0 {
                        let observed = Instant::now();
                        eprintln!("history={long} phase={local_phase} captured_paint={index}");
                        self.samples.push([snapshot, scene, observed.duration_since(prepared), observed.duration_since(start)]);
                    }
                }
                let size = w.viewport_size();
                let physical = |x: f32, y: f32| {
                    super::physical(point(size.width * x, size.height * y), w.scale_factor())
                };
                let style = Style { width: 8.try_into().unwrap(), ..Style::default() };
                let start = Instant::now();
                if local_phase == phases_per_history - 1 {
                    let report = |name: &str, offset: usize| {
                        let stats = |field: usize| {
                            let mut values: Vec<_> = self.samples.iter().skip(offset).step_by(2)
                                .map(|sample| sample[field].as_micros()).collect();
                            assert_eq!(values.len(), Self::CYCLES);
                            values.sort_unstable();
                            let median = (values[Self::CYCLES / 2 - 1] + values[Self::CYCLES / 2]) / 2;
                            (median, values[Self::CYCLES - 1])
                        };
                        let (visible, max) = stats(3);
                        eprintln!("history={long} {name}: snapshot median={}us, scene median={}us, scene-to-WGC median={}us, visible median={visible}us max={max}us", stats(0).0, stats(1).0, stats(2).0);
                    };
                    if !self.discard_only {
                        report("move", 0);
                        report("undo", 1);
                    }
                    if long {
                        if self.discard_only {
                            eprintln!("discard-only checkout count={}", self.discarded_frames);
                            assert!(self.discarded_frames >= 8, "control must actually acquire frames");
                        }
                        drop(self.cap);
                        if trace_wgc_shutdown() { eprintln!("wgc shutdown: capture dropped"); }
                        if let Some(exit) = self.fixture_exit {
                            exit.finish(w, cx, self.passed);
                            return;
                        }
                        *self.passed.borrow_mut() = true;
                        if std::env::var_os("HIGHLIGHT_TEST_WGC_DEFER_QUIT").is_some() {
                            // Diagnostic only: let the queue run after capture release.
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(Duration::from_millis(250)).await;
                                if trace_wgc_shutdown() { eprintln!("wgc shutdown: deferred quit"); }
                                let _ = cx.update(|cx| cx.quit());
                            }).detach();
                        } else {
                            cx.quit();
                        }
                        return;
                    }
                    self.samples.clear();
                    for i in 0..Self::HISTORY {
                        let base = 0.12 + (i % 32) as f32 * 0.022;
                        let y = if i == 0 { 0.5 } else { base };
                        assert!(self.drawing.begin(Button::Primary, Tool::Freehand, style, physical(0.15, y)));
                        for j in 1..Self::POINTS - 1 {
                            let x = 0.15 + (j % 23) as f32 * 0.009;
                            let mut dy = (j / 23) as f32 * 0.003;
                            // Keep the control stroke on the sample line. The others
                            // alternate direction to stress dense, non-collinear input.
                            if self.dense_turns && i > 0 {
                                dy += if j % 2 == 0 { 0.03 } else { -0.03 };
                            }
                            assert!(self.drawing.drag(physical(x, y + dy)));
                        }
                        assert!(self.drawing.release(Button::Primary, physical(0.36, y)).is_some());
                    }
                } else if live == BG {
                    assert!(self.drawing.begin(Button::Primary, Tool::Freehand, style, physical(0.45, 0.5)));
                    assert!(self.drawing.drag(physical(0.75, 0.5)));
                } else {
                    assert!(self.drawing.undo());
                }
                let before_snapshot = Instant::now();
                let mut marks: Vec<_> = self.drawing.marks().cloned().collect();
                if self.raster_history && (long || local_phase == phases_per_history - 1) {
                    if !long {
                        // This is the transition to the long history. Rasterize
                        // once; the following samples alternate only the live tail.
                        let build = Instant::now();
                        let extent = physical(1., 1.);
                        let width = u32::try_from(extent.x).unwrap();
                        let height = u32::try_from(extent.y).unwrap();
                        let mut pixels = vec![0; width as usize * height as usize];
                        crate::windows::render_comparison_layer(&mut pixels, width as usize, height as usize, &marks).unwrap();
                        let raster = build.elapsed();
                        let image = comparison_image(width, height, &pixels, cx);
                        eprintln!("history layer: {width}x{height}, raster={}us, raster+decode={}us", raster.as_micros(), build.elapsed().as_micros());
                        self.scene_probe.borrow_mut().history = Some(image);
                    }
                    marks.drain(..Self::HISTORY);
                }
                if self.compact {
                    let mut before = 0;
                    let mut after = 0;
                    for mark in &mut marks {
                        if let Geometry::Stroke(points) = &mut mark.geometry {
                            before += points.len();
                            compact_straight_runs(points);
                            after += points.len();
                        }
                    }
                    if local_phase == phases_per_history - 1 && !long {
                        eprintln!("long history compaction: {before} -> {after} points");
                    }
                }
                let snapshot = before_snapshot.elapsed();
                {
                    let mut probe = self.scene_probe.borrow_mut();
                    probe.phase = u8::try_from(self.phase + 1).expect("phase fits in the frame marker");
                    probe.samples.clear();
                }
                self.canvas.update(cx, |canvas, cx| {
                    canvas.scene_probe = Some(self.scene_probe.clone());
                    canvas.replace_marks(marks, cx);
                });
                self.pending = Some((start, snapshot));
                self.phase += 1;
                self.deadline = Instant::now() + Duration::from_secs(8);
            }
            if Instant::now() >= self.deadline {
                eprintln!("history probe timed out at phase {}: {frame:?}", self.phase);
                cx.quit();
                return;
            }
            self.next(w);
        });
        w.refresh();
    }
}

#[test]
#[ignore = "compares synthetic GPUI path coverage in memory"]
fn wgc_stroke_tolerance_comparison() {
    const SIDE: usize = 80;
    const TAGS: [u32; 3] = [0xb61a01, 0xb61a02, 0xb61a03];
    let phase = Rc::new(RefCell::new(0));
    let render_phase = phase.clone();
    let passed = Rc::new(RefCell::new(false));
    let output = passed.clone();
    fn next(
        w: &mut Window, cap: Capture, phase: Rc<RefCell<usize>>,
        mut reference: Option<[u32; SIDE * SIDE]>, deadline: Instant, output: Rc<RefCell<bool>>,
    ) {
        w.on_next_frame(move |w, cx| {
            let frame = cap.sample(|x, y| std::array::from_fn::<_, { SIDE * SIDE + 1 }, _>(|i| {
                if i == SIDE * SIDE { (x + 3 * x / 4, y + 3 * y / 4) }
                else { (x + (i % SIDE) as i32 - 40, y + (i / SIDE) as i32 - 40) }
            })).unwrap();
            let index = *phase.borrow();
            if let Some((_, _, pixels)) = frame && pixels[SIDE * SIDE] == TAGS[index] {
                let patch: [u32; SIDE * SIDE] = pixels[..SIDE * SIDE].try_into().unwrap();
                match index {
                    0 => {
                        assert!(patch.contains(&BG));
                        assert!(patch.iter().filter(|&&pixel| pixel != BG).count() > 300);
                        reference = Some(patch);
                    }
                    1 => {
                        let base = reference.as_ref().unwrap();
                        let changed = patch.iter().zip(base).filter(|(a, b)| a != b).count();
                        let max = patch.iter().zip(base).flat_map(|(a,b)| a.to_be_bytes().into_iter().zip(b.to_be_bytes()))
                            .map(|(a,b)| a.abs_diff(b)).max().unwrap();
                        let background_changes = patch.iter().zip(base).filter(|(a,b)| (**a == BG) != (**b == BG)).count();
                        eprintln!("DPI scale={}, patch={}px, changed={changed}, ink/background changes={background_changes}, max channel delta={max}", w.scale_factor(), SIDE * SIDE);
                    }
                    _ => {
                        assert!(patch == reference.unwrap(), "reference repeat must have identical coverage");
                        *output.borrow_mut() = true;
                        cx.quit();
                        return;
                    }
                }
                *phase.borrow_mut() += 1;
            }
            if Instant::now() >= deadline {
                eprintln!("coverage comparison timed out at phase {index}, sample={:?}",
                    frame.as_ref().map(|(x, y, pixels)| (*x, *y, format!("{:06x}", pixels[SIDE * SIDE]))));
                cx.quit();
                return;
            }
            next(w, cap, phase, reference, deadline, output);
        });
        w.refresh();
    }
    struct CoverageStage(Rc<RefCell<usize>>);
    impl Render for CoverageStage {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let index = *self.0.borrow();
            div().size_full().bg(gpui::rgb(BG)).child(canvas(|_, _, _| (), move |bounds, (), w, _| {
                let scale = w.scale_factor();
                let center = bounds.center();
                let dip = |physical| px(physical / scale);
                let fill = if index == 1 { FillOptions::non_zero().with_tolerance(0.25 / scale) } else { FillOptions::non_zero() };
                // Both brushes, different widths, acute reversal and closed loop.
                for (brush, width, rgb, points) in [
                    (Brush::Marker, 8, [255, 255, 255], &[(-26,-17), (22,-8), (10,14), (-20,15), (-26,-17)][..]),
                    (Brush::Pen, 2, [240, 43, 50], &[(-26,5), (-8,-26), (-12,4), (22,23)][..]),
                    (Brush::Marker, 2, [35, 180, 240], &[(-32,18), (3,31), (30,26)][..]),
                ] {
                    let mark = Mark { style: Style { brush, width: width.try_into().unwrap(), rgb, ..Style::default() },
                        geometry: Geometry::Stroke(points.iter().map(|&(x,y)| Point {x,y}).collect()) };
                    for (path, color) in build_paths_with_stroke_fill(&mark, center, scale, fill) {
                        w.paint_path(path, rgba(color));
                    }
                }
                let origin = point(bounds.origin.x + bounds.size.width * 0.875 - dip(6.),
                    bounds.origin.y + bounds.size.height * 0.875 - dip(6.));
                w.paint_quad(gpui::fill(gpui::Bounds { origin,
                    size: gpui::size(dip(12.), dip(12.)) }, gpui::rgb(TAGS[index])));
            }).size_full())
        }
    }
    gpui::Application::new().run(move |cx| {
        cx.open_window(gpui::WindowOptions {
            titlebar: None,
            window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(None, gpui::size(px(240.), px(160.)), cx))),
            ..Default::default()
        }, move |w,cx| {
            let view = cx.new(|_| CoverageStage(render_phase));
            w.on_next_frame(move |w,_| {
                let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else { unreachable!() };
                let cap = Capture::new(HWND(raw.hwnd.get() as _)).unwrap();
                next(w, cap, phase, None, Instant::now() + Duration::from_secs(6), output);
            });
            view
        }).unwrap();
    });
    assert!(*passed.borrow());
}

// Keep the old GPUI construction independent of stroke_union_contour: a
// regression in the latter must not change both paths in the comparison.
fn legacy_short_stroke_path(
    points: &[Point], radius: f32, pos: impl Fn(f32, f32) -> gpui::Point<Pixels>,
) -> gpui::Path<Pixels> {
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions::non_zero()));
    let tangent = radius * 0.552_284_8;
    for p in points {
        let at = |dx, dy| pos(p.x as f32 + dx, p.y as f32 + dy);
        path.move_to(at(radius, 0.));
        path.cubic_bezier_to(at(0., -radius), at(radius, -tangent), at(tangent, -radius));
        path.cubic_bezier_to(at(-radius, 0.), at(-tangent, -radius), at(-radius, -tangent));
        path.cubic_bezier_to(at(0., radius), at(-radius, tangent), at(-tangent, radius));
        path.cubic_bezier_to(at(radius, 0.), at(tangent, radius), at(radius, tangent));
        path.close();
    }
    for pair in points.windows(2) {
        let (ax, ay) = (pair[0].x as f32, pair[0].y as f32);
        let (bx, by) = (pair[1].x as f32, pair[1].y as f32);
        let (dx, dy) = (bx - ax, by - ay);
        let length = dx.hypot(dy);
        if length == 0. { continue; }
        let (nx, ny) = (-dy * radius / length, dx * radius / length);
        path.move_to(pos(ax + nx, ay + ny));
        path.line_to(pos(bx + nx, by + ny));
        path.line_to(pos(bx - nx, by - ny));
        path.line_to(pos(ax - nx, ay - ny));
        path.close();
    }
    path.build().unwrap()
}

fn gpui_path_vertex_count(path: &gpui::Path<Pixels>) -> usize {
    // GPUI 0.2.2 exposes these private vertices via derived Debug. Stream the
    // formatter tokens so the dense fixture does not build a huge string.
    struct Count(usize);
    impl std::fmt::Write for Count {
        fn write_str(&mut self, token: &str) -> std::fmt::Result {
            self.0 += usize::from(token == "PathVertex");
            Ok(())
        }
    }
    use std::fmt::Write;
    let mut count = Count(0);
    write!(&mut count, "{path:?}").unwrap();
    count.0
}

fn long_stroke_fixtures() -> [(&'static str, Vec<Point>); 2] {
    // Both trajectories fit an 8K viewport; the dense outline overlaps heavily.
    let serpentine = |cols: i32, dx: i32, dy: i32, jitter: i32| -> Vec<Point> {
        (0..2048).map(|i| {
            let (row, col) = (i / cols, i % cols);
            let x = if row % 2 == 0 { col } else { cols - 1 - col };
            Point { x: 20 + x * dx, y: 20 + row * dy + (col % 2) * jitter }
        }).collect()
    };
    [("spaced", serpentine(240, 30, 30, 6)), ("dense", serpentine(64, 3, 6, 2))]
}

#[test]
fn long_stroke_uses_wide_indices_without_changing_short_strokes() {
    // Keep the original 12-pixel-radius stress contour, not a menu preset.
    let mut style = Style { brush: Brush::Marker, width: 24.try_into().unwrap(), ..Style::default() };
    let fill = FillOptions::non_zero();
    let origin = point(px(0.), px(0.));
    for (name, points) in long_stroke_fixtures() {
        let contour = || stroke_union_contour(points.iter().copied(), points.windows(2).map(|p| (p[0], p[1])),
            12., |x, y| point(px(x), px(y)));
        let old = PathBuilder::from(contour()).with_style(PathStyle::Fill(fill)).build().unwrap_err();
        let contour = contour().build();
        assert!(old.to_string().contains("Too many vertices"), "{name}: {old}");
        let start = Instant::now();
        let mesh = tessellate_stroke_union(&contour, &fill).unwrap();
        eprintln!("{name}: {} vertices, {} triangles, CPU tessellation {:?}",
            mesh.vertices.len(), mesh.indices.len() / 3, start.elapsed());
        assert!(mesh.indices.iter().any(|&i| i > u32::from(u16::MAX)), "{name}");
        assert_eq!(mesh.indices.len() % 3, 0);
        assert!(mesh.indices.iter().all(|&i| (i as usize) < mesh.vertices.len()));
        let mark = Mark { style, geometry: Geometry::Stroke(points) };
        // Compare both meshes at the same tolerance even when the separate
        // coarse-stroke diagnostic is enabled in the environment.
        let paths = build_paths_with_stroke_fill(&mark, origin, 1., fill);
        assert_eq!(paths.len(), 1, "{name}");
        assert_eq!(gpui_path_vertex_count(&paths[0].0), mesh.indices.len(), "{name}");
        assert_eq!(paths[0].1.to_be_bytes()[3], style.brush.opacity());
    }

    style.width = 8.try_into().unwrap();
    let crossing = [Point { x: 0, y: 0 }, Point { x: 80, y: 80 },
        Point { x: 0, y: 80 }, Point { x: 80, y: 0 }];
    for brush in [Brush::Pen, Brush::Marker] {
        style.brush = brush;
        for scale in [1., 2.25] {
            let origin = point(px(12.), px(-36.));
            let pos = |x: f32, y: f32| point(origin.x + px(x / scale), origin.y + px(y / scale));
            let alpha = if brush == Brush::Pen { 255 } else { 107 };
            let old = legacy_short_stroke_path(&crossing, 4. * scale, pos);
            let mark = Mark { style, geometry: Geometry::Stroke(crossing.to_vec()) };
            let paths = build_paths_with_stroke_fill(&mark, origin, scale, fill);
            assert_eq!(paths.len(), 1);
            // GPUI exposes Debug, but no equality or vertex access for Path.
            assert!(format!("{:?}", paths[0].0) == format!("{old:?}"), "{brush:?} at {scale}");
            assert_eq!(paths[0].1.to_be_bytes()[3], alpha);
        }
    }
}

#[test]
#[ignore = "headless D3D11 resource probe; up to 468 MiB in overlapping buffer descriptors, no window or capture"]
fn long_stroke_d3d11_buffer_preflight_without_window() {
    use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};

    // GPUI 0.2.2 expands the mesh to PathRasterizationSprite records before
    // growing the structured buffer to the next power of two.
    #[repr(C)]
    struct SpriteLayout {
        xy: [f32; 2],
        st: [f32; 2],
        color: gpui::Background,
        bounds: [f32; 4],
    }
    let stride = std::mem::size_of::<SpriteLayout>();
    assert_eq!(stride, 104, "recheck the layout against the pinned GPUI renderer");
    let (mut device, mut context, mut level) = (None, None, Default::default());
    // SAFETY: All output pointers refer to local storage; this creates neither
    // a swap chain nor a presentation surface. The default hardware adapter is used.
    unsafe {
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION, Some(&mut device), Some(&mut level), Some(&mut context))
    }.expect("create headless D3D11 hardware device");
    let device = device.unwrap();
    let context = context.unwrap();
    let dxgi: IDXGIDevice = device.cast().unwrap();
    // SAFETY: The device and its adapter remain live throughout this call.
    let adapter = unsafe { dxgi.GetAdapter().and_then(|adapter| adapter.GetDesc()) }.unwrap();
    let name = String::from_utf16_lossy(&adapter.Description);
    eprintln!("adapter={:?}; vendor={:#x}, device={:#x}, feature level={:#x}",
        name.trim_end_matches('\0'), adapter.VendorId, adapter.DeviceId, level.0);

    type ProbeError = (&'static str, windows::core::Error);
    let create = |size: usize| -> std::result::Result<_, ProbeError> {
        assert!(size <= 416 * 1024 * 1024, "keep each probe buffer bounded");
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size.try_into().unwrap(),
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: stride as u32,
        };
        let (mut buffer, mut view) = (None, None);
        // SAFETY: Output pointers are live and writable; the SRV retains its buffer.
        unsafe {
            device.CreateBuffer(&desc, None, Some(&mut buffer)).map_err(|e| ("CreateBuffer", e))?;
            let buffer = buffer.unwrap();
            device.CreateShaderResourceView(&buffer, None, Some(&mut view)).map_err(|e| ("CreateShaderResourceView", e))?;
            Ok((buffer, view.unwrap()))
        }
    };
    let write = |buffer: &ID3D11Buffer, count: usize, first: u8, last: u8| -> std::result::Result<(), ProbeError> {
        let mut desc = D3D11_BUFFER_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let used = count.checked_mul(stride).unwrap();
        // SAFETY: The buffer belongs to this context's device. Validate the
        // byte count before mapping; do not panic between Map and Unmap.
        unsafe { buffer.GetDesc(&mut desc) };
        assert!(count >= 2 && used <= desc.ByteWidth as usize);
        unsafe {
            context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)).map_err(|e| ("Map(WRITE_DISCARD)", e))?;
            let data = mapped.pData.cast::<u8>();
            std::ptr::write_bytes(data, 0, used);
            std::ptr::write_bytes(data, first, stride);
            std::ptr::write_bytes(data.add(used - stride), last, stride);
            context.Unmap(buffer, 0);
        }
        Ok(())
    };

    let readback_desc = D3D11_BUFFER_DESC {
        ByteWidth: (2 * stride) as u32,
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let read_sentinels = |buffer: &ID3D11Buffer, count: usize, first: u8, last: u8, omit: Option<usize>| {
        // Start each check with known bytes so a missing copy cannot pass on
        // uninitialized storage or data from a previous readback.
        let zeros = vec![0u8; 2 * stride];
        let initial = D3D11_SUBRESOURCE_DATA { pSysMem: zeros.as_ptr().cast(), ..Default::default() };
        let mut readback = None;
        // SAFETY: The initialization covers ByteWidth and all pointers live for the call.
        unsafe { device.CreateBuffer(&readback_desc, Some(&initial), Some(&mut readback)) }
            .expect("create zero-initialized staging buffer");
        let readback = readback.unwrap();
        let used = count.checked_mul(stride).unwrap();
        let mut desc = D3D11_BUFFER_DESC::default();
        // SAFETY: desc is writable and the source buffer is live.
        unsafe { buffer.GetDesc(&mut desc) };
        assert!(count >= 2 && used <= desc.ByteWidth as usize);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: The ranges are byte offsets for buffers, both fit within
        // ByteWidth, and neither resource is mapped during the copy. Map(READ)
        // makes the two copies available to the CPU before touching pData.
        unsafe {
            for (index, (destination, source)) in [(0, 0), (stride, used - stride)].into_iter().enumerate() {
                if omit == Some(index) {
                    continue;
                }
                let region = D3D11_BOX {
                    left: source as u32, right: (source + stride) as u32,
                    top: 0, bottom: 1, front: 0, back: 1,
                };
                context.CopySubresourceRegion(&readback, 0, destination as u32, 0, 0, buffer, 0, Some(&region));
            }
            context.Map(&readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).expect("map staging buffer");
            let data = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), 2 * stride);
            let matches = [data[..stride].iter().all(|&b| b == first),
                data[stride..].iter().all(|&b| b == last)];
            let zero = [data[..stride].iter().all(|&b| b == 0),
                data[stride..].iter().all(|&b| b == 0)];
            context.Unmap(&readback, 0);
            (matches, zero)
        }
    };
    let check = |buffer: &ID3D11Buffer, count: usize, first: u8, last: u8| {
        let (matches, _) = read_sentinels(buffer, count, first, last, None);
        assert_eq!(matches, [true, true], "stale or incorrect sentinel records for {count} entries");
    };

    let (spaced, dense) = (417_120usize, 3_229_089usize);
    let bytes = |count: usize| count.next_power_of_two() * stride;
    let mut current = create(bytes(spaced)).expect("create spaced buffer and SRV");
    write(&current.0, spaced, 0x12, 0x34).expect("write spaced prefix");
    assert_eq!(read_sentinels(&current.0, spaced, 0x12, 0x34, Some(0)), ([false, true], [true, false]));
    assert_eq!(read_sentinels(&current.0, spaced, 0x12, 0x34, Some(1)), ([true, false], [false, true]));
    check(&current.0, spaced, 0x12, 0x34);
    eprintln!("spaced: both omitted-copy controls rejected; full readback verified");
    let start = Instant::now();
    // GPUI constructs the new buffer and view before releasing the old pair.
    let next = create(bytes(dense)).expect("grow buffer and SRV while spaced pair is live");
    current = next;
    eprintln!("grow: {} → {} MiB, {:?}", bytes(spaced) >> 20, bytes(dense) >> 20, start.elapsed());
    for (label, count, first, last) in [
        ("dense upload", dense, 0x56, 0x78),
        ("dense repeat", dense, 0x9a, 0xbc),
        ("spaced on retained capacity", spaced, 0xde, 0xf1),
    ] {
        let start = Instant::now();
        write(&current.0, count, first, last).unwrap_or_else(|error| panic!("{label}: {error:?}"));
        let upload = start.elapsed();
        check(&current.0, count, first, last);
        eprintln!("{label}: {count} records, upload {upload:?}, sentinels verified");
    }
}

#[test]
#[ignore = "CPU-only timing probe; run explicitly without HIGHLIGHT_TEST_COARSE_STROKE"]
fn long_active_stroke_cache_update_cpu_cost() {
    assert!(!coarse_stroke_comparison(), "measure the default stroke tolerance");
    let style = Style { brush: Brush::Marker, width: 8.try_into().unwrap(), ..Style::default() };
    let origin = point(px(0.), px(0.));
    for (name, points) in long_stroke_fixtures() {
        let mut changed = [Duration::ZERO; 3];
        let mut unchanged = [Duration::ZERO; 3];
        for (changed_sample, unchanged_sample) in changed.iter_mut().zip(&mut unchanged) {
            let mut drawing = Drawing::default();
            let start = Point { x: 20, y: 450 };
            assert!(drawing.begin(Button::Primary, Tool::Freehand, style, start));
            assert_eq!(drawing.release(Button::Primary, Point { x: 220, y: 450 }), Some(true));
            assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
            for &point in &points[1..points.len() - 1] {
                assert!(drawing.drag(point));
            }
            let mut cache = StrokePaths::default();
            let initial: Vec<_> = drawing.marks().cloned().collect();
            assert_eq!(cache.sync(&initial, origin, 1.), 0);
            assert_eq!(cache.paths[1].1.len(), 1);
            let previous_count = gpui_path_vertex_count(&cache.paths[1].1[0].0);
            let now = Instant::now();
            let reused = cache.sync(&initial, origin, 1.);
            *unchanged_sample = now.elapsed();
            assert_eq!(reused, 2, "both strokes must be reused without changes");
            assert!(drawing.drag(*points.last().unwrap()));
            let updated: Vec<_> = drawing.marks().cloned().collect();
            let now = Instant::now();
            let reused = cache.sync(&updated, origin, 1.);
            *changed_sample = now.elapsed();
            assert_eq!(reused, 1, "only the completed stroke may be reused");
            assert_eq!(cache.paths[1].0, updated[1]);
            assert_eq!(cache.paths[1].1.len(), 1);
            let count = gpui_path_vertex_count(&cache.paths[1].1[0].0);
            assert!(count > usize::from(u16::MAX));
            assert_ne!(count, previous_count, "{name}: stale 2047-point path");
        }
        changed.sort_unstable();
        unchanged.sort_unstable();
        eprintln!("{name}: cache sync unchanged {unchanged:?}; 2047 → 2048 points {changed:?}");
    }
}

// Count interior hits, not triangles touching a sample exactly on a seam.
fn sweep_sample_hits(mesh: &VertexBuffers<LyonPoint, u32>, sample: LyonPoint) -> usize {
    let side = |a: LyonPoint, b: LyonPoint| (b - a).cross(sample - a);
    mesh.indices.chunks_exact(3).filter(|tri| {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.vertices[i as usize]);
        let edges = [side(a, b), side(b, c), side(c, a)];
        edges.iter().all(|&v| v > 0.) || edges.iter().all(|&v| v < 0.)
    }).count()
}

#[test]
fn stroke_joins_and_release_tip_have_single_coverage_with_short_and_long_history() {
    let origin = point(px(0.), px(0.));
    for brush in [Brush::Pen, Brush::Marker] {
        for width in [2u8, 8] {
            let style = Style { brush, width: width.try_into().unwrap(), ..Style::default() };
            let (diameter, alpha) = stroke_metrics(brush, f32::from(width), 1.);
            assert_eq!(alpha == 255, brush == Brush::Pen);
            assert!(alpha > 0);
            for count in [1, 128] {
                let mut drawing = Drawing::default();
                for y in 0..count {
                    assert!(drawing.begin(Button::Primary, Tool::Freehand, style, Point { x: -80, y }));
                    drawing.release(Button::Primary, Point { x: -40, y });
                }
                let points = [(0, 0), (20, 20), (40, 40), (40, 120), (120, 120),
                    (120, 40), (40, 40), (80, 0), (150, 0)].map(|(x, y)| Point { x, y });
                assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
                for &p in &points[1..8] { assert!(drawing.drag(p)); }
                let mut cache = StrokePaths::default();
                cache.sync(&drawing.marks().cloned().collect::<Vec<_>>(), origin, 1.);
                assert_eq!(drawing.release(Button::Primary, points[8]), Some(true));
                let marks: Vec<_> = drawing.marks().cloned().collect();
                assert_eq!(cache.sync(&marks, origin, 1.), count as usize);
                let (last, paths) = cache.paths.last().unwrap();
                assert_eq!(last.geometry, Geometry::Stroke(points.to_vec()));
                assert_eq!(paths.len(), 1);
                assert_eq!(paths[0].1.to_be_bytes()[3], alpha);
                let contour = stroke_union_contour(points.iter().copied(), points.windows(2).map(|p| (p[0], p[1])),
                    diameter / 2., |x, y| point(px(x), px(y))).build();
                let mesh = tessellate_stroke_union(&contour, &FillOptions::non_zero()).unwrap();
                assert_eq!(gpui_path_vertex_count(&paths[0].0), mesh.indices.len());
                for (x, y, hits) in [(20., 20., 1), (40., 40., 1), (40., 120., 1),
                    (80., 80., 0), (115., 0., 1), (150., 0., 1)] {
                    assert_eq!(sweep_sample_hits(&mesh, LyonPoint::new(x + 0.123, y + 0.456)), hits,
                        "{brush:?} width {width} history {count} at {x}/{y}");
                }
            }
        }
    }
}

#[test]
#[ignore = "CPU-only Lyon sweep comparison, no GUI"]
fn compare_long_stroke_sweep_orientations() {
    use lyon_tessellation::Orientation;
    let style = Style { brush: Brush::Marker, width: 24.try_into().unwrap(), ..Style::default() };
    let origin = point(px(0.), px(0.));
    let fill = FillOptions::non_zero();
    let orientations = [Orientation::Vertical, Orientation::Horizontal];
    let mesh = |points: &[Point], order| {
        let contour = stroke_union_contour(points.iter().copied(), points.windows(2).map(|p| (p[0], p[1])),
            12., |x, y| point(px(x), px(y))).build();
        tessellate_stroke_union(&contour, &fill.with_sweep_orientation(order)).unwrap()
    };
    let crossing = [Point { x: 0, y: 0 }, Point { x: 80, y: 80 },
        Point { x: 0, y: 80 }, Point { x: 80, y: 0 }];
    for order in orientations {
        assert_eq!(sweep_sample_hits(&mesh(&crossing, order), LyonPoint::new(40.123, 40.456)), 1);
    }

    for (name, points) in long_stroke_fixtures() {
        let prefix = &points[..points.len() - 1];
        let mut drawing = Drawing::default();
        let start = Point { x: 20, y: 450 };
        assert!(drawing.begin(Button::Primary, Tool::Freehand, style, start));
        assert_eq!(drawing.release(Button::Primary, Point { x: 220, y: 450 }), Some(true));
        assert!(drawing.begin(Button::Primary, Tool::Freehand, style, prefix[0]));
        for &p in &prefix[1..] { assert!(drawing.drag(p)); }
        let initial: Vec<_> = drawing.marks().cloned().collect();
        assert!(drawing.drag(*points.last().unwrap()));
        let updated: Vec<_> = drawing.marks().cloned().collect();
        let mut samples = [[Duration::ZERO; 3]; 2];
        let mut counts = [0; 2];
        for repeat in 0..3 {
            // Reverse the order on the middle run to reduce order bias.
            for i in if repeat == 1 { [1, 0] } else { [0, 1] } {
                let options = fill.with_sweep_orientation(orientations[i]);
                let build = |mark: &Mark| {
                    let options = if mark == &initial[1] || mark == &updated[1] { options } else { fill };
                    build_paths_with_stroke_fill(mark, origin, 1., options)
                };
                let mut cache = StrokePaths::default();
                assert_eq!(cache.sync_with(&initial, origin, 1., build), 0);
                assert_eq!(cache.paths[1].1.len(), 1);
                let now = Instant::now();
                let reused = cache.sync_with(&updated, origin, 1., build);
                samples[i][repeat] = now.elapsed();
                assert_eq!(reused, 1);
                let [path] = cache.paths[1].1.as_slice() else { panic!("expected one union path") };
                assert_eq!(path.1.to_be_bytes()[3], style.brush.opacity());
                let count = gpui_path_vertex_count(&path.0);
                assert!(count > 0);
                if repeat > 0 { assert_eq!(count, counts[i]); }
                counts[i] = count;
            }
        }
        let endpoint = if name == "spaced" { LyonPoint::new(3840.125, 266.375) }
            else { LyonPoint::new(9.125, 206.375) };
        for (i, order) in orientations.into_iter().enumerate() {
            assert_eq!(sweep_sample_hits(&mesh(prefix, order), endpoint), 0, "{name} {order:?} old tail");
            let full = mesh(&points, order);
            assert_eq!(full.indices.len(), counts[i]);
            assert_eq!(sweep_sample_hits(&full, endpoint), 1, "{name} {order:?} new tail");
            samples[i].sort_unstable();
            eprintln!("{name} {order:?}: {:?}, {} indexed vertices / {} GPUI entries / {} bytes rounded DX buffer",
                samples[i], full.vertices.len(), counts[i], counts[i].next_power_of_two() * 104);
        }
    }
}

#[test]
#[ignore = "opens a synthetic canvas window; reports timing without pass/fail thresholds"]
fn wgc_history_move_and_undo_latency() {
    let compact = std::env::var_os("HIGHLIGHT_TEST_COMPACT_STROKES").is_some();
    let dense_turns = std::env::var_os("HIGHLIGHT_TEST_TURNS_IN_STROKES").is_some();
    let raster_history = std::env::var_os("HIGHLIGHT_TEST_RASTER_HISTORY").is_some();
    let discard_only = std::env::var_os("HIGHLIGHT_TEST_WGC_DISCARD").is_some();
    let fixture_exit = FixtureExit::requested();
    assert!(!(compact && raster_history), "compare one history strategy at a time");
    eprintln!("compact_straight_runs={compact} dense_turns={dense_turns} raster_history={raster_history} discard_only={discard_only} fixture_exit={fixture_exit:?}");
    run_canvas_probe_with_guard(false, fixture_exit.is_some(), move |canvas, cap, passed, w| {
        HistoryProbe {
            fixture_exit, discard_only, discarded_frames: 0, raster_history, compact, dense_turns, canvas, cap, passed, drawing: Drawing::default(), phase: 0,
            pending: None, samples: Vec::new(), scene_probe: Rc::default(),
            deadline: Instant::now() + Duration::from_secs(8),
        }.next(w);
    });
}

#[test]
#[ignore = "opens a synthetic canvas window"]
fn wgc_stroke_join_and_opacity() {
    run_canvas_probe(true, |canvas, cap, passed, w| {
        StrokeProbe {
            canvas,
            cap,
            drawing: Drawing::default(),
            phase: 0,
            violations: 0,
            last_pixels: None,
            deadline: Instant::now() + Duration::from_secs(6),
            passed,
        }
        .next(w);
    });
}
