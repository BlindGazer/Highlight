//! Native folder and save dialogs on the application's GUI thread.
use std::{
    cell::RefCell,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{Foundation::HWND, System::Com::*, UI::Shell::*},
    core::{HRESULT, PCWSTR, Ref, implement, w},
};

use super::screenshot::{Destination, ExistingFile};

struct Apartment;
impl Apartment {
    fn enter() -> io::Result<Self> {
        // SAFETY: a successful initialization is balanced by Drop on this GUI thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}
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
        let _apt = Apartment::enter()?;
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dlg.SetOptions(
            dlg.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_DONTADDTORECENT,
        )?;
        dlg.SetTitle(w!("Папка черновиков"))?;
        set_initial_folder(&dlg, initial);
        show(&dlg, owner)
    }
}

pub(super) fn pick_screenshot_path(
    owner: windows_sys::Win32::Foundation::HWND,
    initial: Option<&Path>,
    suggested_name: &str,
) -> io::Result<Option<Destination>> {
    // SAFETY: the desktop GUI thread owns owner and its STA. The immutable
    // null-terminated strings remain valid for all dialog calls.
    unsafe {
        let _apt = Apartment::enter()?;
        let dlg: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dlg.SetOptions(dlg.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST
            | FOS_OVERWRITEPROMPT | FOS_DONTADDTORECENT | FOS_STRICTFILETYPES | FOS_NOTESTFILECREATE)?;
        // Isolate the Shell's visited-folder history from the draft picker.
        dlg.SetClientGuid(&windows::core::GUID::from_u128(0xb3748857_35f6_4b92_b5f6_948fab71895e))?;
        dlg.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: w!("PNG (*.png)"), pszSpec: w!("*.png") }])?;
        dlg.SetDefaultExtension(w!("png"))?;
        let name: Vec<_> = suggested_name.encode_utf16().chain([0]).collect();
        dlg.SetFileName(PCWSTR(name.as_ptr()))?;
        set_initial_folder(&dlg, initial.filter(|dir| dir.is_dir()));
        let overwrite = Rc::new(RefCell::new(None));
        let events: IFileDialogEvents = SaveEvents(overwrite.clone()).into();
        let cookie = dlg.Advise(&events)?;
        let result = show(&dlg, owner);
        dlg.Unadvise(cookie)?;
        Ok(result?.map(|path| {
            let confirmed = overwrite.take().filter(|(requested, _)| requested == &path).map(|(_, file)| file);
            Destination::new(path, confirmed)
        }))
    }
}

#[implement(IFileDialogEvents)]
struct SaveEvents(Rc<RefCell<Option<(PathBuf, ExistingFile)>>>);

#[allow(non_snake_case)]
impl IFileDialogEvents_Impl for SaveEvents_Impl {
    fn OnFileOk(&self, _: Ref<'_, IFileDialog>) -> windows::core::Result<()> { Ok(()) }
    fn OnFolderChanging(&self, _: Ref<'_, IFileDialog>, _: Ref<'_, IShellItem>) -> windows::core::Result<()> { Ok(()) }
    fn OnFolderChange(&self, _: Ref<'_, IFileDialog>) -> windows::core::Result<()> {
        self.0.take();
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<'_, IFileDialog>) -> windows::core::Result<()> { Ok(()) }
    fn OnShareViolation(&self, _: Ref<'_, IFileDialog>, _: Ref<'_, IShellItem>) -> windows::core::Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnTypeChange(&self, _: Ref<'_, IFileDialog>) -> windows::core::Result<()> { Ok(()) }
    fn OnOverwrite(&self, _: Ref<'_, IFileDialog>, item: Ref<'_, IShellItem>) -> windows::core::Result<FDE_OVERWRITE_RESPONSE> {
        let original = item.as_ref().and_then(|item| item_path(item).ok()).and_then(|path| {
            ExistingFile::open(&path).ok().map(|file| (path, file))
        });
        self.0.replace(original);
        // Windows still asks the user. The snapshot is only used if Show
        // succeeds and returns this path; it never approves replacement.
        Ok(FDEOR_DEFAULT)
    }
}

fn set_initial_folder(dlg: &IFileDialog, initial: Option<&Path>) {
    if let Some(path) = initial {
        let text: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: text is a live zero-terminated path for the synchronous calls.
        unsafe {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(text.as_ptr()), None) {
                let _ = dlg.SetFolder(&item);
            }
        }
    }
}

fn show(dlg: &IFileDialog, owner: windows_sys::Win32::Foundation::HWND) -> io::Result<Option<PathBuf>> {
    // SAFETY: the caller keeps the STA and GUI owner alive while Show pumps messages.
    unsafe {
        if let Err(err) = dlg.Show(Some(HWND(owner))) {
            if err.code() == HRESULT(0x800704c7u32 as i32) {
                return Ok(None);
            }
            return Err(err.into());
        }
        Ok(Some(item_path(&dlg.GetResult()?)?))
    }
}

fn item_path(item: &IShellItem) -> io::Result<PathBuf> {
    // SAFETY: the Shell supplies a NUL-terminated CoTaskMem allocation.
    unsafe {
        let text = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let result = PathBuf::from(std::ffi::OsString::from_wide(text.as_wide()));
        CoTaskMemFree(Some(text.0.cast()));
        Ok(result)
    }
}
