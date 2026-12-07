//! One gallery per preferences window, confined to its UI thread.
use std::{
    cell::RefCell,
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::DeleteObject,
        UI::{Input::KeyboardAndMouse::VK_RETURN, WindowsAndMessaging::*},
    },
    core::w,
};
const FIRST: usize = 600;
const PAGE: usize = 6;
struct Tile {
    hwnd: HWND,
    bitmap: HANDLE,
    id: usize,
}
impl Drop for Tile {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}
struct Gallery {
    dpi: u32,
    parent: HWND,
    paths: Vec<PathBuf>,
    page: usize,
    tiles: Vec<Tile>,
}
thread_local! {static CURRENT:RefCell<Option<Gallery>>=const{RefCell::new(None)};}
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut s: Vec<_> = path.as_os_str().encode_wide().collect();
    if s.contains(&0)
        || !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("bmp"))
    {
        return Err(io::Error::other("Требуется полный путь BMP"));
    }
    s.push(0);
    Ok(s)
}
impl Gallery {
    fn build(parent: HWND, paths: Vec<PathBuf>, page: usize, dpi: u32) -> io::Result<Self> {
        let mut g = Self {
            dpi,
            parent,
            paths,
            page,
            tiles: vec![],
        };
        let start = page * PAGE;
        for i in start..(start + PAGE).min(g.paths.len()) {
            let n = i - start;
            let name = g.paths[i]
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let file = wide(&g.paths[i])?;
            let hwnd = g.add(
                n,
                &name,
                [
                    16 + (n % 3) as i32 * 140,
                    260 + (n / 3) as i32 * 59,
                    132,
                    55,
                ],
                BS_BITMAP as u32,
            )?;
            // Load an owned scaled bitmap, never LR_SHARED. Windows copies no bitmap ownership to BUTTON.
            let scale = |v| super::panel::scale(v, dpi);
            // Our top-down BMPs have a 40-byte BITMAPINFOHEADER. Fit without stretching.
            use std::io::Read;
            let mut header = [0u8; 26];
            std::fs::File::open(&g.paths[i])?.read_exact(&mut header)?;
            let width = i32::from_le_bytes(header[18..22].try_into().unwrap());
            let height = i32::from_le_bytes(header[22..26].try_into().unwrap()).unsigned_abs();
            if &header[..2] != b"BM" || width <= 0 || height == 0 {
                return Err(io::Error::other("Некорректные размеры BMP"));
            }
            let factor = (f64::from(scale(120)) / f64::from(width))
                .min(f64::from(scale(45)) / f64::from(height));
            let bitmap = unsafe {
                LoadImageW(
                    null_mut(),
                    file.as_ptr(),
                    IMAGE_BITMAP,
                    (f64::from(width) * factor).round().max(1.0) as i32,
                    (f64::from(height) * factor).round().max(1.0) as i32,
                    LR_LOADFROMFILE | LR_CREATEDIBSECTION,
                )
            };
            if bitmap.is_null() {
                return Err(io::Error::last_os_error());
            }
            g.tiles.last_mut().unwrap().bitmap = bitmap;
            unsafe {
                SendMessageW(hwnd, BM_SETIMAGE, IMAGE_BITMAP as usize, bitmap as isize);
            }
        }
        if g.paths.is_empty() {
            let text = if super::STATE.with_borrow(|s| s.draft_folder.is_some()) {
                "Черновиков пока нет."
            } else {
                "Выберите папку для просмотра черновиков."
            };
            g.add(8, text, [16, 260, 406, 32], 0)?;
        }
        if page > 0 {
            g.add(6, "Назад", [16, 380, 100, 30], 0)?;
        }
        if start + PAGE < g.paths.len() {
            g.add(7, "Далее", [156, 380, 100, 30], 0)?;
        }
        Ok(g)
    }
    fn add(&mut self, index: usize, text: &str, rect: [i32; 4], style: u32) -> io::Result<HWND> {
        let label: Vec<_> = text.encode_utf16().chain([0]).collect();
        let dpi = self.dpi;
        let [x, y, w, h] = rect.map(|n| super::panel::scale(n, dpi));
        let id = FIRST + index;
        let (class, tab) = if index == 8 {
            (w!("STATIC"), 0)
        } else {
            (w!("BUTTON"), WS_TABSTOP)
        };
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class,
                label.as_ptr(),
                WS_CHILD | WS_VISIBLE | tab | style,
                x,
                y - GetScrollPos(self.parent, SB_VERT),
                w,
                h,
                self.parent,
                id as HMENU,
                null_mut(),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Borrow the same DPI-scaled Segoe UI font as the count in this card.
        unsafe {
            let font = SendMessageW(GetDlgItem(self.parent, 24), WM_GETFONT, 0, 0);
            if font != 0 {
                SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
            }
        }
        self.tiles.push(Tile {
            hwnd,
            id,
            bitmap: null_mut(),
        });
        Ok(hwnd)
    }
}
fn replace(hwnd: HWND, paths: Vec<PathBuf>, page: usize) -> io::Result<()> {
    // Build while old handles are live so their identities cannot alias the next page.
    let dpi = CURRENT
        .with_borrow(|c| c.as_ref().filter(|g| g.parent == hwnd).map(|g| g.dpi))
        .unwrap_or_else(|| super::preferences::layout_dpi(hwnd));
    replace_at(hwnd, paths, page, dpi)
}
fn replace_at(hwnd: HWND, paths: Vec<PathBuf>, page: usize, dpi: u32) -> io::Result<()> {
    let next = Gallery::build(hwnd, paths, page, dpi)?;
    let old = CURRENT.with_borrow_mut(Option::take);
    drop(old);
    CURRENT.with_borrow_mut(|c| *c = Some(next));
    Ok(())
}
pub(super) fn rebuild_for_dpi(hwnd: HWND, dpi: u32) -> io::Result<()> {
    let focus = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() };
    let current = CURRENT.with_borrow(|c| {
        c.as_ref().filter(|g| g.parent == hwnd).map(|g| {
            (
                g.paths.clone(),
                g.page,
                g.tiles.iter().find(|t| t.hwnd == focus).map(|t| t.id),
            )
        })
    });
    if let Some((paths, page, focused)) = current {
        replace_at(hwnd, paths, page, dpi)?;
        if let Some(id) = focused {
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(GetDlgItem(
                    hwnd, id as i32,
                ));
            }
        }
    }
    Ok(())
}
pub(super) fn refresh(hwnd: HWND, paths: &[PathBuf]) -> io::Result<()> {
    let existing = CURRENT.with_borrow(|c| {
        c.as_ref().filter(|g| g.parent == hwnd).map(|g| {
            let same_folder = g
                .paths
                .first()
                .zip(paths.first())
                .is_some_and(|(a, b)| a.parent() == b.parent());
            let page = if same_folder {
                g.page.min(paths.len().saturating_sub(1) / PAGE)
            } else {
                0
            };
            (g.paths == paths, page)
        })
    });
    if existing.is_some_and(|p| p.0) {
        if paths.is_empty() {
            let title = if super::STATE.with_borrow(|s| s.draft_folder.is_some()) {
                w!("Черновиков пока нет.")
            } else {
                w!("Выберите папку для просмотра черновиков.")
            };
            unsafe {
                SetDlgItemTextW(hwnd, 608, title);
            }
        }
        return Ok(());
    }
    replace(hwnd, paths.to_vec(), existing.map_or(0, |p| p.1))
}
pub(super) fn destroy(hwnd: HWND) {
    let old = CURRENT.with_borrow_mut(|c| {
        if c.as_ref().is_some_and(|g| g.parent == hwnd) {
            c.take()
        } else {
            None
        }
    });
    drop(old);
}
fn open(hwnd: HWND, path: &Path) -> io::Result<()> {
    let folder = super::STATE.with_borrow(|s| s.draft_folder.clone());
    let folder = folder.ok_or_else(|| io::Error::other("Папка отключена"))?;
    if !super::drafts::list(&super::settings::settings_dir()?, &folder)?
        .iter()
        .any(|p| p == path)
    {
        return Err(io::Error::other("Черновик больше не доступен"));
    }
    let filename = wide(path)?;
    #[cfg(test)]
    {
        TEST_OPEN.with_borrow_mut(|out| out.push(path.to_owned()));
        let _ = (filename, hwnd);
        Ok(())
    }
    #[cfg(not(test))]
    {
        let status = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                hwnd,
                w!("open"),
                filename.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if status <= 32 {
            Err(io::Error::other(format!(
                "Не удалось открыть черновик ({status})"
            )))
        } else {
            Ok(())
        }
    }
}
#[cfg(test)]
thread_local! {static TEST_OPEN:RefCell<Vec<PathBuf>>=const{RefCell::new(vec![])};}
pub(super) fn command(hwnd: HWND, id: usize, source: HWND) -> bool {
    if !(FIRST..FIRST + 8).contains(&id) {
        return false;
    }
    let action = CURRENT.with_borrow(|c| {
        let g = c.as_ref()?;
        if g.parent != hwnd || !g.tiles.iter().any(|t| t.id == id && t.hwnd == source) {
            return None;
        }
        let n = id - FIRST;
        Some(if n < PAGE {
            Ok(g.paths[g.page * PAGE + n].clone())
        } else {
            Err((
                g.paths.clone(),
                if n == 6 { g.page - 1 } else { g.page + 1 },
            ))
        })
    });
    let res = match action {
        None => return true,
        Some(Ok(p)) => open(hwnd, &p),
        Some(Err((paths, page))) => replace(hwnd, paths, page),
    };
    if let Err(e) = res {
        // Reconcile stale files before displaying the error, without resetting the path editor.
        let error = match super::preferences::refresh(hwnd) {
            Ok(()) => e,
            Err(refresh) => io::Error::other(format!("{e}; обновление списка: {refresh}")),
        };
        super::show_error(hwnd, "Предпросмотр черновиков", &error);
    }
    true
}
pub(super) fn key(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN || msg.wParam != VK_RETURN as usize {
        return false;
    }
    let target = CURRENT.with_borrow(|c| {
        let g = c.as_ref()?;
        let t = g
            .tiles
            .iter()
            .find(|t| t.hwnd == msg.hwnd && t.id < FIRST + 8)?;
        Some((g.parent, t.id))
    });
    target.is_some_and(|(h, id)| command(h, id, msg.hwnd))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_pages_open_exact_bmp_and_reject_old_controls() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let root = std::env::temp_dir().join(format!(
            "highlight-gallery-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let db = root.join("private");
        let a = root.join("тест A");
        let b = root.join("тест B");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        super::super::settings::TEST_DIR.replace(Some(db.clone()));
        super::super::STATE.with_borrow_mut(|s| s.draft_folder = Some(a.clone()));
        let paths: Vec<_> = (0..7)
            .map(|n| super::super::drafts::save(&db, &a, 2, 2, &[0x992211 + n; 4]).unwrap())
            .collect();
        let one = super::super::drafts::save(&db, &b, 2, 2, &[0x123456; 4]).unwrap();
        // Hidden parent; messages go only to controls created by this test.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        refresh(hwnd, &paths).unwrap();
        let child = |id| unsafe { GetDlgItem(hwnd, id) };
        let first = child(600);
        let second = child(601);
        // Read a pixel of each button's assigned bitmap in a private memory DC.
        let tile_color = |tile| unsafe {
            use windows_sys::Win32::Graphics::Gdi::*;
            let bitmap = SendMessageW(tile, BM_GETIMAGE, IMAGE_BITMAP as usize, 0) as HBITMAP;
            assert!(!bitmap.is_null());
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let old = SelectObject(dc, bitmap);
            assert!(!old.is_null());
            let color = GetPixel(dc, 0, 0);
            SelectObject(dc, old);
            DeleteDC(dc);
            color
        };
        assert_eq!(tile_color(first), 0x112299);
        assert_eq!(tile_color(second), 0x122299);
        // Intercept only this hidden parent's WM_COMMAND; exercise the actual button click.
        unsafe extern "system" fn clicked(
            h: HWND,
            m: u32,
            wp: WPARAM,
            lp: LPARAM,
            _: usize,
            _: usize,
        ) -> LRESULT {
            if m == WM_COMMAND
                && wp >> 16 == BN_CLICKED as usize
                && command(h, wp & 0xffff, lp as HWND)
            {
                return 0;
            }
            unsafe { windows_sys::Win32::UI::Shell::DefSubclassProc(h, m, wp, lp) }
        }
        assert_ne!(
            unsafe { windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(clicked), 1, 0) },
            0
        );
        unsafe {
            SendMessageW(second, BM_CLICK, 0, 0);
        }
        command(hwnd, 607, child(607));
        assert!(child(601).is_null());
        command(hwnd, 600, first);
        let enter = |h| {
            key(&MSG {
                hwnd: h,
                message: WM_KEYDOWN,
                wParam: VK_RETURN as usize,
                ..Default::default()
            })
        };
        assert!(!enter(first));
        assert!(enter(child(600)));
        assert_eq!(TEST_OPEN.take(), vec![paths[1].clone(), paths[6].clone()]);
        for dpi in [216, 96, 216] {
            rebuild_for_dpi(hwnd, dpi).unwrap();
            let tile = child(600);
            assert!(child(601).is_null());
            assert!(!child(606).is_null());
            unsafe {
                use windows_sys::Win32::Graphics::Gdi::*;
                let mut r = RECT::default();
                assert_ne!(GetWindowRect(tile, &mut r), 0);
                let scale = |v| super::super::panel::scale(v, dpi);
                assert_eq!(
                    (r.right - r.left, r.bottom - r.top),
                    (scale(132), scale(55))
                );
                let mut bitmap = BITMAP::default();
                assert!(
                    GetObjectW(
                        SendMessageW(tile, BM_GETIMAGE, IMAGE_BITMAP as usize, 0) as HBITMAP,
                        size_of::<BITMAP>() as i32,
                        (&mut bitmap as *mut BITMAP).cast()
                    ) > 0
                );
                assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (scale(45), scale(45)));
                assert_eq!(tile_color(tile), 0x172299);
            }
        }

        let mut expanded = paths.clone();
        expanded.push(super::super::drafts::save(&db, &a, 2, 2, &[0x445566; 4]).unwrap());
        refresh(hwnd, &expanded).unwrap();
        assert!(enter(child(601)));
        assert_eq!(TEST_OPEN.take(), vec![expanded[7].clone()]);
        refresh(hwnd, &expanded[..6]).unwrap();
        assert!(child(606).is_null());
        assert!(enter(child(600)));
        assert_eq!(TEST_OPEN.take(), vec![paths[0].clone()]);
        refresh(hwnd, &paths).unwrap();
        command(hwnd, 607, child(607));
        let last = child(600);
        super::super::STATE.with_borrow_mut(|s| s.draft_folder = Some(b.clone()));
        refresh(hwnd, std::slice::from_ref(&one)).unwrap();
        command(hwnd, 600, last);
        assert!(enter(child(600)));
        assert_eq!(TEST_OPEN.take(), vec![one.clone()]);
        fs::remove_file(&one).unwrap();
        super::super::TEST_ERRORS.replace(Some(vec![]));
        assert!(enter(child(600)));
        assert!(TEST_OPEN.take().is_empty());
        let errors = super::super::TEST_ERRORS.take().unwrap();
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].contains("Черновик больше не доступен"),
            "{errors:?}"
        );
        assert!(child(600).is_null());
        assert!(!child(608).is_null());
        destroy(hwnd);
        assert!(child(608).is_null());
        unsafe {
            DestroyWindow(hwnd);
        }
        super::super::settings::TEST_DIR.take();
        super::super::STATE.with_borrow_mut(|s| s.draft_folder = None);
        fs::remove_dir_all(root).unwrap();
    }
}
