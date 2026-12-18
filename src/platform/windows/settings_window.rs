//! Windows services and lifecycle for the GPUI settings window.
use std::{cell::{Cell, RefCell}, io, ptr::null_mut, sync::{Arc, Mutex}};

use gpui::{
    App, AppContext, AsyncApp, Bounds, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    Globalization::GetUserDefaultUILanguage,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus}, WindowsAndMessaging::*},
};

use super::{STATE, drafts, folder_picker, settings};
use crate::ui::settings::{CaptionAction, CommandFailure, DraftFolder, DraftTile, FolderCommand, SettingsCommand, Language, Settings};
thread_local! { static REQUEST: RefCell<Option<(isize, SettingsCommand)>> = const { RefCell::new(None) }; }

pub(super) const SELECT_FOLDER: u32 = WM_APP + 3;
pub(super) const HIDE_SETTINGS: u32 = WM_APP + 6;
pub(super) const AUTOMATION_ACTION: u32 = WM_APP + 10;
pub(super) const AUTOMATION_FOCUS_CHANGED: u32 = WM_APP + 11;

type AutomationSnapshot = Arc<Mutex<Option<super::uia_tree::SettingsButtons>>>;

thread_local! {
    static BUTTONS: RefCell<Option<AutomationSnapshot>> = const { RefCell::new(None) };
    static VIEW: Cell<Option<WindowHandle<Settings>>> = const { Cell::new(None) };
    static PICKING: Cell<bool> = const { Cell::new(false) };
    static VISIBILITY_GENERATION: Cell<isize> = const { Cell::new(0) };
    static PENDING_AUTOMATION_FOCUS: Cell<Option<isize>> = const { Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    pub(super) static CAPTURE_OPERATION: RefCell<Option<Box<dyn FnMut(HWND, u32) -> io::Result<()>>>> = RefCell::new(None);
    pub(super) static CAPTURE_LANGUAGE: Cell<Option<Language>> = const { Cell::new(None) };
}
thread_local! { static CAPTURE_PENDING: Cell<Option<bool>> = const { Cell::new(None) }; }

#[cfg(test)]
pub(super) mod command_fixture {
    use super::*;
    use std::path::PathBuf;

    #[derive(Debug, PartialEq, Eq)]
    pub(in crate::windows) enum Effect {
        Capture(bool),
        Choose(Option<PathBuf>),
        Clear(PathBuf, Vec<PathBuf>),
        Unexpected,
    }

    pub(in crate::windows) struct Backend {
        pub folder: PathBuf,
        pub tiles: Vec<PathBuf>,
        pub effects: Vec<Effect>,
    }

    thread_local! { pub(in crate::windows) static BACKEND: RefCell<Option<Backend>> = const { RefCell::new(None) }; }

    pub(in crate::windows) fn installed() -> bool { BACKEND.with_borrow(Option::is_some) }

    pub(in crate::windows) fn published_capture() -> Option<i32> {
        BUTTONS.with_borrow(|buttons| buttons.as_ref()?.lock().ok()?.as_ref()?.capture_state())
    }

    pub(in crate::windows) fn gallery() -> Option<DraftFolder> {
        BACKEND.with_borrow(|slot| slot.as_ref().map(|backend| {
            let mut bmp = Vec::new();
            drafts::bmp(&mut bmp, 1, 1, &[0x00336699]).expect("encode fixture thumbnail in memory");
            let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Bmp, bmp));
            DraftFolder::Available(backend.folder.clone(), backend.tiles.iter().cloned()
                .map(|path| DraftTile { path, image: image.clone() }).collect())
        }))
    }
}


fn apply_capture_setting(include: bool) -> io::Result<()> {
    #[cfg(test)]
    if command_fixture::installed() {
        command_fixture::BACKEND.with_borrow_mut(|slot| {
            slot.as_mut().unwrap().effects.push(command_fixture::Effect::Capture(include));
        });
        return super::capture_privacy::change_policy_for_test(include, |_, _| Ok(()));
    }
    #[cfg(test)]
    if let Some(result) = CAPTURE_OPERATION.with_borrow_mut(|slot| {
        slot.as_mut().map(|operation| super::capture_privacy::change_policy_for_test(include, operation))
    }) { return result; }
    super::capture_privacy::set_controls_in_screenshots(include)
}

fn capture_state() -> (bool, bool, Option<bool>) {
    let (included, uncertain) = STATE.with_borrow(|s| s.capture_privacy.setting_state());
    (included, uncertain, CAPTURE_PENDING.get())
}

#[cfg(test)]
pub(super) fn capture_fixture_generation() -> isize { VISIBILITY_GENERATION.get() }

#[cfg(test)]
pub(super) fn capture_fixture_view() -> Option<WindowHandle<Settings>> { VIEW.get() }

#[cfg(test)]
pub(super) fn open_clear_fixture(cx: &mut App) -> WindowHandle<Settings> {
    let view = cx.open_window(WindowOptions { focus: false, ..Default::default() }, |w, cx| {
        STATE.with_borrow_mut(|state| state.preferences = hwnd(w).unwrap());
        cx.new(|cx| Settings::new(Language(true), snapshot(), |command| {
            assert!(REQUEST.replace(Some((VISIBILITY_GENERATION.get(), command))).is_none());
            true
        }, Box::new(|_| {}), |_| None, w, cx))
    }).unwrap();
    VIEW.set(Some(view));
    view
}

#[cfg(test)]
pub(super) fn clear_capture_fixture() {
    CAPTURE_OPERATION.take();
    CAPTURE_LANGUAGE.set(None);
    CAPTURE_PENDING.set(None);
}

pub(super) fn post_capture_action(hwnd: HWND, retry: bool) -> bool {
    let (host, owner) = STATE.with_borrow(|s| (s.host, s.preferences));
    !host.is_null() && hwnd == owner && !owner.is_null() && unsafe {
        IsWindowVisible(owner) != 0 && PostMessageW(host, AUTOMATION_ACTION, 4 + usize::from(retry), VISIBILITY_GENERATION.get()) != 0
    }
}

pub(super) fn language() -> Language {
    // SAFETY: This query has no arguments or mutable state owned by the caller.
    language_from_ui_langid(unsafe { GetUserDefaultUILanguage() })
}

fn language_from_ui_langid(langid: u16) -> Language {
    // PRIMARYLANGID: the low ten bits identify the language, not the keyboard layout.
    Language(langid & 0x03ff == 0x19)
}

#[cfg(test)]
#[test]
fn language_uses_ui_langid_with_english_fallback() {
    for (langid, expected) in [
        (0x0419, "RU"), // ru-RU
        (0x0819, "RU"), // Russian with a different sublanguage
        (0x0409, "EN"), // en-US
        (0x0407, "EN"), // de-DE, unsupported
        (0, "EN"),      // neutral or unspecified
    ] {
        assert_eq!(language_from_ui_langid(langid).text("RU", "EN"), expected);
    }
}

fn snapshot() -> DraftFolder {
    #[cfg(test)]
    if let Some(folder) = command_fixture::gallery() { return folder; }
    load_snapshot(folder_key())
}

#[cfg(test)]
fn resize_worker<T: Send + 'static>(executor: &gpui::BackgroundExecutor, work: impl FnOnce() -> T + Send + 'static) -> gpui::Task<T> {
    executor.spawn(async move {
        static SCAN: Mutex<()> = Mutex::new(());
        let _guard = SCAN.lock().unwrap_or_else(|e| e.into_inner());
        work()
    })
}

#[cfg(test)]
#[test]
#[ignore = "runs the GPUI event loop on synthetic data"]
fn resize_worker_keeps_dispatch_alive() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::time::{Duration,Instant};
    let observed = std::rc::Rc::new(Cell::new(false));
    let result = observed.clone();
    let root = std::env::temp_dir().join(format!("highlight-drafts-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup { fn drop(&mut self) { std::fs::remove_dir_all(&self.0).unwrap(); } }
    let _cleanup = Cleanup(root.clone());
    let state=root.join("state");let files=root.join("drafts");std::fs::create_dir(&files).unwrap();
    let ink=|x:usize,y:usize| y<9 && x%2==0 || (16..25).contains(&y) && (matches!(x,18|22|26) || y==20 && (18..23).contains(&x));
    let pixels=(0..2168*1220).map(|i| if ink(i%2168/4,i/2168/4){0}else{0xffffff}).collect::<Vec<_>>();
    for _ in 0..8 { drafts::save(&state,&files,2168,1220,&pixels).unwrap(); }
    gpui::Application::new().run(move |cx| {
        let probe = cx.open_window(WindowOptions { show:false, focus:false,..Default::default() },|_,cx|cx.new(|_|gpui::EmptyView)).unwrap();
        let raw = probe.update(cx,|_,w,_|hwnd(w).unwrap() as isize).unwrap();
        let started = Arc::new(AtomicBool::new(false));
        let ack = Arc::new(AtomicBool::new(false));
        let (s,a) = (started.clone(),ack.clone());
        let job = resize_worker(cx.background_executor(), move || {
            let now = Instant::now(); s.store(true,SeqCst);
            let sender=std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(5)); let t=Instant::now();let mut result=0;
                let delivered=unsafe {SendMessageTimeoutW(raw as HWND,WM_NULL,0,0,SMTO_BLOCK,2000,&mut result)};
                (delivered!=0,t.elapsed(),now.elapsed())
            });
            let images=drafts::gallery(&state,&files,[542,306]).unwrap();
            let elapsed=now.elapsed();let overlap=a.load(SeqCst);
            let (delivered,latency,done)=sender.join().unwrap(); eprintln!("addressed WM_NULL latency {latency:?}, completion {done:?}, disk scan {elapsed:?}");
            assert!(delivered && done<elapsed);
            assert_eq!(images.len(),8);
            for entry in images { assert_eq!(entry.thumbnail_bmp.len(),54+542*305*4);for (i,p) in entry.thumbnail_bmp[54..].chunks_exact(4).enumerate() { assert_eq!(p[0],if ink(i%542,i/542){0}else{255}); } }
            (overlap,elapsed)
        });
        cx.spawn(async move |cx| {
            while !started.load(SeqCst) { cx.background_executor().timer(Duration::from_millis(5)).await; }
            let now = Instant::now();
            cx.background_executor().timer(Duration::from_millis(5)).await;
            ack.store(true,SeqCst);
            let dispatch = now.elapsed();
            let (overlap,total)=job.await; eprintln!("8 x 2168x1220 on disk: UI timer {dispatch:?}, total {total:?}");
            result.set(overlap);cx.update(|cx|cx.quit()).unwrap();
        }).detach();
    });
    assert!(observed.get(), "UI callback did not execute while thumbnails were loading");
}

type FolderKey = (Option<std::path::PathBuf>, Option<io::ErrorKind>);
fn folder_key() -> FolderKey { STATE.with_borrow(|s| (s.draft_folder.clone(), s.draft_folder_read_error)) }
fn load_snapshot((path,error): FolderKey) -> DraftFolder {
    if let Some(error) = error {
        return DraftFolder::SettingUnreadable(error);
    }
    let Some(path) = path else {
        return DraftFolder::Disabled;
    };
    match settings::settings_dir().and_then(|state| drafts::list(&state, &path)) {
        Ok(paths) => {
            let empty = Arc::new(gpui::Image::empty());
            DraftFolder::Available(path, paths.into_iter().map(|path| DraftTile { path, image: empty.clone() }).collect())
        }
        Err(error) => DraftFolder::Unavailable(path, error.kind()),
    }
}

pub(super) fn load_gallery_page(
    folder: &std::path::Path, paths: &[std::path::PathBuf], pixels: [u32; 2], budget: usize,
) -> std::collections::BTreeMap<std::path::PathBuf, Arc<gpui::RenderImage>> {
    let result = settings::settings_dir().and_then(|state|
        drafts::gallery_page(&state, folder, paths, pixels, budget));
    result.unwrap_or_default().into_iter().filter_map(|entry| {
        render_thumbnail(entry.thumbnail_bmp).map(|image| (entry.path, image))
    }).collect()
}

fn render_thumbnail(mut bmp: Vec<u8>) -> Option<Arc<gpui::RenderImage>> {
    // Only the canonical top-down BGRA thumbnail generated by drafts::thumbnail
    // enters here. Reuse its backing buffer instead of decoding a second BMP.
    let w = u32::from_le_bytes(bmp.get(18..22)?.try_into().ok()?);
    let h = i32::from_le_bytes(bmp.get(22..26)?.try_into().ok()?).checked_neg()?;
    let h = u32::try_from(h).ok()?;
    let payload = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if w == 0 || h == 0 || bmp.len() != 54usize.checked_add(payload)? { return None; }
    bmp.copy_within(54.., 0);
    bmp.truncate(payload);
    let bgra = image::RgbaImage::from_raw(w, h, bmp)?;
    Some(Arc::new(gpui::RenderImage::new([image::Frame::new(bgra)])))
}

#[test]
fn render_gallery_thumbnail_preserves_order_color_and_buffer() {
    let mut bmp = vec![0; 62];
    bmp[18..22].copy_from_slice(&1u32.to_le_bytes());
    bmp[22..26].copy_from_slice(&(-2i32).to_le_bytes());
    bmp[54..].copy_from_slice(&[21, 33, 161, 255, 91, 48, 23, 255]);
    let address = bmp.as_ptr();
    let image = render_thumbnail(bmp).unwrap();
    let data = image.as_bytes(0).unwrap();
    assert_eq!(data, [21, 33, 161, 255, 91, 48, 23, 255]);
    assert_eq!(data.as_ptr(), address);
}

pub(super) fn hwnd(window: &Window) -> Option<HWND> {
    // GPUI also has an inherent window_handle() for its logical window ID.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

fn caption_system_command(action: CaptionAction, maximized: bool) -> u32 {
    match action {
        CaptionAction::Minimize => SC_MINIMIZE,
        CaptionAction::ToggleMaximize if maximized => SC_RESTORE,
        CaptionAction::ToggleMaximize => SC_MAXIMIZE,
        CaptionAction::Close => SC_CLOSE,
    }
}

fn post_caption_action(window: &Window, action: CaptionAction) {
    let Some(hwnd) = hwnd(window) else { return; };
    // The Settings key handler addresses its own HWND. Queue the system command
    // so the window lifecycle cannot re-enter the GPUI callback synchronously.
    let command = caption_system_command(action, window.is_maximized());
    unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0); }
}

#[test]
fn caption_keyboard_actions_use_the_native_window_lifecycle() {
    assert_eq!(caption_system_command(CaptionAction::Minimize, false), SC_MINIMIZE);
    assert_eq!(caption_system_command(CaptionAction::ToggleMaximize, false), SC_MAXIMIZE);
    assert_eq!(caption_system_command(CaptionAction::ToggleMaximize, true), SC_RESTORE);
    assert_eq!(caption_system_command(CaptionAction::Close, true), SC_CLOSE);
}

pub(super) fn automation_client_size(window: &Window) -> Option<[f64; 2]> {
    let hwnd = hwnd(window)?;
    let mut rect = windows_sys::Win32::Foundation::RECT::default();
    // SAFETY: The paint callback runs on the owner thread; rect is writable.
    (unsafe { GetClientRect(hwnd, &mut rect) } != 0)
        .then(|| [f64::from(rect.right), f64::from(rect.bottom)])
}

pub(super) fn create(cx: &mut App) -> gpui::Result<()> {
    // GPUI 0.2.2 posts WM_QUIT when its last platform window is destroyed.
    // Keep a never-shown empty root, not a previously presented Settings surface.
    let bounds = Bounds::centered(None, size(px(1.), px(1.)), cx);
    cx.open_window(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)), titlebar: None,
        show: false, focus: false, ..Default::default()
    }, |_, cx| cx.new(|_| gpui::EmptyView))?;
    Ok(())
}

fn create_settings(cx: &mut App) -> gpui::Result<()> {
    let generation = VISIBILITY_GENERATION.get();
    let language = language();
    #[cfg(test)]
    let language = CAPTURE_LANGUAGE.get().unwrap_or(language);
    let bounds = Bounds::centered(None, size(px(516.), px(350.)), cx);
    let buttons: AutomationSnapshot = Arc::new(Mutex::new(None));
    let painted_buttons = buttons.clone();
    let view = cx.open_window(
        WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(language.text("Настройки", "Settings").into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(crate::ui::settings::MIN_SETTINGS_WIDTH), px(200.))),
            show: false,
            focus: false,
            ..Default::default()
        },
        move |window, cx| {
            window.on_window_should_close(cx, move |_, _| {
                if picker_open() {
                    return false;
                }
                let host = STATE.with_borrow(|s| s.host);
                // SAFETY: Post to our live host; hiding can dispatch activation messages.
                if !host.is_null() {
                    unsafe { PostMessageW(host, HIDE_SETTINGS, 0, generation) };
                }
                false
            });
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify())
                    .detach();
                cx.observe_window_activation(window, |_: &mut Settings, window, _| {
                    if window.is_window_active() {
                        let host = STATE.with_borrow(|s| s.host);
                        // SAFETY: The host belongs to this GUI thread. Defer filesystem work.
                        if !host.is_null() {
                            unsafe { PostMessageW(host, super::REFRESH_SETTINGS, 0, 0) };
                        }
                    }
                })
                .detach();
                let capture_snapshot = std::rc::Rc::new(RefCell::new(None));
                let published_capture = capture_snapshot.clone();
                let mut settings = Settings::new(
                    language, DraftFolder::Disabled, dispatch,
                    Box::new(move |snapshot| {
                        let next = super::uia_tree::SettingsButtons::new(snapshot);
                        let next = next.with_capture(published_capture.take());
                        let changed = if let Ok(mut current) = painted_buttons.lock() {
                            let changed = current.as_ref().and_then(|old| old.focused_node(true)) != next.focused_node(true);
                            *current = Some(next);
                            changed
                        } else { false };
                        if changed { queue_automation_focus(); }
                    }),
                    automation_client_size, window, cx,
                ).with_caption_action(post_caption_action);
                #[cfg(test)]
                let fixture = command_fixture::installed();
                #[cfg(not(test))]
                let fixture = false;
                if !fixture { settings = settings.with_gallery_loader(load_gallery_page, drafts::GALLERY_BITMAP_BUDGET); }
                settings.capture = Some(crate::ui::settings::CaptureCard::new(cx, move |value| { capture_snapshot.replace(value); }));
                settings.sync_capture(capture_state(), false, window, cx);
                settings
            })
        },
    )?;
    BUTTONS.with_borrow_mut(|slot| *slot = Some(buttons));
    VIEW.set(Some(view));
    Ok(())
}

pub(super) fn queue_automation_focus() {
    let generation = VISIBILITY_GENERATION.get();
    if PENDING_AUTOMATION_FOCUS.get() == Some(generation) { return; }
    let host = STATE.with_borrow(|s| s.host);
    // SAFETY: The host is on this thread; PostMessage does not dispatch UIA recursively.
    if !host.is_null() && unsafe { PostMessageW(host, AUTOMATION_FOCUS_CHANGED, 0, generation) } != 0 {
        PENDING_AUTOMATION_FOCUS.set(Some(generation));
    }
}

pub(super) fn automation_focus_changed(generation: isize) {
    if PENDING_AUTOMATION_FOCUS.get() != Some(generation) { return; }
    PENDING_AUTOMATION_FOCUS.set(None);
    if generation == VISIBILITY_GENERATION.get() {
        super::uia_provider::raise_settings_focus();
    }
}

fn folder_code(command: FolderCommand) -> usize {
    match command {
        FolderCommand::Choose => 1,
        FolderCommand::Disable => 2,
        FolderCommand::RequestClear => 3,
    }
}

pub(super) fn post_automation_invoke(hwnd: HWND, command: FolderCommand) -> bool {
    let (host, owner, rgb_open) = STATE.with_borrow(|s| (s.host, s.preferences, !s.color_dialog.is_null()));
    // SAFETY: Both HWNDs belong to the GUI thread and a post does not enter GPUI.
    !host.is_null() && !hwnd.is_null() && hwnd == owner && !picker_open() && !rgb_open && unsafe {
        IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 && IsWindowEnabled(hwnd) != 0
            && PostMessageW(host, AUTOMATION_ACTION, folder_code(command), VISIBILITY_GENERATION.get()) != 0
    }
}

pub(super) fn automation_action(cx: &mut AsyncApp, code: usize, generation: isize) {
    if generation != VISIBILITY_GENERATION.get() || picker_open()
        || STATE.with_borrow(|s| !s.color_dialog.is_null())
    { return; }
    if matches!(code, 4 | 5) {
        let owner = STATE.with_borrow(|s| s.preferences);
        if owner.is_null() || unsafe { IsWindowVisible(owner) == 0 || IsIconic(owner) != 0 || IsWindowEnabled(owner) == 0 } {
            return;
        }
        if let Some(view) = VIEW.get() {
            let _ = view.update(cx, |settings, window, cx| settings.capture_request(code == 5, window, cx));
        }
        return;
    }
    let command = match code {
        1 => FolderCommand::Choose,
        2 => FolderCommand::Disable,
        3 => FolderCommand::RequestClear,
        _ => return,
    };
    let owner = STATE.with_borrow(|s| s.preferences);
    if owner.is_null() || unsafe { IsWindowVisible(owner) == 0 || IsIconic(owner) != 0 || IsWindowEnabled(owner) == 0 } {
        return;
    }
    let Some(view) = VIEW.get() else { return; };
    let _ = view.update(cx, |settings, window, cx| settings.invoke(command, window, cx));
}

pub(super) fn automation_focus(owner: HWND, command: FolderCommand) -> bool {
    focus_settings(owner, |settings, window, cx| settings.focus_folder_command(command, window, cx))
}

pub(super) fn automation_focus_capture(owner: HWND, retry: bool) -> bool {
    focus_settings(owner, |settings, window, cx| settings.focus_capture(retry, window, cx))
}

fn focus_settings(owner: HWND, focus: impl FnOnce(&mut Settings, &mut Window, &mut gpui::Context<Settings>) -> bool) -> bool {
    if owner.is_null() || picker_open()
        || !STATE.with_borrow(|s| s.preferences == owner && s.color_dialog.is_null())
    { return false; }
    // UIA focuses the native host. Never activate it from a provider callback.
    if unsafe { GetForegroundWindow() != owner || GetFocus() != owner
        || IsWindowVisible(owner) == 0 || IsIconic(owner) != 0 || IsWindowEnabled(owner) == 0 }
    { return false; }
    let Some(view) = VIEW.get() else { return false; };
    let Some(mut cx) = super::UI.with_borrow(Clone::clone) else { return false; };
    // The pinned AsyncApp::update_window uses try_borrow_mut; a busy App
    // fails without waiting or pumping. The closure only changes logical UI state.
    view.update(&mut cx, focus).unwrap_or(false)
}

fn dispatch(command: SettingsCommand) -> bool {
    let host = STATE.with_borrow(|s| s.host);
    let generation = VISIBILITY_GENERATION.get();
    let code = match command {
        SettingsCommand::Choose => 1,
        SettingsCommand::Disable => 2,
        payload => { REQUEST.replace(Some((generation, payload))); 3 }
    };
    // SAFETY: The host is owned by this thread. A posted command leaves the GPUI
    // handler before the native folder dialog starts its modal message loop.
    unsafe { !host.is_null() && PostMessageW(host, SELECT_FOLDER, code, VISIBILITY_GENERATION.get()) != 0 }
}

pub(super) fn show(cx: &mut AsyncApp) -> gpui::Result<()> {
    if VIEW.get().is_none() {
        cx.update(create_settings)??;
    }
    let view = VIEW.get().ok_or_else(|| io::Error::other("Settings window is missing"))?;

    let prefs = view.update(cx, |settings, window, cx| {
        settings.refresh(snapshot(), window, cx);
        hwnd(window)
    })?;
    let prefs = prefs.ok_or_else(|| io::Error::other("Settings HWND is missing"))?;
    if STATE.with_borrow(|s| s.preferences.is_null()) {
        place_initial(prefs, 516, 350)?;
        let buttons = BUTTONS.with_borrow(Clone::clone)
            .ok_or_else(|| io::Error::other("Settings automation snapshot is missing"))?;
        super::uia_provider::attach_settings(prefs, language().text("Настройки", "Settings"), buttons)?;
    }
    STATE.with_borrow_mut(|s| s.preferences = prefs);
    let active = STATE.with_borrow(|s| s.active);
    set_above_overlay(prefs, active)?;
    // SAFETY: The GPUI window remains live; no GPUI borrow spans synchronous HWND calls.
    unsafe {
        if IsIconic(prefs) != 0 {
            ShowWindow(prefs, SW_RESTORE);
        } else {
            ShowWindow(prefs, SW_SHOW);
        }
        SetForegroundWindow(prefs);
        if GetForegroundWindow() != prefs {
            return Err(io::Error::other("Windows refused to activate Settings").into());
        }
    }
    Ok(())
}

pub(super) fn picker_open() -> bool {
    PICKING.get()
}

pub(super) fn place_initial(hwnd: HWND, width_dip: i32, height_dip: i32) -> io::Result<()> {
    // SAFETY: Monitor geometry is queried for the primary display; hwnd is our live window.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        let work = info.rcWork;
        let dpi = GetDpiForWindow(hwnd).max(96);
        let width = super::panel::scale(width_dip, dpi).min(work.right - work.left);
        let height = super::panel::scale(height_dip, dpi).min(work.bottom - work.top);
        if width <= 0 || height <= 0 {
            return Err(io::Error::other("Invalid initial window bounds"));
        }
        let x = work.left + (work.right - work.left - width) / 2;
        let y = work.top + (work.bottom - work.top - height) / 2;
        if SetWindowPos(hwnd, null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn close(generation: isize) {
    // Never let a posted close for an old Settings instance retire its successor.
    if generation != VISIBILITY_GENERATION.get() || picker_open() {
        return;
    }
    let Some(cx) = super::UI.with_borrow(Clone::clone) else { return; };
    let (prefs, active, input) =
        STATE.with_borrow(|s| (s.preferences, s.active, s.input));
    if prefs.is_null() {
        return;
    }
    let Some(view) = VIEW.take() else { return; };
    VISIBILITY_GENERATION.set(generation.wrapping_add(1));
    PENDING_AUTOMATION_FOCUS.set(None);
    STATE.with_borrow_mut(|s| s.preferences = null_mut());
    BUTTONS.with_borrow_mut(Option::take);
    let session = super::ink_windows::session();
    // The GPUI registry still owns the window until the deferred remove below.
    // SAFETY: These HWNDs are on the GUI thread; no borrow spans a native call.
    unsafe {
        // Transfer while Settings still owns the foreground. Hiding first
        // would let Windows select another app before we request activation.
        let restore_canvas = active && !input.is_null() && IsWindowEnabled(input) != 0
            && GetForegroundWindow() == prefs;
        if restore_canvas {
            SetForegroundWindow(input);
            if GetForegroundWindow() == input {
                SetFocus(input);
            }
        }
        ShowWindow(prefs, SW_HIDE);
        if restore_canvas && super::ink_windows::session() == session
            && STATE.with_borrow(|s| s.active && s.input == input)
            && (GetForegroundWindow() != input || GetFocus() != input)
        {
            super::show_focus_hint();
        }
    }
    super::uia_provider::detach_settings(prefs);
    cx.spawn(async move |cx| {
        let _ = view.update(cx, |_, window, _| window.remove_window());
    }).detach();
}

pub(super) fn set_above_overlay(prefs: HWND, active: bool) -> io::Result<()> {
    if prefs.is_null() {
        return Ok(());
    }
    let affinity = STATE.with_borrow(|state| state.capture_privacy.settings_affinity(active));
    #[cfg(test)]
    let simulated = command_fixture::installed();
    #[cfg(not(test))]
    let simulated = false;
    if !simulated {
        super::capture_privacy::apply_control(prefs, super::capture_privacy::CaptureControl::Settings, affinity)?;
    }
    // SAFETY: The GPUI settings HWND belongs to this thread and is top-level.
    unsafe {
        if SetWindowPos(
                prefs,
                if active { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn refresh(cx: &mut AsyncApp) {
    if picker_open() {
        // The command completion takes a fresh snapshot after the modal call.
        return;
    }
    if let Some(view) = VIEW.get() {
        // A hidden or minimized window is refreshed on show or activation.
        let prefs = STATE.with_borrow(|s| s.preferences);
        if !prefs.is_null() && unsafe { IsWindowVisible(prefs) != 0 && IsIconic(prefs) == 0 } {

            let _ = view.update(cx, |settings, window, cx| settings.refresh(snapshot(), window, cx));
        }
    }
}

fn file_failure(error: io::Error) -> io::ErrorKind {
    match error.raw_os_error() {
        Some(32 | 33) => io::ErrorKind::ResourceBusy,
        Some(39 | 112) => io::ErrorKind::StorageFull,
        _ => error.kind(),
    }
}

impl From<io::Error> for CommandFailure {
    fn from(error: io::Error) -> Self { Self::Io(file_failure(error)) }
}

impl From<drafts::ClearError> for CommandFailure {
    fn from(error: drafts::ClearError) -> Self {
        match error {
            drafts::ClearError::Changed => Self::Changed,
            drafts::ClearError::BeforeRemoval(error) => error.into(),
            drafts::ClearError::Partial(error) => Self::Partial(file_failure(error)),
        }
    }
}

fn open_result(result: io::Result<isize>) -> Result<(), CommandFailure> {
    if result? > 32 { Ok(()) } else { Err(CommandFailure::Viewer) }
}

#[test]
fn gallery_failures_keep_the_stage_and_cause_for_settings() {
    use drafts::ClearError;
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    assert_eq!(CommandFailure::from(ClearError::Changed), CommandFailure::Changed);
    assert_eq!(CommandFailure::from(ClearError::BeforeRemoval(denied())), CommandFailure::Io(io::ErrorKind::PermissionDenied));
    assert_eq!(CommandFailure::from(ClearError::Partial(denied())), CommandFailure::Partial(io::ErrorKind::PermissionDenied));
    assert_eq!(CommandFailure::from(io::Error::from_raw_os_error(32)), CommandFailure::Io(io::ErrorKind::ResourceBusy));
    assert_eq!(open_result(Err(io::ErrorKind::InvalidData.into())), Err(CommandFailure::Io(io::ErrorKind::InvalidData)));
    assert_eq!(open_result(Ok(32)), Err(CommandFailure::Viewer));
    assert_eq!(open_result(Ok(33)), Ok(()));
}

pub(super) fn folder_command(cx: &mut AsyncApp, code: usize, generation: isize) {
    // A stale post must not clear a pending command on a newly created view.
    if generation != VISIBILITY_GENERATION.get() { return; }
    let Some(view) = VIEW.get() else { return };
    if PICKING.replace(true) {
        return;
    }
    let owner = STATE.with_borrow(|s| s.preferences);
    // The view can post before the user closes Settings. Do not open a modal
    // dialog or persist a change for an owner that is no longer visible.
    let visible = !owner.is_null() && unsafe { IsWindowVisible(owner) != 0 && IsIconic(owner) == 0 };
    let current = generation == VISIBILITY_GENERATION.get()
        && STATE.with_borrow(|s| s.color_dialog.is_null());
    if !current || !visible {
        PICKING.set(false);
        let _ = view.update(cx, |settings, window, cx| settings.discard_pending_command(window, cx));
        return;
    }
    if code == 3 && let Some(include) = REQUEST.with_borrow(|slot| {
        match slot.as_ref() {
            Some((g, SettingsCommand::Capture(include))) if *g == generation => Some(*include),
            _ => None,
        }
    }) {
        REQUEST.take();
        let result = apply_capture_setting(include);
        CAPTURE_PENDING.set(result.err().map(|_| include));
        PICKING.set(false);
        let _ = view.update(cx, |settings, window, cx| settings.sync_capture(capture_state(), true, window, cx));
        return;
    }
    #[cfg(test)]
    let fixture = command_fixture::installed();
    #[cfg(not(test))]
    let fixture = false;
    let result = if code == 3 {
        match REQUEST.take() {
            Some((g, SettingsCommand::Clear(folder, paths))) if g == generation && !fixture => {
                if folder_key() != (Some(folder.clone()), None) {
                    Err(CommandFailure::Changed)
                } else {
                    // Keep the command busy until completion. Waiting for a reader
                    // and verifying the entire confirmed snapshot are both off UI.
                    let state = settings::settings_dir();
                    let job = cx.background_executor().spawn(async move {
                        drafts::clear_selected(&state?, &folder, &paths).map(|_| ()).map_err(CommandFailure::from)
                    });
                    cx.spawn(async move |cx| {
                        let result = job.await;
                        PICKING.set(false);
                        if generation == VISIBILITY_GENERATION.get() {
                            let _ = view.update(cx, |settings, window, cx| settings.finish(snapshot(), result, window, cx));
                        }
                    }).detach();
                    return;
                }
            }
            Some((g, cmd @ SettingsCommand::Open(_))) if g == generation => {
                let result = gallery_command(owner, cmd);
                if result.is_ok() {
                    PICKING.set(false);
                    let _ = view.update(cx, |settings, window, cx| settings.discard_pending_command(window, cx));
                    return;
                }
                result
            }
            Some((g, cmd)) if g == generation => gallery_command(owner, cmd),
            _ => Err(CommandFailure::Dispatch),
        }
    } else { edit_folder(code).map_err(CommandFailure::from) };
    PICKING.set(false);

    let _ = view.update(cx, |settings, window, cx| {
        settings.finish(snapshot(), result, window, cx)
    });
}

fn gallery_command(owner: HWND, cmd: SettingsCommand) -> Result<(), CommandFailure> {
    use std::os::windows::ffi::OsStrExt;
    let folder = STATE.with_borrow(|s| s.draft_folder.clone()).ok_or(CommandFailure::Changed)?;
    #[cfg(test)]
    if command_fixture::installed() {
        use command_fixture::{BACKEND, Effect};
        return BACKEND.with_borrow_mut(|slot| {
            let backend = slot.as_mut().unwrap();
            match cmd {
                SettingsCommand::Clear(expected, paths) if expected == folder => {
                    let exact = paths == backend.tiles;
                    backend.effects.push(Effect::Clear(expected, paths));
                    if !exact { return Err(io::Error::other("unexpected fixture deletion payload")); }
                    backend.tiles.clear();
                    Ok(())
                }
                _ => {
                    backend.effects.push(Effect::Unexpected);
                    Err(io::Error::other("fixture blocked unexpected gallery effect"))
                }
            }
        }).map_err(CommandFailure::from);
    }
    let state = settings::settings_dir()?;
    match cmd {
        SettingsCommand::Open(path) => {
            open_result(drafts::with_original(&state, &folder, &path, |path| {
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                let ret = unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(owner, windows_sys::w!("open"), wide.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) } as isize;
                Ok(ret)
            }))
        }
        _ => Err(CommandFailure::Changed),
    }
}

fn pick_folder(owner: HWND, initial: Option<&std::path::Path>) -> io::Result<Option<std::path::PathBuf>> {
    #[cfg(test)]
    if command_fixture::installed() {
        use command_fixture::{BACKEND, Effect};
        BACKEND.with_borrow_mut(|slot| slot.as_mut().unwrap().effects.push(Effect::Choose(initial.map(std::path::Path::to_path_buf))));
        return Ok(None);
    }
    folder_picker::pick(owner, initial)
}

fn edit_folder(code: usize) -> io::Result<()> {
    let selected = match code {
        1 => {
            let (owner, initial) = STATE.with_borrow(|s| (s.preferences, s.draft_folder.clone()));
            if owner == null_mut() {
                return Err(io::Error::other("Settings HWND is missing"));
            }
            let Some(path) = pick_folder(owner, initial.as_deref())? else {
                return Ok(());
            };
            if !path.is_absolute() || !path.metadata()?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Expected an absolute directory",
                ));
            }
            Some(path)
        }
        2 => None,
        _ => return Ok(()),
    };
    #[cfg(test)]
    if command_fixture::installed() {
        use command_fixture::{BACKEND, Effect};
        BACKEND.with_borrow_mut(|slot| slot.as_mut().unwrap().effects.push(Effect::Unexpected));
        return Err(io::Error::other("fixture blocked folder persistence"));
    }
    settings::store_folder(selected.as_deref())?;
    STATE.with_borrow_mut(|s| {
        s.draft_folder = selected;
        s.draft_folder_read_error = None;
    });
    Ok(())
}
