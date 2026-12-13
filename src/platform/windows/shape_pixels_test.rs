//! Separate the two selected groups from the keyboard focus in the release menu.
use super::*;

type Rect = [i32; 4];
const ROOT: [&str;2] = ["Контур и заливка фигуры", "Shape outline and fill"];
const ROWS: [[&str;5];2] = [["Пунктирный","Сплошной","Полупрозрачная","Сплошная","Без заливки"],
    ["Dashed","Solid","Translucent","Solid","No fill"]];
const STATES: [([bool;5],usize);5] = [([true,false,true,false,false],0),
    ([true,false,true,false,false],1), ([false,true,true,false,false],1),
    ([false,true,false,true,false],1), ([false,true,false,true,false],4)];

#[derive(Debug, Clone, Copy)]
struct Row { mark: usize, selected: bool, focus: [bool;4] }

fn check(rows: [Row;5], phase: usize) -> io::Result<()> {
    let (picked, focus) = STATES[phase];
    for (i,r) in rows.iter().enumerate() {
        need((r.mark != 0)==picked[i] && r.selected==picked[i] && r.focus==[i==focus;4],
            &format!("shape phase {phase}, row {i} has wrong selection or focus: {r:?}"))?;
    }
    Ok(())
}

#[test]
fn shape_probe_distinguishes_selection_from_focus_and_group() {
    let correct = |phase:usize|std::array::from_fn(|i| {
        let (picked,focus)=STATES[phase];
        Row {mark:usize::from(picked[i]),selected:picked[i],focus:[i==focus;4]}
    });
    for phase in 0..4 {assert!(check(correct(phase),phase).is_ok());}
    assert!(check(correct(2),1).is_err()); // selection follows focus
    let mut wrong=correct(2); // executed the other Solid, still two marks
    for (i,r) in wrong.iter_mut().enumerate() {r.selected=i==0||i==3;r.mark=usize::from(r.selected);}
    assert!(check(wrong,2).is_err());
    let mut missing=correct(3);
    missing[3].mark=0;
    assert!(check(missing,3).is_err());
}

fn layout(h:i32,cells:[Rect;5],dpi:u32) -> io::Result<()> {
    let near=|n:i32,d:f64| (f64::from(n)-d*f64::from(dpi)/96.).abs()<=2.;
    let starts=[26.,58.,118.,150.,182.];
    need(near(h,219.) && near(h-cells[4][3],5.)
        && cells.iter().zip(starts).all(|(r,y)|near(r[1],y)&&near(r[3]-r[1],32.))
        && [(0,1),(2,3),(3,4)].into_iter().all(|(a,b)|(cells[b][1]-cells[a][3]).abs()<=1),
        &format!("shape rows, seams or bottom field do not match r3: height={h}, rows={cells:?}"))
}

#[test]
fn shape_probe_rejects_old_distribution_at_same_card_height() {
    let make=|starts:[i32;5]| starts.map(|y|[10,y,573,y+72]);
    let correct=make([58,130,265,337,409]);
    assert!(layout(493,correct,216).is_ok());
    assert!(layout(493,make([45,121,252,329,405]),216).is_err());
    let mut shifted=correct;
    shifted[4][3]-=4;
    assert!(layout(493,shifted,216).is_err());
}

fn measure(p:&[u32],w:i32,h:i32,cells:[Rect;5],dpi:u32,phase:usize) -> io::Result<()> {
    need(p.len()==(w*h) as usize,"unexpected shape menu raster extent")?;
    let px=|d|panel::scale(d,dpi);
    let at=|x,y|p[(y*w+x) as usize];
    let surface=at(w/2,px(3));
    let (selection, accent, outline, muted, divider)=match surface {
        0x2b2b2b => (0x163a56,0x79bcff,0xffffff,0xbababa,0x494949),
        0xffffff => (0xe1effd,0x005a9e,0x111111,0x515151,0xdbdbdb),
        _ => return Err(io::Error::other(format!("unknown shape surface #{surface:06X}"))),
    };
    let mut measured=Vec::new();
    for [l,t,r,b] in cells {
        let (y,x)=((t+b)/2,r-px(13));
        let bg=at(x,y);
        need(bg==surface||bg==selection,"unknown shape row background")?;
        let f=|x,y|rgb_distance(at(x,y),outline)<=8;
        let d=px(3);
        let focus=[(l..l+d).any(|x|f(x,y)),(r-d..r).any(|x|f(x,y)),
            (t..t+d).any(|y|f(x,y)),(b-d..b).any(|y|f(x,y))];
        // The group check column ends before the accent-colored fill sample.
        let mark=(t+px(6)..b-px(6)).flat_map(|y|(l+px(7)..l+px(24)).map(move |x|(x,y)))
            .filter(|&(x,y)|{let c=at(x,y);rgb_distance(c,accent)<=35 && rgb_distance(c,bg)>45}).count();
        measured.push(Row{mark, selected:bg==selection, focus});
    }
    let near=|n:i32,d:f64| (f64::from(n)-d*f64::from(dpi)/96.).abs()<=2.;
    let separator=(cells[1][3]..cells[2][1]).filter(|&y|at(w/2,y)==divider).collect::<Vec<_>>();
    let (&start,&last)=separator.first().zip(separator.last()).ok_or_else(||io::Error::other("missing visible shape separator"))?;
    need((near(start,93.)||near(start,94.)) && near(last-start+1,1.) && last-start+1==separator.len() as i32,
        &format!("shape separator differs from r3: {separator:?}"))?;
    let headings=[(px(5),cells[0][1]),(last+1,cells[2][1])].map(|(t,b)| {
        let mut bounds=[w,h,0,0];
        for y in t..b {
            for x in px(7)..px(94) {
                let c=at(x,y);
                if rgb_distance(c,muted)<rgb_distance(c,surface) && rgb_distance(c,muted)<=60 {
                    bounds=[bounds[0].min(x),bounds[1].min(y),bounds[2].max(x+1),bounds[3].max(y+1)];
                }
            }
        }
        bounds
    });
    println!("shape phase {phase}: rows={measured:?}; heading ink bounds={headings:?}; separator y={separator:?}");
    need(headings.iter().all(|&[l,t,r,b]|l<r && t<b) && headings[0][1]>px(5)
        && headings[0][3]<cells[0][1] && headings[1][1]>last+1 && headings[1][3]<cells[2][1],"missing or touching heading ink")?;
    if phase==4 {
        // Sample a text-free straight section across the bottom, independently
        // of UIA. Use half contrast rather than the pure-white core of the line.
        let edge=|x| -> io::Result<(i32,i32)> {
            let is_border=|y|rgb_distance(at(x,y),divider)<rgb_distance(at(x,y),surface);
            let end=(h-2..h).rev().find(|&y|is_border(y)).ok_or_else(||io::Error::other("missing card bottom border"))?+1;
            let border=(h-px(5)..end).rev().find(|&y|!is_border(y)).ok_or_else(||io::Error::other("card border not bounded"))?+1;
            let focus=(h-px(20)..border).rev().find(|&y|rgb_distance(at(x,y),outline)<rgb_distance(at(x,y),surface))
                .ok_or_else(||io::Error::other("missing lower focus edge"))?+1;
            Ok((focus,border))
        };
        let (focus,border)=edge(w/2)?;
        need((w/2..3*w/4).all(|x|edge(x).is_ok_and(|m|m==(focus,border))),"shape lower field disagrees across straight sections")?;
        println!("shape lower focus edge={focus} border={border} fields={}/{} px end profile={:?}",border-focus,h-focus,
            (h-px(9)..h).map(|y|format!("{y}:#{:06X}",at(w/2,y))).collect::<Vec<_>>());
        need(near(border-focus,4.) && near(h-focus,5.),"visible lower focus field differs from r3")?;
    }
    check(measured.try_into().unwrap(),phase)
}

fn children(pid:u32,uia:&IUIAutomation,el:&IUIAutomationElement,lang:usize)
    -> io::Result<Option<([IUIAutomationElement;5],[Rect;5])>> {
    let mut items=Vec::new();
    unsafe {
        // The provider exposes semantic menu items; ignore native non-item children.
        let all=el.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        for i in 0..all.Length().map_err(other)? {
            let item=all.GetElement(i).map_err(other)?;
            if item.CurrentControlType().map_err(other)?!=UIA_MenuItemControlTypeId {continue;}
            let slot=items.len();
            need(slot<5 && item.CurrentProcessId().map_err(other)?==pid as i32 && item.CurrentIsEnabled().map_err(other)?.as_bool()
                && item.CurrentName().map_err(other)?.to_string()==ROWS[lang][slot],"unexpected shape item order, name or owner")?;
            let r=item.CurrentBoundingRectangle().map_err(other)?;
            if r.left>=r.right||r.top>=r.bottom {return Ok(None);}
            for (prior,_) in &items {need(!uia.CompareElements(&item,prior).map_err(other)?.as_bool(),"duplicate shape item identity")?;}
            items.push((item,[r.left,r.top,r.right,r.bottom]));
        }
    }
    if items.len()!=5 {return Ok(None);}
    let (items, rects):(Vec<_>,Vec<_>)=items.into_iter().unzip();
    Ok(Some((items.try_into().ok().unwrap(),rects.try_into().unwrap())))
}

pub(super) fn observe(pid:u32,uia:&IUIAutomation) -> io::Result<()> {
    let (panel,toolbar)=wait("owned toolbar not found",||root(pid,uia,"highlight-ink-buttons"))?;
    let (lang, anchor)=wait("shape anchor not found",|| unsafe {
        let all=toolbar.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut found=None;
        for i in 0..all.Length().map_err(other)? {
            let el=all.GetElement(i).map_err(other)?;
            let label=el.CurrentName().map_err(other)?.to_string();
            if let Some(lang)=ROOT.iter().position(|&x|x==label) {
                need(el.CurrentProcessId().map_err(other)?==pid as i32 && el.CurrentIsEnabled().map_err(other)?.as_bool()
                    && found.replace((lang,el)).is_none(),"ambiguous shape anchor")?;
            }
        }
        Ok(found)
    })?;
    let a=geometry(panel,pid,&anchor)?;
    let [al,at,ar,ab]=a.row;
    let [pl,pt,pr,pb]=a.client;
    let near=|value:i32,dip:f64| (f64::from(value)-dip*f64::from(a.dpi)/96.).abs()<=2.;
    need(near(pr-pl,384.) && near(pb-pt,46.) && al>=pl && ar<=pr && at>=pt && ab<=pb && ar>al && ab>at,"shape anchor needs a full toolbar")?;
    let visible=||windows_of(pid).into_iter().filter(|&h|unsafe{IsWindowVisible(h)!=0}).collect::<Vec<_>>();
    let before=visible();
    need(before.contains(&panel) && root(pid,uia,"highlight-ink-menu")?.is_none(),"shape menu baseline is not closed")?;
    let mut prev=null_mut();
    for opening in 0..3 {
        invoke(&anchor)?;
        let (hwnd, menu, g)=wait("no unique active own shape menu",|| {
            let live=visible();
            let added=live.iter().copied().filter(|h|!before.contains(h)).collect::<Vec<_>>();
            need(added.len()<=1 && before.iter().all(|h|live.contains(h)),"ambiguous new owned windows")?;
            let Some(&h)=added.first() else {return Ok(None);};
            let Some((id,menu))=root(pid,uia,"highlight-ink-menu")? else {return Ok(None);};
            need(h==id && h!=prev && unsafe{menu.CurrentName()}.map_err(other)?.to_string()==ROOT[lang],"wrong shape menu identity")?;
            if unsafe{GetForegroundWindow()}!=h {return Ok(None);}
            Ok(Some((h,menu.clone(),geometry(h,pid,&menu)?)))
        })?;
        prev=hwnd;
        let active=||need(unsafe{GetForegroundWindow()}==hwnd && geometry(hwnd,pid,&menu)?==g
            && geometry(panel,pid,&anchor)?==a && visible().into_iter().filter(|h|!before.contains(h)).eq([hwnd]),"lost shape source");
        let outcome=(|| -> io::Result<Option<usize>> {
            let [l,t,r,b]=g.client;
            let [dl,dt,dr,db]=g.window;
            let (w,h)=(r-l,b-t);
            need(g.dpi==a.dpi && near(w,260.) && near(h,219.) && (l+r-al-ar).abs()<=2
                && (near(t-pb,6.)||near(pt-b,6.)) && l>=dl && t>=dt && r<=dr && b<=db,"shape client not linked to button or DWM")?;
            let settle=Instant::now()+Duration::from_millis(220);
            let (items, rects)=wait("shape targets did not settle",||{
                active()?;
                if Instant::now()<settle {return Ok(None);}
                children(pid,uia,&menu,lang)
            })?;
            let cells=rects.map(|[x,y,r,b]|[x-l,y-t,r-l,b-t]);
            need(cells.iter().all(|&[l,t,r,b]|l>=0 && r<=w && t>=0 && b<=h && near(r-l,250.) && near(b-t,32.))
                && cells.windows(2).all(|x| x[1][1]>=x[0][3]) && cells[0][1]-panel::scale(5,a.dpi)>=panel::scale(12,a.dpi)
                && cells[2][1]-cells[1][3]>=panel::scale(18,a.dpi),"shape groups or five targets are clipped or ambiguous")?;
            layout(h,cells,g.dpi)?;
            let verified=|| -> io::Result<()> {
                active()?;
                let (current, bounds)=children(pid,uia,&menu,lang)?.ok_or_else(||io::Error::other("missing shape items"))?;
                need(bounds==rects,"shape item geometry changed")?;
                for (left,right) in current.iter().zip(&items) {
                    need(unsafe{uia.CompareElements(left,right)}.map_err(other)?.as_bool(),"shape item identity changed")?;
                }
                Ok(())
            };
            println!("shape PID={pid} hwnd={hwnd:p} opening={opening} locale={lang} {g:?}; targets={cells:?}");
            for &phase in match opening {0=>&[0,1][..],1=>&[2],_=>&[3,4]} {
                let item=&items[STATES[phase].1];
                verified()?;
                if phase==1 || phase==4 {unsafe{item.SetFocus()}.map_err(other)?;}
                let focus=|| -> io::Result<bool> {Ok(focused(uia,item)? && unsafe{item.CurrentHasKeyboardFocus()}.map_err(other)?.as_bool())};
                wait("shape focus did not reach expected item",||{verified()?;Ok(focus()?.then_some(()))})?;
                let cutoff=qpc_time()?;
                let stream=Capture::start(hwnd).map_err(other)?;
                let (stamp,[p])=wait("no fresh shape raster",||{
                    verified()?; need(focus()?,"shape focus changed during capture")?;
                    stream.patches(g.window,[[l-dl,t-dt,r-dl,b-dt]],cutoff)
                })?;
                drop(stream);
                verified()?;need(focus()?,"shape focus changed after capture")?;
                println!("shape phase={phase} cutoff={cutoff} sample={stamp}");
                measure(&p,w,h,cells,g.dpi,phase)?;
            }
            let choice=match opening {0=>Some(1),1=>Some(3),_=>None};
            if let Some(i)=choice {verified()?;invoke(&items[i])?;}
            Ok(choice)
        })();
        if !matches!(outcome, Ok(Some(_))) && owned(hwnd,pid) && unsafe{IsWindowVisible(hwnd)}!=0 {
            need(unsafe{PostMessageW(hwnd,WM_CLOSE,0,0)}!=0,"could not close owned shape menu")?;
        }
        let closed=wait("shape menu did not close and restore initiator focus",|| {
            let now=visible();
            Ok((now.len()==before.len() && before.iter().all(|h|now.contains(h)) && focused(uia,&anchor)?).then_some(()))
        });
        outcome.and(closed)?;
        println!("shape opening {opening}: streams closed, anchor focus restored");
    }
    Ok(())
}
