//! One-click background removal with the ISNet general-use model (Apache-2.0,
//! from the DIS project, ONNX export published by rembg). The model is
//! downloaded once on first use and cached; ONNX Runtime is linked in.

use anyhow::{anyhow, bail, Context, Result};
use image::{imageops::FilterType, GrayImage, Luma, RgbaImage};
use ort::{session::Session, value::Tensor};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MODEL_URL: &str = "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx";
const MODEL_FILE: &str = "isnet-general-use.onnx";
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

fn find_model() -> Option<PathBuf> {
    let mut c = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            c.push(d.join("models").join(MODEL_FILE));
            c.push(d.join(MODEL_FILE));
        }
    }
    c.push(data_dir().join("models").join(MODEL_FILE));
    c.into_iter().find(|p| p.is_file())
}

fn ensure_model(status: &dyn Fn(&str)) -> Result<PathBuf> {
    if let Some(p) = find_model() {
        return Ok(p);
    }
    status("Downloading the background model (one time, about 170 MB)…");
    let dir = data_dir().join("models");
    std::fs::create_dir_all(&dir)?;
    let part = dir.join(format!("{MODEL_FILE}.part"));
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-L", "--fail", "--silent", "--show-error", "--retry", "2", "-o"]).arg(&part).arg(MODEL_URL);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().context("could not run curl to download the model")?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        bail!("model download failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    if std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) < 10_000_000 {
        let _ = std::fs::remove_file(&part);
        bail!("model download was incomplete");
    }
    let dest = dir.join(MODEL_FILE);
    std::fs::rename(&part, &dest)?;
    Ok(dest)
}

/// Load the model if needed (thread-safe; downloads on first use).
pub fn prepare(status: &dyn Fn(&str)) -> Result<()> {
    let _g = LOAD_LOCK.lock().unwrap();
    let cell = SESSION.get_or_init(|| Mutex::new(None));
    if cell.lock().unwrap().is_some() {
        return Ok(());
    }
    let path = ensure_model(status)?;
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
