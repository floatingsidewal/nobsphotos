//! What a photo file holds besides its pixels: EXIF, colour profile, XMP, IPTC,
//! text notes. Save (Ctrl+S) reads it from the original and writes it into the
//! edited file, so an edit doesn't cost the date, the camera or the place.
//!
//! The pixels we write are already turned the right way up and may have a new
//! size, so whatever describes the old pixels is corrected (orientation, pixel
//! dimensions) or removed (embedded thumbnails and previews). What a format has
//! no room for ends up in `Meta::lost`, and the app tells the user.

use crate::formats::{self, OutFmt};
use anyhow::{Result, bail};
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, RgbaImage};
use std::io::Cursor;

const EXIF_HEAD: &[u8] = b"Exif\0\0";
const XMP_HEAD: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const XMP_EXT_HEAD: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";
const ICC_HEAD: &[u8] = b"ICC_PROFILE\0";
const IRB_HEAD: &[u8] = b"Photoshop 3.0\0";
const XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";

const LOST_EXIF: &str = "the EXIF data (date, camera, location)";
const LOST_XMP: &str = "the XMP data";
const LOST_ICC: &str = "the colour profile";
const LOST_IPTC: &str = "the IPTC caption data";
const LOST_DEEP: &str = "16-bit colour (it is 8-bit now)";
const LOST_HDR: &str = "the HDR data";
const LOST_CREDENTIALS: &str = "the content credentials";
const LOST_OTHER: &str = "some extra embedded data";
const LOST_TAGS: &str = "some extra TIFF tags";
const LOST_TEXT: &str = "text notes inside the file";
const LOST_NOTES: &str = "the camera maker's private notes";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Jpeg,
    Png,
    Gif,
    Webp,
    Tiff,
    Bmp,
    Heif, // HEIC and AVIF share a container
    Other,
}

/// By content, not by extension: files are often named wrongly.
fn kind(b: &[u8]) -> Kind {
    match b {
        [0xFF, 0xD8, 0xFF, ..] => Kind::Jpeg,
        [0x89, b'P', b'N', b'G', ..] => Kind::Png,
        [b'G', b'I', b'F', b'8', ..] => Kind::Gif,
        [b'I', b'I', 42 | 43, 0, ..] | [b'M', b'M', 0, 42 | 43, ..] => Kind::Tiff,
        [b'B', b'M', ..] => Kind::Bmp,
        _ if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") => Kind::Webp,
        _ if b.get(4..8) == Some(b"ftyp") => Kind::Heif,
        _ => Kind::Other,
    }
}

// ---------------------------------------------------------------- bytes

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn be16(b: &[u8], o: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(o..o.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn be32(b: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn le32(b: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// `n` bytes at `o`, if they are all there.
fn sub(b: &[u8], o: usize, n: usize) -> Option<&[u8]> {
    b.get(o..o.checked_add(n)?)
}

// ---------------------------------------------------------------- more than one picture

/// A file that holds more than the one picture we show and edit. Writing the
/// edit over it would destroy the rest.
pub struct Extra {
    /// "… is an animation"
    pub what: &'static str,
    /// What the saved file is called: "name (first frame).gif"
    pub suffix: &'static str,
}

pub fn extra_content(b: &[u8]) -> Option<Extra> {
    const ANIM: Extra = Extra {
        what: "is an animation",
        suffix: "first frame",
    };
    match kind(b) {
        Kind::Gif => (gif_blocks(b).0 > 1).then_some(ANIM),
        Kind::Png => {
            let frames = png_chunks(b)
                .iter()
                .find(|(t, _)| t == b"acTL")
                .and_then(|(_, d)| be32(d, 0));
            (frames.unwrap_or(1) > 1).then_some(ANIM)
        }
        Kind::Webp => {
            (riff_chunks(b).iter().filter(|(t, _)| t == b"ANMF").count() > 1).then_some(ANIM)
        }
        Kind::Heif => {
            let n = be32(b, 0).unwrap_or(0).min(b.len());
            let seq = b
                .get(8..n)
                .unwrap_or(&[])
                .as_chunks::<4>()
                .0
                .iter()
                .any(|c| c == b"avis" || c == b"hevc");
            seq.then_some(ANIM)
        }
        Kind::Tiff => {
            let (pages, layers) = tiff_pages(b);
            if pages > 1 {
                Some(Extra {
                    what: "has more than one page",
                    suffix: "page 1",
                })
            } else if layers {
                Some(Extra {
                    what: "has layers",
                    suffix: "flat",
                })
            } else {
                None
            }
        }
        Kind::Jpeg => {
            let (_, end) = jpeg_segments(b)?;
            // Motion photos: a short video sits behind the picture.
            find(b.get(end..)?, b"ftyp").map(|_| Extra {
                what: "is a motion photo with a video inside",
                suffix: "still",
            })
        }
        _ => None,
    }
}

/// (full pages, has Photoshop layers). Reduced-size copies of a page don't count.
fn tiff_pages(b: &[u8]) -> (usize, bool) {
    let Some(le) = tiff_le(b) else {
        return (1, false);
    };
    let r = R { b, le };
    let big = r.u16(2) == Some(43);
    let int = |o: usize| if big { r.u64(o) } else { r.u32(o) };
    let (esize, head) = if big { (20, 8) } else { (12, 2) };
    let (mut pages, mut layers) = (0, false);
    let mut seen = std::collections::HashSet::new();
    let mut off = if big { r.u64(8) } else { r.u32(4) }.unwrap_or(0);
    while off != 0 && seen.insert(off) {
        let Some(n) = (if big { r.u64(off) } else { r.u16(off) }).filter(|n| *n <= 65535) else {
            break;
        };
        let mut reduced = false;
        for i in 0..n {
            let e = off + head + i * esize;
            match r.u16(e) {
                Some(254) => reduced = r.u32(e + if big { 12 } else { 8 }).unwrap_or(0) & 1 == 1,
                Some(37724) => layers = true,
                _ => {}
            }
        }
        if !reduced {
            pages += 1;
        }
        off = int(off + head + n * esize).unwrap_or(0);
    }
    (pages, layers)
}

// ---------------------------------------------------------------- the metadata

/// Format-specific odds and ends that only make sense in the same format.
enum Native {
    None,
    Jpeg {
        density: Option<[u8; 5]>,
        comments: Vec<Vec<u8>>,
    },
    Png(Vec<([u8; 4], Vec<u8>)>),
    Gif(Vec<u8>),
    Bmp([u8; 8]),
}

pub struct Meta {
    /// A complete little TIFF, the way every format embeds EXIF.
    exif: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
    xmp: Option<String>,
    /// Photoshop resource blocks: IPTC captions, copyright flag, resolution.
    irb: Option<Vec<u8>>,
    /// IPTC as TIFF stores it, outside the Photoshop blocks.
    iptc: Option<Vec<u8>>,
    native: Native,
    /// What the saved file can't hold, in words for the user.
    pub lost: Vec<&'static str>,
}

impl Meta {
    /// Read everything from the original file `b`, corrected for an edited
    /// picture of `w` × `h` that is stored the right way up.
    pub fn read(b: &[u8], w: u32, h: u32) -> Meta {
        let mut m = Meta {
            exif: None,
            icc: None,
            xmp: None,
            irb: None,
            iptc: None,
            native: Native::None,
            lost: Vec::new(),
        };
        let mut xmp: Option<Vec<u8>> = None;
        match kind(b) {
            Kind::Jpeg => m.read_jpeg(b, &mut xmp),
            Kind::Png => m.read_png(b, &mut xmp),
            Kind::Webp => {
                for (t, d) in riff_chunks(b) {
                    match &t {
                        b"ICCP" => m.icc = Some(d.to_vec()),
                        b"EXIF" => m.exif = Some(d.strip_prefix(EXIF_HEAD).unwrap_or(d).to_vec()),
                        b"XMP " => xmp = Some(d.to_vec()),
                        _ => {}
                    }
                }
            }
            Kind::Tiff => m.read_tiff(b, &mut xmp),
            Kind::Gif => {
                let (_, blocks, x) = gif_blocks(b);
                m.native = Native::Gif(blocks);
                xmp = x;
            }
            Kind::Bmp => {
                if le32(b, 14).unwrap_or(0) >= 40
                    && let Some(d) = b.get(38..46)
                {
                    m.native = Native::Bmp(d.try_into().unwrap());
                }
                if le32(b, 14).unwrap_or(0) >= 124
                    && matches!(b.get(70..74), Some(b"DEBM" | b"KNIL"))
                {
                    m.lose(LOST_ICC);
                }
            }
            Kind::Heif => m.read_heif(b, &mut xmp),
            Kind::Other => {
                if b.ends_with(b"TRUEVISION-XFILE.\0")
                    && b.len() > 26
                    && le32(b, b.len() - 26).unwrap_or(0) != 0
                {
                    m.lose(LOST_OTHER); // TGA author, date and comment block
                }
            }
        }
        if deep(b) {
            m.lose(LOST_DEEP);
        }
        if let Some(x) = xmp {
            match String::from_utf8(x) {
                Ok(s) => m.xmp = Some(clean_xmp(s, w, h)),
                Err(_) => m.lose(LOST_XMP),
            }
        }
        if let Some(mut e) = m.exif.take() {
            if clean_exif(&mut e, w, h).is_some() {
                m.exif = Some(e);
            } else {
                m.lose(LOST_EXIF);
            }
        }
        m
    }

    /// The file is of a kind that has EXIF, so if we found none we missed it.
    pub fn exif_missing(&mut self) {
        if self.exif.is_none() {
            self.lose(LOST_EXIF);
        }
    }

    /// `lost`, without what any conversion changes about the pixels (16-bit
    /// colour, HDR) or what only means something in the old format.
    pub fn lost_metadata(&self) -> Vec<&'static str> {
        const METADATA: &[&str] = &[
            LOST_EXIF,
            LOST_XMP,
            LOST_ICC,
            LOST_IPTC,
            LOST_TEXT,
            LOST_NOTES,
            LOST_CREDENTIALS,
            LOST_OTHER,
        ];
        self.lost
            .iter()
            .copied()
            .filter(|l| METADATA.contains(l))
            .collect()
    }

    fn lose(&mut self, what: &'static str) {
        if !self.lost.contains(&what) {
            self.lost.push(what);
        }
    }

    fn read_jpeg(&mut self, b: &[u8], xmp: &mut Option<Vec<u8>>) {
        let Some((segs, end)) = jpeg_segments(b) else {
            return;
        };
        let mut icc: Vec<(u8, &[u8])> = Vec::new();
        let mut irb = Vec::new();
        let (mut density, mut comments, mut mpf, mut hdr) = (None, Vec::new(), false, false);
        for (m, d) in segs {
            match m {
                0xE0 if d.starts_with(b"JFIF\0") => {
                    density = d.get(7..12).map(|x| x.try_into().unwrap())
                }
                0xE1 if d.starts_with(EXIF_HEAD) => {
                    self.exif
                        .get_or_insert_with(|| d[EXIF_HEAD.len()..].to_vec());
                }
                0xE1 if d.starts_with(XMP_HEAD) => {
                    xmp.get_or_insert_with(|| d[XMP_HEAD.len()..].to_vec());
                }
                0xE1 if d.starts_with(XMP_EXT_HEAD) => self.lose(LOST_OTHER), // depth maps, stale originals
                0xE2 if d.starts_with(ICC_HEAD) && d.len() > 14 => icc.push((d[12], &d[14..])),
                0xE2 if d.starts_with(b"MPF\0") => mpf = true,
                0xE2 if d.starts_with(b"urn:iso:std:iso:ts:21496") => hdr = true,
                0xEB if find(d, b"c2pa").is_some() => self.lose(LOST_CREDENTIALS),
                0xEB if d.starts_with(b"JP") => {} // a later part of the credentials
                0xED if d.starts_with(IRB_HEAD) => irb.extend_from_slice(&d[IRB_HEAD.len()..]),
                0xFE => comments.push(d.to_vec()),
                // Thumbnail, encoder settings.
                0xE0 | 0xEE => {}
                0xEC if d.starts_with(b"Ducky") => {}
                0xE1..=0xEF => self.lose(LOST_OTHER),
                _ => {}
            }
        }
        icc.sort_by_key(|(i, _)| *i);
        if !icc.is_empty() {
            self.icc = Some(icc.iter().flat_map(|(_, d)| d.iter().copied()).collect());
        }
        if !irb.is_empty() {
            self.set_irb(&irb);
        }
        // Behind the picture: previews (fine to drop, they are stale), or an HDR
        // gain map, or something of the phone maker's.
        let tail = b.get(end..).unwrap_or(&[]);
        if hdr || find(tail, b"hdrgm:").is_some() || find(tail, b"HDRGainMap").is_some() {
            self.lose(LOST_HDR);
        } else if !mpf && tail.iter().any(|x| *x != 0) {
            self.lose(LOST_OTHER);
        }
        self.native = Native::Jpeg { density, comments };
    }

    fn read_png(&mut self, b: &[u8], xmp: &mut Option<Vec<u8>>) {
        // The decoder unpacks the compressed ones.
        if let Ok(mut d) = image::codecs::png::PngDecoder::new(Cursor::new(b)) {
            self.icc = d.icc_profile().ok().flatten();
        }
        let mut keep = Vec::new();
        let (mut old_exif, mut packed_xmp) = (false, false);
        for (t, d) in png_chunks(b) {
            match &t {
                b"eXIf" => self.exif = Some(d.strip_prefix(EXIF_HEAD).unwrap_or(d).to_vec()),
                b"iTXt" if d.starts_with(XMP_KEYWORD) => match itxt_text(d) {
                    Some(x) => *xmp = Some(x.to_vec()),
                    None => packed_xmp = true,
                },
                b"tEXt" | b"zTXt" | b"iTXt" => {
                    // ImageMagick's way of storing EXIF, from before PNG had a chunk for it.
                    if d.starts_with(b"Raw profile type exif\0")
                        || d.starts_with(b"Raw profile type APP1\0")
                    {
                        old_exif = true;
                    } else {
                        keep.push((t, d.to_vec()));
                    }
                }
                b"gAMA" | b"cHRM" | b"sRGB" | b"cICP" | b"mDCV" | b"cLLI" | b"pHYs" => {
                    keep.push((t, d.to_vec()))
                }
                // Describe the old pixels or the old file.
                b"IHDR" | b"PLTE" | b"IDAT" | b"IEND" | b"iCCP" | b"tRNS" | b"sBIT" | b"bKGD"
                | b"hIST" | b"sPLT" | b"tIME" | b"iDOT" | b"acTL" | b"fcTL" | b"fdAT" => {}
                b"caBX" => self.lose(LOST_CREDENTIALS),
                _ if t[3].is_ascii_lowercase() => keep.push((t, d.to_vec())), // marked safe to copy
                _ => self.lose(LOST_OTHER),
            }
        }
        if packed_xmp && xmp.is_none() {
            *xmp = image::codecs::png::PngDecoder::new(Cursor::new(b))
                .ok()
                .and_then(|mut d| d.xmp_metadata().ok()?);
            if xmp.is_none() {
                self.lose(LOST_XMP);
            }
        }
        if old_exif && self.exif.is_none() {
            self.lose(LOST_EXIF);
        }
        self.native = Native::Png(keep);
    }

    fn read_tiff(&mut self, b: &[u8], xmp: &mut Option<Vec<u8>>) {
        let Some(le) = tiff_le(b) else { return };
        let r = R { b, le };
        let ents = if r.u16(2) == Some(42) {
            r.u32(4).and_then(|o| r.ifd(o, 0))
        } else {
            None
        };
        let Some(ents) = ents else {
            self.lose(LOST_EXIF); // BigTIFF, or damaged
            return;
        };
        let mut keep = Vec::new();
        for e in ents {
            match (e.tag, &e.val) {
                (700, Val::Raw(d)) => *xmp = Some(d.clone()),
                (33723, Val::Raw(d)) => self.iptc = Some(d.clone()),
                (34377, Val::Raw(d)) => self.set_irb(d),
                (34675, Val::Raw(d)) => self.icc = Some(d.clone()),
                (tag, _) if TIFF_KEEP.contains(&tag) => keep.push(e),
                (tag, _) if TIFF_LAYOUT.contains(&tag) => {}
                _ => self.lose(LOST_TAGS),
            }
        }
        if !keep.is_empty() {
            let mut o = Out::new(le);
            let at = o.ifd(keep);
            self.exif = Some(o.finish(at));
        }
    }

    fn read_heif(&mut self, b: &[u8], xmp: &mut Option<Vec<u8>>) {
        let Some(h) = heif_items(b) else { return };
        // The EXIF item starts with the distance to the TIFF header.
        self.exif = h
            .exif
            .and_then(|e| Some(e.get(4 + be32(&e, 0)?..)?.to_vec()));
        *xmp = h.xmp;
        self.icc = h.icc;
        if h.hdr {
            self.lose(LOST_HDR);
        }
        if h.deep {
            self.lose("10-bit colour (it is 8-bit now)");
        }
    }

    /// Keep the blocks about the photo; drop thumbnails, guides and the like.
    fn set_irb(&mut self, d: &[u8]) {
        let (mut out, mut o) = (Vec::new(), 0);
        while let Some(head) = sub(d, o, 7) {
            if &head[..4] != b"8BIM" {
                break;
            }
            let id = u16::from_be_bytes([head[4], head[5]]);
            let name = (head[6] as usize + 2) & !1;
            let Some(n) = be32(d, o + 6 + name) else {
                break;
            };
            let end = o + 10 + name + n;
            let Some(block) = d.get(o..end) else { break };
            match id {
                0x03ED | 0x0404 | 0x040A | 0x040B | 0x0425 => {
                    out.extend_from_slice(block);
                    if n % 2 == 1 {
                        out.push(0);
                    }
                }
                2000..=2998 => self.lose("the clipping paths"),
                _ => {}
            }
            o = end + n % 2;
        }
        if !out.is_empty() {
            self.irb = Some(out);
        } else if find(d, &[b'8', b'B', b'I', b'M', 4, 4]).is_some() {
            self.lose(LOST_IPTC);
        }
    }

    // ------------------------------------------------------------ writing

    /// Encode `img` as `fmt` with this metadata in it.
    pub fn encode(&mut self, img: &RgbaImage, fmt: OutFmt) -> Result<Vec<u8>> {
        let gray = self.fit_profile(img, fmt);
        let (w, h) = img.dimensions();
        let mut out = Cursor::new(Vec::new());
        match fmt {
            OutFmt::Tiff => return self.write_tiff(img, gray),
            OutFmt::Avif => {
                let mut enc =
                    image::codecs::avif::AvifEncoder::new_with_speed_quality(&mut out, 7, 82);
                if let Some(e) = self.exif.take()
                    && enc.set_exif_metadata(e).is_err()
                {
                    self.lose(LOST_EXIF);
                }
                enc.write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)?;
            }
            OutFmt::Jpg if gray => {
                let l = luma(img);
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).write_image(
                    &l,
                    w,
                    h,
                    ExtendedColorType::L8,
                )?;
            }
            OutFmt::Png if gray => {
                image::codecs::png::PngEncoder::new(&mut out).write_image(
                    &luma(img),
                    w,
                    h,
                    ExtendedColorType::L8,
                )?;
            }
            _ => formats::encode(img, fmt, &mut out)?,
        }
        let b = out.into_inner();
        Ok(match fmt {
            OutFmt::Jpg => self.wrap_jpeg(b)?,
            OutFmt::Png => self.wrap_png(b)?,
            OutFmt::Webp => self.wrap_webp(b, w, h, !formats::is_opaque(img))?,
            OutFmt::Gif => self.wrap_gif(b)?,
            OutFmt::Bmp => {
                let mut b = b;
                if let Native::Bmp(d) = &self.native
                    && let Some(at) = b.get_mut(38..46)
                {
                    at.copy_from_slice(d);
                }
                self.lose_rest();
                b
            }
            _ => {
                self.lose_rest();
                b
            }
        })
    }

    /// A profile only fits pixels of its own kind. We always hold RGB, so CMYK
    /// profiles go, and grey ones stay only if the picture is still grey and
    /// can be written as grey. Returns whether to write grey pixels.
    fn fit_profile(&mut self, img: &RgbaImage, fmt: OutFmt) -> bool {
        match self.icc.as_deref().and_then(|p| p.get(16..20)) {
            Some(b"RGB ") | None => false,
            Some(b"GRAY")
                if matches!(fmt, OutFmt::Jpg | OutFmt::Png | OutFmt::Tiff)
                    && img
                        .pixels()
                        .all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255) =>
            {
                true
            }
            Some(space) => {
                let cmyk = space == b"CMYK";
                self.icc = None;
                self.lose(if cmyk {
                    "CMYK colour (it is RGB now)"
                } else {
                    LOST_ICC
                });
                false
            }
        }
    }

    /// Whatever hasn't been written by now has no place in this format.
    fn lose_rest(&mut self) {
        if self.exif.take().is_some() {
            self.lose(LOST_EXIF);
        }
        if self.xmp.take().is_some() {
            self.lose(LOST_XMP);
        }
        if self.icc.take().is_some() {
            self.lose(LOST_ICC);
        }
        let irb = self.irb.take();
        if self.iptc.take().is_some() || irb.is_some_and(|d| irb_iptc(&d).is_some()) {
            self.lose(LOST_IPTC);
        }
        let text = match &self.native {
            Native::Jpeg { comments, .. } => !comments.is_empty(),
            Native::Png(c) => c
                .iter()
                .any(|(t, _)| t.ends_with(b"Xt") || t.ends_with(b"XT")),
            Native::Gif(b) => !b.is_empty(),
            _ => false,
        };
        self.native = Native::None;
        if text {
            self.lose(LOST_TEXT);
        }
    }

    fn wrap_jpeg(&mut self, b: Vec<u8>) -> Result<Vec<u8>> {
        // The encoder starts with SOI and a JFIF header.
        let jfif = if b.get(2..4) == Some(&[0xFF, 0xE0]) {
            4 + be16(&b, 4).unwrap_or(0) - 2 + 2
        } else {
            2
        };
        let mut out = b[..2].to_vec();
        let native = std::mem::replace(&mut self.native, Native::None);
        let (density, comments) = match native {
            Native::Jpeg { density, comments } => (density, comments),
            n => {
                self.native = n;
                (None, Vec::new())
            }
        };
        if density.is_some() || self.exif.is_none() {
            let mut head = b[2..jfif].to_vec();
            if let (Some(d), Some(at)) = (density, head.get_mut(11..16)) {
                at.copy_from_slice(&d);
            }
            out.extend_from_slice(&head);
        }
        fn seg(out: &mut Vec<u8>, marker: u8, parts: &[&[u8]]) -> bool {
            let n = 2 + parts.iter().map(|p| p.len()).sum::<usize>();
            if n > 65535 {
                return false;
            }
            out.extend_from_slice(&[0xFF, marker]);
            out.extend_from_slice(&(n as u16).to_be_bytes());
            parts.iter().for_each(|p| out.extend_from_slice(p));
            true
        }
        if let Some(e) = self.exif.take()
            && !seg(&mut out, 0xE1, &[EXIF_HEAD, &e])
        {
            // RAW files often have maker notes too big for a JPEG.
            let small = without_maker_note(&e);
            if small.is_some_and(|e| seg(&mut out, 0xE1, &[EXIF_HEAD, &e])) {
                self.lose(LOST_NOTES);
            } else {
                self.lose(LOST_EXIF);
            }
        }
        if let Some(x) = self.xmp.take()
            && !seg(&mut out, 0xE1, &[XMP_HEAD, x.as_bytes()])
            && !seg(&mut out, 0xE1, &[XMP_HEAD, unpad_xmp(&x).as_bytes()])
        {
            self.lose(LOST_XMP);
        }
        if let Some(p) = self.icc.take() {
            let parts: Vec<&[u8]> = p.chunks(65519).collect();
            if parts.len() > 255 {
                self.lose(LOST_ICC);
            } else {
                for (i, c) in parts.iter().enumerate() {
                    seg(
                        &mut out,
                        0xE2,
                        &[ICC_HEAD, &[i as u8 + 1, parts.len() as u8], c],
                    );
                }
            }
        }
        let mut irb = self.irb.take().unwrap_or_default();
        if let Some(i) = self.iptc.take()
            && irb_iptc(&irb).is_none()
        {
            irb.extend_from_slice(b"8BIM\x04\x04\0\0");
            irb.extend_from_slice(&(i.len() as u32).to_be_bytes());
            irb.extend_from_slice(&i);
            irb.resize(irb.len() + i.len() % 2, 0);
        }
        if !irb.is_empty() && !seg(&mut out, 0xED, &[IRB_HEAD, &irb]) {
            self.lose(LOST_IPTC);
        }
        for c in comments {
            seg(&mut out, 0xFE, &[&c]);
        }
        self.lose_rest();
        out.extend_from_slice(&b[jfif..]);
        Ok(out)
    }

    fn wrap_png(&mut self, b: Vec<u8>) -> Result<Vec<u8>> {
        const AFTER_IHDR: usize = 8 + 25;
        if b.get(12..16) != Some(b"IHDR") {
            bail!("unexpected PNG layout");
        }
        let mut out = b[..AFTER_IHDR].to_vec();
        let mut chunk = |t: &[u8; 4], d: &[u8]| {
            out.extend_from_slice(&(d.len() as u32).to_be_bytes());
            let at = out.len();
            out.extend_from_slice(t);
            out.extend_from_slice(d);
            let crc = crc32(&out[at..]);
            out.extend_from_slice(&crc.to_be_bytes());
        };
        if let Some(p) = self.icc.take() {
            let mut d = b"ICC profile\0\0".to_vec();
            d.extend_from_slice(&zlib_stored(&p));
            chunk(b"iCCP", &d);
        }
        match std::mem::replace(&mut self.native, Native::None) {
            Native::Png(keep) => keep.iter().for_each(|(t, d)| chunk(t, d)),
            n => self.native = n,
        }
        if let Some(e) = self.exif.take() {
            chunk(b"eXIf", &e);
        }
        if let Some(x) = self.xmp.take() {
            let mut d = XMP_KEYWORD.to_vec();
            d.extend_from_slice(&[0, 0, 0, 0, 0]); // not compressed, no language
            d.extend_from_slice(x.as_bytes());
            chunk(b"iTXt", &d);
        }
        self.lose_rest();
        out.extend_from_slice(&b[AFTER_IHDR..]);
        Ok(out)
    }

    fn wrap_webp(&mut self, b: Vec<u8>, w: u32, h: u32, alpha: bool) -> Result<Vec<u8>> {
        let (icc, exif, xmp) = (self.icc.take(), self.exif.take(), self.xmp.take());
        self.lose_rest();
        if icc.is_none() && exif.is_none() && xmp.is_none() {
            return Ok(b);
        }
        let flags = (icc.is_some() as u8) << 5
            | (alpha as u8) << 4
            | (exif.is_some() as u8) << 3
            | (xmp.is_some() as u8) << 2;
        let mut head = vec![flags, 0, 0, 0];
        head.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        head.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
        let mut chunk = |t: &[u8; 4], d: &[u8]| {
            out.extend_from_slice(t);
            out.extend_from_slice(&(d.len() as u32).to_le_bytes());
            out.extend_from_slice(d);
            if d.len() % 2 == 1 {
                out.push(0);
            }
        };
        chunk(b"VP8X", &head);
        if let Some(d) = icc {
            chunk(b"ICCP", &d);
        }
        for (t, d) in riff_chunks(&b) {
            if &t != b"VP8X" {
                chunk(&t, d);
            }
        }
        if let Some(d) = exif {
            chunk(b"EXIF", &d);
        }
        if let Some(d) = xmp {
            chunk(b"XMP ", d.as_bytes());
        }
        let n = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&n.to_le_bytes());
        Ok(out)
    }

    fn wrap_gif(&mut self, mut b: Vec<u8>) -> Result<Vec<u8>> {
        if b.pop() != Some(0x3B) {
            bail!("unexpected GIF layout");
        }
        match std::mem::replace(&mut self.native, Native::None) {
            Native::Gif(blocks) => b.extend_from_slice(&blocks),
            n => self.native = n,
        }
        if let Some(x) = self.xmp.take() {
            // The packet is stored raw; this tail makes readers that expect
            // length-prefixed blocks come out at its end.
            b.extend_from_slice(b"\x21\xFF\x0BXMP DataXMP");
            b.extend_from_slice(x.as_bytes());
            b.push(1);
            b.extend((0..=255u8).rev());
            b.push(0);
        }
        self.lose_rest();
        b.push(0x3B);
        Ok(b)
    }

    fn write_tiff(&mut self, img: &RgbaImage, gray: bool) -> Result<Vec<u8>> {
        let (w, h) = img.dimensions();
        let opaque = formats::is_opaque(img);
        let (px, ch) = if gray {
            (luma(img), 1usize)
        } else if opaque {
            (formats::flatten(img).into_raw(), 3)
        } else {
            (img.as_raw().clone(), 4)
        };
        if px.len() > 4_000_000_000 {
            bail!("this picture is too big for a TIFF file");
        }
        let mut ents = Vec::new();
        let mut le = true;
        if let Some(e) = self.exif.take() {
            le = tiff_le(&e).unwrap_or(true);
            let r = R { b: &e, le };
            match r.u32(4).and_then(|o| r.ifd(o, 0)) {
                Some(v) => {
                    ents = v
                        .into_iter()
                        .filter(|e| TIFF_KEEP.contains(&e.tag))
                        .collect()
                }
                None => self.lose(LOST_EXIF),
            }
        }
        let mut o = Out::new(le);
        let row = w as usize * ch;
        let rows = (65536 / row.max(1)).max(1);
        let (mut offs, mut lens) = (Vec::new(), Vec::new());
        for s in px.chunks(row * rows) {
            offs.push(o.b.len() as u32);
            lens.push(s.len() as u32);
            o.b.extend_from_slice(s);
        }
        let blob = |tag, d: Vec<u8>| Ent {
            tag,
            typ: 7,
            count: d.len() as u32,
            val: Val::Raw(d),
        };
        ents.extend([
            o.longs(256, &[w]),
            o.longs(257, &[h]),
            o.shorts(258, &vec![8; ch]),
            o.shorts(259, &[1]),
            o.shorts(262, &[if gray { 1 } else { 2 }]),
            o.longs(273, &offs),
            o.shorts(274, &[1]),
            o.shorts(277, &[ch as u16]),
            o.longs(278, &[rows as u32]),
            o.longs(279, &lens),
            o.shorts(284, &[1]),
        ]);
        if ch == 4 {
            ents.push(o.shorts(338, &[2]));
        }
        if let Some(x) = self.xmp.take() {
            ents.push(Ent {
                typ: 1,
                ..blob(700, x.into_bytes())
            });
        }
        let irb = self.irb.take();
        if let Some(i) = self
            .iptc
            .take()
            .or_else(|| irb_iptc(irb.as_deref()?).map(|d| d.to_vec()))
        {
            ents.push(blob(33723, i));
        }
        if let Some(d) = irb {
            ents.push(Ent {
                typ: 1,
                ..blob(34377, d)
            });
        }
        if let Some(d) = self.icc.take() {
            ents.push(blob(34675, d));
        }
        self.lose_rest();
        let at = o.ifd(ents);
        Ok(o.finish(at))
    }
}

fn luma(img: &RgbaImage) -> Vec<u8> {
    img.pixels().map(|p| p[0]).collect()
}

/// More than 8 bits per channel in the original?
fn deep(b: &[u8]) -> bool {
    (|| {
        let dec = ImageReader::new(Cursor::new(b))
            .with_guessed_format()
            .ok()?
            .into_decoder()
            .ok()?;
        let c = dec.original_color_type();
        Some(c.bits_per_pixel() / c.channel_count().max(1) as u16 > 8)
    })()
    .unwrap_or(false)
}

// ---------------------------------------------------------------- containers

type Segments<'a> = Vec<(u8, &'a [u8])>;

/// The header segments (marker, payload) and where the picture ends.
fn jpeg_segments(b: &[u8]) -> Option<(Segments<'_>, usize)> {
    if b.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let (mut o, mut segs, mut scanning) = (2, Vec::new(), false);
    loop {
        // To the next marker. Inside a scan, FF00 is data and FFD0–D7 are restarts.
        while *b.get(o)? != 0xFF || (scanning && matches!(*b.get(o + 1)?, 0 | 0xD0..=0xD7)) {
            o += 1;
        }
        let m = *b.get(o + 1)?;
        match m {
            0xFF => o += 1, // fill byte
            0xD9 => return Some((segs, o + 2)),
            0 | 1 | 0xD0..=0xD8 => o += 2,
            _ => {
                let n = be16(b, o + 2)?;
                let d = sub(b, o + 4, n.checked_sub(2)?)?;
                if m == 0xDA {
                    scanning = true;
                } else if !scanning {
                    segs.push((m, d));
                }
                o += 2 + n;
            }
        }
    }
}

type Chunks<'a> = Vec<([u8; 4], &'a [u8])>;

fn png_chunks(b: &[u8]) -> Chunks<'_> {
    let (mut o, mut v) = (8, Vec::new());
    while let (Some(n), Some(t)) = (be32(b, o), sub(b, o + 4, 4)) {
        let Some(d) = sub(b, o + 8, n) else { break };
        v.push((t.try_into().unwrap(), d));
        o += 12 + n;
    }
    v
}

fn riff_chunks(b: &[u8]) -> Chunks<'_> {
    let (mut o, mut v) = (12, Vec::new());
    while let (Some(t), Some(n)) = (sub(b, o, 4), le32(b, o + 4)) {
        let Some(d) = sub(b, o + 8, n) else { break };
        v.push((t.try_into().unwrap(), d));
        o += 8 + n + n % 2;
    }
    v
}

/// The text of an uncompressed iTXt chunk.
fn itxt_text(d: &[u8]) -> Option<&[u8]> {
    let o = find(d, &[0])?;
    if *d.get(o + 1)? != 0 {
        return None;
    }
    let rest = d.get(o + 3..)?;
    let rest = rest.get(find(rest, &[0])? + 1..)?;
    rest.get(find(rest, &[0])? + 1..)
}

/// (frames, comment and application blocks to keep, XMP packet)
fn gif_blocks(b: &[u8]) -> (usize, Vec<u8>, Option<Vec<u8>>) {
    let (mut frames, mut keep, mut xmp) = (0, Vec::new(), None);
    let table = |flags: u8| {
        if flags & 0x80 != 0 {
            3usize << ((flags & 7) + 1)
        } else {
            0
        }
    };
    let skip = |mut o: usize| {
        while let Some(n) = b.get(o).filter(|n| **n != 0) {
            o += 1 + *n as usize;
        }
        o + 1
    };
    let mut o = 13 + table(b.get(10).copied().unwrap_or(0));
    loop {
        match b.get(o) {
            Some(0x2C) => {
                frames += 1;
                o = skip(o + 11 + table(b.get(o + 9).copied().unwrap_or(0)));
            }
            Some(0x21) => {
                let end = skip(o + 2).min(b.len());
                match b.get(o + 1) {
                    Some(0xFF) if sub(b, o + 3, 11) == Some(b"XMP DataXMP") => {
                        // The packet, then a 258-byte tail that ends the block.
                        xmp = b.get(o + 14..end.saturating_sub(258)).map(|x| x.to_vec());
                    }
                    // Looping means nothing for a single picture.
                    Some(0xFF)
                        if matches!(sub(b, o + 3, 11), Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0")) => {}
                    Some(0xFE | 0xFF) => keep.extend_from_slice(&b[o..end]),
                    _ => {}
                }
                o = end;
            }
            _ => return (frames, keep, xmp),
        }
    }
}

#[derive(Default)]
struct Heif {
    exif: Option<Vec<u8>>,
    xmp: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
    hdr: bool,
    deep: bool,
}

fn boxes(b: &[u8]) -> Chunks<'_> {
    let (mut o, mut v) = (0, Vec::new());
    while let (Some(n), Some(t)) = (be32(b, o), sub(b, o + 4, 4)) {
        let (head, n) = match n {
            0 => (8, b.len() - o),
            1 => (16, be32(b, o + 12).unwrap_or(0)),
            n => (8, n),
        };
        let Some(d) = n.checked_sub(head).and_then(|n| sub(b, o + head, n)) else {
            break;
        };
        v.push((t.try_into().unwrap(), d));
        o += n;
    }
    v
}

fn heif_items(b: &[u8]) -> Option<Heif> {
    let top = boxes(b);
    let get = |v: &Chunks<'_>, t: &[u8; 4]| v.iter().find(|(k, _)| k == t).map(|(_, d)| d.to_vec());
    let meta = get(&top, b"meta")?;
    let meta = boxes(meta.get(4..)?);
    let mut h = Heif::default();
    if let Some(ipco) = get(&meta, b"iprp").and_then(|d| get(&boxes(&d), b"ipco")) {
        for (t, d) in boxes(&ipco) {
            match &t {
                b"colr" if d.starts_with(b"prof") || d.starts_with(b"rICC") => {
                    h.icc = Some(d[4..].to_vec())
                }
                b"colr" if d.starts_with(b"nclx") => h.hdr |= matches!(be16(d, 6), Some(16 | 18)),
                b"pixi" => h.deep |= d.iter().skip(5).any(|n| *n > 8),
                _ => {}
            }
        }
    }
    // Which items are the EXIF and the XMP?
    let iinf = get(&meta, b"iinf")?;
    let skip = if *iinf.first()? == 0 { 6 } else { 8 };
    let (mut exif_id, mut xmp_id) = (None, None);
    for (_, d) in boxes(iinf.get(skip..)?) {
        let wide = *d.first()? > 2;
        let id = if wide { be32(d, 4) } else { be16(d, 4) };
        let at = if wide { 10 } else { 8 };
        match sub(d, at, 4) {
            Some(b"Exif") => exif_id = id,
            Some(b"mime") if find(d, b"application/rdf+xml").is_some() => xmp_id = id,
            Some(b"tmap") => h.hdr = true,
            _ => {}
        }
    }
    // And where are they?
    let loc = get(&meta, b"iloc")?;
    let idat = get(&meta, b"idat").unwrap_or_default();
    let ver = *loc.first()?;
    let sizes = be16(&loc, 4)?;
    let (osz, lsz, bsz, isz) = (
        sizes >> 12,
        sizes >> 8 & 15,
        sizes >> 4 & 15,
        if ver > 0 { sizes & 15 } else { 0 },
    );
    let mut o = 6;
    let mut num = |n: usize| -> Option<usize> {
        let v = sub(&loc, o, n)?
            .iter()
            .fold(0usize, |a, x| a << 8 | *x as usize);
        o += n;
        Some(v)
    };
    let idn = if ver < 2 { 2 } else { 4 };
    for _ in 0..num(idn)? {
        let id = num(idn)?;
        let method = if ver > 0 { num(2)? & 15 } else { 0 };
        num(2)?;
        let base = num(bsz)?;
        let mut data = Vec::new();
        for _ in 0..num(2)? {
            num(isz)?;
            let (at, len) = (num(osz)?, num(lsz)?);
            let from: &[u8] = if method == 1 { &idat } else { b };
            if Some(id) == exif_id || Some(id) == xmp_id {
                data.extend_from_slice(sub(from, base.checked_add(at)?, len)?);
            }
        }
        if Some(id) == exif_id {
            h.exif = Some(data);
        } else if Some(id) == xmp_id {
            h.xmp = Some(data);
        }
    }
    Some(h)
}

/// The IPTC block inside Photoshop resource blocks.
fn irb_iptc(d: &[u8]) -> Option<&[u8]> {
    let o = find(d, b"8BIM\x04\x04")?;
    let name = (*d.get(o + 6)? as usize + 2) & !1;
    sub(d, o + 10 + name, be32(d, o + 6 + name)?)
}

fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |mut c, x| {
        c ^= *x as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 {
                c >> 1 ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
        c
    })
}

/// A zlib stream without compression: profiles are small.
fn zlib_stored(d: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let n = d.chunks(65535).count();
    for (i, c) in d.chunks(65535).enumerate() {
        out.push((i + 1 == n) as u8);
        out.extend_from_slice(&(c.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        out.extend_from_slice(c);
    }
    let (a, b) = d.iter().fold((1u32, 0u32), |(a, b), x| {
        let a = (a + *x as u32) % 65521;
        (a, (b + a) % 65521)
    });
    out.extend_from_slice(&(b << 16 | a).to_be_bytes());
    out
}

// ---------------------------------------------------------------- TIFF and EXIF

/// Tags that describe the photo, and so belong in the edited file too.
const TIFF_KEEP: &[u16] = &[
    270, 271, 272, 282, 283, 285, 296, 305, 306, 315, 316, 318, 319, 18246, 18249, 33432, 34665,
    34853, 36867, 40091, 40092, 40093, 40094, 40095,
];

/// Tags that describe how the old pixels were stored, or small copies of them.
const TIFF_LAYOUT: &[u16] = &[
    254, 255, 256, 257, 258, 259, 262, 263, 264, 265, 266, 273, 274, 277, 278, 279, 280, 281, 284,
    286, 287, 288, 289, 290, 291, 292, 293, 297, 301, 317, 320, 321, 322, 323, 324, 325, 330, 338,
    339, 340, 341, 342, 347, 512, 513, 514, 515, 517, 518, 519, 520, 521, 529, 530, 531, 532,
    34016, 34022,
];

fn tiff_le(b: &[u8]) -> Option<bool> {
    match b.get(..2)? {
        b"II" => Some(true),
        b"MM" => Some(false),
        _ => None,
    }
}

struct R<'a> {
    b: &'a [u8],
    le: bool,
}

struct Ent {
    tag: u16,
    typ: u16,
    count: u32,
    val: Val,
}

enum Val {
    /// The value's bytes, in the byte order of the file.
    Raw(Vec<u8>),
    /// A nested directory (EXIF, GPS, interoperability).
    Dir(Vec<Ent>),
}

impl R<'_> {
    fn uint(&self, o: usize, n: usize) -> Option<usize> {
        let d = sub(self.b, o, n)?;
        let add = |a: u64, x: &u8| a << 8 | *x as u64;
        usize::try_from(if self.le {
            d.iter().rev().fold(0, add)
        } else {
            d.iter().fold(0, add)
        })
        .ok()
    }
    fn u16(&self, o: usize) -> Option<usize> {
        self.uint(o, 2)
    }
    fn u32(&self, o: usize) -> Option<usize> {
        self.uint(o, 4)
    }
    fn u64(&self, o: usize) -> Option<usize> {
        self.uint(o, 8)
    }

    fn ifd(&self, off: usize, depth: usize) -> Option<Vec<Ent>> {
        let mut v = Vec::new();
        for i in 0..self.u16(off)? {
            let e = off + 2 + i * 12;
            let (tag, typ, count) = (
                self.u16(e)? as u16,
                self.u16(e + 2)? as u16,
                self.u32(e + 4)?,
            );
            if matches!(tag, 34665 | 34853 | 40965) && depth < 3 {
                if let Some(d) = self.u32(e + 8).and_then(|o| self.ifd(o, depth + 1)) {
                    v.push(Ent {
                        tag,
                        typ: 4,
                        count: 1,
                        val: Val::Dir(d),
                    });
                }
                continue;
            }
            let size = match typ {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => continue,
            };
            let Some(n) = count.checked_mul(size) else {
                continue;
            };
            let at = if n <= 4 { e + 8 } else { self.u32(e + 8)? };
            if let Some(d) = sub(self.b, at, n) {
                v.push(Ent {
                    tag,
                    typ,
                    count: count as u32,
                    val: Val::Raw(d.to_vec()),
                });
            }
        }
        Some(v)
    }
}

/// Builds a TIFF file in the byte order of its source, so values copy as they are.
struct Out {
    b: Vec<u8>,
    le: bool,
}

impl Out {
    fn new(le: bool) -> Out {
        let mut o = Out {
            b: if le { b"II".to_vec() } else { b"MM".to_vec() },
            le,
        };
        o.p16(42);
        o.p32(0);
        o
    }
    fn p16(&mut self, v: u16) {
        self.b.extend_from_slice(&if self.le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        });
    }
    fn p32(&mut self, v: u32) {
        let v = self.enc32(v);
        self.b.extend_from_slice(&v);
    }
    fn enc32(&self, v: u32) -> [u8; 4] {
        if self.le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }
    fn longs(&self, tag: u16, v: &[u32]) -> Ent {
        let d = v.iter().flat_map(|x| self.enc32(*x)).collect();
        Ent {
            tag,
            typ: 4,
            count: v.len() as u32,
            val: Val::Raw(d),
        }
    }
    fn shorts(&self, tag: u16, v: &[u16]) -> Ent {
        let d = v
            .iter()
            .flat_map(|x| {
                if self.le {
                    x.to_le_bytes()
                } else {
                    x.to_be_bytes()
                }
            })
            .collect();
        Ent {
            tag,
            typ: 3,
            count: v.len() as u32,
            val: Val::Raw(d),
        }
    }
    fn even(&mut self) {
        self.b.resize(self.b.len() + self.b.len() % 2, 0);
    }

    /// Append a directory with everything it points to; returns its position.
    fn ifd(&mut self, mut ents: Vec<Ent>) -> u32 {
        ents.sort_by_key(|e| e.tag);
        ents.dedup_by_key(|e| e.tag);
        let mut rows = Vec::new();
        for e in ents {
            let field = match e.val {
                Val::Dir(d) => {
                    let at = self.ifd(d);
                    self.enc32(at)
                }
                Val::Raw(d) if d.len() <= 4 => {
                    let mut f = [0; 4];
                    f[..d.len()].copy_from_slice(&d);
                    f
                }
                Val::Raw(d) => {
                    self.even();
                    let at = self.b.len() as u32;
                    self.b.extend_from_slice(&d);
                    self.enc32(at)
                }
            };
            rows.push((e.tag, e.typ, e.count, field));
        }
        self.even();
        let at = self.b.len() as u32;
        self.p16(rows.len() as u16);
        for (tag, typ, count, field) in rows {
            self.p16(tag);
            self.p16(typ);
            self.p32(count);
            self.b.extend_from_slice(&field);
        }
        self.p32(0);
        at
    }

    fn finish(mut self, first: u32) -> Vec<u8> {
        let f = self.enc32(first);
        self.b[4..8].copy_from_slice(&f);
        self.b
    }
}

/// The same EXIF, rebuilt without the camera maker's block.
fn without_maker_note(b: &[u8]) -> Option<Vec<u8>> {
    let le = tiff_le(b)?;
    let r = R { b, le };
    let mut ents = r.ifd(r.u32(4)?, 0)?;
    for e in &mut ents {
        if let Val::Dir(d) = &mut e.val {
            d.retain(|e| e.tag != 0x927C);
        }
    }
    let mut o = Out::new(le);
    let at = o.ifd(ents);
    Some(o.finish(at))
}

/// Correct EXIF in place, so that nothing in it moves: camera maker notes point
/// to absolute positions. `None` if it can't be read, and so can't be trusted.
fn clean_exif(b: &mut [u8], w: u32, h: u32) -> Option<()> {
    let le = tiff_le(b)?;
    let r = R { b: &*b, le };
    let mut patch: Vec<(usize, Vec<u8>)> = Vec::new();
    // Rewrites one entry as a single number: SHORT for the orientation, LONG for sizes.
    let number = |typ: u16, v: u32| -> Vec<u8> {
        let o = Out { b: Vec::new(), le };
        let mut d = o.shorts(0, &[typ]).raw();
        d.extend(o.longs(0, &[1]).raw());
        d.extend(if typ == 3 {
            o.shorts(0, &[v as u16, 0]).raw()
        } else {
            o.longs(0, &[v]).raw()
        });
        d
    };
    let entries = |off: usize| -> Option<Vec<(usize, usize)>> {
        (0..r.u16(off)?)
            .map(|i| off + 2 + i * 12)
            .map(|e| Some((r.u16(e)?, e)))
            .collect()
    };
    let ifd0 = r.u32(4)?;
    let list = entries(ifd0)?;
    let next = ifd0 + 2 + list.len() * 12;
    for (tag, e) in list {
        match tag {
            0x0100 => patch.push((e + 2, number(4, w))),
            0x0101 => patch.push((e + 2, number(4, h))),
            0x0112 => patch.push((e + 2, number(3, 1))),
            0x8769 => {
                for (tag, e) in r.u32(e + 8).and_then(entries).unwrap_or_default() {
                    match tag {
                        0xA002 => patch.push((e + 2, number(4, w))),
                        0xA003 => patch.push((e + 2, number(4, h))),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    // The second directory is the thumbnail. Unlink it and blank its picture:
    // it shows the photo as it was, including anything cropped away.
    if let Some(ifd1) = r.u32(next) {
        patch.push((next, vec![0; 4]));
        if ifd1 != 0
            && let Some(list) = entries(ifd1)
        {
            let val = |t: usize| {
                list.iter()
                    .find(|(tag, _)| *tag == t)
                    .and_then(|(_, e)| r.u32(e + 8))
            };
            for (at, len) in [(0x0201, 0x0202), (0x0111, 0x0117)] {
                if let (Some(at), Some(len)) = (val(at), val(len))
                    && sub(r.b, at, len).is_some()
                    && at >= 8
                {
                    patch.insert(0, (at, vec![0; len]));
                }
            }
        }
    }
    for (at, d) in patch {
        b.get_mut(at..at + d.len())?.copy_from_slice(&d);
    }
    // Some cameras hide more previews in their maker notes.
    let mut o = 0;
    while let Some(i) = b.get(o..).and_then(|x| find(x, &[0xFF, 0xD8, 0xFF])) {
        o += i;
        match jpeg_segments(&b[o..]) {
            Some((s, end)) if s.iter().any(|(m, _)| matches!(m, 0xC0..=0xC2)) => {
                b[o..o + end].fill(0);
                o += end;
            }
            _ => o += 3,
        }
    }
    Some(())
}

impl Ent {
    fn raw(self) -> Vec<u8> {
        match self.val {
            Val::Raw(d) => d,
            Val::Dir(_) => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------- XMP

/// Every place property `name` is set, as an attribute or as an element:
/// (the whole thing, its value).
fn xmp_props(x: &str, name: &str) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let (mut v, mut from) = (Vec::new(), 0);
    while let Some(i) = x[from..].find(name) {
        let at = from + i;
        let after = at + name.len();
        from = after;
        let before = x[..at].chars().next_back();
        let rest = &x[after..];
        if before == Some('<') {
            if !rest.starts_with(|c: char| c == '>' || c.is_whitespace()) {
                continue;
            }
            let (Some(open), close) = (rest.find('>'), format!("</{name}>")) else {
                continue;
            };
            if rest[..open].ends_with('/') {
                continue;
            }
            if let Some(end) = rest.find(&close) {
                v.push((
                    at - 1..after + end + close.len(),
                    after + open + 1..after + end,
                ));
                from = after + end + close.len();
            }
        } else if before.is_some_and(|c| c.is_whitespace()) {
            let t = rest.trim_start();
            let Some(t) = t.strip_prefix('=').map(|t| t.trim_start()) else {
                continue;
            };
            let Some(q) = t.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                continue;
            };
            let start = x.len() - t.len() + 1;
            if let Some(n) = x[start..].find(q) {
                v.push((at..start + n + 1, start..start + n));
                from = start + n + 1;
            }
        }
    }
    v
}

fn clean_xmp(mut x: String, w: u32, h: u32) -> String {
    let (w, h) = (w.to_string(), h.to_string());
    for (name, val) in [
        ("tiff:Orientation", "1"),
        ("tiff:ImageWidth", &w),
        ("tiff:ImageLength", &h),
        ("exif:PixelXDimension", &w),
        ("exif:PixelYDimension", &h),
    ] {
        for (_, r) in xmp_props(&x, name).into_iter().rev() {
            x.replace_range(r, val);
        }
    }
    // Stale thumbnails, and pointers to things that no longer follow the picture.
    for name in [
        "xmp:Thumbnails",
        "xap:Thumbnails",
        "xmpNote:HasExtendedXMP",
        "GCamera:MotionPhoto",
        "GCamera:MotionPhotoVersion",
        "GCamera:MotionPhotoPresentationTimestampUs",
        "GCamera:MicroVideo",
        "GCamera:MicroVideoVersion",
        "GCamera:MicroVideoOffset",
        "GCamera:MicroVideoPresentationTimestampUs",
        "Container:Directory",
        "hdrgm:Version",
    ] {
        for (r, _) in xmp_props(&x, name).into_iter().rev() {
            x.replace_range(r, "");
        }
    }
    x
}

/// Without the blank space editors leave for changes in place.
fn unpad_xmp(x: &str) -> String {
    match x.rfind("<?xpacket end") {
        Some(i) => format!("{}\n{}", x[..i].trim_end(), &x[i..]),
        None => x.trim_end().to_string(),
    }
}
