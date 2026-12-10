//! Opt-in WGC test. Only the window created below is passed to CreateForWindow.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    rc::Rc,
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
struct Capture {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}
impl Capture {
    fn new(h: HWND) -> Result<Self> {
        unsafe {
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                    .CreateForWindow(h)?;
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
    fn sample(&self, b: bool) -> Result<bool> {
        unsafe {
            let frame = match self.pool.TryGetNextFrame() {
                Ok(f) => f,
                Err(e) if e.code().0 == 0 => return Ok(false),
                Err(e) => return Err(e),
            };
            let sz = frame.ContentSize()?;
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let tex: ID3D11Texture2D = access.GetInterface()?;
            let mut desc = Default::default();
            tex.GetDesc(&mut desc);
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
            // WGC reports compositor pixels; GPUI can report virtualized 96-DPI units.
            let scale = sz.Width as f32 / 390.;
            let x0 = sz.Width / 2 - (159. * scale).round() as i32;
            let x1 = x0 + (40. * scale).round() as i32;
            let mut found = 0;
            let x2 = x1 + (40. * scale).round() as i32; // Rectangle: never selected in this test.
            if x0 >= 0 && x2 < sz.Width.min(desc.Width as i32) {
                for y in 0..sz.Height.min(desc.Height as i32) {
                    let pixel = |x: i32| {
                        (map.pData
                            .cast::<u8>()
                            .add(y as usize * map.RowPitch as usize + x as usize * 4)
                            .cast::<u32>()
                            .read_unaligned())
                            & 0xffffff
                    };
                    let pair = if b {
                        (pixel(x1), pixel(x0))
                    } else {
                        (pixel(x0), pixel(x1))
                    };
                    if y == sz.Height / 2 - (13. * scale) as i32 {
                        eprintln!(
                            "WGC {}x{} scale={scale} x={x0},{x1} y={y} pen_marker={:06x?}",
                            sz.Width,
                            sz.Height,
                            (pixel(x0), pixel(x1))
                        );
                    }
                    if pixel(x2) == pair.1
                        && matches!(pair, (0xe1effd, 0xffffff) | (0x163a56, 0x2b2b2b))
                    {
                        found += 1;
                    }
                }
            }
            if found >= 3 && !b && std::env::var_os("HIGHLIGHT_COMPARE_ICONS").is_some() {
                compare_icons(sz.Width, sz.Height, scale, |x, y| {
                    assert!(x < desc.Width && y < desc.Height);
                    map.pData
                        .cast::<u8>()
                        .add(y as usize * map.RowPitch as usize + x as usize * 4)
                        .cast::<u32>()
                        .read_unaligned()
                        & 0xffffff
                });
            }
            self.ctx.Unmap(&staging, 0);
            frame.Close()?;
            Ok(found >= 3)
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
// Extract only the 24x24 icon interiors, excluding button borders and status indicators.
// System.Drawing is provided by Windows; no converter, frame file or extra crate.
fn compare_icons(w: i32, h: i32, scale: f32, pixel: impl Fn(u32, u32) -> u32) {
    use std::sync::OnceLock;
    static REFERENCE: OnceLock<Vec<u8>> = OnceLock::new();
    let masks=REFERENCE.get_or_init(|| {
        let cmd=r#"$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Drawing; $b=[Drawing.Bitmap]::new($env:HIGHLIGHT_ICON_REFERENCE); try { foreach($cx in 612,652,692,732,781,821,861,901,950){for($y=784;$y -lt 808;$y++){for($x=$cx-12;$x -lt $cx+12;$x++){ $p=$b.GetPixel($x,$y); if([Math]::Max([int]$p.R,[Math]::Max([int]$p.G,[int]$p.B)) -gt 125){[Console]::Write('1')}else{[Console]::Write('0')} }}} }finally{$b.Dispose()}"#;
        let output=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",cmd]).env("HIGHLIGHT_ICON_REFERENCE",concat!(env!("CARGO_MANIFEST_DIR"),"/docs/design/3.4-r3/comparison.png")).output().unwrap();assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));assert_eq!(output.stdout.len(),9*576);output.stdout
    });
    for (i, offset) in [-165, -125, -85, -45, 0, 40, 80, 120, 165]
        .into_iter()
        .enumerate()
    {
        let mut live = [false; 576];
        for (p, val) in live.iter_mut().enumerate() {
            let x = (w as f32 / 2. + (offset as f32 + (p % 24) as f32 - 11.5) * scale) as u32;
            let y = (h as f32 / 2. + ((p / 24) as f32 - 11.5) * scale) as u32;
            let c = pixel(x, y);
            *val = (c & 255).max((c >> 8) & 255).max(c >> 16) > 125;
        }
        // Bounds on the common DIP grid before any Dice alignment. A clipped
        // mask cannot establish the full optical extent, so report it explicitly.
        let bounds = |mask: &[bool]| {
            let (mut l, mut t, mut r, mut b) = (24, 24, 0, 0);
            for (p, _) in mask.iter().enumerate().filter(|(_, v)| **v) {
                l = l.min(p % 24); t = t.min(p / 24); r = r.max(p % 24); b = b.max(p / 24);
            }
            assert!(l <= r && t <= b);
            (l, t, r + 1, b + 1)
        };
        let reference: Vec<_> = masks[i*576..(i+1)*576].iter().map(|&p| p == b'1').collect();
        eprintln!("BBOX {:?} live={:?} reference={:?}", ROW[i], bounds(&live), bounds(&reference));
        let scores: Vec<f32> = masks
            .chunks_exact(576)
            .map(|r| {
                let mut best = 0f32;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let mut overlap = 0;
                        for (p, &v) in live.iter().enumerate() {
                            let x = (p % 24) as i32 + dx;
                            let y = (p / 24) as i32 + dy;
                            if v && (0..24).contains(&x)
                                && (0..24).contains(&y)
                                && r[(y * 24 + x) as usize] == b'1'
                            {
                                overlap += 1;
                            }
                        }
                        best = best.max(
                            2. * overlap as f32
                                / (live.iter().filter(|v| **v).count()
                                    + r.iter().filter(|v| **v == b'1').count())
                                .max(1) as f32,
                        );
                    }
                }
                best
            })
            .collect();
        let j = (0..9)
            .filter(|j| *j != i)
            .max_by(|a, b| scores[*a].total_cmp(&scores[*b]))
            .unwrap();
        eprintln!(
            "ICON {:?}: foreground={} Dice={:.3}, nearest other {:?}={:.3}",
            ROW[i],
            live.iter().filter(|v| **v).count(),
            scores[i],
            ROW[j],
            scores[j]
        );
        assert!(
            scores[i] > scores[j] && scores[i] > 0.70,
            "{:?}: glyph not distinguished from references",
            ROW[i]
        );
    }
}
type Outcome = Rc<RefCell<std::result::Result<usize, String>>>;
fn step(
    w: &mut Window,
    v: gpui::Entity<Toolbar>,
    cap: Rc<Capture>,
    phase: usize,
    start: Instant,
    out: Outcome,
) {
    w.on_next_frame(move |w, cx| match cap.sample(phase == 1) {
        Ok(true) => {
            eprintln!("WGC matching selected/background pixels phase {phase}");
            *out.borrow_mut() = Ok(phase + 1);
            if phase == 2 {
                cx.quit();
                return;
            }
            v.update(cx, |v, cx| {
                v.invoke(
                    Action::Activate(if phase == 0 { Marker } else { Pen }),
                    InputSource::Keyboard,
                    cx,
                )
            });
            step(w, v, cap, phase + 1, Instant::now(), out);
        }
        Ok(false) if start.elapsed() < Duration::from_secs(6) => step(w, v, cap, phase, start, out),
        result => {
            *out.borrow_mut() = Err(format!("phase {phase}: {result:?}"));
            cx.quit();
        }
    });
    w.refresh();
}
#[test]
#[ignore = "opens a synthetic toolbar window"]
fn wgc_toolbar_aba() {
    let state: Outcome = Rc::new(RefCell::new(Ok(0)));
    let out = state.clone();
    gpui::Application::new()
        .with_assets(crate::ui::Icons)
        .run(move |cx| {
            cx.open_window(
                gpui::WindowOptions {
                    titlebar: None,
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                        None,
                        gpui::size(px(390.), px(48.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                move |w, cx| {
                    let v = cx.new(|cx| {
                        Toolbar::new(
                            Language(false),
                            ToolbarState {
                                tool: Pen,
                                width: 3,
                                color: 0,
                                dim_enabled: true,
                                expanded: None,
                            },
                            |_| None,
                            |_| {},
                            |_, _| {},
                            cx,
                        )
                    });
                    let probe = v.clone();
                    w.on_next_frame(move |w, cx| {
                        let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw()
                        else {
                            unreachable!()
                        };
                        match Capture::new(HWND(raw.hwnd.get() as _)) {
                            Ok(cap) => step(w, probe, Rc::new(cap), 0, Instant::now(), out),
                            Err(e) => {
                                *out.borrow_mut() = Err(format!("WGC initialization: {e:?}"));
                                cx.quit();
                            }
                        }
                    });
                    v
                },
            )
            .unwrap();
        });
    assert_eq!(*state.borrow(), Ok(3));
}
