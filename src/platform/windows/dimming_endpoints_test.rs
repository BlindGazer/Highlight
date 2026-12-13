//! Real GPUI Dimming window; endpoint events and single-window samples stay in memory.
use super::*;
use crate::ui::toolbar_options::Event;
use gpui::AppContext;
use std::{cell::{Cell, RefCell}, rc::Rc};

#[derive(Debug)]
struct EdgeSample {
    inner: [i32; 2],
    rim: [i32; 2],
    focus: bool,
    dark: bool,
}

fn edges(p: &[u32], w: i32, h: i32, dpi: u32) -> io::Result<EdgeSample> {
    let dip = |n: i32| panel::scale(n, dpi);
    need(dpi >= 96 && w == dip(250) && h == dip(86) && p.len() == (w*h) as usize,
        "unexpected Dimming fixture extent")?;
    let at = |x, y| p[(y*w+x) as usize];
    let bg = at(w/2, dip(8));
    let (dark, border, rim, focus) = match bg {
        0x2b2b2b => (true, 0x494949, 0xbababa, 0xffffff),
        0xffffff => (false, 0xdbdbdb, 0x515151, 0x111111),
        _ => return Err(io::Error::other("unrecognized Dimming theme")),
    };
    let nearer = |p, ink| rgb_distance(p, ink) < rgb_distance(p, bg);
    let card_y = dip(34);
    let left = (0..dip(4)).rfind(|&x| nearer(at(x,card_y),border));
    let right = (w-dip(4)..w).find(|&x| nearer(at(x,card_y),border));
    let (left, right) = left.zip(right).ok_or_else(|| io::Error::other("missing straight card sides"))?;
    // Read a chord just above the rail, across the entire interior of the slider.
    // The rim is neutral; the accent is blue and the focus line is near the sides.
    // Verify the blue center between the two rim runs, not the track's fill.
    let y = dip(54);
    let chroma = |p: u32| ((p & 255) as i32) - (((p >> 16) & 255) as i32);
    let mut runs = Vec::<[i32; 2]>::new();
    for x in dip(16)..w-dip(16) {
        let color = at(x,y);
        if chroma(color).abs() <= 4 && nearer(color,rim) {
            match runs.last_mut() {
                Some(last) if last[1] == x => last[1] += 1,
                _ => runs.push([x,x+1]),
            }
        }
    }
    let [[a,b],[c,d]] = runs.as_slice() else {
        return Err(io::Error::other(format!("expected two rim bands above rail, found {runs:?}")));
    };
    need((*b..*c).any(|x| chroma(at(x,y)) >= 30), "no knob accent between rim bands")?;
    let focus = (dip(9)..dip(17)).any(|x| at(x,y) == focus)
        && (w-dip(17)..w-dip(9)).any(|x| at(x,y) == focus)
        && (dip(69)..dip(76)).any(|bottom| at(w/2,bottom) == focus);
    Ok(EdgeSample { inner: [left+1,right], rim: [*a,*d], focus, dark })
}

fn check(s: &EdgeSample, level: u8, dpi: u32) -> io::Result<[i32; 2]> {
    let [l,r] = s.inner;
    let [a,b] = s.rim;
    let gaps = [a-l, r-b];
    let nominal = match level {
        0 => [17.,209.],
        30 => [113.,113.],
        60 => [209.,17.],
        _ => return Err(io::Error::other("not a requested Dimming level")),
    };
    let scale = f64::from(dpi) / 96.;
    // A section 3 DIP above the equator of radius 11 loses ~0.42 DIP
    // per side. Account for it without deriving the observed center from level.
    let chord_inset = 11. - (121_f64 - 9.).sqrt();
    let near = |actual: i32, target: f64| (f64::from(actual) - target*scale).abs() <= 2.;
    need(s.focus, "focus outline not visible in the sampled bands")?;
    need(near(b-a, 22. - 2.*chord_inset)
        && gaps.into_iter().zip(nominal).all(|(n, dip)| near(n, dip+chord_inset)),
        &format!("{level}%: incorrect lateral gaps or rim width; {s:?}, chord gaps {gaps:?}"))?;
    Ok(gaps)
}

#[test]
fn dimming_endpoint_scan_rejects_shift_and_truncation() {
    let fixture = |(a,b): (i32,i32)| {
        let mut p = vec![0x2b2b2b; 250*86];
        let mut paint = |x: i32,y: i32,c| p[(y*250+x) as usize] = c;
        paint(0,34,0x494949); paint(249,34,0x494949);
        paint(13,54,0xffffff); paint(236,54,0xffffff); paint(125,72,0xffffff);
        paint(a,54,0xbababa); paint(b-1,54,0xbababa);
        for x in a+4..b-4 { paint(x,54,0x79bcff); }
        p
    };
    for (level,a,b) in [(0,18,40), (30,114,136), (60,210,232)] {
        assert!(check(&edges(&fixture((a,b)),250,86,96).unwrap(),level,96).is_ok());
        let shift = if level == 60 { -5 } else { 5 };
        assert!(check(&edges(&fixture((a+shift,b+shift)),250,86,96).unwrap(),level,96).is_err());
        let clipped = if level == 60 { (a,b-4) } else { (a+4,b) };
        assert!(check(&edges(&fixture(clipped),250,86,96).unwrap(),level,96).is_err());
    }
}

async fn until<T>(cx: &gpui::AsyncApp, label: &str, mut read: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        if let Some(value) = read()? { return Ok(value); }
        need(start.elapsed() < Duration::from_secs(4), label)?;
        cx.background_executor().timer(Duration::from_millis(8)).await;
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Source {
    window: [i32; 4],
    patch: [i32; 4],
    dpi: u32,
}

fn source(hwnd: HWND, expected: u32) -> io::Result<Source> {
    let mut affinity = u32::MAX;
    let mut d = RECT::default();
    let mut c = RECT::default();
    let mut a = POINT::default();
    need(owned(hwnd, std::process::id()) && unsafe {
        IsWindowVisible(hwnd) != 0 && GetForegroundWindow() == hwnd
            && GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 && affinity == expected
            && DwmGetWindowAttribute(hwnd, 9, &mut d, std::mem::size_of::<RECT>() as u32) == 0
            && GetClientRect(hwnd, &mut c) != 0 && ClientToScreen(hwnd, &mut a) != 0
    }, "fixture HWND lost ownership, activation, affinity or bounds")?;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let (x,y) = (a.x-d.left,a.y-d.top);
    need(dpi >= 96 && c.right == panel::scale(250,dpi) && c.bottom == panel::scale(86,dpi)
        && x >= 0 && y >= 0 && x+c.right <= d.right-d.left && y+c.bottom <= d.bottom-d.top,
        "Dimming fixture client does not map inside DWM content")?;
    Ok(Source { window: [d.left,d.top,d.right,d.bottom], patch: [x,y,x+c.right,y+c.bottom], dpi })
}

pub(super) async fn toggle(cx: &mut gpui::AsyncApp, hwnd: HWND, from: bool) -> io::Result<()> {
    let view = settings_window::capture_fixture_view().ok_or_else(|| io::Error::other("missing Settings view"))?;
    let state = || STATE.with_borrow(|s| s.capture_privacy.setting_state());
    let published = settings_window::command_fixture::published_capture;
    let poll = cx.clone();
    until(&poll, "checkbox did not publish its initial state", || Ok((published() == Some(i32::from(from))).then_some(()))).await?;
    need(state() == (from,false) && owned(hwnd,std::process::id()) && unsafe { GetForegroundWindow() == hwnd },
        "unexpected initial checkbox state or HWND")?;
    view.update(cx, |settings,w,cx| settings.focus_capture(false,w,cx)).map_err(io::Error::other)
        .and_then(|focused| need(focused,"could not focus real capture checkbox"))?;
    gpui::AnyWindowHandle::from(view).update(cx, |_, w, cx|
        w.dispatch_keystroke(gpui::Keystroke::parse("space").unwrap(),cx)).map_err(io::Error::other)?;
    until(&poll, "checkbox did not complete real policy change", ||
        Ok((state() == (!from,false) && published() == Some(i32::from(!from))).then_some(()))).await
}

async fn observe(cx: &mut gpui::AsyncApp, hwnd: HWND, view: gpui::WindowHandle<crate::ui::toolbar_options::Options>,
    events: &RefCell<Vec<u8>>, initial: &Source) -> io::Result<()> {
    let window = gpui::AnyWindowHandle::from(view);
    let poll = cx.clone();
    let [x,y,r,b] = initial.patch;
    for (key, levels, target) in [("left",1..=1,0), ("right",1..=30,30), ("right",31..=60,60)] {
        for next in levels {
            need(source(hwnd,WDA_NONE)? == *initial,"Dimming source changed before input")?;
            let expected = if key == "left" { 0 } else { next };
            let previous = events.borrow().len();
            window.update(cx, |_, w, cx| w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(),cx))
                .map_err(io::Error::other)?;
            need(events.borrow().get(previous..) == Some(&[expected]),"addressed key did not produce the expected in-memory Save")?;
        }
        let focus = view.update(cx, |view,w,_| view.focus_ring_visible(w)).map_err(io::Error::other)?;
        need(focus && source(hwnd,WDA_NONE)? == *initial,"focus or source lost before measurement")?;
        let painted = Rc::new(Cell::new(false));
        let signal = painted.clone();
        window.update(cx, |_,w,_| w.on_next_frame(move |_,_| signal.set(true))).map_err(io::Error::other)?;
        until(&poll,"no normal frame callback after addressed key",|| Ok(painted.get().then_some(()))).await?;
        let cutoff = qpc_time()?;
        let capture = Capture::start(hwnd).map_err(other)?;
        let (time,[pixels]) = until(&poll,"no fresh Dimming window sample",|| {
            need(source(hwnd,WDA_NONE)? == *initial,"Dimming source changed during capture")?;
            capture.patches(initial.window,[initial.patch],cutoff)
        }).await?;
        drop(capture);
        let s = edges(&pixels,r-x,b-y,initial.dpi)?;
        println!("level event={target} cutoff={cutoff} sample={time} dark={} {s:?}",s.dark);
        let gaps = check(&s,target,initial.dpi)?;
        println!("{target}%: lateral chord gaps in px {gaps:?}");
    }
    Ok(())
}

async fn fixture(mut cx: gpui::AsyncApp) -> io::Result<()> {
    need(STATE.with_borrow(|s| s.host.is_null() && s.preferences.is_null() && !s.active
        && s.draft_folder.is_none() && s.draft_folder_read_error.is_none()),"fixture unexpectedly uses app or folder state")?;
    need(!settings_window::command_fixture::installed() && settings_window::CAPTURE_OPERATION.with_borrow(Option::is_none),
        "fixture must not override capture policy")?;
    let instance = unsafe { GetModuleHandleW(null_mut()) };
    let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
    need(unsafe { RegisterClassW(&class) } != 0,"cannot register fixture host class")?;
    let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0,0,0,0))?;
    STATE.with_borrow_mut(|s| s.host = host.0);
    let mut slider = None;
    let result = async {
        settings_window::show(&mut cx).map_err(io::Error::other)?;
        let prefs = STATE.with_borrow(|s| s.preferences);
        let events = Rc::new(RefCell::new(Vec::new()));
        let output = events.clone();
        let (view,hwnd) = ink_windows::open_dimming_endpoint_fixture(&mut cx,move |event| {
            if let Event::Save(n) = event { output.borrow_mut().push(n); }
        })?;
        slider = Some((view,hwnd));
        source(hwnd,WDA_EXCLUDEFROMCAPTURE)?;
        settings_window::show(&mut cx).map_err(io::Error::other)?;
        toggle(&mut cx,prefs,false).await?;
        println!("real checkbox Off → On, previously verified WDA_EXCLUDEFROMCAPTURE");
        need(owned(hwnd,std::process::id()) && unsafe { SetForegroundWindow(hwnd) } != 0,"fixture could not re-activate Dimming")?;
        let g = source(hwnd,WDA_NONE)?;
        let monitor = unsafe { MonitorFromWindow(hwnd,MONITOR_DEFAULTTONULL) };
        let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        need(unsafe { GetMonitorInfoW(monitor,&mut m) } != 0,"fixture monitor unavailable")?;
        println!("fixture pid={} card={hwnd:p} WDA_NONE PMv2 {g:?} display={}x{}",std::process::id(),m.rcMonitor.right-m.rcMonitor.left,m.rcMonitor.bottom-m.rcMonitor.top);
        observe(&mut cx,hwnd,view,&events,&g).await
    }.await;
    // Captures belong to observe and are dropped on both success and error.
    let removed = if let Some((view,hwnd)) = slider {
        async {
            view.update(&mut cx, |_,w,_| w.remove_window()).map_err(io::Error::other)?;
            // GPUI marks the logical window removed; native destruction may follow on the event loop.
            until(&cx, "native Dimming HWND did not retire", ||
                Ok((unsafe { IsWindow(hwnd) } == 0).then_some(()))).await?;
            println!("native Dimming HWND retired after capture closed");
            Ok::<_,io::Error>(())
        }.await
    } else { Ok(()) };
    let restored = async {
        if STATE.with_borrow(|s| s.capture_privacy.setting_state()) == (true,false) {
            settings_window::show(&mut cx).map_err(io::Error::other)?;
            let prefs = STATE.with_borrow(|s| s.preferences);
            toggle(&mut cx,prefs,true).await?;
        }
        need(STATE.with_borrow(|s| s.capture_privacy.setting_state()) == (false,false),"Off not restored")?;
        println!("Off verified after stopping capture");
        Ok::<_,io::Error>(())
    }.await;
    settings_window::close(settings_window::capture_fixture_generation());
    STATE.with_borrow_mut(|s| s.host = null_mut());
    drop(host);
    unsafe { UnregisterClassW(CLASS,instance); }
    if let Err(error) = &removed { eprintln!("close: {error}"); }
    if let Err(error) = &restored { eprintln!("restore: {error}"); }
    result.and(removed).and(restored)
}

#[test]
#[ignore = "owns native windows, captures only synthetic Dimming HWND in memory"]
fn dimming_endpoints_in_memory() {
    let _dpi = physical_thread().unwrap();
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        settings_window::create(cx).expect("GPUI keepalive");
        UI.replace(Some(cx.to_async()));
        cx.spawn(async move |cx| {
            output.replace(Some(fixture(cx.clone()).await));
            let _ = cx.update(|app| app.quit());
        }).detach();
    });
    UI.replace(None);
    result.take().expect("Dimming fixture did not finish").unwrap();
}
