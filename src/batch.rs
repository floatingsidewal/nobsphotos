//! Converting many files at once, from the app or from the command line /
//! Explorer context menu. Never asks anything; never overwrites.

use crate::{bg, formats::{self, OutFmt}, save, settings::Settings};
use anyhow::Result;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Convert(OutFmt),
    RemoveBg,
}

/// Files and folders → image files (folders contribute the images directly inside them).
pub fn expand(inputs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in inputs {
        if p.is_dir() {
            out.extend(formats::list_images(p));
        } else if p.is_file() && formats::is_image(p) {
            out.push(p.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// `keep`: the copy gets the photo's metadata. Returns what of it couldn't be kept.
pub fn process(path: &Path, job: Job, keep: bool) -> Result<Option<String>> {
    let img = formats::load(path)?;
    match job {
        Job::Convert(f) => {
            let out = formats::export_path(path, f);
            save::export(&img, Some(path), &out, f, keep)
        }
        Job::RemoveBg => {
            let cut = bg::remove_background(&img, &|_| {})?;
            let dir = path.parent().unwrap_or(Path::new("."));
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let out = formats::unique_path(dir, &format!("{stem} (no background)"), "png");
            save::export(&cut, Some(path), &out, OutFmt::Png, keep)
        }
    }
}

/// `notes` collects what couldn't be kept of files that did convert.
pub fn run(
    files: Vec<PathBuf>,
    job: Job,
    keep: bool,
    done: Arc<AtomicUsize>,
    failed: Arc<Mutex<Vec<String>>>,
    notes: Arc<Mutex<Vec<String>>>,
) {
    let work = |p: &PathBuf| {
        match process(p, job, keep) {
            Ok(None) => {}
            Ok(Some(n)) => notes.lock().unwrap().push(format!("{}: {n}", formats::file_name(p))),
            Err(e) => failed.lock().unwrap().push(format!("{}: {e}", formats::file_name(p))),
        }
        done.fetch_add(1, Ordering::Relaxed);
    };
    match job {
        Job::Convert(_) => files.par_iter().for_each(work),
        Job::RemoveBg => {
            // The model is big; run it a couple of images at a time.
            if let Err(e) = bg::prepare(&|_| {}) {
                failed.lock().unwrap().push(format!("background model: {e}"));
                done.fetch_add(files.len(), Ordering::Relaxed);
                return;
            }
            let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
            pool.install(|| files.par_iter().for_each(work));
        }
    }
}

/// Command-line entry: returns the process exit code.
pub fn cli(args: &[String]) -> i32 {
    let usage = "NoBSPhotos (nbp)\n\
        \n  nbp [files...]                      open the editor\
        \n  nbp --convert <fmt> <files|folders>  convert (jpg png webp avif gif tif bmp ico pdf tga qoi ppm)\
        \n  nbp --remove-bg <files|folders>      cut out the subject, save as PNG\
        \n  nbp --register | --unregister        make NoBSPhotos a default photo app / undo it\n";
    let cmd = args[0].as_str();
    let rest: Vec<PathBuf> = args.iter().skip(if cmd == "--convert" { 2 } else { 1 }).map(PathBuf::from).collect();
    let job = match cmd {
        "--convert" => match args.get(1).and_then(|f| OutFmt::parse(f)) {
            Some(f) => Job::Convert(f),
            None => {
                eprintln!("unknown format\n{usage}");
                return 2;
            }
        },
        "--remove-bg" => Job::RemoveBg,
        "--register" => {
            return match crate::register::register() {
                Ok(m) => {
                    println!("{m}");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "--unregister" => {
            return match crate::register::unregister() {
                Ok(m) => {
                    println!("{m}");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "--write-icon" => {
            let Some(out) = rest.first() else { return 2 };
            let fmt = OutFmt::from_path(out).unwrap_or(OutFmt::Ico);
            return match formats::save(&crate::appicon::render(if fmt == OutFmt::Ico { 256 } else { 1024 }), out, fmt) {
                Ok(_) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            };
        }
        "--version" => {
            println!("nbp {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        _ => {
            println!("{usage}");
            return 0;
        }
    };
    let files = expand(&rest);
    if files.is_empty() {
        eprintln!("no images found");
        return 1;
    }
    let done = Arc::new(AtomicUsize::new(0));
    let failed = Arc::new(Mutex::new(Vec::new()));
    let notes = Arc::new(Mutex::new(Vec::new()));
    let keep = Settings::new(&bg::data_dir()).preserve_metadata();
    run(files.clone(), job, keep, done, failed.clone(), notes.clone());
    for n in notes.lock().unwrap().iter() {
        eprintln!("{n}");
    }
    let failed = failed.lock().unwrap();
    for f in failed.iter() {
        eprintln!("failed: {f}");
    }
    println!("{} of {} done", files.len() - failed.len(), files.len());
    if failed.is_empty() { 0 } else { 1 }
}
