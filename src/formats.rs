//! Reading and writing image files. Every format the `image` crate supports is
//! handled in pure Rust; SVG goes through resvg; HEIC, AVIF, camera RAW and
//! JPEG XR fall back to the operating system's own decoders (Windows Imaging
//! Component on Windows, `sips` on macOS).

use anyhow::{anyhow, bail, Context, Result};
use image::codecs::{
    avif::AvifEncoder,
    bmp::BmpEncoder,
    gif::GifEncoder,
    ico::{IcoEncoder, IcoFrame},
    jpeg::JpegEncoder,
    png::PngEncoder,
    pnm::{PnmEncoder, PnmSubtype, SampleEncoding},
    qoi::QoiEncoder,
    tga::TgaEncoder,
    tiff::TiffEncoder,
};
use image::{imageops, DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, RgbImage, RgbaImage};
use std::fs;
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

/// Extensions we offer to open.
pub const READ_EXTS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "apng", "webp", "gif", "bmp", "dib", "tif", "tiff", "ico", "tga", "ppm",
    "pgm", "pbm", "pnm", "pam", "qoi", "hdr", "exr", "dds", "ff", "svg", "avif", "heic", "heif", "hif", "jxr", "wdp",
    "jxl", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "srw", "pef",
];

/// Extensions the OS decoder handles better than (or instead of) the image crate.
const SYSTEM_FIRST: &[&str] = &[
    "heic", "heif", "hif", "avif", "jxr", "wdp", "jxl", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "srw",
    "pef",
];

pub fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn is_image(p: &Path) -> bool {
    READ_EXTS.contains(&ext_of(p).as_str())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum OutFmt {
    Jpg,
    Png,
    Webp,
    Avif,
    Gif,
    Tiff,
    Bmp,
    Ico,
    Pdf,
    Tga,
    Qoi,
    Ppm,
}

impl OutFmt {
    pub const MAIN: [OutFmt; 9] =
        [OutFmt::Jpg, OutFmt::Png, OutFmt::Webp, OutFmt::Avif, OutFmt::Gif, OutFmt::Tiff, OutFmt::Bmp, OutFmt::Ico, OutFmt::Pdf];
    pub const MORE: [OutFmt; 3] = [OutFmt::Tga, OutFmt::Qoi, OutFmt::Ppm];

    pub fn all() -> impl Iterator<Item = OutFmt> {
        Self::MAIN.into_iter().chain(Self::MORE)
    }

    pub fn ext(self) -> &'static str {
        match self {
            OutFmt::Jpg => "jpg",
            OutFmt::Png => "png",
            OutFmt::Webp => "webp",
            OutFmt::Avif => "avif",
            OutFmt::Gif => "gif",
            OutFmt::Tiff => "tif",
            OutFmt::Bmp => "bmp",
            OutFmt::Ico => "ico",
            OutFmt::Pdf => "pdf",
            OutFmt::Tga => "tga",
            OutFmt::Qoi => "qoi",
            OutFmt::Ppm => "ppm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OutFmt::Jpg => "JPG",
            OutFmt::Png => "PNG",
            OutFmt::Webp => "WEBP",
            OutFmt::Avif => "AVIF",
            OutFmt::Gif => "GIF",
            OutFmt::Tiff => "TIFF",
            OutFmt::Bmp => "BMP",
            OutFmt::Ico => "ICO",
            OutFmt::Pdf => "PDF",
            OutFmt::Tga => "TGA",
            OutFmt::Qoi => "QOI",
            OutFmt::Ppm => "PPM",
        }
    }

    pub fn parse(s: &str) -> Option<OutFmt> {
        Some(match s.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => OutFmt::Jpg,
            "png" => OutFmt::Png,
            "webp" => OutFmt::Webp,
            "avif" => OutFmt::Avif,
            "gif" => OutFmt::Gif,
            "tif" | "tiff" => OutFmt::Tiff,
            "bmp" | "dib" => OutFmt::Bmp,
            "ico" => OutFmt::Ico,
            "pdf" => OutFmt::Pdf,
            "tga" => OutFmt::Tga,
            "qoi" => OutFmt::Qoi,
            "ppm" | "pnm" => OutFmt::Ppm,
            _ => return None,
        })
    }

    pub fn from_path(p: &Path) -> Option<OutFmt> {
        Self::parse(&ext_of(p))
    }
}

// ---------------------------------------------------------------- listing

/// Images directly inside `dir`, in natural name order (img2 before img10).
pub fn list_images(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file() && is_image(p)).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| natural_cmp(&file_name(a).to_lowercase(), &file_name(b).to_lowercase()));
    v
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let na = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let nb = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let (da, db) = (&a[..na], &b[..nb]);
                let ta = std::str::from_utf8(da).unwrap().trim_start_matches('0');
                let tb = std::str::from_utf8(db).unwrap().trim_start_matches('0');
                let o = ta.len().cmp(&tb.len()).then(ta.cmp(tb));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
                a = &a[na..];
                b = &b[nb..];
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(y);
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

// ---------------------------------------------------------------- loading

pub fn load(path: &Path) -> Result<RgbaImage> {
    let ext = ext_of(path);
    if ext == "svg" {
        return load_svg(path);
    }
    if SYSTEM_FIRST.contains(&ext.as_str()) {
        return match system_decode(path) {
            Ok(i) => Ok(i),
            Err(e) => load_with_image(path).map_err(|_| e),
        };
    }
    match load_with_image(path) {
        Ok(i) => Ok(i),
        Err(e) => system_decode(path).map_err(|e2| anyhow!("{e} (system decoder: {e2})")),
    }
}

fn load_with_image(path: &Path) -> Result<RgbaImage> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    reader.no_limits();
    let mut dec = reader.into_decoder()?;
    let orient = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec)?;
    img.apply_orientation(orient);
    Ok(img.into_rgba8())
}

fn load_svg(path: &Path) -> Result<RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let data = fs::read(path)?;
    let mut opt = usvg::Options::default();
    opt.resources_dir = path.parent().map(|p| p.to_path_buf());
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_data(&data, &opt)?;
    let size = tree.size();
    let longest = size.width().max(size.height()).max(1.0);
    let scale = (2048.0 / longest).clamp(1.0, 8.0);
    let (w, h) = ((size.width() * scale).ceil() as u32, (size.height() * scale).ceil() as u32);
    let mut pm = tiny_skia::Pixmap::new(w.max(1), h.max(1)).context("SVG too large")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
    let mut out = RgbaImage::new(pm.width(), pm.height());
    for (dst, src) in out.pixels_mut().zip(pm.pixels()) {
        let c = src.demultiply();
        *dst = image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(out)
}

#[cfg(windows)]
fn system_decode(path: &Path) -> Result<RgbaImage> {
    crate::wic::decode(path)
}

#[cfg(target_os = "macos")]
fn system_decode(path: &Path) -> Result<RgbaImage> {
    let tmp = std::env::temp_dir().join(format!("nbp-{}-{}.png", std::process::id(), rand_suffix()));
    let out = std::process::Command::new("sips")
        .args(["-s", "format", "png"])
        .arg(path)
        .arg("--out")
        .arg(&tmp)
        .output()?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp);
        bail!("macOS could not decode this file");
    }
    let r = load_with_image(&tmp);
    let _ = fs::remove_file(&tmp);
    r
}

#[cfg(target_os = "macos")]
fn rand_suffix() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_decode(_path: &Path) -> Result<RgbaImage> {
    bail!("unsupported format")
}

// ---------------------------------------------------------------- saving

/// Reserve a new file in `dir` named `stem.ext` ("stem (1).ext", ... if taken)
/// by creating it empty, so parallel workers and other processes never pick
/// the same name. Exports never overwrite anything.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    for i in 0..100_000u32 {
        let p = if i == 0 { dir.join(format!("{stem}.{ext}")) } else { dir.join(format!("{stem} ({i}).{ext}")) };
        match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(_) => return p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return p, // unwritable folder: let the save report the real error
        }
    }
    dir.join(format!("{stem}.{ext}"))
}

/// Remove a reserved export path after a failed save (only if still empty).
pub fn release(p: &Path) {
    if fs::metadata(p).map(|m| m.len() == 0).unwrap_or(false) {
        let _ = fs::remove_file(p);
    }
}

/// Where a one-click export of `src` to `fmt` goes: same folder, new extension.
pub fn export_path(src: &Path, fmt: OutFmt) -> PathBuf {
    let dir = src.parent().unwrap_or(Path::new("."));
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
    unique_path(dir, &stem, fmt.ext())
}

/// Write `img` to `path` atomically (temp file, then rename).
pub fn save(img: &RgbaImage, path: &Path, fmt: OutFmt) -> Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{}.{}-{n}.nbp-tmp", file_name(path), std::process::id()));
    let res = (|| -> Result<()> {
        let mut w = BufWriter::new(fs::File::create(&tmp)?);
        encode(img, fmt, &mut w)?;
        w.flush()?;
        Ok(())
    })();
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(())
}

pub fn is_opaque(img: &RgbaImage) -> bool {
    img.as_raw().chunks_exact(4).all(|p| p[3] == 255)
}

/// Composite onto white (for formats without transparency).
pub fn flatten(img: &RgbaImage) -> RgbImage {
    let mut out = RgbImage::new(img.width(), img.height());
    for (d, s) in out.pixels_mut().zip(img.pixels()) {
        let a = s[3] as u32;
        let f = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        *d = image::Rgb([f(s[0]), f(s[1]), f(s[2])]);
    }
    out
}

pub fn encode<W: Write + Seek>(img: &RgbaImage, fmt: OutFmt, w: &mut W) -> Result<()> {
    let (wd, ht) = img.dimensions();
    let opaque = is_opaque(img);
    let rgba = ExtendedColorType::Rgba8;
    let rgb = ExtendedColorType::Rgb8;
    match fmt {
        OutFmt::Jpg => {
            let f = flatten(img);
            JpegEncoder::new_with_quality(w, 92).write_image(f.as_raw(), wd, ht, rgb)?;
        }
        OutFmt::Png => {
            if opaque {
                PngEncoder::new(w).write_image(flatten(img).as_raw(), wd, ht, rgb)?;
            } else {
                PngEncoder::new(w).write_image(img.as_raw(), wd, ht, rgba)?;
            }
        }
        OutFmt::Webp => {
            if wd > 16383 || ht > 16383 {
                bail!("WebP is limited to 16383 px per side");
            }
            let mem = if opaque {
                webp::Encoder::from_rgb(flatten(img).as_raw(), wd, ht).encode(90.0)
            } else {
                webp::Encoder::from_rgba(img.as_raw(), wd, ht).encode(90.0)
            };
            w.write_all(&mem)?;
        }
        OutFmt::Avif => {
            AvifEncoder::new_with_speed_quality(w, 7, 82).write_image(img.as_raw(), wd, ht, rgba)?;
        }
        OutFmt::Gif => {
            let mut enc = GifEncoder::new_with_speed(w, 10);
            enc.encode_frame(image::Frame::new(img.clone()))?;
        }
        OutFmt::Tiff => {
            TiffEncoder::new(w).write_image(img.as_raw(), wd, ht, rgba)?;
        }
        OutFmt::Bmp => {
            let mut e = BmpEncoder::new(w);
            if opaque {
                e.encode(flatten(img).as_raw(), wd, ht, rgb)?;
            } else {
                e.encode(img.as_raw(), wd, ht, rgba)?;
            }
        }
        OutFmt::Ico => {
            let side = wd.max(ht);
            let mut square = RgbaImage::new(side, side);
            imageops::overlay(&mut square, img, ((side - wd) / 2) as i64, ((side - ht) / 2) as i64);
            let mut frames = Vec::new();
            for s in [256u32, 128, 64, 48, 32, 16] {
                if s > side && s != 16 && frames.len() > 0 {
                    continue;
                }
                let r = imageops::resize(&square, s, s, imageops::FilterType::Lanczos3);
                frames.push(IcoFrame::as_png(r.as_raw(), s, s, rgba)?);
            }
            IcoEncoder::new(w).encode_images(&frames)?;
        }
        OutFmt::Pdf => write_pdf(&flatten(img), w)?,
        OutFmt::Tga => TgaEncoder::new(w).write_image(img.as_raw(), wd, ht, rgba)?,
        OutFmt::Qoi => QoiEncoder::new(w).write_image(img.as_raw(), wd, ht, rgba)?,
        OutFmt::Ppm => {
            PnmEncoder::new(w)
                .with_subtype(PnmSubtype::Pixmap(SampleEncoding::Binary))
                .write_image(flatten(img).as_raw(), wd, ht, rgb)?;
        }
    }
    Ok(())
}

/// A one-page PDF holding the image as a JPEG, sized at 96 dpi.
fn write_pdf<W: Write>(img: &RgbImage, w: &mut W) -> Result<()> {
    let (wd, ht) = img.dimensions();
    let mut jpg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpg, 92).write_image(img.as_raw(), wd, ht, ExtendedColorType::Rgb8)?;
    let (pw, ph) = (wd as f32 * 0.75, ht as f32 * 0.75);
    let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q");
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offs = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offs.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    obj(
        &mut out,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .as_bytes(),
    );
    let mut im = format!(
        "<< /Type /XObject /Subtype /Image /Width {wd} /Height {ht} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
        jpg.len()
    )
    .into_bytes();
    im.extend_from_slice(&jpg);
    im.extend_from_slice(b"\nendstream");
    obj(&mut out, &im);
    obj(&mut out, format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).as_bytes());
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1).as_bytes());
    for o in &offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offs.len() + 1).as_bytes());
    w.write_all(&out)?;
    Ok(())
}
