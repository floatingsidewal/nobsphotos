// Embeds the app icon and version info into nbp.exe on Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/brand/nobs-photos-mark.ico");
    // ONNX Runtime's macOS library calls `@available`, which needs clang's
    // runtime (___isPlatformVersionAtLeast); rustc links with -nodefaultlibs.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let dir = std::process::Command::new("clang")
            .arg("--print-runtime-dir")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string());
        if let Some(dir) = dir.filter(|d| std::path::Path::new(d).join("libclang_rt.osx.a").exists()) {
            println!("cargo:rustc-link-search=native={dir}");
            println!("cargo:rustc-link-lib=static=clang_rt.osx");
        } else {
            println!("cargo:warning=clang runtime not found; linking may fail");
        }
    }
    #[cfg(windows)]
    {
        if std::path::Path::new("assets/brand/nobs-photos-mark.ico").exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/brand/nobs-photos-mark.ico");
            res.set("ProductName", "NoBSPhotos");
            res.set("FileDescription", "NoBSPhotos");
            if let Err(e) = res.compile() {
                println!("cargo:warning=icon not embedded: {e}");
            }
        }
    }
}
