//! The app icon: the No BS Photos mark (assets/brand, made by make-brand.py),
//! embedded in the binary and scaled to the size asked for.

use image::RgbaImage;
use std::sync::OnceLock;

static MARK_PNG: &[u8] = include_bytes!("../assets/brand/nobs-photos-mark.png");

fn master() -> &'static RgbaImage {
    static M: OnceLock<RgbaImage> = OnceLock::new();
    M.get_or_init(|| image::load_from_memory(MARK_PNG).expect("embedded brand mark").to_rgba8())
}

pub fn render(n: u32) -> RgbaImage {
    let m = master();
    if n == m.width() {
        return m.clone();
    }
    image::imageops::resize(m, n, n, image::imageops::FilterType::Lanczos3)
}
