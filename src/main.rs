#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! NoBSPhotos (`nbp`): view, edit, annotate and convert images. No dialogs, no nagging.

mod app;
mod appicon;
mod batch;
mod bg;
mod edit;
mod formats;
mod icons;
#[cfg(target_os = "macos")]
mod macopen;
mod meta;
mod register;
mod save;
mod settings;
#[cfg(test)]
mod tests;
mod titlebar;
#[cfg(windows)]
mod wic;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first() {
        if first.starts_with("--") || first == "-h" {
            attach_console();
            std::process::exit(batch::cli(&args));
        }
    }
    #[cfg(target_os = "macos")]
    macopen::install();
    let paths: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    if let Err(e) = app::run(paths) {
        eprintln!("{e}");
    }
}

/// The release build has no console window; borrow the parent's for CLI output.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
