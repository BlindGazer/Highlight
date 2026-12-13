//! Window-only WGC and separate UIA/model observations for the shipped toolbar.
#[path = "dimming_pixels_test.rs"]
mod dimming;
#[path = "palette_pixels_test.rs"]
mod palette;
#[path = "width_pixels_test.rs"]
mod widths;
#[path = "custom_color_pixels_test.rs"]
mod custom_color;
#[path = "hint_pixels_test.rs"]
mod hints;
#[path = "shape_pixels_test.rs"]
mod shapes;

use super::*;
use std::{io::{BufRead, BufReader}, process::Stdio, sync::mpsc};

const LABELS: [[&str; 2]; 6] = [
    ["Перо — непрозрачный штрих", "Pen — opaque stroke"],
    ["Маркер — полупрозрачное выделение", "Highlighter — translucent highlight"],
    ["Прямоугольник", "Rectangle"], ["Эллипс", "Ellipse"],
    ["Цвет", "Color"], ["Толщина", "Stroke width"],
];

fn root(pid: u32, uia: &IUIAutomation, id: &str) -> io::Result<Option<(HWND, IUIAutomationElement)>> {
    for hwnd in windows_of(pid) {
        if unsafe { IsWindowVisible(hwnd) } == 0 { continue; }
        let Ok(el) = (unsafe { uia.ElementFromHandle(ComHwnd(hwnd)) }) else { continue; };
        if unsafe { el.CurrentProcessId() }.ok() == Some(pid as i32)
            && unsafe { el.CurrentAutomationId() }.is_ok_and(|a| a.to_string() == id) {
            return Ok(Some((hwnd, el)));
        }
    }
    Ok(None)
}

fn settings(pid: u32, host: HWND, uia: &IUIAutomation) -> io::Result<(HWND, IUIAutomationTogglePattern)> {
    need(owned(host, pid) && unsafe { PostMessageW(host, tray::CALLBACK, 0, 0x10203) } != 0, "open owned Settings")?;
    let (hwnd, root) = wait("owned Settings not visible", || root(pid, uia, "highlight-settings"))?;
    wait("Settings toggle or no-folder guard unavailable", || unsafe {
        let items = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let (mut toggle, mut no_folder) = (None, false);
        for i in 0..items.Length().map_err(other)? {
            let el = items.GetElement(i).map_err(other)?;
            if el.CurrentProcessId().map_err(other)? != pid as i32 { continue; }
            match el.CurrentAutomationId().map_err(other)?.to_string().as_str() {
                "capture-toggle" => toggle = Some(el.GetCurrentPattern(UIA_TogglePatternId).and_then(|p| p.cast()).map_err(other)?),
                "disable-folder" => no_folder = !el.CurrentIsEnabled().map_err(other)?.as_bool(),
                _ => (),
            }
        }
        Ok(toggle.filter(|_| no_folder).map(|toggle| (hwnd, toggle)))
    })
}

fn toggle_to(toggle: &IUIAutomationTogglePattern, before: ToggleState, after: ToggleState) -> io::Result<()> {
    need(unsafe { toggle.CurrentToggleState() }.map_err(other)? == before, "unexpected starting policy")?;
    unsafe { toggle.Toggle() }.map_err(other)?;
    wait("policy did not settle", || Ok((unsafe { toggle.CurrentToggleState() }.map_err(other)? == after).then_some(())))
}

fn targets(uia: &IUIAutomation, root: &IUIAutomationElement, pid: u32) -> io::Result<Option<[IUIAutomationElement; 6]>> {
    unsafe {
        let elements = root.FindAll(TreeScope_Children, &uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut slots = [const { None }; 6];
        for index in 0..elements.Length().map_err(other)? {
            let el = elements.GetElement(index).map_err(other)?;
            if el.CurrentProcessId().map_err(other)? != pid as i32 { continue; }
            let name = el.CurrentName().map_err(other)?.to_string();
            if let Some(i) = LABELS.iter().position(|names| names.contains(&name.as_str())) {
                need(slots[i].replace(el).is_none(), "ambiguous target")?;
            }
        }
        Ok(slots.into_iter().collect::<Option<Vec<_>>>().and_then(|v| v.try_into().ok()))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Layout { window: [i32; 4], client: [i32; 4], cells: [[i32; 4]; 6], dpi: u32 }

fn layout(hwnd: HWND, pid: u32, root: &IUIAutomationElement, targets: &[IUIAutomationElement; 6]) -> io::Result<Layout> {
    need(unsafe { root.CurrentAutomationId() }.map_err(other)?.to_string() == "highlight-ink-buttons"
        && unsafe { root.CurrentProcessId() }.map_err(other)? == pid as i32
        && unsafe { GetWindow(hwnd, GW_OWNER) } != null_mut() && owned(unsafe { GetWindow(hwnd, GW_OWNER) }, pid),
        "cannot authenticate the owned toolbar root")?;
    let g = geometry(hwnd, pid, &targets[0])?;
    let mut cells = [[0; 4]; 6];
    let [cl, ct, cr, cb] = g.client;
    let [wl, wt, wr, wb] = g.window;
    need(cl >= wl && cr <= wr && ct >= wt && cb <= wb, "DWM and client not comparable")?;
    let scale = f64::from(g.dpi) / 96.;
    let near = |n: i32, dip: f64| (f64::from(n) - dip * scale).abs() <= 2.;
    for (i, el) in targets.iter().enumerate() {
        need(unsafe { el.CurrentProcessId() }.map_err(other)? == pid as i32, "target ownership changed")?;
        let r = unsafe { el.CurrentBoundingRectangle() }.map_err(other)?;
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        need((near(w, 36.) && near(h, 36.) || near(w, 32.) && near(h, 32.))
            && near(r.top - ct, 5.) && near(cb - r.bottom, 5.)
            && r.left > cl && r.right < cr && (i == 0 || r.left >= cells[i-1][2] + wl),
            "ambiguous, clipped or unmapped toolbar target geometry")?;
        cells[i] = [r.left-wl, r.top-wt, r.right-wl, r.bottom-wt];
    }
    Ok(Layout { window: g.window, client: g.client, cells, dpi: g.dpi })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Face { bg: u32, lower: bool, color: bool, width: bool }

fn face(pixels: &[u32], w: i32, h: i32, dpi: u32) -> io::Result<Face> {
    need(w > 0 && h > 0 && pixels.len() == (w*h) as usize && dpi >= 96, "bad cell extent")?;
    let at = |x: i32, y: i32| pixels[(y*w+x) as usize];
    let dip = |n: f64| (n*f64::from(dpi)/96.).round() as i32;
    let (x, y) = (w/2, h/2);
    let bg = at(dip(4.), y);
    need(rgb_distance(bg, at(w-1-dip(4.), y)) < 10, "ambiguous button background")?;
    let lower = (h-dip(7.)..h-dip(2.)).any(|row| {
        (x-dip(4.)..=x+dip(4.)).all(|col| rgb_distance(at(col,row), bg) > 22)
            && [x-dip(10.), x+dip(10.)].into_iter().all(|col| rgb_distance(at(col,row), bg) < 15)
    });
    let color = [(-5.,-5.),(-5.,5.),(5.,-5.),(5.,5.)].into_iter().all(|(dx,dy)| {
        let p = at(x+dip(dx), y+dip(dy));
        rgb_distance(p, at(x,y)) < 10 && rgb_distance(p,bg) > 10
    }) && [-1.,1.].into_iter().all(|direction| {
        rgb_distance(at(x+dip(direction*12.),y), bg) < 10
    });
    let width = (x-dip(7.)..=x+dip(7.)).all(|col| rgb_distance(at(col,y),bg)>60)
        && [y-dip(5.), y+dip(5.)].into_iter().all(|row| rgb_distance(at(x,row),bg)<10);
    Ok(Face { bg, lower, color, width })
}

fn judge(faces: [Face; 6], expected: usize) -> io::Result<&'static str> {
    let (theme, picked, plain, hover) = match faces[expected].bg {
        0x163a56 => ("dark", 0x163a56, 0x2b2b2b, 0x3b3b3b),
        0xe1effd => ("light", 0xe1effd, 0xffffff, 0xededed),
        _ => return Err(io::Error::other("selected background not recognized")),
    };
    need(faces.into_iter().enumerate().all(|(i,f)| {
        f.lower == (i == expected) && if i == expected { f.bg == picked } else { f.bg == plain || f.bg == hover }
    }) && faces[4].color && faces[5].width, "wrong selection, stray lower mark or missing swatch")?;
    Ok(theme)
}

#[test]
fn toolbar_pixels_rejects_stale_and_stray_mark() {
    let mut cells = [[0x2b2b2b; 36*36]; 6];
    cells[0].fill(0x163a56);
    for i in 11..25 { cells[0][33*36+i] = 0x79bcff; }
    for y in 9..27 { for x in 9..27 { cells[4][y*36+x] = 0xe6e6e6; } }
    for x in 8..28 { cells[5][18*36+x] = 0xf5f5f5; }
    let classify = |cells: &[[u32; 36*36]; 6]| std::array::from_fn(|i| face(&cells[i],36,36,96).unwrap());
    assert!(judge(classify(&cells), 0).is_ok());
    assert!(judge(classify(&cells), 1).is_err());
    for i in [4, 5] {
        let mut stray = cells;
        for x in 11..25 { stray[i][33*36+x] = 0x79bcff; }
        assert!(judge(classify(&stray), 0).is_err());
    }
    cells[0][33*36+11..33*36+25].fill(0x163a56);
    assert!(judge(classify(&cells), 0).is_err());
}

fn invoke(el: &IUIAutomationElement) -> io::Result<()> {
    let action: IUIAutomationInvokePattern = unsafe { el.GetCurrentPattern(UIA_InvokePatternId).and_then(|p| p.cast()) }.map_err(other)?;
    unsafe { action.Invoke() }.map_err(other)
}

fn menu_item(pid: u32, uia: &IUIAutomation, anchor: &IUIAutomationElement, name: [&str; 2], choice: [&str; 2])
    -> io::Result<(HWND, IUIAutomationElement)> {
    invoke(anchor)?;
    wait("menu or requested item unavailable; no choice dispatched", || {
        let Some((hwnd, menu)) = root(pid, uia, "highlight-ink-menu")? else { return Ok(None); };
        need(name.contains(&unsafe { menu.CurrentName() }.map_err(other)?.to_string().as_str()), "unexpected menu root")?;
        let items = unsafe { menu.FindAll(TreeScope_Children, &uia.CreateTrueCondition().map_err(other)?) }.map_err(other)?;
        let mut found = None;
        for i in 0..unsafe { items.Length() }.map_err(other)? {
            let el = unsafe { items.GetElement(i) }.map_err(other)?;
            if unsafe { el.CurrentProcessId() }.map_err(other)? != pid as i32 { continue; }
            if !choice.contains(&unsafe { el.CurrentName() }.map_err(other)?.to_string().as_str()) { continue; }
            need(found.replace(el).is_none(), "duplicate menu choice")?;
        }
        Ok(found.map(|el| (hwnd, el)))
    })
}

fn focused(uia: &IUIAutomation, el: &IUIAutomationElement) -> io::Result<bool> {
    unsafe { uia.CompareElements(el, &uia.GetFocusedElement()?) }.map(|b| b.as_bool()).map_err(other)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Swatches { rgb: u32, thickness_px: i32, dark: bool }

fn swatches(color: &[u32], cw: i32, ch: i32, width: &[u32], ww: i32, wh: i32, dpi: u32) -> io::Result<Swatches> {
    let dip = |n: f64| (n*f64::from(dpi)/96.).round() as i32;
    need(cw > 2*dip(12.) && ch > 2*dip(12.) && ww > 2*dip(12.) && wh > 2*dip(12.)
        && color.len() == (cw*ch) as usize && width.len() == (ww*wh) as usize, "unusable swatch regions")?;
    let col = |x,y| color[(y*cw+x) as usize];
    let line = |x,y| width[(y*ww+x) as usize];
    let rgb = col(cw/2,ch/2);
    let color_bg = col(cw/2-dip(12.),ch/2);
    need((-dip(4.)..=dip(4.)).all(|d| col(cw/2+d,ch/2)==rgb && col(cw/2,ch/2+d)==rgb)
        && rgb_distance(rgb,color_bg)>10, "nonuniform or missing square interior")?;
    let (x,y) = (ww/2,wh/2);
    let ink = line(x,y);
    let dark = match ink { 0xf5f5f5 => true, 0x1b1b1b => false,
        _ => return Err(io::Error::other(format!("unrecognized thickness ink #{ink:06X}"))) };
    let bg = line(x-dip(12.),y);
    need(rgb_distance(bg,ink)>70, "thickness sample not distinguishable from background")?;
    // Count the contiguous cross-section at half contrast, excluding focus edges and end caps.
    let ink_row = |y| [-dip(4.),0,dip(4.)].into_iter().all(|dx| {
        let p = line(x+dx,y);
        rgb_distance(p,ink) < rgb_distance(p,bg)
    });
    let mut top = y;
    let mut bottom = y;
    while top > y-dip(6.) && ink_row(top-1) { top -= 1; }
    while bottom < y+dip(6.) && ink_row(bottom+1) { bottom += 1; }
    need(ink_row(y) && top > y-dip(6.) && bottom < y+dip(6.), "ambiguous thickness cross-section")?;
    Ok(Swatches { rgb, thickness_px: bottom-top+1, dark })
}

fn matches_swatches(actual: Swatches, color: Option<u32>, dip: i32, dpi: u32) -> bool {
    let want = color.unwrap_or(if actual.dark { 0xe6e6e6 } else { 0x393939 });
    let ideal = f64::from(dip*dpi as i32)/96.;
    actual.rgb == want && (f64::from(actual.thickness_px)-ideal).abs() <= 1.0
}

#[test]
fn toolbar_values_reject_independently_stale_color_and_width() {
    let make = |color, n: usize| {
        let mut square = [0x2b2b2b; 81*81];
        let mut line = square;
        for y in 18..63 { for x in 18..63 { square[y*81+x] = color; } }
        for y in 40-n/2..40+(n+1)/2 { for x in 18..63 { line[y*81+x] = 0xf5f5f5; } }
        swatches(&square,81,81,&line,81,81,216).unwrap()
    };
    assert!(matches_swatches(make(0x2469bf,18), Some(0x2469bf),8,216));
    assert!(!matches_swatches(make(0xca3538,18), Some(0x2469bf),8,216));
    assert!(!matches_swatches(make(0x2469bf,9), Some(0x2469bf),8,216));
    assert!(matches_swatches(make(0xe6e6e6,4), None,2,216));
}

fn observe_values(pid: u32, uia: &IUIAutomation, panel: HWND, panel_root: &IUIAutomationElement,
                  targets: &[IUIAutomationElement; 6], g: &Layout, capture: &Capture) -> io::Result<()> {
    let [color_cell, width_cell] = [g.cells[4],g.cells[5]];
    let mut last = 0;
    let mut sample = |phase: &str, after: i64, color, width, baseline: bool| -> io::Result<(bool, Option<bool>)> {
        let pull = |cutoff| {
            need(layout(panel,pid,panel_root,targets)? == *g, "toolbar source or layout changed")?;
            capture.patches(g.window,[color_cell,width_cell],cutoff)
        };
        let (mut time, mut patches) = wait(&format!("{phase}: no fresh toolbar sample"), || pull(last.max(after)))?;
        let mut first = false;
        let mut previous = None;
        for number in 1..=8 {
            last = time;
            let [l,t,r,b] = color_cell;
            let [a,c,d,e] = width_cell;
            let got = swatches(&patches[0],r-l,b-t,&patches[1],d-a,e-c,g.dpi)?;
            let matches = matches_swatches(got,color,width,g.dpi);
            println!("{phase} sample={number} qpc={time} cutoff={after} rgb=#{:06X} width_px={} dark={} target={matches}", got.rgb,got.thickness_px,got.dark);
            if number == 1 { first = matches; }
            if baseline { return Ok((first,None)); }
            if previous.as_ref() == Some(&patches) { return Ok((first,Some(matches))); }
            previous = Some(patches);
            // Only drain frames already available; no additional wait for a pair.
            if number == 8 { break; }
            let Some(next) = pull(last)? else { break; };
            (time, patches) = next;
        }
        Ok((first,None))
    };
    need(sample("initial auto/4",qpc_time()?,None,4,true)?.0, "baseline swatches not established")?;
    let palette = ["Палитра","Color palette"];
    let thickness = ["Меню толщины","Stroke width menu"];
    for (label, index, menu, choice, color, width) in [
        ("blue/4",4,palette,["Синий","Blue"],Some(0x2469bf),4),
        ("blue/8",5,thickness,["8 логических пикселей","8 DIP"],Some(0x2469bf),8),
        ("red/8",4,palette,["Красный","Red"],Some(0xca3538),8),
        ("red/2",5,thickness,["2 логических пикселей","2 DIP"],Some(0xca3538),2),
        ("auto/2",4,palette,["Автоматический","Automatic"],None,2),
        ("auto/4",5,thickness,["4 логических пикселей","4 DIP"],None,4),
    ] {
        let (popup, item) = menu_item(pid,uia,&targets[index],menu,choice)?;
        need(owned(popup,pid) && unsafe { GetForegroundWindow() } == popup,"own menu not foreground before choice")?;
        invoke(&item)?;
        wait("menu failed to close or toolbar focus did not return after choice", || {
            Ok((unsafe { IsWindowVisible(popup) } == 0 && focused(uia,&targets[index])?).then_some(()))
        })?;
        let cutoff = qpc_time()?;
        println!("{label} menu closed; anchor focus returned cutoff={cutoff}");
        // Observe pixels before sending the next input, even if they do not match.
        let (first, stable) = sample(label,cutoff,color,width,false)?;
        println!("{label} first_target={first} stable_target={stable:?}");
        // Reopening reports the current choice via focus independently of the toolbar pixels.
        let (check, current) = menu_item(pid,uia,&targets[index],menu,choice)?;
        wait("chosen model value not confirmed by focus at reopen", || Ok(focused(uia,&current)?.then_some(())))?;
        println!("{label} current choice independently confirmed on reopen");
        need(owned(check,pid) && unsafe { PostMessageW(check,WM_CLOSE,0,0) } != 0,"close own verification menu")?;
        wait("verification menu did not close", || Ok((unsafe { IsWindowVisible(check) } == 0).then_some(())))?;
        need(stable != Some(false), "confirmed menu choice differs from stable toolbar swatches")?;
        if stable.is_none() { println!("{label} stability unverified; first_target={first}"); }
    }
    Ok(())
}

fn observe(pid: u32, uia: &IUIAutomation, model: &mpsc::Receiver<String>, values: bool) -> io::Result<()> {
    let (hwnd, root) = wait("no owned toolbar root", || root(pid, uia, "highlight-ink-buttons"))?;
    let targets = wait("toolbar controls unavailable", || targets(uia, &root, pid))?;
    let g = layout(hwnd, pid, &root, &targets)?;
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    need(unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL), &mut info) } != 0,
        "toolbar monitor unavailable")?;
    println!("owned pid={pid} toolbar={hwnd:p} WDA_NONE PMv2 {g:?} monitor={}x{}",
        info.rcMonitor.right-info.rcMonitor.left, info.rcMonitor.bottom-info.rcMonitor.top);
    let capture = Capture::start(hwnd).map_err(other)?;
    if values { return observe_values(pid,uia,hwnd,&root,&targets,&g,&capture); }
    let fresh = |after| wait("no new usable window-only WGC sample", || {
        need(layout(hwnd, pid, &root, &targets)? == g, "toolbar geometry changed during sampling")?;
        capture.patches(g.window, g.cells, after)
    });
    let (mut cutoff, initial) = fresh(qpc_time()?)?;
    need(initial.into_iter().all(|p| p.iter().any(|&v| v != 0)), "blank WGC samples")?;
    for (index, event) in [(0, "select-pen"), (1, "select-marker"), (0, "select-pen")] {
        need(model.try_recv().is_err(), "unexpected pre-command model event")?;
        let action: IUIAutomationInvokePattern = unsafe { targets[index].GetCurrentPattern(UIA_InvokePatternId).and_then(|p| p.cast()) }.map_err(other)?;
        let requested = qpc_time()?.max(cutoff);
        unsafe { action.Invoke() }.map_err(other)?;
        let expected_event = format!("event={event} marks=0 has_gesture=false first=none second=none");
        let accepted = wait("no command in owned process diagnostics", || match model.try_recv() {
            Ok(actual) if actual == expected_event => qpc_time().map(Some),
            Ok(_) => Err(io::Error::other("unexpected command/history")),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("owned process diagnostic stream closed")),
        })?;
        let mut previous = None;
        let mut stable = None;
        for _ in 0..8 {
            let (time, sample) = fresh(cutoff.max(requested).max(accepted))?;
            cutoff = time;
            let mut faces = [Face { bg: 0, lower: false, color: false, width: false }; 6];
            for (i, [l,t,r,b]) in g.cells.into_iter().enumerate() { faces[i] = face(&sample[i], r-l,b-t,g.dpi)?; }
            println!("{event} requested={requested} model_seen={accepted} sample={time} faces={faces:?}");
            // Stability is decided solely by consecutive RGB equality, never by expected control state.
            if previous.as_ref() == Some(&sample) { stable = Some(faces); break; }
            previous = Some(sample);
        }
        let theme = judge(stable.ok_or_else(|| io::Error::other("toolbar samples did not stabilize"))?, index)?;
        println!("{event}: stable verified, {theme}; independent {expected_event}");
    }
    Ok(())
}

fn probe_toolbar(pid: u32, host: HWND, model: &mpsc::Receiver<String>) -> io::Result<()> {
    let _dpi = physical_thread()?;
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.map_err(other)?;
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() }; } }
    let _apartment = Apartment;
    let uia: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.map_err(other)?;
    let (prefs, toggle) = settings(pid, host, &uia)?;
    let observed = (|| {
        toggle_to(&toggle, ToggleState_Off, ToggleState_On)?;
        println!("clean instance policy Off -> On confirmed");
        need(owned(prefs, pid) && unsafe { PostMessageW(prefs, WM_CLOSE, 0, 0) } != 0, "close owned Settings before markup")?;
        wait("Settings remained visible", || Ok((unsafe { IsWindowVisible(prefs) } == 0).then_some(())))?;
        need(owned(host, pid) && unsafe { PostMessageW(host, WM_HOTKEY, OPEN as usize, ((OPEN_KEY << 16) | OPEN_MODIFIERS) as isize) } != 0,
            "open markup through owned host")?;
        match std::env::var("HIGHLIGHT_TOOLBAR_PIXELS").as_deref() {
            Ok("622A8E36") => dimming::observe(pid, &uia),
            Ok("C53CF335") => palette::observe(pid, &uia, false),
            Ok("BEA03462") => palette::observe(pid, &uia, true),
            Ok("A79099A9") => widths::observe(pid, &uia),
            Ok("DC1A8C2C") => custom_color::observe(pid, &uia, custom_color::Probe::Focus),
            Ok("A72E134A") => custom_color::observe(pid, &uia, custom_color::Probe::Bottom),
            Ok("C086FFD6") => custom_color::observe(pid, &uia, custom_color::Probe::Profile),
            Ok("C086FFD6-FIELDS") => custom_color::observe(pid, &uia, custom_color::Probe::Fields),
            Ok("4CED8887") => hints::observe(pid, &uia),
            Ok("DA981DA8") => shapes::observe(pid, &uia),
            Ok("BBF8BD9E") => observe(pid, &uia, model, true),
            _ => observe(pid, &uia, model, false),
        }
    })();
    // observe has returned, so any WGC session is closed before reverting the setting.
    let restored = (|| {
        let (_, toggle) = if owned(prefs, pid) && unsafe { IsWindowVisible(prefs) } != 0 { (prefs, toggle) }
            else { settings(pid, host, &uia)? };
        let state = unsafe { toggle.CurrentToggleState() }.map_err(other)?;
        if state == ToggleState_On {
            toggle_to(&toggle, ToggleState_On, ToggleState_Off)?;
        } else {
            need(state == ToggleState_Off, "cannot restore indeterminate capture policy")?;
        }
        println!("owned policy Off verified after WGC closed");
        Ok::<_, io::Error>(())
    })();
    match (observed, restored) {
        (Err(a), Err(b)) => Err(io::Error::other(format!("{a}; restore failed: {b}"))),
        (result, restoration) => result.and(restoration),
    }
}

#[test]
#[ignore = "WGC of one authenticated owned toolbar from clean release; idle desktop only"]
fn release_toolbar_marks_in_memory() {
    assert!(matches!(std::env::var("HIGHLIGHT_TOOLBAR_PIXELS").as_deref(), Ok("95D8F052" | "BBF8BD9E" | "622A8E36" | "C53CF335" | "A79099A9" | "DC1A8C2C" | "A72E134A" | "C086FFD6" | "C086FFD6-FIELDS" | "4CED8887" | "DA981DA8" | "BEA03462")));
    let exe = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/target/release/build/highlight/b9153a70b33fe78f/out/highlight.exe"));
    let clean = || ["settings", "drafts"].into_iter().all(|p| std::fs::symlink_metadata(exe.parent().unwrap().join(p))
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
    assert!(clean());
    let mut existing = false;
    unsafe extern "system" fn check(hwnd: HWND, arg: LPARAM) -> i32 {
        if is_app_window(hwnd) { unsafe { *(arg as *mut bool) = true; } 0 } else { 1 }
    }
    let scanned = unsafe { EnumWindows(Some(check), (&mut existing as *mut bool) as LPARAM) };
    assert!(scanned != 0 && !existing, "existing Highlight instance or enumeration failure");
    let mut app = std::process::Command::new(exe).current_dir(exe.parent().unwrap())
        .env("HIGHLIGHT_MARKUP_DIAGNOSTICS", "1").stderr(Stdio::piped()).spawn().expect("launch owned clean release");
    let stderr = app.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if line.starts_with("event=") && tx.send(line).is_err() { break; }
        }
    });
    let result = wait("owned registered tray host not found", || Ok(registered_host(app.id())))
        .and_then(|host| probe_toolbar(app.id(), host, &rx));
    let closed = close(&mut app);
    if closed.is_err() && app.try_wait().is_ok_and(|s| s.is_none()) { let _ = app.kill(); let _ = app.wait(); }
    reader.join().unwrap();
    assert!(clean());
    closed.unwrap();
    result.unwrap();
}
