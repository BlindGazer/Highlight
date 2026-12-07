//! System folder picker on the application's GUI thread.
use std::{
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    Win32::{Foundation::HWND, System::Com::*, UI::Shell::*},
    core::{HRESULT, PCWSTR, w},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) fn pick(
    owner: windows_sys::Win32::Foundation::HWND,
    initial: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    // SAFETY: the GUI thread enters STA before creating its modal dialog. The COM
    // interfaces are dropped before the apartment; no process-global shell state is changed.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apt = Apartment;
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dlg.SetOptions(
            dlg.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_DONTADDTORECENT,
        )?;
        dlg.SetTitle(w!("Папка черновиков"))?;
        if let Some(path) = initial {
            let text: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(text.as_ptr()), None)
            {
                let _ = dlg.SetFolder(&item);
            }
        }
        if let Err(err) = dlg.Show(Some(HWND(owner))) {
            if err.code() == HRESULT(0x800704c7u32 as i32) {
                return Ok(None);
            }
            return Err(err.into());
        }
        let text = dlg.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let result = PathBuf::from(std::ffi::OsString::from_wide(text.as_wide()));
        CoTaskMemFree(Some(text.0.cast()));
        Ok(Some(result))
    }
}
