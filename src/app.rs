//! The window: viewer, editing tools, one-click export and batch conversion.

use crate::batch::{self, Job};
use crate::edit::{self, Adjust, Filter, Shape as DShape, TextStyle};
use crate::formats::{self, OutFmt};
use crate::icons::{self, Icon};
use crate::{appicon, bg, register, save, settings::Settings};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, ColorImage, CornerRadius, FontFamily, FontId, Key, Layout, Margin,
    Modifiers, PointerButton, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, TextureFilter,
    TextureHandle, TextureOptions, TextureWrapMode, Vec2,
};
use image::RgbaImage;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

const BG: Color32 = Color32::from_rgb(13, 14, 18);
const PANEL: Color32 = Color32::from_rgb(21, 22, 28);
const SURF: Color32 = Color32::from_rgb(31, 33, 41);
const SURF2: Color32 = Color32::from_rgb(43, 46, 57);
const LINE: Color32 = Color32::from_rgb(46, 49, 60);
const TEXT: Color32 = Color32::from_rgb(234, 235, 241);
const DIM: Color32 = Color32::from_rgb(146, 150, 165);
// No BS Photos cyan (assets/brand/BRAND.md); text on it is ink, for contrast.
const ACCENT: Color32 = Color32::from_rgb(34, 195, 230);
const ACCENT_HOVER: Color32 = Color32::from_rgb(98, 212, 237);
const ON_ACCENT: Color32 = Color32::from_rgb(17, 20, 28);
const ACCENT2: Color32 = Color32::from_rgb(72, 210, 190);
const DANGER: Color32 = Color32::from_rgb(255, 110, 110);

const SWATCHES: [Color32; 9] = [
    Color32::from_rgb(255, 255, 255),
    Color32::from_rgb(20, 20, 24),
    Color32::from_rgb(255, 69, 58),
    Color32::from_rgb(255, 159, 10),
    Color32::from_rgb(255, 214, 10),
    Color32::from_rgb(48, 209, 88),
    Color32::from_rgb(10, 132, 255),
    Color32::from_rgb(191, 90, 242),
    Color32::from_rgb(255, 55, 145),
];

const ASPECTS: [(&str, f32); 7] =
    [("Free", 0.0), ("Original", -1.0), ("1:1", 1.0), ("4:3", 4.0 / 3.0), ("3:2", 1.5), ("16:9", 16.0 / 9.0), ("9:16", 9.0 / 16.0)];

pub fn run(paths: Vec<PathBuf>) -> eframe::Result<()> {
    let icon = appicon::render(64);
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NoBSPhotos")
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([920.0, 560.0])
            .with_icon(Arc::new(egui::IconData { rgba: icon.into_raw(), width: 64, height: 64 }))
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("NoBSPhotos", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, paths)))))
}

// ---------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    View,
    Crop,
    Draw,
    Text,
    Adjust,
    Resize,
}

struct Doc {
    path: PathBuf,
    img: RgbaImage,
    undo: Vec<(u64, RgbaImage)>,
    redo: Vec<(u64, RgbaImage)>,
    /// Every version of the picture has a number, so undoing back to what the
    /// file holds counts as unchanged.
    state: u64,
    next: u64,
    /// The version the file at `path` holds; a pasted picture has no file yet.
    on_disk: Option<u64>,
    /// Versions that exist somewhere else: exported, or pasted, marked up and copied.
    kept: HashSet<u64>,
    /// The version being saved right now.
    saving: Option<u64>,
    bytes: u64,
    pasted: bool,
    alpha: bool,
}

impl Doc {
    fn new(path: PathBuf, img: RgbaImage, bytes: u64) -> Doc {
        let alpha = edit::has_alpha(&img);
        Doc {
            path,
            img,
            undo: Vec::new(),
            redo: Vec::new(),
            state: 0,
            next: 1,
            on_disk: Some(0),
            kept: HashSet::new(),
            saving: None,
            bytes,
            pasted: false,
            alpha,
        }
    }
    /// Does the picture differ from its file?
    fn dirty(&self) -> bool {
        self.on_disk != Some(self.state)
    }
    /// Would closing the window lose this version of the picture?
    fn at_risk(&self) -> bool {
        self.dirty() && !self.kept.contains(&self.state)
    }
    fn set(&mut self, img: RgbaImage) {
        let old = std::mem::replace(&mut self.img, img);
        self.undo.push((self.state, old));
        self.state = self.next;
        self.next += 1;
        let per = self.img.as_raw().len().max(1);
        while self.undo.len() > 1 && (self.undo.len() > 40 || self.undo.len() * per > 1_500_000_000) {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.alpha = edit::has_alpha(&self.img);
    }
    fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some((id, prev)) => {
                let cur = std::mem::replace(&mut self.img, prev);
                self.redo.push((self.state, cur));
                self.state = id;
                self.alpha = edit::has_alpha(&self.img);
                true
            }
            None => false,
        }
    }
    fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some((id, next)) => {
                let cur = std::mem::replace(&mut self.img, next);
                self.undo.push((self.state, cur));
                self.state = id;
                self.alpha = edit::has_alpha(&self.img);
                true
            }
            None => false,
        }
    }
}

/// Does a file in this format still hold the work? Icons are shrunk, GIFs lose
/// most colours, and some formats lose transparency.
fn keeps_work(fmt: OutFmt, alpha: bool) -> bool {
    match fmt {
        OutFmt::Ico | OutFmt::Gif => false,
        OutFmt::Jpg | OutFmt::Pdf | OutFmt::Ppm => !alpha,
        _ => true,
    }
}

#[derive(Clone, Copy)]
enum CropDrag {
    None,
    New(Pos2),
    Move(Vec2),
    Corner(usize),
}

struct TextBox {
    pos: Pos2,
    text: String,
    focus: bool,
    key: String,
    layer: Option<(RgbaImage, i32, i32)>,
    tex: Option<TextureHandle>,
    drag: Option<Vec2>,
}

struct Toast {
    text: String,
    until: f64,
    reveal: Option<PathBuf>,
    err: bool,
}

struct BatchRun {
    label: String,
    total: usize,
    done: Arc<AtomicUsize>,
    failed: Arc<Mutex<Vec<String>>>,
    /// Converted, but not with all of their metadata.
    notes: Arc<Mutex<Vec<String>>>,
    finished: Arc<AtomicBool>,
    reported: bool,
}

struct BatchState {
    files: Vec<PathBuf>,
    sel: Vec<bool>,
    anchor: Option<usize>,
    run: Option<BatchRun>,
}

enum Msg {
    Loaded(PathBuf, Result<RgbaImage, String>, u64),
    Thumb(PathBuf, Option<ColorImage>),
    /// The thumbnail scrolled out of view before its turn came; ask again if it comes back.
    ThumbSkipped(PathBuf),
    BgDone(PathBuf, Result<RgbaImage, String>),
    /// An export of this version of a photo; true if the file holds all of the work.
    /// With the new file, and what of the metadata couldn't be kept.
    Exported(PathBuf, u64, bool, Result<(PathBuf, Option<String>), String>),
    /// A save (Ctrl+S) of this version of a photo.
    Saved(PathBuf, u64, Result<save::Saved, String>),
}

/// Image-space ↔ screen-space transform for the current view.
#[derive(Clone, Copy)]
struct Xf {
    min: Pos2,
    s: f32,
}
impl Xf {
    fn to_img(self, p: Pos2) -> Pos2 {
        pos2((p.x - self.min.x) / self.s, (p.y - self.min.y) / self.s)
    }
    fn to_scr(self, p: Pos2) -> Pos2 {
        pos2(self.min.x + p.x * self.s, self.min.y + p.y * self.s)
    }
}

pub struct App {
    ctx: egui::Context,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    settings: Settings,

    doc: Option<Doc>,
    loading: Option<PathBuf>,
    load_err: Option<String>,
    folder: Vec<PathBuf>,
    idx: usize,
    edited: HashMap<PathBuf, Doc>,
    prefetch: VecDeque<(PathBuf, RgbaImage, u64)>,
    inflight: HashSet<PathBuf>,

    tex: Option<TextureHandle>,
    tex_dirty: bool,
    checker: TextureHandle,
    logo: TextureHandle,
    zoom: f32,
    pan: Vec2,
    fit: bool,
    canvas_rect: Rect,

    tool: Tool,
    adjust: Adjust,
    adj_src: Option<RgbaImage>,
    adj_prev: Option<RgbaImage>,
    adj_dirty: bool,
    rs_w: u32,
    rs_h: u32,
    rs_lock: bool,
    crop_rect: Option<Rect>,
    crop_drag: CropDrag,
    crop_aspect: usize,
    shape: DShape,
    color: Color32,
    width_frac: f32,
    stroke: Option<Vec<Pos2>>,
    fonts: Vec<(String, PathBuf)>,
    font_cache: HashMap<usize, Arc<ab_glyph::FontVec>>,
    font_idx: usize,
    tsize_frac: f32,
    tcolor: Color32,
    tstyle: TextStyle,
    textbox: Option<TextBox>,

    thumbs: HashMap<PathBuf, TextureHandle>,
    thumb_req: HashSet<PathBuf>,
    /// Thumbnails get their own small pool: on the shared rayon pool a folder
    /// of slow-to-decode files (HEIC, RAW) queues ahead of the UI thread's own
    /// parallel work and freezes the window until every thumbnail is done.
    thumb_pool: rayon::ThreadPool,
    /// Paths on screen that still lack a thumbnail; a queued job whose path
    /// has left this set is skipped instead of decoded.
    thumb_want: Arc<Mutex<HashSet<PathBuf>>>,
    /// What the current frame added to `thumb_want` (the rest is dropped next frame).
    thumb_seen: HashSet<PathBuf>,
    strip_scroll: bool,
    batch: Option<BatchState>,
    bg_busy: Option<PathBuf>,
    bg_status: Arc<Mutex<String>>,
    saving: usize,
    /// One thread, so that two saves of the same photo land in order.
    save_pool: rayon::ThreadPool,
    toasts: Vec<Toast>,

    /// The question about unsaved edits is on screen.
    ask_close: bool,
    /// Close once the running saves are done and nothing is left to lose.
    close_when_saved: bool,
    /// The user has decided: let the window go.
    close_now: bool,

    show_strip: bool,
    show_info: bool,
    show_help: bool,
    fullscreen: bool,
}

// ---------------------------------------------------------------- setup

fn ui_font() -> Option<Vec<u8>> {
    let cands: &[&str] = if cfg!(windows) {
        &["C:\\Windows\\Fonts\\segoeui.ttf"]
    } else if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Helvetica.ttc"]
    } else {
        &["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]
    };
    cands.iter().find_map(|p| std::fs::read(p).ok())
}

fn ui_font_bold() -> Option<Vec<u8>> {
    if cfg!(windows) {
        std::fs::read("C:\\Windows\\Fonts\\seguisb.ttf").ok()
    } else {
        None
    }
}

fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(b) = ui_font() {
        fonts.font_data.insert("ui".into(), Arc::new(egui::FontData::from_owned(b)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
    }
    if let Some(b) = ui_font_bold() {
        fonts.font_data.insert("ui-bold".into(), Arc::new(egui::FontData::from_owned(b)));
        let mut fam = vec!["ui-bold".to_string()];
        fam.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        fonts.families.insert(FontFamily::Name("bold".into()), fam);
    } else {
        let fam = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        fonts.families.insert(FontFamily::Name("bold".into()), fam);
    }
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = SURF;
    v.extreme_bg_color = BG;
    v.faint_bg_color = SURF;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT2;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(12);
    v.slider_trailing_fill = true;
    let r = CornerRadius::same(8);
    v.widgets.noninteractive.corner_radius = r;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.inactive.corner_radius = r;
    v.widgets.inactive.bg_fill = SURF;
    v.widgets.inactive.weak_bg_fill = SURF;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.corner_radius = r;
    v.widgets.hovered.bg_fill = SURF2;
    v.widgets.hovered.weak_bg_fill = SURF2;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.active.corner_radius = r;
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.active.weak_bg_fill = ACCENT;
    v.widgets.active.fg_stroke = Stroke::new(1.5, ON_ACCENT);
    v.widgets.open.corner_radius = r;
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.slider_width = 190.0;
        s.spacing.interact_size.y = 28.0;
        use egui::TextStyle as T;
        s.text_styles.insert(T::Body, FontId::proportional(14.0));
        s.text_styles.insert(T::Button, FontId::proportional(14.0));
        s.text_styles.insert(T::Small, FontId::proportional(12.0));
        s.text_styles.insert(T::Heading, FontId::new(17.0, FontFamily::Name("bold".into())));
    });
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn color_img(img: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

fn rgba(c: Color32) -> [u8; 4] {
    [c.r(), c.g(), c.b(), c.a()]
}

fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        // The shell API opens the folder with the file selected; `explorer /select`
        // on recent Windows 11 only focuses it, so it is the fallback.
        let p = explorer_path(path);
        thread::spawn(move || {
            if !shell_select(&p) {
                // Explorer parses its own command line: `/select,"C:\a b\x.jpg"` works, but the
                // `"/select,C:\a b\x.jpg"` that Command::arg makes of a path with spaces does
                // not, and Explorer then opens its default folder. So pass the argument raw.
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{p}\"")).spawn();
            }
        });
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(d) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(d).spawn();
        }
    }
}

/// The form of `path` that Explorer's `/select` understands: absolute, backslashed,
/// and without the `\\?\` verbatim prefix that `canonicalize` adds.
#[cfg(windows)]
fn explorer_path(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

/// Open the folder holding `path` in Explorer with that file selected.
#[cfg(windows)]
fn shell_select(path: &str) -> bool {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    use windows::core::HSTRING;
    unsafe {
        let inited = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let pidl = ILCreateFromPathW(&HSTRING::from(path));
        let ok = !pidl.is_null() && SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
        if !pidl.is_null() {
            ILFree(Some(pidl));
        }
        if inited {
            CoUninitialize();
        }
        ok
    }
}

/// The system clipboard. Tests get a pretend one, never the user's.
#[cfg(not(test))]
mod clipboard {
    use image::RgbaImage;

    pub fn set(img: &RgbaImage) -> Result<(), arboard::Error> {
        arboard::Clipboard::new()?.set_image(arboard::ImageData {
            width: img.width() as usize,
            height: img.height() as usize,
            bytes: std::borrow::Cow::Borrowed(img.as_raw()),
        })
    }

    pub fn get() -> Option<RgbaImage> {
        let i = arboard::Clipboard::new().and_then(|mut c| c.get_image()).ok()?;
        RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned())
    }
}
#[cfg(test)]
mod clipboard {
    use image::RgbaImage;
    use std::cell::RefCell;

    thread_local!(pub static HELD: RefCell<Option<RgbaImage>> = const { RefCell::new(None) });

    pub fn set(img: &RgbaImage) -> Result<(), String> {
        HELD.with(|h| *h.borrow_mut() = Some(img.clone()));
        Ok(())
    }
    pub fn get() -> Option<RgbaImage> {
        HELD.with(|h| h.borrow().clone())
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod app_tests;

#[cfg(all(test, windows))]
mod tests {
    use super::explorer_path;
    use std::path::Path;

    #[test]
    fn explorer_path_forms() {
        assert_eq!(explorer_path(Path::new(r"C:\a b\x.jpg")), r"C:\a b\x.jpg");
        assert_eq!(explorer_path(Path::new("C:/a b/x.jpg")), r"C:\a b\x.jpg");
        assert_eq!(explorer_path(Path::new(r"\\?\C:\a b\x.jpg")), r"C:\a b\x.jpg");
        assert_eq!(explorer_path(Path::new(r"\\?\UNC\srv\share\x.jpg")), r"\\srv\share\x.jpg");
        let rel = explorer_path(Path::new("x y.jpg"));
        assert_eq!(rel, std::env::current_dir().unwrap().join("x y.jpg").to_string_lossy());
    }
}

fn pictures_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("nbp-test-pictures");
    }
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|_| ".".into());
    let p = PathBuf::from(home).join("Pictures");
    if p.is_dir() { p } else { std::env::temp_dir() }
}

fn human_bytes(b: u64) -> String {
    if b >= 1 << 20 {
        format!("{:.1} MB", b as f64 / (1u64 << 20) as f64)
    } else if b >= 1024 {
        format!("{:.0} KB", b as f64 / 1024.0)
    } else {
        format!("{b} B")
    }
}

/// UV rect that makes a texture of `tex` size cover `dst` (center crop).
fn cover_uv(tex: Vec2, dst: Vec2) -> Rect {
    let (ta, da) = (tex.x / tex.y.max(1.0), dst.x / dst.y.max(1.0));
    if ta > da {
        let w = da / ta;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = ta / da;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    }
}

fn fit_rect(tex: Vec2, dst: Rect) -> Rect {
    let s = (dst.width() / tex.x).min(dst.height() / tex.y);
    Rect::from_center_size(dst.center(), tex * s)
}

const UV: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };

// ---------------------------------------------------------------- widgets

fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str, active: bool, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let bg = if active {
        ACCENT.gamma_multiply(0.22)
    } else if resp.hovered() && enabled {
        SURF2
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect.shrink(1.0), CornerRadius::same(9), bg);
    let col = if !enabled {
        DIM.gamma_multiply(0.35)
    } else if active {
        ACCENT
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        TEXT
    };
    icons::paint(p, rect.shrink(8.5), icon, col);
    resp.on_hover_text(tip)
}

fn chip(ui: &mut egui::Ui, label: &str, selected: bool, enabled: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), TEXT);
    let size = vec2(galley.size().x + 22.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let fill = if selected {
        ACCENT
    } else if resp.hovered() && enabled {
        SURF2
    } else {
        SURF
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    let tc = if enabled { TEXT } else { DIM.gamma_multiply(0.5) };
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, tc);
    resp
}

/// Export format chip: outlined, lights up on hover.
fn fmt_chip(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), bold(12.5), TEXT);
    let size = vec2(galley.size().x + 20.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let hov = resp.hovered() && enabled;
    let pressed = resp.is_pointer_button_down_on() && enabled;
    p.rect_filled(rect, CornerRadius::same(8), if pressed { ACCENT } else if hov { ACCENT.gamma_multiply(0.3) } else { SURF });
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, if hov { ACCENT } else { LINE }), StrokeKind::Inside);
    let tc = if !enabled { DIM.gamma_multiply(0.45) } else if hov { Color32::WHITE } else { TEXT };
    p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, tc);
    resp
}

fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), bold(13.5), ON_ACCENT);
    let size = vec2(galley.size().x + 28.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let base = if !enabled { SURF } else if resp.hovered() { ACCENT_HOVER } else { ACCENT };
    p.rect_filled(rect, CornerRadius::same(9), base);
    p.galley_with_override_text_color(
        rect.center() - galley.size() / 2.0,
        galley,
        if enabled { ON_ACCENT } else { DIM },
    );
    resp
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title.to_uppercase()).font(bold(11.0)).color(DIM));
}

fn swatch_row(ui: &mut egui::Ui, color: &mut Color32) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for c in SWATCHES {
            let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let p = ui.painter();
            if *color == c {
                p.circle_stroke(rect.center(), 12.0, Stroke::new(2.0, ACCENT));
            }
            p.circle_filled(rect.center(), 9.0, c);
            p.circle_stroke(rect.center(), 9.0, Stroke::new(1.0, Color32::from_white_alpha(40)));
            if resp.clicked() {
                *color = c;
                changed = true;
            }
        }
        let r = egui::color_picker::color_edit_button_srgba(ui, color, egui::color_picker::Alpha::Opaque);
        changed |= r.changed();
    });
    changed
}

fn slider(ui: &mut egui::Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let l = ui.add(egui::Label::new(RichText::new(label).color(TEXT)).sense(Sense::click()));
        if l.double_clicked() {
            *v = 0.0;
            changed = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{:+.0}", *v * 100.0)).color(DIM).small());
        });
    });
    let r = ui.add(egui::Slider::new(v, range).show_value(false));
    if r.double_clicked() {
        *v = 0.0;
        changed = true;
    }
    changed || r.changed()
}

// ---------------------------------------------------------------- app

impl App {
    fn new(cc: &eframe::CreationContext<'_>, paths: Vec<PathBuf>) -> Self {
        crate::titlebar::dark(cc);
        Self::build(cc.egui_ctx.clone(), paths, Settings::new(&bg::data_dir()))
    }

    fn build(ctx: egui::Context, paths: Vec<PathBuf>, settings: Settings) -> Self {
        #[cfg(target_os = "macos")]
        crate::macopen::set_context(&ctx);
        setup_style(&ctx);
        let (c1, c2) = (Color32::from_gray(52), Color32::from_gray(38));
        let checker = ctx.load_texture(
            "checker",
            ColorImage::new([2, 2], vec![c1, c2, c2, c1]),
            TextureOptions {
                magnification: TextureFilter::Nearest,
                minification: TextureFilter::Nearest,
                wrap_mode: TextureWrapMode::Repeat,
                mipmap_mode: None,
            },
        );
        let logo = ctx.load_texture("logo", color_img(&appicon::render(256)), TextureOptions::LINEAR);
        let fonts = edit::system_fonts();
        let (tx, rx) = mpsc::channel();
        let mut app = App {
            ctx,
            tx,
            rx,
            settings,
            doc: None,
            loading: None,
            load_err: None,
            folder: Vec::new(),
            idx: 0,
            edited: HashMap::new(),
            prefetch: VecDeque::new(),
            inflight: HashSet::new(),
            tex: None,
            tex_dirty: false,
            checker,
            logo,
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit: true,
            canvas_rect: Rect::NOTHING,
            tool: Tool::View,
            adjust: Adjust::default(),
            adj_src: None,
            adj_prev: None,
            adj_dirty: false,
            rs_w: 0,
            rs_h: 0,
            rs_lock: true,
            crop_rect: None,
            crop_drag: CropDrag::None,
            crop_aspect: 0,
            shape: DShape::Arrow,
            color: SWATCHES[2],
            width_frac: 0.006,
            stroke: None,
            fonts,
            font_cache: HashMap::new(),
            font_idx: 0,
            tsize_frac: 0.07,
            tcolor: SWATCHES[0],
            tstyle: TextStyle::Outline,
            textbox: None,
            thumbs: HashMap::new(),
            thumb_req: HashSet::new(),
            thumb_pool: rayon::ThreadPoolBuilder::new()
                .num_threads((thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(1, 6))
                .thread_name(|i| format!("thumb-{i}"))
                .build()
                .expect("thumbnail threads"),
            thumb_want: Arc::new(Mutex::new(HashSet::new())),
            thumb_seen: HashSet::new(),
            strip_scroll: true,
            batch: None,
            bg_busy: None,
            bg_status: Arc::new(Mutex::new(String::new())),
            saving: 0,
            save_pool: rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("save thread"),
            toasts: Vec::new(),
            ask_close: false,
            close_when_saved: false,
            close_now: false,
            show_strip: true,
            show_info: false,
            show_help: false,
            fullscreen: false,
        };
        app.open_paths(paths);
        app
    }

    fn toast(&mut self, text: impl Into<String>, reveal: Option<PathBuf>, err: bool) {
        let now = self.ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
        self.toasts.push(Toast { text: text.into(), until: now + if err { 6.0 } else { 3.5 }, reveal, err });
    }

    fn update_title(&self) {
        let t = match (&self.batch, &self.doc) {
            (Some(b), _) => format!("Batch · {} files — NoBSPhotos", b.files.len()),
            (None, Some(d)) => format!("{}{} — NoBSPhotos", if d.dirty() { "• " } else { "" }, formats::file_name(&d.path)),
            _ => "NoBSPhotos".into(),
        };
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(t));
    }

    // ------------------------------------------------------------ opening

    fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let paths: Vec<PathBuf> = paths.into_iter().map(|p| std::path::absolute(&p).unwrap_or(p)).collect();
        if paths.is_empty() {
            return;
        }
        if paths.len() == 1 && paths[0].is_file() {
            if self.batch.is_some() {
                self.add_to_batch(paths);
            } else {
                self.open_file(paths[0].clone());
            }
            return;
        }
        let files = batch::expand(&paths);
        if files.is_empty() {
            self.toast("No images there", None, true);
            return;
        }
        self.add_to_batch(files);
    }

    fn add_to_batch(&mut self, files: Vec<PathBuf>) {
        let files = batch::expand(&files);
        self.leave_tool();
        match &mut self.batch {
            Some(b) => {
                for f in files {
                    if !b.files.contains(&f) {
                        b.files.push(f);
                        b.sel.push(true);
                    }
                }
            }
            None => {
                let n = files.len();
                self.batch = Some(BatchState { files, sel: vec![true; n], anchor: None, run: None });
            }
        }
        self.update_title();
    }

    fn open_file(&mut self, path: PathBuf) {
        let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut list = formats::list_images(&dir);
        if !list.contains(&path) {
            list.push(path.clone());
        }
        self.folder = list;
        self.batch = None;
        let i = self.folder.iter().position(|p| *p == path).unwrap_or(0);
        self.show(i);
    }

    fn show(&mut self, i: usize) {
        if self.folder.is_empty() {
            return;
        }
        let i = i.min(self.folder.len() - 1);
        self.leave_tool();
        if let Some(d) = self.doc.take() {
            if d.dirty() || !d.redo.is_empty() {
                self.edited.insert(d.path.clone(), d);
            } else {
                self.stash(d.path, d.img, d.bytes);
            }
        }
        self.idx = i;
        let path = self.folder[i].clone();
        self.load_err = None;
        self.fit = true;
        self.pan = Vec2::ZERO;
        self.tex_dirty = true;
        self.strip_scroll = true;
        self.loading = None;
        if let Some(d) = self.edited.remove(&path) {
            self.doc = Some(d);
        } else if let Some(k) = self.prefetch.iter().position(|(p, ..)| *p == path) {
            let (p, img, b) = self.prefetch.remove(k).unwrap();
            self.doc = Some(Doc::new(p, img, b));
        } else {
            self.loading = Some(path.clone());
            self.spawn_load(path);
        }
        let n = self.folder.len();
        for j in [(i + 1) % n, (i + n - 1) % n] {
            let p = self.folder[j].clone();
            if !self.prefetch.iter().any(|(q, ..)| *q == p) && !self.edited.contains_key(&p) {
                self.spawn_load(p);
            }
        }
        self.update_title();
    }

    fn stash(&mut self, p: PathBuf, img: RgbaImage, bytes: u64) {
        self.prefetch.retain(|(q, ..)| *q != p);
        self.prefetch.push_back((p, img, bytes));
        while self.prefetch.len() > 4 {
            self.prefetch.pop_front();
        }
    }

    fn spawn_load(&mut self, path: PathBuf) {
        if !self.inflight.insert(path.clone()) {
            return;
        }
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let r = formats::load(&path).map_err(|e| e.to_string());
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let _ = tx.send(Msg::Loaded(path, r, bytes));
            ctx.request_repaint();
        });
    }

    fn request_thumb(&mut self, p: &Path) {
        if self.thumbs.contains_key(p) || !self.thumb_req.insert(p.to_path_buf()) {
            return;
        }
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let p = p.to_path_buf();
        let want = self.thumb_want.clone();
        self.thumb_pool.spawn(move || {
            if !want.lock().unwrap().contains(&p) {
                let _ = tx.send(Msg::ThumbSkipped(p));
                ctx.request_repaint();
                return;
            }
            let ci = formats::load(&p).ok().map(|img| color_img(&edit::fit_within(&img, 240)));
            let _ = tx.send(Msg::Thumb(p, ci));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Loaded(p, r, b) => {
                    self.inflight.remove(&p);
                    let current = self.loading.as_ref() == Some(&p);
                    match r {
                        Ok(img) if current => {
                            self.doc = Some(Doc::new(p, img, b));
                            self.loading = None;
                            self.tex_dirty = true;
                            self.update_title();
                        }
                        Ok(img) => self.stash(p, img, b),
                        Err(e) if current => {
                            self.loading = None;
                            self.load_err = Some(e);
                        }
                        Err(_) => {}
                    }
                }
                Msg::ThumbSkipped(p) => {
                    self.thumb_req.remove(&p);
                }
                Msg::Thumb(p, ci) => {
                    if let Some(ci) = ci {
                        let t = self.ctx.load_texture(format!("thumb:{}", p.display()), ci, TextureOptions::LINEAR);
                        self.thumbs.insert(p, t);
                    }
                }
                Msg::BgDone(p, r) => {
                    self.bg_busy = None;
                    match r {
                        Ok(img) => {
                            if let Some(d) = self.doc.as_mut().filter(|d| d.path == p) {
                                d.set(img);
                                self.tex_dirty = true;
                            } else if let Some(d) = self.edited.get_mut(&p) {
                                d.set(img);
                            } else if let Some((_, orig, b)) =
                                self.prefetch.iter().find(|(q, ..)| *q == p).map(|(a, b, c)| (a.clone(), b.clone(), *c))
                            {
                                let mut d = Doc::new(p.clone(), orig, b);
                                d.set(img);
                                self.edited.insert(p, d);
                            }
                            self.update_title();
                            self.toast("Background removed. Export PNG, WEBP or AVIF to keep the transparency.", None, false);
                        }
                        Err(e) => self.toast(format!("Background removal failed: {e}"), None, true),
                    }
                }
                Msg::Exported(src, state, whole, r) => {
                    self.saving = self.saving.saturating_sub(1);
                    match r {
                        Ok((out, note)) => {
                            if let Some(d) = self.doc_mut(&src).filter(|_| whole) {
                                d.kept.insert(state);
                            }
                            self.add_to_folder(&out);
                            self.saved_toast(out, note);
                        }
                        Err(e) => {
                            self.close_when_saved = false;
                            self.toast(format!("Couldn't save: {e}"), None, true);
                        }
                    }
                }
                Msg::Saved(src, state, r) => {
                    self.saving = self.saving.saturating_sub(1);
                    if let Some(d) = self.doc_mut(&src) {
                        d.saving = None;
                    }
                    match r {
                        Ok(s) => self.saved(&src, state, s),
                        Err(e) => {
                            self.close_when_saved = false;
                            let name = formats::file_name(&src);
                            self.toast(format!("Couldn't save {name}: {e}. Your edits are still here."), None, true);
                        }
                    }
                }
            }
        }
    }

    /// The open photo or one with edits waiting, by path.
    fn doc_mut(&mut self, path: &Path) -> Option<&mut Doc> {
        match &mut self.doc {
            Some(d) if d.path == path => Some(d),
            _ => self.edited.get_mut(path),
        }
    }

    /// A save has finished. If it went to a new file, that file is what we are
    /// editing from now on, as with Save As anywhere else.
    fn saved(&mut self, src: &Path, state: u64, s: save::Saved) {
        let out = s.path;
        let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        if let Some(d) = self.doc_mut(src) {
            d.on_disk = Some(state);
            d.bytes = bytes;
            d.pasted = false;
            d.path = out.clone();
        }
        if out != src {
            if let Some(d) = self.edited.remove(src) {
                self.edited.insert(out.clone(), d);
            }
            // A pasted picture's place in the strip was only a name so far.
            if !src.exists() {
                self.folder.iter_mut().filter(|p| *p == src).for_each(|p| *p = out.clone());
            }
        }
        self.prefetch.retain(|(p, ..)| *p != out);
        self.thumbs.remove(&out);
        self.thumb_req.remove(&out);
        self.add_to_folder(&out);
        if let Some(i) = self.doc.as_ref().and_then(|d| self.folder.iter().position(|p| *p == d.path)) {
            self.idx = i;
        }
        self.strip_scroll = true;
        self.update_title();
        self.saved_toast(out, s.note);
    }

    fn saved_toast(&mut self, out: PathBuf, note: Option<String>) {
        let name = formats::file_name(&out);
        match note {
            Some(n) => {
                // Don't let the window close over something the user should read.
                self.close_when_saved = false;
                self.toast(format!("Saved {name}. {n}."), Some(out), false);
                if let Some(t) = self.toasts.last_mut() {
                    t.until += 6.0;
                }
            }
            None => self.toast(format!("Saved {name}"), Some(out), false),
        }
    }

    /// Show a new file in the strip if it landed in the open folder.
    fn add_to_folder(&mut self, out: &Path) {
        let same_dir = self.folder.first().and_then(|f| f.parent()) == out.parent();
        if !same_dir || self.folder.iter().any(|p| p == out) {
            return;
        }
        let cur = self.folder.get(self.idx).cloned();
        self.folder.push(out.to_path_buf());
        let mut l = formats::list_images(out.parent().unwrap_or(Path::new(".")));
        for f in &self.folder {
            if !l.contains(f) {
                l.push(f.clone());
            }
        }
        self.folder = l;
        if let Some(c) = cur {
            self.idx = self.folder.iter().position(|p| *p == c).unwrap_or(0);
        }
    }

    // ------------------------------------------------------------ closing

    /// Text being typed or sliders moved, but not applied yet.
    fn tool_pending(&self) -> bool {
        match self.tool {
            Tool::Text => self.textbox.as_ref().is_some_and(|t| !t.text.trim().is_empty()),
            Tool::Adjust => !self.adjust.is_identity(),
            _ => false,
        }
    }

    /// Every photo whose edits closing the window would lose, the open one first.
    fn unsaved(&self) -> Vec<&Doc> {
        let mut rest: Vec<&Doc> = self.edited.values().filter(|d| d.at_risk()).collect();
        rest.sort_by(|a, b| a.path.cmp(&b.path));
        let pending = self.tool_pending();
        self.doc.iter().filter(|d| d.at_risk() || pending).chain(rest).collect()
    }

    /// The title bar's X, Alt+F4, the taskbar and our own Close all arrive here.
    fn check_close(&mut self, ctx: &egui::Context) {
        if self.close_when_saved && self.saving == 0 {
            self.close_when_saved = false;
            if self.unsaved().is_empty() {
                self.close_now = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx.request_repaint();
            } else {
                self.ask_close = true;
            }
        }
        // The screenshot hook closes the window itself, edits or not.
        let snapshot = std::env::var_os("NBP_SNAPSHOT").is_some();
        if !ctx.input(|i| i.viewport().close_requested()) || self.close_now || snapshot {
            return;
        }
        let saving = |d: &&Doc| d.saving == Some(d.state) && !(self.tool_pending() && self.doc.as_ref().is_some_and(|c| c.path == d.path));
        if !self.unsaved().iter().all(saving) {
            self.ask_close = true;
            self.close_when_saved = false;
            // Closed from the taskbar while minimized: the question must be seen.
            if ctx.input(|i| i.viewport().minimized == Some(true)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        } else if self.saving > 0 {
            self.close_when_saved = true; // a save is still being written
        } else {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.request_repaint();
    }

    fn close_ui(&mut self) {
        if !self.ask_close {
            return;
        }
        let unsaved = self.unsaved();
        if unsaved.is_empty() {
            self.ask_close = false;
            return;
        }
        let n = unsaved.len();
        let title = if n == 1 {
            format!("{} has unsaved edits", formats::file_name(&unsaved[0].path))
        } else {
            format!("{n} photos have unsaved edits")
        };
        let line = |d: &Doc| {
            let name = formats::file_name(&d.path);
            if d.pasted {
                format!("{name}: will be saved in your Pictures folder")
            } else if OutFmt::from_path(&d.path).is_none() {
                format!("{name}: will be saved as a PNG next to it")
            } else {
                name
            }
        };
        const SHOWN: usize = 8;
        let mut lines: Vec<String> = unsaved.iter().take(SHOWN).map(|d| line(d)).collect();
        if n > SHOWN {
            lines.push(format!("and {} more", n - SHOWN));
        }
        if n == 1 && lines[0] == formats::file_name(&unsaved[0].path) {
            lines.clear(); // the title says it all
        }
        let over = unsaved.iter().any(|d| !d.pasted && OutFmt::from_path(&d.path).is_some());
        let paths: Vec<PathBuf> = unsaved.iter().map(|d| d.path.clone()).collect();
        let (mut save, mut lose, mut cancel) = (false, false, false);
        egui::Modal::new(egui::Id::NULL.with("ask-close"))
            .frame(egui::Frame::new().fill(SURF).stroke(Stroke::new(1.0, LINE)).corner_radius(14).inner_margin(Margin::same(20)))
            .show(&self.ctx, |ui| {
                ui.set_max_width(460.0);
                ui.add(egui::Label::new(RichText::new(title).font(bold(16.0))).wrap());
                for l in lines {
                    ui.add(egui::Label::new(RichText::new(l).color(DIM)).truncate());
                }
                if over {
                    let what = if n == 1 { "Saving writes over the original." } else { "Saving writes over the originals." };
                    ui.label(RichText::new(what).color(DIM).small());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    save = primary_button(ui, "Save and close", true).clicked();
                    lose = ui
                        .add(egui::Button::new(RichText::new("Close, lose edits").color(DANGER)).min_size(vec2(0.0, 34.0)))
                        .clicked();
                    cancel = ui.add(egui::Button::new("Cancel").min_size(vec2(0.0, 34.0))).clicked();
                });
            });
        if save {
            self.ask_close = false;
            self.close_when_saved = true;
            self.leave_tool();
            for p in paths {
                self.save_doc(&p);
            }
            self.ctx.request_repaint();
        } else if lose {
            self.ask_close = false;
            self.close_now = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            self.ctx.request_repaint();
        } else if cancel {
            self.ask_close = false;
        }
    }

    // ------------------------------------------------------------ editing

    /// Apply a pixel operation to the current image as one undo step.
    fn apply(&mut self, f: impl FnOnce(&RgbaImage) -> RgbaImage) {
        if let Some(d) = &mut self.doc {
            let n = f(&d.img);
            d.set(n);
            self.tex_dirty = true;
            self.update_title();
        }
    }

    fn edit(&mut self, f: impl FnOnce(&RgbaImage) -> RgbaImage) {
        self.commit_text();
        self.apply(f);
    }

    fn undo(&mut self) {
        self.commit_text();
        if self.tool == Tool::Adjust {
            self.adjust = Adjust::default();
            self.adj_prev = None;
        }
        if self.doc.as_mut().map(|d| d.undo()).unwrap_or(false) {
            self.after_history();
        }
    }

    fn redo(&mut self) {
        if self.doc.as_mut().map(|d| d.redo()).unwrap_or(false) {
            self.after_history();
        }
    }

    fn after_history(&mut self) {
        self.tex_dirty = true;
        self.crop_rect = None;
        if self.tool == Tool::Adjust {
            self.adj_src = self.doc.as_ref().map(|d| edit::fit_within(&d.img, 1600));
        }
        if let Some(d) = &self.doc {
            self.rs_w = d.img.width();
            self.rs_h = d.img.height();
        }
        self.update_title();
    }

    fn set_tool(&mut self, t: Tool) {
        let t = if self.tool == t { Tool::View } else { t };
        self.leave_tool();
        self.tool = t;
        match t {
            Tool::Adjust => {
                self.adj_src = self.doc.as_ref().map(|d| edit::fit_within(&d.img, 1600));
                self.adj_prev = None;
                self.adjust = Adjust::default();
            }
            Tool::Resize => {
                if let Some(d) = &self.doc {
                    self.rs_w = d.img.width();
                    self.rs_h = d.img.height();
                }
            }
            Tool::Crop => {
                self.crop_rect = None;
                self.crop_drag = CropDrag::None;
            }
            _ => {}
        }
    }

    /// Leaving a tool keeps its work: text is placed, adjustments are applied.
    fn leave_tool(&mut self) {
        match self.tool {
            Tool::Text => self.commit_text(),
            Tool::Adjust => {
                if !self.adjust.is_identity() {
                    let a = self.adjust;
                    self.apply(move |img| edit::apply_adjust(img, &a));
                }
                self.adjust = Adjust::default();
                self.adj_src = None;
                self.adj_prev = None;
                self.tex_dirty = true;
            }
            Tool::Crop => {
                self.crop_rect = None;
            }
            _ => {}
        }
        self.stroke = None;
        self.tool = Tool::View;
    }

    fn apply_crop(&mut self) {
        let Some(r) = self.crop_rect else { return };
        let (x, y) = (r.min.x.round().max(0.0) as u32, r.min.y.round().max(0.0) as u32);
        let (w, h) = (r.width().round() as u32, r.height().round() as u32);
        if w < 2 || h < 2 {
            return;
        }
        self.edit(move |img| {
            let w = w.min(img.width() - x.min(img.width() - 1));
            let h = h.min(img.height() - y.min(img.height() - 1));
            image::imageops::crop_imm(img, x, y, w, h).to_image()
        });
        self.crop_rect = None;
        self.fit = true;
        self.tool = Tool::View;
    }

    fn font(&mut self) -> Option<Arc<ab_glyph::FontVec>> {
        if self.fonts.is_empty() {
            return None;
        }
        let i = self.font_idx.min(self.fonts.len() - 1);
        if !self.font_cache.contains_key(&i) {
            let f = edit::load_font(&self.fonts[i].1)?;
            self.font_cache.insert(i, Arc::new(f));
        }
        self.font_cache.get(&i).cloned()
    }

    fn text_px(&self) -> f32 {
        self.doc.as_ref().map(|d| (d.img.height().min(d.img.width()) as f32 * self.tsize_frac).max(8.0)).unwrap_or(32.0)
    }

    fn stroke_px(&self) -> f32 {
        self.doc.as_ref().map(|d| (d.img.width().max(d.img.height()) as f32 * self.width_frac).max(1.5)).unwrap_or(4.0)
    }

    fn refresh_text(&mut self) {
        let px = self.text_px();
        let key = format!("{}|{}|{px}|{:?}|{:?}", self.textbox.as_ref().map(|t| t.text.as_str()).unwrap_or(""), self.font_idx, self.tcolor, self.tstyle);
        if self.textbox.as_ref().map(|t| t.key == key).unwrap_or(true) {
            return;
        }
        let font = self.font();
        let (color, style) = (rgba(self.tcolor), self.tstyle);
        let ctx = self.ctx.clone();
        let tb = self.textbox.as_mut().unwrap();
        tb.key = key;
        if tb.text.is_empty() || font.is_none() {
            tb.layer = None;
            tb.tex = None;
            return;
        }
        let layer = edit::render_text(font.as_ref().unwrap(), &tb.text, px, color, style);
        let ci = color_img(&layer.0);
        match &mut tb.tex {
            Some(t) => t.set(ci, TextureOptions::LINEAR),
            None => tb.tex = Some(ctx.load_texture("text", ci, TextureOptions::LINEAR)),
        }
        tb.layer = Some(layer);
    }

    fn commit_text(&mut self) {
        if self.textbox.is_none() {
            return;
        }
        self.refresh_text();
        let tb = self.textbox.take().unwrap();
        if tb.text.trim().is_empty() {
            return;
        }
        if let Some((layer, ox, oy)) = tb.layer {
            let x = tb.pos.x.round() as i64 + ox as i64;
            let y = tb.pos.y.round() as i64 + oy as i64;
            self.apply(move |img| {
                let mut o = img.clone();
                image::imageops::overlay(&mut o, &layer, x, y);
                o
            });
        }
    }

    fn remove_bg(&mut self) {
        self.leave_tool();
        let Some(d) = &self.doc else { return };
        if self.bg_busy.is_some() {
            return;
        }
        let img = d.img.clone();
        let p = d.path.clone();
        self.bg_busy = Some(p.clone());
        *self.bg_status.lock().unwrap() = "Getting ready…".into();
        let (tx, ctx, status) = (self.tx.clone(), self.ctx.clone(), self.bg_status.clone());
        thread::spawn(move || {
            let c2 = ctx.clone();
            let st = move |s: &str| {
                *status.lock().unwrap() = s.to_string();
                c2.request_repaint();
            };
            let r = bg::remove_background(&img, &st).map_err(|e| e.to_string());
            let _ = tx.send(Msg::BgDone(p, r));
            ctx.request_repaint();
        });
    }

    // ------------------------------------------------------------ files

    /// Ctrl+S: write back over the original (PNG next to it if that format can't be written).
    fn save_over(&mut self) {
        self.leave_tool();
        if let Some(p) = self.doc.as_ref().map(|d| d.path.clone()) {
            self.save_doc(&p);
        }
    }

    fn save_doc(&mut self, path: &Path) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let Some(d) = self.doc_mut(path).filter(|d| d.saving != Some(d.state)) else { return };
        let (img, src, state, pasted) = (d.img.clone(), d.path.clone(), d.state, d.pasted);
        d.saving = Some(state);
        self.saving += 1;
        self.save_pool.spawn_fifo(move || {
            let r = if pasted { save::save_new(&img, &src) } else { save::save_over(&img, &src) };
            let _ = tx.send(Msg::Saved(src, state, r.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn export(&mut self, fmt: OutFmt) {
        self.leave_tool();
        let Some(d) = &self.doc else { return };
        let out = formats::export_path(&d.path, fmt);
        let (img, src, state, whole) = (d.img.clone(), d.path.clone(), d.state, keeps_work(fmt, d.alpha));
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let (keep, pasted) = (self.settings.preserve_metadata(), d.pasted);
        self.saving += 1;
        thread::spawn(move || {
            let r = save::export(&img, (!pasted).then_some(src.as_path()), &out, fmt, keep).map(|note| (out, note)).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Exported(src, state, whole, r));
            ctx.request_repaint();
        });
    }

    fn copy(&mut self) {
        self.commit_text();
        let Some(d) = &mut self.doc else { return };
        match clipboard::set(&d.img) {
            Ok(_) => {
                if d.pasted {
                    d.kept.insert(d.state); // paste, mark up, copy: the work is delivered
                }
                self.toast("Copied to clipboard", None, false)
            }
            Err(e) => self.toast(format!("Couldn't copy: {e}"), None, true),
        }
    }

    fn paste(&mut self) {
        let Some(img) = clipboard::get() else {
            self.toast("No image on the clipboard", None, true);
            return;
        };
        self.leave_tool();
        if let Some(d) = self.doc.take()
            && d.dirty()
        {
            self.edited.insert(d.path.clone(), d);
        }
        self.batch = None;
        // Earlier pastes stay, each under its own name.
        let mut strip: Vec<PathBuf> = self.edited.values().filter(|d| d.pasted).map(|d| d.path.clone()).collect();
        strip.sort();
        let dir = pictures_dir();
        let path = (1..)
            .map(|i| dir.join(if i == 1 { "Pasted image.png".into() } else { format!("Pasted image {i}.png") }))
            .find(|p| !self.edited.contains_key(p))
            .unwrap();
        strip.push(path.clone());
        let mut d = Doc::new(path, img, 0);
        d.pasted = true;
        d.on_disk = None;
        self.doc = Some(d);
        self.idx = strip.len() - 1;
        self.folder = strip;
        self.loading = None;
        self.load_err = None;
        self.fit = true;
        self.tex_dirty = true;
        self.update_title();
        self.toast("Pasted. Exports go to your Pictures folder.", None, false);
    }

    fn delete_current(&mut self) {
        let Some(d) = &self.doc else { return };
        if d.pasted {
            return;
        }
        let p = d.path.clone();
        match trash::delete(&p) {
            Ok(_) => {
                self.doc = None;
                self.edited.remove(&p);
                self.prefetch.retain(|(q, ..)| *q != p);
                self.thumbs.remove(&p);
                self.folder.retain(|q| *q != p);
                self.toast(format!("Moved {} to the Recycle Bin", formats::file_name(&p)), None, false);
                if self.folder.is_empty() {
                    self.tex = None;
                    self.update_title();
                } else {
                    let i = self.idx.min(self.folder.len() - 1);
                    self.show(i);
                }
            }
            Err(e) => self.toast(format!("Couldn't delete: {e}"), None, true),
        }
    }

    fn open_dialog(&mut self) {
        let mut d = rfd::FileDialog::new().add_filter("Images", formats::READ_EXTS);
        if let Some(p) = self.doc.as_ref().and_then(|d| d.path.parent()) {
            d = d.set_directory(p);
        }
        if let Some(files) = d.pick_files() {
            self.batch = if files.len() > 1 { None } else { self.batch.take() };
            if files.len() == 1 {
                self.batch = None;
            }
            self.open_paths(files);
        }
    }

    fn batch_files_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new().add_filter("Images", formats::READ_EXTS).pick_files() {
            self.add_to_batch(files);
        }
    }

    fn batch_folder_dialog(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            let files = formats::list_images(&dir);
            if files.is_empty() {
                self.toast("No images in that folder", None, true);
            } else {
                self.add_to_batch(files);
            }
        }
    }

    fn start_batch(&mut self, job: Job) {
        let ctx = self.ctx.clone();
        let Some(b) = &mut self.batch else { return };
        if b.run.as_ref().map(|r| !r.finished.load(Ordering::Relaxed)).unwrap_or(false) {
            return;
        }
        let any = b.sel.iter().any(|s| *s);
        let files: Vec<PathBuf> = b.files.iter().zip(&b.sel).filter(|(_, s)| **s || !any).map(|(f, _)| f.clone()).collect();
        if files.is_empty() {
            return;
        }
        let label = match job {
            Job::Convert(f) => format!("Converting {} to {}", files.len(), f.label()),
            Job::RemoveBg => format!("Removing backgrounds from {}", files.len()),
        };
        let run = BatchRun {
            label,
            total: files.len(),
            done: Arc::new(AtomicUsize::new(0)),
            failed: Arc::new(Mutex::new(Vec::new())),
            notes: Arc::new(Mutex::new(Vec::new())),
            finished: Arc::new(AtomicBool::new(false)),
            reported: false,
        };
        let (d, f, n, fin) = (run.done.clone(), run.failed.clone(), run.notes.clone(), run.finished.clone());
        let keep = self.settings.preserve_metadata();
        thread::spawn(move || {
            batch::run(files, job, keep, d, f, n);
            fin.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        });
        b.run = Some(run);
    }

    fn batch_progress(&mut self) {
        let mut msg = None;
        if let Some(b) = &mut self.batch {
            if let Some(r) = &mut b.run {
                if r.finished.load(Ordering::Relaxed) && !r.reported {
                    r.reported = true;
                    let failed = r.failed.lock().unwrap();
                    let ok = r.total - failed.len();
                    let first = b.files.first().cloned();
                    let notes = r.notes.lock().unwrap();
                    msg = Some(if failed.is_empty() {
                        let note = match notes.first() {
                            Some(n) if notes.len() == 1 => format!(". {n}"),
                            Some(n) => format!(". {} files couldn't keep all of their metadata, such as {n}", notes.len()),
                            None => String::new(),
                        };
                        (format!("Done: {ok} file{} saved next to the originals{note}", if ok == 1 { "" } else { "s" }), first, false)
                    } else {
                        (format!("{ok} done, {} failed: {}", failed.len(), failed.iter().take(2).cloned().collect::<Vec<_>>().join("; ")), first, true)
                    });
                } else if !r.finished.load(Ordering::Relaxed) {
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
        if let Some((t, f, e)) = msg {
            self.toast(t, f, e);
        }
    }

    // ------------------------------------------------------------ input

    fn handle_drops(&mut self) {
        #[allow(unused_mut)]
        let mut dropped: Vec<PathBuf> = self.ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        #[cfg(target_os = "macos")]
        dropped.extend(crate::macopen::take()); // Finder double-click / Open With
        if !dropped.is_empty() {
            if dropped.len() == 1 && dropped[0].is_file() {
                self.batch = None;
            }
            self.open_paths(dropped);
        }
    }

    fn shortcuts(&mut self) {
        let ctx = self.ctx.clone();
        let k = |m: Modifiers, key: Key| ctx.input_mut(|i| i.consume_key(m, key));
        if self.ask_close {
            if k(Modifiers::NONE, Key::Escape) {
                self.ask_close = false;
            }
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        if k(Modifiers::COMMAND, Key::O) {
            self.open_dialog();
        }
        if typing {
            if k(Modifiers::COMMAND, Key::Enter) {
                self.commit_text();
            }
            return;
        }
        // egui turns Ctrl+C and Ctrl+V into these events; the keys never arrive.
        let (copy, paste) = ctx.input(|i| {
            let has = |f: fn(&egui::Event) -> bool| i.events.iter().any(f);
            (
                has(|e| matches!(e, egui::Event::Copy)),
                has(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_))),
            )
        });
        if paste {
            self.paste();
        }
        if k(Modifiers::NONE, Key::F11) || (k(Modifiers::NONE, Key::F) && self.batch.is_none()) {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if k(Modifiers::NONE, Key::F1) {
            self.show_help = !self.show_help;
        }
        if let Some(b) = &mut self.batch {
            if k(Modifiers::COMMAND, Key::A) {
                b.sel.iter_mut().for_each(|s| *s = true);
            }
            if k(Modifiers::NONE, Key::Escape) {
                self.batch = None;
                self.update_title();
            }
            return;
        }
        if k(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || k(Modifiers::COMMAND, Key::Y) {
            self.redo();
        }
        if k(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if k(Modifiers::COMMAND, Key::S) {
            self.save_over();
        }
        // Text selected in a panel wins: egui copies that itself.
        if copy && !ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection() {
            self.copy();
        }
        if k(Modifiers::COMMAND, Key::R) {
            self.edit(image::imageops::rotate90);
        }
        if k(Modifiers::NONE, Key::Delete) {
            self.delete_current();
        }
        if k(Modifiers::NONE, Key::Escape) {
            if self.tool == Tool::Adjust {
                self.adjust = Adjust::default();
            }
            if self.tool == Tool::Text {
                self.textbox = None;
            }
            if self.tool != Tool::View {
                self.leave_tool();
                self.tex_dirty = true;
            } else if self.fullscreen {
                self.fullscreen = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }
        if k(Modifiers::NONE, Key::Enter) {
            match self.tool {
                Tool::Crop => self.apply_crop(),
                Tool::Adjust | Tool::Resize => self.apply_side_tool(),
                _ => {}
            }
        }
        let n = self.folder.len();
        if n > 1 && self.tool != Tool::Crop {
            if k(Modifiers::NONE, Key::ArrowRight) || k(Modifiers::NONE, Key::PageDown) {
                self.show((self.idx + 1) % n);
            }
            if k(Modifiers::NONE, Key::ArrowLeft) || k(Modifiers::NONE, Key::PageUp) {
                self.show((self.idx + n - 1) % n);
            }
            if k(Modifiers::NONE, Key::Home) {
                self.show(0);
            }
            if k(Modifiers::NONE, Key::End) {
                self.show(n - 1);
            }
        }
        let c = self.canvas_rect.center();
        if k(Modifiers::NONE, Key::Num0) {
            self.fit = true;
        }
        if k(Modifiers::NONE, Key::Num1) && self.zoom > 0.0 {
            self.zoom_at(1.0 / self.zoom, c);
        }
        if k(Modifiers::NONE, Key::Plus) || k(Modifiers::NONE, Key::Equals) {
            self.zoom_at(1.25, c);
        }
        if k(Modifiers::NONE, Key::Minus) {
            self.zoom_at(0.8, c);
        }
        if self.doc.is_some() {
            if k(Modifiers::NONE, Key::C) {
                self.set_tool(Tool::Crop);
            }
            if k(Modifiers::NONE, Key::T) {
                self.set_tool(Tool::Text);
            }
            if k(Modifiers::NONE, Key::D) {
                self.set_tool(Tool::Draw);
            }
            if k(Modifiers::NONE, Key::A) {
                self.set_tool(Tool::Adjust);
            }
            if k(Modifiers::NONE, Key::I) {
                self.show_info = !self.show_info;
            }
        }
    }

    fn zoom_at(&mut self, factor: f32, anchor: Pos2) {
        let rect = self.canvas_rect;
        if !rect.is_positive() {
            return;
        }
        let old = self.zoom.max(1e-4);
        let new = (old * factor).clamp(0.01, 64.0);
        let c = rect.center() + self.pan;
        let c_new = anchor - (anchor - c) * (new / old);
        self.pan = c_new - rect.center();
        self.zoom = new;
        self.fit = false;
    }

    fn ensure_tex(&mut self) {
        if !self.tex_dirty {
            return;
        }
        self.tex_dirty = false;
        let Some(d) = &self.doc else {
            self.tex = None;
            return;
        };
        let src: &RgbaImage = if self.tool == Tool::Adjust {
            self.adj_prev.as_ref().or(self.adj_src.as_ref()).unwrap_or(&d.img)
        } else {
            &d.img
        };
        let owned;
        let src = if src.width().max(src.height()) > 8192 {
            owned = edit::fit_within(src, 8192);
            &owned
        } else {
            src
        };
        let opts = TextureOptions {
            magnification: if self.zoom > 2.5 { TextureFilter::Nearest } else { TextureFilter::Linear },
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            mipmap_mode: Some(TextureFilter::Linear),
        };
        let ci = color_img(src);
        match &mut self.tex {
            Some(t) => t.set(ci, opts),
            None => self.tex = Some(self.ctx.load_texture("doc", ci, opts)),
        }
    }
}

// ---------------------------------------------------------------- panels

impl App {
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            ui.painter().image(self.logo.id(), r, UV, Color32::WHITE);
            ui.add_space(4.0);
            let title = match (&self.batch, &self.doc) {
                (Some(b), _) => format!("Batch · {} files", b.files.len()),
                (None, Some(d)) => formats::file_name(&d.path),
                _ => "NoBSPhotos".into(),
            };
            let dirty = self.batch.is_none() && self.doc.as_ref().map(|d| d.dirty()).unwrap_or(false);
            ui.add(egui::Label::new(RichText::new(title).font(bold(14.5))).truncate()).on_hover_text("Ctrl+S saves over the original");
            if dirty {
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, ACCENT);
            }
            ui.add_space(10.0);

            let has = self.doc.is_some() && self.batch.is_none() && self.bg_busy.is_none();
            if icon_button(ui, Icon::Open, "Open (Ctrl+O)", false, true).clicked() {
                self.open_dialog();
            }
            if icon_button(ui, Icon::Grid, "Batch convert: pick many files", self.batch.is_some(), true).clicked() {
                self.batch_files_dialog();
            }
            sep(ui);
            if icon_button(ui, Icon::Crop, "Crop (C)", self.tool == Tool::Crop, has).clicked() {
                self.set_tool(Tool::Crop);
            }
            if icon_button(ui, Icon::RotL, "Rotate left", false, has).clicked() {
                self.edit(image::imageops::rotate270);
            }
            if icon_button(ui, Icon::RotR, "Rotate right (Ctrl+R)", false, has).clicked() {
                self.edit(image::imageops::rotate90);
            }
            if icon_button(ui, Icon::FlipH, "Flip horizontal", false, has).clicked() {
                self.edit(image::imageops::flip_horizontal);
            }
            if icon_button(ui, Icon::FlipV, "Flip vertical", false, has).clicked() {
                self.edit(image::imageops::flip_vertical);
            }
            sep(ui);
            if icon_button(ui, Icon::Adjust, "Adjust & filters (A)", self.tool == Tool::Adjust, has).clicked() {
                self.set_tool(Tool::Adjust);
            }
            if icon_button(ui, Icon::Resize, "Resize", self.tool == Tool::Resize, has).clicked() {
                self.set_tool(Tool::Resize);
            }
            if icon_button(ui, Icon::Pen, "Draw: pen, arrows, boxes (D)", self.tool == Tool::Draw, has).clicked() {
                self.set_tool(Tool::Draw);
            }
            if icon_button(ui, Icon::Text, "Add text (T)", self.tool == Tool::Text, has).clicked() {
                self.set_tool(Tool::Text);
            }
            if icon_button(ui, Icon::Magic, "Remove background", self.bg_busy.is_some(), has).clicked() {
                self.remove_bg();
            }
            sep(ui);
            let can_undo = self.doc.as_ref().map(|d| !d.undo.is_empty()).unwrap_or(false) && self.batch.is_none();
            let can_redo = self.doc.as_ref().map(|d| !d.redo.is_empty()).unwrap_or(false) && self.batch.is_none();
            if icon_button(ui, Icon::Undo, "Undo (Ctrl+Z)", false, can_undo).clicked() {
                self.undo();
            }
            if icon_button(ui, Icon::Redo, "Redo (Ctrl+Y)", false, can_redo).clicked() {
                self.redo();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                self.main_menu(ui);
                if icon_button(ui, Icon::Full, "Full screen (F11)", self.fullscreen, true).clicked() {
                    self.fullscreen = !self.fullscreen;
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                }
                if icon_button(ui, Icon::Strip, "Filmstrip", self.show_strip, true).clicked() {
                    self.show_strip = !self.show_strip;
                }
                if icon_button(ui, Icon::Info, "File info (I)", self.show_info, self.doc.is_some()).clicked() {
                    self.show_info = !self.show_info;
                }
            });
        });
    }

    fn main_menu(&mut self, ui: &mut egui::Ui) {
        let r = ui.menu_button(RichText::new("  •••  ").font(bold(14.0)), |ui| {
            ui.set_min_width(260.0);
            if ui.button("Open image…").clicked() {
                ui.close();
                self.open_dialog();
            }
            if ui.button("Batch convert files…").clicked() {
                ui.close();
                self.batch_files_dialog();
            }
            if ui.button("Batch convert a folder…").clicked() {
                ui.close();
                self.batch_folder_dialog();
            }
            if ui.button("Paste image   Ctrl+V").clicked() {
                ui.close();
                self.paste();
            }
            ui.separator();
            let mut keep = self.settings.preserve_metadata();
            let tip = "Exports and conversions keep the photo's date, camera, location and colour profile. Off: they carry the picture only. Save always keeps them.";
            if ui.checkbox(&mut keep, "Preserve metadata").on_hover_text(tip).changed()
                && let Err(e) = self.settings.set_preserve_metadata(keep)
            {
                self.toast(format!("Couldn't change the setting: {e:#}"), None, true);
            }
            ui.separator();
            let reg = if cfg!(windows) { "Register locally (default app + Explorer menu)" } else { "Register locally (default app)" };
            if ui.button(reg).clicked() {
                ui.close();
                match register::register() {
                    Ok(m) => self.toast(m, None, false),
                    Err(e) => self.toast(format!("Couldn't register: {e}"), None, true),
                }
            }
            if ui.button("Unregister").clicked() {
                ui.close();
                match register::unregister() {
                    Ok(m) => self.toast(m, None, false),
                    Err(e) => self.toast(format!("Couldn't unregister: {e}"), None, true),
                }
            }
            ui.separator();
            if ui.button("About and shortcuts   F1").clicked() {
                ui.close();
                self.show_help = true;
            }
            ui.label(RichText::new(format!("NoBSPhotos {}", env!("CARGO_PKG_VERSION"))).small().color(DIM));
        });
        r.response.on_hover_text("Menu");
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(b) = &self.batch {
                let busy = b.run.as_ref().map(|r| !r.finished.load(Ordering::Relaxed)).unwrap_or(false);
                let nsel = b.sel.iter().filter(|s| **s).count();
                let n = if nsel == 0 { b.files.len() } else { nsel };
                ui.label(RichText::new(format!("Convert {n} file{} to", if n == 1 { "" } else { "s" })).color(DIM));
                let mut job = None;
                for f in OutFmt::all() {
                    if fmt_chip(ui, f.label(), !busy).on_hover_text(format!("Save .{} copies next to the originals", f.ext())).clicked() {
                        job = Some(Job::Convert(f));
                    }
                }
                ui.add_space(8.0);
                if primary_button(ui, "Remove backgrounds", !busy).on_hover_text("Cut out the subject of each image, saved as PNG").clicked() {
                    job = Some(Job::RemoveBg);
                }
                if let Some(j) = job {
                    self.start_batch(j);
                }
                return;
            }
            let has = self.doc.is_some();
            let save = ui
                .add_enabled(has, egui::Button::new(RichText::new("Save").font(bold(13.5))).corner_radius(8).min_size(vec2(64.0, 32.0)))
                .on_hover_text("Save over the original (Ctrl+S)");
            if save.clicked() {
                self.save_over();
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Export").color(DIM));
            for f in OutFmt::MAIN {
                if fmt_chip(ui, f.label(), has).on_hover_text(format!("Save a .{} copy in the same folder", f.ext())).clicked() {
                    self.export(f);
                }
            }
            ui.add_enabled_ui(has, |ui| {
                ui.menu_button(RichText::new("More").font(bold(12.5)), |ui| {
                    for f in OutFmt::MORE {
                        if ui.button(f.label()).clicked() {
                            ui.close();
                            self.export(f);
                        }
                    }
                });
            });
            if self.saving > 0 {
                ui.add(egui::Spinner::new().size(16.0));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let pct = format!("{:.0}%", self.zoom * 100.0);
                if ui.add(egui::Button::new(RichText::new(pct).color(DIM)).frame(false).min_size(vec2(52.0, 30.0))).on_hover_text("Click: fit / 100%").clicked() {
                    if self.fit {
                        let c = self.canvas_rect.center();
                        self.zoom_at(1.0 / self.zoom.max(1e-4), c);
                    } else {
                        self.fit = true;
                    }
                }
                if icon_button(ui, Icon::Fit, "Fit to window (0)", self.fit, has).clicked() {
                    self.fit = true;
                }
                sep(ui);
                let n = self.folder.len();
                if icon_button(ui, Icon::Next, "Next (→)", false, n > 1).clicked() {
                    self.show((self.idx + 1) % n.max(1));
                }
                if n > 0 {
                    ui.label(RichText::new(format!("{} / {n}", self.idx + 1)).color(DIM));
                }
                if icon_button(ui, Icon::Prev, "Previous (←)", false, n > 1).clicked() {
                    self.show((self.idx + n.max(1) - 1) % n.max(1));
                }
                sep(ui);
                let real = self.doc.as_ref().map(|d| !d.pasted).unwrap_or(false);
                if icon_button(ui, Icon::Trash, "Move to Recycle Bin (Del)", false, real).clicked() {
                    self.delete_current();
                }
                if icon_button(ui, Icon::Folder, "Show in folder", false, real).clicked() {
                    if let Some(d) = &self.doc {
                        reveal(&d.path);
                    }
                }
                if icon_button(ui, Icon::Copy, "Copy image (Ctrl+C)", false, has).clicked() {
                    self.copy();
                }
            });
        });
    }

    fn filmstrip(&mut self, ui: &mut egui::Ui) {
        let mut clicked = None;
        let mut want = Vec::new();
        let scroll = std::mem::take(&mut self.strip_scroll);
        {
            let (folder, thumbs, edited, idx) = (&self.folder, &self.thumbs, &self.edited, self.idx);
            let cur_dirty = self.doc.as_ref().map(|d| d.dirty()).unwrap_or(false);
            egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (i, p) in folder.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(84.0, 62.0), Sense::click());
                        if ui.is_rect_visible(rect) {
                            let painter = ui.painter();
                            painter.rect_filled(rect, CornerRadius::same(8), SURF);
                            match thumbs.get(p) {
                                Some(t) => {
                                    let uv = cover_uv(t.size_vec2(), rect.size());
                                    let mut mesh = egui::Mesh::with_texture(t.id());
                                    mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
                                    painter.add(Shape::mesh(mesh));
                                }
                                None => want.push(p.clone()),
                            }
                            let cur = i == idx;
                            if cur {
                                painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.5, ACCENT), StrokeKind::Inside);
                            } else if resp.hovered() {
                                painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.5, TEXT), StrokeKind::Inside);
                            } else {
                                painter.rect_filled(rect, CornerRadius::same(8), Color32::from_black_alpha(70));
                            }
                            if edited.get(p).is_some_and(|d| d.dirty()) || (cur && cur_dirty) {
                                painter.circle_filled(rect.right_top() + vec2(-9.0, 9.0), 4.0, ACCENT);
                            }
                        }
                        if scroll && i == idx {
                            resp.scroll_to_me(Some(Align::Center));
                        }
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                        resp.on_hover_text(formats::file_name(p));
                    }
                });
            });
        }
        self.thumb_want.lock().unwrap().extend(want.iter().cloned());
        self.thumb_seen.extend(want.iter().cloned());
        for p in want {
            self.request_thumb(&p);
        }
        if let Some(i) = clicked {
            self.show(i);
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match self.tool {
                Tool::Crop => self.crop_panel(ui),
                Tool::Draw => self.draw_panel(ui),
                Tool::Text => self.text_panel(ui),
                Tool::Adjust => self.adjust_panel(ui),
                Tool::Resize => self.resize_panel(ui),
                Tool::View => {}
            }
            if self.show_info && self.tool == Tool::View {
                self.info_panel(ui);
            }
        });
    }

    fn panel_header(&mut self, ui: &mut egui::Ui, title: &str) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).font(bold(17.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Close, "Close (Esc keeps nothing, switching tools keeps your work)", false, true).clicked() {
                    if self.tool == Tool::View {
                        self.show_info = false;
                    } else {
                        self.leave_tool();
                        self.tex_dirty = true;
                    }
                }
            });
        });
        ui.add_space(4.0);
    }

    fn crop_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_header(ui, "Crop");
        section(ui, "Aspect");
        ui.horizontal_wrapped(|ui| {
            for (i, (name, _)) in ASPECTS.iter().enumerate() {
                if chip(ui, name, self.crop_aspect == i, true).clicked() {
                    self.crop_aspect = i;
                    if let Some(r) = self.crop_rect {
                        if let Some(d) = &self.doc {
                            let (iw, ih) = (d.img.width() as f32, d.img.height() as f32);
                            self.crop_rect = Some(constrain(r.min, r.max, self.aspect_value(), iw, ih));
                        }
                    }
                }
            }
        });
        ui.add_space(6.0);
        if let Some(r) = self.crop_rect {
            ui.label(RichText::new(format!("{:.0} × {:.0} px", r.width(), r.height())).color(DIM));
        } else {
            ui.label(RichText::new("Drag on the photo to choose the area to keep.").color(DIM));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if primary_button(ui, "Apply crop", self.crop_rect.is_some()).on_hover_text("Enter").clicked() {
                self.apply_crop();
            }
            if ui.button("Clear").clicked() {
                self.crop_rect = None;
            }
        });
    }

    fn aspect_value(&self) -> f32 {
        let a = ASPECTS[self.crop_aspect].1;
        if a < 0.0 {
            self.doc.as_ref().map(|d| d.img.width() as f32 / d.img.height() as f32).unwrap_or(0.0)
        } else {
            a
        }
    }

    fn draw_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_header(ui, "Draw");
        section(ui, "Tool");
        ui.horizontal_wrapped(|ui| {
            for s in DShape::ALL {
                if chip(ui, s.label(), self.shape == s, true).clicked() {
                    self.shape = s;
                }
            }
        });
        section(ui, "Color");
        swatch_row(ui, &mut self.color);
        section(ui, "Thickness");
        let px = self.stroke_px();
        ui.add(egui::Slider::new(&mut self.width_frac, 0.001..=0.04).logarithmic(true).show_value(false));
        ui.label(RichText::new(format!("{px:.0} px")).color(DIM).small());
        ui.add_space(8.0);
        ui.label(RichText::new("Drag on the photo. Each stroke is one undo step.").color(DIM));
    }

    fn text_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_header(ui, "Text");
        if self.textbox.is_none() {
            ui.label(RichText::new("Click the photo where the text should go.").color(DIM));
            ui.add_space(6.0);
        } else {
            let focus = self.textbox.as_ref().map(|t| t.focus).unwrap_or(false);
            let tb = self.textbox.as_mut().unwrap();
            let r = ui.add(
                egui::TextEdit::multiline(&mut tb.text)
                    .hint_text("Type here…")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(16.0)),
            );
            if focus {
                r.request_focus();
                tb.focus = false;
            }
            ui.label(RichText::new("Drag the text on the photo to move it. Ctrl+Enter places it.").color(DIM).small());
        }
        section(ui, "Font");
        if !self.fonts.is_empty() {
            let cur = self.fonts[self.font_idx.min(self.fonts.len() - 1)].0.clone();
            egui::ComboBox::from_id_salt("font").width(ui.available_width()).selected_text(cur).show_ui(ui, |ui| {
                for (i, (n, _)) in self.fonts.iter().enumerate() {
                    ui.selectable_value(&mut self.font_idx, i, n);
                }
            });
        } else {
            ui.label(RichText::new("No system fonts found").color(DANGER));
        }
        section(ui, "Size");
        ui.add(egui::Slider::new(&mut self.tsize_frac, 0.015..=0.4).logarithmic(true).show_value(false));
        ui.label(RichText::new(format!("{:.0} px", self.text_px())).color(DIM).small());
        section(ui, "Color");
        swatch_row(ui, &mut self.tcolor);
        section(ui, "Style");
        ui.horizontal_wrapped(|ui| {
            for s in TextStyle::ALL {
                if chip(ui, s.label(), self.tstyle == s, true).clicked() {
                    self.tstyle = s;
                }
            }
        });
        if self.textbox.is_some() {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Place text", true).clicked() {
                    self.commit_text();
                }
                if ui.button("Discard").clicked() {
                    self.textbox = None;
                }
            });
        }
    }

    fn adjust_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_header(ui, "Adjust");
        section(ui, "One-click filters");
        let mut filt = None;
        ui.horizontal_wrapped(|ui| {
            for f in Filter::ALL {
                if chip(ui, f.label(), false, true).clicked() {
                    filt = Some(f);
                }
            }
        });
        if let Some(f) = filt {
            let a = self.adjust;
            self.adjust = Adjust::default();
            self.edit(move |img| {
                let base = if a.is_identity() { img.clone() } else { edit::apply_adjust(img, &a) };
                edit::apply_filter(&base, f)
            });
            self.adj_src = self.doc.as_ref().map(|d| edit::fit_within(&d.img, 1600));
            self.adj_prev = None;
            self.tex_dirty = true;
        }
        let a = &mut self.adjust;
        let mut ch = false;
        section(ui, "Light");
        ch |= slider(ui, "Exposure", &mut a.exposure, -2.0..=2.0);
        ch |= slider(ui, "Brightness", &mut a.brightness, -1.0..=1.0);
        ch |= slider(ui, "Contrast", &mut a.contrast, -1.0..=1.0);
        ch |= slider(ui, "Highlights", &mut a.highlights, -1.0..=1.0);
        ch |= slider(ui, "Shadows", &mut a.shadows, -1.0..=1.0);
        section(ui, "Color");
        ch |= slider(ui, "Saturation", &mut a.saturation, -1.0..=1.0);
        ch |= slider(ui, "Warmth", &mut a.warmth, -1.0..=1.0);
        ch |= slider(ui, "Tint", &mut a.tint, -1.0..=1.0);
        section(ui, "Effects");
        ch |= slider(ui, "Vignette", &mut a.vignette, -1.0..=1.0);
        ch |= slider(ui, "Sharpen", &mut a.sharpen, 0.0..=1.0);
        if ch {
            self.adj_dirty = true;
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if primary_button(ui, "Apply", !self.adjust.is_identity()).on_hover_text("Enter").clicked() {
                self.apply_side_tool();
            }
            if ui.button("Reset").clicked() {
                self.adjust = Adjust::default();
                self.adj_prev = None;
                self.tex_dirty = true;
            }
        });
        ui.label(RichText::new("Double-click a slider to reset it.").color(DIM).small());
    }

    fn apply_side_tool(&mut self) {
        match self.tool {
            Tool::Adjust => {
                if !self.adjust.is_identity() {
                    let a = self.adjust;
                    self.adjust = Adjust::default();
                    self.edit(move |img| edit::apply_adjust(img, &a));
                    self.adj_src = self.doc.as_ref().map(|d| edit::fit_within(&d.img, 1600));
                    self.adj_prev = None;
                    self.tex_dirty = true;
                }
            }
            Tool::Resize => {
                let (w, h) = (self.rs_w.max(1), self.rs_h.max(1));
                if self.doc.as_ref().map(|d| d.img.dimensions() != (w, h)).unwrap_or(false) {
                    self.edit(move |img| image::imageops::resize(img, w, h, image::imageops::FilterType::Lanczos3));
                    self.fit = true;
                    self.toast(format!("Resized to {w} × {h}"), None, false);
                }
            }
            _ => {}
        }
    }

    fn resize_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_header(ui, "Resize");
        let Some((ow, oh)) = self.doc.as_ref().map(|d| d.img.dimensions()) else { return };
        let ar = ow as f32 / oh as f32;
        section(ui, "Size in pixels");
        ui.horizontal(|ui| {
            let rw = ui.add(egui::DragValue::new(&mut self.rs_w).range(1..=65535).prefix("W "));
            ui.label("×");
            let rh = ui.add(egui::DragValue::new(&mut self.rs_h).range(1..=65535).prefix("H "));
            if self.rs_lock {
                if rw.changed() {
                    self.rs_h = ((self.rs_w as f32 / ar).round() as u32).max(1);
                }
                if rh.changed() {
                    self.rs_w = ((self.rs_h as f32 * ar).round() as u32).max(1);
                }
            }
        });
        ui.checkbox(&mut self.rs_lock, "Keep proportions");
        section(ui, "Quick");
        ui.horizontal_wrapped(|ui| {
            for pct in [25u32, 50, 75, 150, 200] {
                if chip(ui, &format!("{pct}%"), false, true).clicked() {
                    self.rs_w = (ow * pct / 100).max(1);
                    self.rs_h = (oh * pct / 100).max(1);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for side in [3840u32, 2560, 1920, 1280, 800, 512] {
                if chip(ui, &format!("{side} px"), false, true).on_hover_text("Longest side").clicked() {
                    let s = side as f32 / ow.max(oh) as f32;
                    self.rs_w = ((ow as f32 * s).round() as u32).max(1);
                    self.rs_h = ((oh as f32 * s).round() as u32).max(1);
                }
            }
        });
        ui.add_space(6.0);
        ui.label(RichText::new(format!("Now {ow} × {oh}")).color(DIM).small());
        ui.add_space(6.0);
        if primary_button(ui, "Apply resize", (self.rs_w, self.rs_h) != (ow, oh)).on_hover_text("Enter").clicked() {
            self.apply_side_tool();
        }
    }

    fn info_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_header(ui, "Info");
        let Some(d) = &self.doc else { return };
        let rows = [
            ("Name", formats::file_name(&d.path)),
            ("Folder", d.path.parent().map(|p| p.display().to_string()).unwrap_or_default()),
            ("Size", format!("{} × {} px", d.img.width(), d.img.height())),
            ("Megapixels", format!("{:.1} MP", d.img.width() as f64 * d.img.height() as f64 / 1e6)),
            ("File", if d.bytes > 0 { human_bytes(d.bytes) } else { "not saved".into() }),
            ("Type", formats::ext_of(&d.path).to_uppercase()),
            ("Transparency", if d.alpha { "yes".into() } else { "no".into() }),
            ("Edits", if d.dirty() { format!("{} unsaved", d.undo.len()) } else { "none".into() }),
        ];
        for (k, v) in rows {
            ui.label(RichText::new(k).color(DIM).small());
            ui.add(egui::Label::new(RichText::new(v)).wrap());
            ui.add_space(2.0);
        }
    }
}

fn sep(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(9.0, 22.0), Sense::hover());
    ui.painter().line_segment([r.center_top(), r.center_bottom()], Stroke::new(1.0, LINE));
}

/// Rectangle from `a` toward `b`, at aspect `ar` (0 = free), inside the image.
fn constrain(a: Pos2, b: Pos2, ar: f32, iw: f32, ih: f32) -> Rect {
    let b = pos2(b.x.clamp(0.0, iw), b.y.clamp(0.0, ih));
    if ar <= 0.0 {
        return Rect::from_two_pos(a, b);
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut w, mut h) = (dx.abs(), dy.abs());
    if w / h.max(1e-3) > ar {
        w = h * ar;
    } else {
        h = w / ar;
    }
    Rect::from_two_pos(a, pos2(a.x + w * dx.signum(), a.y + h * dy.signum()))
}

// ---------------------------------------------------------------- canvas

impl App {
    fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        self.canvas_rect = rect;
        let resp = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let hovering_files = self.ctx.input(|i| !i.raw.hovered_files.is_empty());

        if self.doc.is_none() {
            if let Some(p) = &self.loading {
                let c = rect.center();
                egui::Spinner::new().size(36.0).paint_at(ui, Rect::from_center_size(c - vec2(0.0, 20.0), vec2(36.0, 36.0)));
                painter.text(c + vec2(0.0, 24.0), Align2::CENTER_CENTER, format!("Opening {}", formats::file_name(p)), FontId::proportional(14.0), DIM);
            } else if let Some(e) = &self.load_err {
                painter.text(rect.center() - vec2(0.0, 12.0), Align2::CENTER_CENTER, "Can't open this file", bold(18.0), TEXT);
                painter.text(rect.center() + vec2(0.0, 16.0), Align2::CENTER_CENTER, e, FontId::proportional(13.0), DIM);
            } else {
                self.empty_state(ui, rect);
            }
            if hovering_files {
                drop_overlay(&painter, rect);
            }
            return;
        }

        self.ensure_tex();
        let (iw, ih, alpha) = {
            let d = self.doc.as_ref().unwrap();
            (d.img.width() as f32, d.img.height() as f32, d.alpha)
        };
        let avail = rect.shrink(if self.fullscreen { 0.0 } else { 24.0 });
        let fit_scale = (avail.width() / iw).min(avail.height() / ih).min(1.0).max(1e-4);
        if self.fit {
            self.zoom = fit_scale;
            self.pan = Vec2::ZERO;
        }
        if resp.hovered() {
            let (scroll, zd, hp) = self.ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let f = zd * (scroll * 0.0025).exp();
            if (f - 1.0).abs() > 1e-4 {
                self.zoom_at(f, hp.unwrap_or(rect.center()));
            }
        }
        let pan_tool = matches!(self.tool, Tool::View | Tool::Adjust | Tool::Resize);
        if resp.dragged_by(PointerButton::Middle)
            || resp.dragged_by(PointerButton::Secondary)
            || (pan_tool && resp.dragged_by(PointerButton::Primary))
        {
            self.pan += resp.drag_delta();
            self.fit = false;
        }
        if pan_tool && resp.double_clicked() {
            if self.fit || self.zoom < 0.99 {
                let at = resp.interact_pointer_pos().unwrap_or(rect.center());
                self.zoom_at(1.0 / self.zoom.max(1e-4), at);
            } else {
                self.fit = true;
                self.zoom = fit_scale;
                self.pan = Vec2::ZERO;
            }
        }
        if pan_tool && resp.dragged_by(PointerButton::Primary) {
            self.ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        let scale = self.zoom;
        let img_rect = Rect::from_center_size(rect.center() + self.pan, vec2(iw, ih) * scale);
        let xf = Xf { min: img_rect.min, s: scale };
        if !alpha {
            painter.add(egui::epaint::Shadow { offset: [0, 10], blur: 34, spread: 0, color: Color32::from_black_alpha(130) }.as_shape(img_rect, CornerRadius::ZERO));
        }
        if alpha {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(img_rect.width() / 16.0, img_rect.height() / 16.0));
            painter.image(self.checker.id(), img_rect, uv, Color32::WHITE);
        }
        if let Some(t) = &self.tex {
            painter.image(t.id(), img_rect, UV, Color32::WHITE);
        }

        match self.tool {
            Tool::Crop => self.crop_input(&resp, &painter, xf, iw, ih),
            Tool::Draw => self.draw_input(&resp, &painter, xf),
            Tool::Text => self.text_input(&resp, &painter, xf),
            _ => {}
        }

        if self.bg_busy.as_ref() == self.doc.as_ref().map(|d| &d.path) && self.bg_busy.is_some() {
            let t = self.ctx.input(|i| i.time) as f32;
            painter.rect_filled(img_rect, CornerRadius::ZERO, Color32::from_black_alpha(120));
            let y = img_rect.top() + (t * 0.55).fract() * img_rect.height();
            let band = Rect::from_min_max(pos2(img_rect.left(), (y - 30.0).max(img_rect.top())), pos2(img_rect.right(), y.min(img_rect.bottom())));
            painter.rect_filled(band, CornerRadius::ZERO, ACCENT.gamma_multiply(0.18));
            painter.line_segment([pos2(img_rect.left(), y), pos2(img_rect.right(), y)], Stroke::new(2.0, ACCENT2));
            let status = self.bg_status.lock().unwrap().clone();
            pill(&painter, rect.center(), &status);
            self.ctx.request_repaint();
        }
        if hovering_files {
            drop_overlay(&painter, rect);
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let card = Rect::from_center_size(rect.center(), vec2(500.0, 330.0));
        painter.rect_filled(card, CornerRadius::same(22), SURF.gamma_multiply(0.7));
        let pts = {
            let r = card.shrink(10.0);
            vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()]
        };
        painter.extend(Shape::dashed_line(&pts, Stroke::new(1.2, LINE), 7.0, 6.0));
        let logo = Rect::from_center_size(card.center_top() + vec2(0.0, 64.0), vec2(76.0, 76.0));
        painter.image(self.logo.id(), logo, UV, Color32::WHITE);
        painter.text(card.center_top() + vec2(0.0, 128.0), Align2::CENTER_CENTER, "Drop photos here", bold(22.0), TEXT);
        painter.text(
            card.center_top() + vec2(0.0, 156.0),
            Align2::CENTER_CENTER,
            "JPG · PNG · WEBP · AVIF · HEIC · GIF · TIFF · BMP · ICO · SVG · RAW",
            FontId::proportional(12.5),
            DIM,
        );
        let b1 = Rect::from_center_size(card.center_top() + vec2(-82.0, 206.0), vec2(150.0, 38.0));
        let b2 = Rect::from_center_size(card.center_top() + vec2(82.0, 206.0), vec2(150.0, 38.0));
        let r1 = ui.put(b1, egui::Button::new(RichText::new("Open image").font(bold(14.0)).color(ON_ACCENT)).fill(ACCENT).corner_radius(10));
        let r2 = ui.put(b2, egui::Button::new(RichText::new("Convert a folder").font(bold(14.0))).corner_radius(10));
        painter.text(
            card.center_bottom() - vec2(0.0, 44.0),
            Align2::CENTER_CENTER,
            "Drop many files or a folder to convert them all in one click.",
            FontId::proportional(12.5),
            DIM,
        );
        painter.text(card.center_bottom() - vec2(0.0, 24.0), Align2::CENTER_CENTER, "Ctrl+V pastes a screenshot.", FontId::proportional(12.5), DIM);
        if r1.clicked() {
            self.open_dialog();
        }
        if r2.clicked() {
            self.batch_folder_dialog();
        }
    }

    fn crop_input(&mut self, resp: &Response, painter: &egui::Painter, xf: Xf, iw: f32, ih: f32) {
        let ar = self.aspect_value();
        let clampi = |p: Pos2| pos2(p.x.clamp(0.0, iw), p.y.clamp(0.0, ih));
        let corners = |r: Rect| [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(sp) = resp.interact_pointer_pos() {
                let ip = clampi(xf.to_img(sp));
                self.crop_drag = CropDrag::New(ip);
                if let Some(r) = self.crop_rect {
                    if let Some(i) = corners(r).iter().position(|c| xf.to_scr(*c).distance(sp) < 16.0) {
                        self.crop_drag = CropDrag::Corner(i);
                    } else if r.contains(ip) {
                        self.crop_drag = CropDrag::Move(ip - r.min);
                    }
                }
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(sp) = resp.interact_pointer_pos() {
                let ip = xf.to_img(sp);
                match self.crop_drag {
                    CropDrag::New(s) => self.crop_rect = Some(constrain(s, ip, ar, iw, ih)),
                    CropDrag::Move(off) => {
                        if let Some(r) = self.crop_rect {
                            let size = r.size();
                            let min = pos2((ip.x - off.x).clamp(0.0, iw - size.x), (ip.y - off.y).clamp(0.0, ih - size.y));
                            self.crop_rect = Some(Rect::from_min_size(min, size));
                        }
                    }
                    CropDrag::Corner(i) => {
                        if let Some(r) = self.crop_rect {
                            let opp = corners(r)[(i + 2) % 4];
                            self.crop_rect = Some(constrain(opp, ip, ar, iw, ih));
                        }
                    }
                    CropDrag::None => {}
                }
            }
        }
        if resp.drag_stopped() {
            self.crop_drag = CropDrag::None;
            if self.crop_rect.map(|r| r.width() < 3.0 || r.height() < 3.0).unwrap_or(false) {
                self.crop_rect = None;
            }
        }
        let img_rect = Rect::from_min_max(xf.to_scr(Pos2::ZERO), xf.to_scr(pos2(iw, ih)));
        let Some(r) = self.crop_rect else {
            painter.rect_stroke(img_rect, CornerRadius::ZERO, Stroke::new(1.0, Color32::from_white_alpha(60)), StrokeKind::Outside);
            return;
        };
        let sr = Rect::from_min_max(xf.to_scr(r.min), xf.to_scr(r.max));
        let shade = Color32::from_black_alpha(150);
        let z = CornerRadius::ZERO;
        painter.rect_filled(Rect::from_min_max(img_rect.min, pos2(img_rect.max.x, sr.min.y)), z, shade);
        painter.rect_filled(Rect::from_min_max(pos2(img_rect.min.x, sr.max.y), img_rect.max), z, shade);
        painter.rect_filled(Rect::from_min_max(pos2(img_rect.min.x, sr.min.y), pos2(sr.min.x, sr.max.y)), z, shade);
        painter.rect_filled(Rect::from_min_max(pos2(sr.max.x, sr.min.y), pos2(img_rect.max.x, sr.max.y)), z, shade);
        let thin = Stroke::new(1.0, Color32::from_white_alpha(70));
        for k in [1.0 / 3.0, 2.0 / 3.0] {
            let x = sr.min.x + sr.width() * k;
            let y = sr.min.y + sr.height() * k;
            painter.line_segment([pos2(x, sr.min.y), pos2(x, sr.max.y)], thin);
            painter.line_segment([pos2(sr.min.x, y), pos2(sr.max.x, y)], thin);
        }
        painter.rect_stroke(sr, z, Stroke::new(1.5, Color32::WHITE), StrokeKind::Middle);
        let hs = Stroke::new(4.0, Color32::WHITE);
        let l = 16.0f32.min(sr.width() / 2.0).min(sr.height() / 2.0);
        for (c, dx, dy) in [(sr.left_top(), 1.0, 1.0), (sr.right_top(), -1.0, 1.0), (sr.right_bottom(), -1.0, -1.0), (sr.left_bottom(), 1.0, -1.0)] {
            painter.line_segment([c, c + vec2(l * dx, 0.0)], hs);
            painter.line_segment([c, c + vec2(0.0, l * dy)], hs);
        }
        pill(painter, sr.center_top() - vec2(0.0, 18.0), &format!("{:.0} × {:.0}", r.width(), r.height()));
    }

    fn draw_input(&mut self, resp: &Response, painter: &egui::Painter, xf: Xf) {
        let w = self.stroke_px() * if self.shape == DShape::Marker { 3.0 } else { 1.0 };
        let freehand = matches!(self.shape, DShape::Pen | DShape::Marker);
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                self.stroke = Some(vec![xf.to_img(p)]);
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let (Some(s), Some(p)) = (&mut self.stroke, resp.interact_pointer_pos()) {
                let ip = xf.to_img(p);
                if freehand {
                    if s.last().map(|l| l.distance(ip) * xf.s > 1.5).unwrap_or(true) {
                        s.push(ip);
                    }
                } else if s.len() < 2 {
                    s.push(ip);
                } else {
                    s[1] = ip;
                }
            }
        }
        let col = if self.shape == DShape::Marker { Color32::from_rgba_unmultiplied(self.color.r(), self.color.g(), self.color.b(), 110) } else { self.color };
        if let Some(s) = &self.stroke {
            let sp: Vec<Pos2> = s.iter().map(|p| xf.to_scr(*p)).collect();
            let st = Stroke::new((w * xf.s).max(1.0), col);
            let (a, b) = (sp[0], *sp.last().unwrap());
            match self.shape {
                DShape::Pen | DShape::Marker => {
                    if sp.len() > 1 {
                        painter.add(Shape::line(sp.clone(), st));
                    }
                }
                DShape::Line => {
                    painter.line_segment([a, b], st);
                }
                DShape::Arrow => {
                    let (tri, stop) = edit::arrow_head((a.x, a.y), (b.x, b.y), w * xf.s);
                    painter.line_segment([a, pos2(stop.0, stop.1)], st);
                    painter.add(Shape::convex_polygon(tri.iter().map(|p| pos2(p.0, p.1)).collect(), col, Stroke::NONE));
                }
                DShape::Rect => {
                    painter.rect_stroke(Rect::from_two_pos(a, b), CornerRadius::ZERO, st, StrokeKind::Middle);
                }
                DShape::Ellipse => {
                    let pts = edit::ellipse_points((a.x, a.y), (b.x, b.y)).into_iter().map(|p| pos2(p.0, p.1)).collect();
                    painter.add(Shape::closed_line(pts, st));
                }
            }
        }
        let click_dot = freehand && resp.clicked();
        if click_dot {
            if let Some(p) = resp.interact_pointer_pos() {
                self.stroke = Some(vec![xf.to_img(p)]);
            }
        }
        if resp.drag_stopped() || click_dot {
            if let Some(s) = self.stroke.take() {
                let pts: Vec<(f32, f32)> = s.iter().map(|p| (p.x, p.y)).collect();
                if pts.len() >= 2 || freehand {
                    let (shape, c) = (self.shape, rgba(col));
                    self.edit(move |img| {
                        let mut o = img.clone();
                        edit::draw_shape(&mut o, shape, &pts, w, c);
                        o
                    });
                }
            }
        }
        if resp.hovered() {
            self.ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
    }

    fn text_input(&mut self, resp: &Response, painter: &egui::Painter, xf: Xf) {
        self.refresh_text();
        let px = self.text_px();
        let boxr = |tb: &TextBox| -> Rect {
            match &tb.layer {
                Some((l, ox, oy)) => Rect::from_min_size(
                    xf.to_scr(tb.pos + vec2(*ox as f32, *oy as f32)),
                    vec2(l.width() as f32, l.height() as f32) * xf.s,
                ),
                None => Rect::from_min_size(xf.to_scr(tb.pos), vec2(px * 2.5, px * 1.2) * xf.s),
            }
        };
        if resp.drag_started_by(PointerButton::Primary) {
            if let (Some(tb), Some(sp)) = (self.textbox.as_mut(), resp.interact_pointer_pos()) {
                if boxr(tb).expand(6.0).contains(sp) {
                    tb.drag = Some(xf.to_img(sp) - tb.pos);
                }
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let (Some(tb), Some(sp)) = (self.textbox.as_mut(), resp.interact_pointer_pos()) {
                if let Some(off) = tb.drag {
                    tb.pos = xf.to_img(sp) - off;
                }
            }
        }
        if resp.drag_stopped() {
            if let Some(tb) = self.textbox.as_mut() {
                tb.drag = None;
            }
        }
        if resp.clicked() {
            if let Some(sp) = resp.interact_pointer_pos() {
                let on_box = self.textbox.as_ref().map(|tb| boxr(tb).expand(6.0).contains(sp)).unwrap_or(false);
                if on_box {
                    if let Some(tb) = self.textbox.as_mut() {
                        tb.focus = true;
                    }
                } else {
                    self.commit_text();
                    let ip = xf.to_img(sp);
                    self.textbox = Some(TextBox {
                        pos: ip - vec2(0.0, px * 0.6),
                        text: String::new(),
                        focus: true,
                        key: String::new(),
                        layer: None,
                        tex: None,
                        drag: None,
                    });
                }
            }
        }
        if let Some(tb) = &self.textbox {
            let r = boxr(tb);
            if let Some(t) = &tb.tex {
                painter.image(t.id(), r, UV, Color32::WHITE);
            } else {
                painter.text(r.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, "Type in the panel →", FontId::proportional(14.0), Color32::WHITE);
            }
            let dash: Vec<Pos2> = vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            painter.extend(Shape::dashed_line(&dash, Stroke::new(1.2, ACCENT), 5.0, 4.0));
            if r.contains(resp.hover_pos().unwrap_or(Pos2::new(-1e6, -1e6))) {
                self.ctx.set_cursor_icon(egui::CursorIcon::Grab);
            } else if resp.hovered() {
                self.ctx.set_cursor_icon(egui::CursorIcon::Text);
            }
        } else if resp.hovered() {
            self.ctx.set_cursor_icon(egui::CursorIcon::Text);
        }
    }

    fn batch_view(&mut self, ui: &mut egui::Ui) {
        let mut want = Vec::new();
        let mut close = false;
        let mut add_files = false;
        let mut add_folder = false;
        {
            let Some(b) = &mut self.batch else { return };
            let thumbs = &self.thumbs;
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                ui.label(RichText::new("Batch convert").font(bold(20.0)));
                let nsel = b.sel.iter().filter(|s| **s).count();
                ui.label(RichText::new(format!("{} files · {nsel} selected", b.files.len())).color(DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(18.0);
                    if icon_button(ui, Icon::Close, "Close batch (Esc)", false, true).clicked() {
                        close = true;
                    }
                    if ui.button("Add folder…").clicked() {
                        add_folder = true;
                    }
                    if ui.button("Add files…").clicked() {
                        add_files = true;
                    }
                    if ui.button("Select none").clicked() {
                        b.sel.iter_mut().for_each(|s| *s = false);
                    }
                    if ui.button("Select all").clicked() {
                        b.sel.iter_mut().for_each(|s| *s = true);
                    }
                });
            });
            if let Some(r) = &b.run {
                let done = r.done.load(Ordering::Relaxed);
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    let txt = if r.finished.load(Ordering::Relaxed) { format!("Done · {done} of {}", r.total) } else { format!("{} · {done} of {}", r.label, r.total) };
                    ui.add(egui::ProgressBar::new(done as f32 / r.total.max(1) as f32).text(txt).desired_width(ui.available_width() - 18.0).fill(ACCENT));
                });
            }
            ui.add_space(6.0);
            ui.label(RichText::new("      Click to select. Shift-click selects a range. With nothing selected, everything is converted. Copies go next to each original.").color(DIM).small());
            ui.add_space(6.0);
            let shift = ui.input(|i| i.modifiers.shift);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 18, right: 18, top: 0, bottom: 18 }).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                    for i in 0..b.files.len() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(150.0, 150.0), Sense::click());
                        if ui.is_rect_visible(rect) {
                            let p = ui.painter();
                            let sel = b.sel[i];
                            p.rect_filled(rect, CornerRadius::same(12), if resp.hovered() { SURF2 } else { SURF });
                            let inner = Rect::from_min_max(rect.min + vec2(8.0, 8.0), rect.max - vec2(8.0, 28.0));
                            match thumbs.get(&b.files[i]) {
                                Some(t) => {
                                    p.image(t.id(), fit_rect(t.size_vec2(), inner), UV, Color32::WHITE);
                                }
                                None => {
                                    want.push(b.files[i].clone());
                                    p.rect_filled(inner.shrink(20.0), CornerRadius::same(8), SURF2);
                                }
                            }
                            let name = formats::file_name(&b.files[i]);
                            let short: String = if name.chars().count() > 20 { format!("{}…", name.chars().take(19).collect::<String>()) } else { name };
                            p.text(rect.center_bottom() - vec2(0.0, 15.0), Align2::CENTER_CENTER, short, FontId::proportional(11.5), if sel { TEXT } else { DIM });
                            if sel {
                                p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
                                let c = rect.right_top() + vec2(-16.0, 16.0);
                                p.circle_filled(c, 10.0, ACCENT);
                                p.add(Shape::line(vec![c + vec2(-4.5, 0.0), c + vec2(-1.5, 3.0), c + vec2(4.5, -3.5)], Stroke::new(2.0, Color32::WHITE)));
                            }
                        }
                        if resp.clicked() {
                            if shift {
                                if let Some(a) = b.anchor {
                                    let (lo, hi) = (a.min(i), a.max(i));
                                    for j in lo..=hi {
                                        b.sel[j] = true;
                                    }
                                }
                            } else {
                                b.sel[i] = !b.sel[i];
                            }
                            b.anchor = Some(i);
                        }
                    }
                });
                });
            });
        }
        self.thumb_want.lock().unwrap().extend(want.iter().cloned());
        self.thumb_seen.extend(want.iter().cloned());
        for p in want {
            self.request_thumb(&p);
        }
        if close {
            self.batch = None;
            self.update_title();
        }
        if add_files {
            self.batch_files_dialog();
        }
        if add_folder {
            self.batch_folder_dialog();
        }
        let hovering = self.ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            drop_overlay(ui.painter(), ui.max_rect());
        }
    }

    fn toasts_ui(&mut self) {
        let now = self.ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        let mut reveal_p = None;
        let mut y = if self.fullscreen { -24.0 } else { -140.0 };
        for (i, t) in self.toasts.iter().enumerate().rev() {
            let resp = egui::Area::new(egui::Id::NULL.with(("toast", i)))
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, y))
                .interactable(true)
                .show(&self.ctx, |ui| {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(36, 38, 48))
                        .stroke(Stroke::new(1.0, if t.err { DANGER } else { LINE }))
                        .corner_radius(12)
                        .inner_margin(Margin::symmetric(16, 10))
                        .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(140) })
                        .show(ui, |ui| {
                            ui.set_max_width(640.0);
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                                ui.painter().circle_filled(r.center(), 4.0, if t.err { DANGER } else { ACCENT2 });
                                ui.add(egui::Label::new(RichText::new(&t.text).color(TEXT)).wrap());
                                if let Some(p) = &t.reveal {
                                    if ui.link("Show in folder").clicked() {
                                        reveal_p = Some(p.clone());
                                    }
                                }
                            });
                        });
                });
            y -= resp.response.rect.height() + 8.0;
        }
        if let Some(p) = reveal_p {
            reveal(&p);
        }
        let next = self.toasts.iter().map(|t| t.until).fold(f64::MAX, f64::min);
        self.ctx.request_repaint_after(std::time::Duration::from_secs_f64((next - now).max(0.05)));
    }

    fn help_ui(&mut self) {
        let mut open = self.show_help;
        egui::Window::new(RichText::new("NoBSPhotos").font(bold(16.0)))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(&self.ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                    ui.painter().image(self.logo.id(), r, UV, Color32::WHITE);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("NoBSPhotos {}", env!("CARGO_PKG_VERSION"))).font(bold(15.0)).color(TEXT));
                        ui.label(RichText::new("View, edit, convert. One click, no questions.").color(DIM));
                        ui.label(RichText::new("Part of the No BS family").font(FontId::proportional(12.0)).color(DIM));
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                ui.label(RichText::new("KEYBOARD SHORTCUTS").font(bold(11.0)).color(DIM));
                ui.add_space(2.0);
                egui::Grid::new("keys").num_columns(2).spacing(vec2(28.0, 6.0)).show(ui, |ui| {
                    for (k, v) in [
                        ("← / →", "Previous / next photo in the folder"),
                        ("Ctrl+S", "Save over the original"),
                        ("Ctrl+Z / Ctrl+Y", "Undo / redo"),
                        ("Ctrl+C / Ctrl+V", "Copy image / paste image"),
                        ("Ctrl+R", "Rotate right"),
                        ("C · T · D · A", "Crop · Text · Draw · Adjust"),
                        ("Enter", "Apply crop / adjustments / resize"),
                        ("Esc", "Cancel the current tool"),
                        ("Delete", "Move to Recycle Bin (no prompt)"),
                        ("Wheel · drag", "Zoom at cursor · pan"),
                        ("Double-click", "Toggle fit / 100%"),
                        ("0 · 1 · + · −", "Fit · 100% · zoom in · zoom out"),
                        ("F11 or F", "Full screen"),
                        ("I", "File info"),
                    ] {
                        ui.label(RichText::new(k).font(bold(13.0)).color(ACCENT));
                        ui.label(v);
                        ui.end_row();
                    }
                });
            });
        self.show_help = open;
    }
}

fn pill(painter: &egui::Painter, c: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(13.0), Color32::WHITE);
    let r = Rect::from_center_size(c, galley.size() + vec2(24.0, 12.0));
    painter.rect_filled(r, CornerRadius::same(255), Color32::from_black_alpha(190));
    painter.galley(r.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn drop_overlay(painter: &egui::Painter, rect: Rect) {
    let r = rect.shrink(14.0);
    painter.rect_filled(r, CornerRadius::same(18), ACCENT.gamma_multiply(0.12));
    painter.rect_stroke(r, CornerRadius::same(18), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    painter.text(r.center(), Align2::CENTER_CENTER, "Drop to open · several files or a folder go to batch", bold(18.0), TEXT);
}

impl App {
    /// Test hook: NBP_SNAPSHOT=<file.png> captures the window after it settles and quits.
    /// NBP_SNAPSHOT_SETUP picks a state: adjust, text, draw, crop, info, batch, bg.
    fn self_snapshot(&mut self, ctx: &egui::Context) {
        let Ok(out) = std::env::var("NBP_SNAPSHOT") else { return };
        let frame = ctx.cumulative_frame_nr();
        if frame == 20 {
            match std::env::var("NBP_SNAPSHOT_SETUP").unwrap_or_default().as_str() {
                "adjust" => {
                    self.set_tool(Tool::Adjust);
                    self.adjust.warmth = 0.4;
                    self.adjust.vignette = 0.5;
                    self.adj_dirty = true;
                }
                "text" => {
                    self.set_tool(Tool::Text);
                    if let Some(d) = &self.doc {
                        let h = d.img.height() as f32;
                        self.textbox = Some(TextBox {
                            pos: pos2(h * 0.08, h * 0.08),
                            text: "No BS. Just photos.".into(),
                            focus: false,
                            key: String::new(),
                            layer: None,
                            tex: None,
                            drag: None,
                        });
                    }
                }
                "draw" => {
                    self.set_tool(Tool::Draw);
                    if let Some(d) = &self.doc {
                        let (w, h) = (d.img.width() as f32, d.img.height() as f32);
                        let px = self.stroke_px();
                        let c = rgba(self.color);
                        let pts = [(w * 0.2, h * 0.75), (w * 0.45, h * 0.45)];
                        self.edit(move |img| {
                            let mut o = img.clone();
                            edit::draw_shape(&mut o, DShape::Arrow, &pts, px, c);
                            edit::draw_shape(&mut o, DShape::Ellipse, &[(w * 0.45, h * 0.3), (w * 0.7, h * 0.6)], px, c);
                            o
                        });
                    }
                }
                "crop" => {
                    self.set_tool(Tool::Crop);
                    if let Some(d) = &self.doc {
                        let (w, h) = (d.img.width() as f32, d.img.height() as f32);
                        self.crop_rect = Some(Rect::from_min_max(pos2(w * 0.15, h * 0.1), pos2(w * 0.8, h * 0.85)));
                    }
                }
                "info" => self.show_info = true,
                "bg" => self.remove_bg(),
                _ => {}
            }
        }
        let wait = if std::env::var("NBP_SNAPSHOT_SETUP").map(|s| s == "bg").unwrap_or(false) { 400 } else { 60 };
        if frame == wait {
            let c2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.size;
                let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Some(rgba) = RgbaImage::from_raw(w as u32, h as u32, bytes) {
                    let _ = rgba.save(&out);
                }
                c2.send_viewport_cmd(egui::ViewportCommand::Close);
                c2.request_repaint();
            })));
        }
        if frame < wait + 600 {
            ctx.request_repaint();
        } else if frame == wait + 600 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    /// Runs before `ui`, and also while the window is minimized, when `ui` doesn't.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.check_close(ctx);
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        let _ = ctx;
        let seen = std::mem::take(&mut self.thumb_seen);
        self.thumb_want.lock().unwrap().retain(|p| seen.contains(p));
        self.handle_drops();
        self.shortcuts();
        if self.adj_dirty && self.tool == Tool::Adjust {
            self.adj_dirty = false;
            if let Some(src) = &self.adj_src {
                self.adj_prev = Some(edit::apply_adjust(src, &self.adjust));
            }
            self.tex_dirty = true;
        }
        self.batch_progress();

        if !self.fullscreen {
            egui::Panel::top("top")
                .exact_size(56.0)
                .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 0)).stroke(Stroke::new(1.0, LINE)))
                .show(root, |ui| self.top_bar(ui));
            egui::Panel::bottom("bottom")
                .exact_size(58.0)
                .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(14, 0)).stroke(Stroke::new(1.0, LINE)))
                .show(root, |ui| self.bottom_bar(ui));
            if self.show_strip && self.batch.is_none() && self.folder.len() > 1 {
                egui::Panel::bottom("strip")
                    .exact_size(82.0)
                    .frame(egui::Frame::new().fill(BG).inner_margin(Margin::symmetric(12, 0)))
                    .show(root, |ui| self.filmstrip(ui));
            }
            let side = self.batch.is_none() && self.doc.is_some() && (self.tool != Tool::View || self.show_info);
            if side {
                egui::Panel::right("side")
                    .exact_size(300.0)
                    .resizable(false)
                    .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::same(16)).stroke(Stroke::new(1.0, LINE)))
                    .show(root, |ui| self.side_panel(ui));
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(root, |ui| {
            if self.batch.is_some() {
                self.batch_view(ui);
            } else {
                self.canvas(ui);
            }
        });
        self.toasts_ui();
        self.help_ui();
        self.close_ui();
        self.self_snapshot(ctx);
    }
}
