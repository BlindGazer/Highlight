//! Raster controls for real overflow menus with test-only work-area bounds.
use super::*;
use crate::ui::{ink_menu::Choice, toolbar::Button as Item};

type Bounds = [i32; 4];

#[derive(Debug, PartialEq, Eq)]
struct RowInk {
    icon: usize,
    text: Vec<[i32; 2]>,
    focus: [bool; 4],
}

fn scan(pixels: &[u32], w: i32, h: i32, row: Bounds, dpi: u32) -> io::Result<RowInk> {
    let px = |d| panel::scale(d, dpi);
    let [l,t,r,b] = row;
    need(w > 0 && h > 0 && pixels.len() == (w*h) as usize && l >= 0 && t >= 0 && r <= w && b <= h
        && r-l >= px(90) && b-t >= px(30), "overflow row has invalid sample bounds")?;
    let at = |x,y| pixels[(y*w+x) as usize];
    let surface = at(w/2,px(2));
    let (text, focus) = match surface {
        0x2b2b2b => (0xf5f5f5, 0xffffff),
        0xffffff => (0x1b1b1b, 0x111111),
        _ => return Err(io::Error::other(format!("unknown More surface #{surface:06x}"))),
    };
    let ink = |x,y| rgb_distance(at(x,y),text) < rgb_distance(at(x,y),surface);
    let (a,z) = (t+px(4),b-px(4));
    // The icon slot spans x=8..32 DIP; labels begin after the 8 DIP gap.
    let mut icon = 0;
    let mut lines: Vec<[i32;2]> = Vec::new();
    for y in a..z {
        icon += (l+px(8)..l+px(32)).filter(|&x|ink(x,y)).count();
        if (l+px(40)..r-px(5)).filter(|&x|ink(x,y)).count() >= 2 {
            match lines.last_mut() {
                Some(line) if line[1] == y => line[1] += 1,
                _ => lines.push([y,y+1]),
            }
        }
    }
    // Separate text-line bands from small gaps between parts of glyphs.
    let mut merged: Vec<[i32;2]> = Vec::new();
    for [top,bottom] in lines {
        match merged.last_mut() {
            Some(line) if top-line[1] <= px(2) => line[1]=bottom,
            _ => merged.push([top,bottom]),
        }
    }
    let (x,y) = (r-px(18),(t+b)/2);
    let line = |x,y| rgb_distance(at(x,y),focus)<=9;
    let d = px(3);
    Ok(RowInk { icon, text:merged, focus:[
        (l..l+d).any(|x|line(x,y)), (r-d..r).any(|x|line(x,y)),
        (t..t+d).any(|y|line(x,y)), (b-d..b).any(|y|line(x,y)),
    ] })
}

fn check(ink: &RowInk, row: Bounds, dpi: u32, expected_focus: bool, lines: usize) -> io::Result<()> {
    let px=|n| panel::scale(n,dpi);
    let [_,t,_,b]=row;
    need(ink.icon >= 12 && ink.text.len() == lines
        && ink.text.iter().all(|&[u,v]|u>t+px(4) && v<b-px(4) && v-u>=px(5))
        && b-t+2>=px(10+16*lines as i32) && ink.focus == [expected_focus;4],
        &format!("More row {row:?}: missing or cut content/focus: {ink:?}"))
}

#[test]
fn more_raster_rejects_missing_label_second_line_and_cut_focus() {
    let (w,h,row)=(218,54,[5,5,213,49]);
    let make=|lines:usize,bottom:bool| {
        let mut p=vec![0x2b2b2b;(w*h) as usize];
        let mut put=|x,y,c| p[(y*w+x) as usize]=c;
        for y in 20..32 {for x in 16..28 {put(x,y,0xf5f5f5);}}
        for (top,bottom) in [(13,23),(29,39)].into_iter().take(lines) {
            for y in top..bottom {for x in 53..120 {put(x,y,0xf5f5f5);}}
        }
        for y in 5..49 {put(5,y,0xffffff);put(212,y,0xffffff);}
        for x in 5..213 {put(x,5,0xffffff);if bottom {put(x,48,0xffffff);}}
        p
    };
    for (lines,bottom,result) in [(2,true,true),(1,true,false),(0,true,false),(2,false,false)] {
        let ink=scan(&make(lines,bottom),w,h,row,96).unwrap();
        assert_eq!(ink.text.len(),lines);
        assert_eq!(check(&ink,row,96,true,2).is_ok(),result);
    }
}

pub(super) async fn until<T>(cx: &gpui::AsyncApp, failure: &str, mut inspect: impl FnMut()->io::Result<Option<T>>) -> io::Result<T> {
    let end = Instant::now()+Duration::from_secs(4);
    loop {
        if let Some(value)=inspect()? {return Ok(value);}
        need(Instant::now()<end,failure)?;
        cx.background_executor().timer(Duration::from_millis(12)).await;
    }
}

pub(super) fn key(cx: &mut gpui::AsyncApp, view: gpui::AnyWindowHandle, key: &str) -> io::Result<()> {
    let handled=view.update(cx, |_,w,app| {
        settings_window::hwnd(w).is_some_and(|h|owned(h,std::process::id()) && unsafe{GetForegroundWindow()==h && GetFocus()==h})
            && w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(),app)
    }).map_err(io::Error::other)?;
    need(handled,"addressed More key not delivered to verified window")
}

fn inspect(raw: usize, names: &[&str], focus: usize) -> io::Result<()> {
    unsafe{CoInitializeEx(None,COINIT_MULTITHREADED).ok()}.map_err(other)?;
    struct Apartment;
    impl Drop for Apartment {fn drop(&mut self){unsafe{CoUninitialize()};}}
    let _app=Apartment;
    let _dpi=physical_thread()?;
    let pid=std::process::id();
    let hwnd=raw as HWND;
    let identify=|| -> io::Result<(Geometry,Vec<Bounds>)> {
        need(owned(hwnd,pid) && unsafe{GetForegroundWindow()}==hwnd,"More is not own foreground window")?;
        unsafe {
            let uia:IUIAutomation=CoCreateInstance(&CUIAutomation,None,CLSCTX_INPROC_SERVER).map_err(other)?;
            let root=uia.ElementFromHandle(ComHwnd(hwnd)).map_err(other)?;
            need(root.CurrentProcessId().map_err(other)?==pid as i32 && root.CurrentAutomationId().map_err(other)?.to_string()=="highlight-ink-menu"
                && matches!(root.CurrentName().map_err(other)?.to_string().as_str(),"More"|"Ещё"),"wrong More root")?;
            let children=root.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
            let mut rows=Vec::new();
            let active=uia.GetFocusedElement().map_err(other)?;
            for i in 0..children.Length().map_err(other)? {
                let el=children.GetElement(i).map_err(other)?;
                if el.CurrentControlType().map_err(other)?!=UIA_MenuItemControlTypeId {continue;}
                let index=rows.len();
                need(names.get(index).is_some_and(|&name|el.CurrentName().is_ok_and(|actual|actual.to_string()==name))
                    && el.CurrentIsEnabled().map_err(other)?.as_bool() && el.CurrentProcessId().map_err(other)?==pid as i32
                    && uia.CompareElements(&el,&active).map_err(other)?.as_bool()==(index==focus),"wrong More command or logical focus")?;
                let r=el.CurrentBoundingRectangle().map_err(other)?;
                rows.push([r.left,r.top,r.right,r.bottom]);
            }
            need(rows.len()==names.len(),"wrong More row count")?;
            Ok((geometry(hwnd,pid,&root)?,rows))
        }
    };
    let (g,rows)=identify()?;
    let [l,t,r,b]=g.client;
    let [a,c,d,e]=g.window;
    let (w,h)=(r-l,b-t);
    let near=|n:i32,f:i32| (n-panel::scale(f,g.dpi)).abs()<=2;
    let rows_local=rows.iter().map(|&[x,y,r,b]|[x-l,y-t,r-l,b-t]).collect::<Vec<_>>();
    need(g.dpi==216 && near(w,218) && l>=a && t>=c && r<=d && b<=e && h>0
        && rows_local.iter().all(|&[x,y,r,b]|x>=0 && r<=w && y>=0 && b<=h && x<r && y<b)
        && rows_local.windows(2).all(|r|r[0][3]<=r[1][1]),"More DWM mapping or row bounds ambiguous")?;
    let cutoff=qpc_time()?;
    let capture=Capture::start(hwnd).map_err(other)?;
    let (stamp,[pixels])=wait("no fresh More sample",|| {
        let (current, current_rows) = identify()?;
        need(current==g && current_rows==rows,"More changed during WGC")?;
        capture.patches(g.window,[[l-a,t-c,r-a,b-c]],cutoff)
    })?;
    drop(capture);
    let (actual,actual_rows)=identify()?;
    need(actual==g && actual_rows==rows,"More changed after WGC")?;
    println!("More hwnd={hwnd:p} {g:?} cutoff={cutoff} sample={stamp} names={names:?}");
    // Only the missing measurement: F701 camera focus and card bottom, in
    // the empty strip to the right of its caption. Do not repeat F702 raster.
    let row=rows_local[focus];
    let px=|n|panel::scale(n,g.dpi);
    let at=|x,y|pixels[(y*w+x) as usize];
    let x=row[2]-px(18);
    let surface=at(x,px(3));
    let (focus_tone,border_tone)=match surface {
        0x2b2b2b=>(0xffffff,0x494949),
        0xffffff=>(0x111111,0xdbdbdb),
        _=>return Err(io::Error::other("unknown More background")),
    };
    let read=|x| -> io::Result<([i32;2],[i32;2],[i32;2])> {
        let closer=|y,tone|rgb_distance(at(x,y),tone)<rgb_distance(at(x,y),surface);
        let end=(h-2..h).rev().find(|&y|closer(y,border_tone)).ok_or_else(||io::Error::other("missing card rim"))?+1;
        let border=(h-px(5)..end).rev().find(|&y|!closer(y,border_tone)).ok_or_else(||io::Error::other("unbounded card rim"))?+1;
        let span=|range:std::ops::Range<i32>| -> io::Result<[i32;2]> {
            let hits=range.filter(|&y|closer(y,focus_tone)).collect::<Vec<_>>();
            let (&a,&b)=hits.first().zip(hits.last()).ok_or_else(||io::Error::other("missing straight focus edge"))?;
            need(b-a+1==hits.len() as i32,"focus edge is not a single run")?;
            Ok([a,b+1])
        };
        let upper=span(row[1]-px(4)..row[1]+px(5))?;
        let lower=span(row[3]-px(5)..border)?;
        Ok((upper,lower,[border,end]))
    };
    need(focus==2 && row[1]>=px(4) && row[3]+px(5)<=h && x>row[0]+px(40),"F701 focus scan band is ambiguous")?;
    let (top,bottom,rim)=read(x)?;
    for x in [x-px(4),x+px(4)] {need(read(x)?==(top,bottom,rim),"F701 edge profiles disagree")?;}
    let ink=scan(&pixels,w,h,row,g.dpi)?;
    println!("F701 row={row:?} focus top={top:?} bottom={bottom:?} rim={rim:?} visible height={} clean/outer fields={}/{} px {ink:?}",
        bottom[1]-top[0],rim[0]-bottom[1],rim[1]-bottom[1]);
    check_f701(&ink,row,g.dpi,top[0],bottom[1],rim)
}

fn check_f701(ink: &RowInk, row: Bounds, dpi: u32, top: i32, bottom: i32, rim: [i32;2]) -> io::Result<()> {
    // The new caption need not wrap like the old caption. Keep the focus
    // edges bound to the actual target and the r3 bottom margins.
    need(!ink.text.is_empty(), "F701 caption is missing")?;
    check(ink,row,dpi,true,ink.text.len())?;
    let near=|actual:i32,dip:i32|(actual-panel::scale(dip,dpi)).abs()<=2;
    need((top-row[1]).abs()<=2 && (bottom-row[3]).abs()<=2
        && near(rim[0]-bottom,4) && near(rim[1]-bottom,5),"F701 focus span or bottom field differs from r3")
}

#[test]
fn more_f701_rejects_old_bottom_regardless_of_caption_wrapping() {
    let ink=RowInk{icon:726,text:vec![[183,210],[219,246]],focus:[true;4]};
    assert!(check_f701(&ink,[10,163,478,269],216,165,270,[279,281]).is_ok());
    assert!(check_f701(&ink,[10,163,478,257],216,166,257,[279,281]).is_err());
    let ink=RowInk{icon:726,text:vec![[185,211]],focus:[true;4]};
    assert!(check_f701(&ink,[10,163,478,236],216,165,237,[246,248]).is_ok());
    assert!(check_f701(&ink,[10,163,478,236],216,165,224,[246,248]).is_err());
}

async fn fixture(mut cx: gpui::AsyncApp) -> io::Result<()> {
    need(STATE.with_borrow(|s| s.host.is_null() && !s.active && s.preferences.is_null() && s.draft_folder.is_none()
        && s.draft_folder_read_error.is_none() && s.capture_privacy.setting_state()==(false,false))
        && !settings_window::command_fixture::installed() && settings_window::CAPTURE_OPERATION.with_borrow(Option::is_none),"not a clean real-policy fixture")?;
    need(Item::Camera.spec(settings_window::language()).1 == "Save screenshot",
        "F701 must exercise the current EN camera command")?;
    let instance=unsafe{GetModuleHandleW(null_mut())};
    let class=WNDCLASSW{hInstance:instance,lpfnWndProc:Some(window_proc),lpszClassName:CLASS,..Default::default()};
    need(unsafe{RegisterClassW(&class)}!=0,"cannot register owned host")?;
    let host=OwnedWindow::new(instance,WS_EX_TOOLWINDOW,null_mut(),false,(0,0,0,0))?;
    STATE.with_borrow_mut(|s|s.host=host.0);
    let windows=Windows::create(instance,settings::DEFAULT)?;
    let result=async {
        settings_window::show(&mut cx).map_err(io::Error::other)?;
        let prefs=STATE.with_borrow(|s|s.preferences);
        dimming_endpoints::toggle(&mut cx,prefs,false).await?;
        settings_window::close(settings_window::capture_fixture_generation());
        let area=unsafe {
            let monitor=MonitorFromPoint(POINT::default(),MONITOR_DEFAULTTOPRIMARY);
            let mut info=MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
            need(GetMonitorInfoW(monitor,&mut info)!=0,"no monitor work area")?;
            info.rcWork
        };
        need(area.right-area.left>=701 && area.bottom-area.top>=560,"fixture cannot fit on current work area")?;
        for (width,client_width) in [(701,601),(500,439)] {
            let poll=cx.clone();
            let work=RECT{right:area.left+width,..area};
            TEST_TOOLBAR_WORK_AREA.set(Some(work));
            if width==701 {windows.toggle();}
            let edges=|r:RECT|[r.left,r.top,r.right,r.bottom];
            let anchor=||ink_windows::toolbar_anchor(ink_windows::buttons_hwnd(),Item::More);
            let initial_anchor=until(&poll,"missing More anchor before work-area notification",||Ok(anchor().ok())).await?;
            let original=ink_windows::test_popup_work_area(initial_anchor)?;
            // On initial entry only the row gets the injected work area. Use
            // the regular notification path to distribute it to the menu too.
            unsafe{SendMessageW(host.0,WM_SETTINGCHANGE,0,0)};
            println!("More width={width} requested={:?} menu area before notification={:?}",edges(work),edges(original));
            let toolbar=until(&poll,"fixture toolbar did not reach target width",||{
                let h=ink_windows::buttons_hwnd();
                if !owned(h,std::process::id()) {return Ok(None);}
                let r=ink_windows::client_screen_rect(h)?;
                let Ok(a)=ink_windows::toolbar_anchor(h,Item::More) else {return Ok(None);};
                Ok((r.right-r.left==client_width && unsafe{GetDpiForWindow(h)}==216
                    && edges(ink_windows::test_popup_work_area(a)?)==edges(work)).then_some(h))
            }).await?;
            let anchor=ink_windows::toolbar_anchor(toolbar,Item::More)?;
            let effective=ink_windows::test_popup_work_area(anchor)?;
            need(edges(effective)==edges(work),"menu and toolbar use different work areas")?;
            need(ink_windows::focus_toolbar(Item::More),"cannot focus own More button")?;
            let bar=ink_windows::buttons_handle().ok_or_else(||io::Error::other("missing toolbar view"))?;
            key(&mut cx,bar.into(),"enter")?;
            let menu=until(&poll,"More did not open",||Ok(ink_windows::test_popup_handle())).await?;
            let mut expected=vec![Item::Shape,Item::Dim,Item::Camera];
            if width==500 { expected.extend([Item::Ellipse,Item::Rectangle]); }
            let read=|cx:&mut gpui::AsyncApp|menu.update(cx,|v,w,_|(v.overflow_commands(),v.focused_choice(w),settings_window::hwnd(w))).map_err(io::Error::other);
            let (items,first,hwnd)=read(&mut cx)?;
            need(items.is_some_and(|a|a.into_iter().flatten().eq(expected.iter().copied())) && first==Some(Choice::Overflow(Item::Shape)),"More composition/initial focus differs")?;
            let hwnd=hwnd.ok_or_else(||io::Error::other("missing own More HWND"))?;
            let r=ink_windows::client_screen_rect(toolbar)?;
            let card=ink_windows::client_screen_rect(hwnd)?;
            let margins=[card.left-work.left,work.right-card.right];
            let px=|n|panel::scale(n,216);
            println!("More work width={width}, requested/effective={:?}/{:?}, row={:?}, menu={:?}, margins={margins:?}",
                edges(work),edges(effective),edges(r),edges(card));
            need(r.left>=work.left && r.right<=work.right && r.top>=work.top && r.bottom<=work.bottom
                && margins.into_iter().min()==Some(px(4)) && card.top-r.bottom==px(6) && card.bottom<=work.bottom,
                "More client must fit the shared work area and retain the right-edge margin")?;
            if width==701 {
                let focus=2;
                for _ in 0..focus { key(&mut cx,menu.into(),"down")?; }
                need(read(&mut cx)?.1==Some(Choice::Overflow(expected[focus])),"More model focus did not move")?;
                // Give the entrance its normal progression, independent of expected pixels.
                cx.background_executor().timer(Duration::from_millis(240)).await;
                let language=settings_window::language();
                let names=expected.iter().map(|button|button.spec(language).1).collect::<Vec<_>>();
                let raw=hwnd as usize;
                let (tx,rx)=std::sync::mpsc::channel();
                let worker=std::thread::spawn(move||{let _=tx.send(inspect(raw,&names,focus));});
                // Pump the GUI for UIA calls; collect the worker before changing windows or policy.
                let response=loop {
                    match rx.try_recv() {
                        Ok(result)=>break result,
                        Err(std::sync::mpsc::TryRecvError::Empty)=>poll.background_executor().timer(Duration::from_millis(12)).await,
                        Err(std::sync::mpsc::TryRecvError::Disconnected)=>break Err(io::Error::other("More raster worker disconnected")),
                    }
                };
                worker.join().map_err(|_|io::Error::other("More raster worker panicked"))?;
                response?;
            } else {
                let target_bounds=|cx:&mut gpui::AsyncApp,item|menu.update(cx,|v,_,_|v.painted_choice_bounds(Choice::Overflow(item))).map_err(io::Error::other);
                let initial=[Item::Camera,Item::Ellipse,Item::Rectangle];
                let bounds=until(&poll,"F500 targets were not published",||{
                    let mut out=Vec::new();
                    for item in initial {
                        let Some(r)=target_bounds(&mut cx,item)? else {return Ok(None);};
                        out.push(r);
                    }
                    let client=[f64::from(card.right-card.left),f64::from(card.bottom-card.top)];
                    need(out.iter().all(|r|r.client_size==client && r.dpi==216.),"F500 bounds reported for another client")?;
                    Ok(Some(out.into_iter().map(|r|r.edges).collect::<Vec<_>>()))
                }).await?;
                let contained=|[l,t,r,b]:[f64;4]|l>=0. && t>=0. && r<=f64::from(card.right-card.left)
                    && b<=f64::from(card.bottom-card.top) && (r-l-f64::from(card.right-card.left-px(10))).abs()<=2.;
                need(bounds.iter().all(|&r|contained(r)) && bounds.windows(2).all(|r|r[0][3]<=r[1][1])
                    && bounds.iter().zip([47,34,34]).all(|(r,dip)|(r[3]-r[1]-f64::from(px(dip))).abs()<=2.),
                    &format!("F500 camera/ellipse/rectangle targets overlap or are clipped: {bounds:?}"))?;
                for item in expected.iter().skip(1) {
                    key(&mut cx,menu.into(),"down")?;
                    need(read(&mut cx)?.1==Some(Choice::Overflow(*item)),"F500 focus did not reach its next target")?;
                }
                println!("F500 whole targets Camera/Ellipse/Rectangle={bounds:?}; all reached by addressed Down, no capture");
            }
            key(&mut cx,menu.into(),"escape")?;
            until(&poll,"More did not close to its own anchor",||Ok((ink_windows::test_popup_handle().is_none()
                && ink_windows::test_toolbar_has_focus(Item::More) && unsafe{IsWindow(hwnd)==0}).then_some(()))).await?;
        }
        Ok(())
    }.await;
    TEST_TOOLBAR_WORK_AREA.set(None);
    // Observe workers close their capture before returning; retire all markup before policy rollback.
    windows.hide();
    let restored=async {
        if STATE.with_borrow(|s|s.capture_privacy.setting_state())==(true,false) {
            settings_window::show(&mut cx).map_err(io::Error::other)?;
            let prefs=STATE.with_borrow(|s|s.preferences);
            dimming_endpoints::toggle(&mut cx,prefs,true).await?;
        }
        need(STATE.with_borrow(|s|s.capture_privacy.setting_state())==(false,false),"real Off not restored")?;
        println!("More Off restored after capture closed");
        Ok(())
    }.await;
    settings_window::close(settings_window::capture_fixture_generation());
    STATE.with_borrow_mut(|s|s.host=null_mut());
    drop(windows);
    drop(host);
    unsafe{UnregisterClassW(CLASS,instance)};
    result.and(restored)
}

#[test]
#[ignore = "own More window WGC with test-only work area; idle desktop only"]
fn more_threshold_pixels_in_memory() {
    let _instance=crate::first_instance(w!("Local\\Highlight.Desktop.Instance")).unwrap().expect("existing Highlight instance");
    assert_ne!(unsafe{SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)},0);
    let result=std::rc::Rc::new(RefCell::new(None));
    let output=result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move|cx| {
        settings_window::create(cx).expect("GPUI keepalive");
        UI.replace(Some(cx.to_async()));
        cx.spawn(async move|cx| {
            output.replace(Some(fixture(cx.clone()).await));
            let _=cx.update(|app|app.quit());
        }).detach();
    });
    UI.replace(None);
    result.take().expect("More fixture did not finish").unwrap();
}
