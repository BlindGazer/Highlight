//! Static pixel measurements of the owned shipping dimming popup at its saved default.
use super::*;

#[derive(Debug, PartialEq, Eq)]
struct Measures {
    border: [i32; 4],
    focus: [i32; 4],
    knob: [i32; 2],
    track: [i32; 2],
    text: [[i32; 2]; 2],
    dark: bool,
}

fn run_at(range: std::ops::Range<i32>, mut matches: impl FnMut(i32) -> bool) -> Option<[i32; 2]> {
    let hits = range.filter(|&i| matches(i)).collect::<Vec<_>>();
    let (&a, &b) = hits.first().zip(hits.last())?;
    (hits.len() as i32 == b-a+1).then_some([a,b+1])
}

fn measure(pixels: &[u32], w: i32, h: i32, dpi: u32) -> io::Result<Measures> {
    let scale = f64::from(dpi)/96.;
    let dip = |n: f64| (n*scale).round() as i32;
    need(dpi >= 96 && (w-dip(250.)).abs()<=1 && (h-dip(86.)).abs()<=1
        && pixels.len() == (w*h) as usize, "invalid dimming client extent")?;
    let at = |x,y| pixels[(y*w+x) as usize];
    let area = at(w/2,dip(8.));
    let (dark, edge, focus, muted, accent) = match area {
        0x2b2b2b => (true,0x494949,0xffffff,0xbababa,0x79bcff),
        0xffffff => (false,0xdbdbdb,0x111111,0x515151,0x005a9e),
        _ => return Err(io::Error::other(format!("unrecognized card fill #{area:06X}"))),
    };
    let band = |name, range: std::ops::Range<i32>, scan: &dyn Fn(i32)->u32, ink, background| {
        // A 1-DIP stroke at fractional DPI may not contain an exact RGB pixel.
        let result = run_at(range.clone(), |i| rgb_distance(scan(i),ink) < rgb_distance(scan(i),background));
        let mut colors = range.map(scan).collect::<Vec<_>>();
        colors.sort_unstable();
        colors.dedup();
        println!("{name}: {result:?}; RGB={colors:06X?}");
        result.ok_or_else(||io::Error::other(format!("{name}: missing or split straight pixel band")))
    };
    let border = [band("card left",0..dip(4.), &|x| at(x,h/2),edge,area)?[1],
        band("card top",0..dip(4.), &|y| at(w/2,y),edge,area)?[1],
        band("card right",w-dip(4.)..w,&|x|at(x,h/2),edge,area)?[0],
        band("card bottom",h-dip(4.)..h,&|y|at(w/2,y),edge,area)?[0]];
    // The unfilled rail is well to the right of the default 14% knob.
    let rail = band("unfilled rail",dip(49.)..dip(66.),&|y|at(dip(168.),y),muted,area)?;
    // Use a row above the measured rail so its filled part cannot masquerade as the knob.
    let chroma = |rgb: u32| ((rgb & 255) as i32) - (((rgb >> 16) & 255) as i32);
    let needle = run_at(dip(39.)..dip(112.),|x| chroma(at(x,rail[0]-1)) > chroma(accent)/2)
        .ok_or_else(||io::Error::other("knob accent is missing or split"))?;
    println!("knob accent interval: {needle:?}");
    // Scan four straight sections clear of the rounded corners and controls.
    let fy = dip(58.);
    let fx = dip(125.);
    let frame = [band("focus left",dip(6.)..dip(25.),&|x|at(x,fy),focus,area)?[0],
        band("focus top",dip(33.)..dip(48.),&|y|at(fx,y),focus,area)?[0],
        band("focus right",w-dip(25.)..w-dip(6.),&|x|at(x,fy),focus,area)?[1],
        band("focus bottom",dip(67.)..dip(80.),&|y|at(fx,y),focus,area)?[1]];
    let knob_x = (needle[0]+needle[1])/2;
    let outline = (dip(43.)..dip(72.)).filter(|&y| at(knob_x,y)==muted).collect::<Vec<_>>();
    let (&top,&bottom) = outline.first().zip(outline.last())
        .ok_or_else(||io::Error::other("missing knob rim"))?;
    need(top < rail[0] && bottom >= rail[1] && at(knob_x,dip(57.))==accent,"rim not distinct from track")?;
    let glyphs = |left,right| -> io::Result<[i32;2]> {
        let mut ys = (dip(9.)..dip(37.)).filter(|&y| (left..right).any(|x| rgb_distance(at(x,y),area)>45));
        let first = ys.next().ok_or_else(||io::Error::other("missing text pixels"))?;
        Ok([first,ys.last().unwrap_or(first)+1])
    };
    Ok(Measures { border, focus: frame, knob: [top,bottom+1], track: rail,
        text: [glyphs(dip(9.),w/2)?,glyphs(w/2,w-dip(9.))?], dark })
}

fn check(m: &Measures, dpi: u32) -> io::Result<()> {
    let scale = f64::from(dpi)/96.;
    let near = |px: i32,dip: f64| (f64::from(px)-dip*scale).abs()<=2.;
    let [l,t,r,b] = m.border;
    let [fl,ft,fr,fb] = m.focus;
    need([fl-l,r-fr,b-fb].into_iter().all(|v|near(v,12.)) && near(fb-ft,32.),"focus not fully inset by r3 margins")?;
    need(near(m.knob[1]-m.knob[0],22.) && near(b-m.knob[1],17.),"wrong knob diameter or bottom margin")?;
    need(near(m.track[1]-m.track[0],4.),"wrong track thickness")?;
    need(m.text.into_iter().all(|[a,z]|t<a && z<m.knob[0]),"text clipped or touches the knob")
}

#[test]
fn dimming_pixels_distinguish_clipped_or_shifted_focus() {
    let (w,h) = (250,86);
    let mut p = vec![0x2b2b2b; (w*h) as usize];
    let mut paint = |l,t,r,b,color| { for y in t..b { for x in l..r { p[(y*w+x) as usize] = color; } } };
    paint(0,0,w,1,0x494949); paint(0,85,w,86,0x494949);
    paint(0,0,1,h,0x494949); paint(249,0,250,h,0x494949);
    paint(13,41,237,43,0xffffff); paint(13,71,237,73,0xffffff);
    paint(13,41,15,73,0xffffff); paint(235,41,237,73,0xffffff);
    paint(29,55,221,59,0xbababa); paint(68,51,79,63,0x79bcff);
    paint(70,46,77,47,0xbababa); paint(70,67,77,68,0xbababa);
    paint(13,18,38,27,0xf5f5f5); paint(218,18,237,27,0xf5f5f5);
    assert!(check(&measure(&p,w,h,96).unwrap(),96).is_ok());
    let mut moved = p.clone();
    for y in 41..73 { for x in 13..15 { moved[(y*w+x) as usize] = 0x2b2b2b; }
        for x in 18..20 { moved[(y*w+x) as usize] = 0xffffff; } }
    assert!(check(&measure(&moved,w,h,96).unwrap(),96).is_err());
    for x in 13..237 { for y in 71..73 { p[(y*w+x) as usize] = 0x2b2b2b; } }
    assert!(measure(&p,w,h,96).is_err());
}

pub(super) fn observe(pid: u32, uia: &IUIAutomation) -> io::Result<()> {
    let (panel, root_el) = wait("no owned toolbar root", || root(pid,uia,"highlight-ink-buttons"))?;
    let dim = wait("no unique Dimming button", || {
        let children = unsafe { root_el.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?) }.map_err(other)?;
        let mut dim = None;
        for i in 0..unsafe { children.Length() }.map_err(other)? {
            let el = unsafe { children.GetElement(i) }.map_err(other)?;
            if unsafe { el.CurrentProcessId() }.map_err(other)? != pid as i32 { continue; }
            if ["Затемнение","Dimming"].contains(&unsafe { el.CurrentName() }.map_err(other)?.to_string().as_str()) {
                need(dim.replace(el).is_none(),"ambiguous Dimming button")?;
            }
        }
        Ok(dim)
    })?;
    let visible = || windows_of(pid).into_iter().filter(|&h| unsafe { IsWindowVisible(h) } != 0).collect::<Vec<_>>();
    let row = geometry(panel,pid,&dim)?;
    let [cl,ct,cr,cb] = row.client;
    let [l,t,r,b] = row.row;
    need(r>l && b>t && l>=cl && r<=cr && t>=ct && b<=cb,"Dimming anchor not fully visible")?;
    let mut work = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32,..Default::default() };
    need(unsafe { GetMonitorInfoW(MonitorFromWindow(panel,MONITOR_DEFAULTTONULL),&mut work) } != 0,"cannot identify toolbar work area")?;
    let before = visible();
    need(before.contains(&panel),"toolbar hidden before Invoke")?;
    let same_set = |a: &[HWND], b: &[HWND]| a.len() == b.len() && a.iter().all(|h| b.contains(h));
    let open = || {
        need(same_set(&visible(), &before), "owned windows changed before Invoke")?;
        invoke(&dim)?;
        wait("no uniquely linked active Dimming popup", || {
            let after = visible();
            let new = after.iter().copied().filter(|h| !before.contains(h)).collect::<Vec<_>>();
            need(new.len() <= 1 && before.iter().all(|h| after.contains(h)), "ambiguous change to owned windows")?;
            Ok(new.first().copied().filter(|&hwnd| unsafe { GetForegroundWindow() == hwnd }))
        })
    };
    let verify = |hwnd| -> io::Result<Geometry> {
        let mut expected = before.clone();
        expected.push(hwnd);
        need(owned(hwnd,pid) && unsafe { GetForegroundWindow() }==hwnd && same_set(&visible(), &expected),"Dimming source lost its identity")?;
        need(geometry(panel,pid,&dim)? == row, "toolbar or anchor moved")?;
        // Dimming has no distinct UIA root. Use its HWND for client/DWM/affinity and the verified button only for anchor bounds.
        let g = geometry(hwnd,pid,&dim)?;
        need(g.row==row.row && g.dpi==row.dpi,"anchor or scale changed")?;
        let [x,y,z,v] = g.client;
        let [a,c,d,e] = g.window;
        let dip = |n: i32| (f64::from(n)*f64::from(g.dpi)/96.).round() as i32;
        let area = work.rcWork;
        need(a<=x && c<=y && z<=d && v<=e && x>=area.left && y>=area.top && z<=area.right && v<=area.bottom
            && z-x==dip(250) && v-y==dip(86) && ((x+z)-(l+r)).abs()<=2
            && ((y-cb-dip(6)).abs()<=1 || (ct-v-dip(6)).abs()<=1),"Dimming client cannot be mapped to the button and DWM")?;
        Ok(g)
    };
    let close_card = |hwnd| {
        need(owned(hwnd,pid) && unsafe { GetForegroundWindow() == hwnd && PostMessageW(hwnd,WM_CLOSE,0,0) != 0 },"could not close identified Dimming")?;
        wait("initial windows or Dimming button focus did not return", || {
            Ok((same_set(&visible(), &before) && focused(uia, &dim)?).then_some(()))
        })?;
        need(geometry(panel,pid,&dim)? == row, "toolbar or anchor moved on return")
    };
    let first = open()?;
    let g = verify(first)?;
    println!("identity only, no capture: pid={pid} before={} new={first:p} foreground=true WDA_NONE {g:?}", before.len());
    close_card(first)?;
    println!("identity only: original visible set and Dimming button focus restored");

    let hwnd = open()?;
    let g = verify(hwnd)?;
    let observed = (|| {
        let [x,y,z,v] = g.client;
        let [a,c,_,_] = g.window;
        println!("owned pid={pid} added=1 before={} hwnd={hwnd:p} reopened=true foreground=true WDA_NONE PMv2 {g:?} display={}x{}",
            before.len(),work.rcMonitor.right-work.rcMonitor.left,work.rcMonitor.bottom-work.rcMonitor.top);
        let cutoff = qpc_time()?;
        let capture = Capture::start(hwnd).map_err(other)?;
        let (time,[p]) = wait("no fresh Dimming frame", || {
            need(verify(hwnd)?==g,"Dimming source geometry changed")?;
            capture.patches(g.window,[[x-a,y-c,z-a,v-c]],cutoff)
        })?;
        let m = measure(&p,z-x,v-y,g.dpi)?;
        println!("dimming cutoff={cutoff} sample={time} client-relative {m:?}");
        check(&m,g.dpi)
    })();
    // The capture above has dropped before we close this owned popup.
    let dismissed = close_card(hwnd);
    match (observed,dismissed) {
        (Err(a),Err(b))=>Err(io::Error::other(format!("{a}; close: {b}"))),
        (result,close)=>result.and(close),
    }
}
