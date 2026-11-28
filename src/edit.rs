//! Pixel operations: adjustments, filters, geometry, drawing and text.

use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use image::{imageops, Rgba, RgbaImage};
use rayon::prelude::*;
use std::path::PathBuf;

// ---------------------------------------------------------------- adjustments

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Adjust {
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub tint: f32,
    pub vignette: f32,
    pub sharpen: f32,
}

impl Adjust {
    pub fn is_identity(&self) -> bool {
        *self == Adjust::default()
    }
}

#[inline]
fn luma(c: &[f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn apply_adjust(src: &RgbaImage, a: &Adjust) -> RgbaImage {
    let (w, h) = src.dimensions();
    let mut out = src.clone();
    let exp = 2f32.powf(a.exposure);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let maxd2 = (cx * cx + cy * cy).max(1.0);
    let a = *a;
    out.par_chunks_mut((w * 4) as usize).enumerate().for_each(|(y, row)| {
        for x in 0..w as usize {
            let px = &mut row[x * 4..x * 4 + 4];
            let mut c = [px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0];
            for v in &mut c {
                *v = *v * exp + a.brightness * 0.25;
            }
            let l = luma(&c).clamp(0.0, 1.0);
            let lift = a.shadows * 0.4 * (1.0 - l).powi(2) + a.highlights * 0.4 * l.powi(2);
            for v in &mut c {
                *v = (*v + lift - 0.5) * (1.0 + a.contrast) + 0.5;
            }
            c[0] += a.warmth * 0.1;
            c[2] -= a.warmth * 0.1;
            c[1] += a.tint * 0.08;
            let l = luma(&c);
            for v in &mut c {
                *v = l + (*v - l) * (1.0 + a.saturation);
            }
            if a.vignette != 0.0 {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let s = smoothstep(0.2, 1.0, (dx * dx + dy * dy) / maxd2);
                for v in &mut c {
                    if a.vignette > 0.0 {
                        *v *= 1.0 - a.vignette * s;
                    } else {
                        *v += (1.0 - *v) * (-a.vignette) * s;
                    }
                }
            }
            for i in 0..3 {
                px[i] = (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    });
    if a.sharpen > 0.01 {
        out = imageops::unsharpen(&out, 0.6 + a.sharpen * 1.8, 1);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    Auto,
    Mono,
    Sepia,
    Vivid,
    Fade,
    Warm,
    Cool,
    Invert,
}

impl Filter {
    pub const ALL: [Filter; 8] =
        [Filter::Auto, Filter::Mono, Filter::Sepia, Filter::Vivid, Filter::Fade, Filter::Warm, Filter::Cool, Filter::Invert];
    pub fn label(self) -> &'static str {
        match self {
            Filter::Auto => "Auto enhance",
            Filter::Mono => "B&W",
            Filter::Sepia => "Sepia",
            Filter::Vivid => "Vivid",
            Filter::Fade => "Fade",
            Filter::Warm => "Warm",
            Filter::Cool => "Cool",
            Filter::Invert => "Invert",
        }
    }
}

fn map_pixels(src: &RgbaImage, f: impl Fn([f32; 3]) -> [f32; 3] + Sync) -> RgbaImage {
    let mut out = src.clone();
    out.par_chunks_mut(4).for_each(|p| {
        let c = f([p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]);
        for i in 0..3 {
            p[i] = (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    });
    out
}

pub fn apply_filter(src: &RgbaImage, f: Filter) -> RgbaImage {
    match f {
        Filter::Auto => auto_enhance(src),
        Filter::Mono => map_pixels(src, |c| {
            let l = luma(&c);
            [l, l, l]
        }),
        Filter::Sepia => map_pixels(src, |c| {
            [
                0.393 * c[0] + 0.769 * c[1] + 0.189 * c[2],
                0.349 * c[0] + 0.686 * c[1] + 0.168 * c[2],
                0.272 * c[0] + 0.534 * c[1] + 0.131 * c[2],
            ]
        }),
        Filter::Vivid => apply_adjust(src, &Adjust { saturation: 0.35, contrast: 0.12, ..Default::default() }),
        Filter::Fade => {
            apply_adjust(src, &Adjust { contrast: -0.2, brightness: 0.08, saturation: -0.25, ..Default::default() })
        }
        Filter::Warm => apply_adjust(src, &Adjust { warmth: 0.45, ..Default::default() }),
        Filter::Cool => apply_adjust(src, &Adjust { warmth: -0.45, ..Default::default() }),
        Filter::Invert => map_pixels(src, |c| [1.0 - c[0], 1.0 - c[1], 1.0 - c[2]]),
    }
}

/// Per-channel levels stretch (0.4 % / 99.6 %), gentle so it never looks fried.
fn auto_enhance(src: &RgbaImage) -> RgbaImage {
    let mut hist = [[0u32; 256]; 3];
    let mut n = 0u32;
    for p in src.pixels() {
        if p[3] < 16 {
            continue;
        }
        n += 1;
        for c in 0..3 {
            hist[c][p[c] as usize] += 1;
        }
    }
    if n == 0 {
        return src.clone();
    }
    let lo_t = (n as f32 * 0.004) as u32;
    let hi_t = (n as f32 * 0.996) as u32;
    let mut lut = [[0u8; 256]; 3];
    for c in 0..3 {
        let (mut acc, mut lo, mut hi) = (0u32, 0usize, 255usize);
        let mut found_lo = false;
        for (i, &v) in hist[c].iter().enumerate() {
            acc += v;
            if !found_lo && acc > lo_t {
                lo = i;
                found_lo = true;
            }
            if acc >= hi_t {
                hi = i;
                break;
            }
        }
        let range = ((hi as f32 - lo as f32).max(1.0)).max(255.0 / 2.2);
        for i in 0..256 {
            let v = ((i as f32 - lo as f32) / range).clamp(0.0, 1.0);
            let v = i as f32 / 255.0 * 0.25 + v * 0.75;
            lut[c][i] = (v * 255.0 + 0.5) as u8;
        }
    }
    let mut out = src.clone();
    out.par_chunks_mut(4).for_each(|p| {
        for c in 0..3 {
            p[c] = lut[c][p[c] as usize];
        }
    });
    apply_adjust(&out, &Adjust { saturation: 0.1, ..Default::default() })
}

// ---------------------------------------------------------------- geometry

pub fn fit_within(img: &RgbaImage, max_side: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= max_side {
        return img.clone();
    }
    let s = max_side as f32 / w.max(h) as f32;
    let (nw, nh) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
    imageops::resize(img, nw, nh, imageops::FilterType::Triangle)
}

pub fn has_alpha(img: &RgbaImage) -> bool {
    img.as_raw().par_chunks(4 * 4096).any(|c| c.chunks_exact(4).any(|p| p[3] != 255))
}

// ---------------------------------------------------------------- drawing

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Pen,
    Marker,
    Line,
    Arrow,
    Rect,
    Ellipse,
}

impl Shape {
    pub const ALL: [Shape; 6] = [Shape::Pen, Shape::Marker, Shape::Line, Shape::Arrow, Shape::Rect, Shape::Ellipse];
    pub fn label(self) -> &'static str {
        match self {
            Shape::Pen => "Pen",
            Shape::Marker => "Highlighter",
            Shape::Line => "Line",
            Shape::Arrow => "Arrow",
            Shape::Rect => "Box",
            Shape::Ellipse => "Circle",
        }
    }
}

#[inline]
fn blend(p: &mut Rgba<u8>, c: [u8; 4], cov: f32) {
    let a = cov * c[3] as f32 / 255.0;
    if a <= 0.0 {
        return;
    }
    let da = p[3] as f32 / 255.0;
    let oa = a + da * (1.0 - a);
    for i in 0..3 {
        let v = (c[i] as f32 * a + p[i] as f32 * da * (1.0 - a)) / oa.max(1e-6);
        p[i] = (v + 0.5).min(255.0) as u8;
    }
    p[3] = (oa * 255.0 + 0.5) as u8;
}

/// A coverage mask over a clipped bounding box of the image.
struct Mask {
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    m: Vec<f32>,
}

impl Mask {
    fn new(img: &RgbaImage, minx: f32, miny: f32, maxx: f32, maxy: f32) -> Option<Mask> {
        let x0 = (minx.floor() as i32).max(0);
        let y0 = (miny.floor() as i32).max(0);
        let x1 = (maxx.ceil() as i32).min(img.width() as i32);
        let y1 = (maxy.ceil() as i32).min(img.height() as i32);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        Some(Mask { x0, y0, w, h, m: vec![0.0; (w * h) as usize] })
    }

    fn capsule(&mut self, a: (f32, f32), b: (f32, f32), r: f32) {
        let bx0 = ((a.0.min(b.0) - r - 1.0).floor() as i32).max(self.x0);
        let by0 = ((a.1.min(b.1) - r - 1.0).floor() as i32).max(self.y0);
        let bx1 = ((a.0.max(b.0) + r + 1.0).ceil() as i32).min(self.x0 + self.w);
        let by1 = ((a.1.max(b.1) + r + 1.0).ceil() as i32).min(self.y0 + self.h);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        for y in by0..by1 {
            for x in bx0..bx1 {
                let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                let t = if len2 > 0.0 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let (ex, ey) = (px - t * dx, py - t * dy);
                let d = (ex * ex + ey * ey).sqrt();
                let cov = (r - d + 0.5).clamp(0.0, 1.0);
                let i = ((y - self.y0) * self.w + (x - self.x0)) as usize;
                if cov > self.m[i] {
                    self.m[i] = cov;
                }
            }
        }
    }

    fn polygon(&mut self, pts: &[(f32, f32)]) {
        for y in 0..self.h {
            for x in 0..self.w {
                let p = ((self.x0 + x) as f32 + 0.5, (self.y0 + y) as f32 + 0.5);
                let cov = convex_cov(p, pts);
                let i = (y * self.w + x) as usize;
                if cov > self.m[i] {
                    self.m[i] = cov;
                }
            }
        }
    }

    fn paint(&self, img: &mut RgbaImage, c: [u8; 4]) {
        for y in 0..self.h {
            for x in 0..self.w {
                let cov = self.m[(y * self.w + x) as usize];
                if cov > 0.0 {
                    blend(img.get_pixel_mut((self.x0 + x) as u32, (self.y0 + y) as u32), c, cov);
                }
            }
        }
    }
}

/// Anti-aliased coverage of point `p` by a convex polygon.
pub fn convex_cov(p: (f32, f32), pts: &[(f32, f32)]) -> f32 {
    let n = pts.len();
    let mut area = 0.0;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        area += a.0 * b.1 - b.0 * a.1;
    }
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut md = f32::MAX;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let len = (ex * ex + ey * ey).sqrt().max(1e-6);
        let d = sign * (ex * (p.1 - a.1) - ey * (p.0 - a.0)) / len;
        md = md.min(d);
    }
    (md + 0.5).clamp(0.0, 1.0)
}

fn bbox(pts: &[(f32, f32)], pad: f32) -> (f32, f32, f32, f32) {
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pts {
        b = (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1));
    }
    (b.0 - pad, b.1 - pad, b.2 + pad, b.3 + pad)
}

pub fn ellipse_points(a: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)> {
    let (cx, cy) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (rx, ry) = ((b.0 - a.0).abs() / 2.0, (b.1 - a.1).abs() / 2.0);
    (0..128)
        .map(|i| {
            let t = i as f32 / 128.0 * std::f32::consts::TAU;
            (cx + rx * t.cos(), cy + ry * t.sin())
        })
        .collect()
}

/// Arrow head triangle for a shaft from `a` to `b`, plus the point where the shaft should stop.
pub fn arrow_head(a: (f32, f32), b: (f32, f32), width: f32) -> ([(f32, f32); 3], (f32, f32)) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt().max(1e-3);
    let (ux, uy) = (dx / len, dy / len);
    let hl = (width * 4.5).max(14.0).min(len * 0.9);
    let hw = hl * 0.55;
    let base = (b.0 - ux * hl, b.1 - uy * hl);
    let tri = [b, (base.0 - uy * hw, base.1 + ux * hw), (base.0 + uy * hw, base.1 - ux * hw)];
    (tri, (b.0 - ux * hl * 0.6, b.1 - uy * hl * 0.6))
}

pub fn draw_shape(img: &mut RgbaImage, shape: Shape, pts: &[(f32, f32)], width: f32, color: [u8; 4]) {
    if pts.is_empty() {
        return;
    }
    let r = (width / 2.0).max(0.5);
    let a = pts[0];
    let b = *pts.last().unwrap();
    let mut segs: Vec<(f32, f32)> = Vec::new();
    let mut closed = false;
    let mut tri: Option<[(f32, f32); 3]> = None;
    match shape {
        Shape::Pen | Shape::Marker => segs.extend_from_slice(pts),
        Shape::Line => segs.extend([a, b]),
        Shape::Arrow => {
            let (t, stop) = arrow_head(a, b, width);
            segs.extend([a, stop]);
            tri = Some(t);
        }
        Shape::Rect => {
            segs.extend([a, (b.0, a.1), b, (a.0, b.1)]);
            closed = true;
        }
        Shape::Ellipse => {
            segs = ellipse_points(a, b);
            closed = true;
        }
    }
    let mut all = segs.clone();
    if let Some(t) = tri {
        all.extend(t);
    }
    let (x0, y0, x1, y1) = bbox(&all, r + 2.0);
    let Some(mut m) = Mask::new(img, x0, y0, x1, y1) else { return };
    if segs.len() == 1 {
        m.capsule(segs[0], segs[0], r);
    }
    for w in segs.windows(2) {
        m.capsule(w[0], w[1], r);
    }
    if closed && segs.len() > 2 {
        m.capsule(*segs.last().unwrap(), segs[0], r);
    }
    if let Some(t) = tri {
        m.polygon(&t);
    }
    m.paint(img, color);
}

// ---------------------------------------------------------------- text

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum TextStyle {
    Plain,
    Outline,
    Shadow,
    Label,
}

impl TextStyle {
    pub const ALL: [TextStyle; 4] = [TextStyle::Plain, TextStyle::Outline, TextStyle::Shadow, TextStyle::Label];
    pub fn label(self) -> &'static str {
        match self {
            TextStyle::Plain => "Plain",
            TextStyle::Outline => "Outline",
            TextStyle::Shadow => "Shadow",
            TextStyle::Label => "Label",
        }
    }
}

fn is_light(c: [u8; 4]) -> bool {
    (0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32) > 140.0
}

/// Render text to its own RGBA layer. Returns the layer and the offset of its
/// top-left corner from the text anchor (the top-left of the first line).
pub fn render_text(font: &FontVec, text: &str, size: f32, color: [u8; 4], style: TextStyle) -> (RgbaImage, i32, i32) {
    let sf = font.as_scaled(PxScale::from(size));
    let lh = sf.height() + sf.line_gap();
    let pad = match style {
        TextStyle::Plain => 2.0,
        TextStyle::Outline => (size * 0.08).max(2.0) + 3.0,
        TextStyle::Shadow => size * 0.14 + 3.0,
        TextStyle::Label => (size * 0.32).max(6.0),
    }
    .ceil();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut glyphs = Vec::new();
    let mut maxw: f32 = 0.0;
    for (li, line) in lines.iter().enumerate() {
        let mut x = pad;
        let y = pad + sf.ascent() + li as f32 * lh;
        let mut prev = None;
        for ch in line.chars() {
            let id = sf.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            glyphs.push(id.with_scale_and_position(size, point(x, y)));
            x += sf.h_advance(id);
            prev = Some(id);
        }
        maxw = maxw.max(x - pad);
    }
    let th = lines.len() as f32 * lh - sf.line_gap();
    let w = ((maxw + 2.0 * pad).ceil() as usize).max(1);
    let h = ((th + 2.0 * pad).ceil() as usize).max(1);
    let mut mask = vec![0f32; w * h];
    for g in glyphs {
        if let Some(og) = font.outline_glyph(g) {
            let b = og.px_bounds();
            og.draw(|x, y, c| {
                let px = b.min.x as i32 + x as i32;
                let py = b.min.y as i32 + y as i32;
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let i = py as usize * w + px as usize;
                    mask[i] = mask[i].max(c);
                }
            });
        }
    }
    let mut out = RgbaImage::new(w as u32, h as u32);
    let contrast = if is_light(color) { [0, 0, 0, 255] } else { [255, 255, 255, 255] };
    match style {
        TextStyle::Plain => {}
        TextStyle::Label => {
            let bg = if is_light(color) { [0, 0, 0, 175] } else { [255, 255, 255, 215] };
            let rad = pad * 0.9;
            let (fw, fh) = (w as f32, h as f32);
            for y in 0..h {
                for x in 0..w {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let qx = (px - fw / 2.0).abs() - (fw / 2.0 - rad);
                    let qy = (py - fh / 2.0).abs() - (fh / 2.0 - rad);
                    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad;
                    blend(out.get_pixel_mut(x as u32, y as u32), bg, (0.5 - d).clamp(0.0, 1.0));
                }
            }
        }
        TextStyle::Outline => {
            let r = (size * 0.07).max(1.5);
            let dist = distance_field(&mask, w, h);
            for i in 0..w * h {
                let cov = (r + 0.5 - dist[i]).clamp(0.0, 1.0).max(mask[i]);
                blend(out.get_pixel_mut((i % w) as u32, (i / w) as u32), contrast, cov);
            }
        }
        TextStyle::Shadow => {
            let off = (size * 0.06).max(1.0) as usize;
            let mut sh = vec![0f32; w * h];
            for y in 0..h.saturating_sub(off) {
                for x in 0..w.saturating_sub(off) {
                    sh[(y + off) * w + x + off] = mask[y * w + x];
                }
            }
            let br = ((size * 0.05) as usize).max(1);
            box_blur(&mut sh, w, h, br);
            box_blur(&mut sh, w, h, br);
            for i in 0..w * h {
                blend(out.get_pixel_mut((i % w) as u32, (i / w) as u32), [0, 0, 0, 170], sh[i]);
            }
        }
    }
    for i in 0..w * h {
        if mask[i] > 0.0 {
            blend(out.get_pixel_mut((i % w) as u32, (i / w) as u32), color, mask[i]);
        }
    }
    (out, -(pad as i32), -(pad as i32))
}

/// Approximate Euclidean distance (pixels) to the nearest inked pixel.
fn distance_field(mask: &[f32], w: usize, h: usize) -> Vec<f32> {
    const D1: f32 = 1.0;
    const D2: f32 = std::f32::consts::SQRT_2;
    let mut d: Vec<f32> = mask.iter().map(|&m| if m >= 0.5 { 0.0 } else { 1e9 }).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + D1);
            }
            if y > 0 {
                v = v.min(d[i - w] + D1);
                if x > 0 {
                    v = v.min(d[i - w - 1] + D2);
                }
                if x + 1 < w {
                    v = v.min(d[i - w + 1] + D2);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut v = d[i];
            if x + 1 < w {
                v = v.min(d[i + 1] + D1);
            }
            if y + 1 < h {
                v = v.min(d[i + w] + D1);
                if x + 1 < w {
                    v = v.min(d[i + w + 1] + D2);
                }
                if x > 0 {
                    v = v.min(d[i + w - 1] + D2);
                }
            }
            d[i] = v;
        }
    }
    d
}

fn box_blur(m: &mut [f32], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0f32; w * h];
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let mut acc = 0.0;
        for x in 0..(r + 1).min(w) {
            acc += m[y * w + x];
        }
        for x in 0..w {
            tmp[y * w + x] = acc * norm;
            if x + r + 1 < w {
                acc += m[y * w + x + r + 1];
            }
            if x >= r {
                acc -= m[y * w + x - r];
            }
        }
    }
    for x in 0..w {
        let mut acc = 0.0;
        for y in 0..(r + 1).min(h) {
            acc += tmp[y * w + x];
        }
        for y in 0..h {
            m[y * w + x] = acc * norm;
            if y + r + 1 < h {
                acc += tmp[(y + r + 1) * w + x];
            }
            if y >= r {
                acc -= tmp[(y - r) * w + x];
            }
        }
    }
}

/// Fonts available for text annotation (system fonts; nothing is bundled).
pub fn system_fonts() -> Vec<(String, PathBuf)> {
    let mut list: Vec<(&str, PathBuf)> = Vec::new();
    #[cfg(windows)]
    {
        let dir = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
        for (n, f) in [
            ("Segoe UI Bold", "segoeuib.ttf"),
            ("Segoe UI", "segoeui.ttf"),
            ("Arial Bold", "arialbd.ttf"),
            ("Arial", "arial.ttf"),
            ("Arial Black", "ariblk.ttf"),
            ("Impact", "impact.ttf"),
            ("Georgia", "georgia.ttf"),
            ("Times New Roman", "times.ttf"),
            ("Verdana Bold", "verdanab.ttf"),
            ("Trebuchet Bold", "trebucbd.ttf"),
            ("Consolas", "consola.ttf"),
            ("Courier New", "cour.ttf"),
            ("Comic Sans", "comic.ttf"),
            ("Segoe Print", "segoepr.ttf"),
            ("Segoe Script", "segoesc.ttf"),
        ] {
            list.push((n, dir.join(f)));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let s = PathBuf::from("/System/Library/Fonts/Supplemental");
        list.push(("Helvetica", PathBuf::from("/System/Library/Fonts/Helvetica.ttc")));
        for (n, f) in [
            ("Arial Bold", "Arial Bold.ttf"),
            ("Arial", "Arial.ttf"),
            ("Arial Black", "Arial Black.ttf"),
            ("Impact", "Impact.ttf"),
            ("Georgia", "Georgia.ttf"),
            ("Times New Roman", "Times New Roman.ttf"),
            ("Verdana Bold", "Verdana Bold.ttf"),
            ("Trebuchet Bold", "Trebuchet MS Bold.ttf"),
            ("Courier New", "Courier New.ttf"),
            ("Comic Sans", "Comic Sans MS.ttf"),
            ("Marker Felt", "MarkerFelt.ttc"),
        ] {
            list.push((n, s.join(f)));
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        for (n, f) in [
            ("DejaVu Sans Bold", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
            ("DejaVu Sans", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        ] {
            list.push((n, PathBuf::from(f)));
        }
    }
    list.into_iter().filter(|(_, p)| p.exists()).map(|(n, p)| (n.to_string(), p)).collect()
}

pub fn load_font(path: &std::path::Path) -> Option<FontVec> {
    let bytes = std::fs::read(path).ok()?;
    FontVec::try_from_vec_and_index(bytes, 0).ok()
}
