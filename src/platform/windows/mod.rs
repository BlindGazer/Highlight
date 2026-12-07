mod paint;

use crate::core::{Drawing, Gesture, Point};
use std::{cell::RefCell, io, mem::zeroed, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{WM_MOUSEHOVER, WM_MOUSELEAVE},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const OPEN: i32 = 1;
const CLOSE: u32 = WM_APP + 1;
const PANEL: i32 = 44;
const TIP_WIDTH: i32 = 300;
const TIP_HEIGHT: i32 = 32;
const CLEAR: u32 = 0x00ff00ff;
const CLASS: *const u16 = w!("HighlightExperiment");

#[derive(Default)]
struct State {
    drawing: Drawing,
    active: bool,
    // Native windows are owned by the GUI thread and live through its message loop.
    input: HWND,
    marks: HWND,
    panel: HWND,
    tip: HWND,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn run() -> io::Result<()> {
    // SAFETY: All HWNDs and callbacks belong to this thread. Strings passed to Win32
    // are static nul-terminated UTF-16 pointers; stack structs live through each call.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            ..zeroed()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }

        let windows = Windows::create(instance)?;
        let _open = Hotkey::register(OPEN, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, b'H' as u32)
            .inspect_err(|_| {
                MessageBoxW(
                    null_mut(),
                    w!("Не удалось зарегистрировать Ctrl+Alt+H. Возможно, сочетание уже занято."),
                    w!("Highlight"),
                    MB_ICONERROR,
                );
            })?;
        eprintln!(
            "Ctrl+Alt+H: начать разметку. Левая кнопка: линия; правая: рамка. Esc: выйти из режима. Ctrl+C в этой консоли: завершить прототип."
        );
        let mut msg: MSG = zeroed();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(io::Error::last_os_error()),
                0 => return Ok(()),
                _ if msg.message == WM_HOTKEY && msg.wParam == OPEN as usize => windows.toggle(),
                _ if msg.hwnd == windows.input.0 && msg.message == CLOSE => windows.hide(),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

struct Hotkey(i32);

impl Hotkey {
    fn register(id: i32, modifiers: u32, key: u32) -> io::Result<Self> {
        // SAFETY: A null HWND registers a hotkey for the calling GUI thread.
        (unsafe { RegisterHotKey(null_mut(), id, modifiers, key) } != 0)
            .then(|| Self(id))
            .ok_or_else(io::Error::last_os_error)
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        // SAFETY: Drop runs on the thread that registered this identifier.
        unsafe { UnregisterHotKey(null_mut(), self.0) };
    }
}

struct OwnedWindow(HWND);

impl OwnedWindow {
    fn new(
        instance: HINSTANCE,
        style: u32,
        owner: HWND,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> io::Result<Self> {
        // SAFETY: The class was registered on this thread; no borrowed creation data is passed.
        let hwnd = unsafe {
            CreateWindowExW(
                style,
                CLASS,
                w!("Highlight"),
                WS_POPUP,
                x,
                y,
                width,
                height,
                owner,
                null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(hwnd))
        }
    }
}

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        // SAFETY: This window is still owned by the calling thread.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Windows {
    // Drop owned popups before their owner, which would otherwise destroy them.
    tip: OwnedWindow,
    panel: OwnedWindow,
    marks: OwnedWindow,
    input: OwnedWindow,
}

impl Windows {
    fn create(instance: HINSTANCE) -> io::Result<Self> {
        // SAFETY: Calls use live HWNDs, and both protected windows are still hidden.
        unsafe {
            let width = GetSystemMetrics(SM_CXSCREEN);
            let height = GetSystemMetrics(SM_CYSCREEN);
            let common = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
            let passive = common | WS_EX_NOACTIVATE;
            let input = OwnedWindow::new(instance, common, null_mut(), 0, 0, width, height)?;
            let marks = OwnedWindow::new(
                instance,
                passive | WS_EX_TRANSPARENT,
                input.0,
                0,
                0,
                width,
                height,
            )?;
            let panel = OwnedWindow::new(
                instance,
                passive,
                input.0,
                width / 2 - PANEL / 2,
                20,
                PANEL,
                PANEL,
            )?;
            let tip = OwnedWindow::new(
                instance,
                passive | WS_EX_TRANSPARENT,
                panel.0,
                width / 2 - TIP_WIDTH / 2,
                68,
                TIP_WIDTH,
                TIP_HEIGHT,
            )?;
            for (hwnd, key, alpha, mode) in [
                (input.0, 0, 92, LWA_ALPHA),
                (marks.0, CLEAR, 255, LWA_COLORKEY),
                (panel.0, 0, 255, LWA_ALPHA),
                (tip.0, 0, 255, LWA_ALPHA),
            ] {
                if SetLayeredWindowAttributes(hwnd, key, alpha, mode) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for hwnd in [input.0, panel.0, tip.0] {
                let mut affinity = 0;
                if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0
                    || GetWindowDisplayAffinity(hwnd, &mut affinity) == 0
                    || affinity != WDA_EXCLUDEFROMCAPTURE
                {
                    return Err(io::Error::other(
                        "Не удалось исключить слой Highlight из захвата",
                    ));
                }
            }
            STATE.with_borrow_mut(|state| {
                state.input = input.0;
                state.marks = marks.0;
                state.panel = panel.0;
                state.tip = tip.0;
            });
            Ok(Self {
                input,
                marks,
                panel,
                tip,
            })
        }
    }

    fn toggle(&self) {
        if STATE.with_borrow(|state| state.active) {
            self.hide();
            return;
        }
        STATE.with_borrow_mut(|state| state.active = true);
        for (hwnd, layer) in [
            (self.input.0, "вуаль"),
            (self.marks.0, "разметка"),
            (self.panel.0, "кнопка"),
        ] {
            // SAFETY: All HWNDs are live; their callbacks may run, with no State borrow held.
            let shown = unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            if shown == 0 {
                eprintln!(
                    "Не удалось показать слой «{layer}»: {}",
                    io::Error::last_os_error()
                );
                self.hide();
                return;
            }
        }
        // SAFETY: input is live. Failure leaves Ctrl+Alt+H available to exit.
        if unsafe { SetForegroundWindow(self.input.0) } == 0 {
            eprintln!(
                "Highlight не получил фокус. Щёлкните по вуали для выхода через Esc или нажмите Ctrl+Alt+H."
            );
        }
    }

    fn hide(&self) {
        STATE.with_borrow_mut(|state| {
            state.active = false;
            state.drawing = Drawing::default();
        });
        // SAFETY: All HWNDs are live. ReleaseCapture only releases this thread's capture.
        unsafe {
            ReleaseCapture();
            for hwnd in [self.tip.0, self.panel.0, self.marks.0, self.input.0] {
                ShowWindow(hwnd, SW_HIDE);
            }
            InvalidateRect(self.marks.0, std::ptr::null(), 0);
        }
    }
}

fn point(l: LPARAM) -> Point {
    Point {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let (input, marks, panel, tip, active) =
        STATE.with_borrow(|s| (s.input, s.marks, s.panel, s.tip, s.active));
    // SAFETY: Win32 supplies the parameters for a live window on this thread. No
    // RefCell borrow is held across calls that can dispatch further window messages.
    unsafe {
        match msg {
            WM_PAINT if hwnd == input || hwnd == marks || hwnd == panel || hwnd == tip => {
                paint::window(hwnd, input, marks, tip);
                0
            }
            WM_CLOSE if hwnd == input || hwnd == panel || hwnd == marks || hwnd == tip => {
                PostQuitMessage(0);
                0
            }
            WM_KEYDOWN if active && hwnd == input && w == VK_ESCAPE as usize => {
                PostMessageW(hwnd, CLOSE, 0, 0);
                0
            }
            WM_MOUSEMOVE if active && hwnd == panel => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_HOVER | TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 400,
                };
                TrackMouseEvent(&mut track);
                0
            }
            WM_MOUSELEAVE if hwnd == panel => {
                ShowWindow(tip, SW_HIDE);
                0
            }
            WM_MOUSEHOVER if active && hwnd == panel => {
                SetWindowPos(
                    tip,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                0
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN if active && hwnd == input => {
                let gesture = if msg == WM_LBUTTONDOWN {
                    Gesture::Stroke
                } else {
                    Gesture::Frame
                };
                let started = STATE.with_borrow_mut(|s| s.drawing.begin(gesture, point(l)));
                if started {
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        STATE.with_borrow_mut(|s| s.drawing.finish());
                    }
                    InvalidateRect(marks, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSEMOVE if active && hwnd == input => {
                if STATE.with_borrow_mut(|s| s.drawing.drag(point(l))) {
                    InvalidateRect(marks, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP | WM_RBUTTONUP if active && hwnd == input => {
                let gesture = if msg == WM_LBUTTONUP {
                    Gesture::Stroke
                } else {
                    Gesture::Frame
                };
                let released = STATE.with_borrow_mut(|s| s.drawing.release(gesture, point(l)));
                if let Some(changed) = released {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    if changed {
                        InvalidateRect(marks, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_CAPTURECHANGED | WM_CANCELMODE if hwnd == input => {
                STATE.with_borrow_mut(|s| s.drawing.finish());
                if msg == WM_CANCELMODE {
                    DefWindowProcW(hwnd, msg, w, l)
                } else {
                    0
                }
            }
            WM_LBUTTONDOWN if active && hwnd == panel => {
                SetCapture(hwnd);
                0
            }
            WM_LBUTTONUP if active && hwnd == panel => {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                    let Point { x, y } = point(l);
                    if (0..PANEL).contains(&x) && (0..PANEL).contains(&y) {
                        launch_capture(hwnd);
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

unsafe fn launch_capture(hwnd: HWND) {
    // SAFETY: hwnd is the live button window; the URI is static and has no callback
    // or auto-save option. This probes shell activation, not successful capture.
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            w!("ms-screenclip://capture/image?rectangle&api-version=1.2&user-agent=Highlight"),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        eprintln!(
            "Не удалось открыть «Ножницы» через ms-screenclip: код {}",
            result as isize
        );
    }
}
