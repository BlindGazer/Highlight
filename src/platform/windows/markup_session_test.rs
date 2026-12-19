//! Addressable GPUI lifecycle control, without physical input or screen capture.
use super::*;
use crate::ui::{canvas::NEXT_LIFECYCLE_PAINT, toolbar::Button as Item};
use std::{rc::Rc, time::{Duration, Instant}};

fn require(condition: bool, label: &str) -> io::Result<()> {
    condition.then_some(()).ok_or_else(|| io::Error::other(label))
}

async fn open(cx: &gpui::AsyncApp, windows: &Windows) -> io::Result<(HWND, HWND, isize)> {
    NEXT_LIFECYCLE_PAINT.set(Some(None));
    let start = Instant::now();
    windows.toggle();
    let canvas = STATE.with_borrow(|s| s.input);
    let toolbar = ink_windows::buttons_hwnd();
    // SAFETY: Only fixture HWNDs on this thread are queried; no input is injected.
    require(!canvas.is_null() && !toolbar.is_null() && unsafe {
        IsWindowVisible(canvas) != 0 && IsWindowVisible(toolbar) != 0
            && GetWindow(toolbar, GW_OWNER) == canvas
    }, "markup windows did not open with the toolbar owned by the canvas")?;
    loop {
        if let Some(Some(marks)) = NEXT_LIFECYCLE_PAINT.with_borrow(|next| *next)
            && ink_windows::toolbar_anchor(toolbar, Item::Pen).is_ok()
        {
            require(marks == 0, "first canvas paint contained marks")?;
            println!("ready_us={} first_paint_marks={marks} session={}", start.elapsed().as_micros(), ink_windows::session());
            return Ok((canvas, toolbar, ink_windows::session()));
        }
        require(start.elapsed() < Duration::from_secs(4), "canvas paint or toolbar layout did not become ready")?;
        cx.background_executor().timer(Duration::from_millis(2)).await;
    }
}

async fn check_open_failures(cx: &gpui::AsyncApp, windows: &Windows) -> io::Result<()> {
    for stage in ["layout", "refresh", "toolbar"] {
        TEST_ERRORS.set(Some(Vec::new()));
        let attempted = std::cell::Cell::new(None);
        let error = || io::Error::other(format!("injected {stage}"));
        windows.toggle_with(
            || {
                attempted.set(canvas_window::handle());
                if stage == "layout" { Err(error()) } else { windows.layout_current_screen() }
            },
            || if stage == "refresh" { Err(error().into()) } else { canvas_window::refresh() },
            |dpi| {
                ink_windows::show(windows.panel.0, dpi)?;
                Err(error().into())
            },
        );
        let notices = TEST_ERRORS.take().unwrap();
        require(notices.len() == 1 && notices[0].contains(&format!("injected {stage}")), "opening failure was not reported")?;
        require(STATE.with_borrow(|s| !s.active && s.input.is_null()), "failed opening left an active input")?;
        let handle = attempted.get().expect("allocated a canvas before failure");
        require(canvas_window::handle().is_none() && handle.update(&mut cx.clone(), |_, _, _| ()).is_err(),
            "failed opening left a canvas")?;
        let toolbar = ink_windows::buttons_hwnd();
        require(unsafe { IsWindowVisible(toolbar) } == 0 && unsafe { IsWindowVisible(windows.veil.0) } == 0,
            "failed opening left visible windows")?;
        open(cx, windows).await?;
        windows.hide();
        println!("open_failure={stage} teardown=true retry=true");
    }
    Ok(())
}

async fn check_notice_scope(cx: &gpui::AsyncApp, windows: &Windows) -> io::Result<()> {
    use crate::ui::startup_notice::{Notice, StartupNotice};
    let mut app = cx.clone();
    let before = app.update(|app| app.windows()).map_err(io::Error::other)?;
    show_gpui_notice(Notice::MarkupOpen, &"injected opening notice");
    let start = Instant::now();
    let independent = loop {
        let handles = app.update(|app| app.windows()).map_err(io::Error::other)?;
        if let Some(view) = handles.into_iter()
            .filter(|view| before.iter().all(|old| old.window_id() != view.window_id()))
            .find_map(|view| view.downcast::<StartupNotice>())
        { break view; }
        require(start.elapsed() < Duration::from_secs(4), "independent notice did not open")?;
        cx.background_executor().timer(Duration::from_millis(2)).await;
    };
    require(MARKUP_NOTICES.with_borrow(Vec::is_empty), "independent notice registered with markup")?;
    open(cx, windows).await?;
    // Open a session-owned notice without relying on foreground activation policy.
    let attached = app.update(|app| open_startup_notice(app, Notice::InkMenuOpen, false, true))
        .map_err(io::Error::other)?.map_err(io::Error::other)?;
    let hwnd = attached.update(&mut app, |_, window, _| settings_window::hwnd(window))
        .map_err(io::Error::other)?.expect("session notice HWND");
    track_markup_notice(&mut app, attached, hwnd);
    windows.hide();
    require(independent.update(&mut app, |_, _, _| ()).is_ok(), "next session closed independent notice")?;
    require(attached.update(&mut app, |_, _, _| ()).is_err(), "own session notice survived exit")?;
    independent.update(&mut app, |_, window, _| window.remove_window()).map_err(io::Error::other)?;
    println!("notice_scope=independent_preserved_session_retired");
    Ok(())
}

// Address only our own fixture window; do not move the pointer or inject input.
fn toolbar_mouse(toolbar: HWND, message: u32) -> io::Result<()> {
    toolbar_mouse_on(toolbar, Item::Marker, message)
}

fn toolbar_mouse_on(toolbar: HWND, item: Item, message: u32) -> io::Result<()> {
    let bounds = ink_windows::toolbar_anchor(toolbar, item)?;
    let mut point = POINT { x: (bounds.left + bounds.right) / 2, y: (bounds.top + bounds.bottom) / 2 };
    unsafe {
        require(ScreenToClient(toolbar, &mut point) != 0, "marker coordinates")?;
        let packed = ((point.x as u16 as u32) | ((point.y as u16 as u32) << 16)) as isize;
        let flags = match message { WM_LBUTTONDOWN => 1, WM_RBUTTONDOWN => 2, _ => 0 };
        SendMessageW(toolbar, message, flags, packed);
    }
    Ok(())
}

#[test]
#[ignore = "opens owned markup windows; hit-test only, no physical mouse input"]
fn gpui_addressed_mouse_hit_and_history() {
    use crate::core::{Brush, Geometry};

    fn uncaptured() -> io::Result<()> {
        let mut foreground = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        // SAFETY: Queries capture for this thread and the foreground queue without interacting with either window.
        require(unsafe { GetGUIThreadInfo(0, &mut foreground) != 0 }, "cannot read foreground capture")?;
        require(unsafe { GetCapture().is_null() } && foreground.hwndCapture.is_null(), "capture would redirect mouse input")
    }

    fn hit(point: POINT, expected: HWND, canvas: HWND, toolbar: HWND, label: &str) -> io::Result<()> {
        uncaptured()?;
        // SAFETY: This point query sends no addressed input to the returned window.
        let found = unsafe { WindowFromPhysicalPoint(point) };
        if found == expected {
            eprintln!("{label}: matched independently; no capture");
            return Ok(());
        }
        let reason = if found == canvas { "own canvas" } else if found == toolbar { "own toolbar" }
            else { "external, unidentified or absent target; no interaction" };
        Err(io::Error::other(format!("{label}: independent hit-test found {reason}")))
    }

    fn send(hwnd: HWND, point: POINT, message: u32, flags: WPARAM) -> io::Result<()> {
        let mut point = point;
        let mut rect = RECT::default();
        // SAFETY: Callers supply only the live fixture toolbar or canvas. Checked inputs pack as signed 16-bit coordinates.
        require(unsafe { ScreenToClient(hwnd, &mut point) != 0 && GetClientRect(hwnd, &mut rect) != 0 }
            && point.x >= 0 && point.y >= 0 && point.x < rect.right && point.y < rect.bottom, "addressed point outside fixture client")?;
        let (x, y) = (i16::try_from(point.x).map_err(io::Error::other)?, i16::try_from(point.y).map_err(io::Error::other)?);
        let lparam = (u32::from(x as u16) | (u32::from(y as u16) << 16)) as LPARAM;
        unsafe { SendMessageW(hwnd, message, flags, lparam); }
        Ok(())
    }

    let _instance = crate::first_instance(w!("Local\\Highlight.Desktop.Instance")).unwrap().expect("Highlight is already running");
    // SAFETY: Set process DPI awareness before creating fixture windows, as in the regular application.
    require(unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } != 0,
        "could not establish physical coordinate context").unwrap();
    run_fixture(|cx| async move {
        let instance = unsafe { GetModuleHandleW(null_mut()) };
        let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
        require(unsafe { RegisterClassW(&class) } != 0, "register mouse fixture class")?;
        let result = async {
            let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
            STATE.with_borrow_mut(|s| s.host = host.0);
            let layers = Windows::create(instance, settings::DEFAULT)?;
            let result = async {
                let (canvas, toolbar, session) = open(&cx, &layers).await?;
                let route_live = || STATE.with_borrow(|s| s.active && s.input == canvas)
                    && canvas_window::owns(canvas) && ink_windows::buttons_hwnd() == toolbar && ink_windows::session() == session;
                let snapshot = || STATE.with_borrow(|s| (s.style.brush, s.drawing.has_gesture(), s.drawing.marks().cloned().collect::<Vec<_>>()));
                let mut previous = Vec::new();
                for (i, (item, brush, name)) in [(Item::Marker, Brush::Marker, "Marker"), (Item::Pen, Brush::Pen, "Pen")].into_iter().enumerate() {
                    require(route_live(), "fixture markup session changed")?;
                    let a = wait_for(&cx, "target toolbar button did not paint", || ink_windows::toolbar_anchor(toolbar, item).ok()).await?;
                    let p = POINT { x: a.left + (a.right - a.left) / 2, y: a.top + (a.bottom - a.top) / 2 };
                    hit(p, toolbar, canvas, toolbar, name)?;
                    send(toolbar, p, WM_LBUTTONDOWN, 1)?;
                    let capture = unsafe { GetCapture() };
                    require(capture.is_null() || capture == toolbar, "unexpected capture after tool down")?;
                    send(toolbar, p, WM_LBUTTONUP, 0)?;
                    drain_toolbar_commands(host.0);
                    uncaptured()?;
                    let (current, gesture, marks) = snapshot();
                    require(current == brush && !gesture && marks == previous, "tool selection failed or modified drawing history")?;
                    eprintln!("select {name}: count={} gesture={gesture} capture_released=true", marks.len());

                    require(route_live(), "fixture markup session changed before stroke")?;
                    let c = ink_windows::client_screen_rect(canvas)?;
                    let p = POINT { x: c.left + (c.right - c.left) / 2, y: c.top + (c.bottom - c.top) / 2 + 40 * i as i32 };
                    let mid = POINT { x: p.x + 12, y: p.y + 12 };
                    let end = POINT { x: p.x + 24, y: p.y + 24 };
                    require(end.x < c.right && end.y < c.bottom, "stroke points outside canvas")?;
                    hit(p, canvas, canvas, toolbar, "stroke start")?;
                    send(canvas, p, WM_LBUTTONDOWN, 1)?;
                    require(unsafe { GetCapture() } == canvas && snapshot().1, "canvas did not begin its own captured gesture")?;
                    send(canvas, mid, WM_MOUSEMOVE, 1)?;
                    send(canvas, end, WM_LBUTTONUP, 0)?;
                    uncaptured()?;
                    let (current, gesture, marks) = snapshot();
                    require(current == brush && !gesture && marks.len() == i + 1 && marks.starts_with(&previous)
                        && marks.last().is_some_and(|m| m.style.brush == brush && matches!(&m.geometry, Geometry::Stroke(points) if points.first() != points.last())),
                        "stroke did not append expected style and geometry or changed prior marks")?;
                    eprintln!("stroke {name}: count={} gesture={gesture} capture_released=true", marks.len());
                    previous = marks;
                }

                // Unlike a gesture seeded in Drawing, an addressed press owns native
                // capture. Undo must release it and repaint before the matching up.
                let press = |shortcut: &str| -> io::Result<()> {
                    require(route_live(), "retired canvas before history command")?;
                    let view = canvas_window::handle().ok_or_else(|| io::Error::other("missing canvas"))?;
                    key(&cx, view, shortcut)
                };
                let painted = |count| {
                    wait_for(&cx, "canvas did not paint the expected history", move || {
                        let seen = NEXT_LIFECYCLE_PAINT.replace(Some(None));
                        (seen == Some(Some(count))).then_some(())
                    })
                };
                let c = ink_windows::client_screen_rect(canvas)?;
                let start = POINT { x: c.left + (c.right - c.left) / 3, y: c.top + (c.bottom - c.top) / 2 };
                let end = POINT { x: start.x + 36, y: start.y + 18 };
                hit(start, canvas, canvas, toolbar, "cancel stroke")?;
                NEXT_LIFECYCLE_PAINT.set(Some(None));
                send(canvas, start, WM_LBUTTONDOWN, 1)?;
                send(canvas, end, WM_MOUSEMOVE, 1)?;
                painted(3).await?;
                require(unsafe { GetCapture() } == canvas && snapshot().1, "missing live stroke before undo")?;
                press("ctrl-z")?;
                uncaptured()?;
                painted(2).await?;
                let (_, gesture, marks) = snapshot();
                require(!gesture && marks == previous, "undo changed completed strokes")?;
                send(canvas, end, WM_LBUTTONUP, 0)?;
                let (_, gesture, marks) = snapshot();
                require(!gesture && marks == previous, "release restored a canceled gesture")?;
                eprintln!("live undo: paint=3->2 capture_released_before_up=true history_preserved=true");

                press("ctrl-z")?;
                painted(1).await?;
                require(snapshot().2 == previous[..1], "undo did not leave only the marker")?;
                hit(start, canvas, canvas, toolbar, "replacement stroke")?;
                send(canvas, start, WM_LBUTTONDOWN, 1)?;
                send(canvas, end, WM_LBUTTONUP, 0)?;
                uncaptured()?;
                painted(2).await?;
                NEXT_LIFECYCLE_PAINT.set(None);
                let (_, gesture, branch) = snapshot();
                let final_point = Point { x: end.x - c.left, y: end.y - c.top };
                require(!gesture && branch.len() == 2 && branch[0] == previous[0] && branch[1] != previous[1]
                    && matches!(&branch[1].geometry, Geometry::Stroke(points) if points.last() == Some(&final_point)),
                    "replacement stroke did not branch history")?;
                press("ctrl-y")?;
                require(snapshot().2 == branch, "redo restored the discarded branch")?;

                // Check the native hit target independently: sending messages to
                // the toolbar alone would not detect a hint intercepting input.
                for (hint, neighbor) in [(Item::Pen, Item::Marker), (Item::Shape, Item::Palette), (Item::Camera, Item::Dim)] {
                    let before = snapshot();
                    require(ink_windows::focus_toolbar(hint), "cannot focus hint anchor")?;
                    require(ink_windows::test_toolbar_has_focus(hint), "missing initial keyboard focus")?;
                    // A pointer leave can arrive while the keyboard timer is pending.
                    unsafe { SendMessageW(toolbar, ink_windows::WM_MOUSELEAVE, 0, 0); }
                    let label = hint.spec(settings_window::language()).1;
                    wait_for(&cx, "keyboard hint missing", || {
                        ink_windows::test_visible_toolbar_hint(&cx).filter(|&text| text == label)
                    }).await?;
                    let rect = ink_windows::toolbar_anchor(toolbar, neighbor)?;
                    let p = POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
                    hit(p, toolbar, canvas, toolbar, "neighbor with hint")?;
                    require(route_live() && ink_windows::test_toolbar_has_focus(hint) && snapshot() == before
                        && ink_windows::test_visible_toolbar_hint(&cx) == Some(label)
                        && ink_windows::test_popup_handle().is_none() && toolbar_options::test_handle().is_none(),
                        "hint changed state before press")?;
                    send(toolbar, p, WM_LBUTTONDOWN, 1)?;
                    let dismissed = ink_windows::test_visible_toolbar_hint(&cx).is_none();
                    send(toolbar, p, WM_LBUTTONUP, 0)?;
                    require(dismissed, "neighbor down did not dismiss the hint")?;
                    uncaptured()?;
                    drain_toolbar_commands(host.0);
                    match neighbor {
                        Item::Marker => require(before.0 == Brush::Pen && snapshot().0 == Brush::Marker, "marker not selected")?,
                        Item::Palette => {
                            let menu = wait_for(&cx, "palette missing", ink_windows::test_popup_handle).await?;
                            let kind = menu.update(&mut cx.clone(), |v, _, _| v.menu()).map_err(io::Error::other)?;
                            require(matches!(kind, crate::ui::ink_menu::Menu::Palette(_)), "wrong menu opened")?;
                            key(&cx, menu, "escape")?;
                        }
                        Item::Dim => {
                            let dim = wait_for(&cx, "dimming missing", toolbar_options::test_handle).await?;
                            require(toolbar_options::expanded() == Some(Item::Dim), "wrong option opened")?;
                            key(&cx, dim, "escape")?;
                        }
                        _ => unreachable!(),
                    }
                    wait_for(&cx, "neighbor did not retain or regain focus", || {
                        (ink_windows::test_toolbar_has_focus(neighbor) && ink_windows::test_popup_handle().is_none()
                            && toolbar_options::test_handle().is_none()).then_some(())
                    }).await?;
                    let (brush, gesture, marks) = snapshot();
                    require(route_live() && !gesture && brush == Brush::Marker && marks == branch, "neighbor altered history or tool")?;
                    eprintln!("{hint:?} -> {neighbor:?}: hint dismissed on down, action verified, focus returned, history preserved");
                }
                Ok(())
            }.await;
            // Teardown also releases any own capture after a failed assertion.
            layers.hide();
            result
        }.await;
        STATE.with_borrow_mut(|s| s.host = null_mut());
        let unregistered = unsafe { UnregisterClassW(CLASS, instance) } != 0;
        result.and_then(|()| require(unregistered, "fixture class still in use"))
    });
}

fn drain_toolbar_commands(host: HWND) {
    // SAFETY: Dispatch only commands addressed to this fixture's process-local host.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, host, ink_windows::BUTTON, ink_windows::BUTTON, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
    }
}

async fn check(cx: &gpui::AsyncApp) -> io::Result<()> {
    let instance = unsafe { GetModuleHandleW(null_mut()) };
    let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
    require(unsafe { RegisterClassW(&class) } != 0, "register fixture class")?;
    let result = async {
        let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
        STATE.with_borrow_mut(|s| s.host = host.0);
        let windows = Windows::create(instance, settings::DEFAULT)?;
        let (old, toolbar, generation) = open(cx, &windows).await?;
        let previous_toolbar = ink_windows::buttons_handle().unwrap();
        let assert_sample = |expected| -> io::Result<()> {
            let sample = previous_toolbar.update(&mut cx.clone(), |toolbar, _, _| toolbar.color_sample())
                .map_err(io::Error::other)?;
            require(sample == expected, "visible toolbar state retained the previous drawing color")
        };
        update_ink_theme(Some(true));
        select_ink(InkSelection::Automatic);
        assert_sample(0x393939)?;
        update_ink_theme(Some(false));
        assert_sample(0xe6e6e6)?;
        select_ink(InkSelection::Custom([0x12, 0x34, 0x56]));
        assert_sample(0x123456)?;
        finish_eyedropper_sample(generation, Ok(0x654321));
        assert_sample(0x654321)?;
        select_ink(InkSelection::Automatic);
        let previous_toolbar_id = gpui::AnyWindowHandle::from(previous_toolbar).window_id();
        let previous_view = canvas_window::handle().expect("registered canvas");
        let previous_id = gpui::AnyWindowHandle::from(previous_view).window_id();
        NEXT_LIFECYCLE_PAINT.set(Some(None));
        STATE.with_borrow_mut(|s| {
            let a = Point { x: 30, y: 90 };
            let b = Point { x: 230, y: 150 };
            assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, a));
            assert_eq!(s.drawing.release(Button::Primary, b), Some(true));
        });
        canvas_window::refresh().map_err(io::Error::other)?;
        let start = Instant::now();
        while NEXT_LIFECYCLE_PAINT.with_borrow(|next| *next) != Some(Some(1)) {
            require(start.elapsed() < Duration::from_secs(4), "old stroke never reached GPUI paint")?;
            cx.background_executor().timer(Duration::from_millis(2)).await;
        }
        toolbar_mouse(toolbar, WM_LBUTTONDOWN)?;
        require(unsafe { GetCapture() } == toolbar, "toolbar did not take capture on addressed down")?;
        drain_toolbar_commands(host.0);
        require(STATE.with_borrow(|s| s.style.brush == crate::core::Brush::Pen), "down unexpectedly chose Marker")?;
        windows.toggle();
        require(unsafe { GetCapture() } != toolbar, "retired toolbar kept capture")?;
        require(!STATE.with_borrow(|s| s.active), "toggle did not end active mode")?;
        require(unsafe { IsWindowVisible(old) } == 0, "old canvas still visible")?;
        // This observation identifies a live GPUI registration, not just an HWND number.
        let retained_after_close = canvas_window::owns(old);
        require(!retained_after_close, "old canvas still registered after ending session")?;
        require(ink_windows::buttons_handle().is_none(), "old toolbar still published")?;
        let (new, new_toolbar, new_generation) = open(cx, &windows).await?;
        require(new_generation != generation, "markup commands did not change generation")?;
        let toolbar_id = gpui::AnyWindowHandle::from(ink_windows::buttons_handle().unwrap()).window_id();
        require(toolbar_id != previous_toolbar_id, "new session reused the toolbar tree")?;
        require(previous_toolbar.update(&mut cx.clone(), |_, _, _| ()).is_err(), "old toolbar remains registered")?;
        toolbar_mouse(new_toolbar, WM_LBUTTONUP)?;
        drain_toolbar_commands(host.0);
        require(STATE.with_borrow(|s| s.style.brush == crate::core::Brush::Pen), "release completed the old toolbar press")?;
        toolbar_mouse(new_toolbar, WM_LBUTTONDOWN)?;
        toolbar_mouse(new_toolbar, WM_LBUTTONUP)?;
        drain_toolbar_commands(host.0);
        require(STATE.with_borrow(|s| s.style.brush == crate::core::Brush::Marker), "fresh click did not choose Marker")?;
        toolbar_action(crate::ui::toolbar::Action::Activate(Item::Pen));
        let new_id = gpui::AnyWindowHandle::from(canvas_window::handle().unwrap()).window_id();
        require(new_id != previous_id, "new session reused the GPUI window")?;
        require(previous_view.update(&mut cx.clone(), |_, _, _| ()).is_err(),
            "previous GPUI window remains registered after re-entry")?;
        canvas_window::send_retired_escape(new, generation);
        let style = STATE.with_borrow(|s| s.style);
        unsafe { SendMessageW(host.0, ink_windows::BUTTON, 17, generation) };
        require(STATE.with_borrow(|s| s.active && s.input == new && s.style.brush == style.brush),
            "late Escape or Marker changed the new session")?;
        STATE.with_borrow_mut(|s| {
            assert!(!s.drawing.undo() && !s.drawing.redo_completed());
            let a = Point { x: 11, y: 31 };
            let b = Point { x: 91, y: 54 };
            assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, a));
            assert_eq!(s.drawing.release(Button::Primary, b), Some(true));
            assert!(s.drawing.undo() && s.drawing.marks().next().is_none());
            assert!(s.drawing.redo_completed() && s.drawing.marks().count() == 1);
        });
        let current_view = canvas_window::handle().unwrap();
        // A refused save must keep the same live canvas, drawing and retry frame.
        let folder = std::path::PathBuf::from("in-memory-fixture");
        STATE.with_borrow_mut(|s| s.draft_folder = Some(folder.clone()));
        exit_markup_after_save(new, new_generation, |_| {
            attempt_draft(
                || Ok(paint::Frame { width: 1, height: 1, pixels: vec![0x123456] }),
                |_, _| Err(io::Error::other("injected write failure")),
            ).is_ok()
        });
        require(STATE.with_borrow(|s| s.active && s.input == new && s.drawing.marks().count() == 1
            && s.pending_frame.is_some()), "failed save ended the session or lost drawing")?;
        exit_markup_after_save(new, new_generation, |_| {
            attempt_draft(|| panic!("retry must not capture again"), |path, frame| {
                assert_eq!(path, folder);
                assert_eq!(frame.pixels, [0x123456]);
                assert_eq!(STATE.with_borrow(|s| s.drawing.marks().count()), 1);
                Ok(())
            }).is_ok()
        });
        require(STATE.with_borrow(|s| !s.active && s.input.is_null() && s.pending_frame.is_none()
            && s.drawing.marks().next().is_none() && s.draft_folder.as_ref() == Some(&folder)),
            "successful save did not retire the session or lost the folder setting")?;
        let start = Instant::now();
        // This time never re-enter: confirm GPUI and native teardown while idle.
        loop {
            if current_view.update(&mut cx.clone(), |_, _, _| ()).is_err()
                && unsafe { IsWindow(new) == 0 && IsWindow(new_toolbar) == 0 } { break; }
            require(start.elapsed() < Duration::from_secs(4), "closed canvas resources survived without re-entry")?;
            cx.background_executor().timer(Duration::from_millis(2)).await;
        }
        println!("fresh_canvas=true fresh_toolbar=true late_commands_ignored=true retired_while_idle=true");
        check_open_failures(cx, &windows).await?;
        check_notice_scope(cx, &windows).await
    }.await;
    STATE.with_borrow_mut(|s| s.host = null_mut());
    let unregistered = unsafe { UnregisterClassW(CLASS, instance) } != 0;
    result.and_then(|()| require(unregistered, "fixture class still in use"))
}

async fn wait_for<T>(cx: &gpui::AsyncApp, label: &str, mut inspect: impl FnMut() -> Option<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        if let Some(value) = inspect() { return Ok(value); }
        require(start.elapsed() < Duration::from_secs(4), label)?;
        cx.background_executor().timer(Duration::from_millis(10)).await;
    }
}

fn key<V: gpui::Render + 'static>(cx: &gpui::AsyncApp, view: gpui::WindowHandle<V>, key: &str) -> io::Result<()> {
    // Dispatch can update the root via listeners; do not borrow it here.
    let (foreground, handled) = gpui::AnyWindowHandle::from(view).update(&mut cx.clone(), |_, window, cx| {
        let foreground = settings_window::hwnd(window).is_some_and(|hwnd| unsafe { GetForegroundWindow() == hwnd });
        (foreground, foreground && window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx))
    }).map_err(io::Error::other)?;
    require(foreground, "owned fixture window is not foreground")?;
    require(handled, "fixture key was not routed")
}

#[test]
#[ignore = "opens owned GPUI markup windows; no physical input, file dialog or capture"]
fn gpui_history_from_toolbar_and_popups() {
    // Address GPUI directly; no dependence on Windows granting foreground activation.
    fn press<V: gpui::Render + 'static>(cx: &gpui::AsyncApp, view: gpui::WindowHandle<V>, key: &str) -> io::Result<bool> {
        gpui::AnyWindowHandle::from(view).update(&mut cx.clone(), |_, w, app| {
            w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), app)
        }).map_err(io::Error::other)
    }
    run_fixture(|cx| async move {
        let instance = unsafe { GetModuleHandleW(null_mut()) };
        let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
        require(unsafe { RegisterClassW(&class) } != 0, "register history fixture")?;
        let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
        STATE.with_borrow_mut(|s| s.host = host.0);
        let windows = Windows::create(instance, settings::DEFAULT)?;
        let result = async {
            let (_, toolbar, session) = open(&cx, &windows).await?;
            let marks = || STATE.with_borrow(|s| s.drawing.marks().cloned().collect::<Vec<_>>());
            STATE.with_borrow_mut(|s| {
                for y in [20, 60] {
                    assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, Point { x: 10, y }));
                    assert_eq!(s.drawing.release(Button::Primary, Point { x: 90, y }), Some(true));
                }
            });
            let both = marks();
            let painted = |count| wait_for(&cx, "history not repainted", move || {
                (NEXT_LIFECYCLE_PAINT.replace(Some(None)) == Some(Some(count))).then_some(())
            });
            NEXT_LIFECYCLE_PAINT.set(Some(None));
            canvas_window::refresh().map_err(io::Error::other)?;
            painted(2).await?;
            let row = ink_windows::buttons_handle().unwrap();
            let focused = row.update(&mut cx.clone(), |v, w, _| v.focus_command(Item::Camera, w)).map_err(io::Error::other)?;
            require(focused == Item::Camera, "camera not in row")?;
            STATE.with_borrow_mut(|s| s.screenshot_busy = true);
            press(&cx, row, "ctrl-z")?;
            require(marks() == both, "modal save changed history")?;
            require(finish_screenshot(session), "save completion")?;
            require(press(&cx, row, "ctrl-z")?, "camera did not handle undo")?;
            painted(1).await?;
            require(marks() == both[..1] && ink_windows::test_toolbar_items().is_some_and(|items|
                items.iter().any(|i| i.button == Item::Camera && i.focused)), "camera undo or focus")?;
            press(&cx, row, "ctrl-y")?;
            painted(2).await?;
            require(marks() == both, "camera redo")?;
            for key in ["z", "ctrl-shift-z", "ctrl-alt-z"] {
                press(&cx, row, key)?;
                require(marks() == both, "wrong shortcut changed history")?;
            }
            row.update(&mut cx.clone(), |_, w, _| w.blur()).map_err(io::Error::other)?;
            press(&cx, row, "ctrl-z")?;
            require(marks() == both[..1], "unfocused row undo")?;
            press(&cx, row, "ctrl-y")?;
            require(marks() == both, "unfocused row redo")?;
            let dpi = unsafe { GetDpiForWindow(toolbar) };
            ink_windows::test_resize_toolbar(panel::scale(222, dpi))?;
            wait_for(&cx, "More layout", || ink_windows::toolbar_anchor(toolbar, Item::More).ok()).await?;
            ink_windows::TEST_PASSIVE_POPUPS.set(true);
            ink_windows::open_overflow(&mut cx.clone(), None).map_err(io::Error::other)?;
            let menu = wait_for(&cx, "More menu", ink_windows::test_popup_handle).await?;
            press(&cx, menu, "ctrl-z")?;
            require(marks() == both[..1] && ink_windows::test_popup_handle() == Some(menu), "menu undo")?;
            require(ink_windows::close_popup(&mut cx.clone()), "close More")?;
            toolbar_options::open(Item::More, true).map_err(io::Error::other)?;
            let dim = wait_for(&cx, "Dimming", toolbar_options::test_handle).await?;
            press(&cx, dim, "ctrl-y")?;
            let focused = dim.update(&mut cx.clone(), |v, w, _| v.focus_ring_visible(w)).map_err(io::Error::other)?;
            require(focused && marks() == both && toolbar_options::test_handle() == Some(dim) && ink_windows::session() == session,
                "slider redo changed session or focus")
        }.await;
        ink_windows::TEST_PASSIVE_POPUPS.set(false);
        windows.hide();
        STATE.with_borrow_mut(|s| s.host = null_mut());
        drop(windows);
        drop(host);
        require(unsafe { UnregisterClassW(CLASS, instance) } != 0, "release history fixture")?;
        result
    });
}

async fn check_overflow(cx: &gpui::AsyncApp) -> io::Result<()> {
    use crate::ui::ink_menu::Choice;
    use gpui::{Render, WindowHandle};

    fn repeat_escape<V: Render + 'static>(cx: &gpui::AsyncApp, view: WindowHandle<V>) -> io::Result<()> {
        let hwnd = view.update(&mut cx.clone(), |_, window, _| settings_window::hwnd(window))
            .map_err(io::Error::other)?.ok_or_else(|| io::Error::other("missing repeat target"))?;
        require(unsafe { GetForegroundWindow() == hwnd }, "repeat target lost foreground")?;
        // SAFETY: Address only the foreground HWND of this fixture; no global input.
        unsafe { SendMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as usize, (1 << 30) | (1 << 16) | 1) };
        Ok(())
    }

    let instance = unsafe { GetModuleHandleW(null_mut()) };
    let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
    require(unsafe { RegisterClassW(&class) } != 0, "register fixture class")?;
    let result = async {
        let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
        STATE.with_borrow_mut(|s| s.host = host.0);
        let windows = Windows::create(instance, settings::DEFAULT)?;
        let result = async {
            let (_, toolbar, session) = open(cx, &windows).await?;
            let dpi = unsafe { GetDpiForWindow(toolbar) };
            ink_windows::test_resize_toolbar(panel::scale(222, dpi))?;
            wait_for(cx, "More never painted", || ink_windows::toolbar_anchor(toolbar, Item::More).ok()).await?;
            require(ink_windows::focus_toolbar(Item::More), "could not focus More")?;
            key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
            let menu = wait_for(cx, "More did not open", ink_windows::test_popup_handle).await?;
            for (arrow, expected) in [("right", Item::Dim), ("left", Item::Shape), ("right", Item::Dim)] {
                key(cx, menu, arrow)?;
                let focused = menu.update(&mut cx.clone(), |view, window, _| view.focused_choice(window))
                    .map_err(io::Error::other)?;
                require(focused == Some(Choice::Overflow(expected)) && toolbar_options::test_handle().is_none(),
                    "horizontal arrow failed to move focus without opening parameters")?;
            }
            key(cx, menu, "enter")?;
            let dim = wait_for(cx, "Dimming did not replace More", toolbar_options::test_handle).await?;
            let has_ring = dim.update(&mut cx.clone(), |view, window, _| view.focus_ring_visible(window))
                .map_err(io::Error::other)?;
            require(has_ring, "keyboard-opened Dimming did not show its focus ring")?;
            repeat_escape(cx, dim)?;
            cx.background_executor().timer(Duration::from_millis(30)).await;
            require(toolbar_options::test_handle() == Some(dim), "held Escape closed Dimming without a fresh press")?;
            require(ink_windows::test_popup_handle().is_none(), "More remained registered over Dimming")?;
            key(cx, dim, "escape")?;
            let back = wait_for(cx, "Escape did not reopen More", ink_windows::test_popup_handle).await?;
            require(toolbar_options::test_handle().is_none(), "Dimming remained registered after Escape")?;
            let focused = back.update(&mut cx.clone(), |view, window, _| view.focused_choice(window))
                .map_err(io::Error::other)?;
            require(focused == Some(Choice::Overflow(Item::Dim)), "More did not restore focus to Dimming")?;
            repeat_escape(cx, back)?;
            cx.background_executor().timer(Duration::from_millis(30)).await;
            require(ink_windows::test_popup_handle() == Some(back), "held Escape closed the parent menu")?;
            key(cx, back, "escape")?;
            wait_for(cx, "Escape did not close More or return native toolbar focus", || {
                (ink_windows::test_popup_handle().is_none() && unsafe { GetForegroundWindow() == toolbar }).then_some(())
            }).await?;
            require(STATE.with_borrow(|s| s.active && !s.picking && s.drawing.marks().next().is_none())
                && ink_windows::session() == session, "closing menus changed the markup session")?;
            let toolbar_view = ink_windows::buttons_handle().unwrap();
            repeat_escape(cx, toolbar_view)?;
            cx.background_executor().timer(Duration::from_millis(30)).await;
            require(STATE.with_borrow(|s| s.active) && ink_windows::session() == session,
                "held Escape ended markup after returning to the toolbar")?;
            // Enter must now act on More, not on a hidden command or the canvas.
            key(cx, toolbar_view, "enter")?;
            let menu = wait_for(cx, "toolbar focus did not return to More", ink_windows::test_popup_handle).await?;
            key(cx, menu, "down")?;
            // A settings notification also refreshes automatic ink for the actual
            // Windows theme. A manual RGB makes an unintended selection detectable.
            select_ink(InkSelection::Custom([0x12, 0x34, 0x56]));
            let before = STATE.with_borrow(|s| (s.ink_selection, s.style, s.applied_dim, s.veil_muted));
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            require(unsafe { GetMonitorInfoW(MonitorFromWindow(toolbar, MONITOR_DEFAULTTONEAREST), &mut info) != 0 },
                "cannot read fixture work area")?;
            let threshold = panel::scale(312, dpi);
            let client_width = || -> io::Result<i32> {
                let mut bounds = RECT::default();
                require(unsafe { GetClientRect(toolbar, &mut bounds) != 0 }, "cannot read toolbar client")?;
                Ok(bounds.right - bounds.left)
            };
            let work = |width| RECT { right: info.rcWork.left + width, ..info.rcWork };
            TEST_TOOLBAR_WORK_AREA.set(Some(work(threshold - 1)));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            let old_menu = gpui::AnyWindowHandle::from(menu).window_id();
            let menu = wait_for(cx, "More did not refresh its commands at the wider threshold", || {
                ink_windows::test_popup_handle().filter(|handle| gpui::AnyWindowHandle::from(*handle).window_id() != old_menu)
            }).await?;
            let layout = menu.update(&mut cx.clone(), |view, window, _| (view.overflow_commands(), view.focused_choice(window)))
                .map_err(io::Error::other)?;
            require(layout == (Some([Some(Item::Shape), Some(Item::Dim), Some(Item::Camera), None, None, None]),
                Some(Choice::Overflow(Item::Dim))), "reflow lost focus or kept returned commands in More")?;
            require(client_width()? == panel::scale(267, dpi), "host did not choose the lower layout tier")?;
            let popup_rect = || -> io::Result<RECT> {
                let hwnd = menu.update(&mut cx.clone(), |_, w, _| settings_window::hwnd(w))
                    .map_err(io::Error::other)?.ok_or_else(|| io::Error::other("missing More HWND"))?;
                ink_windows::client_screen_rect(hwnd)
            };
            let initial_popup = popup_rect()?;
            let shift = panel::scale(40, dpi);
            let previous_work = work(threshold - 1);
            require(previous_work.right + shift <= info.rcWork.right, "fixture work area cannot be shifted")?;
            TEST_TOOLBAR_WORK_AREA.set(Some(RECT {
                left: previous_work.left + shift, right: previous_work.right + shift, ..previous_work
            }));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "open More stayed at its old anchor after the work area shifted", || {
                popup_rect().ok().filter(|rect| rect.left == initial_popup.left + shift)
            }).await?;
            require(client_width()? == panel::scale(267, dpi)
                && menu.update(&mut cx.clone(), |view, window, _| view.focused_choice(window))
                    .map_err(io::Error::other)? == Some(Choice::Overflow(Item::Dim)),
                "same-tier work-area shift changed the menu or its focus")?;
            // At the next threshold Camera comes back; More still exists.
            key(cx, menu, "down")?;
            require(menu.update(&mut cx.clone(), |view, window, _| view.focused_choice(window))
                .map_err(io::Error::other)? == Some(Choice::Overflow(Item::Camera)), "fixture did not focus Camera")?;
            // Only substitute the monitor's available rectangle. The host must
            // calculate and apply the new width, not receive a pre-sized client.
            let mark = Point { x: 10, y: 10 };
            let expected = STATE.with_borrow_mut(|s| {
                for end in [Point { x: 30, y: 30 }, Point { x: 40, y: 40 }] {
                    assert!(s.drawing.begin(Button::Primary, Tool::Freehand, s.style, mark));
                    assert_eq!(s.drawing.release(Button::Primary, end), Some(true));
                }
                assert!(s.drawing.undo());
                s.drawing.marks().map(|m| m.geometry.clone()).collect::<Vec<_>>()
            });
            canvas_window::refresh().map_err(io::Error::other)?;
            TEST_TOOLBAR_WORK_AREA.set(Some(work(threshold)));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "host work-area notification did not return focus to Camera", || {
                (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Camera)).then_some(())
            }).await?;
            require(client_width()? == threshold && ink_windows::toolbar_anchor(toolbar, Item::More).is_ok()
                && unsafe { GetDpiForWindow(toolbar) } == dpi && ink_windows::session() == session,
                "host changed DPI, retired the session, or lost More at the upper tier")?;
            eprintln!("work area {} -> {} px at {dpi} DPI; toolbar client {} -> {} px; focus Camera", threshold - 1, threshold, panel::scale(267, dpi), client_width()?);
            require(STATE.with_borrow_mut(|s| {
                let same = s.drawing.marks().map(|m| m.geometry.clone()).eq(expected.iter().cloned());
                same && s.drawing.redo_completed() && s.drawing.marks().count() == 2 && s.drawing.undo()
            }), "work-area resize lost the drawing or its redo history")?;
            let camera_hint = Item::Camera.spec(settings_window::language()).1;
            wait_for(cx, "Camera did not show a keyboard hint before narrowing", || {
                ink_windows::test_visible_toolbar_hint(cx).filter(|text| *text == camera_hint)
            }).await?;
            TEST_TOOLBAR_WORK_AREA.set(Some(work(threshold - 1)));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            let more_hint = Item::More.spec(settings_window::language()).1;
            wait_for(cx, "work-area narrowing moved focus without refreshing the keyboard hint", || {
                (ink_windows::test_toolbar_has_focus(Item::More)
                    && ink_windows::test_visible_toolbar_hint(cx) == Some(more_hint)).then_some(())
            }).await?;
            require(STATE.with_borrow(|s| s.active && s.drawing.marks().map(|m| &m.geometry).eq(expected.iter()))
                && ink_windows::session() == session, "hint reflow changed the session or drawing")?;
            TEST_TOOLBAR_WORK_AREA.set(Some(work(threshold)));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "focus did not return to Camera after widening", || {
                ink_windows::test_toolbar_has_focus(Item::Camera).then_some(())
            }).await?;
            STATE.with_borrow_mut(|s| s.drawing = Drawing::default());
            canvas_window::refresh().map_err(io::Error::other)?;
            TEST_TOOLBAR_WORK_AREA.set(None);
            require(ink_windows::focus_toolbar(Item::More), "could not focus More at the last threshold")?;
            ink_windows::test_resize_toolbar(panel::scale(348, dpi))?;
            wait_for(cx, "expansion did not move focus from the disappearing More button to Shape", || {
                ink_windows::test_toolbar_has_focus(Item::Shape).then_some(())
            }).await?;
            ink_windows::test_resize_toolbar(panel::scale(312, dpi))?;
            wait_for(cx, "More did not return after narrowing", || ink_windows::toolbar_anchor(toolbar, Item::More).ok()).await?;
            require(ink_windows::test_toolbar_has_focus(Item::More), "focus did not follow hidden Shape back to More")?;
            key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
            let menu = wait_for(cx, "More did not reopen after narrowing", ink_windows::test_popup_handle).await?;
            key(cx, menu, "down")?;
            key(cx, menu, "enter")?;
            wait_for(cx, "Dimming did not reopen for the width change", toolbar_options::test_handle).await?;
            ink_windows::test_resize_toolbar(panel::scale(348, dpi))?;
            wait_for(cx, "Dimming stayed on the old anchor after expansion", || {
                (toolbar_options::test_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Dim)).then_some(())
            }).await?;
            toolbar_mouse_on(toolbar, Item::Dim, WM_LBUTTONDOWN)?;
            toolbar_mouse_on(toolbar, Item::Dim, WM_LBUTTONUP)?;
            let dim = wait_for(cx, "addressed click did not open Dimming", toolbar_options::test_handle).await?;
            require(!dim.update(&mut cx.clone(), |view, window, _| view.focus_ring_visible(window))
                .map_err(io::Error::other)?, "mouse-opened Dimming showed a keyboard focus ring")?;
            let dim_hwnd = dim.update(&mut cx.clone(), |_, window, _| settings_window::hwnd(window))
                .map_err(io::Error::other)?.ok_or_else(|| io::Error::other("missing Dimming HWND"))?;
            let full_work = work(panel::scale(348, dpi));
            let shifted = RECT { left: full_work.left + 4, right: full_work.right + 4, ..full_work };
            TEST_TOOLBAR_WORK_AREA.set(Some(shifted));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "direct Dimming did not follow its visible toolbar anchor", || {
                let row = ink_windows::client_screen_rect(toolbar).ok()?;
                let card = ink_windows::client_screen_rect(dim_hwnd).ok()?;
                let left = shifted.left + panel::scale(4, dpi);
                let right = shifted.right - panel::scale(4, dpi);
                let width = card.right - card.left;
                let button = ink_windows::toolbar_anchor(toolbar, Item::Dim).ok()?;
                let expected = (button.left + (button.right - button.left - width) / 2).clamp(left, right - width);
                (row.left == shifted.left && card.left == expected && unsafe { GetForegroundWindow() } == dim_hwnd
                    && (card.top - row.bottom == panel::scale(6, dpi) || row.top - card.bottom == panel::scale(6, dpi))).then_some(())
            }).await?;
            key(cx, dim, "escape")?;
            wait_for(cx, "mouse-opened Dimming lost Escape or toolbar focus", || {
                (toolbar_options::test_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Dim)).then_some(())
            }).await?;
            key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
            wait_for(cx, "keyboard did not open direct Dimming", toolbar_options::test_handle).await?;
            TEST_TOOLBAR_WORK_AREA.set(Some(work(panel::scale(348, dpi) - 1)));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "direct Dimming did not transfer focus and hint to More", || {
                (toolbar_options::test_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::More)
                    && ink_windows::test_visible_toolbar_hint(cx) == Some(more_hint)).then_some(())
            }).await?;
            TEST_TOOLBAR_WORK_AREA.set(Some(shifted));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "focus did not follow Dimming back to the toolbar", || {
                ink_windows::test_toolbar_has_focus(Item::Dim).then_some(())
            }).await?;
            require(ink_windows::focus_toolbar(Item::Palette), "could not focus Palette")?;
            key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
            let palette = wait_for(cx, "direct Palette did not open", ink_windows::test_popup_handle).await?;
            let palette_hwnd = palette.update(&mut cx.clone(), |_, window, _| settings_window::hwnd(window))
                .map_err(io::Error::other)?.ok_or_else(|| io::Error::other("missing Palette HWND"))?;
            let palette_before = ink_windows::client_screen_rect(palette_hwnd)?;
            let palette_focus = palette.update(&mut cx.clone(), |view, window, _| view.focused_choice(window))
                .map_err(io::Error::other)?;
            let shifted_again = RECT { left: shifted.left + 4, right: shifted.right + 4, ..shifted };
            TEST_TOOLBAR_WORK_AREA.set(Some(shifted_again));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "direct Palette stayed at its old anchor", || {
                let card = ink_windows::client_screen_rect(palette_hwnd).ok()?;
                (card.left == palette_before.left + 4 && unsafe { GetForegroundWindow() } == palette_hwnd).then_some(())
            }).await?;
            require(palette.update(&mut cx.clone(), |view, window, _| view.focused_choice(window))
                .map_err(io::Error::other)? == palette_focus, "Palette reflow changed focus")?;
            key(cx, palette, "escape")?;
            wait_for(cx, "Palette did not restore its toolbar focus", || {
                (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Palette)).then_some(())
            }).await?;
            // At 340 px the ordinary upper row has room for both full cards.
            // At 325 px the palette still requires the approved side layout.
            let wide_work = |height| RECT { right: info.rcWork.left + ((1431 * dpi + 108) / 216) as i32,
                bottom: info.rcWork.top + ((height * dpi + 108) / 216) as i32, ..info.rcWork };
            let upper_work = wide_work(340);
            TEST_TOOLBAR_WORK_AREA.set(Some(upper_work));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            let upper_row = wait_for(cx, "340px toolbar did not choose the ordinary upper anchor", || {
                let row = ink_windows::client_screen_rect(toolbar).ok()?;
                (row.top - upper_work.top == panel::scale(6, dpi)
                    && row.right - row.left == panel::scale(384, dpi)).then_some(row)
            }).await?;
            for item in [Item::Dim, Item::Palette] {
                require(ink_windows::focus_toolbar(item), "could not focus upper-row command")?;
                key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
                let card = if item == Item::Dim {
                    let view = wait_for(cx, "340px Dimming did not open", toolbar_options::test_handle).await?;
                    let hwnd = view.update(&mut cx.clone(), |_, w, _| settings_window::hwnd(w)).map_err(io::Error::other)?;
                    let card = ink_windows::client_screen_rect(hwnd.ok_or_else(|| io::Error::other("missing Dimming HWND"))?)?;
                    key(cx, view, "escape")?;
                    card
                } else {
                    let view = wait_for(cx, "340px palette did not open", ink_windows::test_popup_handle).await?;
                    let hwnd = view.update(&mut cx.clone(), |_, w, _| settings_window::hwnd(w)).map_err(io::Error::other)?;
                    let card = ink_windows::client_screen_rect(hwnd.ok_or_else(|| io::Error::other("missing Palette HWND"))?)?;
                    key(cx, view, "escape")?;
                    card
                };
                let size = if item == Item::Dim { (250, 86) } else { (202, 89) };
                let row = ink_windows::client_screen_rect(toolbar)?;
                require((row.left, row.top, row.right, row.bottom) == (upper_row.left, upper_row.top, upper_row.right, upper_row.bottom)
                    && card.top - row.bottom == panel::scale(6, dpi)
                    && (card.right - card.left, card.bottom - card.top) == (panel::scale(size.0, dpi), panel::scale(size.1, dpi))
                    && card.bottom < upper_work.bottom, "340px card moved the row or missed the full client geometry")?;
                eprintln!("340px {item:?}: row bottom={}, card bottom={}, gap={}", row.bottom - upper_work.top,
                    card.bottom - upper_work.top, card.top - row.bottom);
                wait_for(cx, "upper-row popup did not restore focus", || {
                    (toolbar_options::test_handle().is_none() && ink_windows::test_popup_handle().is_none()
                        && ink_windows::test_toolbar_has_focus(item)).then_some(())
                }).await?;
            }
            let side_work = RECT { right: info.rcWork.left + ((1431 * dpi + 108) / 216) as i32,
                bottom: info.rcWork.top + ((220 * dpi + 108) / 216) as i32, ..info.rcWork };
            TEST_TOOLBAR_WORK_AREA.set(Some(side_work));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "F220 toolbar did not reach its centered height", || {
                let row = ink_windows::client_screen_rect(toolbar).ok()?;
                (row.top == side_work.top + (side_work.bottom - side_work.top - (row.bottom - row.top)) / 2).then_some(())
            }).await?;
            key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
            let palette = wait_for(cx, "F220 palette did not open", ink_windows::test_popup_handle).await?;
            // Custom ink is already selected; the next keyboard command opens
            // that row, without opening RGB or engaging the eyedropper.
            key(cx, palette, "enter")?;
            let custom = wait_for(cx, "F220 Custom Color did not open RGB and eyedropper commands", || {
                ink_windows::test_popup_handle().filter(|handle| *handle != palette)
            }).await?;
            let snapshot = custom.update(&mut cx.clone(), |view, w, _| (view.menu(), view.focused_choice(w), settings_window::hwnd(w)))
                .map_err(io::Error::other)?;
            require(matches!(snapshot.0, crate::ui::ink_menu::Menu::Custom) && snapshot.1 == Some(Choice::PickRgb),
                "F220 Custom Color opened the wrong view or focus")?;
            let card = ink_windows::client_screen_rect(snapshot.2.ok_or_else(|| io::Error::other("missing Custom HWND"))?)?;
            let row = ink_windows::client_screen_rect(toolbar)?;
            require(card.left - row.right == panel::scale(8, dpi) && card.right <= side_work.right
                && card.top >= side_work.top && card.bottom <= side_work.bottom
                && card.bottom - card.top == panel::scale(78, dpi), "F220 Custom Color did not place both commands beside the row")?;
            key(cx, custom, "down")?;
            require(custom.update(&mut cx.clone(), |view, w, _| view.focused_choice(w)).map_err(io::Error::other)?
                == Some(Choice::Eyedropper), "F220 eyedropper is unreachable")?;
            key(cx, custom, "escape")?;
            wait_for(cx, "F220 Custom Color did not restore toolbar focus", || {
                (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Palette)).then_some(())
            }).await?;
            TEST_TOOLBAR_WORK_AREA.set(Some(work(panel::scale(222, dpi))));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "500px tier never painted More", || ink_windows::toolbar_anchor(toolbar, Item::More).ok()).await?;
            require(ink_windows::focus_toolbar(Item::More), "could not focus More at 500px")?;
            key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
            let short_menu = wait_for(cx, "500px More did not open", ink_windows::test_popup_handle).await?;
            let short_hwnd = short_menu.update(&mut cx.clone(), |_, window, _| settings_window::hwnd(window))
                .map_err(io::Error::other)?.ok_or_else(|| io::Error::other("missing 500px More HWND"))?;
            let before_narrow = ink_windows::client_screen_rect(short_hwnd)?;
            let focused_before = short_menu.update(&mut cx.clone(), |view, w, _| view.focused_choice(w))
                .map_err(io::Error::other)?;
            let narrowed = work(((480 * dpi + 108) / 216) as i32);
            require(focused_before.is_some() && before_narrow.right > narrowed.right,
                "500px menu must have focus and would exceed the new work area without reflow")?;
            TEST_TOOLBAR_WORK_AREA.set(Some(narrowed));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "More did not fit the narrowed work area at the same tier", || {
                let card = ink_windows::client_screen_rect(short_hwnd).ok()?;
                let row = ink_windows::client_screen_rect(toolbar).ok()?;
                let margin = panel::scale(4, dpi);
                let gap = panel::scale(6, dpi);
                (card.left == narrowed.left + margin && card.right == narrowed.right - margin
                    && (card.top - row.bottom == gap || row.top - card.bottom == gap)
                    && unsafe { GetForegroundWindow() } == short_hwnd).then_some(())
            }).await?;
            require(ink_windows::test_popup_handle() == Some(short_menu)
                && short_menu.update(&mut cx.clone(), |view, w, _| view.focused_choice(w))
                    .map_err(io::Error::other)? == focused_before,
                "same-tier narrowing replaced More or lost its focus")?;
            let after_narrow = ink_windows::client_screen_rect(short_hwnd)?;
            eprintln!("More work width {} -> {} px, card {} -> {} px; same HWND and focus",
                panel::scale(222, dpi), narrowed.right - narrowed.left,
                before_narrow.right - before_narrow.left, after_narrow.right - after_narrow.left);
            require(STATE.with_borrow(|s| s.active && !s.screenshot_busy && !s.picking && s.drawing.marks().next().is_none()
                && (s.ink_selection, s.style, s.applied_dim, s.veil_muted) == before)
                && ink_windows::session() == session, "expansion activated an action or changed the session")?;

            // Unlike the palette-only fixture, use the real command queue and canvas.
            let compact_work = wide_work(203);
            TEST_TOOLBAR_WORK_AREA.set(Some(compact_work));
            unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
            wait_for(cx, "203px toolbar did not return Palette to the row", || {
                let row = ink_windows::client_screen_rect(toolbar).ok()?;
                (row.top - compact_work.top == panel::scale(1, dpi)
                    && ink_windows::toolbar_anchor(toolbar, Item::Palette).is_ok()).then_some(())
            }).await?;
            let canvas = STATE.with_borrow(|s| s.input);
            let drag = |index: usize, button: Button| -> io::Result<()> {
                let (down, up, mask) = match button {
                    Button::Primary => (WM_LBUTTONDOWN, WM_LBUTTONUP, 1),
                    Button::Secondary => (WM_RBUTTONDOWN, WM_RBUTTONUP, 2),
                };
                let mut client = RECT::default();
                // SAFETY: Send only to the live canvas owned by this fixture.
                unsafe {
                    require(STATE.with_borrow(|s| s.input == canvas && s.active) && GetClientRect(canvas, &mut client) != 0,
                        "missing current fixture canvas")?;
                    let x = client.right / 2 + 40 * index as i32;
                    let y = client.bottom / 2;
                    require(x + 20 < client.right && y + 20 < client.bottom, "stroke outside the fixture canvas")?;
                    let pack = |x: i32, y: i32| (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize;
                    SendMessageW(canvas, down, mask, pack(x, y));
                    SendMessageW(canvas, WM_MOUSEMOVE, mask, pack(x + 12, y + 12));
                    SendMessageW(canvas, up, 0, pack(x + 20, y + 20));
                }
                Ok(())
            };
            let stroke = |index| drag(index, Button::Primary);
            let mut colors = Vec::new();
            for (swatch, rgb, keys) in [
                (InkSelection::Blue, [0x24, 0x69, 0xbf], ["down", "left"]),
                (InkSelection::Carmine, [0xca, 0x35, 0x38], ["right", "right"]),
            ] {
                require(ink_windows::focus_toolbar(Item::Palette), "could not focus compact Palette")?;
                key(cx, ink_windows::buttons_handle().unwrap(), "enter")?;
                let palette = wait_for(cx, "compact Palette did not open", ink_windows::test_popup_handle).await?;
                let popup = palette.update(&mut cx.clone(), |_, w, _| settings_window::hwnd(w))
                    .map_err(io::Error::other)?.ok_or_else(|| io::Error::other("missing compact Palette HWND"))?;
                let card = ink_windows::client_screen_rect(popup)?;
                let row = ink_windows::client_screen_rect(toolbar)?;
                require(card.right - card.left == panel::scale(224, dpi)
                    && card.top - row.bottom == panel::scale(4, dpi)
                    && card.bottom == compact_work.bottom - panel::scale(1, dpi),
                    "203px stroke probe is not exercising the compact Palette")?;
                let old = STATE.with_borrow(|s| s.ink_selection);
                for step in keys { key(cx, palette, step)?; }
                require(palette.update(&mut cx.clone(), |view, w, _| view.focused_choice(w)).map_err(io::Error::other)?
                    == Some(Choice::Ink(swatch)), "wrong compact Palette target")?;
                require(STATE.with_borrow(|s| s.ink_selection == old
                    && s.drawing.marks().map(|mark| mark.style.rgb).eq(colors.iter().copied())),
                    "palette navigation changed the color or history")?;
                key(cx, palette, "enter")?;
                wait_for(cx, "compact Palette did not commit or restore focus", || {
                    (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Palette)
                        && STATE.with_borrow(|s| s.ink_selection == swatch)).then_some(())
                }).await?;
                require(STATE.with_borrow(|s| s.style.rgb == rgb
                    && s.drawing.marks().map(|mark| mark.style.rgb).eq(colors.iter().copied())),
                    "palette commit failed or recolored history")?;
                stroke(colors.len())?;
                colors.push(rgb);
                require(STATE.with_borrow(|s| !s.drawing.has_gesture()
                    && s.drawing.marks().map(|mark| mark.style.rgb).eq(colors.iter().copied())),
                    "next stroke did not keep the chosen color or altered history")?;
            }
            eprintln!("203px palette → canvas: blue #2469BF, red #CA3538; previous stroke unchanged");

            use crate::ui::ink_menu::StrokeWidth::{Medium, Thick, Thin};
            let toolbar_view = ink_windows::buttons_handle().unwrap();
            let style_before = STATE.with_borrow(|s| s.style);
            for (step, target) in [("tab", Item::Width), ("shift-tab", Item::Palette), ("tab", Item::Width)] {
                key(cx, toolbar_view, step)?;
                require(ink_windows::test_toolbar_has_focus(target) && ink_windows::test_popup_handle().is_none()
                    && STATE.with_borrow(|s| s.style == style_before && s.drawing.marks().count() == 2),
                    "toolbar traversal did not move focus alone")?;
            }
            let mut widths = vec![style_before.width.get(); colors.len()];
            for (old, target, key_name, confirm, expected) in [
                (Medium, Thick, "tab", "space", 8),
                (Thick, Thin, "tab", "enter", 2),
                (Thin, Medium, "tab", "enter", 4),
            ] {
                key(cx, toolbar_view, "enter")?;
                let menu = wait_for(cx, "Stroke Width did not open", ink_windows::test_popup_handle).await?;
                let focused = || menu.update(&mut cx.clone(), |v, w, _| v.focused_choice(w)).map_err(io::Error::other);
                require(focused()? == Some(Choice::Width(old)), "Stroke Width did not focus current value")?;
                key(cx, menu, key_name)?;
                require(focused()? == Some(Choice::Width(target)) && STATE.with_borrow(|s| s.style.width == old.value()
                    && s.drawing.marks().map(|mark| mark.style.width.get()).eq(widths.iter().copied())),
                    "Stroke Width navigation changed selection or history")?;
                key(cx, menu, confirm)?;
                wait_for(cx, "Stroke Width did not commit or restore focus", || {
                    (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Width)
                        && STATE.with_borrow(|s| s.style.width.get() == expected)).then_some(())
                }).await?;
                stroke(widths.len())?;
                widths.push(expected);
                require(STATE.with_borrow(|s| !s.drawing.has_gesture()
                    && s.drawing.marks().map(|mark| mark.style.width.get()).eq(widths.iter().copied())
                    && s.drawing.marks().map(|mark| mark.style.rgb).eq(colors.iter().copied().chain(std::iter::repeat_n(style_before.rgb, widths.len() - colors.len())))),
                    "next stroke did not keep the chosen width or altered history")?;
            }
            eprintln!("203px width → canvas: 4 → 8 → 2 → 4 DIP; previous strokes unchanged");

            use crate::core::{Geometry, ShapeContour, ShapeFill, ShapeStyle};
            let baseline = STATE.with_borrow(|s| s.style.shape);
            let context = async |item| -> io::Result<_> {
                toolbar_mouse_on(toolbar, item, WM_RBUTTONDOWN)?;
                toolbar_mouse_on(toolbar, item, WM_RBUTTONUP)?;
                wait_for(cx, "right-click did not open the shape menu", ink_windows::test_popup_handle).await
            };
            let saved_marks = STATE.with_borrow(|s| s.drawing.marks()
                .map(|m| (m.geometry.clone(), m.style)).collect::<Vec<_>>());
            let menu = context(Item::Rectangle).await?;
            key(cx, menu, "down")?;
            require(menu.update(&mut cx.clone(), |v, w, _| v.focused_choice(w)).map_err(io::Error::other)?
                == Some(Choice::Contour(ShapeContour::Solid)), "unexpected contour focus")?;
            key(cx, menu, "escape")?;
            wait_for(cx, "Escape did not restore Rectangle focus", || {
                (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Rectangle)).then_some(())
            }).await?;
            require(STATE.with_borrow(|s| s.style.shape == baseline && matches!(s.tool, Tool::Freehand)),
                "right-click or Escape changed the current tool or shape style")?;
            let menu = context(Item::Ellipse).await?;
            key(cx, menu, "down")?;
            key(cx, menu, "enter")?;
            let expected = ShapeStyle { contour: ShapeContour::Solid, fill: ShapeFill::Translucent };
            wait_for(cx, "contour did not apply or restore Ellipse focus", || {
                (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Ellipse)
                    && STATE.with_borrow(|s| s.style.shape == expected)).then_some(())
            }).await?;
            require(STATE.with_borrow(|s| matches!(s.tool, Tool::Freehand)
                && s.drawing.marks().map(|m| (&m.geometry, m.style)).eq(saved_marks.iter().map(|(g, s)| (g, *s)))),
                "shape menu changed the current tool or earlier marks")?;
            drag(saved_marks.len(), Button::Secondary)?;
            require(ink_windows::test_popup_handle().is_none() && STATE.with_borrow(|s| !s.drawing.has_gesture()
                && s.drawing.marks().count() == saved_marks.len() + 1
                && s.drawing.marks().last().is_some_and(|mark| mark.style.shape == expected
                    && matches!(mark.geometry, Geometry::Outline { shape: Outline::Rectangle, anchor, end } if anchor != end))),
                "right drag on canvas did not produce the styled rectangle without opening a menu")?;
            eprintln!("203px shape context: right-click Rectangle + Escape; right-click Ellipse + commit; canvas right-drag paints Solid/Translucent Rectangle");
            Ok(())
        }.await;
        TEST_TOOLBAR_WORK_AREA.set(None);
        windows.hide();
        result
    }.await;
    STATE.with_borrow_mut(|s| s.host = null_mut());
    let unregistered = unsafe { UnregisterClassW(CLASS, instance) } != 0;
    result.and_then(|()| require(unregistered, "fixture class still in use"))
}

#[test]
#[ignore = "opens owned GPUI markup and menu windows; run separately without physical input"]
fn gpui_overflow_dimming_escape_returns_through_parent() {
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!previous.is_null());
    struct Restore(DPI_AWARENESS_CONTEXT);
    impl Drop for Restore {
        fn drop(&mut self) { unsafe { SetThreadDpiAwarenessContext(self.0); } }
    }
    let _restore = Restore(previous);
    run_fixture(|cx| async move { check_overflow(&cx).await });
}

#[test]
#[ignore = "opens owned GPUI markup windows; run separately without physical input"]
fn gpui_two_entries_measure_session_lifetime() {
    run_fixture(|cx| async move { check(&cx).await });
}

#[test]
#[ignore = "opens the production GPUI Settings window on an empty fixture"]
fn gpui_settings_capture_defaults_off() {
    use windows::core::Interface;
    use windows::Win32::{
        Foundation::HWND as ComHwnd,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
        UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTogglePattern, TreeScope_Descendants, UIA_CheckBoxControlTypeId, UIA_TogglePatternId, ToggleState_Off},
    };

    fn inspect(raw: usize) -> windows::core::Result<(String, Vec<(String, String, bool)>)> {
        // SAFETY: This worker owns no windows and uses only the fixture HWND.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()?; }
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) { unsafe { CoUninitialize() }; }
        }
        let _apartment = Apartment;
        // SAFETY: The GUI task keeps the Settings window live and pumps messages.
        unsafe {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let root = uia.ElementFromHandle(ComHwnd(raw as *mut _))?;
            let condition = uia.CreateTrueCondition()?;
            let children = root.FindAll(TreeScope_Descendants, &condition)?;
            let mut items = Vec::new();
            for index in 0..children.Length()? {
                let child = children.GetElement(index)?;
                if child.CurrentProcessId()? == std::process::id() as i32 {
                    let id = child.CurrentAutomationId()?.to_string();
                    let off = if id == "capture-toggle" {
                        let toggle: IUIAutomationTogglePattern = child.GetCurrentPattern(UIA_TogglePatternId)?.cast()?;
                        child.CurrentControlType()? == UIA_CheckBoxControlTypeId && toggle.CurrentToggleState()? == ToggleState_Off
                    } else { false };
                    items.push((id, child.CurrentName()?.to_string(), off));
                }
            }
            Ok((root.CurrentAutomationId()?.to_string(), items))
        }
    }

    run_fixture(|mut cx| async move {
        require(STATE.with_borrow(|s| !s.active && s.draft_folder.is_none() && s.draft_folder_read_error.is_none()),
            "Settings preflight must not load user drafts")?;
        settings_window::show(&mut cx).map_err(io::Error::other)?;
        let prefs = STATE.with_borrow(|s| s.preferences);
        require(!prefs.is_null() && unsafe { IsWindowVisible(prefs) != 0 }, "real Settings did not open")?;
        let raw = prefs as usize;
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || { let _ = send.send(inspect(raw)); });
        let snapshot = wait_for(&cx, "UI Automation could not enumerate Settings", || receive.try_recv().ok()).await?;
        worker.join().map_err(|_| io::Error::other("Settings UIA worker panicked"))?;
        let (root, items) = snapshot.map_err(io::Error::other)?;
        require(root == "highlight-settings" && items.iter().any(|(id, _, _)| id == "change-folder"),
            "UIA did not reach the real Settings provider")?;
        eprintln!("Settings UIA root={root}, owned descendants={items:?}");
        let language = settings_window::language();
        let label = language.text("Включать интерфейс Highlight в снимки экрана", "Include Highlight controls in screenshots");
        require(items.iter().filter(|(id, name, off)| id == "capture-toggle" && name == label && *off).count() == 1
            && !items.iter().any(|(id, _, _)| id == "capture-retry"), "Settings checkbox must start Off without a retry")?;
        let mut affinity = u32::MAX;
        require(unsafe { GetWindowDisplayAffinity(prefs, &mut affinity) != 0 } && affinity == 0,
            "Settings outside markup must remain available to screenshots")?;
        eprintln!("default Settings capture=Off; native affinity=0 outside markup");
        Ok(())
    });
}

#[test]
#[ignore = "exercises two synthetic affinity failures in owned GPUI Settings"]
fn gpui_settings_capture_rollback_and_retry() {
    use windows::{core::Interface, Win32::{
        Foundation::HWND as ComHwnd,
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
        UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTogglePattern,
            TreeScope_Descendants, UIA_CheckBoxControlTypeId, UIA_TogglePatternId},
    }};
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    enum Action { Read, Toggle, FocusCheckbox, FocusRetry }
    #[derive(Debug)]
    struct Card { state: i32, message: String, retry: bool, retry_center: Option<(i32, i32)>, toggle_focus: bool, retry_focus: bool }

    async fn inspect(cx: &gpui::AsyncApp, prefs: HWND, action: Action, language: crate::ui::settings::Language) -> io::Result<Card> {
        let raw = prefs as usize;
        let (send, receive) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            fn query(raw: usize, action: Action, language: crate::ui::settings::Language) -> windows::core::Result<Card> {
                // SAFETY: COM runs on a separate windowless thread; the GUI task keeps the HWND live.
                unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()?; }
                struct Apartment;
                impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() }; } }
                let _apartment = Apartment;
                unsafe {
                    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                    let root = uia.ElementFromHandle(ComHwnd(raw as *mut _))?;
                    assert_eq!(root.CurrentAutomationId()?.to_string(), "highlight-settings");
                    let all = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
                    let (mut checkbox, mut message, mut retry) = (None, None, None);
                    for index in 0..all.Length()? {
                        let el = all.GetElement(index)?;
                        if el.CurrentProcessId()? != std::process::id() as i32 { continue; }
                        match el.CurrentAutomationId()?.to_string().as_str() {
                            "capture-toggle" => checkbox = Some(el),
                            "capture-message" => message = Some(el.CurrentName()?.to_string()),
                            "capture-retry" => retry = Some(el),
                            _ => {},
                        }
                    }
                    let checkbox = checkbox.expect("real capture checkbox in UIA");
                    assert_eq!(checkbox.CurrentControlType()?, UIA_CheckBoxControlTypeId);
                    assert_eq!(checkbox.CurrentName()?.to_string(), language.text(
                        "Включать интерфейс Highlight в снимки экрана", "Include Highlight controls in screenshots"));
                    let toggle: IUIAutomationTogglePattern = checkbox.GetCurrentPattern(UIA_TogglePatternId)?.cast()?;
                    let retry_center = retry.as_ref().map(|el| -> windows::core::Result<_> {
                        assert_eq!(el.CurrentName()?.to_string(), language.text("Повторить", "Retry"));
                        let rect = el.CurrentBoundingRectangle()?;
                        Ok((rect.right > rect.left && rect.bottom > rect.top)
                            .then_some(((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)))
                    }).transpose()?.flatten();
                    if let Some(target) = match action {
                        Action::FocusCheckbox => Some(&checkbox),
                        Action::FocusRetry => retry.as_ref(),
                        _ => None,
                    } {
                        assert!(!target.CurrentHasKeyboardFocus()?.as_bool());
                        target.SetFocus()?;
                        assert!(uia.CompareElements(target, &uia.GetFocusedElement()?)?.as_bool());
                    }
                    let result = Card { state: toggle.CurrentToggleState()?.0, message: message.expect("separate UIA message"),
                        retry: retry.is_some(), retry_center, toggle_focus: checkbox.CurrentHasKeyboardFocus()?.as_bool(),
                        retry_focus: retry.as_ref().map(|el| el.CurrentHasKeyboardFocus()).transpose()?.is_some_and(|v| v.as_bool()) };
                    if matches!(action, Action::Toggle) { toggle.Toggle()?; }
                    Ok(result)
                }
            }
            let _ = send.send(query(raw, action, language));
        });
        let result = wait_for(cx, "UIA could not query the capture card", || match receive.try_recv() {
            Ok(result) => Some(result.map_err(io::Error::other)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(io::Error::other("UIA worker disconnected"))),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        }).await?;
        worker.join().map_err(|_| io::Error::other("UIA capture worker panicked"))?;
        result
    }

    run_fixture(|mut cx| async move {
        use super::capture_privacy::CapturePrivacy;
        require(STATE.with_borrow(|s| !s.active && s.draft_folder.is_none() && s.draft_folder_read_error.is_none()),
            "capture rollback probe must use empty fixture state")?;
        let instance = unsafe { GetModuleHandleW(null_mut()) };
        let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
        require(unsafe { RegisterClassW(&class) } != 0, "register capture fixture class")?;
        let result = async {
            let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
            STATE.with_borrow_mut(|s| s.host = host.0);
            let windows = Windows::create(instance, settings::DEFAULT)?;
            let result = async {
                use windows_sys::Win32::UI::WindowsAndMessaging::{WDA_EXCLUDEFROMCAPTURE as Off, WDA_NONE as On};
                for (ru, initially_on, mixed) in [false, true].into_iter().flat_map(|ru|
                    [false, true].into_iter().flat_map(move |on| [false, true].map(move |mixed| (ru, on, mixed)))) {
                    let language = crate::ui::settings::Language(ru);
                    settings_window::CAPTURE_LANGUAGE.set(Some(language));
                    let (previous, requested) = if initially_on { (On, Off) } else { (Off, On) };
                    STATE.with_borrow_mut(|s| s.capture_privacy = if initially_on {
                        CapturePrivacy::including_controls_for_test()
                    } else { CapturePrivacy::default() });
                    open(&cx, &windows).await?;
                    let log = Rc::new(RefCell::new(Vec::new()));
                    let retrying = Rc::new(Cell::new(false));
                    let (entries, phase) = (log.clone(), retrying.clone());
                    settings_window::CAPTURE_OPERATION.replace(Some(Box::new(move |hwnd, affinity| {
                        let mut entries = entries.borrow_mut();
                        let step = entries.len();
                        let ok = phase.get() || (step != 1 && !(mixed && step == 3));
                        entries.push((hwnd, affinity, ok));
                        if ok { Ok(()) } else { Err(io::Error::other("synthetic affinity failure")) }
                    })));
                    settings_window::show(&mut cx).map_err(io::Error::other)?;
                    let mut prefs = STATE.with_borrow(|s| s.preferences);
                    let initial = inspect(&cx, prefs, Action::Toggle, language).await?;
                    require(initial.state == i32::from(initially_on) && !initial.retry, "wrong initial capture state")?;
                    wait_for(&cx, "partial apply and rollback did not reach the affinity boundary", || (log.borrow().len() >= 4).then_some(())).await?;
                    {
                        let entries = log.borrow();
                        let (a, b) = (entries[0].0, entries[1].0);
                        require(a == ink_windows::buttons_hwnd() && b == prefs && !a.is_null() && a != b
                            && unsafe { IsWindowVisible(a) != 0 && IsWindowVisible(b) != 0 }
                            && entries.as_slice() == [
                            (a, requested, true), (b, requested, false), (b, previous, true), (a, previous, !mixed),
                        ], "wrong partial application or rollback order")?;
                    }
                    let warning = if mixed { language.text("Не удалось подтвердить настройку. Интерфейс Highlight может попасть в снимок.", "Couldn’t confirm the setting. Highlight controls may appear in screenshots.") }
                        else { language.text("Не удалось изменить настройку. Сохранено прежнее значение.", "Couldn’t change the setting. The previous value is still in effect.") };
                    let failed = inspect(&cx, prefs, Action::Read, language).await?;
                    require(failed.state == if mixed { 2 } else { i32::from(initially_on) }, "wrong UIA state after rollback")?;
                    require(failed.retry && failed.retry_focus && !failed.toggle_focus && failed.message == warning,
                        "wrong warning or focus after rollback")?;
                    if mixed {
                        settings_window::close(settings_window::capture_fixture_generation());
                        wait_for(&cx, "old settings HWND did not retire", || (unsafe { IsWindow(prefs) } == 0).then_some(())).await?;
                        settings_window::show(&mut cx).map_err(io::Error::other)?;
                        prefs = STATE.with_borrow(|s| s.preferences);
                        let reopened = inspect(&cx, prefs, Action::Read, language).await?;
                        require(reopened.state == 2 && reopened.retry && reopened.retry_focus && reopened.message == warning,
                            "mixed state was lost on reopen")?;
                    }
                    let focused = inspect(&cx, prefs, Action::FocusCheckbox, language).await?;
                    require(focused.toggle_focus && !focused.retry_focus && focused.state == failed.state,
                        "UIA SetFocus did not move focus to checkbox")?;
                    let focused = inspect(&cx, prefs, Action::FocusRetry, language).await?;
                    require(focused.retry_focus && !focused.toggle_focus && focused.state == failed.state
                        && log.borrow().len() == 4, "UIA SetFocus on Retry changed policy or invoked a command")?;
                    retrying.set(true);
                    if mixed {
                        // A newly created view publishes logical focus before the first painted bounds.
                        let start = Instant::now();
                        let mut point = loop {
                            let card = inspect(&cx, prefs, Action::Read, language).await?;
                            if let Some((x, y)) = card.retry_center { break POINT { x, y }; }
                            require(start.elapsed() < Duration::from_secs(3), "Retry never became an addressable target after reopen")?;
                            cx.background_executor().timer(Duration::from_millis(16)).await;
                        };
                        // SAFETY: Use only the current fixture's Settings HWND.
                        unsafe {
                            require(prefs == STATE.with_borrow(|s| s.preferences) && ScreenToClient(prefs, &mut point) != 0,
                                "cannot address Retry after reopening Settings")?;
                            let at = (u32::from(point.x as u16) | (u32::from(point.y as u16) << 16)) as isize;
                            SendMessageW(prefs, WM_MOUSEMOVE, 0, at);
                            SendMessageW(prefs, WM_LBUTTONDOWN, 1, at);
                            SendMessageW(prefs, WM_LBUTTONUP, 0, at);
                        }
                    } else {
                        let view = settings_window::capture_fixture_view().ok_or_else(|| io::Error::other("missing Settings view"))?;
                        let handled = gpui::AnyWindowHandle::from(view).update(&mut cx, |_, window, cx|
                            window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx)).map_err(io::Error::other)?;
                        require(handled, "Retry did not handle Enter")?;
                    }
                    wait_for(&cx, "Retry did not complete", || STATE.with_borrow(|s| (s.capture_privacy.setting_state() == (!initially_on, false)).then_some(()))).await?;
                    let done = inspect(&cx, prefs, Action::Read, language).await?;
                    let ordinary = language.text("Если включить эту настройку, на снимках будут видны панель, палитра и подсказки. На черновики это не влияет.", "When this setting is on, the toolbar, palette and tooltips appear in screenshots. Drafts are not affected.");
                    require(done.state == i32::from(!initially_on) && !done.retry && done.toggle_focus && done.message == ordinary,
                        "Retry did not restore the requested state and checkbox focus")?;
                    let entries = log.borrow();
                    require(entries.get(4..) == Some(&[(ink_windows::buttons_hwnd(), requested, true), (prefs, requested, true)]),
                        "Retry did not replay the original request for the current toolbar and Settings")?;
                    require(STATE.with_borrow(|s| s.active && s.draft_folder.is_none() && !s.drawing.has_gesture()
                        && s.drawing.marks().next().is_none()), "Retry touched the neutral drawing or draft settings")?;
                    eprintln!("mixed={mixed} calls={entries:?} failed={failed:?} done={done:?}");
                    drop(entries);
                    settings_window::close(settings_window::capture_fixture_generation());
                    wait_for(&cx, "settings HWND did not retire", || (unsafe { IsWindow(prefs) } == 0).then_some(())).await?;
                    windows.hide();
                    wait_for(&cx, "markup HWND did not retire", || canvas_window::handle().is_none().then_some(())).await?;
                }
                Ok(())
            }.await;
            settings_window::close(settings_window::capture_fixture_generation());
            windows.hide();
            settings_window::clear_capture_fixture();
            STATE.with_borrow_mut(|s| s.capture_privacy = CapturePrivacy::default());
            result
        }.await;
        STATE.with_borrow_mut(|s| s.host = null_mut());
        let unregistered = unsafe { UnregisterClassW(CLASS, instance) } != 0;
        result.and_then(|()| require(unregistered, "capture fixture class still in use"))
    });
}

#[test]
#[ignore = "exercises the posted Settings queue with in-memory folder effects"]
fn gpui_settings_folder_commands_after_capture() {
    use crate::ui::settings::FolderCommand;
    use settings_window::command_fixture::{BACKEND, Backend, Effect, published_capture};
    use std::path::PathBuf;

    run_fixture(|mut cx| async move {
        require(STATE.with_borrow(|s| !s.active && s.host.is_null() && s.preferences.is_null() && s.draft_folder.is_none()),
            "expected an empty process-local Settings fixture")?;
        let low = std::env::var_os("HIGHLIGHT_G5_LOW").as_deref() == Some(std::ffi::OsStr::new("1"));
        let long_path = std::env::var_os("HIGHLIGHT_G5_LONG_PATH").as_deref() == Some(std::ffi::OsStr::new("1"));
        let russian = std::env::var_os("HIGHLIGHT_G5_RU").as_deref() == Some(std::ffi::OsStr::new("1"));
        settings_window::CAPTURE_LANGUAGE.set(Some(crate::ui::settings::Language(russian)));
        let folder = if long_path {
            PathBuf::from(r"C:\Highlight-memory-fixture").join("Ш".repeat(160))
        } else {
            PathBuf::from(r"C:\Highlight-memory-fixture")
        };
        let tiles = vec![folder.join("first.bmp"), folder.join("second.bmp")];
        require(!settings_window::command_fixture::installed(), "fixture already installed")?;
        BACKEND.replace(Some(Backend { folder: folder.clone(), tiles: tiles.clone(), effects: Vec::new() }));
        STATE.with_borrow_mut(|s| s.draft_folder = Some(folder.clone()));
        let instance = unsafe { GetModuleHandleW(null_mut()) };
        let class_name = windows_sys::w!("Highlight.Settings.Commands.Test");
        let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: class_name, ..Default::default() };
        let registered = unsafe { RegisterClassW(&class) } != 0;
        let result = async {
            require(registered, "register fixture host class")?;
            // SAFETY: The test owns this hidden host and uses the real Settings message handler.
            let host = OwnedWindow(unsafe { CreateWindowExW(0, class_name, null_mut(), 0, 0, 0, 0, 0,
                null_mut(), null_mut(), instance, null_mut()) });
            require(!host.0.is_null(), "create fixture host")?;
            STATE.with_borrow_mut(|s| s.host = host.0);
            let result = async {
                settings_window::show(&mut cx).map_err(io::Error::other)?;
                let owner = STATE.with_borrow(|s| s.preferences);
                let view = settings_window::capture_fixture_view().ok_or_else(|| io::Error::other("missing Settings view"))?;
                let check_state = |expected: bool| {
                    require(published_capture() == Some(i32::from(expected)) && STATE.with_borrow(|s|
                        s.capture_privacy.setting_state() == (expected, false) && s.draft_folder.as_ref() == Some(&folder)),
                        "unexpected capture state or folder")
                };
                let has = |expected: &[Effect]| BACKEND.with_borrow(|s| s.as_ref().is_some_and(|b| b.effects == expected));
                let read_confirmation = |cx: &mut gpui::AsyncApp| view.update(cx, |settings, window, _|
                    settings.fixture_confirmation_focus(window)).map_err(io::Error::other);
                let advance = |cx: &mut gpui::AsyncApp, key: &str| gpui::AnyWindowHandle::from(view).update(cx, |_, window, cx|
                    window.dispatch_keystroke(gpui::Keystroke::parse(key).expect("static fixture key"), cx)).map_err(io::Error::other);
                let focus = |cx: &mut gpui::AsyncApp, index: usize| view.update(cx, |settings, window, _| {
                    let button = &settings.automation_buttons(window)[index];
                    (button.presentation.enabled, button.focused)
                }).map_err(io::Error::other);
                if low {
                    use crate::ui::settings::CONFIRMATION_LAYOUT;
                    require(long_path && russian, "low G5 probe requires the previous long RU path")?;
                    let normal = view.update(&mut cx, |_, w, _| w.viewport_size()).map_err(io::Error::other)?;
                    let mut outer = RECT::default();
                    let dpi = unsafe { GetDpiForWindow(owner) };
                    require(dpi != 0 && unsafe { GetWindowRect(owner, &mut outer) } != 0, "read owned Settings size")?;
                    // Only the fixture HWND changes size. Keep the width and choose a height above the window minimum.
                    require(unsafe { SetWindowPos(owner, null_mut(), 0, 0, outer.right - outer.left, panel::scale(230, dpi),
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) } != 0, "resize owned Settings")?;
                    let poll = cx.clone();
                    let client = wait_for(&poll, "owned client did not settle at reduced height with the same width", || {
                        let size = view.update(&mut cx, |_, w, _| w.viewport_size()).ok()?;
                        (size.width == normal.width && size.height < normal.height && f32::from(size.height) >= 190.
                            && f32::from(size.height) <= 230.).then_some(size)
                    }).await?;
                    check_state(false)?;
                    require(settings_window::automation_focus(owner, FolderCommand::RequestClear), "focus Clear")?;
                    CONFIRMATION_LAYOUT.replace(None);
                    require(settings_window::post_automation_invoke(owner, FolderCommand::RequestClear), "post G5")?;
                    let mut all_visible = true;
                    for (key, name, target, index) in [(None, "open", (true, false), 1),
                        (Some("tab"), "Tab", (false, true), 0), (Some("shift-tab"), "Shift+Tab", (true, false), 1)] {
                        if let Some(key) = key {
                            CONFIRMATION_LAYOUT.replace(None);
                            advance(&mut cx, key)?;
                        }
                        let sample = || CONFIRMATION_LAYOUT.with_borrow(|slot| slot.clone().filter(|s| s.focus == target));
                        let first = wait_for(&cx, "no current G5 geometry and target focus", sample).await?;
                        // Allow a pending next-frame scroll and require a stable observation rather than the first prepaint.
                        let mut last = first;
                        let mut stable = 0;
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(20)).await;
                            let Some(next) = sample() else { stable = 0; continue; };
                            if next.buttons == last.buttons && next.clip == last.clip && next.card == last.card { stable += 1; }
                            else { stable = 0; }
                            last = next;
                            if stable >= 4 { break; }
                        }
                        require(stable >= 4 && read_confirmation(&mut cx)? == Some(target) && has(&[]),
                            "G5 layout/focus did not settle or navigation emitted a command")?;
                        require(last.clip.size.height > gpui::px(0.) && last.clip.top() >= gpui::px(37.)
                            && last.clip.bottom() <= client.height && last.card.size.height > last.clip.size.height,
                            "no measured G5 overflow inside the content clip")?;
                        let button = last.buttons.get(index).ok_or_else(|| io::Error::other("missing unclipped G5 button"))?;
                        let clip = last.clip;
                        let visible = button.size.height > gpui::px(0.) && button.size.width > gpui::px(0.)
                            && button.left() >= clip.left() && button.right() <= clip.right()
                            && button.top() >= clip.top() && button.bottom() <= clip.bottom();
                        all_visible &= visible;
                        eprintln!("G5 low {name}: client={client:?} card_height={:?} clip={clip:?} focus={target:?} button={button:?} within_clip={visible}", last.card.size.height);
                    }
                    advance(&mut cx, "enter")?;
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    require(read_confirmation(&mut cx)?.is_none() && has(&[]) && focus(&mut cx, 2)? == (true, true)
                        && BACKEND.with_borrow(|s| s.as_ref().unwrap().tiles == tiles), "Cancel changed the request log, tiles, or focus")?;
                    check_state(false)?;
                    eprintln!("low G5 Cancel: no effects, both tiles unchanged");
                    return require(all_visible, "G5 focused button is outside content clip after settling");
                }
                check_state(false)?;
                require(settings_window::post_capture_action(owner, false), "post Capture")?;
                let mut expected = vec![Effect::Capture(true)];
                wait_for(&cx, "Capture did not reach effect boundary and publish On", || (has(&expected) && check_state(true).is_ok()).then_some(())).await?;
                require(settings_window::automation_focus(owner, FolderCommand::Choose) && focus(&mut cx, 0)? == (true, true),
                    "folder button unavailable or unfocused after capture change")?;
                require(settings_window::post_automation_invoke(owner, FolderCommand::Choose), "post Change folder")?;
                expected.push(Effect::Choose(Some(folder.clone())));
                wait_for(&cx, "one folder request and cancellation did not complete", || has(&expected).then_some(())).await?;
                check_state(true)?;
                require(focus(&mut cx, 0)? == (true, true), "folder cancellation did not release busy or preserve focus")?;
                eprintln!("capture=On after one Capture; Change canceled with original folder and logical focus");

                for accept in [false, true] {
                    require(settings_window::automation_focus(owner, FolderCommand::RequestClear) && focus(&mut cx, 2)? == (true, true),
                        "clear button unavailable or unfocused after previous action")?;
                    use crate::ui::settings::CONFIRMATION_LAYOUT;
                    CONFIRMATION_LAYOUT.replace(None);
                    require(settings_window::post_automation_invoke(owner, FolderCommand::RequestClear), "post clear confirmation")?;
                    let poll = cx.clone();
                    wait_for(&poll, "clear confirmation did not open", || read_confirmation(&mut cx).ok().flatten()).await?;
                    require(read_confirmation(&mut cx)? == Some((true, false)) && has(&expected),
                        "confirmation must start on Cancel and emit no effect")?;
                    let layout = wait_for(&cx, "G5 did not publish layout", || CONFIRMATION_LAYOUT.with_borrow(Clone::clone)).await?;
                    let [title, path, count, actions] = layout.rows.as_slice() else {
                        return Err(io::Error::other("expected four G5 rows"));
                    };
                    let [delete, cancel] = layout.buttons.as_slice() else {
                        return Err(io::Error::other("expected two G5 buttons"));
                    };
                    let close_to = |actual: gpui::Pixels, target: f32| (f32::from(actual) - target).abs() < 0.51;
                    let contains = |outer: &gpui::Bounds<gpui::Pixels>, inner: &gpui::Bounds<gpui::Pixels>| {
                        inner.left() >= outer.left() && inner.top() >= outer.top()
                            && inner.right() <= outer.right() && inner.bottom() <= outer.bottom()
                    };
                    let viewport = view.update(&mut cx, |_, window, _| window.viewport_size()).map_err(io::Error::other)?;
                    let client = gpui::Bounds { origin: gpui::point(gpui::px(0.), gpui::px(0.)), size: viewport };
                    require(contains(&client, &layout.card) && [title, path, count, actions].into_iter().all(|row| {
                        contains(&layout.card, row) && close_to(row.left() - layout.card.left(), 12.)
                            && close_to(layout.card.right() - row.right(), 12.)
                    }) && close_to(title.top() - layout.card.top(), 12.)
                        && close_to(layout.card.bottom() - actions.bottom(), 12.)
                        && layout.rows.windows(2).all(|pair| pair[0].bottom() < pair[1].top()),
                        "G5 card is clipped or its rows are not separated by the expected insets")?;
                    require(contains(actions, delete) && contains(actions, cancel)
                        && close_to(actions.right() - cancel.right(), 0.)
                        && close_to(cancel.left() - delete.right(), 6.)
                        && close_to(cancel.top() - delete.top(), 0.), "G5 actions do not fit with a right-aligned 6-DIP gap")?;
                    eprintln!("G5 ru={russian} long={long_path} viewport={viewport:?} layout_DIPs={layout:?}");
                    let height_delta = f32::from(path.size.height - count.size.height);
                    // The fallback glyphs in a single line can add one DIP to its line box.
                    require(if long_path { height_delta > 10. } else { height_delta.abs() <= 2. },
                        "G5 path cannot distinguish unwrapped and wrapped cases")?;
                    if accept {
                        advance(&mut cx, "tab")?;
                        require(read_confirmation(&mut cx)? == Some((false, true)) && has(&expected),
                            "Tab must focus Delete without emitting an effect")?;
                    }
                    advance(&mut cx, "enter")?;
                    require(read_confirmation(&mut cx)?.is_none(), "Enter did not dismiss confirmation")?;
                    if accept {
                        expected.push(Effect::Clear(folder.clone(), tiles.clone()));
                        wait_for(&cx, "exact clear request did not reach effect boundary", || has(&expected).then_some(())).await?;
                        require(focus(&mut cx, 2)?.0 == false && BACKEND.with_borrow(|s| s.as_ref().unwrap().tiles.is_empty()),
                            "in-memory gallery did not refresh after clear")?;
                    } else {
                        cx.background_executor().timer(Duration::from_millis(40)).await;
                        require(has(&expected) && focus(&mut cx, 2)? == (true, true)
                            && BACKEND.with_borrow(|s| s.as_ref().unwrap().tiles == tiles),
                            "default cancel changed effects, tiles or logical focus")?;
                        eprintln!("clear confirmation initial Cancel; Enter canceled; no Clear and both tiles unchanged; focus returned to trash");
                    }
                    check_state(true)?;
                }
                cx.background_executor().timer(Duration::from_millis(40)).await;
                require(has(&expected) && STATE.with_borrow(|s| s.preferences == owner), "unexpected repeat or replacement Settings window")?;
                check_state(true)?;
                eprintln!("explicit Delete: one Clear with both expected members; gallery empty; exact ordered effects={expected:?}");
                Ok(())
            }.await;
            settings_window::close(settings_window::capture_fixture_generation());
            STATE.with_borrow_mut(|s| s.host = null_mut());
            drop(host);
            result
        }.await;
        STATE.with_borrow_mut(|s| { s.draft_folder = None; s.capture_privacy = Default::default(); });
        // Retain the in-memory backend until the fixture message loop exits; a queued refresh cannot reach disk.
        let unregistered = !registered || unsafe { UnregisterClassW(class_name, instance) } != 0;
        result.and_then(|()| require(unregistered, "command fixture host class still in use"))
    });
}

#[test]
#[ignore = "opens only owned GPUI fixture windows; no captures or physical input"]
fn shape_probe_short_menu_scrolls_last_choice_into_view() {
    run_fixture(|cx| async move {
        use crate::{core::ShapeFill, ui::ink_menu::Choice};
        let instance = unsafe { GetModuleHandleW(null_mut()) };
        let class = WNDCLASSW { hInstance: instance, lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
        require(unsafe { RegisterClassW(&class) } != 0, "register shape fixture class")?;
        let outcome = async {
            let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
            STATE.with_borrow_mut(|s| s.host = host.0);
            let windows = Windows::create(instance, settings::DEFAULT)?;
            let result = async {
                let (_, toolbar, _) = open(&cx, &windows).await?;
                let dpi = unsafe { GetDpiForWindow(toolbar) };
                let row = ink_windows::client_screen_rect(toolbar)?;
                let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                require(unsafe { GetMonitorInfoW(MonitorFromWindow(toolbar, MONITOR_DEFAULTTONULL), &mut info) } != 0,
                    "shape fixture cannot get work area")?;
                TEST_TOOLBAR_WORK_AREA.set(Some(RECT { bottom: row.bottom + panel::scale(103, dpi), ..info.rcWork }));
                unsafe { SendMessageW(host.0, WM_SETTINGCHANGE, 0, 0) };
                let toolbar_view = ink_windows::buttons_handle().ok_or_else(|| io::Error::other("missing toolbar"))?;
                let key = |view: gpui::AnyWindowHandle, key: &str| -> io::Result<()> {
                    let handled = view.update(&mut cx.clone(), |_, window, app| {
                        settings_window::hwnd(window).is_some_and(|hwnd| unsafe { GetForegroundWindow() == hwnd })
                            && window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), app)
                    }).map_err(io::Error::other)?;
                    require(handled, "addressed shape key was not routed in own foreground window")
                };
                require(ink_windows::focus_toolbar(Item::Shape), "could not focus shape anchor")?;
                key(toolbar_view.into(), "enter")?;
                let menu = wait_for(&cx, "short shape menu not opened", ink_windows::test_popup_handle).await?;
                let last = Choice::Fill(ShapeFill::None);
                let read = || menu.update(&mut cx.clone(), |v, w, _| {
                    (v.focused_choice(w), v.painted_choice_bounds(last), settings_window::hwnd(w))
                }).ok();
                let (_, _, hwnd) = read().ok_or_else(|| io::Error::other("missing shape viewport"))?;
                let card = ink_windows::client_screen_rect(hwnd.ok_or_else(|| io::Error::other("missing shape HWND"))?)?;
                let height = card.bottom-card.top;
                require(height >= panel::scale(34,dpi) && height < panel::scale(219,dpi), "shape fixture is not vertically clipped")?;
                wait_for(&cx, "initial shape choice did not settle off the last row", || {
                    read().filter(|(focus, bounds, _)| focus.is_some_and(|c|c!=last) && bounds.is_none())
                }).await?;
                let style = STATE.with_borrow(|s| s.style.shape);
                for _ in 0..4 { key(menu.into(), "down")?; }
                let (_, bounds, _) = wait_for(&cx, "last shape choice never scrolled fully into view", || {
                    read().filter(|(focus, bounds, _)| *focus==Some(last) && bounds.is_some_and(|b| {
                        (b.edges[3]-b.edges[1]-f64::from(panel::scale(32,dpi))).abs()<=1.
                            && b.edges[1]>=0. && b.edges[3]<=f64::from(height)+1.
                    }))
                }).await?;
                eprintln!("shape short menu DPI={dpi} client height={height} last={bounds:?}");
                key(menu.into(), "escape")?;
                wait_for(&cx, "short shape menu did not return focus", || {
                    (ink_windows::test_popup_handle().is_none() && ink_windows::test_toolbar_has_focus(Item::Shape)).then_some(())
                }).await?;
                require(STATE.with_borrow(|s|s.style.shape==style), "navigation changed shape selection")
            }.await;
            TEST_TOOLBAR_WORK_AREA.set(None);
            windows.hide();
            result
        }.await;
        STATE.with_borrow_mut(|s| s.host = null_mut());
        let unregistered = unsafe { UnregisterClassW(CLASS, instance) } != 0;
        outcome.and_then(|()|require(unregistered, "shape fixture class still registered"))
    });
}

fn run_fixture<F, O>(check: F)
where
    F: FnOnce(gpui::AsyncApp) -> O + 'static,
    O: std::future::Future<Output = io::Result<()>> + 'static,
{
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        settings_window::create(cx).expect("production GPUI keepalive window");
        UI.replace(Some(cx.to_async()));
        cx.spawn(async move |cx| {
            output.replace(Some(check(cx.clone()).await));
            let _ = cx.update(|app| app.quit());
        }).detach();
    });
    UI.replace(None);
    result.take().expect("GPUI control exited before completion").unwrap();
}
