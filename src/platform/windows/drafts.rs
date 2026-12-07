//! Private per-user receipts name a draft and attest its NTFS object ID.
//! Never infer ownership from a BMP name, contents, or reusable file index.
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    time::{SystemTime, UNIX_EPOCH},
};

const REPARSE: u32 = 0x400;
const NO_FOLLOW: u32 = 0x00200000;
const DIRECTORY: u32 = 0x02000000;
const DELETE: u32 = 0x10000;
const NOT_FOUND: io::ErrorKind = io::ErrorKind::NotFound;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn DeviceIoControl(
        h: *mut c_void,
        code: u32,
        input: *const c_void,
        input_len: u32,
        output: *mut c_void,
        output_len: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn SetFileInformationByHandle(h: *mut c_void, class: i32, info: *const c_void, len: u32)
    -> i32;
}
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

// Front-walk absolute local paths; keep each directory open without delete sharing.
// Reject alternate streams, device/verbatim paths, and reparse points at every level.
fn pin(path: &Path, create: bool) -> io::Result<Vec<File>> {
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
    {
        return Err(invalid("Требуется абсолютная папка на локальном диске"));
    }
    let mut handles = vec![];
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part.as_os_str());
        match part {
            Component::Prefix(_) => continue,
            Component::RootDir => (),
            Component::Normal(name)
                if !name.to_string_lossy().contains(':')
                    && !name.to_string_lossy().ends_with(['.', ' ']) => {}
            _ => return Err(invalid("Неоднозначный путь к папке")),
        }
        let open = || {
            OpenOptions::new()
                .access_mode(0x80)
                .share_mode(3)
                .custom_flags(DIRECTORY | NO_FOLLOW)
                .open(&prefix)
        };
        let handle = match open() {
            Err(e) if create && e.kind() == NOT_FOUND => {
                match fs::create_dir(&prefix) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                    _ => (),
                }
                open()?
            }
            other => other?,
        };
        let md = handle.metadata()?;
        if !md.is_dir() || md.file_attributes() & REPARSE != 0 {
            return Err(invalid("Папка является ссылкой или не каталогом"));
        }
        handles.push(handle);
    }
    Ok(handles)
}

fn object_id(f: &File, create: bool) -> io::Result<[u8; 16]> {
    let mut output = [0u8; 64];
    let mut n = 0;
    // FSCTL_{CREATE_OR_GET,GET}_OBJECT_ID; Windows fills FILE_OBJECTID_BUFFER synchronously.
    let ok = unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            if create { 0x900c0 } else { 0x9009c },
            std::ptr::null(),
            0,
            output.as_mut_ptr().cast(),
            64,
            &mut n,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if n != 64 {
        return Err(invalid("Не удалось определить идентичность файла"));
    }
    Ok(output[..16].try_into().unwrap())
}
fn identity(f: &File, create: bool) -> io::Result<String> {
    // BY_HANDLE_FILE_INFORMATION consists of thirteen consecutive DWORDs.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(h: *mut c_void, info: *mut u32) -> i32;
    }
    let mut info = [0u32; 13];
    // The live handle pins this file while Windows returns its volume and MFT reference.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format!(
        "{}{:08x}{:08x}{:08x}",
        hex(&object_id(f, create)?),
        info[7],
        info[11],
        info[12]
    ))
}
// Hash the locked file in bounded chunks. CNG pseudo-handle BCRYPT_SHA256_ALG_HANDLE
// is available on Windows 11. All buffers live through each synchronous call.
fn digest(mut file: &File) -> io::Result<String> {
    use std::io::{Read, Seek};
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptCreateHash(
            alg: *mut c_void,
            h: *mut *mut c_void,
            obj: *mut u8,
            obj_len: u32,
            key: *const u8,
            key_len: u32,
            flags: u32,
        ) -> i32;
        fn BCryptHashData(h: *mut c_void, bytes: *const u8, n: u32, flags: u32) -> i32;
        fn BCryptFinishHash(h: *mut c_void, bytes: *mut u8, n: u32, flags: u32) -> i32;
        fn BCryptDestroyHash(h: *mut c_void) -> i32;
    }
    fn check(s: i32) -> io::Result<()> {
        if s < 0 {
            Err(io::Error::other(format!("SHA-256: {s:#x}")))
        } else {
            Ok(())
        }
    }
    struct Hash(*mut c_void);
    impl Drop for Hash {
        fn drop(&mut self) {
            unsafe {
                BCryptDestroyHash(self.0);
            }
        }
    }
    file.rewind()?;
    let mut h = std::ptr::null_mut();
    check(unsafe {
        BCryptCreateHash(
            0x41usize as *mut c_void,
            &mut h,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            0,
            0,
        )
    })?;
    let hash = Hash(h);
    let mut block = [0u8; 32768];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        check(unsafe { BCryptHashData(hash.0, block.as_ptr(), n as u32, 0) })?;
    }
    let mut result = [0u8; 32];
    check(unsafe { BCryptFinishHash(hash.0, result.as_mut_ptr(), 32, 0) })?;
    Ok(hex(&result))
}
fn dispose(f: &File) -> io::Result<()> {
    // FILE_DISPOSITION_INFO.DeleteFile is BOOLEAN (one byte). Delete this open file, not its path.
    if unsafe { SetFileInformationByHandle(f.as_raw_handle(), 4, (&1u8 as *const u8).cast(), 1) }
        == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create_new(true)
        .access_mode(0xc0000000 | DELETE)
        .share_mode(0)
        .custom_flags(NO_FOLLOW)
        .open(path)
}
fn bmp(f: &mut File, width: u32, height: u32, pixels: &[u32]) -> io::Result<()> {
    let size = width
        .checked_mul(height)
        .and_then(|p| p.checked_mul(4))
        .and_then(|b| b.checked_add(54))
        .ok_or_else(|| invalid("Слишком большое изображение"))?;
    if width == 0 || height == 0 || (size - 54) as usize / 4 != pixels.len() {
        return Err(invalid("Размер буфера не совпадает с изображением"));
    }
    let mut header = [0u8; 54];
    header[..2].copy_from_slice(b"BM");
    for (at, v) in [
        (2, size),
        (10, 54),
        (14, 40),
        (18, width),
        (22, (-(height as i32)) as u32),
        (34, size - 54),
    ] {
        header[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    header[26] = 1;
    header[28] = 32;
    let mut writer = io::BufWriter::new(f);
    writer.write_all(&header)?;
    for px in pixels {
        writer.write_all(&(px & 0xffffff).to_le_bytes())?;
    }
    writer.flush()
}

// Receipt filename is independent of any caller-supplied path. Its contents bind
// both directory and file objects; copies across volumes or folders don't qualify.
pub(super) fn save(
    state_dir: &Path,
    folder: &Path,
    width: u32,
    height: u32,
    pixels: &[u32],
) -> io::Result<PathBuf> {
    save_with_receipt(state_dir, folder, width, height, pixels, |f, record| {
        f.write_all(record)
    })
}

fn save_with_receipt(
    state_dir: &Path,
    folder: &Path,
    width: u32,
    height: u32,
    pixels: &[u32],
    write_receipt: impl Fn(&mut File, &[u8]) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let _state = pin(state_dir, true)?;
    let dir = pin(folder, false)?;
    let folder_id = object_id(dir.last().unwrap(), true)?;
    let state_id = object_id(_state.last().unwrap(), true)?;
    if dir
        .iter()
        .any(|h| object_id(h, false).ok() == Some(state_id))
    {
        return Err(invalid("Каталог состояния нельзя использовать для снимков"));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for sequence in 0..1024u32 {
        let stem = format!("Highlight-{stamp:032x}-{sequence:08x}");
        let path = folder.join(format!("{stem}.bmp"));
        let mut file = match new_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => r?,
        };
        let result = (|| {
            let id = identity(&file, true)?;
            bmp(&mut file, width, height, pixels)?;
            file.sync_all()?;
            let signature = digest(&file)?;
            let mut receipt = new_file(&state_dir.join(format!("{stem}.receipt")))?;
            let record = format!("{}{id}{signature}", hex(&folder_id));
            if let Err(e) =
                write_receipt(&mut receipt, record.as_bytes()).and_then(|_| receipt.sync_all())
            {
                let _ = dispose(&receipt);
                return Err(e);
            }
            Ok(())
        })();
        if let Err(e) = result {
            dispose(&file)?;
            if e.kind() == io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(e);
        }
        return Ok(path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Нет свободного имени черновика",
    ))
}
fn visit(state_dir: &Path, folder: &Path, delete: bool) -> io::Result<Vec<PathBuf>> {
    use std::io::Read;
    let _state = match pin(state_dir, false) {
        Err(e) if e.kind() == NOT_FOUND => return Ok(vec![]),
        r => r?,
    };
    let dir = pin(folder, false)?;
    let folder_id = match object_id(dir.last().unwrap(), false) {
        Err(e)
            if e.raw_os_error() == Some(2)
                || e.raw_os_error() == Some(1168)
                || e.raw_os_error() == Some(4312) =>
        {
            return Ok(vec![]);
        }
        r => hex(&r?),
    };
    let mut found = vec![];
    for entry in fs::read_dir(state_dir)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("receipt") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(key) = stem.strip_prefix("Highlight-") else {
            continue;
        };
        let Some((stamp, index)) = key.split_once('-') else {
            continue;
        };
        if stamp.len() != 32
            || index.len() != 8
            || !stamp
                .bytes()
                .chain(index.bytes())
                .all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        let open = |p: &Path| {
            OpenOptions::new()
                .access_mode(0x80000000 | if delete { DELETE } else { 0 })
                .share_mode(1)
                .custom_flags(NO_FOLLOW)
                .open(p)
        };
        let receipt = open(&path)?;
        let md = receipt.metadata()?;
        if !md.is_file() || md.file_attributes() & REPARSE != 0 || md.len() != 152 {
            continue;
        }
        let mut record = [0u8; 152];
        (&receipt).read_exact(&mut record)?;
        if &record[..32] != folder_id.as_bytes() {
            continue;
        }
        let image = folder.join(format!("{stem}.bmp"));
        let file = match open(&image) {
            Err(e) if e.kind() == NOT_FOUND => continue,
            r => r?,
        };
        let md = file.metadata()?;
        if !md.is_file() || md.file_attributes() & REPARSE != 0 {
            continue;
        }
        match identity(&file, false) {
            Ok(id) if id.as_bytes() == &record[32..88] => (),
            Ok(_) => continue,
            Err(e)
                if e.raw_os_error() == Some(2)
                    || e.raw_os_error() == Some(1168)
                    || e.raw_os_error() == Some(4312) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
        if digest(&file)?.as_bytes() != &record[88..] {
            continue;
        }
        if delete {
            dispose(&file)?;
            drop(file);
            dispose(&receipt)?;
        }
        found.push(image);
    }
    found.sort();
    Ok(found)
}
pub(super) fn list(state_dir: &Path, folder: &Path) -> io::Result<Vec<PathBuf>> {
    visit(state_dir, folder, false)
}
pub(super) fn clear_confirmed(state_dir: &Path, folder: &Path) -> io::Result<usize> {
    Ok(visit(state_dir, folder, true)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bmp_retry_restart_replacement_and_folder_boundaries() {
        let base = std::env::temp_dir().join(format!(
            "highlight-drafts-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Temp(base.clone());
        let state = base.join("state");
        let a = base.join("A");
        let b = base.join("B");
        let pixels = [0x112233, 0x445566, 0x778899, 0xaabbcc];
        assert!(save(&state, &a, 2, 2, &pixels).is_err());
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        assert!(list(&state, &a).unwrap().is_empty());
        assert!(save(&state, &a, 3, 2, &pixels).is_err());
        assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
        // Fail only after the complete BMP was flushed and a real partial receipt exists.
        let failure = save_with_receipt(&state, &a, 2, 2, &pixels, |receipt, record| {
            let image = fs::read_dir(&a)?.next().unwrap()?;
            assert_eq!(image.metadata()?.len(), 70);
            receipt.write_all(&record[..17])?;
            receipt.sync_all()?;
            assert_eq!(receipt.metadata()?.len(), 17);
            Err(io::Error::other("test: registration failed"))
        })
        .unwrap_err();
        assert_eq!(failure.to_string(), "test: registration failed");
        assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&state).unwrap().count(), 0);
        let one = save(&state, &a, 2, 2, &pixels).unwrap();
        let two = save(&state, &a, 2, 2, &pixels).unwrap();
        let other = save(&state, &b, 2, 2, &pixels).unwrap();
        assert_ne!(one, two);
        let bytes = fs::read(&one).unwrap();
        assert_eq!(bytes.len(), 70);
        assert_eq!(&bytes[..2], b"BM");
        assert_eq!(&bytes[18..22], &2i32.to_le_bytes());
        assert_eq!(&bytes[22..26], &(-2i32).to_le_bytes());
        assert_eq!(
            &bytes[54..],
            &[
                0x33, 0x22, 0x11, 0, 0x66, 0x55, 0x44, 0, 0x99, 0x88, 0x77, 0, 0xcc, 0xbb, 0xaa, 0
            ]
        );
        assert_eq!(list(&state, &a).unwrap().len(), 2);
        assert_eq!(list(&state, &b).unwrap(), vec![other.clone()]);
        // Cancel is a UI decision: no clear_confirmed call. Listing changes nothing.
        assert!(one.exists() && two.exists() && other.exists());
        fs::rename(&two, a.join("moved.bmp")).unwrap();
        fs::write(&two, &bytes).unwrap();
        let unrelated = a.join("photo.bmp");
        fs::write(&unrelated, &bytes).unwrap();
        let edited = save(&state, &a, 2, 2, &pixels).unwrap();
        let mut changed = bytes.clone();
        changed[54] ^= 1;
        fs::write(&edited, &changed).unwrap();
        assert_eq!(list(&state, &a).unwrap(), vec![one.clone()]);
        assert_eq!(clear_confirmed(&state, &a).unwrap(), 1);
        assert!(!one.exists());
        assert_eq!(fs::read(&edited).unwrap(), changed);
        for path in [two, other, unrelated, a.join("moved.bmp")] {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
        assert_eq!(clear_confirmed(&state, &a).unwrap(), 0);
    }
}
