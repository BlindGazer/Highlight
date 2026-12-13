//! Separate focus, selection and sample measurements in the shipped Width menu.
use super::*;

type Rect = [i32; 4];
const NAMES: [[&str; 3]; 2] = [["2 логических пикселей","4 логических пикселя","8 логических пикселей"], ["2 DIP","4 DIP","8 DIP"]];

#[derive(Debug, Clone, Copy)]
struct Row { focus: bool, picked: bool, marks: usize, stroke: [i32; 2] }

fn check(rows: [Row; 3], focus: usize, dpi: u32) -> io::Result<()> {
    for (i, row) in rows.iter().enumerate() {
        need(row.focus == (i == focus) && row.picked == (i == 1)
            && (row.marks >= 1) == (i == 1), &format!("focus={focus}: unexpected selection/focus/mark in row {i}: {row:?}"))?;
        let [w,h] = row.stroke;
        let scale = f64::from(dpi)/96.;
        need((f64::from(w)-49.*scale).abs()<=2. && (f64::from(h)-[2.,4.,8.][i]*scale).abs()<=2.,
            &format!("row {i} stroke differs from 49 × 2/4/8 DIP: {row:?}"))?;
    }
    Ok(())
}

fn check_layout(height: i32, rows: [Rect; 3], dpi: u32) -> io::Result<()> {
    let scale = f64::from(dpi) / 96.;
    let near = |value: i32, dip: f64| (f64::from(value) - dip * scale).abs() <= 2.;
    need(near(height, 106.) && near(rows[0][1], 5.) && near(height - rows[2][3], 5.)
        && rows.iter().all(|r| near(r[3] - r[1], 32.))
        && rows.windows(2).all(|r| (r[1][1] - r[0][3]).abs() <= 1),
        &format!("Width client or row layout differs from r3: height={height}, rows={rows:?}"))
}

#[test]
fn width_probe_rejects_extra_space_between_or_below_rows() {
    let rows = |ys: [i32; 3]| ys.map(|y| [5,y,213,y+32]);
    assert!(check_layout(106, rows([5,37,69]), 96).is_ok());
    assert!(check_layout(114, rows([5,41,77]), 96).is_err());
    assert!(check_layout(114, rows([5,37,69]), 96).is_err());
    assert!(check_layout(106, rows([5,37,69]).map(|[l,t,r,b]| [l,t-4,r,b-4]), 96).is_err());
}

#[test]
fn width_probe_rejects_duplicate_mark_and_selection_following_focus() {
    let good = [Row { focus:false,picked:false,marks:0,stroke:[49,2] },
        Row { focus:false,picked:true,marks:12,stroke:[49,4] },
        Row { focus:true,picked:false,marks:0,stroke:[49,8] }];
    assert!(check(good,2,96).is_ok());
    let mut double = good;
    double[2].marks = 12;
    assert!(check(double,2,96).is_err());
    double[1].marks = 0;
    double[1].picked = false;
    double[2].picked = true;
    assert!(check(double,2,96).is_err());
}

fn run(range: std::ops::Range<i32>, predicate: impl Fn(i32) -> bool) -> io::Result<[i32;2]> {
    let matches: Vec<_> = range.filter(|&n| predicate(n)).collect();
    let (&l,&r) = matches.first().zip(matches.last()).ok_or_else(||io::Error::other("missing stroke"))?;
    need(r-l+1==matches.len() as i32,"split stroke")?;
    Ok([l,r+1])
}

fn measure(p: &[u32], w: i32, h: i32, cells: [Rect;3], dpi: u32) -> io::Result<[Row;3]> {
    let px = |n| panel::scale(n,dpi);
    need(p.len()==(w*h) as usize && cells.iter().all(|&[l,t,r,b]|l>=0 && r<=w && t>=0 && b<=h
        && r-l>px(150) && b-t>=px(31)),"invalid Width pixel extent")?;
    let at = |x,y|p[(y*w+x) as usize];
    let card = at(w/2,px(3));
    let (ink, selection, accent, outline) = match card {
        0x2b2b2b => (0xf5f5f5,0x163a56,0x79bcff,0xffffff),
        0xffffff => (0x1b1b1b,0xe1effd,0x005a9e,0x111111),
        _ => return Err(io::Error::other(format!("unrecognized Width background #{card:06X}"))),
    };
    let mut rows = Vec::new();
    for [l,t,r,b] in cells {
        let cy = (t+b)/2;
        let bg = at(r-px(14),cy);
        let focused = |color| rgb_distance(color,outline)<=8;
        let inset = px(3);
        let focus_sides = [
            (l..l+inset).any(|x|focused(at(x,cy))),
            (r-inset..r).any(|x|focused(at(x,cy))),
            (t..t+inset).any(|y|focused(at(r-px(14),y))),
            (b-inset..b).any(|y|focused(at(r-px(14),y))),
        ];
        need(focus_sides.iter().all(|&v|v==focus_sides[0]),&format!("partial row focus {focus_sides:?}"))?;
        let mut marks = 0;
        // Left mark column excludes the outline and stops before the stroke.
        for x in l+px(5)..l+px(24) {
            for y in t+px(6)..b-px(6) {
                let c=at(x,y);
                marks+=usize::from(rgb_distance(c,accent)<=35 && rgb_distance(c,bg)>45);
            }
        }
        need(bg==card || bg==selection, &format!("unknown row fill #{bg:06X}"))?;
        // At fractional DPI the straight stroke may have only partial pixels at
        // its round end caps. Measure at half contrast on its observed axis.
        let stroke_ink = |x,y| {
            let c=at(x,y);
            rgb_distance(c,ink)<rgb_distance(c,bg)
        };
        let [u,v] = run(cy-px(7)..cy+px(7),|y|stroke_ink(l+px(55),y))?;
        let [a,z] = run(l+px(27)..l+px(80),|x|stroke_ink(x,(u+v)/2))?;
        rows.push(Row { focus: focus_sides[0],picked:bg==selection,marks,stroke:[z-a,v-u] });
        println!("row [{l},{t},{r},{b}) background #{bg:06X}, focus sides {focus_sides:?}, accent pixels {marks}, stroke [{a},{u},{z},{v})");
    }
    Ok(rows.try_into().unwrap())
}

fn items(pid:u32,uia:&IUIAutomation, menu:&IUIAutomationElement, lang:usize) -> io::Result<Option<[IUIAutomationElement;3]>> {
    unsafe {
        let all=menu.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut result=[const {None};3];
        for i in 0..all.Length().map_err(other)? {
            let el=all.GetElement(i).map_err(other)?;
            if el.CurrentControlType().map_err(other)? != UIA_MenuItemControlTypeId {continue;}
            let name=el.CurrentName().map_err(other)?.to_string();
            let index=NAMES[lang].iter().position(|&n|n==name)
                .ok_or_else(||io::Error::other(format!("unexpected Width menu item {name}")))?;
            need(el.CurrentProcessId().map_err(other)?==pid as i32 && el.CurrentIsEnabled().map_err(other)?.as_bool(),"foreign/disabled menu item")?;
            need(result[index].replace(el).is_none(),"duplicate Width menu item")?;
        }
        Ok(result.into_iter().collect::<Option<Vec<_>>>().and_then(|v|v.try_into().ok()))
    }
}

pub(super) fn observe(pid:u32,uia:&IUIAutomation) -> io::Result<()> {
    let (panel, toolbar)=wait("no owned toolbar",||root(pid,uia,"highlight-ink-buttons"))?;
    let anchors=wait("missing full toolbar",||targets(uia,&toolbar,pid))?;
    let anchor=&anchors[5];
    let name=unsafe {anchor.CurrentName()}.map_err(other)?.to_string();
    let lang=usize::from(name=="Stroke width");
    need(name==LABELS[5][lang],"wrong Width anchor")?;
    let visible=||windows_of(pid).into_iter().filter(|&h|unsafe{IsWindowVisible(h)!=0}).collect::<Vec<_>>();
    let same=|a:&[HWND],b:&[HWND]|a.len()==b.len()&&a.iter().all(|h|b.contains(h));
    let before=visible();
    let anchor_geometry=geometry(panel,pid,anchor)?;
    let [al,at,ar,ab]=anchor_geometry.row;
    let [pl,pt,pr,pb]=anchor_geometry.client;
    need(before.contains(&panel) && al>=pl && ar<=pr && at>=pt && ab<=pb && al<ar && at<ab
        && root(pid,uia,"highlight-ink-menu")?.is_none(),"Width baseline not closed or anchor clipped")?;
    invoke(anchor)?;
    let (hwnd, menu, choices, g)=wait("no unique own active Stroke width menu with three items",|| {
        let live=visible();
        let added=live.iter().copied().filter(|h|!before.contains(h)).collect::<Vec<_>>();
        need(added.len()<=1 && before.iter().all(|h|live.contains(h)),"ambiguous owned window change")?;
        let Some(&h)=added.first() else {return Ok(None);};
        let Some((actual,menu))=root(pid,uia,"highlight-ink-menu")? else {return Ok(None);};
        need(h==actual && unsafe {menu.CurrentName()}.map_err(other)?.to_string()==["Меню толщины","Stroke width menu"][lang],"new owned window is not Width menu")?;
        if unsafe {GetForegroundWindow()}!=h {return Ok(None);}
        let Some(choices)=items(pid,uia,&menu,lang)? else {return Ok(None);};
        let g=geometry(h,pid,&menu)?;
        Ok(Some((h,menu,choices,g)))
    })?;
    let mut expected=before.clone(); expected.push(hwnd);
    let identify=||need(same(&visible(),&expected) && unsafe{GetForegroundWindow()==hwnd} && geometry(hwnd,pid,&menu)?==g
        && geometry(panel,pid,anchor)?==anchor_geometry,"lost Width source or geometry");
    let observed=(|| {
        let [l,t,r,b]=g.client;
        let [dl,dt,dr,db]=g.window;
        let (w,h,dpi)=(r-l,b-t,g.dpi);
        let near=|v:i32,n:f64| (f64::from(v)-n*f64::from(dpi)/96.).abs()<=2.;
        need(dpi>=96 && dpi==anchor_geometry.dpi && near(w,218.) && (l+r-al-ar).abs()<=2
            && (near(t-pb,6.)||near(pt-b,6.)) && l>=dl && t>=dt && r<=dr && b<=db,"Width client not linked to toolbar or DWM")?;
        let settle=Instant::now()+Duration::from_millis(220);
        wait("Width entrance did not settle",||{identify()?;Ok((Instant::now()>=settle).then_some(()))})?;
        let bounds=|| -> io::Result<[Rect;3]> {
            let mut out=[[0;4];3];
            for (dst,el) in out.iter_mut().zip(&choices) {
                let p=unsafe{el.CurrentBoundingRectangle()}.map_err(other)?;
                *dst=[p.left-l,p.top-t,p.right-l,p.bottom-t];
            }
            Ok(out)
        };
        let cells=bounds()?;
        need(cells.windows(2).all(|p|p[0][3]<=p[1][1]) && cells.iter().all(|&[l,t,r,b]|l>=0 && t>=0 && r<=w && b<=h && r>l && b>t),"Width rows clipped or unordered")?;
        check_layout(h,cells,dpi)?;
        let patch=[[l-dl,t-dt,r-dl,b-dt]];
        println!("Width pid={pid} hwnd={hwnd:p} locale={lang} {g:?}; client rows {cells:?}");
        let mut results=[None;2];
        for index in [1,2] {
            let verify=|| -> io::Result<bool> {
                identify()?;
                need(bounds()?==cells,"Width targets moved")?;
                Ok(focused(uia,&choices[index])? && unsafe {choices[index].CurrentHasKeyboardFocus()}.map_err(other)?.as_bool())
            };
            if index==2 {
                identify()?;
                unsafe{choices[2].SetFocus()}.map_err(other)?;
            }
            wait("UIA focus did not match expected Width row",||Ok(verify()?.then_some(())))?;
            let cutoff=qpc_time()?;
            let capture=Capture::start(hwnd).map_err(other)?;
            let (time,[p])=wait("no fresh Width sample",||{
                need(verify()?,"Width focus changed during capture")?;
                capture.patches(g.window,patch,cutoff)
            })?;
            drop(capture);
            println!("Width focused index {index}, cutoff {cutoff}, sample {time}");
            results[index-1]=Some(measure(&p,w,h,cells,dpi)?);
        }
        for (i,rows) in results.into_iter().enumerate() {check(rows.unwrap(),i+1,dpi)?;}
        Ok(())
    })();
    let closed=(||{
        need(owned(hwnd,pid)&&unsafe{PostMessageW(hwnd,WM_CLOSE,0,0)!=0},"cannot close owned Width menu")?;
        wait("Width did not close and return focus",||Ok((same(&visible(),&before)&&focused(uia,anchor)?).then_some(())))
    })();
    if let Err(e)=&closed {eprintln!("Width cleanup: {e}");}
    observed.and(closed)
}
