//! Focus and gutter raster checks for two states of the same owned compact palette.
use super::*;
use crate::ui::{ink_menu::{Choice, FocusPaint, Menu}, toolbar::Button as Item};
use gpui::AppContext;
use windows_sys::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL;
use more::{key, until};

type Rect = [i32; 4];
const SIZE: (i32,i32) = (504,112);
const CHOICES: [Choice;2] = [Choice::Ink(InkSelection::Automatic), Choice::Custom];

#[derive(Debug)]
struct Sections {
    top: Option<[i32;2]>,
    bottom: Option<[i32;2]>,
    arrows: [Option<[i32;2]>;2],
    thumb: Option<[i32;2]>,
    gutter_left: i32,
}

fn scan(p: &[u32], cell: Rect, phase: usize) -> io::Result<Sections> {
    let (w,h)=SIZE;
    let [l,t,r,b]=cell;
    need(p.len()==(w*h) as usize && l>=0 && r<=w && t>=0 && b<=h && r-l>=70 && b-t>=70,
        &format!("F-low target or capture extent ambiguous: {cell:?}"))?;
    let at=|x,y|p[(y*w+x) as usize];
    let (focus,track,surface)=match at(w-32,h/2) {
        0x2b2b2b=>(0xffffff,0xa6a6a6,0x2b2b2b),
        0xffffff=>(0x111111,0x757575,0xffffff),
        _=>return Err(io::Error::other("unknown ordinary palette surface")),
    };
    let run=|range:std::ops::Range<i32>, hit:&dyn Fn(i32)->bool| {
        let hits=range.filter(|&y|hit(y)).collect::<Vec<_>>();
        let (&a,&b)=hits.first().zip(hits.last())?;
        (b-a+1==hits.len() as i32).then_some([a,b+1])
    };
    // The sections avoid the glyph, chip and (for Auto) its interior check.
    // White/near-black is distinct from the accent and the card's divider.
    let x=l+(r-l)/2;
    let line=|y| {
        let span=if phase==0 {5} else {14};
        (x-span..=x+span).filter(|&x|{
            let pixel=at(x,y);
            let channels=[pixel&255,(pixel>>8)&255,(pixel>>16)&255];
            let [a,c,d]=channels;
            a.max(c).max(d)-a.min(c).min(d)<=16
                && rgb_distance(pixel,focus)<rgb_distance(pixel,surface)
        }).count() as i32 >= span
    };
    let top=run((t-4).max(0)..(t+8).min(h),&line);
    let bottom=run((b-8)..(b+5).min(h),&line);
    // The glyphs live in 8-DIP end slots; the thumb is a separate 6-DIP
    // quad in the middle. Detect both independently, not any neutral pixel.
    let gutter_left=w-27;
    let ink=|x,y|rgb_distance(at(x,y),track)<rgb_distance(at(x,y),surface)
        && rgb_distance(at(x,y),track)<100;
    let arrow=|y|(gutter_left..w-9).any(|x|ink(x,y));
    let thumb=|y|(w-22..w-14).all(|x|ink(x,y));
    Ok(Sections{top,bottom,arrows:[run(9..27,&arrow),run(h-27..h-9,&arrow)],thumb:run(27..h-27,&thumb),gutter_left})
}

fn check(s: &Sections, target: Rect, viewport: Rect) -> io::Result<()> {
    let [l,t,r,b]=target;
    let [vl,vt,vr,vb]=viewport;
    let close=|a:i32,b:i32|(a-b).abs()<=6;
    need(l>=vl-1 && r<=vr+1 && t>=vt-1 && b<=vb+1 && r<s.gutter_left,
        "target is clipped or overlaps the gutter")?;
    need(s.top.is_some_and(|[a,z]|a>=vt-1 && z-a>=2 && close(a,t))
        && s.bottom.is_some_and(|[a,z]|z<=vb+1 && z-a>=2 && close(z,b)),
        "a complete visible focus-edge section is missing or clipped")?;
    need(s.arrows.iter().all(Option::is_some) && s.thumb.is_some_and(|[a,z]|z-a>=5),
        "missing independent scrollbar arrow or thumb")
}

#[test]
fn f_low_rejects_clipped_focus_and_missing_thumb_with_intact_target() {
    let (w,h)=SIZE;
    let target=[20,20,92,92];
    let viewport=[2,2,455,110];
    for (bottom,thumb,expected) in [(true,true,true),(false,true,false),(true,false,false)] {
        let mut p=vec![0x2b2b2b;(w*h) as usize];
        let mut paint=|xs:std::ops::Range<i32>,ys:std::ops::Range<i32>,c|for y in ys {for x in xs.clone(){p[(y*w+x) as usize]=c;}};
        paint(26..86,20..24,0xffffff);
        if bottom {paint(26..86,88..92,0xffffff);}
        paint(485..489,16..20,0xa6a6a6);
        paint(485..489,92..96,0xa6a6a6);
        if thumb {paint(482..493,38..62,0xa6a6a6);}
        assert_eq!(check(&scan(&p,target,0).unwrap(),target,viewport).is_ok(),expected);
    }
}

fn intersects_edge(edge: [f32;2], mask: [f32;2]) -> bool {
    edge[0] < mask[0] || edge[1] > mask[1]
}

#[test]
fn focus_profile_distinguishes_clip_at_equal_binary_counts() {
    let inside = [43, 103, 255, 103, 43];
    let clipped = [43, 43, 255, 103, 43];
    assert_eq!(inside.iter().filter(|&&v|v>149).count(), clipped.iter().filter(|&&v|v>149).count());
    for (profile, mask, expected) in [(inside,[0.,5.],false),(clipped,[2.,5.],true)] {
        assert_eq!(intersects_edge([1.,4.],mask),expected);
        assert_eq!(profile[1]==profile[0],expected);
    }
}

fn report_profiles(p: &[u32], paint: FocusPaint, phase: usize) -> io::Result<()> {
    let (w,h)=SIZE;
    need(p.len()==(w*h) as usize && paint.scale==2.25,"unexpected RGB sample extent or scale")?;
    let [l,t,r,b]=paint.bounds.map(|v|v*paint.scale);
    let mask=paint.mask.map(|v|v*paint.scale);
    let weight=2.*paint.scale;
    let (top,bottom)=([t,t+weight],[b-weight,b]);
    let vertical_mask=[mask[1],mask[3]];
    let center=((l+r)/2.).round() as i32;
    let rgb=|x,y|p[(y*w+x) as usize]&0xffffff;
    let profile=|x:i32, y:f32| {
        let y=y.round() as i32;
        ((y-8).max(0)..(y+9).min(h)).map(|i|(i,format!("{:06x}",rgb(x,i)))).collect::<Vec<_>>()
    };
    println!("F-low-{phase} paint-px={:?} mask-px={mask:?} vertical-crossing=[{},{}]",[l,t,r,b],intersects_edge(top,vertical_mask),intersects_edge(bottom,vertical_mask));
    for x in [center-3,center,center+3] {
        need(x>=0 && x<w && x as f32>=mask[0] && (x as f32)<mask[2],"profile outside visible straight span")?;
        println!("x={x} top={:?} bottom={:?}",profile(x,t),profile(x,b));
    }
    if phase != 0 {
        for x in [center+36,center+44] {
            println!("x={x} card-bottom={:?}",profile(x,(h-1) as f32));
        }
    }
    Ok(())
}

fn observe(raw: usize, panel: usize, target: Rect, paint: FocusPaint, cutoff: i64, name: &str, phase: usize) -> io::Result<Rect> {
    unsafe{CoInitializeEx(None,COINIT_MULTITHREADED).ok()}.map_err(other)?;
    struct Apartment;
    impl Drop for Apartment {fn drop(&mut self){unsafe{CoUninitialize()};}}
    let _apart=Apartment;
    let _dpi=physical_thread()?;
    let pid=std::process::id();
    let hwnd=raw as HWND;
    let identify=|| -> io::Result<Geometry> {unsafe {
        need(hwnd!=panel as HWND && owned(hwnd,pid) && GetForegroundWindow()==hwnd,"not own foreground palette")?;
        let uia:IUIAutomation=CoCreateInstance(&CUIAutomation,None,CLSCTX_INPROC_SERVER).map_err(other)?;
        let root=uia.ElementFromHandle(ComHwnd(hwnd)).map_err(other)?;
        need(root.CurrentProcessId().map_err(other)?==pid as i32 && root.CurrentAutomationId().map_err(other)?.to_string()=="highlight-ink-menu"
            && root.CurrentControlType().map_err(other)?==UIA_MenuControlTypeId
            && matches!(root.CurrentName().map_err(other)?.to_string().as_str(),"Color palette"|"Палитра"),"unexpected F-low UIA root")?;
        let focused=uia.GetFocusedElement().map_err(other)?;
        let children=root.FindAll(TreeScope_Children,&uia.CreateTrueCondition().map_err(other)?).map_err(other)?;
        let mut named=0;
        let g=geometry(hwnd,pid,&root)?;
        for i in 0..children.Length().map_err(other)? {
            let e=children.GetElement(i).map_err(other)?;
            if e.CurrentControlType().map_err(other)?!=UIA_MenuItemControlTypeId || e.CurrentName().map_err(other)?.to_string()!=name {continue;}
            let r=e.CurrentBoundingRectangle().map_err(other)?;
            need(e.CurrentProcessId().map_err(other)?==pid as i32 && e.CurrentIsEnabled().map_err(other)?.as_bool()
                && e.CurrentHasKeyboardFocus().map_err(other)?.as_bool() && uia.CompareElements(&e,&focused).map_err(other)?.as_bool()
                && [r.left-g.client[0],r.top-g.client[1],r.right-g.client[0],r.bottom-g.client[1]]
                    .into_iter().zip(target).all(|(a,b)|(a-b).abs()<=1),"F-low UIA focus or target geometry differs")?;
            named+=1;
        }
        need(named==1,"missing or ambiguous focused palette command")?;
        Ok(g)
    }};
    let g=identify()?;
    let [l,t,r,b]=g.client;
    let [a,c,d,e]=g.window;
    need(g.dpi==216 && (r-l,b-t)==SIZE && l>=a && t>=c && r<=d && b<=e,"wrong F-low client/DWM mapping")?;
    let capture=Capture::start(hwnd).map_err(other)?;
    let (time,[pixels])=wait("no fresh F-low sample",||{
        need(identify()?==g,"palette changed during WGC")?;
        capture.patches(g.window,[[l-a,t-c,r-a,b-c]],cutoff)
    })?;
    drop(capture);
    need(identify()?==g,"palette changed after WGC")?;
    println!("F-low-{phase} pid={pid} HWND={hwnd:p} {g:?} cutoff={cutoff} stamp={time} target={target:?}");
    report_profiles(&pixels,paint,phase)?;
    Ok(g.client)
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
            need(GetMonitorInfoW(monitor,&mut info)!=0 && info.rcWork.right-info.rcWork.left>=800
                && info.rcWork.bottom-info.rcWork.top>=220,"F-low does not fit current display")?;
            RECT{right:info.rcWork.left+800,bottom:info.rcWork.top+220,..info.rcWork}
        };
        let poll=cx.clone();
        let rect=|r:RECT|[r.left,r.top,r.right,r.bottom];
        TEST_TOOLBAR_WORK_AREA.set(Some(work));
        windows.toggle();
        let panel=until(&poll,"no own F-low toolbar",|| {
            let h=ink_windows::buttons_hwnd();
            Ok((owned(h,std::process::id()) && ink_windows::toolbar_anchor(h,Item::Palette).is_ok()).then_some(h))
        }).await?;
        unsafe{SendMessageW(host.0,WM_SETTINGCHANGE,0,0)};
        until(&poll,"F-low work area not shared",|| {
            let r=ink_windows::client_screen_rect(panel)?;
            let g=ink_windows::test_popup_work_area(ink_windows::toolbar_anchor(panel,Item::Palette)?)?;
            Ok((rect(g)==rect(work) && r.right-r.left==783 && r.bottom-r.top==95 && r.top-work.top==2
                && unsafe{GetDpiForWindow(panel)}==216).then_some(()))
        }).await?;
        let row=ink_windows::client_screen_rect(panel)?;
        println!("F-low common work={:?} toolbar={:?}",rect(work),rect(row));
        need(ink_windows::focus_toolbar(Item::Palette),"cannot focus own Color button")?;
        let tool=ink_windows::buttons_handle().ok_or_else(||io::Error::other("missing toolbar"))?;
        key(&mut cx,tool.into(),"enter")?;
        let menu=until(&poll,"Color did not open",||Ok(ink_windows::test_popup_handle())).await?;
        let hwnd=menu.update(&mut cx,|_,w,_|settings_window::hwnd(w)).map_err(io::Error::other)?
            .ok_or_else(||io::Error::other("missing palette HWND"))?;
        let g=ink_windows::client_screen_rect(hwnd)?;
        need(owned(hwnd,std::process::id()) && g.top-row.bottom==9 && g.left>=work.left && g.right<=work.right && g.bottom<=work.bottom,
            "palette source or placement differs")?;
        let automatic=||STATE.with_borrow(|s|s.ink_selection)==InkSelection::Automatic;
        let lang=settings_window::language();
        need(lang.text("Палитра", "Color palette")=="Color palette", "F-low diagnostic needs EN")?;
        let mut at_end=false;
        for (phase,choice) in CHOICES.into_iter().chain([Choice::Custom]).enumerate() {
            if phase==1 {key(&mut cx,menu.into(),"down")?;}
            if phase==2 {
                if at_end {break;}
                let pack=|x: i32,y: i32|((y as u16 as u32)<<16 | x as u16 as u32) as isize;
                for _ in 0..3 {
                    need(owned(hwnd,std::process::id()) && unsafe{GetForegroundWindow()==hwnd && GetFocus()==hwnd}, "palette lost focus before wheel")?;
                    unsafe{SendMessageW(hwnd,WM_MOUSEWHEEL,usize::from((-120_i16) as u16)<<16,pack(g.left+50,g.top+40))};
                    poll.background_executor().timer(Duration::from_millis(60)).await;
                    let (focus,(_,pos,max))=menu.update(&mut cx,|v,w,_|(v.focused_choice(w),v.palette_probe())).map_err(io::Error::other)?;
                    need(focus==Some(choice) && automatic(),"wheel did not preserve Custom focus and automatic ink")?;
                    if (max-pos).abs()<0.01 {at_end=true;break;}
                }
                if !at_end {println!("F-low: end not reached by addressed wheel; no endpoint comparison");break;}
            }
            // Read stable ordinary paint geometry; do not redraw or filter frames by content.
            poll.background_executor().timer(Duration::from_millis(240)).await;
            let read=|cx:&mut gpui::AsyncApp|menu.update(cx,|v,w,_|{
                (v.focused_choice(w),matches!(v.menu(),Menu::Palette(InkSelection::Automatic)),v.painted_choice_bounds(choice),v.palette_probe())
            }).map_err(io::Error::other);
            let info=read(&mut cx)?;
            let (focus,palette,bounds,(paint,pos,max))=info;
            let bounds=bounds.ok_or_else(||io::Error::other("missing painted target"))?;
            let paint=paint.filter(|p|p.choice==choice).ok_or_else(||io::Error::other("missing painted outline"))?;
            let cell=bounds.edges.map(|p|p.round() as i32);
            need(focus==Some(choice) && palette && automatic() && bounds.client_size==[504.,112.] && bounds.dpi==216.
                && max>0. && pos>=0. && pos<=max+0.01
                && unsafe{GetForegroundWindow()==hwnd && GetFocus()==hwnd},"selection, focus or compact target did not settle")?;
            at_end=(max-pos).abs()<0.01;
            println!("F-low-{phase} scroll DIP: offset={pos} max={max} remaining={} end={at_end}",max-pos);
            let cutoff=qpc_time()?;
            let (raw,bar)=(hwnd as usize,panel as usize);
            let name=if phase==0{"Automatic"}else{"Custom color…"};
            let (tx,rx)=std::sync::mpsc::channel();
            let worker=thread::spawn(move||{let _=tx.send(observe(raw,bar,cell,paint,cutoff,name,phase));});
            let response=loop {
                match rx.try_recv() {
                    Ok(result)=>break result,
                    Err(std::sync::mpsc::TryRecvError::Empty)=>poll.background_executor().timer(Duration::from_millis(12)).await,
                    Err(std::sync::mpsc::TryRecvError::Disconnected)=>break Err(io::Error::other("palette worker disconnected")),
                }
            };
            worker.join().map_err(|_|io::Error::other("palette worker panicked"))?;
            need(response?==rect(g) && automatic() && read(&mut cx)?==info,"palette moved or changed selection or painted geometry")?;
        }
        key(&mut cx,menu.into(),"escape")?;
        until(&poll,"Esc did not retire F-low and return to Color",||Ok((ink_windows::test_popup_handle().is_none()
            && ink_windows::test_toolbar_has_focus(Item::Palette) && unsafe{IsWindow(hwnd)==0}).then_some(()))).await?;
        need(automatic(),"Esc changed selection")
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
        println!("F-low Off restored after capture closed");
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
#[ignore = "capture only own compact palette in memory; idle desktop only"]
fn compact_palette_focus_and_thumb_in_memory() {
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
    result.take().expect("F-low fixture did not finish").unwrap();
}
