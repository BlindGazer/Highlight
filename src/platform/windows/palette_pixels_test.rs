//! Static window-only measurements of P0 on the unchanged release executable.
use super::*;

const NAMES: [[&str; 2]; 6] = [
    ["Автоматический", "Automatic"], ["Красный", "Red"], ["Янтарный", "Amber"],
    ["Зелёный", "Green"], ["Синий", "Blue"], ["Свой цвет…", "Custom color…"],
];
type Bounds = [i32; 4];

fn near(px: i32, dip: f64, dpi: u32) -> bool {
    (f64::from(px) - dip*f64::from(dpi)/96.).abs() <= 2.
}

fn band(range: std::ops::Range<i32>, pred: impl Fn(i32) -> bool) -> io::Result<[i32; 2]> {
    let hits: Vec<_> = range.filter(|&n| pred(n)).collect();
    let (&a,&b) = hits.first().zip(hits.last()).ok_or_else(||io::Error::other("missing visible band"))?;
    need(hits.len() as i32 == b-a+1, "split visible band")?;
    Ok([a,b+1])
}

fn segment(p: &[u32], w: i32, cell: Bounds, rgb: u32, dpi: u32) -> io::Result<Bounds> {
    let [l,t,r,b] = cell;
    let (cx,cy) = ((l+r)/2,(t+b)/2);
    let px = |n| panel::scale(n,dpi);
    let at = |x,y| p[(y*w+x) as usize];
    // The border is a translucent neutral darkening of the fill. Sample away
    // from rounded corners, the center checkmark, and the enclosing focus tile.
    let colors = [80,85,90,95,100].map(|k| [16,8,0].iter().fold(0,|out,s| out | (((rgb>>s)&255)*k/100)<<s));
    let is_chip = |p| colors.iter().any(|&c| rgb_distance(p,c) <= 7);
    let count = |a,b,c| usize::from(a) + usize::from(b) + usize::from(c) >= 2;
    let strips = [-px(5),0,px(5)];
    let contains_fill = strips.into_iter().flat_map(|dy| strips.map(|dx| at(cx+dx,cy+dy)))
        .filter(|&p| p == rgb).count();
    need(contains_fill >= 4,"chip does not contain the expected fill")?;
    let [a,z] = band(cx-px(13)..cx+px(13)+1, |x| {
        let [u,v,s] = strips.map(|dy| is_chip(at(x,cy+dy)));
        count(u,v,s)
    })?;
    let [top,bot] = band(cy-px(13)..cy+px(13)+1, |y| {
        let [u,v,s] = strips.map(|dx| is_chip(at(cx+dx,y)));
        count(u,v,s)
    })?;
    Ok([a,top,z,bot])
}

fn chip(p: &[u32], w: i32, cell: Bounds, rgb: u32, dpi: u32) -> io::Result<Bounds> {
    let bounds = segment(p,w,cell,rgb,dpi)?;
    let [l,t,r,b] = bounds;
    need(near(r-l,20.,dpi) && near(b-t,20.,dpi), &format!("wrong chip extent #{rgb:06X} at {bounds:?}"))?;
    Ok(bounds)
}

#[test]
fn palette_pixels_reject_missing_and_clipped_blue() {
    let (w,h) = (202,89);
    let cell = [161,9,193,41];
    let mut p = vec![0x2b2b2b; (w*h) as usize];
    assert!(chip(&p,w,cell,0x2469bf,96).is_err());
    for y in 15..35 { for x in 167..187 { p[(y*w+x) as usize] =
        if x==167 || x==186 || y==15 || y==34 { 0x1c5498 } else { 0x2469bf }; } }
    assert_eq!(chip(&p,w,cell,0x2469bf,96).unwrap(),[167,15,187,35]);
    for y in 15..35 { for x in 182..187 { p[(y*w+x) as usize] = 0x2b2b2b; } }
    assert!(chip(&p,w,cell,0x2469bf,96).is_err());
}

fn divider(swatch_bottom: i32, row_top: i32, dpi: u32, visible: impl Fn(i32) -> bool) -> io::Result<[i32; 2]> {
    let line = band(swatch_bottom..row_top+panel::scale(3,dpi),visible)?;
    need(near(line[0]-swatch_bottom,5.,dpi) && near(line[1]-line[0],1.,dpi)
        && (line[0]-row_top).abs()<=1, &format!("detached or misplaced divider: swatches end={swatch_bottom}, line={line:?}, row top={row_top}"))?;
    Ok(line)
}

#[test]
fn palette_divider_rejects_detached_line() {
    assert_eq!(divider(41,46,96,|y|y==46).unwrap(),[46,47]);
    assert!(divider(41,48,96,|y|y==44).is_err());
    assert!(divider(41,46,96,|_|false).is_err());
}

fn measure(p: &[u32], w: i32, h: i32, cells: [Bounds; 6], dpi: u32) -> io::Result<()> {
    let px = |n| panel::scale(n,dpi);
    need(p.len() == (w*h) as usize, "incomplete palette client raster")?;
    let at = |x,y| p[(y*w+x) as usize];
    let bg = at(w/2,px(5));
    let (edge,auto) = match bg {
        0x2b2b2b => (0x494949,0xe6e6e6),
        0xffffff => (0xdbdbdb,0x393939),
        _ => return Err(io::Error::other(format!("unknown palette surface #{bg:06X}"))),
    };
    let is_edge = |c| rgb_distance(c,edge) < rgb_distance(c,bg);
    let left = band(0..px(4), |x| is_edge(at(x,h/2))).map_err(|e| io::Error::other(format!("left card edge: {e}")))?[1];
    let right = band(w-px(4)..w, |x| is_edge(at(x,h/2))).map_err(|e| io::Error::other(format!("right card edge: {e}")))?[0];
    let [_,row_top,_,row_bottom] = cells[5];
    let swatch_bottom = cells[4][3];
    let columns = [w/3,w/2,w*2/3];
    let line = divider(swatch_bottom,row_top,dpi, |y| {
        columns.into_iter().all(|x| is_edge(at(x,y)))
    }).map_err(|e| io::Error::other(format!("divider at row top {row_top}, cells {cells:?}: {e}; center RGB {:06X?}",
        (swatch_bottom..row_top+px(3)).map(|y| at(w/2,y)).collect::<Vec<_>>())))?;
    println!("surface #{bg:06X}; inner sides [{left},{right}); targets {cells:?}; divider {line:?}; gap before={} px, line start minus row top={} px",
        line[0]-swatch_bottom,line[0]-row_top);
    let mut chips = [[0;4]; 5];
    let rgbs = [auto,0xca3538,0xd68b04,0x278345,0x2469bf];
    for i in 0..5 {
        chips[i] = chip(p,w,cells[i],rgbs[i],dpi)?;
        println!("chip {i} #{:06X} {:?}",rgbs[i],chips[i]);
    }
    // Ink bounds are only those of the visible glyph pixels; this is not OCR.
    let mut glyphs = Vec::<(i32,i32)>::new();
    let [row_left,_,row_right,_] = cells[5];
    for y in row_top+px(3)..row_bottom-px(3) {
        for x in row_left+px(34)..row_right-px(2) {
            if rgb_distance(at(x,y),bg)>60 { glyphs.push((x,y)); }
        }
    }
    let glyph_bounds = glyphs.first().map(|_| [glyphs.iter().map(|v| v.0).min().unwrap(),glyphs.iter().map(|v| v.1).min().unwrap(),
        glyphs.iter().map(|v| v.0).max().unwrap()+1,glyphs.iter().map(|v| v.1).max().unwrap()+1]);
    println!("right margin to target={} px; right gap to blue outer edge={} px; visible custom text bounds {glyph_bounds:?}",
        right-cells[4][2],right-chips[4][2]);
    need(near(right-cells[4][2],8.,dpi),"right target does not have the intended 8-DIP field")?;
    need(glyph_bounds.is_some(), "custom text pixels not found")
}

fn menu_cells(pid: u32, uia: &IUIAutomation, menu: &IUIAutomationElement, lang: usize)
    -> io::Result<Option<[(IUIAutomationElement, Bounds); 6]>> {
    unsafe {
        let all = menu.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut cells = [const { None }; 6];
        for i in 0..all.Length().map_err(other)? {
            let el = all.GetElement(i).map_err(other)?;
            if el.CurrentControlType().map_err(other)? != UIA_MenuItemControlTypeId { continue; }
            need(el.CurrentProcessId().map_err(other)? == pid as i32,"foreign palette menu item")?;
            need(el.CurrentIsEnabled().map_err(other)?.as_bool(),"disabled palette item")?;
            let name = el.CurrentName().map_err(other)?.to_string();
            let index = NAMES.iter().position(|labels| labels[lang] == name)
                .ok_or_else(||io::Error::other(format!("unexpected palette choice {name}")))?;
            let b = el.CurrentBoundingRectangle().map_err(other)?;
            if b.right <= b.left || b.bottom <= b.top { return Ok(None); }
            need(cells[index].replace((el,[b.left,b.top,b.right,b.bottom])).is_none(),"duplicate palette child")?;
        }
        Ok(cells.into_iter().collect::<Option<Vec<_>>>().and_then(|v| v.try_into().ok()))
    }
}

#[derive(Clone, Copy, Debug)]
struct Mark {
    ink: usize,
    accent: [bool; 4],
    focus: [bool; 4],
}

fn check_marks(marks: [Mark; 5], selected: usize, focused: usize) -> io::Result<()> {
    for (i, m) in marks.into_iter().enumerate() {
        let line = i == focused;
        let accent = i == selected && !line;
        need((m.ink >= 6) == (i == selected) && m.focus == [line; 4]
            && (!accent || m.accent == [true; 4]) && (i == selected || m.accent == [false; 4]),
            &format!("palette selection={selected} focus={focused} row={i}: {m:?}"))?;
    }
    Ok(())
}

#[test]
fn palette_marks_reject_focus_selection_alias_and_stale_selection() {
    let make = |s, f| std::array::from_fn(|i| Mark {
        ink: if i == s { 20 } else { 0 }, accent: [i == s && i != f; 4], focus: [i == f; 4],
    });
    assert!(check_marks(make(1, 1), 1, 1).is_ok());
    assert!(check_marks(make(1, 4), 1, 4).is_ok());
    assert!(check_marks(make(4, 4), 4, 4).is_ok());
    assert!(check_marks(make(4, 4), 1, 4).is_err());
    let mut missing = make(1, 4);
    missing[1].accent = [false; 4];
    assert!(check_marks(missing, 1, 4).is_err());
    let mut stale = make(4, 4);
    stale[1].ink = 20;
    assert!(check_marks(stale, 4, 4).is_err());
}

fn measure_marks(p: &[u32], w: i32, h: i32, cells: [Bounds; 6], dpi: u32, s: usize, f: usize) -> io::Result<()> {
    let px = |n| panel::scale(n, dpi);
    need(p.len() == (w*h) as usize, "incomplete palette client raster")?;
    let at = |x,y| p[(y*w+x) as usize];
    let surface = at(w/2,px(5));
    let (focus,accent,auto,auto_ink) = match surface {
        0x2b2b2b => (0xffffff,0x79bcff,0xe6e6e6,0x111111),
        0xffffff => (0x111111,0x005a9e,0x393939,0xffffff),
        _ => return Err(io::Error::other(format!("unrecognized palette surface #{surface:06X}"))),
    };
    let mut result = Vec::new();
    for (i, [l,t,r,b]) in cells[..5].iter().copied().enumerate() {
        let rgb = [auto,0xca3538,0xd68b04,0x278345,0x2469bf][i];
        let cell = [l,t,r,b];
        let [cl,ct,cr,cb] = chip(p,w,cell,rgb,dpi)?;
        let text = [auto_ink,0xffffff,0x111111,0xffffff,0xffffff][i];
        // Leave a 2 DIP inset from the 20 DIP chip's edges: never count its border.
        let ink = (ct+px(2)..cb-px(2)).flat_map(|y| (cl+px(2)..cr-px(2)).map(move |x|(x,y)))
            .filter(|&(x,y)| rgb_distance(at(x,y),text) < rgb_distance(at(x,y),rgb)).count();
        let (cx,cy) = ((l+r)/2,(t+b)/2);
        let beyond = px(3);
        let inset = px(4);
        need(l>=beyond && t>=beyond && r+beyond<=w && b+beyond<=h
            && l+inset<cl && r-inset>cr && t+inset<ct && b-inset>cb,"palette stroke bands not separated from chip")?;
        let bands = |tone| {
            let is = |x,y| rgb_distance(at(x,y),tone)<=22;
            [(l-beyond..l+inset).any(|x|is(x,cy)),(r-inset..r+beyond).any(|x|is(x,cy)),
             (t-beyond..t+inset).any(|y|is(cx,y)),(b-inset..b+beyond).any(|y|is(cx,y))]
        };
        let m = Mark { ink, accent: bands(accent), focus: bands(focus) };
        println!("palette target {i} bounds={cell:?} chip={:?} surface=#{surface:06X} {m:?}", [cl,ct,cr,cb]);
        result.push(m);
    }
    check_marks(result.try_into().unwrap(), s, f)
}

pub(super) fn observe(pid: u32, uia: &IUIAutomation, selection: bool) -> io::Result<()> {
    let (panel, root_el) = wait("no owned toolbar root",|| root(pid,uia,"highlight-ink-buttons"))?;
    let targets = wait("full toolbar cells not ready",|| targets(uia,&root_el,pid))?;
    let anchor = &targets[4];
    let anchor_name = unsafe { anchor.CurrentName() }.map_err(other)?.to_string();
    let lang = usize::from(anchor_name == "Color");
    need(anchor_name == LABELS[4][lang],"unexpected Color anchor name")?;
    let menu_name = ["Палитра","Color palette"][lang];
    let visible = || windows_of(pid).into_iter().filter(|&h| unsafe { IsWindowVisible(h) } != 0).collect::<Vec<_>>();
    let same = |a: &[HWND],b: &[HWND]| a.len()==b.len() && a.iter().all(|h| b.contains(h));
    let before = visible();
    let row = geometry(panel,pid,anchor)?;
    let [l,t,r,b] = row.row;
    let [cl,ct,cr,cb] = row.client;
    need(before.contains(&panel) && l>=cl && r<=cr && t>=ct && b<=cb && l<r && t<b
        && root(pid,uia,"highlight-ink-menu")?.is_none(),"palette baseline is not closed or anchor is clipped")?;
    for opening in 0..if selection { 3 } else { 1 } {
    need(root(pid,uia,"highlight-ink-menu")?.is_none(),"palette is not closed before opening")?;
    invoke(anchor)?;
    let (hwnd, menu, g, opening_cells) = wait("no fully identified active P0 palette", || {
        let live = visible();
        let new: Vec<_> = live.iter().copied().filter(|h| !before.contains(h)).collect();
        need(new.len()<=1 && before.iter().all(|h| live.contains(h)),"ambiguous own window delta")?;
        let Some(&h) = new.first() else { return Ok(None); };
        let Some((candidate,menu)) = root(pid,uia,"highlight-ink-menu")? else { return Ok(None); };
        need(h==candidate,"own menu root not linked to new HWND")?;
        if unsafe { GetForegroundWindow() } != h { return Ok(None); }
        need(unsafe { menu.CurrentName() }.map_err(other)?.to_string()==menu_name,"new menu is not the palette")?;
        let Some(cells)=menu_cells(pid,uia,&menu,lang)? else { return Ok(None); };
        Ok(Some((h,menu.clone(),geometry(h,pid,&menu)?,cells)))
    })?;
    let mut expected = before.clone();
    expected.push(hwnd);
    let identity = || -> io::Result<()> {
        need(same(&visible(),&expected) && unsafe { GetForegroundWindow() } == hwnd
            && geometry(hwnd,pid,&menu)? == g && geometry(panel,pid,anchor)? == row,
            "palette identity or window geometry changed")
    };
    let observed = (|| {
        println!("opening UIA targets (screen): {:?}", opening_cells.map(|(_, b)| b));
        // Allow the normal entrance and its final scroll/layout callback to finish;
        // do not wait for the target dimensions or filter frames by expected pixels.
        let settle_after = Instant::now() + Duration::from_millis(220);
        let items = wait("palette targets absent after entrance", || {
            identity()?;
            if Instant::now() < settle_after { return Ok(None); }
            menu_cells(pid,uia,&menu,lang)
        })?;
        let verified = || -> io::Result<()> {
            identity()?;
            let current = menu_cells(pid,uia,&menu,lang)?.ok_or_else(|| io::Error::other("palette targets disappeared"))?;
            for ((old, bounds), (new, current_bounds)) in items.iter().zip(current) {
                need(*bounds == current_bounds && unsafe { uia.CompareElements(old,&new) }.map_err(other)?.as_bool(),
                    "palette target identity or geometry changed")?;
            }
            Ok(())
        };
        let [x,y,z,v] = g.client;
        let [a,c,d,e] = g.window;
        let (w,h) = (z-x,v-y);
        let dpi = g.dpi;
        let near = |p,n| near(p,n,dpi);
        need(dpi>=96 && dpi==row.dpi && near(w,202.) && near(h,89.)
            && (x+z-l-r).abs()<=2 && (near(y-cb,6.) || near(ct-v,6.))
            && x>=a && y>=c && z<=d && v<=e,"palette client cannot be mapped to its anchor and DWM")?;
        let cells = std::array::from_fn(|i| {
            let [l,t,r,b] = items[i].1;
            [l-x,t-y,r-x,b-y]
        });
        need(cells.iter().all(|&[l,t,r,b]| l>=0 && t>=0 && r<=w && b<=h && l<r && t<b)
            && cells[..5].iter().all(|&[l,t,r,b]| near(r-l,32.) && near(b-t,32.) && t==cells[0][1])
            && cells[..5].windows(2).all(|v| near(v[1][0]-v[0][2],6.)) && cells[5][1]>cells[4][3],
            &format!("palette targets differ from ordinary layout: {cells:?}"))?;
        verified()?;
        let mut display = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32,..Default::default() };
        need(unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd,MONITOR_DEFAULTTONULL),&mut display) }!=0,"unknown palette monitor")?;
        println!("palette pid={pid} hwnd={hwnd:p} before={} locale={lang} WDA_NONE {g:?} display={}x{}",
            before.len(),display.rcMonitor.right-display.rcMonitor.left,display.rcMonitor.bottom-display.rcMonitor.top);
        let sample = |state: Option<(usize,usize)>| -> io::Result<()> {
            let verify_focus = || -> io::Result<()> {
                verified()?;
                if let Some((_, f)) = state {
                    need(focused(uia,&items[f].0)?,"palette lost the intended logical focus")?;
                }
                Ok(())
            };
            verify_focus()?;
            let cutoff = qpc_time()?;
            let capture = Capture::start(hwnd).map_err(other)?;
            let (time,[p]) = wait("no fresh palette sample",|| {
                verify_focus()?;
                capture.patches(g.window,[[x-a,y-c,z-a,v-c]],cutoff)
            })?;
            drop(capture);
            verify_focus()?;
            println!("palette state={state:?} cutoff={cutoff} sample={time}");
            match state {
                Some((s,f)) => measure_marks(&p,w,h,cells,dpi,s,f),
                None => measure(&p,w,h,cells,dpi),
            }
        };
        let choice = if !selection { sample(None)?; None } else {
            match opening {
                0 => Some(1),
                1 => {
                    sample(Some((1,1)))?;
                    verified()?;
                    unsafe { items[4].0.SetFocus() }.map_err(other)?;
                    wait("palette focus did not move to Blue", || {
                        verified()?;
                        Ok(focused(uia,&items[4].0)?.then_some(()))
                    })?;
                    sample(Some((1,4)))?;
                    Some(4)
                }
                _ => { sample(Some((4,4)))?; None }
            }
        };
        if let Some(i) = choice {
            verified()?;
            invoke(&items[i].0)?;
        }
        Ok::<_, io::Error>(choice)
    })();
    let closed = (|| {
        if !matches!(observed, Ok(Some(_))) && owned(hwnd,pid) && unsafe { IsWindowVisible(hwnd) }!=0 {
            need(unsafe { PostMessageW(hwnd,WM_CLOSE,0,0) }!=0,"cannot close identified palette")?;
        }
        wait("palette did not close and restore baseline/focus",|| {
            Ok((same(&visible(),&before) && focused(uia,anchor)?).then_some(()))
        })?;
        println!("palette closed after WGC; baseline and Color focus restored");
        Ok(())
    })();
    if let Err(err) = &closed { eprintln!("palette cleanup: {err}"); }
    observed.and(closed)?;
    }
    Ok(())
}
