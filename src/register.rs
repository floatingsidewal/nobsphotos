//! "Register locally": install a copy of nbp, offer it as a default photo app,
//! and add a "Convert with NoBSPhotos" menu to Explorer (Windows) or register
//! the app bundle with Launch Services (macOS). Everything is per-user.

use anyhow::Result;

#[cfg(windows)]
pub use win::{register, unregister};

#[cfg(target_os = "macos")]
pub use mac::{register, unregister};

#[cfg(not(any(windows, target_os = "macos")))]
pub fn register() -> Result<String> {
    anyhow::bail!("Registering is supported on Windows and macOS")
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn unregister() -> Result<String> {
    anyhow::bail!("Registering is supported on Windows and macOS")
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::formats::{self, OutFmt, READ_EXTS};
    use std::path::PathBuf;
    use winreg::enums::*;
    use winreg::RegKey;

    const PROGID: &str = "NoBSPhotos.Image";
    const APP: &str = "NoBSPhotos";
    const MENU: &str = "NoBSPhotos.Menu";
    const MENU_BG: &str = "NoBSPhotos.MenuBg";

    fn install_dir() -> Result<PathBuf> {
        Ok(PathBuf::from(std::env::var("LOCALAPPDATA")?).join("Programs").join("NoBSPhotos"))
    }

    pub fn register() -> Result<String> {
        let src = std::env::current_exe()?;
        let dir = install_dir()?;
        std::fs::create_dir_all(&dir)?;
        // A copy installed by winget is registered where it is, so winget upgrade
        // updates the registered app. Anything else (a download) is copied in.
        let managed = src.to_string_lossy().to_lowercase().contains("\\winget\\");
        let exe = if managed { src.clone() } else { dir.join("nbp.exe") };
        let same = std::fs::canonicalize(&src).ok() == std::fs::canonicalize(&exe).ok();
        if !same {
            if exe.exists() {
                // A running exe can be renamed but not overwritten.
                let old = dir.join("nbp.old.exe");
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::rename(&exe, &old);
            }
            std::fs::copy(&src, &exe)?;
        }
        let ico = dir.join("nbp.ico");
        formats::save(&crate::appicon::render(256), &ico, OutFmt::Ico)?;
        let exe_s = exe.display().to_string();
        let ico_s = ico.display().to_string();
        let open_cmd = format!("\"{exe_s}\" \"%1\"");

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (classes, _) = hkcu.create_subkey("Software\\Classes")?;

        let (pk, _) = classes.create_subkey(PROGID)?;
        pk.set_value("", &"Image (NoBSPhotos)")?;
        pk.set_value("FriendlyTypeName", &"Image")?;
        pk.create_subkey("DefaultIcon")?.0.set_value("", &ico_s)?;
        pk.create_subkey("shell\\open\\command")?.0.set_value("", &open_cmd)?;
        pk.create_subkey("shell\\edit\\command")?.0.set_value("", &open_cmd)?;

        let (app, _) = classes.create_subkey("Applications\\nbp.exe")?;
        app.set_value("FriendlyAppName", &APP)?;
        app.create_subkey("DefaultIcon")?.0.set_value("", &ico_s)?;
        app.create_subkey("shell\\open\\command")?.0.set_value("", &open_cmd)?;
        let (types, _) = app.create_subkey("SupportedTypes")?;

        let (cap, _) = hkcu.create_subkey("Software\\NoBSPhotos\\Capabilities")?;
        cap.set_value("ApplicationName", &APP)?;
        cap.set_value("ApplicationDescription", &"A fast, simple photo viewer, editor and converter.")?;
        cap.set_value("ApplicationIcon", &ico_s)?;
        let (fa, _) = cap.create_subkey("FileAssociations")?;

        for ext in READ_EXTS {
            let e = format!(".{ext}");
            classes.create_subkey(format!("{e}\\OpenWithProgids"))?.0.set_value(PROGID, &"")?;
            types.set_value(&e, &"")?;
            fa.set_value(&e, &PROGID)?;
            let (v, _) = classes.create_subkey(format!("SystemFileAssociations\\{e}\\shell\\NoBSPhotos"))?;
            v.set_value("MUIVerb", &"Convert with NoBSPhotos")?;
            v.set_value("Icon", &ico_s)?;
            v.set_value("MultiSelectModel", &"Player")?;
            v.set_value("ExtendedSubCommandsKey", &MENU)?;
        }
        hkcu.create_subkey("Software\\RegisteredApplications")?
            .0
            .set_value(APP, &"Software\\NoBSPhotos\\Capabilities")?;

        for (key, arg) in [(MENU, "%1"), (MENU_BG, "%V")] {
            let _ = classes.delete_subkey_all(key);
            let mut i = 0;
            for f in OutFmt::MAIN {
                let (k, _) = classes.create_subkey(format!("{key}\\shell\\{i:02}{}", f.ext()))?;
                k.set_value("MUIVerb", &format!("To {}", f.label()))?;
                k.create_subkey("command")?.0.set_value("", &format!("\"{exe_s}\" --convert {} \"{arg}\"", f.ext()))?;
                i += 1;
            }
            let (k, _) = classes.create_subkey(format!("{key}\\shell\\{i:02}nobg"))?;
            k.set_value("MUIVerb", &"Remove background (PNG)")?;
            k.set_value("CommandFlags", &0x20u32)?; // separator before
            k.create_subkey("command")?.0.set_value("", &format!("\"{exe_s}\" --remove-bg \"{arg}\""))?;
        }
        for (path, menu, label) in [
            ("Directory\\shell\\NoBSPhotos", MENU, "Convert images with NoBSPhotos"),
            ("Directory\\Background\\shell\\NoBSPhotos", MENU_BG, "Convert images here with NoBSPhotos"),
        ] {
            let (k, _) = classes.create_subkey(path)?;
            k.set_value("MUIVerb", &label)?;
            k.set_value("Icon", &ico_s)?;
            k.set_value("ExtendedSubCommandsKey", &menu)?;
        }

        notify();
        let _ = std::process::Command::new("explorer.exe")
            .arg("ms-settings:defaultapps?registeredAppUser=NoBSPhotos")
            .spawn();
        Ok(format!(
            "Installed to {exe_s}. Windows Settings is open: click \"Set default\" there to make NoBSPhotos your photo app."
        ))
    }

    pub fn unregister() -> Result<String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let classes = hkcu.open_subkey_with_flags("Software\\Classes", KEY_ALL_ACCESS)?;
        for k in [
            PROGID,
            "Applications\\nbp.exe",
            MENU,
            MENU_BG,
            "Directory\\shell\\NoBSPhotos",
            "Directory\\Background\\shell\\NoBSPhotos",
        ] {
            let _ = classes.delete_subkey_all(k);
        }
        for ext in READ_EXTS {
            let e = format!(".{ext}");
            if let Ok(k) = classes.open_subkey_with_flags(format!("{e}\\OpenWithProgids"), KEY_ALL_ACCESS) {
                let _ = k.delete_value(PROGID);
            }
            let _ = classes.delete_subkey_all(format!("SystemFileAssociations\\{e}\\shell\\NoBSPhotos"));
        }
        let _ = hkcu.delete_subkey_all("Software\\NoBSPhotos");
        if let Ok(k) = hkcu.open_subkey_with_flags("Software\\RegisteredApplications", KEY_ALL_ACCESS) {
            let _ = k.delete_value(APP);
        }
        notify();
        Ok("NoBSPhotos is no longer registered. The installed copy stays in your local Programs folder.".into())
    }

    fn notify() {
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use anyhow::{bail, Context};
    use std::ffi::{c_char, c_void, CString};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const BUNDLE_ID: &str = "app.nobsphotos.viewer";
    const UTIS: &[&str] = &[
        "public.jpeg",
        "public.png",
        "org.webmproject.webp",
        "public.avif",
        "com.compuserve.gif",
        "public.tiff",
        "com.microsoft.bmp",
        "com.microsoft.ico",
        "public.heic",
        "public.heif",
        "com.truevision.tga-image",
        "public.svg-image",
        "public.camera-raw-image",
        "public.image",
    ];

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, enc: u32) -> *const c_void;
        fn CFRelease(p: *const c_void);
    }
    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn LSSetDefaultRoleHandlerForContentType(ct: *const c_void, role: u32, bundle: *const c_void) -> i32;
    }

    fn cfstr(s: &str) -> *const c_void {
        let c = CString::new(s).unwrap();
        unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), 0x0800_0100) }
    }

    fn lsregister() -> &'static str {
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
    }

    fn bundle() -> Result<PathBuf> {
        let exe = std::env::current_exe()?;
        exe.ancestors()
            .find(|p| p.extension().map(|e| e == "app").unwrap_or(false))
            .map(|p| p.to_path_buf())
            .context("Run NoBSPhotos.app (not the bare binary) to register it")
    }

    pub fn register() -> Result<String> {
        let src = bundle()?;
        let home = PathBuf::from(std::env::var("HOME")?);
        let apps = home.join("Applications");
        // Already in an Applications folder (Homebrew, or dragged there): register
        // it where it is. Otherwise copy it to ~/Applications first.
        let installed = src.parent().map(|p| p == Path::new("/Applications") || p == apps).unwrap_or(false);
        let dest = if installed { src.clone() } else { apps.join("NoBSPhotos.app") };
        if src != dest {
            std::fs::create_dir_all(&apps)?;
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            let st = Command::new("cp").arg("-R").arg(&src).arg(&dest).status()?;
            if !st.success() {
                bail!("could not copy the app to {}", dest.display());
            }
        }
        let _ = Command::new(lsregister()).arg("-f").arg(&dest).status();
        let id = cfstr(BUNDLE_ID);
        let mut ok = 0;
        for uti in UTIS {
            let t = cfstr(uti);
            if unsafe { LSSetDefaultRoleHandlerForContentType(t, 0xFFFF_FFFF, id) } == 0 {
                ok += 1;
            }
            unsafe { CFRelease(t) };
        }
        unsafe { CFRelease(id) };
        Ok(format!("Installed to {} and set as the default for {ok} image types.", dest.display()))
    }

    pub fn unregister() -> Result<String> {
        let copy = PathBuf::from(std::env::var("HOME")?).join("Applications/NoBSPhotos.app");
        let dest = if copy.exists() { copy } else { bundle()? };
        let _ = Command::new(lsregister()).arg("-u").arg(&dest).status();
        Ok("NoBSPhotos is unregistered. Pick another default with Finder > Get Info > Open with.".into())
    }
}
