//! The app's only setting, kept as one line of text next to the background
//! model. The file is read each time it matters, so every open window, the
//! Explorer menu and the command line always agree.

use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

const KEEP: &str = "preserve_metadata";

#[derive(Clone)]
pub struct Settings(PathBuf);

impl Settings {
    /// The settings kept in the folder `dir`.
    pub fn new(dir: &Path) -> Settings {
        Settings(dir.join("settings.txt"))
    }

    /// Do exports keep the date, camera, location and colour profile? Off unless
    /// the file clearly says otherwise: a location must never slip out by mistake.
    pub fn preserve_metadata(&self) -> bool {
        fs::read_to_string(&self.0).is_ok_and(|s| {
            s.lines()
                .filter_map(|l| l.split_once('='))
                .rfind(|(k, _)| k.trim() == KEEP)
                .is_some_and(|(_, v)| v.trim() == "true")
        })
    }

    pub fn set_preserve_metadata(&self, on: bool) -> Result<()> {
        if let Some(dir) = self.0.parent() {
            fs::create_dir_all(dir).context("the settings folder can't be made")?;
        }
        crate::save::replace(&self.0, |f| {
            std::io::Write::write_all(f, format!("{KEEP}={on}\n").as_bytes())
        })
    }
}
