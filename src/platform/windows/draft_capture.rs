//! Capture the screen under the annotation canvas, retaining the dimming veil.
use std::io;
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible},
    },
    core::BOOL,
};

use super::{paint, settings_window, window_cloak};

pub(super) fn screenshot(input: HWND, veil: HWND, include_controls: bool) -> io::Result<paint::Frame> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow};
    let area = draft_area(input, settings_window::picker_open)?;
    let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: input is the current canvas HWND and monitor points to writable storage.
    let source = unsafe { MonitorFromWindow(input, MONITOR_DEFAULTTONULL) };
    if source.is_null() || unsafe { GetMonitorInfoW(source, &mut monitor) } == 0 {
        return Err(io::Error::other("Не найден монитор разметки"));
    }
    paint::checked_capture_area(area, Some(monitor.rcMonitor))?;
    screenshot_layers(include_controls, &[input, veil], area, &window_cloak::Dwm,
        || capture_windows(area), || window_rect(veil), || paint::capture_frame(input, Some(area)))
}

fn screenshot_layers(
    include_controls: bool,
    required: &[HWND; 2],
    area: RECT,
    ops: &impl window_cloak::CloakOps,
    snapshot: impl FnOnce() -> io::Result<Vec<HWND>>,
    veil_rect: impl FnMut() -> io::Result<RECT>,
    read: impl FnOnce() -> io::Result<paint::Frame>,
) -> io::Result<paint::Frame> {
    if include_controls {
        read_covered_draft(area, veil_rect, read)
    } else {
        // BitBlt documents layered-window capture, not exclusion semantics for
        // all our controls. Reuse the draft path's verified cloak and restore.
        capture_cloaked_draft(required, area, ops, snapshot, veil_rect, read)
    }
}

pub(super) fn capture(input: HWND, veil: HWND, cloak_controls: bool) -> io::Result<paint::Frame> {
    capture_for_policy(cloak_controls, || paint::capture_frame(input, None), || {
        let required = [input, veil];
        let area = draft_area(input, settings_window::picker_open)?;
        capture_cloaked_draft(&required, area, &window_cloak::Dwm,
            || capture_windows(area), || window_rect(veil), || paint::capture_frame(input, Some(area)))
    })
}

pub(super) fn capture_for_policy<T>(
    cloak_controls: bool,
    ordinary: impl FnOnce() -> io::Result<T>,
    diagnostic: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    if cloak_controls { diagnostic() } else { ordinary() }
}

fn capture_cloaked_draft<T>(
    required: &[HWND; 2],
    area: RECT,
    ops: &impl window_cloak::CloakOps,
    snapshot: impl FnOnce() -> io::Result<Vec<HWND>>,
    mut veil_rect: impl FnMut() -> io::Result<RECT>,
    read: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    // Reject an already misaligned veil before changing window visibility.
    check_veil_coverage(area, veil_rect()?)?;
    read_draft(required, snapshot,
        |controls, layers, read| window_cloak::temporarily_cloak(ops, controls, layers, read),
        || read_covered_draft(area, veil_rect, read))
}

fn read_draft<T, F: FnOnce() -> io::Result<T>>(
    required: &[HWND; 2],
    snapshot: impl FnOnce() -> io::Result<Vec<HWND>>,
    cloak_then_read: impl FnOnce(&[HWND], &[HWND], F) -> io::Result<T>,
    read: F,
) -> io::Result<T> {
    let mut controls = snapshot()?;
    if required[0] == required[1]
        || required.iter().any(|h| h.is_null() || !controls.contains(h))
    {
        return Err(io::Error::other("Не найдены оба слоя разметки для черновика"));
    }
    controls.retain(|h| !required.contains(h));
    cloak_then_read(&controls, required, read)
}

fn check_veil_coverage(area: RECT, veil: RECT) -> io::Result<()> {
    if area.left < area.right && area.top < area.bottom
        && veil.left <= area.left && veil.top <= area.top
        && veil.right >= area.right && veil.bottom >= area.bottom
    {
        Ok(())
    } else {
        Err(io::Error::other("Вуаль не покрывает область разметки; черновик не снят"))
    }
}

fn read_covered_draft<T>(
    area: RECT,
    veil_rect: impl FnOnce() -> io::Result<RECT>,
    read: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    check_veil_coverage(area, veil_rect()?)?;
    read()
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left.max(b.left) < a.right.min(b.right) && a.top.max(b.top) < a.bottom.min(b.bottom)
}

fn select_windows(
    windows: Vec<(HWND, u32)>,
    current_thread: u32,
    area: RECT,
    visible_bounds: impl Fn(HWND) -> io::Result<Option<RECT>>,
) -> io::Result<Vec<HWND>> {
    // Another thread could show or move its window while this thread reads the frame.
    // Reject it regardless of its current bounds and visibility.
    if windows.iter().any(|&(_, thread)| thread != current_thread) {
        return Err(io::Error::other("У Highlight есть окно другого потока; черновик не снят"));
    }
    let mut selected = Vec::new();
    for (hwnd, _) in windows {
        if visible_bounds(hwnd)?.is_some_and(|bounds| intersects(area, bounds)) {
            selected.push(hwnd);
        }
    }
    Ok(selected)
}

fn window_rect(hwnd: HWND) -> io::Result<RECT> {
    let mut rect = RECT::default();
    // SAFETY: rect is writable for the duration of the call.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(rect)
}

fn draft_area(input: HWND, picker_open: impl FnOnce() -> bool) -> io::Result<RECT> {
    if picker_open() {
        return Err(io::Error::other("Закройте диалог выбора папки перед сохранением черновика"));
    }
    window_rect(input)
}

fn capture_windows(area: RECT) -> io::Result<Vec<HWND>> {
    struct Snapshot {
        process: u32,
        windows: Vec<(HWND, u32)>,
    }
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: EnumWindows calls synchronously with our live Snapshot pointer.
        let snapshot = unsafe { &mut *(data as *mut Snapshot) };
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        if thread != 0 && process == snapshot.process {
            snapshot.windows.push((hwnd, thread));
        }
        1
    }

    let (process, current_thread) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let mut snapshot = Snapshot { process, windows: Vec::new() };
    // SAFETY: The callback only queries ownership and collects our own HWNDs.
    if unsafe { EnumWindows(Some(collect), &mut snapshot as *mut _ as LPARAM) } == 0 {
        return Err(io::Error::last_os_error());
    }
    select_windows(snapshot.windows, current_thread, area, |hwnd| {
        // SAFETY: These queries do not change windows or dispatch messages.
        if unsafe { IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 } {
            return Ok(None);
        }
        window_rect(hwnd).map(Some)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: usize) -> HWND { id as HWND }

    #[test]
    fn draft_capture_png_matches_clean_scene_in_both_screenshot_modes() {
        use super::super::{capture_privacy::CapturePrivacy, png_frame, screenshot};
        use std::cell::Cell;

        const CANVAS: usize = 1;
        const VEIL: usize = 2;
        const PANEL: usize = 3;
        const PANEL_RGB: u32 = 0xe211a7;
        const AREA: RECT = RECT { left: -12, top: 35, right: -9, bottom: 37 };

        struct Scene {
            panel_excluded: bool,
            panel_cloaked: Cell<bool>,
            cloak_changes: Cell<usize>,
        }

        impl window_cloak::CloakOps for Scene {
            fn owned(&self, hwnd: HWND) -> bool { (CANVAS..=PANEL).contains(&(hwnd as usize)) }
            fn visible(&self, hwnd: HWND) -> bool { self.owned(hwnd) }
            fn cloak_flags(&self, hwnd: HWND) -> io::Result<u32> {
                // DWM_CLOAKED_APP == 1; neither required layer inherits this flag.
                Ok(u32::from(hwnd as usize == PANEL && self.panel_cloaked.get()))
            }
            fn set(&self, hwnd: HWND, enabled: bool) -> io::Result<()> {
                assert_eq!(hwnd as usize, PANEL, "must not hide the canvas or veil");
                self.cloak_changes.set(self.cloak_changes.get() + 1);
                self.panel_cloaked.set(enabled);
                Ok(())
            }
            fn flush(&self) -> io::Result<()> { Ok(()) }
        }

        impl Scene {
            fn read(&self, expected: Option<RECT>) -> io::Result<paint::Frame> {
                let area = paint::checked_capture_area(AREA, expected)?;
                // Fake only the OS compositor: document, half-dark veil, opaque
                // ink, then the opaque panel across the stroke and its neighbor.
                let pixels = [0x804020, 0xc08040, 0x4060a0, 0x204060, 0xa04020, 0x6080a0];
                let mut pixels: Vec<u32> = pixels.into_iter().map(|rgb| (rgb & 0xfefefe) >> 1).collect();
                pixels[1] = 0x14db5f;
                if !self.panel_excluded && !self.panel_cloaked.get() {
                    pixels[1..3].fill(PANEL_RGB);
                }
                Ok(paint::Frame { width: (area.right - area.left) as u32,
                    height: (area.bottom - area.top) as u32, pixels })
            }
        }

        fn png(scene: &Scene, policy: CapturePrivacy, omit_panel_from_snapshot: bool) -> Vec<u8> {
            let required = [window(CANVAS), window(VEIL)];
            let frame = capture_for_policy(policy.draft_needs_cloaking(), || scene.read(None), || {
                capture_cloaked_draft(&required, AREA, scene, || {
                    let mut ids: Vec<_> = [VEIL, CANVAS].into_iter().map(|id| (window(id), 7)).collect();
                    if !omit_panel_from_snapshot { ids.push((window(PANEL), 7)); }
                    select_windows(ids, 7, AREA, |_| Ok(Some(AREA)))
                }, || Ok(AREA), || scene.read(Some(AREA)))
            }).unwrap();
            assert!(!scene.panel_cloaked.get(), "capture left the panel hidden");
            let mut bytes = Vec::new();
            png_frame::encode(&mut bytes, frame.width, frame.height, &frame.pixels).unwrap();
            bytes
        }

        // Independent literals, not a second invocation of Scene::read.
        let expected = [0x402010, 0x14db5f, 0x203050, 0x102030, 0x502010, 0x304050];
        for (diagnostic, policy) in [(false, CapturePrivacy::default()),
            (true, CapturePrivacy::including_controls_for_test())] {
            let scene = Scene { panel_excluded: !diagnostic, panel_cloaked: Cell::new(false), cloak_changes: Cell::new(0) };
            let clean = png(&scene, policy, false);
            png_frame::assert_frame(&clean, 3, 2, &expected);
            assert_eq!(scene.cloak_changes.get(), if diagnostic { 2 } else { 0 });

            // Simulate a missed panel in the diagnostic snapshot, or a panel
            // whose normal affinity did not exclude it in ordinary capture.
            let leaky = Scene { panel_excluded: false, panel_cloaked: Cell::new(false), cloak_changes: Cell::new(0) };
            let contaminated = png(&leaky, policy, diagnostic);
            let mut with_panel = expected;
            with_panel[1..3].fill(PANEL_RGB);
            png_frame::assert_frame(&contaminated, 3, 2, &with_panel);

            // Feed the same visible panel to both camera modes. Unlike a draft,
            // a diagnostic photo must retain the panel, but never the dialog.
            let visible = Scene { panel_excluded: false, panel_cloaked: Cell::new(false), cloak_changes: Cell::new(0) };
            let dialog = Cell::new(false);
            let mut photo = Vec::new();
            let (include, uncertain) = policy.setting_state();
            assert!(!uncertain);
            screenshot::save(
                || screenshot_layers(include, &[window(CANVAS), window(VEIL)], AREA, &visible,
                    || Ok(vec![window(PANEL), window(VEIL), window(CANVAS)]), || Ok(AREA), || {
                        let mut frame = visible.read(Some(AREA))?;
                        if dialog.get() { frame.pixels.fill(0x112233); }
                        Ok(frame)
                    }),
                || { assert!(!visible.panel_cloaked.get()); Ok(true) },
                || {
                    dialog.set(true);
                    Ok(Some(screenshot::Destination::new(std::env::temp_dir().join("photo.png"), None)))
                },
                |_, frame| png_frame::encode(&mut photo, frame.width, frame.height, &frame.pixels),
                |_| Ok(()),
            ).unwrap();
            assert!(dialog.get());
            assert_eq!(visible.cloak_changes.get(), if diagnostic { 0 } else { 2 });
            png_frame::assert_frame(&photo, 3, 2, if diagnostic { &with_panel } else { &expected });
        }
    }

    #[test]
    fn draft_capture_selects_overlapping_visible_windows_on_gui_thread() {
        let rect = |left, top, right, bottom| RECT { left, top, right, bottom };
        let area = rect(-1600, -100, 0, 900);
        let selected = select_windows((1..=4).map(|id| (window(id), 11)).collect(), 11, area,
            |hwnd| Ok(match hwnd as usize {
                1 => Some(rect(0, -100, 1600, 900)),
                2 => Some(rect(-1000, 900, -500, 1200)),
                3 => Some(rect(-1, 0, 100, 100)),
                4 => None,
                _ => unreachable!(),
            }),
        ).unwrap();
        assert_eq!(selected, [window(3)]);
    }

    #[test]
    fn draft_capture_rejects_other_threads_before_bounds_can_go_stale() {
        let area = RECT { left: 0, top: 0, right: 100, bottom: 100 };
        let result = select_windows(vec![(window(1), 11), (window(2), 12)], 11, area,
            |_| panic!("visibility and position cannot make a window on another thread safe"),
        );
        assert!(result.unwrap_err().to_string().contains("другого потока"));
    }

    #[test]
    fn draft_capture_refuses_modal_picker_before_querying_a_window() {
        // NULL must never reach GetWindowRect when the picker is active.
        let error = draft_area(std::ptr::null_mut(), || true).err().expect("picker must block capture");
        assert_eq!(error.to_string(), "Закройте диалог выбора папки перед сохранением черновика");
    }

    #[test]
    fn draft_capture_routes_disabled_mode_without_touching_window_list() {
        let frame = capture_for_policy(false, || Ok(42), || panic!("must not inspect or cloak windows")).unwrap();
        assert_eq!(frame, 42);
    }

    #[test]
    fn draft_capture_refuses_a_moved_or_resized_crop_in_diagnostic_mode() {
        let edges = |r: RECT| (r.left, r.top, r.right, r.bottom);
        let area = RECT { left: -100, top: -200, right: 300, bottom: 400 };
        assert_eq!(edges(paint::checked_capture_area(area, Some(area)).unwrap()), edges(area));
        let moved = RECT { left: -99, right: 301, ..area };
        let resized = RECT { bottom: 401, ..area };
        for current in [moved, resized] {
            let frame: io::Result<()> = capture_for_policy(true, || panic!("must not fall back to the ordinary route"), || {
                paint::checked_capture_area(current, Some(area)).map(|_| panic!("must not read an unchecked crop"))
            });
            assert_eq!(frame.unwrap_err().to_string(), "Область разметки изменилась до захвата кадра");
            assert_eq!(edges(paint::checked_capture_area(current, None).unwrap()), edges(current));
        }
    }

    #[test]
    fn draft_capture_checks_every_veil_edge_in_screen_coordinates() {
        let area = RECT { left: -1600, top: -100, right: 0, bottom: 900 };
        for veil in [
            area,
            RECT { left: -1601, top: -101, right: 1, bottom: 901 },
        ] {
            assert_eq!(read_covered_draft(area, || Ok(veil), || Ok(42)).unwrap(), 42);
        }
        for veil in [
            RECT { left: area.left + 1, ..area },
            RECT { top: area.top + 1, ..area },
            RECT { right: area.right - 1, ..area },
            RECT { bottom: area.bottom - 1, ..area },
        ] {
            assert!(intersects(area, veil));
            let result = read_covered_draft::<()>(area, || Ok(veil), || panic!("must not read partially veiled crop"));
            assert!(result.unwrap_err().to_string().contains("Вуаль не покрывает"));
        }
        assert!(check_veil_coverage(RECT { right: area.left, ..area }, area).is_err());
    }

    #[test]
    fn draft_capture_rechecks_veil_inside_visibility_transaction() {
        let [input, veil, control] = [window(1), window(2), window(3)];
        let area = RECT { left: 0, top: 0, right: 100, bottom: 100 };
        for after_hide in [
            Ok(RECT { left: 1, ..area }),
            Err(io::Error::other("veil rect unavailable")),
        ] {
            let reading = std::cell::Cell::new(false);
            check_veil_coverage(area, area).unwrap();
            let result = read_draft(&[input, veil], || Ok(vec![input, veil, control]),
                |controls, required, read: Box<dyn FnOnce() -> io::Result<()>>| {
                    assert_eq!(controls, [control]);
                    assert_eq!(required, [input, veil]);
                    reading.set(true);
                    let result = read();
                    reading.set(false);
                    result
                },
                Box::new(|| read_covered_draft::<()>(area, || {
                    assert!(reading.get(), "check again after hiding controls");
                    after_hide
                }, || panic!("must not read after losing veil coverage"))) as Box<dyn FnOnce() -> io::Result<()>>,
            );
            assert!(result.is_err());
            assert!(!reading.get());
        }
    }

    #[test]
    fn draft_capture_uses_current_windows_except_canvas_and_veil() {
        let (canvas, veil, palette, fading_menu, prefs) = (window(1), window(2), window(3), window(4), window(5));
        let frame = read_draft(&[canvas, veil], || Ok(vec![palette, canvas, fading_menu, veil, prefs]),
            |controls, required, read: fn() -> io::Result<i32>| {
                assert_eq!(controls, [palette, fading_menu, prefs]);
                assert_eq!(required, [canvas, veil]);
                read()
            }, (|| Ok(42)) as fn() -> io::Result<i32>).unwrap();
        assert_eq!(frame, 42);
    }

    #[test]
    fn draft_capture_rejects_incomplete_or_failed_snapshot_before_read() {
        for (required, snapshot) in [
            ([window(1), window(2)], Ok(vec![window(1), window(3)])),
            ([window(1), window(1)], Ok(vec![window(1), window(3)])),
            ([window(1), window(0)], Ok(vec![window(1), window(0)])),
            ([window(1), window(2)], Err(io::Error::other("enumeration failed"))),
        ] {
            assert!(read_draft::<(), _>(&required, || snapshot, |_, _, _| panic!("must not cloak"),
                || panic!("must not read")).is_err());
        }
    }

    #[test]
    fn draft_capture_does_not_return_frame_after_cloak_or_restore_error() {
        for after_read in [false, true] {
            fn fail<T>(after_read: bool, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
                if after_read { read()?; }
                Err(io::Error::other("visibility transaction failed"))
            }
            let read_count = std::cell::Cell::new(0);
            let result = read_draft(&[window(1), window(2)], || Ok(vec![window(1), window(2), window(3)]),
                |_, _, read| fail(after_read, read),
                || { read_count.set(read_count.get() + 1); Ok(42) });
            assert!(result.is_err());
            assert_eq!(read_count.get(), i32::from(after_read));
        }
    }
}
