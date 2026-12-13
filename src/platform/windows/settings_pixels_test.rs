//! Memory-only observation of real controls on an owned release process.
#[path = "toolbar_pixels_test.rs"]
mod toolbar;
#[path = "dimming_endpoints_test.rs"]
mod dimming_endpoints;
#[path = "more_pixels_test.rs"]
mod more;
#[path = "overflow_choice_pixels_test.rs"]
mod overflow_choice;
#[path = "compact_palette_pixels_test.rs"]
mod compact_palette;
#[path = "overflow_dim_pixels_test.rs"]
mod overflow_dim;

use super::*;
use std::{path::Path, process::Child, thread, time::{Duration, Instant}};
use windows::{core::{Interface, factory}, Graphics::{Capture::*, DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat}}, Win32::{
    Foundation::HWND as ComHwnd,
    Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::IDXGIDevice},
    System::{Com::*, WinRT::{Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess}, Graphics::Capture::IGraphicsCaptureItemInterop}},
    UI::Accessibility::*,
}};

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: HWND, attribute: u32, value: *mut RECT, size: u32) -> i32;
}

fn need(ok: bool, reason: &str) -> io::Result<()> {
    ok.then_some(()).ok_or_else(|| io::Error::other(reason))
}
fn other(error: windows::core::Error) -> io::Error { io::Error::other(error) }

fn owned(hwnd: HWND, pid: u32) -> bool {
    let mut actual = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut actual) != 0 && actual == pid }
}

fn windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, arg: LPARAM) -> i32 {
        let (pid, list) = unsafe { &mut *(arg as *mut (u32, Vec<HWND>)) };
        if owned(hwnd, *pid) { list.push(hwnd); }
        1
    }
    let mut result = (pid, Vec::new());
    unsafe { EnumWindows(Some(visit), (&mut result as *mut _) as LPARAM); }
    result.1
}

fn host_candidates(pid: u32) -> impl Iterator<Item = HWND> {
    windows_of(pid).into_iter().filter(|&h| is_app_window(h) && unsafe { GetWindow(h, GW_OWNER).is_null() })
}

fn is_app_window(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    n > 0 && class[..n as usize].iter().copied().eq("HighlightExperiment".encode_utf16())
}

fn wait<T>(label: &str, mut poll: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
    let end = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(value) = poll()? { return Ok(value); }
        need(Instant::now() < end, label)?;
        thread::sleep(Duration::from_millis(16));
    }
}

fn registered_host(pid: u32) -> Option<HWND> {
    use windows_sys::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};
    // Several own overlay windows share the host class. The registered icon identifies the host.
    host_candidates(pid).find(|&hwnd| {
        let icon = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd, uID: 1, ..Default::default()
        };
        let mut bounds = RECT::default();
        unsafe { Shell_NotifyIconGetRect(&icon, &mut bounds) == 0 }
    })
}

fn close(app: &mut Child) -> io::Result<()> {
    if app.try_wait()?.is_none() {
        let host = registered_host(app.id()).ok_or_else(|| io::Error::other("no verified host to close"))?;
        need(owned(host, app.id()) && unsafe { PostMessageW(host, WM_CLOSE, 0, 0) } != 0, "post owned close")?;
    }
    let status = wait("owned process did not exit", || app.try_wait())?;
    need(status.success(), &format!("owned process exited with {status}"))?;
    println!("owned app exit={status}");
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct Geometry { window: [i32; 4], client: [i32; 4], row: [i32; 4], dpi: u32 }

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}

fn qpc_time() -> io::Result<i64> {
    let (mut tick, mut frequency) = (0, 0);
    need(unsafe { QueryPerformanceCounter(&mut tick) != 0 && QueryPerformanceFrequency(&mut frequency) != 0 }
        && frequency > 0, "QPC unavailable")?;
    Ok((i128::from(tick) * 10_000_000 / i128::from(frequency)) as i64)
}

struct RestoreDpi(DPI_AWARENESS_CONTEXT);
impl Drop for RestoreDpi {
    fn drop(&mut self) { unsafe { SetThreadDpiAwarenessContext(self.0); } }
}
fn physical_thread() -> io::Result<RestoreDpi> {
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    need(!previous.is_null(), "could not set diagnostic thread DPI context")?;
    Ok(RestoreDpi(previous))
}

fn geometry(hwnd: HWND, pid: u32, el: &IUIAutomationElement) -> io::Result<Geometry> {
    need(owned(hwnd, pid) && unsafe { IsWindowVisible(hwnd) != 0 }, "Settings target not owned and visible")?;
    let mut affinity = u32::MAX;
    need(unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) } != 0 && affinity == WDA_NONE,
        "Settings normal capture affinity did not verify")?;
    let mut r = RECT::default();
    need(unsafe { DwmGetWindowAttribute(hwnd, 9, &mut r, std::mem::size_of::<RECT>() as u32) } == 0,
        "cannot locate WGC content in screen coordinates")?;
    let row = unsafe { el.CurrentBoundingRectangle() }.map_err(other)?;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    need(dpi > 0, "GetDpiForWindow returned zero")?;
    let mut c = RECT::default();
    need(unsafe { GetClientRect(hwnd, &mut c) } != 0, "GetClientRect failed")?;
    let (mut a, mut b) = (POINT { x: c.left, y: c.top }, POINT { x: c.right, y: c.bottom });
    need(unsafe { ClientToScreen(hwnd, &mut a) != 0 && ClientToScreen(hwnd, &mut b) != 0 }, "ClientToScreen failed")?;
    Ok(Geometry { window: [r.left, r.top, r.right, r.bottom], client: [a.x, a.y, b.x, b.y],
        row: [row.left, row.top, row.right, row.bottom], dpi })
}

fn regions(g: &Geometry) -> io::Result<[[i32; 4]; 2]> {
    let scale = f64::from(g.dpi) / 96.;
    let [l, t, r, b] = g.row;
    let [cl, ct, cr, cb] = g.client;
    let [wl, wt, wr, wb] = g.window;
    let near = |value: i32, dip: f64| (f64::from(value) - dip * scale).abs() <= 2.;
    need(near(l - cl, 30.) && near(cr - r, 30.) && t - ct > (38. * scale).ceil() as i32 + 3
        && cb - b > 3 && cl >= wl && ct >= wt && cr <= wr && cb <= wb,
        "layout does not independently anchor the row away from the scroll clip")?;
    let dip = |n: f64| (n * scale).round() as i32;
    let rect = |a, c, d, e| [l + dip(a), t + dip(c), l + dip(d), t + dip(e)];
    // 2 DIP of exterior background on each side, plus the separate gap before the label.
    let mut regions = [rect(3., 3., 27., 27.), rect(27., 9., 33., 21.)];
    for [x0, y0, x1, y1] in &mut regions {
        need(*x0 >= l && *y0 >= t && *x1 <= r && *y1 <= b && *x0 < *x1 && *y0 < *y1,
            "square or control patch outside the verified row")?;
        *x0 -= wl; *x1 -= wl; *y0 -= wt; *y1 -= wt;
    }
    Ok(regions)
}

struct Sample { time: i64, width: usize, height: usize, square: Vec<u32>, control: Vec<u32> }

impl Sample {
    fn at(&self, x: usize, y: usize) -> u32 { self.square[y * self.width + x] }
    fn same_pixels(&self, other: &Self) -> bool {
        self.width == other.width && self.height == other.height
            && self.square == other.square && self.control == other.control
    }
}

struct Capture { pool: Direct3D11CaptureFramePool, session: GraphicsCaptureSession, dev: ID3D11Device, ctx: ID3D11DeviceContext }

impl Capture {
    fn start(hwnd: HWND) -> windows::core::Result<Self> {
        unsafe {
            let item: GraphicsCaptureItem = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(ComHwnd(hwnd))?;
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
            let dev = dev.unwrap();
            let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size()?)?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.StartCapture()?;
            Ok(Self { pool, session, dev, ctx: ctx.unwrap() })
        }
    }

    fn sample(&self, pos: &Geometry, after: i64) -> io::Result<Option<Sample>> {
        let [patch, control] = regions(pos)?;
        Ok(self.patches(pos.window, [patch, control], after)?.map(|(time, [square, control])| Sample {
            time, width: (patch[2] - patch[0]) as usize, height: (patch[3] - patch[1]) as usize, square, control,
        }))
    }

    fn patches<const N: usize>(&self, bounds: [i32; 4], regions: [[i32; 4]; N], after: i64)
        -> io::Result<Option<(i64, [Vec<u32>; N])>> {
        unsafe {
            let frame = match self.pool.TryGetNextFrame() {
                Ok(frame) => frame,
                Err(error) if error.code().0 == 0 => return Ok(None),
                Err(error) => return Err(other(error)),
            };
            let time = frame.SystemRelativeTime().map_err(other)?.Duration;
            if time <= after { frame.Close().map_err(other)?; return Ok(None); }
            let s = frame.ContentSize().map_err(other)?;
            need([s.Width, s.Height] == [bounds[2] - bounds[0], bounds[3] - bounds[1]], "WGC extent differs from window bounds")?;
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface().and_then(|s| s.cast()).map_err(other)?;
            let tex: ID3D11Texture2D = access.GetInterface().map_err(other)?;
            let mut desc = Default::default();
            tex.GetDesc(&mut desc);
            need(s.Width > 0 && s.Height > 0 && desc.Width >= s.Width as u32 && desc.Height >= s.Height as u32, "empty or undersized WGC texture")?;
            need(regions.into_iter().all(|[l,t,r,b]| l >= 0 && t >= 0 && l < r && t < b && r <= s.Width && b <= s.Height), "sample region clipped")?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            let mut staging = None;
            self.dev.CreateTexture2D(&desc, None, Some(&mut staging)).map_err(other)?;
            let staging = staging.unwrap();
            self.ctx.CopyResource(&staging, &tex);
            let mut map = Default::default();
            self.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).map_err(other)?;
            let pixels = |[l,t,r,b]: [i32;4]| (t..b).flat_map(|y| (l..r).map(move |x| {
                map.pData.cast::<u8>().add(y as usize * map.RowPitch as usize + x as usize * 4).cast::<u32>().read_unaligned() & 0xffffff
            })).collect::<Vec<_>>();
            let result = (time, regions.map(pixels));
            self.ctx.Unmap(&staging, 0);
            frame.Close().map_err(other)?;
            Ok(Some(result))
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) { let _ = self.session.Close(); let _ = self.pool.Close(); }
}

fn geometry_only(hwnd: HWND, pid: u32, uia: &IUIAutomation, checkbox: &IUIAutomationElement,
    folder: &IUIAutomationElement, toggle: &IUIAutomationTogglePattern) -> io::Result<()> {
    // Change only this diagnostic thread's coordinate context, never the app or display.
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    need(!previous.is_null(), "could not set diagnostic thread DPI context")?;
    struct RestoreDpi(DPI_AWARENESS_CONTEXT);
    impl Drop for RestoreDpi {
        fn drop(&mut self) { unsafe { SetThreadDpiAwarenessContext(self.0); } }
    }
    let _restore = RestoreDpi(previous);
    let edges = |r: windows::Win32::Foundation::RECT| [r.left, r.top, r.right, r.bottom];
    let snapshot = || -> io::Result<_> {
        need(owned(hwnd, pid) && unsafe { IsWindowVisible(hwnd) != 0 }, "Settings no longer owned and visible")?;
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        need(dpi != 0, "GetDpiForWindow returned zero")?;
        let mut client = RECT::default();
        let mut window = RECT::default();
        let mut affinity = u32::MAX;
        need(unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) } != 0 && affinity == WDA_NONE, "ordinary affinity not verified")?;
        need(unsafe { GetClientRect(hwnd, &mut client) } != 0, "GetClientRect failed")?;
        let mut start = POINT { x: client.left, y: client.top };
        let mut end = POINT { x: client.right, y: client.bottom };
        need(unsafe { ClientToScreen(hwnd, &mut start) != 0 && ClientToScreen(hwnd, &mut end) != 0 }, "ClientToScreen failed")?;
        need(unsafe { DwmGetWindowAttribute(hwnd, 9, &mut window, std::mem::size_of::<RECT>() as u32) } == 0,
            "DwmGetWindowAttribute failed")?;
        let check = unsafe { checkbox.CurrentBoundingRectangle() }.map_err(|e| io::Error::other(format!("capture-toggle bounds: {e}")))?;
        let choose = unsafe { folder.CurrentBoundingRectangle() }.map_err(|e| io::Error::other(format!("change-folder bounds: {e}")))?;
        let focus = unsafe { uia.GetFocusedElement() }.map_err(other)?;
        let actual_focus = if unsafe { focus.CurrentProcessId() }.map_err(other)? == pid as i32 {
            unsafe { focus.CurrentAutomationId() }.map_err(other)?.to_string()
        } else { "<different process>".to_owned() };
        let focused = unsafe { uia.CompareElements(checkbox, &focus) }.map_err(other)?.as_bool();
        need(unsafe { toggle.CurrentToggleState() }.map_err(other)? == ToggleState_Off, "unexpected change to policy")?;
        Ok((dpi, [start.x, start.y, end.x, end.y], [window.left, window.top, window.right, window.bottom], edges(check), edges(choose), actual_focus, focused))
    };
    println!("pid={pid} hwnd={hwnd:p} PMv2, WDA_NONE; fields: DPI, client, DWM, checkbox, folder, focus ID, checkbox focused; state=Off");
    println!("before: {:?}", snapshot()?);
    unsafe { checkbox.SetFocus() }.map_err(other)?;
    let mut last = None;
    let final_sample = wait("checkbox bounds or focus did not settle", || {
        let current = snapshot()?;
        if last.as_ref() != Some(&current) { println!("after: {current:?}"); }
        let [l, t, r, b] = current.3;
        let stable = last.as_ref() == Some(&current) && current.6 && l < r && t < b;
        last = Some(current);
        Ok(stable.then(|| last.take().unwrap()))
    })?;
    println!("settled (UIA may report clipped bounds): {final_sample:?}");
    Ok(())
}

fn probe(pid: u32, host: HWND, exe: &Path) -> io::Result<()> {
    // No pre-existing instance, no markup activation, no folder, and only this window via WGC.
    need(!exe.parent().unwrap().join("settings").exists(), "settings directory must not exist")?;
    need(windows_of(pid).into_iter().all(|h| unsafe { IsWindowVisible(h) == 0 }), "unexpected window at startup")?;
    need(owned(host, pid) && unsafe { PostMessageW(host, tray::CALLBACK, 0, 0x10203) } != 0, "open owned Settings")?;
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.map_err(other)?;
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() }; } }
    let _apartment = Apartment;
    let uia: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.map_err(other)?;
    let (hwnd, root) = wait("owned Settings root did not become visible", || {
        let visible: Vec<_> = windows_of(pid).into_iter().filter(|&h| unsafe { IsWindowVisible(h) != 0 }).collect();
        if visible.len() != 1 { return Ok(None); }
        let h = visible[0];
        let root = unsafe { uia.ElementFromHandle(ComHwnd(h)) }.map_err(other)?;
        let id = unsafe { root.CurrentAutomationId() }.map_err(other)?;
        Ok((id.to_string() == "highlight-settings" && unsafe { root.CurrentProcessId() }.map_err(other)? == pid as i32).then_some((h, root)))
    })?;
    let (checkbox, folder, disabled) = unsafe {
        let mut checkbox = None;
        let mut folder = None;
        let mut disabled = false;
        let items = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
        for i in 0..items.Length()? {
            let child = items.GetElement(i)?;
            if child.CurrentProcessId()? != pid as i32 { continue; }
            let id = child.CurrentAutomationId()?.to_string();
            match id.as_str() {
                "capture-toggle" => checkbox = Some(child),
                "change-folder" => folder = Some(child),
                "disable-folder" => disabled = !child.CurrentIsEnabled()?.as_bool(),
                _ => {},
            }
        }
        windows::core::Result::Ok((checkbox, folder, disabled))
    }.map_err(other)?;
    need(disabled, "no-folder condition not verified")?;
    let el = checkbox.ok_or_else(|| io::Error::other("checkbox absent"))?;
    let toggle: IUIAutomationTogglePattern = unsafe { el.GetCurrentPattern(UIA_TogglePatternId) }.and_then(|p| p.cast()).map_err(other)?;
    if std::env::var_os("HIGHLIGHT_SETTINGS_GEOMETRY_ONLY").as_deref() == Some(std::ffi::OsStr::new("1")) {
        let folder = folder.ok_or_else(|| io::Error::other("change-folder absent"))?;
        return geometry_only(hwnd, pid, &uia, &el, &folder, &toggle);
    }
    if std::env::var_os("HIGHLIGHT_SETTINGS_GEOMETRY_ONLY").is_some() {
        return Err(io::Error::other("invalid geometry-only flag"));
    }
    if std::env::var_os("HIGHLIGHT_SETTINGS_WINDOW_PIXELS").as_deref() == Some(std::ffi::OsStr::new("1ECD595D")) {
        return pixel_comparison(hwnd, pid, el, toggle);
    }
    Err(io::Error::other("select an explicitly authorized probe mode"))
}

fn rgb_distance(a: u32, b: u32) -> i32 {
    [0, 8, 16].into_iter().map(|shift| (((a >> shift) & 255) as i32 - ((b >> shift) & 255) as i32).abs()).max().unwrap()
}

fn off_outline(s: &Sample, dpi: u32) -> io::Result<(u32, u32)> {
    let (w,h) = (s.width,s.height);
    let scale = f64::from(dpi) / 96.;
    let center = s.at(w/2,h/2);
    let (background, border, accent) = match center {
        0x2b2b2b => (center, 0xbababa, 0x79bcff),
        0xffffff => (center, 0x515151, 0x005a9e),
        _ => return Err(io::Error::other(format!("Off center color not recognized: {center:06x}"))),
    };
    let pad = (2. * scale).round() as usize;
    let sides = |length: usize, depth: usize, pixel: &dyn Fn(usize, usize) -> u32| {
        (length/3..2*length/3).all(|i| {
            let edge = |offset| rgb_distance(pixel(i, offset), border) < 75;
            pixel(i, 0) == background && pixel(i, depth-1) == background
                && (pad.saturating_sub(1)..pad+3).any(edge)
                && (pad.saturating_sub(1)..pad+3).any(|d| edge(depth-1-d))
                && (depth/3..2*depth/3).all(|d| pixel(i, d) == background)
        })
    };
    need(w >= 12 && h >= 12 && sides(w,h,&|x,y| s.at(x,y)) && sides(h,w,&|y,x| s.at(x,y))
        && s.control.iter().all(|&p| p == background),
        "Off did not independently confirm all four sides, empty center and separate gap background")?;
    Ok((background, accent))
}

fn checkmark_shape(s: &Sample, dpi: u32, background: u32, accent: u32) -> io::Result<[(usize, usize); 3]> {
    // Ignore the border and corner antialiasing. Detect interior ink by contrast with the fill.
    let inset = (6. * f64::from(dpi) / 96.).round() as usize;
    let (w,h) = (s.width,s.height);
    need(w > 2*inset && h > 2*inset, "missing checkmark interior")?;
    let mut columns = Vec::new();
    let mut fill = 0;
    for x in inset..w-inset {
        let mut ys = Vec::new();
        for y in inset..h-inset {
            let p = s.at(x,y);
            if p == accent { fill += 1; }
            if rgb_distance(p, background) + 12 < rgb_distance(p, accent) { ys.push(y); }
        }
        if !ys.is_empty() { columns.push((x,ys[ys.len()/2])); }
    }
    need(fill > (w-2*inset)*(h-2*inset)/2 && columns.len() >= 5,
        "no distinct high-contrast mark on accent fill")?;
    let left = columns[0];
    let bend = columns[columns.len()/3..2*columns.len()/3].iter().copied().max_by_key(|&(_, y)| y).unwrap();
    let right = *columns.last().unwrap();
    need(bend.0 >= left.0 + 2 && right.0 >= bend.0 + 2 && bend.1 >= left.1 + 2 && bend.1 >= right.1 + 2
        && columns.windows(2).all(|p| p[1].0 - p[0].0 <= 2), "interior mark lacks two converging arms")?;
    Ok([left, bend, right])
}

#[test]
fn settings_mark_control_rejects_solid_accent_and_horizontal_bar() {
    let make = |draw: u8| {
        let (accent, bg) = (0x005a9e, 0xffffff);
        let mut square = vec![accent; 24*24];
        for x in 8..17 {
            let y = match draw { 1 => 12, 2 if x < 11 => x + 3, 2 => 25 - x, _ => continue };
            square[y*24+x] = bg;
        }
        Sample { time: 0, width: 24, height: 24, square, control: vec![] }
    };
    assert!(checkmark_shape(&make(0), 96, 0xffffff, 0x005a9e).is_err());
    assert!(checkmark_shape(&make(1), 96, 0xffffff, 0x005a9e).is_err());
    assert!(checkmark_shape(&make(2), 96, 0xffffff, 0x005a9e).is_ok());
}

fn pixel_comparison(hwnd: HWND, pid: u32, el: IUIAutomationElement, toggle: IUIAutomationTogglePattern) -> io::Result<()> {
    let _dpi = physical_thread()?;
    unsafe { el.SetFocus() }.map_err(other)?;
    let uia: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.map_err(other)?;
    let focused = || unsafe { uia.CompareElements(&el, &uia.GetFocusedElement()?) }.map(|b| b.as_bool()).map_err(other);
    let state = || unsafe { toggle.CurrentToggleState() }.map_err(other);
    let mut previous = None;
    let pos = wait("checkbox focus and row did not settle", || {
        let g = geometry(hwnd, pid, &el)?;
        let [l,t,r,b] = g.row;
        let stable = l < r && t < b && focused()? && previous.as_ref() == Some(&g);
        previous = Some(g);
        Ok(stable.then(|| previous.take().unwrap()))
    })?;
    let samples = regions(&pos)?;
    need(state()? == ToggleState_Off, "clean Settings did not start Off")?;
    println!("pid={pid} hwnd={hwnd:p} WDA_NONE PMv2 geometry={pos:?} frame patches={samples:?}");
    let start = qpc_time()?;
    let capture = Capture::start(hwnd).map_err(other)?;
    let phase_frame = |expected, after| {
        let mut last = None::<Sample>;
        wait("no two fresh matching frames for unchanged geometry", || {
            need(focused()? && geometry(hwnd, pid, &el)? == pos && state()? == expected,
                "focus, geometry or toggle changed during sampling")?;
            let cutoff = last.as_ref().map_or(after, |s| s.time);
            let Some(current) = capture.sample(&pos, cutoff)? else { return Ok(None); };
            if last.as_ref().is_some_and(|s| current.same_pixels(s)) { return Ok(Some(current)); }
            last = Some(current);
            Ok(None)
        })
    };
    let off = phase_frame(ToggleState_Off, start)?;
    let (background, accent) = off_outline(&off, pos.dpi)?;
    println!("Off verified: four sides, empty center, separate background={background:06x}; frame_time={}", off.time);
    let transition = |expected, preceding: i64| {
        let after = qpc_time()?.max(preceding);
        unsafe { toggle.Toggle() }.map_err(other)?;
        wait("UIA state did not settle", || Ok((state()? == expected).then_some(())))?;
        let settled = qpc_time()?;
        let frame = phase_frame(expected, after.max(settled))?;
        println!("UIA state={} request_cutoff={after} confirmed_cutoff={settled} frame_time={}", expected.0, frame.time);
        Ok::<_, io::Error>(frame)
    };
    let checked = transition(ToggleState_On, off.time)?;
    need(checked.control == off.control, "control background changed in On")?;
    let shape = checkmark_shape(&checked, pos.dpi, background, accent)?;
    println!("On verified: downward then upward arms in screen pixels {shape:?}");
    let restored = transition(ToggleState_Off, checked.time)?;
    need(restored.same_pixels(&off), "Off square or control pixels did not return")?;
    println!("Off restored: both sampled patches byte-identical");
    Ok(())
}

#[test]
#[ignore = "WGC of one owned clean release Settings HWND; requires an idle desktop"]
fn release_settings_checkmark_in_memory() {
    let exe = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/target/release/build/highlight/b9153a70b33fe78f/out/highlight.exe"));
    assert!(!exe.parent().unwrap().join("settings").exists());
    // Detect a pre-existing instance without sending any window messages.
    let mut present = false;
    unsafe extern "system" fn existing(h: HWND, arg: LPARAM) -> i32 {
        if is_app_window(h) {
            unsafe { *(arg as *mut bool) = true; }
            return 0;
        }
        1
    }
    unsafe { EnumWindows(Some(existing), (&mut present as *mut bool) as LPARAM); }
    assert!(!present, "existing Highlight instance");
    let mut app = std::process::Command::new(exe).current_dir(exe.parent().unwrap()).spawn().expect("launch clean release");
    let result = wait("no registered tray icon for the owned host", || Ok(registered_host(app.id())))
        .and_then(|h| probe(app.id(), h, exe));
    let closed = close(&mut app);
    assert!(!exe.parent().unwrap().join("settings").exists());
    closed.unwrap();
    result.unwrap();
}
