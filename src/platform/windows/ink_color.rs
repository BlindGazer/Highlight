use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    },
    core::w,
};

/// Read the Windows app preference, not the desktop background or system chrome.
/// Missing or invalid data is not a theme change; keep the last known value.
pub(super) fn apps_use_light_theme() -> Option<bool> {
    let mut value = 0_u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: The paths are static UTF-16 and the output storage is a live DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    if status != ERROR_SUCCESS || bytes as usize != size_of::<u32>() {
        return None;
    }
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
