//! Inspect the actual toolbar after committing a hidden tool, not a preset layout.
use super::*;
use crate::ui::{ink_menu::Choice, toolbar::Button as Item};
use gpui::AppContext;
use more::{key, until};

type Rect = [i32; 4];
const BEFORE: [Item; 5] = [Item::Pen, Item::Marker, Item::Palette, Item::Width, Item::More];
const AFTER: [Item; 5] = [Item::Pen, Item::Ellipse, Item::Palette, Item::Width, Item::More];
const HIDDEN_BEFORE: [Item; 5] = [Item::Shape, Item::Dim, Item::Camera, Item::Ellipse, Item::Rectangle];
const HIDDEN_AFTER: [Item; 5] = [Item::Shape, Item::Dim, Item::Camera, Item::Rectangle, Item::Marker];

#[derive(Debug)]
struct Ink { ring: [bool; 5], selection: bool, focus: [bool; 4] }

fn scan(p: &[u32], w: i32, h: i32, [l,t,r,b]: Rect, selected: bool) -> io::Result<Ink> {
    need(w>0 && h>0 && p.len()==(w*h) as usize && l>=0 && t>=0 && r<=w && b<=h
        && r-l==72 && b-t==72, "F500 row raster or target bounds invalid")?;
    let at=|x,y|p[(y*w+x) as usize];
    let (x,y)=((l+r)/2,(t+b)/2);
    let bg=at(l+9,y);
    need(bg==if selected {0x163a56} else {0x2b2b2b},"unexpected F500-oval EN dark face")?;
    let accent=|x,y|rgb_distance(at(x,y),0x79bcff)<rgb_distance(at(x,y),bg);
    let edge=|x,y|rgb_distance(at(x,y),0xffffff)<18;
    // The circle has cardinal arcs around a hollow center; a stale highlighter
    // lacks the center of its open top, and its silhouette is asymmetric.
    let arc=|dx,dy|(-2..=2).any(|a|(-2..=2).any(|b|accent(x+dx+a,y+dy+b)));
    let ring=[arc(0,-21),arc(21,0),arc(0,21),arc(-21,0),!arc(0,0)];
    let selection=(b-16..b-5).any(|y| (x-9..=x+9).all(|x|accent(x,y))
        && !accent(x-23,y) && !accent(x+23,y));
    let focus=[(l..l+6).any(|x|edge(x,y)),(r-6..r).any(|x|edge(x,y)),
        (t..t+6).any(|y|edge(x,y)),(b-6..b).any(|y|edge(x,y))];
    Ok(Ink{ring,selection,focus})
}

fn check(pen: &Ink, ellipse: &Ink) -> io::Result<()> {
    need(!pen.selection && pen.focus==[false;4] && ellipse.ring==[true;5]
        && ellipse.selection && ellipse.focus==[true;4], "old icon, stale selection or missing independent focus")
}

#[test]
fn oval_probe_rejects_missing_arc_stale_selection_and_missing_focus() {
    let ink=|ring,selection,focus|Ink{ring,selection,focus};
    let pen=ink([false;5],false,[false;4]);
    let ellipse=ink([true;5],true,[true;4]);
    assert!(check(&pen,&ellipse).is_ok());
    assert!(check(&pen,&ink([false,true,true,true,true],true,[true;4])).is_err());
    assert!(check(&ink([false;5],true,[false;4]),&ellipse).is_err());
    assert!(check(&pen,&ink([true;5],true,[true,true,true,false])).is_err());
}

fn toolbar_items(cx: &mut gpui::AsyncApp, hwnd: HWND, row: &[Item;5], overflow: &[Item;5],
    selected: Item, focus: Item) -> io::Result<Option<[Rect;5]>> {
    let Some(items)=ink_windows::test_toolbar_items() else { return Ok(None); };
    if !items.iter().map(|i|i.button).eq(row.iter().copied())
        || !items.iter().all(|i|i.selected==(i.button==selected) && i.focused==(i.button==focus)) {return Ok(None);}
    let view=ink_windows::buttons_handle().ok_or_else(||io::Error::other("missing live toolbar view"))?;
    let hidden=view.update(cx,|v,w,_|v.overflow(w)).map_err(io::Error::other)?;
    need(hidden==overflow,"wrong overflow from the live toolbar")?;
    let c=ink_windows::client_screen_rect(hwnd)?;
    let mut bounds=[[0;4];5];
    for (slot,item) in bounds.iter_mut().zip(row) {
        let Ok(r)=ink_windows::toolbar_anchor(hwnd,*item) else {return Ok(None);};
        if r.left<c.left || r.top<c.top || r.right>c.right || r.bottom>c.bottom
            || r.right-r.left!=72 || r.bottom-r.top!=72 {return Ok(None);}
        *slot=[r.left,r.top,r.right,r.bottom];
    }
    need(bounds.windows(2).all(|r|r[0][2]<r[1][0]),"toolbar targets overlap")?;
    Ok(Some(bounds))
}

fn raster(raw: usize, expected: [Rect;5], cutoff: i64, names: [&str;5]) -> io::Result<()> {
    unsafe {CoInitializeEx(None,COINIT_MULTITHREADED).ok()}.map_err(other)?;
    struct Apartment;
    impl Drop for Apartment {fn drop(&mut self){unsafe{CoUninitialize()};}}
    let _apart=Apartment;
    let _dpi=physical_thread()?;
    let hwnd=raw as HWND;
    let pid=std::process::id();
    let uia:IUIAutomation=unsafe {CoCreateInstance(&CUIAutomation,None,CLSCTX_INPROC_SERVER)}.map_err(other)?;
    let identify=|| -> io::Result<Geometry> {unsafe {
        need(owned(hwnd,pid) && GetForegroundWindow()==hwnd && owned(GetWindow(hwnd,GW_OWNER),pid),"wanted active owned toolbar")?;
        let root=uia.ElementFromHandle(ComHwnd(hwnd)).map_err(other)?;
        need(root.CurrentProcessId().map_err(other)?==pid as i32
            && root.CurrentAutomationId().map_err(other)?.to_string()=="highlight-ink-buttons"
            && root.CurrentName().map_err(other)?.to_string()=="Highlight"
            && root.CurrentControlType().map_err(other)?==UIA_ToolBarControlTypeId,"wrong toolbar UIA root")?;
        let children=root.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let focused=uia.GetFocusedElement().map_err(other)?;
        let mut i=0;
        for child in 0..children.Length().map_err(other)? {
            let e=children.GetElement(child).map_err(other)?;
            let role=e.CurrentControlType().map_err(other)?;
            // The raw view also exposes non-command HWND chrome.
            if role==UIA_TitleBarControlTypeId {continue;}
            need(i<5,&format!("unexpected F500 toolbar child: {:?} {}",role,e.CurrentName().map_err(other)?))?;
            let r=e.CurrentBoundingRectangle().map_err(other)?;
            need(e.CurrentProcessId().map_err(other)?==pid as i32 && e.CurrentControlType().map_err(other)?==UIA_ButtonControlTypeId
                && e.CurrentName().map_err(other)?.to_string()==names[i as usize] && e.CurrentIsEnabled().map_err(other)?.as_bool()
                && e.CurrentHasKeyboardFocus().map_err(other)?.as_bool()==(i==1)
                && uia.CompareElements(&e,&focused).map_err(other)?.as_bool()==(i==1)
                // The provider truncates physical edges; toolbar_anchor rounds them.
                && [r.left,r.top,r.right,r.bottom].into_iter().zip(expected[i as usize]).all(|(a,b)|(a-b).abs()<=1),
                &format!("F500 UIA identity, focus or bounds differ at {i}: {:?} {} {r:?}",role,e.CurrentName().map_err(other)?))?;
            i+=1;
        }
        need(i==5,"wrong UIA command count for F500 toolbar")?;
        geometry(hwnd,pid,&root)
    }};
    let g=identify()?;
    let [l,t,r,b]=g.client;
    let [a,c,d,e]=g.window;
    let (w,h)=(r-l,b-t);
    need(g.dpi==216 && (w,h)==(439,95) && l>=a && t>=c && r<=d && b<=e,"wrong F500 DWM/client mapping")?;
    let capture=Capture::start(hwnd).map_err(other)?;
    let (stamp,[pixels])=wait("no fresh F500-oval toolbar sample",||{
        need(identify()?==g,"F500 changed during WGC")?;
        capture.patches(g.window,[[l-a,t-c,r-a,b-c]],cutoff)
    })?;
    drop(capture);
    need(identify()?==g,"F500 changed after WGC")?;
    let local=|[x,y,r,b]:Rect|[x-l,y-t,r-l,b-t];
    let pen=scan(&pixels,w,h,local(expected[0]),false)?;
    let ellipse=scan(&pixels,w,h,local(expected[1]),true)?;
    println!("F500-oval pid={pid} hwnd={hwnd:p} {g:?} cutoff={cutoff} stamp={stamp} targets={expected:?} pen={pen:?} ellipse={ellipse:?}");
    check(&pen,&ellipse)
}

async fn fixture(mut cx: gpui::AsyncApp) -> io::Result<()> {
    need(STATE.with_borrow(|s|s.host.is_null() && !s.active && s.preferences.is_null() && s.draft_folder.is_none()
        && s.draft_folder_read_error.is_none() && s.capture_privacy.setting_state()==(false,false))
        && !settings_window::command_fixture::installed() && settings_window::CAPTURE_OPERATION.with_borrow(Option::is_none),"not a clean real-policy fixture")?;
    let instance=unsafe{GetModuleHandleW(null_mut())};
    let class=WNDCLASSW{hInstance:instance,lpfnWndProc:Some(window_proc),lpszClassName:CLASS,..Default::default()};
    need(unsafe{RegisterClassW(&class)}!=0,"cannot register owned host")?;
    let host=OwnedWindow::new(instance,WS_EX_TOOLWINDOW,null_mut(),false,(0,0,0,0))?;
    let windows=Windows::create(instance,settings::DEFAULT)?;
    STATE.with_borrow_mut(|s|s.host=host.0);
    let result=async {
        settings_window::show(&mut cx).map_err(io::Error::other)?;
        let prefs=STATE.with_borrow(|s|s.preferences);
        dimming_endpoints::toggle(&mut cx,prefs,false).await?;
        settings_window::close(settings_window::capture_fixture_generation());
        let work=unsafe {
            let monitor=MonitorFromPoint(POINT::default(),MONITOR_DEFAULTTOPRIMARY);
            let mut info=MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
            need(GetMonitorInfoW(monitor,&mut info)!=0 && info.rcWork.right-info.rcWork.left>=500
                && info.rcWork.bottom-info.rcWork.top>=560,"F500 does not fit current display")?;
            RECT{right:info.rcWork.left+500,..info.rcWork}
        };
        let poll=cx.clone();
        let rect=|r:RECT|[r.left,r.top,r.right,r.bottom];
        TEST_TOOLBAR_WORK_AREA.set(Some(work));
        windows.toggle();
        let bar=until(&poll,"no own F500 toolbar",|| {
            let h=ink_windows::buttons_hwnd();
            Ok((owned(h,std::process::id()) && ink_windows::toolbar_anchor(h,Item::More).is_ok()).then_some(h))
        }).await?;
        unsafe{SendMessageW(host.0,WM_SETTINGCHANGE,0,0)};
        until(&poll,"F500 work area not shared",||{
            let r=ink_windows::client_screen_rect(bar)?;
            let g=ink_windows::test_popup_work_area(ink_windows::toolbar_anchor(bar,Item::More)?)?;
            Ok((rect(g)==rect(work) && r.right-r.left==439 && r.bottom-r.top==95 && unsafe{GetDpiForWindow(bar)}==216).then_some(()))
        }).await?;
        let unchanged=||STATE.with_borrow(|s|(s.drawing.history_counts(),s.ink_selection,s.applied_dim,s.veil_muted));
        let state=||STATE.with_borrow(|s|(s.tool,s.style.brush));
        let initial=unchanged();
        let session=ink_windows::session();
        need(initial.0==(0,0,false) && matches!(state(),(Tool::Freehand,crate::core::Brush::Pen)),"not initial Pen and clean history")?;
        need(ink_windows::focus_toolbar(Item::More),"cannot focus own More")?;
        let before=until(&poll,"F500 did not publish initial toolbar",||toolbar_items(&mut cx,bar,&BEFORE,&HIDDEN_BEFORE,Item::Pen,Item::More)).await?;
        let toolbar=ink_windows::buttons_handle().ok_or_else(||io::Error::other("missing toolbar"))?;
        key(&mut cx,toolbar.into(),"enter")?;
        let menu=until(&poll,"More did not open",||Ok(ink_windows::test_popup_handle())).await?;
        let (hwnd,items)=menu.update(&mut cx,|v,w,_|(settings_window::hwnd(w),v.overflow_commands())).map_err(io::Error::other)?;
        let hwnd=hwnd.ok_or_else(||io::Error::other("missing menu HWND"))?;
        need(items.is_some_and(|a|a.into_iter().flatten().eq(HIDDEN_BEFORE)) && owned(hwnd,std::process::id()),"wrong own menu")?;
        for expected in [Item::Dim,Item::Camera,Item::Ellipse] {
            key(&mut cx,menu.into(),"down")?;
            let focus=menu.update(&mut cx,|v,w,_|v.focused_choice(w)).map_err(io::Error::other)?;
            need(focus==Some(Choice::Overflow(expected)) && matches!(state(),(Tool::Freehand,crate::core::Brush::Pen))
                && unchanged()==initial,"navigation changed selection or drawing")?;
        }
        key(&mut cx,menu.into(),"enter")?;
        let after=until(&poll,"ellipse did not reach toolbar with native and logical focus",||{
            if ink_windows::test_popup_handle().is_some() || unsafe{IsWindowVisible(hwnd)!=0 || GetForegroundWindow()!=bar || GetFocus()!=bar}
                || !matches!(state(),(Tool::Outline(Outline::Ellipse),crate::core::Brush::Pen)) {return Ok(None);}
            toolbar_items(&mut cx,bar,&AFTER,&HIDDEN_AFTER,Item::Ellipse,Item::Ellipse)
        }).await?;
        need(ink_windows::buttons_hwnd()==bar && ink_windows::session()==session && unchanged()==initial && before[1]==after[1],
            "F500 tool transition changed session, history, options or slot")?;
        println!("F500 session={session} work={:?} before={BEFORE:?}/{HIDDEN_BEFORE:?}, after={AFTER:?}/{HIDDEN_AFTER:?}, same slot={:?}, history={:?}",rect(work),after[1],initial.0);
        let cutoff=qpc_time()?;
        let raw=bar as usize;
        let lang=settings_window::language();
        let (tx,rx)=std::sync::mpsc::channel();
        let worker=thread::spawn(move||{let _=tx.send(raster(raw,after,cutoff,AFTER.map(|i|i.spec(lang).1)));});
        let response=loop {
            match rx.try_recv() {
                Ok(result)=>break result,
                Err(std::sync::mpsc::TryRecvError::Empty)=>poll.background_executor().timer(Duration::from_millis(12)).await,
                Err(std::sync::mpsc::TryRecvError::Disconnected)=>break Err(io::Error::other("F500 raster worker disconnected")),
            }
        };
        worker.join().map_err(|_|io::Error::other("F500 raster worker panicked"))?;
        response?;
        need(unchanged()==initial && toolbar_items(&mut cx,bar,&AFTER,&HIDDEN_AFTER,Item::Ellipse,Item::Ellipse)?==Some(after),
            "F500 state changed after capture")
    }.await;
    TEST_TOOLBAR_WORK_AREA.set(None);
    windows.hide();
    let restored=async {
        if STATE.with_borrow(|s|s.capture_privacy.setting_state())==(true,false) {
            settings_window::show(&mut cx).map_err(io::Error::other)?;
            let prefs=STATE.with_borrow(|s|s.preferences);
            dimming_endpoints::toggle(&mut cx,prefs,true).await?;
        }
        need(STATE.with_borrow(|s|s.capture_privacy.setting_state())==(false,false),"real Off not restored")?;
        println!("F500 Off restored after capture closed");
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
#[ignore = "WGC of the owned F500 toolbar after addressed selection; idle desktop only"]
fn ellipse_from_overflow_in_memory() {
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
    result.take().expect("F500 fixture did not finish").unwrap();
}
