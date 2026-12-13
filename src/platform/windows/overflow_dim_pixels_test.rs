//! Addressed secondary clicks and memory-only icon observations in More.
use super::*;
use crate::ui::{ink_menu::Choice, toolbar::Button as Item};
use gpui::AppContext;
use more::{key, until};

type Rect = [i32; 4];
const ITEMS: [Item; 3] = [Item::Shape, Item::Dim, Item::Camera];

// Search the difference, not the sun's existing rays. A slash needs a
// consistent uphill diagonal in separate height bands, not merely extra ink.
fn diagonal(off: &[u32], on: &[u32], w: usize, h: usize) -> io::Result<(usize, [usize; 3], i32)> {
    need(w > 0 && h >= 12 && off.len() == w*h && on.len() == w*h,"incompatible icon patches")?;
    let bright = |p: u32| [p&255, (p>>8)&255, (p>>16)&255].into_iter().min().unwrap();
    let mut added = Vec::new();
    let mut lost = 0;
    for y in 0..h { for x in 0..w {
        let i = y*w+x;
        if bright(off[i]) >= 145 && bright(off[i]) > bright(on[i])+45 { added.push((x as i32,y)); }
        if bright(on[i]) >= 145 && bright(on[i]) > bright(off[i])+45 { lost += 1; }
    }}
    let mut best = ([0;3],0,0,0);
    for k in 0..(w+h) as i32 {
        let points = added.iter().filter(|&&(x,y)| (x+y as i32-k).abs()<=4);
        let Some(top) = points.clone().map(|&(_,y)| y).min() else { continue; };
        let end = points.clone().map(|&(_,y)| y).max().unwrap()+1;
        // A short ray is insufficient. Divide the fitted stroke's own support,
        // not the crop: ascenders and baseline need not center it in the row.
        if (end-top)*2 < h { continue; }
        let mut bands=[0;3];
        for &(_,y) in points { bands[3*(y-top)/(end-top)]+=1; }
        if (bands.iter().min(),bands.iter().sum::<usize>()) > (best.0.iter().min(),best.0.iter().sum()) {best=(bands,k,top,end);}
    }
    let retained = on.iter().zip(off).filter(|(a,b)|bright(**a)>=145 && rgb_distance(**a,**b)<=24).count();
    println!("icon delta: added={} lost={lost}, retained={retained}, x+y={} Y=[{},{}) bands={:?}",added.len(),best.1,best.2,best.3,best.0);
    need(best.0.iter().all(|&n|n>=4) && best.0.iter().sum::<usize>()*4>=added.len()*3
        && lost<=4 && retained>=12,"difference is not one added upward slash on the retained icon")?;
    Ok((added.len(),best.0,best.1))
}

#[test]
fn f701_diagonal_rejects_stale_ray_and_wrong_direction() {
    let n=48;
    let mut on=vec![0x2b2b2b;n*n];
    for y in 20..28 {for x in 12..20 { on[y*n+x]=0xf5f5f5; }}
    assert!(diagonal(&on,&on,n,n).is_err());
    for (kind,expect) in [(0,true),(1,false),(2,false)] {
        let mut off=on.clone();
        let range=if kind==2 {20..28} else {6..42};
        for y in range {let x=if kind==1 {y} else {n-y-1}; off[y*n+x]=0xf5f5f5;}
        assert_eq!(diagonal(&off,&on,n,n).is_ok(),expect);
    }
}

struct Sample { pixels: Vec<u32>, w: usize, h: usize }

fn inspect(raw: usize, expected: Rect, cutoff: i64, muted: bool) -> io::Result<Sample> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.map_err(other)?;
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() }; } }
    let _app = Apartment;
    let _dpi = physical_thread()?;
    let pid = std::process::id();
    let hwnd = raw as HWND;
    let identify = || -> io::Result<Geometry> { unsafe {
        need(owned(hwnd,pid) && GetForegroundWindow()==hwnd,"not own foreground More")?;
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation,None,CLSCTX_INPROC_SERVER).map_err(other)?;
        let root=uia.ElementFromHandle(ComHwnd(hwnd)).map_err(other)?;
        need(root.CurrentProcessId().map_err(other)?==pid as i32
            && root.CurrentAutomationId().map_err(other)?.to_string()=="highlight-ink-menu"
            && root.CurrentName().map_err(other)?.to_string()=="More","wrong More root")?;
        let active=uia.GetFocusedElement().map_err(other)?;
        let all=root.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut rows=Vec::new();
        for i in 0..all.Length().map_err(other)? {
            let e=all.GetElement(i).map_err(other)?;
            let kind=e.CurrentControlType().map_err(other)?;
            if kind==UIA_TitleBarControlTypeId {continue;}
            let idx=rows.len();
            let names=["Shape outline and fill","Dimming","Take a screenshot (Win+Shift+S)"];
            need(kind==UIA_MenuItemControlTypeId && names.get(idx).is_some_and(|&n| e.CurrentName().is_ok_and(|a|a.to_string()==n))
                && e.CurrentProcessId().map_err(other)?==pid as i32 && e.CurrentIsEnabled().map_err(other)?.as_bool()
                && uia.CompareElements(&active,&e).map_err(other)?.as_bool()==(idx==1)
                && e.CurrentHasKeyboardFocus().map_err(other)?.as_bool()==(idx==1),"unexpected More item or focus")?;
            rows.push(e);
        }
        need(rows.len()==3,"ambiguous More item count")?;
        let g=geometry(hwnd,pid,&rows[1])?;
        // UIA's integer screen RECT is a cross-check; keep the crop tied to the
        // offset from the measured GPUI client rather than shifting it to UIA.
        need(g.row.into_iter().zip(expected).all(|(a,b)|(a-b).abs()<=2),
            &format!("Dim UIA bounds {:?} do not match painted target {expected:?}",g.row))?;
        Ok(g)
    }};
    let g=identify()?;
    let [l,t,r,b]=g.client;
    let [a,c,d,e]=g.window;
    let [x,y,z,v]=expected;
    need(g.dpi==216 && (r-l,b-t)==(491,281) && l>=a && t>=c && r<=d && b<=e
        && x>=l && y>=t && z<=r && v<=b && v-y>=panel::scale(32,g.dpi)-1 && z-x>=450,"unexpected F701 client/DWM/target extent")?;
    // Central 28 DIP of row height and left 31 DIP: no text or outline.
    let clip=[x-a+10,y-c+6,x-a+69,v-c-6];
    let capture=Capture::start(hwnd).map_err(other)?;
    let (stamp,[pixels])=wait("no fresh F701 icon sample",||{
        need(identify()?==g,"More changed during WGC")?;
        capture.patches(g.window,[clip],cutoff)
    })?;
    drop(capture);
    need(identify()?==g,"More changed after WGC")?;
    println!("F701 muted={muted} pid={pid} HWND={hwnd:p} {g:?} clip(DWM)={clip:?} cutoff={cutoff} stamp={stamp}");
    Ok(Sample {pixels,w:(clip[2]-clip[0]) as usize,h:(clip[3]-clip[1]) as usize})
}

fn veil(hwnd: HWND, muted: bool, session: isize) -> io::Result<()> {
    let mut alpha=255;
    let mut flags=0;
    need(owned(hwnd,std::process::id()) && unsafe{IsWindowVisible(hwnd)!=0
        && GetLayeredWindowAttributes(hwnd,null_mut(),&mut alpha,&mut flags)!=0} && flags&LWA_ALPHA!=0,
        "not the owned visible layered veil")?;
    let state=STATE.with_borrow(|s|(s.veil,s.applied_dim,s.saved_dim,s.veil_muted,s.active,s.camera_notice));
    println!("F701 veil HWND={hwnd:p} state={state:?} alpha={alpha}");
    need(state==(hwnd,30,30,muted,true,false) && alpha==if muted {0} else {76}
        && ink_windows::session()==session,"veil alpha or retained dim/session differs")
}

async fn fixture(mut cx: gpui::AsyncApp) -> io::Result<()> {
    need(STATE.with_borrow(|s|s.host.is_null() && !s.active && s.preferences.is_null() && s.draft_folder.is_none()
        && s.draft_folder_read_error.is_none() && s.capture_privacy.setting_state()==(false,false))
        && !settings_window::command_fixture::installed() && settings_window::CAPTURE_OPERATION.with_borrow(Option::is_none),"not a clean real-policy fixture")?;
    need(Item::Dim.spec(settings_window::language()).1=="Dimming","this probe requires EN")?;
    let instance=unsafe{GetModuleHandleW(null_mut())};
    let class=WNDCLASSW{hInstance:instance,lpfnWndProc:Some(window_proc),lpszClassName:CLASS,..Default::default()};
    need(unsafe{RegisterClassW(&class)}!=0,"cannot register owned host")?;
    let host=OwnedWindow::new(instance,WS_EX_TOOLWINDOW,null_mut(),false,(0,0,0,0))?;
    let windows=Windows::create(instance,30)?;
    STATE.with_borrow_mut(|s|s.host=host.0);
    let result=async {
        settings_window::show(&mut cx).map_err(io::Error::other)?;
        dimming_endpoints::toggle(&mut cx,STATE.with_borrow(|s|s.preferences),false).await?;
        settings_window::close(settings_window::capture_fixture_generation());
        let work=unsafe {
            let monitor=MonitorFromPoint(POINT::default(),MONITOR_DEFAULTTOPRIMARY);
            let mut info=MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
            need(GetMonitorInfoW(monitor,&mut info)!=0 && info.rcWork.right-info.rcWork.left>=701
                && info.rcWork.bottom-info.rcWork.top>=560,"F701 does not fit current display")?;
            RECT{right:info.rcWork.left+701,..info.rcWork}
        };
        let poll=cx.clone();
        let rect=|r:RECT|[r.left,r.top,r.right,r.bottom];
        TEST_TOOLBAR_WORK_AREA.set(Some(work));
        windows.toggle();
        let bar=until(&poll,"no own F701 toolbar",|| {
            let h=ink_windows::buttons_hwnd();
            Ok((owned(h,std::process::id()) && ink_windows::toolbar_anchor(h,Item::More).is_ok()).then_some(h))
        }).await?;
        unsafe{SendMessageW(host.0,WM_SETTINGCHANGE,0,0)};
        until(&poll,"F701 work area not shared",||{
            let r=ink_windows::client_screen_rect(bar)?;
            let g=ink_windows::test_popup_work_area(ink_windows::toolbar_anchor(bar,Item::More)?)?;
            Ok((rect(g)==rect(work) && r.right-r.left==601 && r.bottom-r.top==95 && unsafe{GetDpiForWindow(bar)}==216).then_some(()))
        }).await?;
        let session=ink_windows::session();
        let history=STATE.with_borrow(|s|s.drawing.history_counts());
        veil(windows.veil.0,false,session)?;
        need(ink_windows::focus_toolbar(Item::More),"cannot focus own More")?;
        let toolbar=ink_windows::buttons_handle().ok_or_else(||io::Error::other("missing toolbar"))?;
        key(&mut cx,toolbar.into(),"enter")?;
        let mut previous=null_mut();
        let mut samples=Vec::new();
        for phase in 0..3 {
            // Let the normal entrance settle before binding both the addressed click
            // and the later raster to the same published location.
            poll.background_executor().timer(Duration::from_millis(240)).await;
            let muted=phase==1;
            let (menu,hwnd,target)=until(&poll,"no new active More with expected Dim focus and complete target",||{
                let Some(menu)=ink_windows::test_popup_handle() else {return Ok(None);};
                let (hwnd,items,focus,bounds,enabled)=menu.update(&mut cx,|v,w,_|{
                    (settings_window::hwnd(w),v.overflow_commands(),v.focused_choice(w),v.painted_choice_bounds(Choice::Overflow(Item::Dim)),
                     matches!(v.menu(),crate::ui::ink_menu::Menu::Overflow{dim_enabled:true,..}))
                }).map_err(io::Error::other)?;
                let (Some(hwnd),Some(bounds))=(hwnd,bounds) else {return Ok(None);};
                if hwnd==previous || unsafe{GetForegroundWindow()!=hwnd || GetFocus()!=hwnd} {return Ok(None);}
                need(owned(hwnd,std::process::id()) && enabled!=muted
                    && items.is_some_and(|a|a.into_iter().flatten().eq(ITEMS)),"unexpected current More identity or dim state")?;
                need(focus==Some(Choice::Overflow(if phase==0 {Item::Shape}else{Item::Dim})),"wrong logical focus after reopening")?;
                if bounds.client_size!=[491.,281.] || bounds.dpi!=216. {return Ok(None);}
                let card=ink_windows::client_screen_rect(hwnd)?;
                let [l,t,r,b]=bounds.edges.map(|x|x.round() as i32);
                need(l>0 && t>0 && r<491 && b<281 && r-l>450 && b-t>=panel::scale(32,216)-1,
                    &format!("Dim target clipped or ambiguous: {:?}",[l,t,r,b]))?;
                Ok(Some((menu,hwnd,[card.left+l,card.top+t,card.left+r,card.top+b])))
            }).await?;
            let card=ink_windows::client_screen_rect(hwnd)?;
            let row=ink_windows::client_screen_rect(bar)?;
            need(work.right-card.right==9 && card.left>=work.left && card.top-row.bottom==14 && card.bottom<=work.bottom,
                "More not aligned in the common test area")?;
            veil(windows.veil.0,muted,session)?;
            if phase!=0 {
                poll.background_executor().timer(Duration::from_millis(240)).await;
                let raw=hwnd as usize;
                let cutoff=qpc_time()?;
                let (tx,rx)=std::sync::mpsc::channel();
                let job=thread::spawn(move||{let _=tx.send(inspect(raw,target,cutoff,muted));});
                let report=loop {
                    match rx.try_recv() {
                        Ok(value)=>break value,
                        Err(std::sync::mpsc::TryRecvError::Empty)=>poll.background_executor().timer(Duration::from_millis(12)).await,
                        Err(std::sync::mpsc::TryRecvError::Disconnected)=>break Err(io::Error::other("icon worker disconnected")),
                    }
                };
                job.join().map_err(|_|io::Error::other("icon worker panicked"))?;
                samples.push(report?);
                veil(windows.veil.0,muted,session)?;
            }
            need(STATE.with_borrow(|s|s.drawing.history_counts())==history && ink_windows::buttons_hwnd()==bar,"drawing or toolbar changed")?;
            if phase<2 {
                need(ink_windows::test_popup_handle()==Some(menu) && owned(hwnd,std::process::id())
                    && unsafe{GetForegroundWindow()==hwnd && GetFocus()==hwnd},"not the live focused More before click")?;
                let x=(target[0]+target[2])/2-card.left;
                let y=(target[1]+target[3])/2-card.top;
                let pack=(u32::from(x as u16)|(u32::from(y as u16)<<16)) as isize;
                println!("F701 addressed right click {phase} on {hwnd:p}: ({x},{y}) target={target:?}");
                unsafe{SendMessageW(hwnd,WM_RBUTTONDOWN,2,pack);SendMessageW(hwnd,WM_RBUTTONUP,0,pack);}
                previous=hwnd;
            } else {
                need(samples[0].w==samples[1].w && samples[0].h==samples[1].h,"icon crops are not comparable")?;
                diagonal(&samples[0].pixels,&samples[1].pixels,samples[0].w,samples[0].h)?;
                key(&mut cx,menu.into(),"escape")?;
                until(&poll,"Esc did not return to More",||Ok((ink_windows::test_popup_handle().is_none()
                    && ink_windows::test_toolbar_has_focus(Item::More)).then_some(()))).await?;
            }
        }
        Ok(())
    }.await;
    TEST_TOOLBAR_WORK_AREA.set(None);
    windows.hide();
    let restored=async {
        if STATE.with_borrow(|s|s.capture_privacy.setting_state())==(true,false) {
            settings_window::show(&mut cx).map_err(io::Error::other)?;
            dimming_endpoints::toggle(&mut cx,STATE.with_borrow(|s|s.preferences),true).await?;
        }
        need(STATE.with_borrow(|s|s.capture_privacy.setting_state())==(false,false),"real Off not restored")?;
        println!("F701 settings Off restored after capture closed");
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
#[ignore = "capture only own More menu in memory; idle desktop only"]
fn f701_dim_right_click_in_memory() {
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
    result.take().expect("F701 dim fixture did not finish").unwrap();
}
