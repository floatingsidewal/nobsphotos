// Embeds the app icon and version info into nbp.exe on Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/nbp.ico");
    #[cfg(windows)]
    {
        if std::path::Path::new("assets/nbp.ico").exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/nbp.ico");
            res.set("ProductName", "NoBSPhotos");
            res.set("FileDescription", "NoBSPhotos");
            if let Err(e) = res.compile() {
                println!("cargo:warning=icon not embedded: {e}");
            }
        }
    }
}
