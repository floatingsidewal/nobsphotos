//! One-click background removal with the ISNet general-use model (Apache-2.0,
//! from the DIS project, ONNX export published by rembg). The model is
//! downloaded once on first use and cached; ONNX Runtime is linked in.

use anyhow::{anyhow, bail, Context, Result};
use image::{imageops::FilterType, GrayImage, Luma, RgbaImage};
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MODEL_URL: &str = "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx";
const MODEL_FILE: &str = "isnet-general-use.onnx";
/// The file rembg published in 2023 (its own MD5 for it is fc16ebd8b0c10d971d3513d564d01e29).
const MODEL_SHA256: &str = "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a";
const SIDE: u32 = 1024;

static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
static LOAD_LOCK: Mutex<()> = Mutex::new(());
static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();

pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into())).join("NoBSPhotos")
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
            .join("Library/Application Support/NoBSPhotos")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local/share/nobsphotos")
    }
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        match std::io::Read::read(&mut f, &mut buf)? {
            0 => return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => h.update(&buf[..n]),
        }
    }
}

/// The model to load: a copy the user put next to the app, else the one in
/// `data`, downloaded if it isn't there. Nothing is loaded unless it is exactly
/// the file we know.
fn ensure_model(
    beside: &[PathBuf],
    data: &Path,
    want: &str,
    download: &dyn Fn(&Path) -> Result<()>,
    status: &dyn Fn(&str),
) -> Result<PathBuf> {
    if let Some(p) = beside.iter().find(|p| p.is_file()) {
        // The user's own file: never delete it, and don't go online behind their back.
        if sha256(p)? != want {
            bail!("{} isn't the model this app uses. Replace it or remove it", p.display());
        }
        return Ok(p.clone());
    }
    let dest = data.join(MODEL_FILE);
    if dest.is_file() {
        if sha256(&dest)? == want {
            return Ok(dest);
        }
        std::fs::remove_file(&dest).context("the background model is damaged and can't be replaced")?;
    }
    status("Downloading the background model (one time, about 170 MB)…");
    std::fs::create_dir_all(data)?;
    let part = data.join(format!("{MODEL_FILE}.{}.part", std::process::id()));
    let r = download(&part).and_then(|_| {
        if sha256(&part)? != want {
            bail!("the downloaded background model isn't the expected file, so it was deleted. Try again later");
        }
        Ok(std::fs::rename(&part, &dest)?)
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r.map(|_| dest)
}

fn download_model(part: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-L", "--fail", "--silent", "--show-error", "--retry", "2", "-o"]).arg(part).arg(MODEL_URL);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().context("could not run curl to download the model")?;
    if !out.status.success() {
        bail!("model download failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Load the model if needed (thread-safe; downloads on first use).
pub fn prepare(status: &dyn Fn(&str)) -> Result<()> {
    let _g = LOAD_LOCK.lock().unwrap();
    let cell = SESSION.get_or_init(|| Mutex::new(None));
    if cell.lock().unwrap().is_some() {
        return Ok(());
    }
    let mut beside = Vec::new();
    if let Some(d) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        beside.push(d.join("models").join(MODEL_FILE));
        beside.push(d.join(MODEL_FILE));
    }
    let path = ensure_model(&beside, &data_dir().join("models"), MODEL_SHA256, &download_model, status)?;
    status("Loading the background model…");
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    let env = match ENV.get() {
        Some(e) => e.clone(),
        None => {
            let e = ort::init().with_telemetry(false).build().map_err(|e| anyhow!("{e}"))?;
            let _ = ENV.set(e.clone());
            e
        }
    };
    let mut builder = Session::builder(&env)
        .map_err(|e| anyhow!("{e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("{e}"))?;
    let session = builder.commit_from_file(&path).map_err(|e| anyhow!("{e}"))?;
    *cell.lock().unwrap() = Some(session);
    Ok(())
}

pub fn remove_background(img: &RgbaImage, status: &dyn Fn(&str)) -> Result<RgbaImage> {
    prepare(status)?;
    status("Removing background…");
    let (w, h) = img.dimensions();
    let small = image::imageops::resize(img, SIDE, SIDE, FilterType::Triangle);
    let maxv = small.pixels().flat_map(|p| [p[0], p[1], p[2]]).max().unwrap_or(255).max(1) as f32;
    let mean = [0.485f32, 0.456, 0.406];
    let n = (SIDE * SIDE) as usize;
    let mut data = vec![0f32; 3 * n];
    for (i, p) in small.pixels().enumerate() {
        for c in 0..3 {
            data[c * n + i] = p[c] as f32 / maxv - mean[c];
        }
    }
    let input = Tensor::from_array(([1usize, 3, SIDE as usize, SIDE as usize], data)).map_err(|e| anyhow!("{e}"))?;
    let pred: Vec<f32> = {
        let cell = SESSION.get().unwrap();
        let mut guard = cell.lock().unwrap();
        let session = guard.as_mut().unwrap();
        let outputs = session.run(ort::inputs![input]).map_err(|e| anyhow!("{e}"))?;
        let (_shape, out) = outputs[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        out[..n].to_vec()
    };
    let (mn, mx) = pred.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let range = (mx - mn).max(1e-6);
    let mask = GrayImage::from_fn(SIDE, SIDE, |x, y| {
        let v = (pred[(y * SIDE + x) as usize] - mn) / range;
        Luma([(v * 255.0).round() as u8])
    });
    let mask = image::imageops::resize(&mask, w, h, FilterType::Triangle);
    let mut out = img.clone();
    for (p, m) in out.pixels_mut().zip(mask.pixels()) {
        p[3] = ((p[3] as u16 * m[0] as u16 + 127) / 255) as u8;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Tmp;
    use std::cell::Cell;

    // SHA-256 of "the model"
    fn want() -> String {
        Sha256::digest(b"the model").iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn the_model_is_checked_and_downloaded_only_when_needed() {
        let t = Tmp::new("model");
        let data = t.0.join("models");
        let file = data.join(MODEL_FILE);
        let downloads = Cell::new(0);
        let sends = |b: &'static [u8]| {
            let n = &downloads;
            move |p: &Path| -> Result<()> {
                n.set(n.get() + 1);
                Ok(std::fs::write(p, b)?)
            }
        };
        let get = |beside: &[PathBuf], d: &dyn Fn(&Path) -> Result<()>| ensure_model(beside, &data, &want(), d, &|_| {});

        let e = get(&[], &sends(b"something else")).unwrap_err().to_string();
        assert!(e.contains("isn't the expected file"), "{e}");
        assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0, "a wrong download is deleted");

        assert_eq!(get(&[], &sends(b"the model")).unwrap(), file);
        assert_eq!(get(&[], &sends(b"the model")).unwrap(), file);
        assert_eq!(downloads.get(), 2, "a good model is not downloaded again");

        std::fs::write(&file, b"damaged").unwrap();
        get(&[], &sends(b"the model")).unwrap();
        assert_eq!((downloads.get(), std::fs::read(&file).unwrap()), (3, b"the model".to_vec()));

        // The user's own copy: used if right, refused but kept if not, never a download.
        let own = t.file("own.onnx", b"the model");
        assert_eq!(get(std::slice::from_ref(&own), &sends(b"")).unwrap(), own);
        std::fs::write(&own, b"another model").unwrap();
        assert!(get(std::slice::from_ref(&own), &sends(b"")).unwrap_err().to_string().contains("own.onnx"));
        assert!(own.exists() && downloads.get() == 3);
    }

    /// The pinned hash is that of the model already on this machine, if there is one.
    #[test]
    fn an_installed_model_passes_the_check() {
        let p = data_dir().join("models").join(MODEL_FILE);
        if p.is_file() {
            assert_eq!(sha256(&p).unwrap(), MODEL_SHA256);
        }
    }
}
