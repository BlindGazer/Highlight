use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) const MIN: u8 = 0;
pub(super) const MAX: u8 = 60;
pub(super) const DEFAULT: u8 = 14;
const FILE_NAME: &str = "dimming.txt";
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn load() -> io::Result<u8> {
    load_from(&settings_dir()?)
}

pub(super) fn save(percent: u8) -> io::Result<()> {
    save_to(&settings_dir()?, percent)
}

#[cfg(test)]
thread_local! {pub(super) static TEST_DIR:std::cell::RefCell<Option<PathBuf>>=const {std::cell::RefCell::new(None)};}
pub(super) fn settings_dir() -> io::Result<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = TEST_DIR.with_borrow(Clone::clone) {
        return Ok(dir);
    }
    let exe = env::current_exe().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Не удалось определить путь к Highlight: {error}"),
        )
    })?;
    let dir = exe
        .parent()
        .ok_or_else(|| io::Error::other(format!("Нет каталога для EXE {}", exe.display())))?;
    Ok(dir.join("settings"))
}

fn path_error(operation: &str, path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{operation} «{}»: {error}", path.display()),
    )
}

fn reject_reparse(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "Точка повторной обработки недопустима для настроек: «{}»",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn check_file(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    reject_reparse(path, metadata)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Ожидался обычный файл настроек: «{}»", path.display()),
        ));
    }
    Ok(())
}

fn open_settings_dir(path: &Path) -> io::Result<File> {
    // Inspect the entry itself and keep a read handle open without delete sharing.
    let dir = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(|error| path_error("Не удалось открыть каталог настроек", path, error))?;
    let metadata = dir
        .metadata()
        .map_err(|error| path_error("Не удалось проверить каталог настроек", path, error))?;
    reject_reparse(path, &metadata)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("Ожидался каталог настроек: «{}»", path.display()),
        ));
    }
    Ok(dir)
}

fn load_from(dir: &Path) -> io::Result<u8> {
    let _dir = match open_settings_dir(dir) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(DEFAULT),
        Err(error) => return Err(error),
    };
    let path = dir.join(FILE_NAME);
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(DEFAULT),
        Err(error) => return Err(path_error("Не удалось открыть настройки", &path, error)),
    };
    let metadata = file
        .metadata()
        .map_err(|error| path_error("Не удалось проверить файл настроек", &path, error))?;
    check_file(&path, &metadata)?;
    // Two digits and an optional CRLF fit in four bytes; any fifth byte is invalid.
    let mut bytes = Vec::with_capacity(5);
    file.take(5)
        .read_to_end(&mut bytes)
        .map_err(|error| path_error("Не удалось прочитать настройки", &path, error))?;
    parse_percent(&bytes).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "В «{}» ожидался целый процент от {MIN} до {MAX}",
                path.display()
            ),
        )
    })
}

fn parse_percent(bytes: &[u8]) -> Option<u8> {
    let digits = bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes);
    if !(1..=2).contains(&digits.len()) || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let percent = digits
        .iter()
        .fold(0, |acc, &digit| acc * 10 + (digit - b'0'));
    (MIN..=MAX).contains(&percent).then_some(percent)
}

fn save_to(dir: &Path, percent: u8) -> io::Result<()> {
    if !(MIN..=MAX).contains(&percent) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Процент затемнения {percent} вне диапазона {MIN}–{MAX}"),
        ));
    }
    replace_setting(dir, FILE_NAME, format!("{percent}\n").as_bytes())
}
pub(super) fn store_folder(folder: Option<&Path>) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let state = settings_dir()?;
    let _pins = folder.map(|path| super::drafts::pin_destination(&state, path)).transpose()?;
    let bytes: Vec<u8> = folder
        .into_iter()
        .flat_map(|p| p.as_os_str().encode_wide())
        .flat_map(u16::to_le_bytes)
        .collect();
    replace_setting(&state, "draft-folder.bin", &bytes)
}
pub(super) fn load_folder() -> io::Result<Option<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    let dir = settings_dir()?;
    let _guard = match open_settings_dir(&dir) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let path = dir.join("draft-folder.bin");
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    check_file(&path, &f.metadata()?)?;
    let mut bytes = Vec::new();
    f.take(65537).read_to_end(&mut bytes)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.len() > 65536 || bytes.len() % 2 != 0 {
        return Err(io::Error::other("Повреждён путь папки черновиков"));
    }
    let words: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let path = PathBuf::from(std::ffi::OsString::from_wide(&words));
    if !path.is_absolute() || words.contains(&0) {
        return Err(io::Error::other("Недопустимый путь папки черновиков"));
    }
    Ok(Some(path))
}
fn replace_setting(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    match fs::create_dir(dir) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => {
            return Err(path_error(
                "Не удалось создать каталог настроек",
                dir,
                error,
            ));
        }
    }
    let _dir = open_settings_dir(dir)?;
    let path = dir.join(name);
    check_destination(&path)?;

    let (temp_path, mut temp) = create_temp(dir)?;
    let written = (|| -> io::Result<()> {
        temp.write_all(bytes)?;
        temp.sync_all()
    })();
    drop(temp);
    let result = written
        .map_err(|error| {
            path_error(
                "Не удалось записать временный файл настроек",
                &temp_path,
                error,
            )
        })
        .and_then(|()| {
            check_destination(&path)?;
            // Same directory/volume: replace with a single rename. Never remove the old file first.
            fs::rename(&temp_path, &path)
                .map_err(|error| path_error("Не удалось заменить файл настроек", &path, error))
        });
    if let Err(error) = result {
        match fs::remove_file(&temp_path) {
            Ok(()) => (),
            Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => (),
            Err(cleanup) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "{error}; {}",
                        path_error(
                            "не удалось убрать временный файл настроек",
                            &temp_path,
                            cleanup
                        )
                    ),
                ));
            }
        }
        return Err(error);
    }
    Ok(())
}

fn check_destination(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => check_file(path, &metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(path_error(
            "Не удалось проверить файл настроек",
            path,
            error,
        )),
    }
}

fn create_temp(dir: &Path) -> io::Result<(PathBuf, File)> {
    for _ in 0..128 {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".dimming-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => {
                return Err(path_error(
                    "Не удалось создать временный файл настроек",
                    &path,
                    error,
                ));
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "Нет свободного имени для временного файла настроек в «{}»",
            dir.display()
        ),
    ))
}

pub(super) fn opacity(percent: u8) -> u8 {
    // The veil is a passive window; a separate input window receives the gesture at zero.
    (u16::from(percent) * 255 / 100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestRoot(PathBuf);

    impl TestRoot {
        fn new() -> Self {
            loop {
                let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
                let path =
                    env::temp_dir().join(format!("highlight settings {}-{id}", std::process::id()));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => {
                        panic!("cannot create test directory {}: {error}", path.display())
                    }
                }
            }
        }

        fn settings(&self) -> PathBuf {
            self.0.join("settings")
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_directory_or_file_loads_default_without_writing() {
        let root = TestRoot::new();
        let dir = root.settings();
        assert_eq!(load_from(&dir).unwrap(), DEFAULT);
        assert!(!dir.exists());
        fs::create_dir(&dir).unwrap();
        assert_eq!(load_from(&dir).unwrap(), DEFAULT);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn writes_boundaries_and_replaces_the_previous_file() {
        let root = TestRoot::new();
        let dir = root.settings();
        for percent in [MAX, MIN, DEFAULT] {
            save_to(&dir, percent).unwrap();
            assert_eq!(load_from(&dir).unwrap(), percent);
            assert_eq!(
                fs::read_to_string(dir.join(FILE_NAME)).unwrap(),
                format!("{percent}\n")
            );
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        }
    }

    #[test]
    fn rejects_corruption_and_out_of_range_save() {
        let root = TestRoot::new();
        let dir = root.settings();
        assert_eq!(
            save_to(&dir, MAX + 1).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!dir.exists());
        fs::create_dir(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        for bytes in [
            &b""[..],
            b"61",
            b"-1",
            b"+1",
            b"14\n0",
            b"\xff",
            b"60\r\n\n",
        ] {
            fs::write(&path, bytes).unwrap();
            assert_eq!(
                load_from(&dir).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::write(&path, b"60\r\n").unwrap();
        assert_eq!(load_from(&dir).unwrap(), MAX);
    }

    #[test]
    fn failed_replace_preserves_old_data_and_only_cleans_own_temp() {
        let root = TestRoot::new();
        let dir = root.settings();
        save_to(&dir, DEFAULT).unwrap();
        let foreign = dir.join(".dimming-foreign.tmp");
        fs::write(&foreign, b"not ours").unwrap();
        // Deny delete sharing on the destination so Windows cannot replace it.
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.join(FILE_NAME))
            .unwrap();
        let error = save_to(&dir, MAX).unwrap_err();
        assert!(
            error.to_string().contains("заменить файл настроек"),
            "{error}"
        );
        assert_eq!(load_from(&dir).unwrap(), DEFAULT);
        assert_eq!(fs::read(&foreign).unwrap(), b"not ours");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        drop(locked);
    }

    #[test]
    fn wrong_entry_types_are_errors_not_defaults() {
        let root = TestRoot::new();
        let dir = root.settings();
        fs::write(&dir, b"not a directory").unwrap();
        assert_eq!(
            load_from(&dir).unwrap_err().kind(),
            io::ErrorKind::NotADirectory
        );
        fs::remove_file(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        fs::create_dir_all(&path).unwrap();
        assert_eq!(
            load_from(&dir).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            save_to(&dir, MAX).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(path.is_dir());
    }
}
