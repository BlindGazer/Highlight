//! Camera workflow. A chosen path commits the single frame taken before any dialog.
use std::{
    fs::{self, File, OpenOptions}, io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FileIdInfo,
    GetFileInformationByHandleEx, MoveFileExW,
};

use super::paint::Frame;

#[derive(Debug)]
pub(super) enum Failure {
    Capture(io::Error),
    Dialog(io::Error),
    Save(io::Error),
    Remember(io::Error),
}

pub(super) struct Destination {
    path: PathBuf,
    confirmed: Option<ExistingFile>,
}

impl Destination {
    pub(super) fn new(path: PathBuf, confirmed: Option<ExistingFile>) -> Self {
        Self { path, confirmed }
    }
}

pub(super) struct ExistingFile {
    // Keep the confirmed object open so its ID cannot be reused while saving.
    _file: File,
    id: (u64, [u8; 16]),
}

impl ExistingFile {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        use std::os::windows::fs::MetadataExt;
        let file = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Выберите обычный файл PNG"));
        }
        let mut info = FILE_ID_INFO::default();
        // SAFETY: the handle stays alive and info is writable for the full structure size.
        if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(), size_of::<FILE_ID_INFO>() as u32) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { _file: file, id: (info.VolumeSerialNumber, info.FileId.Identifier) })
    }
}

pub(super) fn save(
    capture: impl FnOnce() -> io::Result<Frame>,
    retire_source: impl FnOnce() -> io::Result<bool>,
    choose_path: impl FnOnce() -> io::Result<Option<Destination>>,
    write_image: impl FnOnce(&Destination, &Frame) -> io::Result<()>,
    remember_folder: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), Failure> {
    let frame = capture();
    // In diagnostic mode the initiating menu belongs in the frame. Retire it
    // only after the capture attempt, even when the attempt failed.
    let retired = retire_source();
    let frame = frame.map_err(Failure::Capture)?;
    if !retired.map_err(Failure::Dialog)? { return Ok(()); }
    let Some(destination) = choose_path().map_err(Failure::Dialog)? else { return Ok(()) };
    let path = &destination.path;
    let folder = path.parent().filter(|_| path.is_absolute()).ok_or_else(|| {
        Failure::Save(io::Error::new(io::ErrorKind::InvalidInput, "Ожидался абсолютный путь снимка"))
    })?;
    write_image(&destination, &frame).map_err(Failure::Save)?;
    remember_folder(folder).map_err(Failure::Remember)
}

pub(super) fn write_png(destination: &Destination, frame: &Frame) -> io::Result<()> {
    let path = &destination.path;
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        || path.file_name().is_some_and(|name| name.to_string_lossy().contains(':'))
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Выберите обычный файл PNG"));
    }
    super::settings::stage_file(path, "highlight-screenshot", |target| {
        if let Some(confirmed) = &destination.confirmed {
            if ExistingFile::open(target)?.id == confirmed.id { return Ok(()); }
        } else if matches!(fs::symlink_metadata(target), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            return Ok(());
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "Файл назначения изменился; выберите имя снова"))
    }, |file| super::png_frame::encode(file, frame.width, frame.height, &frame.pixels), |from, to| {
        if destination.confirmed.is_some() { fs::rename(from, to) } else { move_new(from, to) }
    })
}

pub(super) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    // Paths share a parent by construction. Canonicalizing that existing folder
    // also gives the extended-length Windows spelling, including for UNC paths.
    let dir = fs::canonicalize(to.parent().ok_or_else(|| io::Error::other("Нет папки снимка"))?)?;
    let name = |path: &Path| -> io::Result<Vec<u16>> {
        let leaf = path.file_name().ok_or_else(|| io::Error::other("Нет имени файла"))?;
        let mut wide: Vec<_> = dir.join(leaf).as_os_str().encode_wide().collect();
        if wide.contains(&0) { return Err(io::Error::new(io::ErrorKind::InvalidInput, "Недопустимое имя файла")); }
        wide.push(0);
        Ok(wide)
    };
    let (from, to) = (name(from)?, name(to)?);
    // SAFETY: both paths are NUL-terminated. Omitting REPLACE_EXISTING makes
    // creation safe even if another process publishes the same name just now.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn fails_at_each_boundary_without_retry_or_false_success() {
        for failed in ["capture", "dialog", "write", "remember", "none"] {
            let called = RefCell::new(Vec::new());
            let step = |name| {
                called.borrow_mut().push(name);
                if name == failed { Err(io::Error::other(name)) } else { Ok(()) }
            };
            let result = save(
                || { step("capture")?; Ok(Frame { width: 1, height: 1, pixels: vec![0x123456] }) },
                || Ok(true),
                || { step("dialog")?; Ok(Some(Destination::new(r"C:\A\screenshot.png".into(), None))) },
                |_, _| step("write"),
                |_| step("remember"),
            );
            let (stage, expected_calls) = match result {
                Err(Failure::Capture(_)) => ("capture", 1),
                Err(Failure::Dialog(_)) => ("dialog", 2),
                Err(Failure::Save(_)) => ("write", 3),
                Err(Failure::Remember(_)) => ("remember", 4),
                Ok(()) => ("none", 4),
            };
            assert_eq!(stage, failed);
            assert_eq!(*called.borrow(), ["capture", "dialog", "write", "remember"][..expected_calls]);
        }
    }

    #[test]
    fn writes_original_frame_and_remembers_only_success() {
        let remembered = RefCell::new(PathBuf::from(r"C:\A"));
        for (path, fail_write, expected) in [
            (None, false, r"C:\A"),
            (Some(r"C:\C\screenshot.png"), true, r"C:\A"),
            (Some(r"C:\D\screenshot.png"), false, r"C:\D"),
        ] {
            let original = [0x102030, 0x44cd21, 0x007700, 0xffffff];
            let scene = Cell::new(original);
            let mut written = Vec::new();
            let result = save(
                || Ok(Frame { width: 2, height: 2, pixels: scene.get().to_vec() }),
                || Ok(true),
                || {
                    assert_eq!(scene.replace([0; 4]), original);
                    Ok(path.map(|p| Destination::new(p.into(), None)))
                },
                |chosen, frame| {
                    assert_eq!(chosen.path.as_path(), Path::new(path.unwrap()));
                    if fail_write {
                        return Err(io::Error::other("write failed"));
                    }
                    super::super::png_frame::encode(&mut written, frame.width, frame.height, &frame.pixels)
                },
                |folder| { remembered.replace(folder.into()); Ok(()) },
            );
            assert_eq!(remembered.borrow().as_path(), Path::new(expected));
            if path.is_some() && !fail_write {
                super::super::png_frame::assert_frame(&written, 2, 2, &original);
            } else {
                assert!(written.is_empty());
            }
            assert!(if fail_write { matches!(result, Err(Failure::Save(_))) } else { result.is_ok() });
        }
    }

    #[test]
    fn captures_the_open_menu_then_retires_it_before_the_dialog() {
        let menu = Cell::new(true);
        for capture_fails in [false, true] {
            menu.set(true);
            let result = save(
                || {
                    assert!(menu.get(), "diagnostic capture lost the initiating menu");
                    if capture_fails { return Err(io::Error::other("capture unavailable")); }
                    Ok(Frame { width: 1, height: 1, pixels: vec![0] })
                },
                || { assert!(menu.replace(false)); Ok(true) },
                || { assert!(!capture_fails && !menu.get()); Ok(None) },
                |_, _| panic!("a canceled dialog must not write"),
                |_| panic!("a canceled dialog must not remember a folder"),
            );
            assert!(!menu.get());
            assert_eq!(matches!(result, Err(Failure::Capture(_))), capture_fails);
        }
    }
}
