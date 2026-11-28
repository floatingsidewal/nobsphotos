//! The app icon, drawn in code: a violet-to-teal rounded square with a sun
//! and two mountains.

use crate::edit::convex_cov;
use image::{Rgba, RgbaImage};

pub fn render(n: u32) -> RgbaImage {
    let s = n as f32;
    let r = s * 0.23;
    let inset = s * 0.03;
    let half = s / 2.0 - inset;
    let m1 = [(s * 0.14, s * 0.80), (s * 0.40, s * 0.40), (s * 0.66, s * 0.80)];
    let m2 = [(s * 0.44, s * 0.80), (s * 0.64, s * 0.52), (s * 0.86, s * 0.80)];
    RgbaImage::from_fn(n, n, |x, y| {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let qx = (px - s / 2.0).abs() - (half - r);
        let qy = (py - s / 2.0).abs() - (half - r);
        let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
        let a = (0.5 - d).clamp(0.0, 1.0);
        if a <= 0.0 {
            return Rgba([0, 0, 0, 0]);
        }
        let t = ((px + py) / (2.0 * s)).clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let mut c = [lerp(139.0, 64.0), lerp(110.0, 200.0), lerp(255.0, 190.0)];
        let over = |c: &mut [f32; 3], col: [f32; 3], k: f32| {
            for i in 0..3 {
                c[i] = c[i] * (1.0 - k) + col[i] * k;
            }
        };
        // inner band (bottom stripe clip) keeps mountains inside the tile
        let inside = py < s * 0.80 + 0.5;
        let sun_d = ((px - s * 0.68).powi(2) + (py - s * 0.31).powi(2)).sqrt() - s * 0.095;
        over(&mut c, [255.0, 236.0, 170.0], (0.5 - sun_d).clamp(0.0, 1.0));
        if inside {
            over(&mut c, [255.0, 255.0, 255.0], convex_cov((px, py), &m1) * 0.95);
            over(&mut c, [235.0, 240.0, 255.0], convex_cov((px, py), &m2) * 0.8);
        }
        Rgba([c[0] as u8, c[1] as u8, c[2] as u8, (a * 255.0) as u8])
    })
}
