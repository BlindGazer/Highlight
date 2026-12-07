//! One compositor transaction per explicit pick. No bitmap of the desktop is allocated.
use std::io;
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::{GetPixel, HDC},
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindowVisible},
};
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut u32, size: u32) -> i32;
    fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const u32, size: u32) -> i32;
    fn DwmFlush() -> i32;
}
fn hr(code: i32) -> io::Result<()> {
    if code < 0 {
        Err(io::Error::other(format!("DWM: HRESULT {code:#010x}")))
    } else {
        Ok(())
    }
}
fn cloak(hwnd: HWND, enable: bool) -> io::Result<()> {
    hr(unsafe { DwmSetWindowAttribute(hwnd, 13, &u32::from(enable), 4) })
}
fn flags(hwnd: HWND) -> io::Result<u32> {
    let mut value = 0;
    hr(unsafe { DwmGetWindowAttribute(hwnd, 14, &mut value, 4) })?;
    Ok(value)
}
fn flush() -> io::Result<()> {
    hr(unsafe { DwmFlush() })
}
struct Restore(Vec<HWND>);
impl Restore {
    fn finish(&mut self) -> io::Result<()> {
        let mut error = None;
        self.0.retain(|&h| match cloak(h, false) {
            Ok(()) => false,
            Err(e) => {
                error = Some(e);
                true
            }
        });
        let frame = flush();
        error.map_or(frame, Err)
    }
}
impl Drop for Restore {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            let _ = self.finish();
        }
    }
}
fn sample_from(
    point: POINT,
    layers: &[HWND],
    read: impl FnOnce(POINT) -> io::Result<u32>,
) -> io::Result<u32> {
    // Keep only windows owned by this thread; null slots denote absent optional UI.
    // Snapshot before changing an owner, since children may inherit its cloak.
    let mut visible = vec![];
    for &h in layers {
        if h.is_null() || visible.contains(&h) {
            continue;
        }
        if unsafe { GetWindowThreadProcessId(h, std::ptr::null_mut()) }
            != unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
        {
            return Err(io::Error::other("Недействительное или чужое окно пипетки"));
        }
        if unsafe { IsWindowVisible(h) } != 0 && flags(h)? == 0 {
            visible.push(h);
        }
    }
    let mut restore = Restore(vec![]);
    let result = (|| {
        for &h in &visible {
            cloak(h, true)?;
            restore.0.push(h);
        }
        flush()?;
        for &h in &visible {
            if flags(h)? == 0 {
                return Err(io::Error::other("Слой всё ещё видим"));
            }
        }
        read(point)
    })();
    restore.finish()?;
    result
}
fn rgb(dc: HDC, x: i32, y: i32) -> io::Result<u32> {
    let bgr = unsafe { GetPixel(dc, x, y) };
    if bgr == u32::MAX {
        return Err(io::Error::other("Пиксель недоступен"));
    }
    Ok((bgr & 255) << 16 | bgr & 0xff00 | (bgr >> 16) & 255)
}
pub(super) fn sample(point: POINT, layers: &[HWND]) -> io::Result<u32> {
    sample_from(point, layers, read_one)
}
#[derive(Clone, Copy)]
struct Scene {
    dc: HDC,
    origin: POINT,
    layers: Option<(HWND, HWND)>,
}
thread_local! {static SCENE:std::cell::Cell<Option<Scene>>=const{std::cell::Cell::new(None)};}
fn read_one(p: POINT) -> io::Result<u32> {
    if let Some(s) = SCENE.get() {
        let x = p.x.checked_sub(s.origin.x).filter(|x| (0..3).contains(x));
        let x = x
            .filter(|_| p.y == s.origin.y)
            .ok_or_else(|| io::Error::other("За пределами тестовой сцены"))?;
        // Each row of the fixture is a composition with a different visible layer mask.
        let mut row = 0;
        if let Some((veil, marks)) = s.layers {
            if flags(veil)? == 0 {
                row += 1;
            }
            if flags(marks)? == 0 {
                row += 2;
            }
        }
        return rgb(s.dc, x, row);
    }
    #[cfg(test)]
    {
        Err(io::Error::other("Нет тестовой сцены"))
    }
    #[cfg(not(test))]
    {
        read_desktop(p)
    }
}
#[cfg(not(test))]
fn read_desktop(p: POINT) -> io::Result<u32> {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
    let dc = unsafe { GetDC(std::ptr::null_mut()) };
    if dc.is_null() {
        return Err(io::Error::last_os_error());
    }
    let value = rgb(dc, p.x, p.y);
    unsafe {
        ReleaseDC(std::ptr::null_mut(), dc);
    }
    value
}
pub(super) fn with_check_scene(
    origin: POINT,
    veil: HWND,
    marks: HWND,
    action: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if veil == marks
        || [veil, marks]
            .iter()
            .any(|&h| h.is_null() || unsafe { IsWindowVisible(h) } == 0)
        || flags(veil)? != 0
        || flags(marks)? != 0
    {
        return Err(io::Error::other("Требуются два видимых контрольных слоя"));
    }
    scene_scope(origin, Some((veil, marks)), || {
        let p = POINT {
            x: origin
                .x
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Координата сцены"))?,
            y: origin.y,
        };
        // Real sample transaction; deliberately leave one layer uncloaked each time.
        if sample(p, &[veil])? != 0xaa3311 || sample(p, &[marks])? != 0x3c4d5e {
            return Err(io::Error::other("Контроль пропущенного слоя не пройден"));
        }
        let marker = POINT {
            x: p.x
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Координата сцены"))?,
            y: p.y,
        };
        if sample(marker, &[])? != 0x485018
            || sample(marker, &[veil])? != 0x606020
            || sample(marker, &[marks])? != 0x604020
            || sample(marker, &[veil, marks])? != 0xc08040
        {
            return Err(io::Error::other("Неверный цвет под маркером"));
        }
        let outside = POINT { x: p.x, y: p.y ^ 1 };
        if sample(outside, &[veil, marks]).is_ok() {
            return Err(io::Error::other("Принята точка вне сцены"));
        }
        action()
    })
}
#[cfg(test)]
fn with_test_scene(origin: POINT, action: impl FnOnce()) {
    scene_scope(origin, None, || {
        action();
        Ok(())
    })
    .unwrap();
}
fn scene_scope(
    origin: POINT,
    layers: Option<(HWND, HWND)>,
    action: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    use windows_sys::Win32::Graphics::Gdi::*;
    // Construct a true-color DIB from our own bytes, not a screenshot/compatible screen bitmap.
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = 3;
    info.bmiHeader.biHeight = -4;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut bits = std::ptr::null_mut();
        let bm = CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bm.is_null() {
            let e = io::Error::last_os_error();
            DeleteDC(dc);
            return Err(e);
        }
        let old = SelectObject(dc, bm);
        if old.is_null() {
            let e = io::Error::last_os_error();
            DeleteObject(bm);
            DeleteDC(dc);
            return Err(e);
        }
        for row in 0..4 {
            for (x, mut pixel) in [0x123456u32, 0x789abc, 0xc08040].into_iter().enumerate() {
                if row & 1 != 0 {
                    pixel = (pixel & 0xfefefe) >> 1;
                }
                if row & 2 != 0 {
                    match x {
                        1 => pixel = 0xaa3311,
                        2 => pixel = ((pixel & 0xfcfcfc) >> 2) + 0x304010,
                        _ => (),
                    }
                }
                bits.cast::<u32>().add(row * 3 + x).write(pixel);
            }
        }
        struct Guard(HDC, HBITMAP, HGDIOBJ, Option<Scene>);
        impl Drop for Guard {
            fn drop(&mut self) {
                SCENE.set(self.3);
                unsafe {
                    SelectObject(self.0, self.2);
                    DeleteObject(self.1);
                    DeleteDC(self.0);
                }
            }
        }
        let _guard = Guard(
            dc,
            bm,
            old,
            SCENE.replace(Some(Scene { dc, origin, layers })),
        );
        action()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};
    #[test]
    fn cloak_visible_layers_restore_even_on_read_error() {
        unsafe {
            let mut windows = vec![];
            struct Owned(HWND);
            impl Drop for Owned {
                fn drop(&mut self) {
                    unsafe {
                        DestroyWindow(self.0);
                    }
                }
            }
            for i in 0..4 {
                let h = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                assert!(!h.is_null());
                windows.push(Owned(h));
                if i < 3 {
                    ShowWindow(h, SW_SHOWNOACTIVATE);
                }
            }
            let layers: Vec<_> = windows.iter().map(|w| w.0).collect();
            cloak(layers[2], true).unwrap();
            flush().unwrap();
            let p = POINT { x: 10, y: 20 };
            with_check_scene(p, layers[0], layers[1], || {
                for (x, expected) in [0x123456, 0x789abc, 0xc08040].into_iter().enumerate() {
                    assert_eq!(
                        sample(
                            POINT {
                                x: p.x + x as i32,
                                y: p.y
                            },
                            &layers
                        )?,
                        expected
                    );
                }
                Ok(())
            })
            .unwrap();
            with_test_scene(p, || {
                for (index, value) in [0x123456, 0x789abc, 0xc08040].into_iter().enumerate() {
                    let point = POINT {
                        x: 10 + index as i32,
                        y: 20,
                    }; // Synthetic composition: the neutral scene responds to actual DWM flags of our HWNDs.
                    let composed = |q: POINT| -> io::Result<u32> {
                        let mut color = read_one(q)?;
                        if flags(layers[0])? == 0 {
                            color = (color & 0xfefefe) >> 1;
                        }
                        if q.x != 10 && flags(layers[1])? == 0 {
                            color = if q.x == 11 {
                                0xaa3311
                            } else {
                                ((color & 0xfcfcfc) >> 2) + 0x304010
                            };
                        }
                        Ok(color)
                    };
                    let before = composed(point).unwrap();
                    assert_ne!(before, value);
                    let v = sample_from(point, &layers, composed).unwrap();
                    assert_eq!(v, value);
                    assert_eq!(composed(point).unwrap(), before);
                }
                assert!(sample(POINT { x: 9, y: 20 }, &layers).is_err());
            });
            assert!(sample(p, &layers).is_err());
            for &h in &layers[..2] {
                assert_eq!(flags(h).unwrap(), 0);
                assert_ne!(IsWindowVisible(h), 0);
            }
            assert_ne!(flags(layers[2]).unwrap(), 0);
            assert_eq!(IsWindowVisible(layers[3]), 0);
            cloak(layers[2], false).unwrap();
        }
    }
}
