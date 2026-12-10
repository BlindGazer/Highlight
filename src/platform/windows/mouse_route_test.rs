//! Run alone, on an unattended disposable interactive Windows session only.
use super::*;
use crate::core::{Brush, Geometry};
use crate::ui::toolbar::Button as Item;
use std::time::Duration;

fn require(ok: bool, why: &'static str) -> io::Result<()> {
    ok.then_some(()).ok_or_else(|| io::Error::other(why))
}

// Verify actual OS routing, never dispatch directly to either HWND.
fn position(h: HWND, p: POINT) -> io::Result<()> {
    unsafe {
        require(
            !h.is_null() && WindowFromPoint(p) == h,
            "unexpected mouse target",
        )?;
        require(SetCursorPos(p.x, p.y) != 0, "cursor positioning failed")?;
        let mut actual = POINT::default();
        require(
            GetCursorPos(&mut actual) != 0
                && actual.x == p.x
                && actual.y == p.y
                && WindowFromPoint(actual) == h,
            "cursor target changed",
        )
    }
}
fn mouse(flags: u32) -> io::Result<()> {
    let mut input = INPUT::default();
    input.r#type = INPUT_MOUSE;
    input.Anonymous.mi = MOUSEINPUT {
        dwFlags: flags,
        ..Default::default()
    };
    require(
        unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) } == 1,
        "SendInput failed",
    )
}
async fn tick(cx: &gpui::AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(40))
        .await;
}
async fn check(cx: &mut gpui::AsyncApp) -> io::Result<()> {
    let instance = unsafe { GetModuleHandleW(null_mut()) };
    let class = WNDCLASSW {
        hInstance: instance,
        lpfnWndProc: Some(window_proc),
        lpszClassName: CLASS,
        ..Default::default()
    };
    require(unsafe { RegisterClassW(&class) } != 0, "register class")?;
    let host = OwnedWindow::new(instance, WS_EX_TOOLWINDOW, null_mut(), false, (0, 0, 0, 0))?;
    STATE.with_borrow_mut(|s| s.host = host.0);
    let layers = Windows::create(instance, settings::DEFAULT)?;
    layers.toggle();
    let canvas = STATE.with_borrow(|s| s.input);
    let bar = ink_windows::buttons_hwnd();
    let mut rect = RECT::default();
    require(
        !bar.is_null() && unsafe { GetWindowRect(canvas, &mut rect) } != 0,
        "missing markup windows",
    )?;
    for (i, (item, brush)) in [(Item::Marker, Brush::Marker), (Item::Pen, Brush::Pen)]
        .into_iter()
        .enumerate()
    {
        let mut anchor = None;
        for _ in 0..75 {
            if let Ok(r) = ink_windows::toolbar_anchor(bar, item) {
                anchor = Some(r);
                break;
            }
            tick(cx).await;
        }
        let r = anchor.ok_or_else(|| io::Error::other("toolbar not painted"))?;
        position(
            bar,
            POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            },
        )?;
        mouse(MOUSEEVENTF_LEFTDOWN)?;
        mouse(MOUSEEVENTF_LEFTUP)?;
        for _ in 0..75 {
            tick(cx).await;
            if STATE.with_borrow(|s| s.style.brush == brush) {
                break;
            }
        }
        require(
            STATE.with_borrow(|s| {
                s.style.brush == brush && s.drawing.marks().count() == i && !s.drawing.has_gesture()
            }),
            "toolbar click changed history or failed to select tool",
        )?;
        let x = (rect.left + rect.right) / 2;
        let y = (rect.top + rect.bottom) / 2 + i as i32 * 30;
        position(canvas, POINT { x, y })?;
        mouse(MOUSEEVENTF_LEFTDOWN)?;
        tick(cx).await;
        let moved = position(canvas, POINT { x: x + 42, y });
        tick(cx).await;
        mouse(MOUSEEVENTF_LEFTUP)?;
        moved?;
        for _ in 0..75 {
            tick(cx).await;
            if STATE.with_borrow(|s| !s.drawing.has_gesture() && s.drawing.marks().count() == i + 1)
            {
                break;
            }
        }
        require(
            STATE.with_borrow(|s| {
                !s.drawing.has_gesture()
                    && s.drawing.marks().count() == i + 1
                    && s.drawing
                        .marks()
                        .zip([Brush::Marker, Brush::Pen])
                        .all(|(m, b)| {
                            m.style.brush == b
                                && matches!(&m.geometry, Geometry::Stroke(p) if p.first()!=p.last())
                        })
            }),
            "wrong stroke geometry, style or count",
        )?;
    }
    layers.hide();
    Ok(())
}

#[test]
#[ignore = "system mouse input: dedicated disposable interactive desktop only"]
fn interactive_mouse_route_marker_pen() {
    assert_eq!(
        std::env::var("HIGHLIGHT_MOUSE_ROUTE_DESKTOP").as_deref(),
        Ok("disposable-unattended")
    );
    let _guard = crate::first_instance(w!("Local\\Highlight.Desktop.Instance"))
        .unwrap()
        .expect("Highlight is already running");
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let result = std::rc::Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui::Application::new()
        .with_assets(crate::ui::Icons)
        .run(move |cx| {
            UI.replace(Some(cx.to_async()));
            cx.spawn(async move |cx| {
                output.replace(Some(check(cx).await));
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result.take().expect("test did not finish").unwrap();
}
