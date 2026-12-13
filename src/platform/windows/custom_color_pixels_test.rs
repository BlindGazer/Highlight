//! P9: authenticate the replacement menu before taking any window samples.
use super::*;

type Bounds = [i32; 4];
const LABELS_P9: [[&str; 2]; 2] = [
    ["Выбрать RGB…", "Choose RGB…"], ["Пипетка с экрана", "Screen eyedropper"],
];

fn near(px: i32, dip: f64, dpi: u32) -> bool {
    (f64::from(px) - dip * f64::from(dpi) / 96.).abs() <= 2.
}

fn check_layout(w: i32, h: i32, rows: [Bounds; 2], dpi: u32) -> io::Result<()> {
    need(near(w, 218., dpi) && near(h, 78., dpi)
        && rows.iter().all(|&[l,t,r,b]| l >= 0 && r <= w && t >= 0 && b <= h
            && near(l, 5., dpi) && near(w-r, 5., dpi) && near(b-t, 34., dpi))
        && near(rows[0][1], 5., dpi)
        // The client and the two target edges are quantized separately:
        // retain the strict height and seam checks, with one extra pixel at the far edge.
        && (f64::from(h-rows[1][3])-5.*f64::from(dpi)/96.).abs() <= 3.
        && (rows[1][1]-rows[0][3]).abs() <= 1,
        &format!("P9 client {w}×{h}, targets {rows:?} differ from contiguous 34-DIP rows and nominal outer margins"))
}

#[test]
fn p9_rejects_excess_gap_and_trailing_band() {
    let rows = |top2| [[5,5,213,39], [5,top2,213,top2+34]];
    assert!(check_layout(218,78,rows(39),96).is_ok());
    assert!(check_layout(218,82,rows(43),96).is_err());
    assert!(check_layout(218,82,rows(39),96).is_err());
}

fn commands<const N: usize>(pid: u32, uia: &IUIAutomation, root: &IUIAutomationElement,
    lang: usize, names: [[&str;2];N]) -> io::Result<Option<[IUIAutomationElement;N]>> {
    unsafe {
        let all = root.FindAll(TreeScope_Children, &uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut found = [const { None }; N];
        for i in 0..all.Length().map_err(other)? {
            let el = all.GetElement(i).map_err(other)?;
            if el.CurrentControlType().map_err(other)? != UIA_MenuItemControlTypeId { continue; }
            let name = el.CurrentName().map_err(other)?.to_string();
            let slot = names.iter().position(|n| n[lang] == name)
                .ok_or_else(|| io::Error::other(format!("unexpected child menu command {name}")))?;
            need(el.CurrentProcessId().map_err(other)? == pid as i32
                && el.CurrentIsEnabled().map_err(other)?.as_bool(), "foreign or disabled menu command")?;
            need(found[slot].replace(el).is_none(), "duplicate menu command")?;
        }
        Ok(found.into_iter().collect::<Option<Vec<_>>>().and_then(|v| v.try_into().ok()))
    }
}

fn raster(p: &[u32], w: i32, h: i32, rows: [Bounds;2], focus: usize, dpi: u32) -> io::Result<()> {
    check_layout(w,h,rows,dpi)?;
    need(p.len() == (w*h) as usize,"wrong P9 raster size")?;
    let at = |x,y| p[(y*w+x) as usize];
    let px = |n| panel::scale(n,dpi);
    let surface = at(w/2,px(3));
    let (outline, ink) = match surface {
        0x2b2b2b => (0xffffff, 0xf5f5f5),
        0xffffff => (0x111111, 0x1b1b1b),
        _ => return Err(io::Error::other(format!("unrecognized P9 surface #{surface:06X}"))),
    };
    for (i,[l,t,r,b]) in rows.into_iter().enumerate() {
        let is_focus = |x,y| rgb_distance(at(x,y),outline)<=8;
        let (cy, x) = ((t+b)/2, r-px(14));
        let d=px(3);
        let sides=[(l..l+d).any(|x|is_focus(x,cy)), (r-d..r).any(|x|is_focus(x,cy)),
            (t..t+d).any(|y|is_focus(x,y)), (b-d..b).any(|y|is_focus(x,y))];
        // Presence only: count contrasting ink in the glyph slot, not label or outline.
        let mut glyph_ink = 0;
        for y in t+px(6)..b-px(6) {
            for x in l+px(8)..l+px(31) {
                let c = at(x,y);
                glyph_ink += usize::from(rgb_distance(c,ink) < rgb_distance(c,surface));
            }
        }
        println!("P9 focus={focus} row={i} sides={sides:?} glyph ink pixels={glyph_ink}");
        need(sides == [i == focus;4] && glyph_ink >= (px(4)*px(4)) as usize,
            "P9 raster lacks the expected focus sections or icon-slot ink")?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bottom { focus: [i32; 2], border: [i32; 2] }

fn measure_bottom(p: &[u32], w: i32, h: i32, dpi: u32) -> io::Result<Bottom> {
    need(w >= 30 && h >= 30 && p.len() == (w*h) as usize,"invalid P9 client patch")?;
    let at = |x,y| p[(y*w+x) as usize];
    let x = 3*w/4;
    let surface = at(x,panel::scale(3,dpi));
    let (outline, border) = match surface {
        0x2b2b2b => (0xffffff,0x494949),
        0xffffff => (0x111111,0xdbdbdb),
        _ => return Err(io::Error::other(format!("unknown P9 surface #{surface:06X}"))),
    };
    // Search a straight, text-free interior band of the client, not the UIA row.
    // Compare the center and outer runs to reject a stray bright pixel or corner.
    let scan = |x| -> io::Result<Bottom> {
        let span = |from, to, tone| -> io::Result<[i32;2]> {
            let hits = (from..to).filter(|&y| {
                let c = at(x,y);
                // A half-contrast edge includes a mostly covered pixel, not
                // only the solid color core of an antialiased line.
                rgb_distance(c,tone) < rgb_distance(c,surface)
            }).collect::<Vec<_>>();
            let (&a,&b) = hits.first().zip(hits.last()).ok_or_else(||io::Error::other(format!("no P9 run #{tone:06X} at x={x}")))?;
            need(b-a+1 == hits.len() as i32 && a>from, &format!("split or cut-off P9 run #{tone:06X} x={x} range=[{from},{to}), hits={hits:?}, colors={:?}",
                (from..to).map(|y|format!("{y}:#{:06X}",at(x,y))).collect::<Vec<_>>()))?;
            Ok([a,b+1])
        };
        // The card border is the contiguous run at the outer edge; a faint
        // outline fringe higher on the card may have the same shade.
        let is_border = |y| rgb_distance(at(x,y),border) < rgb_distance(at(x,y),surface);
        let bottom = (h-1..h).find(|&y| is_border(y)).or_else(|| (h-2..h-1).find(|&y| is_border(y)))
            .ok_or_else(||io::Error::other("no P9 border at the client edge"))? + 1;
        let start = (h-panel::scale(5,dpi)..bottom).rev().find(|&y| !is_border(y))
            .ok_or_else(||io::Error::other("P9 card border extends beyond the edge band"))? + 1;
        let border = [start,bottom];
        let focus = span(h-panel::scale(22,dpi),border[0],outline)?;
        Ok(Bottom { focus, border })
    };
    let result = scan(x)?;
    for x in x+1..7*w/8 { need(scan(x)?==result,"P9 bottom edges disagree across straight sections")?; }
    Ok(result)
}

fn check_bottom(m: Bottom, h: i32, dpi: u32) -> io::Result<()> {
    need(near(m.border[0]-m.focus[1],4.,dpi) && near(m.border[1]-m.focus[1],5.,dpi)
        && near(m.border[1]-m.border[0],1.,dpi) && h-m.border[1] <= 1,
        &format!("P9 visible bottom field differs from r3: {m:?}, client bottom {h}"))
}

#[test]
fn p9_bottom_scan_rejects_shifted_outline_with_identical_uia() {
    let (w,h,dpi) = (491,176,216);
    let rows = [[10,10,478,86], [10,87,478,162]];
    check_layout(w,h,rows,dpi).unwrap();
    let pixels = |edge:i32| {
        let mut p = vec![0x2b2b2b; (w*h) as usize];
        p[((h-2)*w) as usize..].fill(0x494949);
        p[((edge-4)*w) as usize..(edge*w) as usize].fill(0xffffff);
        p
    };
    let correct = measure_bottom(&pixels(165),w,h,dpi).unwrap();
    assert_eq!(correct, Bottom {focus:[161,165],border:[174,176]});
    assert!(check_bottom(correct,h,dpi).is_ok());
    let shifted = measure_bottom(&pixels(161),w,h,dpi).unwrap();
    assert_eq!(shifted.focus,[157,161]);
    assert!(check_bottom(shifted,h,dpi).is_err());
}

#[test]
fn p9_antialiased_edges_separate_motion_from_contrast() {
    let (w,h,dpi) = (491,176,216);
    let rows = [[10,10,478,86], [10,87,478,162]];
    check_layout(w,h,rows,dpi).unwrap();
    // A four-pixel line ends at edge+0.25. Its two partial samples are
    // 75% and 25% coverage, while overall contrast varies independently.
    let pixels = |edge: i32, contrast: u32| {
        let mut p = vec![0x2b2b2b; (w*h) as usize];
        p[((h-2)*w) as usize..].fill(0x494949);
        for (y,coverage) in [(edge-4,3), (edge-3,4), (edge-2,4), (edge-1,4), (edge,1)] {
            let gray = 43+(contrast*coverage+2)/4;
            p[(y*w) as usize..((y+1)*w) as usize].fill(gray*0x010101);
        }
        p
    };
    for contrast in [212, 180] {
        let correct = measure_bottom(&pixels(165,contrast),w,h,dpi).unwrap();
        assert_eq!(correct.focus,[161,165]);
        assert!(check_bottom(correct,h,dpi).is_ok());
        let moved = measure_bottom(&pixels(162,contrast),w,h,dpi).unwrap();
        assert_eq!(moved.focus,[158,162]);
        assert!(check_bottom(moved,h,dpi).is_err());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Probe { Focus, Bottom, Profile, Fields }

pub(super) fn observe(pid: u32, uia: &IUIAutomation, probe: Probe) -> io::Result<()> {
    let bottom_only = matches!(probe, Probe::Bottom | Probe::Profile);
    const PALETTE_ITEMS: [[&str;2];6] = [
        ["Автоматический", "Automatic"], ["Красный", "Red"], ["Янтарный", "Amber"],
        ["Зелёный", "Green"], ["Синий", "Blue"], ["Свой цвет…", "Custom color…"],
    ];
    let (toolbar, root_el) = wait("no own toolbar root", || root(pid,uia,"highlight-ink-buttons"))?;
    let anchors = wait("missing toolbar commands", || targets(uia,&root_el,pid))?;
    let anchor = &anchors[4];
    let lang = usize::from(unsafe { anchor.CurrentName() }.map_err(other)?.to_string() == "Color");
    let ag = geometry(toolbar,pid,anchor)?;
    let [al,at,ar,ab] = ag.row;
    let [pl,pt,pr,pb] = ag.client;
    let visible = || windows_of(pid).into_iter().filter(|&h| unsafe { IsWindowVisible(h) } != 0).collect::<Vec<_>>();
    let baseline = visible();
    need(baseline.contains(&toolbar) && pl<=al && at>=pt && ar<=pr && ab<=pb && ar>al && ab>at
        && root(pid,uia,"highlight-ink-menu")?.is_none(), "invalid P9 starting toolbar")?;
    let menu = |name: &str| -> io::Result<Option<(HWND,IUIAutomationElement)>> {
        let live=visible();
        let candidates=live.iter().copied().filter(|h|!baseline.contains(h)).collect::<Vec<_>>();
        if candidates.len()!=1 || !baseline.iter().all(|h|live.contains(h)) {return Ok(None);}
        let hwnd=candidates[0];
        if unsafe {GetForegroundWindow()}!=hwnd {return Ok(None);}
        let Some((id,el))=root(pid,uia,"highlight-ink-menu")? else {return Ok(None);};
        if id!=hwnd || unsafe{el.CurrentName()}.map_err(other)?.to_string()!=name {return Ok(None);}
        Ok(Some((hwnd,el)))
    };
    invoke(anchor)?;
    let parent_name=["Палитра","Color palette"][lang];
    let (parent, custom) = wait("palette identity unavailable; not invoking child", || {
        let Some((hwnd,el))=menu(parent_name)? else {return Ok(None);};
        Ok(commands(pid,uia,&el,lang,PALETTE_ITEMS)?.map(|cells|(hwnd,cells[5].clone())))
    })?;
    need(menu(parent_name)?.is_some_and(|(id,_)|id==parent), "palette identity changed before invoke")?;
    invoke(&custom)?;
    let name=["Свой цвет…","Custom color…"][lang];
    let (hwnd,child,cells,g) = wait("P9 did not uniquely replace its parent; no capture", || {
        let Some((hwnd,el))=menu(name)? else {return Ok(None);};
        need(hwnd!=parent,"P9 did not replace the palette with a new source")?;
        let Some(cells)=commands(pid,uia,&el,lang,LABELS_P9)? else {return Ok(None);};
        let g=geometry(hwnd,pid,&el)?;
        Ok(Some((hwnd,el,cells,g)))
    })?;
    let verify = || -> io::Result<()> {
        let Some((id,el)) = menu(name)? else {return Err(io::Error::other("P9 no longer the unique active source"));};
        need(id==hwnd && unsafe {uia.CompareElements(&el,&child)}.map_err(other)?.as_bool()
            && geometry(hwnd,pid,&el)?==g && geometry(toolbar,pid,anchor)?==ag,
            "P9 identity or geometry changed")?;
        let live=commands(pid,uia,&el,lang,LABELS_P9)?.ok_or_else(||io::Error::other("P9 child set incomplete"))?;
        for (a,b) in live.iter().zip(&cells) {
            need(unsafe{uia.CompareElements(a,b)}.map_err(other)?.as_bool(),"P9 child identity changed")?;
        }
        Ok(())
    };
    let observed = (|| {
        let [l,t,r,b] = g.client;
        let [dl,dt,dr,db] = g.window;
        let (w,h,dpi) = (r-l,b-t,g.dpi);
        need(!bottom_only || (dpi == 216 && lang == 1), "P9 lower-field probe requires the same EN / 216 DPI configuration")?;
        need(dpi>=96 && dpi==ag.dpi && l>=dl && t>=dt && r<=dr && b<=db && (l+r-al-ar).abs()<=2
            && (near(t-pb,6.,dpi)||near(pt-b,6.,dpi)), "P9 not mapped to the ordinary Color anchor and DWM")?;
        let after = Instant::now()+Duration::from_millis(220);
        wait("P9 entrance did not settle",||{verify()?;Ok((Instant::now()>=after).then_some(()))})?;
        let bounds = || -> io::Result<[Bounds;2]> {
            let mut out = [[0;4];2];
            for (dst,el) in out.iter_mut().zip(&cells) {
                let p=unsafe{el.CurrentBoundingRectangle()}.map_err(other)?;
                *dst = [p.left-l,p.top-t,p.right-l,p.bottom-t];
            }
            Ok(out)
        };
        let rows = bounds()?;
        check_layout(w,h,rows,dpi)?;
        println!("P9 pid={pid} old={parent:p} child={hwnd:p} locale={lang} WDA_NONE {g:?}, targets={rows:?}");
        let mut field_result = Ok(());
        for (index, el) in cells.iter().enumerate().skip(usize::from(bottom_only)) {
            let active = || -> io::Result<bool> {
                verify()?;
                need(bounds()?==rows,"P9 target rectangles changed")?;
                Ok(focused(uia,el)? && unsafe{el.CurrentHasKeyboardFocus()}.map_err(other)?.as_bool())
            };
            verify()?;
            unsafe {el.SetFocus()}.map_err(other)?;
            wait("P9 could not confirm requested focus", || Ok(active()?.then_some(())))?;
            let cutoff=qpc_time()?;
            let capture=Capture::start(hwnd).map_err(other)?;
            let (stamp,[p])=wait("no fresh P9 sample",||{
                need(active()?,"P9 focus changed during capture")?;
                capture.patches(g.window,[[l-dl,t-dt,r-dl,b-dt]],cutoff)
            })?;
            drop(capture);
            need(active()?,"P9 focus changed after capture")?;
            println!("P9 cutoff={cutoff} sample={stamp}");
            if probe == Probe::Profile {
                // Record the original intensity data at fixed, separated columns;
                // do not apply the old pass/fail criterion or select a frame by color.
                for x in [3*w/4, 4*w/5, 5*w/6] {
                    let from = h-panel::scale(22,dpi);
                    let profile = (from..h).map(|y| format!("{y}:#{:06X}",p[(y*w+x) as usize])).collect::<Vec<_>>();
                    println!("P9 intensity x={x} {profile:?}; UIA bottom={}",rows[1][3]);
                }
            } else if probe == Probe::Fields && index == 0 {
                let reversed = p.chunks_exact(w as usize).rev().flatten().copied().collect::<Vec<_>>();
                let m = measure_bottom(&reversed,w,h,dpi)?;
                println!("P9 top focus=[{},{}), border=[{},{}); UIA top={}; clear={} to outer border={}",
                    h-m.focus[1],h-m.focus[0],h-m.border[1],h-m.border[0],rows[0][1],
                    m.border[0]-m.focus[1],m.border[1]-m.focus[1]);
                field_result = field_result.and(check_bottom(m,h,dpi));
            } else if bottom_only || probe == Probe::Fields {
                let m = measure_bottom(&p,w,h,dpi)?;
                println!("P9 bottom {m:?}; client bottom={h}; UIA bottom={}; clear={} to outer border={} to client={}",
                    rows[1][3],m.border[0]-m.focus[1],m.border[1]-m.focus[1],h-m.focus[1]);
                if probe == Probe::Fields {
                    need((m.focus[1]-rows[1][3]).abs()<=2,"P9 bottom outline differs from target")?;
                }
                check_bottom(m,h,dpi)?;
            } else {
                raster(&p,w,h,rows,index,dpi)?;
            }
        }
        field_result
    })();
    let closed = (|| {
        need(owned(hwnd,pid) && unsafe{PostMessageW(hwnd,WM_CLOSE,0,0)}!=0,"could not close owned P9")?;
        wait("P9 did not close and restore Color focus",||{
            let now=visible();
            Ok((now.len()==baseline.len() && baseline.iter().all(|h|now.contains(h)) && focused(uia,anchor)?).then_some(()))
        })?;
        println!("P9 closed after WGC; Color focus restored");
        Ok(())
    })();
    if let Err(e)=&closed {eprintln!("P9 cleanup: {e}");}
    observed.and(closed)
}
