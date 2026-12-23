//! Save, metadata and model checks, on files made here in a temporary folder.

use crate::formats::{self, OutFmt};
use crate::{meta, save, settings::Settings};
use image::{Rgba, RgbaImage};
use std::fs;
use std::path::{Path, PathBuf};

/// A folder that goes away with the test.
pub struct Tmp(pub PathBuf);
impl Tmp {
    pub fn new(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("nbp-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    pub fn file(&self, name: &str, b: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, b).unwrap();
        p
    }
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| formats::file_name(&e.unwrap().path()))
            .collect();
        v.sort();
        v
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn picture(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 5) as u8, (y * 7) as u8, 90, 255]))
}

const GIF1: &[u8] = b"\x2C\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";

fn gif(frames: usize, extra: &[u8]) -> Vec<u8> {
    let mut b = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xFF\xFF\xFF".to_vec();
    b.extend_from_slice(extra);
    (0..frames).for_each(|_| b.extend_from_slice(GIF1));
    b.push(0x3B);
    b
}

#[test]
fn replace_is_all_or_nothing() {
    let t = Tmp::new("atomic");
    let p = t.file("a.jpg", b"original");
    let r = save::replace(&p, |f| {
        std::io::Write::write_all(f, b"half of the new fi")?;
        Err(std::io::ErrorKind::StorageFull.into())
    });
    assert_eq!(r.unwrap_err().to_string(), "the disk is full");
    assert_eq!(fs::read(&p).unwrap(), b"original");
    assert_eq!(t.names(), ["a.jpg"], "no leftovers");

    save::replace(&p, |f| std::io::Write::write_all(f, b"new")).unwrap();
    assert_eq!(fs::read(&p).unwrap(), b"new");
    assert_eq!(t.names(), ["a.jpg"], "no leftovers");
}

#[cfg(windows)]
#[test]
fn a_busy_file_is_retried_and_then_reported() {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let t = Tmp::new("busy");
    let p = t.0.join("a.png");
    formats::save(&picture(8, 8), &p, OutFmt::Png).unwrap();
    let (before, created) = (
        fs::read(&p).unwrap(),
        fs::metadata(&p).unwrap().creation_time(),
    );
    // Others may read it, not replace it: what a sync or a virus scan does.
    let hold = |p: &Path| {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(p)
            .unwrap()
    };

    let lock = hold(&p);
    let e = save::save_over(&picture(9, 9), &p).unwrap_err();
    assert_eq!(e.to_string(), "another app is using the file");
    assert_eq!(fs::read(&p).unwrap(), before);
    assert_eq!(t.names(), ["a.png"]);
    drop(lock);

    let lock = hold(&p);
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        drop(lock);
    });
    save::save_over(&picture(9, 9), &p).unwrap();
    release.join().unwrap();
    assert_eq!(formats::load(&p).unwrap().dimensions(), (9, 9));
    assert_eq!(
        fs::metadata(&p).unwrap().creation_time(),
        created,
        "the creation date stays"
    );
}

#[test]
fn read_only_files_and_missing_folders() {
    let t = Tmp::new("readonly");
    let p = t.0.join("a.png");
    formats::save(&picture(8, 8), &p, OutFmt::Png).unwrap();
    let before = fs::read(&p).unwrap();
    let mut perm = fs::metadata(&p).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&p, perm.clone()).unwrap();
    let s = save::save_over(&picture(9, 9), &p).unwrap();
    assert_eq!(fs::read(&p).unwrap(), before);
    assert_eq!(formats::file_name(&s.path), "a (edited).png");
    assert!(s.note.unwrap().contains("read-only"));
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    fs::set_permissions(&p, perm).unwrap();

    let e = save::save_over(&picture(9, 9), &t.0.join("gone").join("a.png")).unwrap_err();
    assert_eq!(e.to_string(), "the folder is gone");
}

#[test]
fn animations_are_never_overwritten() {
    let t = Tmp::new("anim");
    let two = gif(2, b"");
    let p = t.file("cat.gif", &two);
    let s = save::save_over(&picture(4, 4), &p).unwrap();
    assert_eq!(fs::read(&p).unwrap(), two);
    assert_eq!(formats::file_name(&s.path), "cat (first frame).gif");
    assert!(s.note.unwrap().contains("is an animation"));
    assert_eq!(formats::load(&s.path).unwrap().dimensions(), (4, 4));
    // By content, not by name.
    let p = t.file("cat.png", &two);
    save::save_over(&picture(4, 4), &p).unwrap();
    assert_eq!(fs::read(&p).unwrap(), two);
    // One frame is an ordinary picture; its comment stays.
    let p = t.file("dog.gif", &gif(1, b"\x21\xFE\x05hello\0"));
    let s = save::save_over(&picture(4, 4), &p).unwrap();
    assert_eq!((s.path, s.note), (p.clone(), None));
    assert!(fs::read(&p).unwrap().windows(5).any(|w| w == b"hello"));
}

/// A 30 × 20 JPEG with big-endian EXIF: camera "Cam", orientation 6, pixel
/// dimensions, a thumbnail.
pub fn phone_jpeg() -> Vec<u8> {
    let mut e = b"MM\0\x2A\0\0\0\x08".to_vec();
    let ent = |e: &mut Vec<u8>, tag: u16, typ: u16, n: u32, v: [u8; 4]| {
        e.extend(tag.to_be_bytes());
        e.extend(typ.to_be_bytes());
        e.extend(n.to_be_bytes());
        e.extend(v);
    };
    e.extend([0, 3]);
    ent(&mut e, 0x010F, 2, 4, *b"Cam\0");
    ent(&mut e, 0x0112, 3, 1, [0, 6, 0, 0]);
    ent(&mut e, 0x8769, 4, 1, 50u32.to_be_bytes());
    e.extend(80u32.to_be_bytes()); // the thumbnail's directory
    assert_eq!(e.len(), 50);
    e.extend([0, 2]);
    ent(&mut e, 0xA002, 3, 1, [0, 30, 0, 0]);
    ent(&mut e, 0xA003, 3, 1, [0, 20, 0, 0]);
    e.extend([0; 4]);
    assert_eq!(e.len(), 80);
    e.extend([0, 2]);
    ent(&mut e, 0x0201, 4, 1, 110u32.to_be_bytes());
    ent(&mut e, 0x0202, 4, 1, 9u32.to_be_bytes());
    e.extend([0; 4]);
    e.extend(b"THUMBNAIL");

    let mut plain = std::io::Cursor::new(Vec::new());
    formats::encode(&picture(30, 20), OutFmt::Jpg, &mut plain).unwrap();
    let plain = plain.into_inner();
    let mut b = plain[..2].to_vec();
    b.extend([0xFF, 0xE1]);
    b.extend((e.len() as u16 + 8).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(&e);
    b.extend(&plain[2..]);
    b
}

#[test]
fn a_jpeg_keeps_its_exif_upright_and_without_the_old_thumbnail() {
    let t = Tmp::new("jpeg");
    let p = t.file("a.jpg", &phone_jpeg());

    let shown = formats::load(&p).unwrap();
    assert_eq!(shown.dimensions(), (20, 30), "turned by its orientation");
    for _ in 0..2 {
        let s = save::save_over(&shown, &p).unwrap();
        assert_eq!(s.note, None);
        assert_eq!(
            formats::load(&p).unwrap().dimensions(),
            (20, 30),
            "not turned again"
        );
    }
    let b = fs::read(&p).unwrap();
    let at = b.windows(6).position(|w| w == b"Exif\0\0").unwrap() + 6;
    let x = &b[at..];
    assert_eq!(&x[18..22], b"Cam\0");
    assert_eq!(&x[30..32], [0, 1], "orientation is now upright");
    assert_eq!(&x[46..50], [0; 4], "the thumbnail is unlinked");
    assert_eq!(
        (&x[60..64], &x[72..76]),
        (&20u32.to_be_bytes()[..], &30u32.to_be_bytes()[..])
    );
    assert!(
        !b.windows(9).any(|w| w == b"THUMBNAIL"),
        "and its picture is gone"
    );
}

#[test]
fn motion_photos_are_never_overwritten() {
    let t = Tmp::new("motion");
    let p = t.0.join("a.jpg");
    formats::save(&picture(16, 16), &p, OutFmt::Jpg).unwrap();
    assert!(meta::extra_content(&fs::read(&p).unwrap()).is_none());
    let mut b = fs::read(&p).unwrap();
    b.extend(b"\0\0\0\x18ftypmp42 and then the video");
    fs::write(&p, &b).unwrap();
    let s = save::save_over(&picture(8, 8), &p).unwrap();
    assert_eq!(fs::read(&p).unwrap(), b);
    assert_eq!(formats::file_name(&s.path), "a (still).jpg");
}

fn has(p: &Path, what: &[u8]) -> bool {
    fs::read(p).unwrap().windows(what.len()).any(|w| w == what)
}

/// Pixels only, unless the setting says otherwise.
#[test]
fn exports_carry_metadata_only_when_asked() {
    use crate::batch::{Job, process};
    for keep in [false, true] {
        for f in OutFmt::all() {
            let t = Tmp::new(&format!("export{keep}{}", f.ext()));
            let p = t.file("a.jpg", &phone_jpeg());
            let note = process(&p, Job::Convert(f), keep).unwrap();
            assert_eq!(t.names().len(), 2, "no leftovers");
            let out = formats::list_images(&t.0).into_iter().find(|o| *o != p);
            let out = out.unwrap_or_else(|| t.0.join("a.pdf"));
            let room = matches!(
                f,
                OutFmt::Jpg | OutFmt::Png | OutFmt::Webp | OutFmt::Avif | OutFmt::Tiff
            );
            assert_eq!(has(&out, b"Cam\0"), keep && room, "{f:?} {keep}");
            assert!(!has(&out, b"THUMBNAIL"));
            assert_eq!(note.is_some(), keep && !room, "{f:?} {keep}: {note:?}");
            if let Some(n) = note {
                assert!(n.contains("date, camera, location"), "{n}");
            }
            if keep && matches!(f, OutFmt::Jpg | OutFmt::Png | OutFmt::Webp | OutFmt::Tiff) {
                assert_eq!(formats::load(&out).unwrap().dimensions(), (20, 30));
            }
            assert_eq!(
                fs::read(&p).unwrap(),
                phone_jpeg(),
                "the original is untouched"
            );
        }
    }
}

#[test]
fn an_export_says_when_the_metadata_is_out_of_reach() {
    let t = Tmp::new("exportgone");
    let export = |name: &str| {
        let out = t.0.join("out.png");
        save::export(
            &picture(8, 8),
            Some(&t.0.join(name)),
            &out,
            OutFmt::Png,
            true,
        )
        .unwrap()
    };
    assert!(export("gone.jpg").unwrap().contains("can't be read"));
    t.file("a.raf", b"FUJIFILMCCD-RAW and so on");
    assert!(export("a.raf").unwrap().contains("date, camera, location"));
    let out = t.0.join("pasted.png");
    let r = save::export(&picture(8, 8), None, &out, OutFmt::Png, true);
    assert_eq!(r.unwrap(), None);
}

/// RAW files often have more maker notes than fit in a JPEG.
#[test]
fn big_maker_notes_dont_cost_the_rest_of_the_exif() {
    let mut e = b"II\x2A\0\x08\0\0\0".to_vec();
    let ent = |e: &mut Vec<u8>, tag: u16, typ: u16, n: u32, v: [u8; 4]| {
        e.extend(tag.to_le_bytes());
        e.extend(typ.to_le_bytes());
        e.extend(n.to_le_bytes());
        e.extend(v);
    };
    e.extend([2, 0]);
    ent(&mut e, 0x010F, 2, 4, *b"Cam\0");
    ent(&mut e, 0x8769, 4, 1, 38u32.to_le_bytes());
    e.extend([0; 4]);
    assert_eq!(e.len(), 38);
    e.extend([2, 0]);
    ent(&mut e, 0x9000, 7, 4, *b"0232");
    ent(&mut e, 0x927C, 7, 70_000, 68u32.to_le_bytes());
    e.extend([0; 4]);
    assert_eq!(e.len(), 68);
    e.resize(e.len() + 70_000, 7);

    let t = Tmp::new("makernote");
    let p = t.file("a.tif", &e);
    let out = t.0.join("a.jpg");
    let note = save::export(&picture(8, 8), Some(&p), &out, OutFmt::Jpg, true).unwrap();
    assert!(has(&out, b"Cam\0") && has(&out, b"0232"));
    assert_eq!(
        note.unwrap(),
        "This couldn't be kept: the camera maker's private notes"
    );
}

#[test]
fn the_setting_is_off_until_it_clearly_says_on() {
    let t = Tmp::new("settings");
    let s = Settings::new(&t.0.join("new folder"));
    assert!(!s.preserve_metadata());
    s.set_preserve_metadata(true).unwrap();
    assert!(s.preserve_metadata());
    s.set_preserve_metadata(false).unwrap();
    assert!(!s.preserve_metadata());
    for (text, on) in [
        ("", false),
        ("preserve_metadata", false),
        ("preserve_metadata=yes", false),
        ("\u{0}\u{1}", false),
        (" preserve_metadata = true \r\n", true),
    ] {
        t.file("settings.txt", text.as_bytes());
        assert_eq!(Settings::new(&t.0).preserve_metadata(), on, "{text:?}");
    }
}

/// Checked from outside by dev scripts: saves every file in NBP_SAVE_DIR over itself.
#[test]
#[ignore]
fn save_every_file_in_a_folder() {
    let dir = PathBuf::from(std::env::var("NBP_SAVE_DIR").unwrap());
    for p in formats::list_images(&dir) {
        let r = formats::load(&p)
            .and_then(|img| save::save_over(&image::imageops::flip_horizontal(&img), &p));
        match r {
            Ok(s) => println!(
                "{} -> {} | {}",
                formats::file_name(&p),
                formats::file_name(&s.path),
                s.note.unwrap_or_default()
            ),
            Err(e) => println!("{} -> ERROR {e:#}", formats::file_name(&p)),
        }
    }
}

#[test]
fn a_cut_out_saved_as_jpeg_says_that_transparency_is_gone() {
    let t = Tmp::new("cutout");
    let p = t.0.join("a.jpg");
    formats::save(&picture(8, 8), &p, OutFmt::Jpg).unwrap();
    let mut cut = picture(8, 8);
    cut.put_pixel(0, 0, Rgba([0; 4]));
    assert!(
        save::save_over(&cut, &p)
            .unwrap()
            .note
            .unwrap()
            .contains("transparency")
    );
}
