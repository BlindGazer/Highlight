//! Private per-user receipts name a draft and attest its NTFS object ID.
//! Never infer ownership from an image name, contents, or reusable file index.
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
const LIST_DIRECTORY: u32 = 0x0001;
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
    pin_with_leaf_access(path, create, 0)
}

fn pin_with_leaf_access(path: &Path, create: bool, leaf_access: u32) -> io::Result<Vec<File>> {
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
    {
        return Err(invalid("Требуется абсолютная папка на локальном диске"));
    }
    let mut handles = vec![];
    let mut prefix = PathBuf::new();
    let mut components = path.components().peekable();
    while let Some(part) = components.next() {
        prefix.push(part.as_os_str());
        match part {
            Component::Prefix(_) => continue,
            Component::RootDir => (),
            Component::Normal(name)
                if !name.to_string_lossy().contains(':')
                    && !name.to_string_lossy().ends_with(['.', ' ']) => {}
            _ => return Err(invalid("Неоднозначный путь к папке")),
        }
        let access = 0x80
            | if components.peek().is_none() {
                leaf_access
            } else {
                0
            };
        let open = || {
            OpenOptions::new()
                .access_mode(access)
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
// Legacy fixtures only. The application never rewrites old BMP originals.
#[cfg(test)]
pub(super) fn bmp(f: &mut impl Write, width: u32, height: u32, pixels: &[u32]) -> io::Result<()> {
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

pub(super) fn pin_destination(
    state_dir: &Path,
    folder: &Path,
) -> io::Result<(Vec<File>, Vec<File>)> {
    let state = pin(state_dir, true)?;
    // Only the selected path is user input. An invalid settings directory or
    // settings file cannot be fixed by choosing a different draft folder.
    let dir = pin(folder, false).map_err(|error| match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::NotADirectory => {
            io::Error::new(io::ErrorKind::InvalidInput, error)
        }
        _ => error,
    })?;
    let id = object_id(state.last().unwrap(), true)?;
    if dir.iter().any(|h| object_id(h, false).ok() == Some(id)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Каталог состояния нельзя использовать для снимков",
        ));
    }
    Ok((state, dir))
}

fn save_with_receipt(
    state_dir: &Path,
    folder: &Path,
    width: u32,
    height: u32,
    pixels: &[u32],
    write_receipt: impl Fn(&mut File, &[u8]) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let (_state, dir) = pin_destination(state_dir, folder)?;
    let folder_id = object_id(dir.last().unwrap(), true)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for sequence in 0..1024u32 {
        let stem = format!("Highlight-{stamp:032x}-{sequence:08x}");
        let path = folder.join(format!("{stem}.png"));
        let mut file = match new_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => r?,
        };
        let result = (|| {
            let id = identity(&file, true)?;
            super::png_frame::encode(&mut file, width, height, pixels)?;
            file.sync_all()?;
            let signature = digest(&file)?;
            let mut receipt = new_file(&state_dir.join(format!("{stem}.png.receipt")))?;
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
            if let Err(cleanup) = dispose(&file) {
                eprintln!("Не удалось убрать незавершённый черновик: {cleanup}");
                return Err(e);
            }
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
pub(super) struct GalleryEntry {
    pub(super) path: PathBuf,
    pub(super) thumbnail_bmp: Vec<u8>,
}

pub(super) const GALLERY_BITMAP_BUDGET: usize = 128 * 1024 * 1024;

// Read only registered originals. Both paths feed the same box filter; PNG
// decoding holds rows, not an extra full-resolution bitmap per tile.
fn thumbnail(
    mut file: impl io::Read + io::Seek,
    len: u64,
    target: [u32; 2],
    budget: usize,
) -> io::Result<Vec<u8>> {
    use std::io::{BufReader, Read, Seek};
    file.rewind()?;
    let mut src = BufReader::new(file);
    let mut header = [0u8; 54];
    src.read_exact(&mut header[..8])?;
    if &header[..8] == b"\x89PNG\r\n\x1a\n" {
        src.rewind()?;
        let mut reader = png::Decoder::new(src).read_info()?;
        let info = reader.info();
        if info.interlaced || info.animation_control.is_some() || info.trns.is_some()
            || info.color_type != png::ColorType::Rgb || info.bit_depth != png::BitDepth::Eight
        {
            return Err(invalid("Неподдерживаемый формат PNG черновика"));
        }
        let (w, h) = (u64::from(info.width), u64::from(info.height));
        let result = scaled_thumbnail(w, h, target, budget, |sums| {
            let row = reader.next_row()?.ok_or_else(|| invalid("Нет строки PNG"))?;
            let mut pixels = row.data().chunks_exact(3);
            accumulate_row(w, sums, || {
                let rgb = pixels.next().ok_or_else(|| invalid("Неполная строка PNG"))?;
                Ok([rgb[2], rgb[1], rgb[0]])
            })
        })?;
        reader.finish()?;
        return Ok(result);
    }
    src.read_exact(&mut header[8..])?;
    let field = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let w = field(18);
    let h = (field(22) as i32).checked_neg().unwrap_or(0);
    if &header[..2] != b"BM"
        || field(10) != 54
        || field(14) != 40
        || field(26) != 0x0020_0001
        || field(30) != 0
        || w == 0
        || w > i32::MAX as u32
        || h <= 0
        || 54 + u64::from(w) * h as u64 * 4 != len
    {
        return Err(invalid("Неподдерживаемый формат черновика"));
    }
    scaled_thumbnail(u64::from(w), h as u64, target, budget, |sums| {
        accumulate_row(u64::from(w), sums, || {
            let mut pixel = [0; 4];
            src.read_exact(&mut pixel)?;
            Ok([pixel[0], pixel[1], pixel[2]])
        })
    })
}

fn accumulate_row(
    w: u64,
    sums: &mut [[u64; 3]],
    mut next_bgr: impl FnMut() -> io::Result<[u8; 3]>,
) -> io::Result<()> {
    let tw = sums.len() as u64;
    for (x, sum) in sums.iter_mut().enumerate() {
        let x = x as u64;
        for _ in x * w / tw..(x + 1) * w / tw {
            let pixel = next_bgr()?;
            for c in 0..3 { sum[c] += u64::from(pixel[c]); }
        }
    }
    Ok(())
}

fn scaled_thumbnail(
    w: u64,
    h: u64,
    target: [u32; 2],
    budget: usize,
    mut read_row: impl FnMut(&mut [[u64; 3]]) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    if w == 0 || h == 0 || w * h > u64::MAX / 255 {
        return Err(invalid("Неверные размеры черновика"));
    }
    let scale = (target[0].max(1) as f64 / w as f64)
        .min(target[1].max(1) as f64 / h as f64)
        .min(1.);
    let (tw, th) = (
        (w as f64 * scale).round().max(1.) as u64,
        (h as f64 * scale).round().max(1.) as u64,
    );
    if tw * th > (budget.min(GALLERY_BITMAP_BUDGET).saturating_sub(54) / 4) as u64 {
        return Err(io::Error::other("Превышен лимит памяти галереи"));
    }
    let mut header = [0u8; 54];
    header[..2].copy_from_slice(b"BM");
    let bytes = (tw * th * 4) as u32;
    for (at, v) in [
        (2, bytes + 54),
        (10, 54),
        (14, 40),
        (26, 0x0020_0001),
        (18, tw as u32),
        (22, (-(th as i32)) as u32),
        (34, bytes),
    ] {
        header[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    let mut out = Vec::with_capacity(54 + bytes as usize);
    out.extend_from_slice(&header);
    // Box-average source coverage rather than dropping fine strokes between samples.
    let mut sums = vec![[0u64; 3]; tw as usize];
    for y in 0..th {
        let rows = (y + 1) * h / th - y * h / th;
        sums.fill([0; 3]);
        for _ in 0..rows { read_row(&mut sums)?; }
        for (x, sum) in sums.iter().enumerate() {
            let x = x as u64;
            let n = rows * ((x + 1) * w / tw - x * w / tw);
            out.extend(sum.map(|v| (v / n) as u8));
            out.push(255);
        }
    }
    Ok(out)
}

struct ReceiptStore {
    _directory: Vec<File>,
    _state: Vec<File>,
    folder_id: String,
}

fn receipt_store(state_dir: &Path, folder: &Path) -> io::Result<Option<ReceiptStore>> {
    // A missing receipt store means zero owned drafts only if the selected folder
    // can actually be opened; otherwise settings must show the folder error.
    let directory = pin_with_leaf_access(folder, false, LIST_DIRECTORY)?;
    let state = match pin(state_dir, false) {
        Err(e) if e.kind() == NOT_FOUND => return Ok(None),
        r => r?,
    };
    let folder_id = match object_id(directory.last().unwrap(), false) {
        Err(e)
            if e.raw_os_error() == Some(2)
                || e.raw_os_error() == Some(1168)
                || e.raw_os_error() == Some(4312) =>
        {
            return Ok(None);
        }
        r => hex(&r?),
    };
    Ok(Some(ReceiptStore { _directory: directory, _state: state, folder_id }))
}

fn valid_draft_stem(stem: &str) -> bool {
    let Some((stamp, index)) = stem.strip_prefix("Highlight-").and_then(|key| key.split_once('-')) else {
        return false;
    };
    stamp.len() == 32 && index.len() == 8 && stamp.bytes().chain(index.bytes()).all(|b| b.is_ascii_hexdigit())
}

impl ReceiptStore {
    fn open_tile(&self, state: &Path, folder: &Path, path: &Path) -> io::Result<Option<(File, File)>> {
        if path.parent() != Some(folder) { return Ok(None); }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).filter(|s| valid_draft_stem(s)) else {
            return Ok(None);
        };
        let receipt = match path.extension().and_then(|s| s.to_str()) {
            Some("png") => state.join(format!("{stem}.png.receipt")),
            Some("bmp") => state.join(format!("{stem}.receipt")),
            _ => return Ok(None),
        };
        self.open_owned(path, &receipt, false)
    }

    fn open_owned(&self, image: &Path, record_path: &Path, delete: bool) -> io::Result<Option<(File, File)>> {
        use std::io::Read;
        let open = |p: &Path| {
            OpenOptions::new()
                .access_mode(0x80000000 | if delete { DELETE } else { 0 })
                .share_mode(1)
                .custom_flags(NO_FOLLOW)
                .open(p)
        };
        let receipt = open(record_path)?;
        let md = receipt.metadata()?;
        if !md.is_file() || md.file_attributes() & REPARSE != 0 || md.len() != 152 {
            return Ok(None);
        }
        let mut record = [0u8; 152];
        (&receipt).read_exact(&mut record)?;
        if &record[..32] != self.folder_id.as_bytes() {
            return Ok(None);
        }
        let file = match open(image) {
            Err(e) if e.kind() == NOT_FOUND => return Ok(None),
            r => r?,
        };
        let md = file.metadata()?;
        if !md.is_file() || md.file_attributes() & REPARSE != 0 {
            return Ok(None);
        }
        match identity(&file, false) {
            Ok(id) if id.as_bytes() == &record[32..88] => (),
            Ok(_) => return Ok(None),
            Err(e)
                if e.raw_os_error() == Some(2)
                    || e.raw_os_error() == Some(1168)
                    || e.raw_os_error() == Some(4312) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
        if digest(&file)?.as_bytes() != &record[88..] {
            return Ok(None);
        }
        Ok(Some((file, receipt)))
    }
}

fn visit<T>(
    state_dir: &Path,
    folder: &Path,
    delete: bool,
    mut inspect: impl FnMut(File, File) -> io::Result<T>,
) -> io::Result<Vec<(PathBuf, T)>> {
    let Some(store) = receipt_store(state_dir, folder)? else { return Ok(vec![]); };
    let mut found = vec![];
    for entry in fs::read_dir(state_dir)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("receipt") {
            continue;
        }
        let Some(key) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        // Old receipts imply BMP. Bind new receipts to PNG explicitly, so a
        // locked namesake or hard link under the other suffix is never opened.
        let (stem, extension) = key.strip_suffix(".png").map_or((key, "bmp"), |stem| (stem, "png"));
        if !valid_draft_stem(stem) { continue; }
        let image = folder.join(format!("{stem}.{extension}"));
        if let Some((file, receipt)) = store.open_owned(&image, &path, delete)? {
            found.push((image, inspect(file, receipt)?));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}
pub(super) fn list(state_dir: &Path, folder: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(visit(state_dir, folder, false, |_, _| Ok(()))?
        .into_iter()
        .map(|(path, _)| path)
        .collect())
}

#[cfg(test)]
pub(super) fn gallery(
    state_dir: &Path,
    folder: &Path,
    target: [u32; 2],
) -> io::Result<Vec<GalleryEntry>> {
    let mut remaining = GALLERY_BITMAP_BUDGET;
    Ok(visit(state_dir, folder, false, |file, _| {
        let image = thumbnail(&file, file.metadata()?.len(), target, remaining)?;
        remaining -= image.len();
        Ok(image)
    })?
    .into_iter()
    .map(|(path, thumbnail_bmp)| GalleryEntry {
        path,
        thumbnail_bmp,
    })
    .collect())
}

// Keep both the ancestors and the verified object pinned until ShellExecute
// returns. Opening one tile must not depend on access to unrelated originals.
pub(super) fn with_original<T>(
    state: &Path, folder: &Path, path: &Path, open: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let store = receipt_store(state, folder)?.ok_or_else(|| invalid("Gallery changed"))?;
    let _pair = store.open_tile(state, folder, path)?.ok_or_else(|| invalid("Gallery changed"))?;
    open(path)
}

// Both operations run on background workers. Keep the deny-delete handles
// for ownership checks, but never race our own reader against confirmed G5.
static GALLERY_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
thread_local! { static AFTER_OPEN: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) }; }

// Revalidate only the requested paths. A missing or replaced entry must not
// expose the replacement file or invalidate unrelated thumbnails in the page.
pub(super) fn gallery_page(
    state_dir: &Path,
    folder: &Path,
    paths: &[PathBuf],
    target: [u32; 2],
    budget: usize,
) -> io::Result<Vec<GalleryEntry>> {
    let _guard = GALLERY_IO.lock().unwrap_or_else(|e| e.into_inner());
    let Some(store) = receipt_store(state_dir, folder)? else { return Ok(vec![]); };
    let mut remaining = budget.min(GALLERY_BITMAP_BUDGET);
    let mut entries = Vec::new();
    for path in paths {
        if remaining < 58 { break; }
        let result = store.open_tile(state_dir, folder, path).and_then(|owned| {
            owned.map(|(file, _receipt)| {
                #[cfg(test)]
                if let Some(hook) = AFTER_OPEN.take() { hook(); }
                thumbnail(&file, file.metadata()?.len(), target, remaining)
            }).transpose()
        });
        if let Ok(Some(thumbnail_bmp)) = result {
            remaining -= thumbnail_bmp.len();
            entries.push(GalleryEntry { path: path.clone(), thumbnail_bmp });
        }
    }
    Ok(entries)
}

#[derive(Debug)]
pub(super) enum ClearError {
    Changed,
    BeforeRemoval(io::Error),
    Partial(io::Error),
}

fn remove_verified<T>(
    entries: Vec<(PathBuf, (T, T))>,
    dispose: impl Fn(&T) -> io::Result<()>,
) -> Result<usize, ClearError> {
    let n = entries.len();
    for (index, (_, (file, receipt))) in entries.into_iter().enumerate() {
        dispose(&file).map_err(|error| {
            if index == 0 { ClearError::BeforeRemoval(error) } else { ClearError::Partial(error) }
        })?;
        // The image is already gone even if its receipt cannot be removed.
        drop(file);
        dispose(&receipt).map_err(ClearError::Partial)?;
    }
    Ok(n)
}

pub(super) fn clear_selected(
    state_dir: &Path,
    folder: &Path,
    expected: &[PathBuf],
) -> Result<usize, ClearError> {
    let _guard = GALLERY_IO.lock().unwrap_or_else(|e| e.into_inner());
    let entries = visit(state_dir, folder, true, |file, receipt| Ok((file, receipt)))
        .map_err(ClearError::BeforeRemoval)?;
    let mut expected: Vec<_> = expected.iter().collect();
    expected.sort();
    if !entries.iter().map(|e| &e.0).eq(expected) {
        return Err(ClearError::Changed);
    }
    remove_verified(entries, dispose)
}

#[cfg(test)]
pub(super) fn clear_confirmed(state_dir: &Path, folder: &Path) -> Result<usize, ClearError> {
    let expected = list(state_dir, folder).map_err(ClearError::BeforeRemoval)?;
    clear_selected(state_dir, folder, &expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnail_dpi_resize_resolves_fine_strokes_and_hi() {
        use crate::ui::settings::preview_pixels;
        // 1024 DIP: three tiles of 324 2/3 DIP incl. borders. At 150% use 472x266.
        let normal = preview_pixels(516., 1.);
        let large = preview_pixels(1024., 1.5);
        assert_eq!(large, [472, 266]);
        let (w, h) = (944usize, 532usize);
        let mut bmp = vec![0; 54 + w * h * 4];
        bmp[..2].copy_from_slice(b"BM");
        for (at, v) in [
            (10, 54i32),
            (14, 40),
            (18, w as i32),
            (22, -(h as i32)),
            (26, 0x0020_0001),
        ] {
            bmp[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        let ink = |x: usize, y: usize| {
            (y < 10 && x % 2 == 0)
                || ((20..27).contains(&y)
                    && (matches!(x, 20 | 24 | 28) || (y == 23 && (20..25).contains(&x))))
        };
        for (i, p) in bmp[54..].chunks_exact_mut(4).enumerate() {
            p.fill(if ink(i % w / 2, i / w / 2) { 0 } else { 255 });
        }
        let render =
            |target, budget| thumbnail(io::Cursor::new(&bmp), bmp.len() as u64, target, budget);
        let small = render(normal, 1 << 20).unwrap();
        let actual = render(large, 1 << 20).unwrap();
        assert_eq!(actual.len(), 54 + 472 * 266 * 4);
        for (i, p) in actual[54..].chunks_exact(4).enumerate() {
            assert_eq!(p[0], if ink(i % 472, i / 472) { 0 } else { 255 });
        }
        assert!(small[54..].chunks_exact(4).any(|p| p[0] > 0 && p[0] < 255));
        assert_eq!(render(normal, 1 << 20).unwrap(), small);
        // Simulate a gallery whose earlier entries already consumed the rest.
        for spare in [0, 1] { assert_eq!(render(large, actual.len()+spare).unwrap(), actual); }
        assert!(render(large, actual.len() - 1).is_err());
    }

    #[test]
    fn thumbnail_scales_real_pixels_without_files() {
        let mut bmp = vec![0u8; 54 + 320 * 2 * 4];
        bmp[..2].copy_from_slice(b"BM");
        for (offset, value) in [
            (10, 54i32),
            (14, 40),
            (18, 320),
            (22, -2),
            (26, 0x0020_0001),
        ] {
            bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (i, pixel) in bmp[54..].chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[i as u8, 27, 81, 0]);
        }
        let decode =
            |data: &[u8]| thumbnail(io::Cursor::new(data), data.len() as u64, [160, 90], 1 << 20);
        let small = decode(&bmp).unwrap();
        assert_eq!(&small[18..22], &160i32.to_le_bytes());
        assert_eq!(&small[22..26], &(-1i32).to_le_bytes());
        assert_eq!(small.len(), 54 + 160 * 4);
        for (i, pixel) in small[54..].chunks_exact(4).enumerate() {
            let first = (2 * i) as u8;
            let second = first.wrapping_add(64);
            assert_eq!(
                pixel,
                &[
                    ((u16::from(first) + u16::from(second) + 1) / 2) as u8,
                    27,
                    81,
                    255
                ]
            );
        }
        assert!(decode(&bmp[..bmp.len() - 1]).is_err());
    }

    struct TestRoot(PathBuf);

    impl TestRoot {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "highlight-drafts-test-{label}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn gallery_page_does_not_limit_catalog_or_change_originals() {
        let root = TestRoot::new("gallery-page");
        let state = root.0.join("state");
        let folder = root.0.join("drafts");
        fs::create_dir(&folder).unwrap();
        let mut sources = std::collections::BTreeMap::new();
        let original = [32, 18];
        for value in 1..=7u32 {
            let pixels = vec![value; (original[0] * original[1]) as usize];
            let path = save(&state, &folder, original[0], original[1], &pixels).unwrap();
            sources.insert(path.clone(), fs::read(&path).unwrap());
        }
        let catalog = list(&state, &folder).unwrap();
        assert_eq!(catalog, sources.keys().cloned().collect::<Vec<_>>());
        let budget = 2 * (54 + 32 * 18 * 4);
        let small = gallery_page(&state, &folder, &catalog, [8, 5], budget).unwrap();
        assert_eq!(small.len(), catalog.len());
        assert_eq!(gallery_page(&state, &folder, &catalog, original, budget).unwrap().len(), 2);
        for chunk in catalog.chunks(2) {
            let page = gallery_page(&state, &folder, chunk, original, budget).unwrap();
            assert_eq!(page.iter().map(|entry| &entry.path).collect::<Vec<_>>(), chunk.iter().collect::<Vec<_>>());
            assert!(page.iter().map(|entry| entry.thumbnail_bmp.len()).sum::<usize>() <= budget);
            for entry in page {
                let source = &sources[&entry.path];
                let decoded = image::load_from_memory_with_format(source, image::ImageFormat::Png).unwrap().to_rgb8();
                assert_eq!(entry.thumbnail_bmp.len(), 54 + 32 * 18 * 4);
                assert!(entry.thumbnail_bmp[54..].chunks_exact(4).zip(decoded.pixels())
                    .all(|(thumbnail, rgb)| thumbnail == [rgb[2], rgb[1], rgb[0], 255]));
                assert_eq!(fs::read(&entry.path).unwrap(), *source);
            }
        }
        let restored = gallery_page(&state, &folder, &catalog, [8, 5], budget).unwrap();
        assert!(restored.iter().zip(small).all(|(a, b)| a.path == b.path && a.thumbnail_bmp == b.thumbnail_bmp));
    }

    #[test]
    #[ignore = "creates forty synthetic PNGs with receipts under the test temp directory"]
    fn gallery_page_preserves_the_full_catalog_at_the_original_128_mib_limit() {
        let root = TestRoot::new("gallery-128-mib");
        let state = root.0.join("state");
        let folder = root.0.join("drafts");
        fs::create_dir(&folder).unwrap();
        let target = [1253u32, 705u32];
        let bytes = 54 + target[0] as usize * target[1] as usize * 4;
        assert!(bytes * 40 > GALLERY_BITMAP_BUDGET);
        let mut pixels = vec![0xffffff; (target[0] * target[1]) as usize];
        for i in 0..40usize {
            pixels[i] = 0x182b4d;
            save(&state, &folder, target[0], target[1], &pixels).unwrap();
        }
        let catalog = list(&state, &folder).unwrap();
        assert_eq!(catalog.len(), 40);
        let error = gallery(&state, &folder, target).err().expect("eager loading must hit the original budget");
        assert_eq!(error.to_string(), "Превышен лимит памяти галереи");
        let normal = [145, 82];
        let small = gallery_page(&state, &folder, &catalog[..9], normal, GALLERY_BITMAP_BUDGET / 2).unwrap();
        assert_eq!(small.len(), 9);
        for paths in [&catalog[..9], &catalog[31..]] {
            let page = gallery_page(&state, &folder, paths, target, GALLERY_BITMAP_BUDGET / 2).unwrap();
            assert_eq!(page.iter().map(|entry| &entry.path).collect::<Vec<_>>(), paths.iter().collect::<Vec<_>>());
            assert!(page.iter().all(|entry| entry.thumbnail_bmp.len() == bytes));
            assert!(page.iter().map(|entry| entry.thumbnail_bmp.len()).sum::<usize>() <= GALLERY_BITMAP_BUDGET / 2);
        }
        let restored = gallery_page(&state, &folder, &catalog[..9], normal, GALLERY_BITMAP_BUDGET / 2).unwrap();
        assert_eq!(restored.len(), small.len());
        assert!(restored.iter().zip(small).all(|(a, b)| a.path == b.path && a.thumbnail_bmp == b.thumbnail_bmp));
        // list() verifies the same receipts and content hashes again.
        assert_eq!(list(&state, &folder).unwrap(), catalog);
    }

    #[test]
    #[ignore = "large synthetic visible page; verifies full resolution and memory pressure"]
    fn large_visible_png_page_keeps_the_last_tile() {
        let root = TestRoot::new("visible-png");
        let state = root.0.join("state");
        let folder = root.0.join("drafts");
        fs::create_dir(&folder).unwrap();
        let target = crate::ui::settings::preview_pixels(8192., 1.);
        let area = target[0] as usize * target[1] as usize;
        let mut pixels = vec![0xfefefe; area];
        let mut catalog = Vec::new();
        for n in 1..=9 {
            pixels[0] = 0x102000 + n;
            pixels[area - 1] = 0x304000 + n;
            catalog.push(save(&state, &folder, target[0], target[1], &pixels).unwrap());
        }
        assert_eq!(list(&state, &folder).unwrap(), catalog);
        let previous = super::super::settings::TEST_DIR.replace(Some(state));
        crate::ui::settings::check_visible_page(&folder, &catalog, target, GALLERY_BITMAP_BUDGET,
            super::super::settings_window::load_gallery_page, |i, bytes| {
                assert_eq!(bytes.len(), area * 4);
                assert_eq!(bytes[..4], [i as u8 + 1, 32, 16, 255]);
                assert_eq!(bytes[bytes.len() - 4..], [i as u8 + 1, 64, 48, 255]);
                assert!(bytes[4..bytes.len() - 4].chunks_exact(4).all(|p| p == [254, 254, 254, 255]));
            });
        super::super::settings::TEST_DIR.replace(previous);
    }

    #[test]
    fn destination_rejects_state_and_descendants() {
        let root = TestRoot::new("destination");
        let state = root.0.join("state");
        let child = state.join("child");
        let sibling = root.0.join("drafts");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir(&sibling).unwrap();

        for path in [&state, &child] {
            assert_eq!(
                pin_destination(&state, path).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{}",
                path.display()
            );
        }
        pin_destination(&state, &sibling).unwrap();
    }

    #[test]
    fn removal_failure_distinguishes_first_image_from_partial_cleanup() {
        for failed in 0..4 {
            let entries = vec![(PathBuf::from("a"), (0, 1)), (PathBuf::from("b"), (2, 3))];
            let next = std::cell::Cell::new(0);
            let error = remove_verified(entries, |&id| {
                assert_eq!(id, next.get());
                next.set(id + 1);
                if id == failed { Err(io::ErrorKind::PermissionDenied.into()) } else { Ok(()) }
            }).unwrap_err();
            assert_eq!(next.get(), failed + 1);
            match error {
                ClearError::BeforeRemoval(e) if failed == 0 => assert_eq!(e.kind(), io::ErrorKind::PermissionDenied),
                ClearError::Partial(e) if failed > 0 => assert_eq!(e.kind(), io::ErrorKind::PermissionDenied),
                other => panic!("wrong outcome at {failed}: {other:?}"),
            }
        }
    }

    #[test]
    fn png_retry_restart_replacement_and_folder_boundaries() {
        let root = TestRoot::new("png");
        let base = &root.0;
        let state = base.join("state");
        let a = base.join("A");
        let b = base.join("B");
        let pixels = [0x112233, 0x445566, 0x778899, 0xaabbcc];
        assert_eq!(list(&state, &a).unwrap_err().kind(), NOT_FOUND);
        fs::create_dir(&b).unwrap();
        assert!(list(&state, &b).unwrap().is_empty());
        assert!(!state.exists());
        assert!(save(&state, &a, 2, 2, &pixels).is_err());
        fs::create_dir(&a).unwrap();
        assert!(list(&state, &a).unwrap().is_empty());
        assert!(save(&state, &a, 3, 2, &pixels).is_err());
        assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
        // Fail only after the complete PNG was flushed and a real partial receipt exists.
        let mut encoded = Vec::new();
        super::super::png_frame::encode(&mut encoded, 2, 2, &pixels).unwrap();
        let failure = save_with_receipt(&state, &a, 2, 2, &pixels, |receipt, record| {
            let image = fs::read_dir(&a)?.next().unwrap()?;
            assert_eq!(image.metadata()?.len(), encoded.len() as u64);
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
        assert_eq!(one.extension().unwrap(), "png");
        super::super::png_frame::assert_frame(&bytes, 2, 2, &pixels);
        let entries = gallery(&state, &a, [160, 90]).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, one);
        assert_eq!(entries[1].path, two);
        for (sample, source) in entries[0].thumbnail_bmp[54..].chunks_exact(4).zip(pixels) {
            assert_eq!(sample, (source | 0xff000000).to_le_bytes());
        }
        assert_eq!(entries[0].thumbnail_bmp.len(), 54 + 2 * 2 * 4);
        assert!(matches!(clear_selected(&state, &a, std::slice::from_ref(&one)), Err(ClearError::Changed)));
        let wide = save(&state, &b, 320, 8, &vec![0xff00; 320 * 8]).unwrap();
        let thumbs = gallery(&state, &b, [160, 90]).unwrap();
        let thumb = &thumbs
            .iter()
            .find(|e| e.path == wide)
            .unwrap()
            .thumbnail_bmp;
        assert_eq!(&thumb[18..22], &160u32.to_le_bytes());
        assert_eq!(&thumb[22..26], &(-4i32).to_le_bytes());
        assert_eq!(thumb.len(), 54 + 160 * 4 * 4);
        assert_eq!(&thumb[54..58], &[0, 255, 0, 255]);
        fs::remove_file(wide).unwrap();
        assert_eq!(list(&state, &a).unwrap().len(), 2);
        assert_eq!(list(&state, &b).unwrap(), vec![other.clone()]);
        // Cancel is a UI decision: no clear_confirmed call. Listing changes nothing.
        assert!(one.exists() && two.exists() && other.exists());
        fs::rename(&two, a.join("moved.png")).unwrap();
        fs::write(&two, &bytes).unwrap();
        let unrelated = a.join("photo.png");
        fs::write(&unrelated, &bytes).unwrap();
        let edited = save(&state, &a, 2, 2, &pixels).unwrap();
        let mut changed = bytes.clone();
        changed[54] ^= 1;
        fs::write(&edited, &changed).unwrap();
        assert_eq!(list(&state, &a).unwrap(), vec![one.clone()]);
        assert_eq!(clear_confirmed(&state, &a).unwrap(), 1);
        assert!(!one.exists());
        assert_eq!(fs::read(&edited).unwrap(), changed);
        for path in [two, other, unrelated, a.join("moved.png")] {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
        assert_eq!(clear_confirmed(&state, &a).unwrap(), 0);
    }

    #[test]
    #[ignore = "only the test GPUI window and registered temporary drafts"]
    fn confirm_once_while_the_page_reader_holds_both_files() {
        use super::super::{STATE, settings, settings_window as ui};
        use crate::ui::settings::FolderCommand;
        use std::{sync::mpsc::channel, time::Duration};
        let root = TestRoot::new("g5-reader");
        let state = root.0.join("state");
        let folder = root.0.join("drafts");
        fs::create_dir(&folder).unwrap();
        let draft = save(&state, &folder, 1, 1, &[0xabcdef]).unwrap();
        let photo = folder.join("unregistered.png");
        fs::copy(&draft, &photo).unwrap();
        let (opened, ready) = channel();
        let (release, resume) = channel();
        let (s, f, path) = (state.clone(), folder.clone(), draft.clone());
        let reader = std::thread::spawn(move || {
            AFTER_OPEN.set(Some(Box::new(move || {
                opened.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(15)).unwrap();
            })));
            gallery_page(&s, &f, &[path], [1, 1], GALLERY_BITMAP_BUDGET).unwrap()
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let (passed, result) = channel();
        let original = draft.clone();
        gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
            settings::TEST_DIR.replace(Some(state));
            STATE.with_borrow_mut(|s| s.draft_folder = Some(folder));
            let view = ui::open_clear_fixture(cx);
            cx.spawn(async move |cx| {
                view.update(cx, |settings, w, cx| {
                    settings.invoke(FolderCommand::RequestClear, w, cx);
                    assert_eq!(settings.fixture_confirmation_focus(w), Some((true, false)));
                }).unwrap();
                for key in ["tab", "enter"] {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    gpui::AnyWindowHandle::from(view).update(cx, |_, w, cx| {
                        w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
                    }).unwrap();
                }
                ui::folder_command(cx, 3, ui::capture_fixture_generation());
                cx.background_executor().timer(Duration::from_millis(30)).await;
                let waiting = ui::picker_open() && draft.exists();
                release.send(()).unwrap();
                for _ in 0..100 {
                    if !ui::picker_open() { break; }
                    cx.background_executor().timer(Duration::from_millis(10)).await;
                }
                passed.send(waiting && !ui::picker_open() && !draft.exists()).unwrap();
                cx.update(|cx| cx.quit()).unwrap();
            }).detach();
        });
        assert_eq!(reader.join().unwrap().len(), 1);
        assert!(result.recv().unwrap(), "UI must stay responsive and finish one confirmed command");
        assert!(!original.exists() && photo.exists());
    }

    #[test]
    fn mixed_gallery_preserves_photos_and_unregistered_twins() {
        use super::super::{png_frame, screenshot};
        let root = TestRoot::new("mixed");
        let state = root.0.join("state");
        let folder = root.0.join("drafts");
        fs::create_dir(&folder).unwrap();
        let sample = png_frame::sample();
        let new = save(&state, &folder, sample.width, sample.height, &sample.pixels).unwrap();
        let png = fs::read(&new).unwrap();
        png_frame::assert_frame(&png, sample.width, sample.height, &sample.pixels);
        assert!(png.len() < 54 + sample.pixels.len() * 4);

        // Issue a real legacy receipt, without converting the original on read.
        let stem = "Highlight-00000000000000000000000000000001-00000000";
        let old = folder.join(format!("{stem}.bmp"));
        {
            let (_state, pinned) = pin_destination(&state, &folder).unwrap();
            let dir = hex(&object_id(pinned.last().unwrap(), true).unwrap());
            let mut file = new_file(&old).unwrap();
            let id = identity(&file, true).unwrap();
            bmp(&mut file, 2, 1, &[0x102030, 0xff3344]).unwrap();
            let hash = digest(&file).unwrap();
            fs::write(state.join(format!("{stem}.receipt")), format!("{dir}{id}{hash}")).unwrap();
        }
        let legacy = fs::read(&old).unwrap();
        let camera = folder.join("Camera.png");
        screenshot::write_png(&screenshot::Destination::new(camera.clone(), None), &sample).unwrap();
        let stranger_png = old.with_extension("png");
        let stranger_bmp = new.with_extension("bmp");
        fs::write(&stranger_png, &png).unwrap();
        fs::write(&stranger_bmp, &legacy).unwrap();
        let locked = OpenOptions::new().read(true).share_mode(0).open(&stranger_png).unwrap();
        let catalog = list(&state, &folder).unwrap();
        assert_eq!(catalog, [old.clone(), new.clone()]);
        for (chosen, other) in [(&old, &new), (&new, &old)] {
            let _busy = OpenOptions::new().read(true).share_mode(0).open(other).unwrap();
            assert_eq!(list(&state, &folder).unwrap_err().raw_os_error(), Some(32));
            with_original(&state, &folder, chosen, |path| {
                assert_eq!(path, chosen);
                assert_eq!(fs::remove_file(path).unwrap_err().raw_os_error(), Some(32));
                Ok(())
            }).unwrap();
        }
        for path in [&stranger_bmp, &stranger_png, &camera] {
            assert!(with_original(&state, &folder, path, |_| -> io::Result<()> { panic!("unowned file") }).is_err());
        }
        for target in [[80, 45], [160, 90], [80, 45]] {
            let page = gallery_page(&state, &folder, &catalog, target, GALLERY_BITMAP_BUDGET).unwrap();
            assert_eq!(page.len(), 2);
            assert_eq!(page[0].path, old);
            assert_eq!(page[1].path, new);
            assert_eq!(&page[0].thumbnail_bmp[54..], &[48, 32, 16, 255, 68, 51, 255, 255]);
            let mut reference = Vec::new();
            bmp(&mut reference, sample.width, sample.height, &sample.pixels).unwrap();
            let expected = thumbnail(io::Cursor::new(&reference), reference.len() as u64, target, GALLERY_BITMAP_BUDGET).unwrap();
            assert_eq!(page[1].thumbnail_bmp, expected);
        }
        assert_eq!(fs::read(&old).unwrap(), legacy);
        assert_eq!(fs::read(&new).unwrap(), png);
        // Pause the real page reader with both handles open, then confirm once.
        std::thread::scope(|scope| {
            use std::sync::mpsc::channel;
            let (opened, ready) = channel();
            let (release, resume) = channel();
            let (started, clearing) = channel();
            let (s, f, paths) = (&state, &folder, &catalog);
            let reader = scope.spawn(move || {
                AFTER_OPEN.set(Some(Box::new(move || {
                    opened.send(()).unwrap();
                    resume.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
                })));
                gallery_page(s, f, paths, [80, 45], GALLERY_BITMAP_BUDGET).unwrap()
            });
            ready.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            assert!(GALLERY_IO.try_lock().is_err());
            assert_eq!(visit(s, f, true, |_, _| Ok(())).unwrap_err().raw_os_error(), Some(32));
            let deletion = scope.spawn(move || {
                started.send(()).unwrap();
                clear_selected(s, f, paths)
            });
            clearing.recv().unwrap();
            release.send(()).unwrap();
            assert_eq!(reader.join().unwrap().len(), 2);
            assert_eq!(deletion.join().unwrap().unwrap(), 2);
        });
        assert!(!old.exists() && !new.exists());
        assert!(list(&state, &folder).unwrap().is_empty());
        assert_eq!(fs::read(camera).unwrap(), png);
        drop(locked);
        assert_eq!(fs::read(stranger_png).unwrap(), png);
        assert_eq!(fs::read(stranger_bmp).unwrap(), legacy);
    }
}
