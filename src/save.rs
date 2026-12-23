//! Save (Ctrl+S): write an edited photo back over its original without putting
//! the original at risk. The new file is written completely, next to the old
//! one, before it takes its place; and a file that holds more than the edited
//! picture (an animation, pages, layers, a motion photo's video) is never
//! overwritten at all.

use crate::formats::{self, OutFmt};
use crate::meta::{self, Meta};
use anyhow::{Context, Result, anyhow};
use image::RgbaImage;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug)]
pub struct Saved {
    /// Where the edit is now. Not always the original's path.
    pub path: PathBuf,
    /// Something the user should know.
    pub note: Option<String>,
}

/// Save `img`, an edit of the photo at `path`.
pub fn save_over(img: &RgbaImage, path: &Path) -> Result<Saved> {
    let name = formats::file_name(path);
    // Through a link, change the photo it points to, not the link.
    let target = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    };
    let original = match fs::read(&target) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(e)
                .with_context(|| format!("{name} can't be read"))
                .map_err(plain);
        }
    };
    let (w, h) = img.dimensions();
    let mut m = read_meta(original.as_deref().unwrap_or(&[]), path, w, h);

    let Some(fmt) = OutFmt::from_path(path) else {
        let bytes = m.encode(img, OutFmt::Png)?;
        let out = write_beside(path, None, "png", &bytes)?;
        let kind = formats::ext_of(path).to_uppercase();
        return Ok(Saved {
            path: out,
            note: Some(format!(
                "{kind} files can't be written, so {name} is unchanged"
            )),
        });
    };
    let bytes = m.encode(img, fmt)?;
    if matches!(fmt, OutFmt::Jpg | OutFmt::Ppm) && !formats::is_opaque(img) {
        m.lost.push("transparency (it is white now)");
    }

    let readonly = fs::metadata(&target)
        .map(|m| m.permissions().readonly())
        .unwrap_or(false);
    let beside = match original.as_deref().and_then(meta::extra_content) {
        Some(x) => Some((x.what, x.suffix)),
        None if readonly => Some(("is read-only", "edited")),
        None => None,
    };
    if let Some((what, suffix)) = beside {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        let out = write_beside(path, Some(suffix), &ext, &bytes)?;
        return Ok(Saved {
            path: out,
            note: Some(format!("{name} {what}, so it was left as it is")),
        });
    }

    replace(&target, |f| f.write_all(&bytes))?;
    let note = if original.is_none() {
        Some("The original was gone, so its date, camera and location couldn't be kept".to_string())
    } else if m.lost.is_empty() {
        None
    } else {
        Some(format!("This couldn't be kept: {}", m.lost.join(", ")))
    };
    Ok(Saved {
        path: path.to_path_buf(),
        note,
    })
}

/// Metadata of the file `b`, once at `path`. Some camera formats keep it where we
/// can't read it; that counts as lost, not as absent.
fn read_meta(b: &[u8], path: &Path, w: u32, h: u32) -> Meta {
    const UNREADABLE: &[&str] = &["cr3", "raf", "rw2", "orf", "jxr", "wdp", "jxl"];
    let mut m = Meta::read(b, w, h);
    if !b.is_empty() && UNREADABLE.contains(&formats::ext_of(path).as_str()) {
        m.exif_missing();
    }
    m
}

/// Write an export of the photo at `src` (a pasted picture has none) to `out`, a
/// name already reserved for it. Only with `keep` does the copy get the photo's metadata. Returns what of
/// it couldn't be kept, for the user.
pub fn export(
    img: &RgbaImage,
    src: Option<&Path>,
    out: &Path,
    fmt: OutFmt,
    keep: bool,
) -> Result<Option<String>> {
    let r = match src {
        Some(src) if keep => export_with_metadata(img, src, out, fmt),
        _ => formats::save(img, out, fmt).map(|_| None),
    };
    r.inspect_err(|_| formats::release(out))
}

fn export_with_metadata(
    img: &RgbaImage,
    src: &Path,
    out: &Path,
    fmt: OutFmt,
) -> Result<Option<String>> {
    let original = fs::read(src);
    let unread = original.is_err();
    let (w, h) = img.dimensions();
    let mut m = read_meta(&original.unwrap_or_default(), src, w, h);
    let bytes = m.encode(img, fmt)?;
    replace(out, |f| f.write_all(&bytes))?;
    let lost = m.lost_metadata();
    Ok(if unread {
        Some("The original can't be read, so its metadata couldn't be kept".into())
    } else if lost.is_empty() {
        None
    } else {
        Some(format!("This couldn't be kept: {}", lost.join(", ")))
    })
}

/// Save a picture that never had a file.
pub fn save_new(img: &RgbaImage, path: &Path) -> Result<Saved> {
    let bytes = Meta::read(&[], 0, 0).encode(img, OutFmt::Png)?;
    Ok(Saved {
        path: write_beside(path, None, "png", &bytes)?,
        note: None,
    })
}

fn write_beside(path: &Path, suffix: Option<&str>, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into());
    let stem = suffix.map(|s| format!("{stem} ({s})")).unwrap_or(stem);
    let out = formats::unique_path(dir, &stem, ext);
    replace(&out, |f| f.write_all(bytes)).inspect_err(|_| formats::release(&out))?;
    Ok(out)
}

/// Write a file next to `path`, and only when all of it is safely on disk put it
/// in the place of `path`. On any failure `path` is as it was.
pub fn replace(path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".nbp-{}-{n}.tmp", std::process::id()));
    let r = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        write(&mut f)?;
        f.sync_all()?;
        drop(f);
        // A file that is being synced, indexed or scanned is often busy for a moment.
        let mut tries = 0;
        loop {
            match swap(&tmp, path) {
                Err(e) if busy(&e) && tries < 15 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
                r => return r,
            }
        }
    })();
    r.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        plain(e.into())
    })
}

fn busy(e: &io::Error) -> bool {
    // Sharing violation, lock violation, access denied, "unable to remove the replaced file".
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33 | 5 | 1175))
}

#[cfg(windows)]
fn swap(tmp: &Path, path: &Path) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
    use windows::core::HSTRING;
    if !path.exists() {
        return fs::rename(tmp, path);
    }
    // ReplaceFile keeps what a plain rename would lose: the creation date, the
    // permissions and the other streams. Without a backup name it can fail with
    // the original already gone, so give it one.
    let bak = tmp.with_extension("bak");
    let (p, t, b) = (
        HSTRING::from(path),
        HSTRING::from(tmp),
        HSTRING::from(bak.as_path()),
    );
    const IGNORE_MERGE_AND_ACL_ERRORS: REPLACE_FILE_FLAGS = REPLACE_FILE_FLAGS(2 | 4);
    let r = unsafe { ReplaceFileW(&p, &t, &b, IGNORE_MERGE_AND_ACL_ERRORS, None, None) };
    let Err(e) = r else {
        for _ in 0..10 {
            if fs::remove_file(&bak).is_ok() || !bak.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        return Ok(());
    };
    if !path.exists() && bak.exists() {
        fs::rename(&bak, path)?;
    }
    let e = io::Error::from_raw_os_error(e.code().0 & 0xFFFF);
    if busy(&e) {
        return Err(e);
    }
    // Some network drives don't support it.
    fs::rename(tmp, path)
}

#[cfg(not(windows))]
fn swap(tmp: &Path, path: &Path) -> io::Result<()> {
    if let Ok(m) = fs::metadata(path) {
        fs::set_permissions(tmp, m.permissions())?;
    }
    fs::rename(tmp, path)
}

/// Say what went wrong in words.
fn plain(e: anyhow::Error) -> anyhow::Error {
    let Some(io) = e.downcast_ref::<io::Error>() else {
        return e;
    };
    let why = match (io.kind(), io.raw_os_error()) {
        (_, Some(32 | 33)) if cfg!(windows) => "another app is using the file",
        (io::ErrorKind::PermissionDenied, _) => "no permission to write there",
        (io::ErrorKind::StorageFull, _) => "the disk is full",
        (io::ErrorKind::NotFound, _) => "the folder is gone",
        _ => return anyhow!("{e:#}"),
    };
    anyhow!("{why}")
}
