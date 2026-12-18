//! Temporarily cloak selected windows on the owning GUI thread for a synchronous read.
use std::io;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindowVisible},
};

const DWMWA_CLOAK: u32 = 13;
const DWMWA_CLOAKED: u32 = 14;
const DWM_CLOAKED_APP: u32 = 1;

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut std::ffi::c_void, size: u32) -> i32;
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

pub(super) fn cloak(hwnd: HWND, enable: bool) -> io::Result<()> {
    // SAFETY: The value is a Win32 BOOL and is live for the call.
    hr(unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &u32::from(enable), 4) })
}

pub(super) fn flags(hwnd: HWND) -> io::Result<u32> {
    let mut value = 0_u32;
    // SAFETY: The output storage is a DWORD and is live for the call.
    hr(unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut value).cast(), 4) })?;
    Ok(value)
}

#[cfg(test)]
pub(super) fn frame_bounds(hwnd: HWND, bounds: &mut windows_sys::Win32::Foundation::RECT) -> bool {
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    let bytes = std::mem::size_of_val(bounds) as u32;
    // SAFETY: This attribute writes one RECT, exclusively borrowed for the call.
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut *bounds).cast(), bytes) == 0 }
}

pub(super) fn flush() -> io::Result<()> {
    // SAFETY: DwmFlush takes no pointers or handles.
    hr(unsafe { DwmFlush() })
}

pub(super) trait CloakOps {
    fn owned(&self, hwnd: HWND) -> bool;
    fn visible(&self, hwnd: HWND) -> bool;
    fn cloak_flags(&self, hwnd: HWND) -> io::Result<u32>;
    fn cloaked(&self, hwnd: HWND) -> io::Result<bool> {
        self.cloak_flags(hwnd).map(|flags| flags != 0)
    }
    fn set(&self, hwnd: HWND, enabled: bool) -> io::Result<()>;
    fn flush(&self) -> io::Result<()>;
}

pub(super) struct Dwm;
impl CloakOps for Dwm {
    fn owned(&self, hwnd: HWND) -> bool {
        // SAFETY: These queries do not dereference hwnd or write a process ID.
        unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) == GetCurrentThreadId() }
    }

    fn visible(&self, hwnd: HWND) -> bool {
        // SAFETY: The caller supplies a window of this thread.
        unsafe { IsWindowVisible(hwnd) != 0 }
    }

    fn cloak_flags(&self, hwnd: HWND) -> io::Result<u32> {
        flags(hwnd)
    }

    fn set(&self, hwnd: HWND, enabled: bool) -> io::Result<()> {
        cloak(hwnd, enabled)
    }

    fn flush(&self) -> io::Result<()> {
        flush()
    }
}

struct Restore<'a, O: CloakOps> {
    ops: &'a O,
    changed: Vec<HWND>,
}

impl<O: CloakOps> Restore<'_, O> {
    fn finish(&mut self) -> io::Result<()> {
        let mut failure = None;
        let mut requested = Vec::with_capacity(self.changed.len());
        let mut index = self.changed.len();
        while index > 0 {
            index -= 1;
            // Validate again before writing in case a window went away during the read.
            let hwnd = self.changed[index];
            if !self.ops.owned(hwnd) {
                self.changed.remove(index);
                failure.get_or_insert_with(|| io::Error::other("Окно изменилось при восстановлении"));
            } else if let Err(error) = self.ops.set(hwnd, false) {
                failure.get_or_insert(error);
            } else {
                requested.push(hwnd);
            }
        }
        if let Err(error) = self.ops.flush() {
            return Err(failure.unwrap_or(error));
        }
        self.changed.retain(|&hwnd| {
            if !requested.contains(&hwnd) {
                return true;
            }
            if !self.ops.owned(hwnd) {
                failure.get_or_insert_with(|| io::Error::other("Окно изменилось при восстановлении"));
                return false;
            }
            match self.ops.cloak_flags(hwnd) {
                // Shell/owner visibility is not ours to restore.
                Ok(flags) if flags & DWM_CLOAKED_APP == 0 => false,
                Ok(_) => {
                    failure.get_or_insert_with(|| io::Error::other("Highlight не снял временное скрытие окна"));
                    true
                }
                Err(error) => {
                    failure.get_or_insert(error);
                    true
                }
            }
        });
        failure.map_or(Ok(()), Err)
    }
}

impl<O: CloakOps> Drop for Restore<'_, O> {
    fn drop(&mut self) {
        if !self.changed.is_empty() {
            let _ = self.finish();
        }
    }
}

fn check_required_layers(ops: &impl CloakOps, required: &[HWND]) -> io::Result<()> {
    for &hwnd in required {
        if hwnd.is_null() || !ops.owned(hwnd) || !ops.visible(hwnd) || ops.cloaked(hwnd)? {
            return Err(io::Error::other("Обязательный слой недоступен для захвата"));
        }
    }
    Ok(())
}

pub(super) fn temporarily_cloak<T>(ops: &impl CloakOps, layers: &[HWND], required: &[HWND], read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    check_required_layers(ops, required)?;
    // Snapshot before changing any owner; its children can inherit cloak state.
    let mut visible = Vec::new();
    for &hwnd in layers {
        if hwnd.is_null() || visible.contains(&hwnd) {
            continue;
        }
        if !ops.owned(hwnd) {
            return Err(io::Error::other("Недействительное или чужое окно"));
        }
        if required.contains(&hwnd) {
            return Err(io::Error::other("Обязательный слой нельзя скрывать"));
        }
        if ops.visible(hwnd) && !ops.cloaked(hwnd)? {
            visible.push(hwnd);
        }
    }
    let mut restore = Restore { ops, changed: Vec::with_capacity(visible.len()) };
    let result = (|| {
        for &hwnd in &visible {
            ops.set(hwnd, true)?;
            restore.changed.push(hwnd);
        }
        ops.flush()?;
        for &hwnd in &visible {
            if !ops.cloaked(hwnd)? {
                return Err(io::Error::other("Слой всё ещё видим"));
            }
        }
        // Cloaking an owner can also cloak a required layer that we never wrote to.
        check_required_layers(ops, required)?;
        read()
    })();
    restore.finish()?;
    result
}

/// `read` must not pump messages or create/destroy windows.
/// A failed restore is reported instead of giving the caller a usable result.
pub(super) fn with_cloaked_windows<T>(
    layers: &[HWND],
    required: &[HWND],
    read: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    temporarily_cloak(&Dwm, layers, required, read)
}

#[cfg(test)]
#[path = "window_cloak_test.rs"]
mod tests;
