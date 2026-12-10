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
const BG: u32 = 0x274863;
const INK: u32 = 0xed4040;
struct Stage(gpui::Entity<MarkupCanvas>);
impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(gpui::rgb(BG)).child(self.0.clone())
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
    fn sample(&self) -> Result<Option<(i32, i32, u32, u32)>> {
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
            let pixel = |y: i32| {
                map.pData
                    .cast::<u8>()
                    .add(y as usize * map.RowPitch as usize + x as usize * 4)
                    .cast::<u32>()
                    .read_unaligned()
                    & 0xffffff
            };
            let pair = (x, y, pixel(y / 2), pixel(y));
            self.ctx.Unmap(&staging, 0);
            f.Close()?;
            Ok(Some(pair))
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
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
            let sample = self.cap.sample().expect("read test HWND");
            let expected = if self.phase == 1 { INK } else { BG };
            if let Some((x, y, c, p)) = sample.filter(|s| s.2 == BG && s.3 == expected) {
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
#[test]
#[ignore = "opens a synthetic canvas window"]
fn wgc_canvas_stroke_undo() {
    let passed = Rc::new(RefCell::new(false));
    let result = passed.clone();
    gpui::Application::new().run(move |cx| {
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
                    Probe {
                        canvas: probe,
                        drawing: Drawing::default(),
                        cap: Capture::new(HWND(raw.hwnd.get() as _)).unwrap(),
                        phase: 0,
                        start: Instant::now(),
                        passed: result,
                    }
                    .next(w);
                });
                cx.new(|_| Stage(canvas))
            },
        )
        .unwrap();
    });
    assert!(*passed.borrow(), "did not observe all three canvas states");
}
