#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(any(windows, test))]
pub mod core;
#[cfg(windows)]
#[path = "platform/windows/mod.rs"]
mod windows;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    // The portable distribution is a single executable, with no license sidecar.
    std::hint::black_box(include_bytes!("../LICENSE.md").as_slice());
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-document-pick"))
    {
        return match windows::check_document_pick() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(_) => std::process::ExitCode::FAILURE,
        };
    }
    let _instance = match first_instance(windows_sys::w!("Local\\Highlight.Desktop.Instance")) {
        Ok(Some(handle)) => handle,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(error) => { eprintln!("Highlight: {error}"); return std::process::ExitCode::FAILURE; }
    };
    match windows::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(windows)]
fn first_instance(name: *const u16) -> std::io::Result<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{Foundation::{ERROR_ALREADY_EXISTS, GetLastError}, System::Threading::CreateMutexW};
    // Create/open atomically; existence, not ownership, guards the GUI lifetime.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name) };
    if handle.is_null() { return Err(std::io::Error::last_os_error()); }
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let owned = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle) };
    Ok((!existing).then_some(owned))
}

#[cfg(all(test, windows))]
#[test]
fn instance_guard_blocks_duplicate_and_allows_restart() {
    let name: Vec<u16> = format!(r"Local\Highlight.Test.Instance.{}", std::process::id()).encode_utf16().chain(Some(0)).collect();
    let first = first_instance(name.as_ptr()).unwrap().unwrap();
    assert!(first_instance(name.as_ptr()).unwrap().is_none());
    drop(first);
    assert!(first_instance(name.as_ptr()).unwrap().is_some());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Эксперимент предназначен для Windows 11.");
}
