//! Only a clean Cargo output identical to the reviewed release and Preview may be launched.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ};

use super::need;

pub(super) struct Release {
    pub(super) exe: PathBuf,
    // Deny writes and replacement through launch and observation, not just while hashing.
    _pins: [File; 3],
}

pub(super) fn clean(exe: &Path) -> io::Result<()> {
    for name in ["settings", "drafts"] {
        match fs::symlink_metadata(exe.with_file_name(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(io::Error::other("probe would use existing data")),
        }
    }
    Ok(())
}

fn pin(path: &Path) -> io::Result<File> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut part = root.to_owned();
    for name in path.strip_prefix(root).map_err(io::Error::other)? {
        part.push(name);
        let meta = fs::symlink_metadata(&part)?;
        need(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "linked probe path",
        )?;
    }
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    need(file.metadata()?.is_file(), "not a file")?;
    Ok(file)
}

fn checked<R: Read>(
    unit: &str,
    expected: &str,
    open: impl Fn(&Path) -> io::Result<R>,
    check_clean: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<(PathBuf, [R; 3])> {
    need(
        unit.len() == 16 && unit.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid Cargo unit",
    )?;
    need(
        expected.len() == 64 && expected.bytes().all(|c| c.is_ascii_hexdigit()),
        "require full SHA-256",
    )?;
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    let exe = target
        .join("release/build/highlight")
        .join(unit)
        .join("out/highlight.exe");
    let verify = |path: &Path| -> io::Result<R> {
        let mut data = open(path)?;
        let mut hash = Sha256::new();
        let mut buf = [0; 32768];
        loop {
            let size = data.read(&mut buf)?;
            if size == 0 {
                break;
            }
            hash.update(&buf[..size]);
        }
        need(
            format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected),
            "release SHA-256 mismatch",
        )?;
        Ok(data)
    };
    let pins = [
        verify(&exe)?,
        verify(&target.join("release/highlight.exe"))?,
        verify(&target.join("local-preview/current/highlight.exe"))?,
    ];
    check_clean(&exe)?;
    Ok((exe, pins))
}

pub(super) fn current() -> io::Result<Release> {
    let unit = std::env::var("HIGHLIGHT_CARGO_UNIT").map_err(io::Error::other)?;
    let expected = std::env::var("HIGHLIGHT_RELEASE_SHA256").map_err(io::Error::other)?;
    let (exe, pins) = checked(&unit, &expected, pin, clean)?;
    Ok(Release { exe, _pins: pins })
}

#[test]
fn only_the_clean_matching_unit_reaches_launch() {
    let unit = "0123456789abcdef";
    let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let mut launches = Vec::new();
    let mut attempt = |unit: &str, sha: &str, bad: &str, dirty: bool| {
        let open = |path: &Path| -> io::Result<&'static [u8]> {
            if bad == "missing" {
                return Err(io::ErrorKind::NotFound.into());
            }
            if path.ends_with(bad) {
                return Ok(b"old");
            }
            Ok(b"abc")
        };
        checked(unit, sha, open, |_| need(!dirty, "data")).map(|(exe, _)| launches.push(exe))
    };
    for bad in [
        "missing",
        "out/highlight.exe",
        "release/highlight.exe",
        "current/highlight.exe",
    ] {
        assert!(attempt(unit, expected, bad, false).is_err());
    }
    assert!(attempt(unit, &"0".repeat(64), "none", false).is_err());
    assert!(attempt(unit, &expected[..8], "none", false).is_err());
    assert!(attempt("../bad", expected, "none", false).is_err());
    assert!(attempt(unit, expected, "none", true).is_err());
    attempt(unit, expected, "none", false).unwrap();
    assert_eq!(launches.len(), 1);
    assert!(
        launches[0].ends_with("target/release/build/highlight/0123456789abcdef/out/highlight.exe")
    );
}
