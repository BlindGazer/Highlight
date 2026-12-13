use super::*;
#[cfg(test)]
thread_local! { pub(super) static TEST_TILE: std::cell::Cell<Option<([u32;2], f32)>> = const { std::cell::Cell::new(None) }; }

#[cfg(test)]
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
                    let mut bmp = vec![0u8; 58];
                    bmp[..2].copy_from_slice(b"BM");
                    for (p, v) in [
                        (2, 58i32),
                        (10, 54),
                        (14, 40),
                        (18, 1),
                        (22, -1),
                        (26, 0x00200001),
                    ] {
                        bmp[p..p + 4].copy_from_slice(&v.to_le_bytes());
                    }
                    bmp[54..].fill(255);
                    let tile = DraftTile {
                        path: "synthetic.bmp".into(),
                        image: std::sync::Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Bmp,
                            bmp,
                        )),
                    };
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
