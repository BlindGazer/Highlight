//! Observe keyboard hints on the shipped toolbar; never invoke a command.
use super::*;

const EXTRA: [[&str;2];3] = [
    ["Контур и заливка фигуры", "Shape outline and fill"],
    ["Затемнение", "Dimming"],
    ["Сделать снимок экрана (Win+Shift+S)", "Take a screenshot (Win+Shift+S)"],
];

#[derive(Debug)]
struct Ink {
    rect: [i32;4],
    mask: Vec<bool>,
}

fn ink(p: &[u32], w: i32, h: i32, dpi: u32) -> io::Result<Ink> {
    need(w>16 && h>12 && p.len()==(w*h) as usize,"invalid hint client")?;
    let at = |x,y| p[(y*w+x) as usize];
    let surface = at(w/2,panel::scale(3,dpi));
    let text = match surface {
        0x2b2b2b => 0xf5f5f5,
        0xffffff => 0x1b1b1b,
        _ => return Err(io::Error::other(format!("unknown hint background #{surface:06X}"))),
    };
    // Exclude rounded corners and the card border, not the text-padding area.
    let inset = panel::scale(4,dpi);
    let is_ink = |x,y| rgb_distance(at(x,y),text)<rgb_distance(at(x,y),surface);
    let mut rect = [w,h,0,0];
    for y in inset..h-inset {
        for x in inset..w-inset {
            if is_ink(x,y) {
                rect=[rect[0].min(x),rect[1].min(y),rect[2].max(x+1),rect[3].max(y+1)];
            }
        }
    }
    let [l,t,r,b]=rect;
    need(l<r && t<b && l>inset && t>inset && r<w-inset && b<h-inset,
        "empty ink or ink touches the scan limits")?;
    let mask=(t..b).flat_map(|y|(l..r).map(move |x|is_ink(x,y))).collect();
    Ok(Ink {rect,mask})
}

fn fresh_ink(old: &Ink, new: &Ink) -> io::Result<()> {
    // Identical tight crops are stale even when positioned elsewhere or surrounded
    // by different window bounds. A different crop alone does not identify words.
    let extent = |i:&Ink| [i.rect[2]-i.rect[0],i.rect[3]-i.rect[1]];
    need(extent(old)!=extent(new) || old.mask!=new.mask,"repeated hint text crop")
}

#[test]
fn hint_probe_rejects_stale_content_at_correct_new_position() {
    let shape = [true,false,true,true,false,true];
    let prev = Ink{rect:[5,3,8,5],mask:shape.to_vec()};
    let mut next = Ink{rect:[19,8,22,10],mask:shape.to_vec()};
    assert!(fresh_ink(&prev,&next).is_err());
    next.mask[1]=true;
    assert!(fresh_ink(&prev,&next).is_ok());
}

#[test]
fn hint_probe_rejects_blank_client() {
    let (w, h) = (40, 30);
    let mut pixels = vec![0x2b2b2b; (w*h) as usize];
    assert!(ink(&pixels,w,h,96).is_err(), "blank client must not produce a glyph crop");
    pixels[(15*w+20) as usize] = 0xf5f5f5;
    assert_eq!(ink(&pixels,w,h,96).unwrap().rect,[20,15,21,16]);
}

fn foreground_focus(hwnd: HWND, pid: u32) -> bool {
    if !owned(hwnd,pid) || unsafe{GetForegroundWindow()}!=hwnd {return false;}
    let tid=unsafe{GetWindowThreadProcessId(hwnd,null_mut())};
    let mut info=GUITHREADINFO { cbSize:std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    tid!=0 && unsafe{GetGUIThreadInfo(tid,&mut info)}!=0 && info.hwndFocus==hwnd && info.hwndActive==hwnd
}

pub(super) fn observe(pid:u32,uia:&IUIAutomation) -> io::Result<()> {
    let (bar,bar_el)=wait("owned toolbar missing",||root(pid,uia,"highlight-ink-buttons"))?;
    let regular=wait("toolbar targets missing",||targets(uia,&bar_el,pid))?;
    let g=geometry(bar,pid,&bar_el)?;
    let [bl,bt,br,bb]=g.client;
    let near=|n:i32,d:f64| (f64::from(n)-d*f64::from(g.dpi)/96.).abs()<=2.;
    let px=|dip|panel::scale(dip,g.dpi);
    need(near(br-bl,384.) && near(bb-bt,46.),"not the full toolbar")?;
    let lang=usize::from(unsafe{regular[0].CurrentName()}.map_err(other)?.to_string()==LABELS[0][1]);
    let more=wait("full row commands missing",|| {
        let all=unsafe{bar_el.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?)}.map_err(other)?;
        let mut found=[const {None};3];
        for i in 0..unsafe{all.Length()}.map_err(other)? {
            let el=unsafe{all.GetElement(i)}.map_err(other)?;
            let name=unsafe{el.CurrentName()}.map_err(other)?.to_string();
            if let Some(n)=EXTRA.iter().position(|s|s[lang]==name) {
                need(unsafe{el.CurrentProcessId()}.map_err(other)?==pid as i32 && found[n].replace(el).is_none(),"invalid toolbar target")?;
            }
        }
        Ok(found.into_iter().collect::<Option<Vec<_>>>())
    })?;
    let visible=||windows_of(pid).into_iter().filter(|&h|unsafe{IsWindowVisible(h)}!=0).collect::<Vec<_>>();
    let baseline=visible();
    let canvas=unsafe{GetWindow(bar,GW_OWNER)};
    need(owned(canvas,pid) && baseline.contains(&canvas) && baseline.contains(&bar)
        && unsafe{GetForegroundWindow()}==canvas && root(pid,uia,"highlight-ink-menu")?.is_none(),"not a clean own markup baseline")?;
    // Focus the verified toolbar without sending input to the canvas. If Windows
    // declines foreground activation or does not grant native focus, stop.
    unsafe {SetForegroundWindow(bar)};
    wait("native focus did not enter owned toolbar; no input or capture",||Ok(foreground_focus(bar,pid).then_some(())))?;
    let tbar=unsafe{GetWindowThreadProcessId(bar,null_mut())};
    let mut work=MONITORINFO{cbSize:std::mem::size_of::<MONITORINFO>() as u32,..Default::default()};
    need(unsafe{GetMonitorInfoW(MonitorFromWindow(bar,MONITOR_DEFAULTTONULL),&mut work)}!=0,"cannot get work area")?;
    let work=work.rcWork;
    let distinct=|| -> io::Result<Vec<HWND>> {
        let live=visible();
        need(baseline.iter().all(|h|live.contains(h)) && foreground_focus(bar,pid)
            && geometry(bar,pid,&bar_el)?==g,"toolbar, native focus or markup baseline changed")?;
        let extra=live.into_iter().filter(|h|!baseline.contains(h)).collect::<Vec<_>>();
        need(extra.len()<=1,"ambiguous new markup windows")?;
        Ok(extra)
    };
    let mut previous=Vec::new();
    for (from,target,key) in [(&regular[1],&regular[0],VK_LEFT),(&regular[3],&more[0],VK_RIGHT),(&more[1],&more[2],VK_RIGHT)] {
        need(foreground_focus(bar,pid),"toolbar lost focus before SetFocus")?;
        unsafe{from.SetFocus()}.map_err(other)?;
        wait("source command did not gain logical focus",||Ok((foreground_focus(bar,pid)&&focused(uia,from)?).then_some(())))?;
        let old=distinct()?;
        // Adjacent navigation through production GPUI's Win32 input path only.
        let scan=unsafe{MapVirtualKeyW(u32::from(key),MAPVK_VK_TO_VSC)};
        need(scan>0 && foreground_focus(bar,pid) && focused(uia,from)?,"focus lost before addressed arrow")?;
        let sent=Instant::now();
        let bits=(1 | (scan&255)<<16 | 1<<24) as isize;
        need(unsafe{PostMessageW(bar,WM_KEYDOWN,key as usize,bits)}!=0 && foreground_focus(bar,pid)
            && unsafe{PostMessageW(bar,WM_KEYUP,key as usize,bits|0xc0000000)}!=0,"owned arrow delivery failed")?;
        wait("logical focus did not move",||Ok((foreground_focus(bar,pid)&&focused(uia,target)?).then_some(())))?;
        // A retained HWND must be seen hidden after navigation, before reuse.
        if !old.is_empty() { wait("previous hint did not clear",||Ok(distinct()?.is_empty().then_some(())))?; }
        println!("hint target before appearance: {}",unsafe{target.CurrentName()}.map_err(other)?.to_string());
        let hint=wait("unique own hint did not appear",||Ok(distinct()?.first().copied()))?;
        need(sent.elapsed()>=Duration::from_millis(380),"hint appeared before the keyboard delay")?;
        need(owned(hint,pid) && unsafe{GetWindowThreadProcessId(hint,null_mut())}==tbar,"unexpected hint thread")?;
        let el=unsafe{uia.ElementFromHandle(ComHwnd(hint))}.map_err(other)?;
        need(unsafe{el.CurrentProcessId()}.map_err(other)?==pid as i32,"hint root is not owned")?;
        let tip=geometry(hint,pid,&el)?;
        let [l,t,r,b]=tip.client;
        let [dl,dt,dr,db]=tip.window;
        let [al,at,ar,ab]=geometry(bar,pid,target)?.row;
        let (w,h)=(r-l,b-t);
        let fits_below=bb+px(6)+h<=work.bottom-px(4);
        let min=work.left+px(4);
        let max=work.right-px(4)-w;
        need(tip.dpi==g.dpi && w>px(24) && near(h,30.) && l>=dl && r<=dr && t>=dt && b<=db
            && al>=bl && ar<=br && at>=bt && ab<=bb && al<ar && at<ab
            && min<=max && (l-(al+(ar-al-w)/2).clamp(min,max)).abs()<=2
            && t>=work.top+px(4) && b<=work.bottom-px(4)
            && if fits_below {near(t-bb,6.)} else {near(bt-b,6.)},"hint not bound to target, row, work area and DWM")?;
        let verify=|| -> io::Result<()> {
            let passive=(WS_EX_NOACTIVATE|WS_EX_TRANSPARENT) as isize;
            need(distinct()?==[hint] && focused(uia,target)? && geometry(hint,pid,&el)?==tip
                && unsafe{GetWindowLongPtrW(hint,GWL_EXSTYLE)} & passive==passive,
                "hint source, target or passive styles changed")
        };
        verify()?;
        need(unsafe{SendMessageW(hint,WM_NCHITTEST,0,0)}==HTTRANSPARENT as isize,"hint not transparent to addressed hit test")?;
        let settle=Instant::now()+Duration::from_millis(100);
        wait("hint did not settle",||{verify()?;Ok((Instant::now()>=settle).then_some(()))})?;
        let cutoff=qpc_time()?;
        let cap=Capture::start(hint).map_err(other)?;
        let (stamp,[p])=wait("no fresh hint window frame",||{verify()?;cap.patches(tip.window,[[l-dl,t-dt,r-dl,b-dt]],cutoff)})?;
        drop(cap);
        verify()?;
        let text=ink(&p,w,h,g.dpi)?;
        println!("hint pid={pid} bar={bar:p} hwnd={hint:p} locale={lang} WDA_NONE passive side={} {tip:?} target=[{al},{at},{ar},{ab}] toolbar={:?} work={:?} ink={:?} cutoff={cutoff} sample={stamp}",if fits_below{"below"}else{"above"},g.client,[work.left,work.top,work.right,work.bottom],text.rect);
        for earlier in &previous {fresh_ink(earlier,&text)?;}
        previous.push(text);
    }
    Ok(())
}
