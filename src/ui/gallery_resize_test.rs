use super::*;
#[cfg(test)]
thread_local! {
    pub(super) static TEST_TILE: std::cell::Cell<Option<([u32;2], f32)>> = const { std::cell::Cell::new(None) };
    pub(super) static FIRST_TILE: std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(super) static FOLDER_ROWS: std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(super) static FIRST_ROW: std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[test]
#[ignore = "opens an owned synthetic Settings window and sends only GPUI keystrokes to it"]
fn caption_tab_focus_and_activation() {
    thread_local! { static ACTIONS: std::cell::RefCell<Vec<CaptionAction>> = const { std::cell::RefCell::new(Vec::new()) }; }
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let done = completed.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        cx.open_window(gpui::WindowOptions { focus: false, ..Default::default() }, move |w, cx| {
            let settings = cx.new(|cx| Settings::new(Language(false), DraftFolder::Disabled,
                |_| false, Box::new(|_| {}), |_| None, w, cx)
                .with_caption_action(|_, action| ACTIONS.with_borrow_mut(|actions| actions.push(action))));
            let h = w.window_handle();
            let settings_ref = settings.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
                h.update(cx, |_, w, cx| {
                    let press = |w: &mut Window, cx: &mut gpui::App, key| {
                        assert!(w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx), "{key}");
                    };
                    ACTIONS.with_borrow_mut(Vec::clear);
                    assert!(settings_ref.read(cx).choose.is_focused(w));
                    for (index, key) in [(2, "enter"), (1, "space"), (0, "enter")] {
                        press(w, cx, "shift-tab");
                        assert!(settings_ref.read(cx).caption_focus[index].is_focused(w));
                        press(w, cx, key);
                    }
                    press(w, cx, "tab");
                    assert!(settings_ref.read(cx).caption_focus[1].is_focused(w));
                    ACTIONS.with_borrow(|commands| assert_eq!(commands.as_slice(), [
                        CaptionAction::Close, CaptionAction::ToggleMaximize, CaptionAction::Minimize,
                    ]));
                    done.set(true);
                }).unwrap();
                cx.update(|cx| cx.quit()).unwrap();
            }).detach();
            settings
        }).unwrap();
    });
    assert!(completed.get());
}

#[test]
#[ignore = "sends addressed Win32 caption mouse messages to an owned synthetic Settings window"]
fn caption_mouse_clicks_reach_native_window_actions() {
    use std::{sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc}, time::{Duration, Instant}};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT}, Graphics::Gdi::ClientToScreen,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    };

    fn check_clicks(raw: usize, closed: &AtomicBool) {
        let hwnd = raw as HWND;
        let wait = |condition: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !condition() {
                assert!(Instant::now() < deadline, "native caption action did not take effect");
                std::thread::sleep(Duration::from_millis(15));
            }
        };
        let click = |slot: i32, expected: u32| {
            let mut pid = 0;
            assert_ne!(unsafe { GetWindowThreadProcessId(hwnd, &mut pid) }, 0);
            assert_eq!(pid, std::process::id());
            let send = |msg, wparam, lparam| {
                let mut out = 0;
                assert_ne!(unsafe { SendMessageTimeoutW(hwnd, msg, wparam, lparam, SMTO_ABORTIFHUNG, 1000, &mut out) }, 0);
                out
            };
            // IsZoomed/IsIconic can change before GPUI draws and publishes new
            // hitboxes. Wait for a fresh hit result before sending one click.
            let deadline = Instant::now() + Duration::from_secs(2);
            let lparam = loop {
                let mut r = RECT::default();
                assert_ne!(unsafe { GetClientRect(hwnd, &mut r) }, 0);
                let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
                let pixels = |dip| (dip * dpi + 48) / 96;
                let mut center = POINT { x: r.right - pixels(slot * 46 + 23), y: pixels(19) };
                assert_ne!(unsafe { ClientToScreen(hwnd, &mut center) }, 0);
                let pos = (u32::from(center.x as u16) | (u32::from(center.y as u16) << 16)) as isize;
                send(WM_NCMOUSEMOVE, expected as usize, pos);
                let hit = send(WM_NCHITTEST, 0, pos);
                if hit == expected as usize { break pos; }
                assert!(Instant::now() < deadline,
                    "caption hit area slot {slot}: expected {expected}, got {hit}; client={}x{} dpi={dpi}", r.right, r.bottom);
                std::thread::sleep(Duration::from_millis(15));
            };
            send(WM_NCLBUTTONDOWN, expected as usize, lparam);
            send(WM_NCLBUTTONUP, expected as usize, lparam);
        };
        click(1, HTMAXBUTTON);
        wait(&|| unsafe { IsZoomed(hwnd) != 0 });
        click(1, HTMAXBUTTON);
        wait(&|| unsafe { IsZoomed(hwnd) == 0 });
        click(2, HTMINBUTTON);
        wait(&|| unsafe { IsIconic(hwnd) != 0 });
        assert_ne!(unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0) }, 0);
        wait(&|| unsafe { IsIconic(hwnd) == 0 });
        click(0, HTCLOSE);
        wait(&|| closed.load(Ordering::Acquire));
    }

    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let done = completed.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let bounds = gpui::Bounds::centered(None, gpui::size(px(516.), px(350.)), cx);
        cx.open_window(gpui::WindowOptions {
            titlebar: Some(gpui::TitlebarOptions { appears_transparent: true, ..Default::default() }),
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            focus: false, ..Default::default()
        }, move |w, cx| {
            let closed = Arc::new(AtomicBool::new(false));
            let close = closed.clone();
            w.on_window_should_close(cx, move |_, _| { close.store(true, Ordering::Release); false });
            let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).unwrap().as_raw() else { unreachable!() };
            let hwnd = raw.hwnd.get() as usize;
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let (tx, rx) = mpsc::channel();
                let worker = std::thread::spawn(move || { check_clicks(hwnd, &closed); let _ = tx.send(()); });
                loop {
                    match rx.try_recv() {
                        Ok(()) | Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(15)).await,
                    }
                }
                done.set(worker.join().is_ok());
                cx.update(|cx| cx.quit()).unwrap();
            }).detach();
            cx.new(|cx| Settings::new(Language(false), DraftFolder::Disabled, |_| false,
                Box::new(|_| {}), |_| None, w, cx))
        }).unwrap();
    });
    assert!(completed.get());
}

fn synthetic_tile() -> DraftTile {
    let mut bmp = vec![0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    for (p, v) in [(2, 58i32), (10, 54), (14, 40), (18, 1), (22, -1), (26, 0x00200001)] {
        bmp[p..p + 4].copy_from_slice(&v.to_le_bytes());
    }
    bmp[54..].fill(255);
    DraftTile {
        path: "synthetic.bmp".into(),
        image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Bmp, bmp)),
    }
}

#[test]
#[ignore = "resizes only an owned Settings window with synthetic gallery and retry state"]
fn gallery_columns_folder_actions_and_capture_retry_fit() {
    use std::{cell::RefCell, rc::Rc, time::Duration};
    let results = Rc::new(RefCell::new(Vec::new()));
    let out = results.clone();
    let transitions = Rc::new(RefCell::new(Vec::new()));
    let short = transitions.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let bounds = gpui::Bounds::centered(None, gpui::size(px(518.), px(650.)), cx);
        cx.open_window(gpui::WindowOptions {
            titlebar: Some(gpui::TitlebarOptions { appears_transparent: true, ..Default::default() }),
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), focus: false,
            window_min_size: Some(gpui::size(px(MIN_SETTINGS_WIDTH), px(200.))), ..Default::default()
        }, move |w, cx| {
            let folder = DraftFolder::Available("C:\\Example\\Project\\Drafts".into(), (0..3).map(|i| DraftTile {
                path: format!("draft-{i}.bmp").into(), ..synthetic_tile()
            }).collect());
            let capture = Rc::new(RefCell::new(None));
            let published = capture.clone();
            let settings = cx.new(|cx| {
                let mut view = Settings::new(Language(false), folder, |_| false, Box::new(|_| {}), |w| {
                    let dim = w.viewport_size();
                    Some([dim.width, dim.height].map(|v| f64::from(f32::from(v) * w.scale_factor())))
                }, w, cx);
                view.capture = Some(CaptureCard::new(cx, move |v| { published.replace(v); }));
                view
            });
            let handle = w.window_handle();
            let view = settings.clone();
            cx.spawn(async move |cx| {
                for ru in [false, true] {
                    for width in [518., 440., 352., 264.] {
                        handle.update(cx, |_, w, cx| {
                            view.update(cx, |v, cx| {
                                v.language = Language(ru);
                                v.scroll.scroll_to_item(0);
                                w.focus(&v.trash);
                                cx.notify();
                            });
                            w.resize(gpui::size(px(width), px(650.)));
                        }).unwrap();
                        cx.background_executor().timer(Duration::from_millis(150)).await;
                        let (viewport, rows, buttons, tile, first_row) = handle.update(cx, |_, w, cx| {
                            let buttons = view.read(cx).automation_buttons(w).map(|b| *b.bounds.lock().unwrap());
                            let rows = FOLDER_ROWS.with(|v| v.take());
                            let tile = FIRST_TILE.with_borrow(|bounds| bounds.first().copied());
                            view.update(cx, |v, cx| v.sync_capture((false, true, Some(true)), false, w, cx));
                            (f32::from(w.viewport_size().width), rows, buttons, tile, FIRST_ROW.with(|v| v.take()))
                        }).unwrap();
                        cx.background_executor().timer(Duration::from_millis(130)).await;
                        let k = capture.borrow().as_ref().unwrap().bounds.clone().map(|b| *b.lock().unwrap());
                        out.borrow_mut().push((ru, width, viewport, rows, buttons, tile, first_row, k));
                    }
                    handle.update(cx, |_, w, _| w.resize(gpui::size(px(264.), px(200.)))).unwrap();
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    for step in ["resize", "sync", "shift-tab", "tab", "focus-toggle", "focus-retry", "success"] {
                        handle.update(cx, |_, w, cx| {
                            match step {
                                "resize" => (),
                                "shift-tab" | "tab" => assert!(w.dispatch_keystroke(gpui::Keystroke::parse(step).unwrap(), cx)),
                                _ => view.update(cx, |v, cx| match step {
                                    "sync" => v.sync_capture((false, true, Some(true)), false, w, cx),
                                    "success" => v.sync_capture((true, false, None), true, w, cx),
                                    _ => assert!(v.focus_capture(step == "focus-retry", w, cx)),
                                }),
                            }
                        }).unwrap();
                        cx.background_executor().timer(Duration::from_millis(130)).await;
                        let snapshot = capture.borrow();
                        let k = snapshot.as_ref().unwrap();
                        let retry = matches!(step, "resize" | "sync" | "tab" | "focus-retry");
                        let rect = *k.bounds[if retry { 2 } else { 0 }].lock().unwrap();
                        short.borrow_mut().push((ru, step, retry, k.focused, rect));
                    }
                }
                cx.update(|cx| cx.quit()).unwrap();
            }).detach();
            settings
        }).unwrap();
    });
    let results = results.borrow();
    assert_eq!(results.len(), 8);
    for (ru, requested, viewport, rows, buttons, tile, first_row, capture) in results.iter() {
        let edges = |b: Option<crate::ui::automation_geometry::AutomationRect>| {
            let b = b.expect("control not visible");
            let [l,t,r,bottom] = b.edges.map(|v| v * 96. / b.dpi);
            assert!(l >= 16. && l < r && r <= *viewport as f64 - 16. && t < bottom);
            [l,t,r,bottom]
        };
        eprintln!("ru={ru} requested={requested} actual={viewport} columns={} tile={tile:?}", first_row.len());
        assert!((requested - viewport).abs() <= 1.);
        let [info, actions] = rows.as_slice() else { panic!("missing folder header") };
        if *viewport <= 440. { assert!(actions.top() >= info.bottom() + px(7.)); }
        else { assert!(actions.left() >= info.right() + px(7.)); }
        let [a, b, trash] = buttons.map(edges);
        assert!(a[2] <= b[0] || a[3] <= b[1]);
        assert!((trash[2] - trash[0] - 36.).abs() <= 1. && (trash[3] - trash[1] - 36.).abs() <= 1.);
        let [toggle, warning, retry] = capture.map(edges);
        eprintln!("K: {toggle:?} {warning:?} {retry:?}");
        assert!(toggle[3] <= warning[1]);
        if *viewport <= 440. { assert!(warning[3] + 7. <= retry[1]); }
        else { assert!(warning[2] + 11. <= retry[0]); }
        let expected = match *requested as i32 { 264 => 1, 352 => 2, _ => 3 };
        let (cols, width) = tile_layout(*viewport);
        assert_eq!(cols, expected);
        assert_eq!(first_row.len(), expected);
        assert!(first_row.windows(2).all(|pair| pair[1].left() - pair[0].right() >= px(7.)));
        assert!((f32::from(tile.unwrap().size.width) - (width - 10.)).abs() <= 1.);
    }
    let transitions = transitions.borrow();
    assert_eq!(transitions.len(), 14);
    for (ru, step, retry, focused, rect) in transitions.iter() {
        eprintln!("264x200 ru={ru} {step}: focus={focused:?}, edges={:?}", rect.map(|r| r.edges));
        assert_eq!(*focused, Some(*retry));
        let b = rect.expect("focused control has no visible bounds");
        let dip = |v: f64| v * 96. / b.dpi;
        assert!((dip(b.client_size[0]) - 264.).abs() <= 1.);
        assert!((dip(b.client_size[1]) - 200.).abs() <= 1.);
        let [_, top, _, bottom] = b.edges.map(dip);
        assert!(top >= 37. && bottom <= 201.);
        let reference = results.iter().find(|r| r.0 == *ru && r.1 == 264.).unwrap();
        let full = reference.7[if *retry { 2 } else { 0 }].unwrap();
        assert!((bottom - top - dip(full.edges[3] - full.edges[1])).abs() <= 1., "clipped focus");
    }
}

#[test]
#[ignore = "sends GPUI Tab only to a synthetic Settings window"]
fn gallery_tab_keeps_tile_content_in_place() {
    use std::{cell::RefCell, rc::Rc, time::Duration};
    let frames = Rc::new(RefCell::new(Vec::new()));
    let out = frames.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let bounds = gpui::Bounds::centered(None, gpui::size(px(516.), px(650.)), cx);
        cx.open_window(gpui::WindowOptions {
            focus: false, window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default()
        }, move |w, cx| {
            let folder = DraftFolder::Available("synthetic".into(), vec![synthetic_tile()]);
            let settings = cx.new(|cx| Settings::new(Language(false), folder,
                |_| panic!("focus must not issue a command"), Box::new(|_| {}), |_| None, w, cx));
            let handle = w.window_handle();
            let view = settings.clone();
            cx.spawn(async move |cx| {
                for key in [Some("tab"), Some("shift-tab"), None] {
                    for _ in 0..50 {
                        cx.background_executor().timer(Duration::from_millis(20)).await;
                        if FIRST_TILE.with_borrow(|tile| !tile.is_empty()) { break; }
                    }
                    handle.update(cx, |_, w, cx| {
                        let tile = FIRST_TILE.with(|tile| tile.take());
                        out.borrow_mut().push((view.read(cx).tiles[0].is_focused(w), tile));
                        if let Some(key) = key {
                            if key == "tab" { w.focus(&view.read(cx).trash); }
                            w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
                        }
                    }).unwrap();
                }
                cx.update(|cx| cx.quit()).unwrap();
            }).detach();
            settings
        }).unwrap();
    });
    let frames = frames.borrow();
    eprintln!("Tab geometry: {frames:?}");
    let [(false, before), (true, focused), (false, after)] = frames.as_slice() else {
        panic!("expected focus to enter and leave the first tile");
    };
    assert_eq!(before.len(), 2);
    assert_eq!(focused.get(..2), Some(before.as_slice()), "image or label moved");
    assert_eq!(after, before);
    let ring = focused[2];
    assert_eq!(ring.origin, before[0].origin - point(px(8.), px(8.)));
    assert_eq!(ring.size.width, before[0].size.width + px(16.));
    assert_eq!(ring.bottom(), before[1].bottom() + px(8.));
}

#[test]
#[ignore = "resizes only a synthetic Settings window"]
fn gallery_real_resize() {
    let result = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = result.clone();
    gpui::Application::new()
        .with_assets(crate::ui::Icons)
        .run(move |cx| {
            cx.open_window(
                gpui::WindowOptions {
                    focus: false,
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                        None,
                        gpui::size(px(516.), px(650.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                move |w, cx| {
                    let tile = synthetic_tile();
                    let v = cx.new(|cx| {
                        Settings::new(
                            Language(false),
                            DraftFolder::Available("synthetic".into(), vec![tile]),
                            |_| false,
                            Box::new(|_| {}),
                            |_| None,
                            w,
                            cx,
                        )
                    });
                    let h = w.window_handle();
                    cx.spawn(async move |cx| {
                        for maximize in [None, Some(true), Some(false)] {
                            let _ = h.update(cx, |_, w, _| {
                                TEST_TILE.set(None);
                                if let Some(maximize) = maximize {
                                    use raw_window_handle::{HasWindowHandle,RawWindowHandle};
                                    use windows_sys::Win32::UI::WindowsAndMessaging::*;
                                    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).unwrap().as_raw() else { unreachable!() };
                                    // Only the HWND created in this test is affected.
                                    unsafe { PostMessageW(raw.hwnd.get() as _, WM_SYSCOMMAND, if maximize {SC_MAXIMIZE} else {SC_RESTORE} as usize, 0); }
                                }
                                w.refresh();
                            });
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(750))
                                .await;
                            let _ = h.update(cx, |_, w, _| {
                                out.borrow_mut().push((
                                    TEST_TILE.get(),
                                    preview_pixels(
                                        w.viewport_size().width.into(),
                                        w.scale_factor(),
                                    ),
                                ));
                            });
                        }
                        cx.update(|cx| cx.quit()).unwrap();
                    })
                    .detach();
                    v
                },
            )
            .unwrap();
        });
    let rows = result.borrow();
    eprintln!("geometry: {rows:?}");
    assert_eq!(rows.len(), 3);
    for (observed, expected) in rows.iter() {
        assert_eq!(observed.unwrap().0, *expected);
    }
    assert!(rows[1].1[0] > rows[0].1[0]);
    assert_eq!(rows[0], rows[2]);
}

#[test]
#[ignore = "scrolls only an owned Settings window, with a synthetic preview loader"]
fn gallery_loads_the_visible_end_without_truncating_the_catalog() {
    use std::{collections::BTreeMap, path::Path, sync::Arc, time::Duration};
    fn page(_: &Path, paths: &[PathBuf], [width, height]: [u32; 2], budget: usize) -> BTreeMap<PathBuf, Arc<gpui::RenderImage>> {
        if paths.len() > 18 { return BTreeMap::new(); }
        assert!(paths.len() * (54 + width as usize * height as usize * 4) <= budget);
        paths.iter().map(|path| {
            let mut n = 1234567u32;
            let pixel = image::RgbaImage::from_fn(width, height, |_, _| {
                n ^= n << 13;
                n ^= n >> 17;
                n ^= n << 5;
                image::Rgba((n | 0xff000000).to_le_bytes())
            });
            (path.clone(), Arc::new(gpui::RenderImage::new([image::Frame::new(pixel)])))
        }).collect()
    }
    let result = std::rc::Rc::new(std::cell::Cell::new(false));
    let done = result.clone();
    gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
        let bounds = gpui::Bounds::centered(None, gpui::size(px(516.), px(480.)), cx);
        cx.open_window(gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            focus: false, ..Default::default() }, move |w, cx| {
            let image = Arc::new(gpui::Image::empty());
            let folder = DraftFolder::Available("fixture".into(), (0..43).map(|i| DraftTile {
                path: format!("fixture/{i:02}.{}", if i % 2 == 0 { "png" } else { "bmp" }).into(), image: image.clone(),
            }).collect());
            let [width, height] = preview_pixels(w.viewport_size().width.into(), w.scale_factor());
            let one = width as usize * height as usize * 4 + 54;
            let settings = cx.new(|cx| Settings::new(Language(false), folder, |_| false,
                Box::new(|_| {}), |_| None, w, cx).with_gallery_loader(page, one + one / 2));
            let handle = w.window_handle();
            let view = settings.clone();
            cx.spawn(async move |cx| {
                let mut shared = None;
                for (phase, index) in [0, 3, 42].into_iter().enumerate() {
                    let mut ready = false;
                    for _ in 0..50 {
                        cx.background_executor().timer(Duration::from_millis(25)).await;
                        ready = handle.update(cx, |_, w, cx| {
                            let settings = view.read(cx);
                            let paths = settings.folder.tiles();
                            if paths.len() != 43 { return false; }
                            let pixels = preview_pixels(w.viewport_size().width.into(), w.scale_factor());
                            let gallery = settings.gallery.as_ref().unwrap();
                            let get = |i: usize| gallery.packed(&paths[i].path, pixels).map(|v| v.entity_id());
                            if get(index).is_none() || !matches!(settings.folder.open_tile(index, Some(&paths[index].path)),
                                Some(SettingsCommand::Open(path)) if path == paths[index].path) { return false; }
                            match phase {
                                0 => {
                                    shared = get(3);
                                    shared.is_some() && gallery::EXPANSIONS.get() > 0
                                }
                                1 => get(0).is_none() && get(3) == shared,
                                _ => true,
                            }
                        }).unwrap_or(false);
                        if ready { break; }
                    }
                    if !ready { break; }
                    match phase {
                        0 => {
                            gallery::EXPANSIONS.set(0);
                            let before = std::time::Instant::now();
                            for _ in 0..4 {
                                view.update(cx, |_, cx| cx.notify()).unwrap();
                                cx.background_executor().timer(Duration::from_millis(32)).await;
                            }
                            eprintln!("unchanged geometry, four notifications: {} expansions, {:?}", gallery::EXPANSIONS.get(), before.elapsed());
                            let _ = handle.update(cx, |_, w, cx| {
                                let settings = view.read(cx);
                                settings.scroll.scroll_to_top_of_item(settings.row_offset() + 1);
                                w.refresh();
                            });
                        }
                        1 => { let _ = handle.update(cx, |_, w, cx| { view.read(cx).scroll.scroll_to_bottom(); w.refresh(); }); }
                        _ => done.set(true),
                    }
                }
                cx.update(|cx| cx.quit()).unwrap();
            }).detach();
            settings
        }).unwrap();
    });
    assert!(result.get(), "first or last visible draft failed to load from its own path");
}
