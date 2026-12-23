//! The whole app without a window: frames are run by hand, with the events a
//! real window would send, and the commands it sends back are read.

use super::*;
use crate::tests::{Tmp, phone_jpeg, picture};
use eframe::App as _;
use egui::{Event, ViewportCommand, ViewportEvent, ViewportId};

struct Run {
    app: App,
    time: f64,
}

struct Seen {
    commands: Vec<ViewportCommand>,
    texts: Vec<(String, Rect)>,
}

impl Seen {
    fn kept_open(&self) -> bool {
        self.commands.contains(&ViewportCommand::CancelClose)
    }
    fn closes(&self) -> bool {
        self.commands.contains(&ViewportCommand::Close)
    }
    fn says(&self, t: &str) -> bool {
        self.texts.iter().any(|(s, _)| s.contains(t))
    }
}

fn texts(s: &Shape, out: &mut Vec<(String, Rect)>) {
    match s {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

impl Run {
    fn open(paths: Vec<PathBuf>) -> Run {
        // Never the real settings.
        let dir = paths[0].parent().unwrap().join("settings");
        let ctx = egui::Context::default();
        setup_style(&ctx);
        let mut r = Run {
            app: App::build(ctx, paths, Settings::new(&dir)),
            time: 0.0,
        };
        r.until(|a| a.loading.is_none());
        r
    }

    fn input(&mut self, events: Vec<Event>, close: bool) -> egui::RawInput {
        self.time += 0.05;
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1320.0, 860.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        if close {
            raw.viewports
                .entry(ViewportId::ROOT)
                .or_default()
                .events
                .push(ViewportEvent::Close);
        }
        raw
    }

    fn step(&mut self, events: Vec<Event>, close: bool) -> Seen {
        let raw = self.input(events, close);
        let ctx = self.app.ctx.clone();
        let mut frame = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(raw, |ui| {
            self.app.logic(ui.ctx(), &mut frame);
            self.app.ui(ui, &mut frame);
        });
        out.textures_delta.clear();
        let mut t = Vec::new();
        out.shapes.iter().for_each(|c| texts(&c.shape, &mut t));
        let commands = out
            .viewport_output
            .remove(&ViewportId::ROOT)
            .map(|v| v.commands)
            .unwrap_or_default();
        Seen { commands, texts: t }
    }

    fn frame(&mut self) -> Seen {
        self.step(vec![], false)
    }

    /// Popups take a frame to appear.
    fn settled(&mut self) -> Seen {
        self.frame();
        self.frame()
    }

    /// What the title bar's X and Alt+F4 both become.
    fn close(&mut self) -> Seen {
        self.step(vec![], true)
    }

    fn until(&mut self, f: impl Fn(&App) -> bool) -> Seen {
        for _ in 0..1000 {
            let s = self.frame();
            if f(&self.app) {
                return s;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("never happened");
    }

    fn click(&mut self, label: &str) -> Seen {
        self.frame();
        let s = self.frame();
        let at = s
            .texts
            .iter()
            .rev()
            .find(|(t, _)| t == label)
            .unwrap_or_else(|| panic!("no {label}"))
            .1
            .center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.step(vec![Event::PointerMoved(at)], false);
        self.step(vec![button(true)], false);
        self.step(vec![button(false)], false)
    }

    fn flip(&mut self) {
        self.app.edit(image::imageops::flip_horizontal);
    }

    fn go(&mut self, name: &str) {
        let i = self
            .app
            .folder
            .iter()
            .position(|p| formats::file_name(p) == name)
            .unwrap();
        self.app.show(i);
        self.until(|a| a.loading.is_none());
    }
}

fn folder(t: &Tmp, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|n| {
            let p = t.0.join(n);
            formats::save(&picture(40, 30), &p, OutFmt::Png).unwrap();
            p
        })
        .collect()
}

fn pixels(p: &Path) -> RgbaImage {
    formats::load(p).unwrap()
}

#[test]
fn closing_asks_only_when_edits_would_be_lost() {
    let t = Tmp::new("close");
    let f = folder(&t, &["a.png", "b.png", "c.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    assert!(!r.close().kept_open(), "nothing edited, no question");

    r.flip();
    r.app.undo();
    assert!(!r.close().kept_open(), "undone, so nothing to lose");
    r.app.redo();
    r.go("b.png");
    r.flip();
    r.go("c.png");
    let s = r.close();
    assert!(s.kept_open());
    let s = r.settled();
    assert!(s.says("2 photos have unsaved edits") && s.says("a.png") && s.says("b.png"));

    // Keys must not reach the photo behind the question.
    let del = Event::Key {
        key: Key::Delete,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    r.step(vec![del], false);
    assert!(f[2].exists());

    r.click("Cancel");
    assert!(
        !r.app.ask_close && r.app.unsaved().len() == 2,
        "cancel keeps the window and the edits"
    );

    assert!(r.close().kept_open());
    let s = r.click("Close, lose edits");
    assert!(s.closes());
    assert!(!r.close().kept_open(), "and then the window goes");
    assert!(
        f.iter().all(|p| pixels(p) == picture(40, 30)),
        "files untouched"
    );
}

#[test]
fn save_and_close_saves_every_photo_first() {
    let t = Tmp::new("saveclose");
    let f = folder(&t, &["a.png", "b.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    r.flip();
    r.go("b.png");
    r.flip();
    assert!(r.close().kept_open());
    r.click("Save and close");
    r.until(|a| a.close_now);
    assert!(!r.close().kept_open());
    let want = image::imageops::flip_horizontal(&picture(40, 30));
    assert!(f.iter().all(|p| pixels(p) == want));
}

#[test]
fn closing_waits_for_a_running_save_and_stays_if_it_fails() {
    let t = Tmp::new("closewait");
    let f = folder(&t, &["a.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    let (go, wait) = mpsc::channel::<()>();
    r.app.save_pool.spawn_fifo(move || wait.recv().unwrap());
    r.flip();
    r.app.save_over();
    let s = r.close();
    assert!(
        s.kept_open() && !r.app.ask_close,
        "waits, without a question"
    );
    // An edit made while the save runs isn't in the file.
    r.app.edit(image::imageops::flip_vertical);
    go.send(()).unwrap();
    r.until(|a| a.saving == 0);
    assert!(r.app.ask_close, "so it asks about that one");
    r.click("Cancel");

    fs_remove_dir(&t.0);
    assert!(r.close().kept_open());
    r.click("Save and close");
    r.until(|a| a.saving == 0);
    let s = r.settled();
    assert!(s.says("Couldn't save a.png: the folder is gone"));
    assert!(
        !r.app.close_now && r.app.unsaved().len() == 1,
        "the edit is still there"
    );
}

fn fs_remove_dir(p: &Path) {
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn unapplied_text_and_sliders_count_as_edits() {
    let t = Tmp::new("pending");
    let f = folder(&t, &["a.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    r.app.set_tool(Tool::Adjust);
    assert!(!r.close().kept_open());
    r.app.adjust.warmth = 0.5;
    assert!(r.close().kept_open());
    r.click("Save and close");
    r.until(|a| a.close_now);
    assert!(pixels(&f[0]) != picture(40, 30));
}

#[test]
fn a_minimized_window_comes_back_to_ask() {
    let t = Tmp::new("minimized");
    let f = folder(&t, &["a.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    r.flip();
    let mut raw = r.input(vec![], true);
    raw.viewports.get_mut(&ViewportId::ROOT).unwrap().minimized = Some(true);
    // eframe runs only this part of an app whose window is minimized.
    let ctx = r.app.ctx.clone();
    let mut frame = eframe::Frame::_new_kittest();
    let out = ctx.run_logic(&raw, |ctx| r.app.logic(ctx, &mut frame));
    let c = &out.viewport_commands[&ViewportId::ROOT];
    assert!(
        c.contains(&ViewportCommand::CancelClose) && c.contains(&ViewportCommand::Minimized(false))
    );
    assert!(r.settled().says("a.png has unsaved edits"));
}

#[test]
fn an_export_keeps_the_work_unless_the_format_loses_it() {
    let t = Tmp::new("exportkeeps");
    let f = folder(&t, &["a.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    r.flip();
    r.app.export(OutFmt::Ico);
    r.until(|a| a.saving == 0);
    assert!(r.close().kept_open(), "an icon is no copy of a photo");
    r.click("Cancel");
    r.app.export(OutFmt::Png);
    r.until(|a| a.saving == 0);
    assert!(!r.close().kept_open());
    r.flip();
    assert!(r.close().kept_open(), "edited again since");
}

#[test]
fn after_a_save_beside_the_original_the_new_file_is_open() {
    let t = Tmp::new("adopt");
    let f = folder(&t, &["a.png", "b.png"]);
    let mut p = std::fs::metadata(&f[0]).unwrap().permissions();
    p.set_readonly(true);
    std::fs::set_permissions(&f[0], p.clone()).unwrap();
    let mut r = Run::open(vec![f[0].clone()]);
    r.flip();
    r.app.save_over();
    r.until(|a| a.saving == 0);
    let s = r.settled();
    assert!(s.says("Saved a (edited).png. a.png is read-only, so it was left as it is."));
    let d = r.app.doc.as_ref().unwrap();
    assert_eq!(formats::file_name(&d.path), "a (edited).png");
    assert_eq!(r.app.folder[r.app.idx], d.path);
    assert_eq!(r.app.folder.len(), 3);
    assert!(!r.close().kept_open());
    r.app.edit(image::imageops::flip_vertical);
    r.app.save_over();
    r.until(|a| a.saving == 0);
    assert_eq!(
        t.names(),
        ["a (edited).png", "a.png", "b.png"],
        "the second save goes to the same file"
    );
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    std::fs::set_permissions(&f[0], p).unwrap();
}

#[test]
fn ctrl_c_and_ctrl_v_work_on_the_image() {
    let t = Tmp::new("clip");
    let f = folder(&t, &["a.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    r.step(vec![Event::Copy], false);
    assert_eq!(clipboard::get(), Some(picture(40, 30)));

    let shot = picture(12, 9);
    clipboard::set(&shot).unwrap();
    let ci = Arc::new(color_img(&shot));
    r.step(vec![Event::PasteImage(ci.clone())], false);
    assert_eq!(r.app.doc.as_ref().unwrap().img, shot);
    // Two pastes are two pictures, and both are named before they are lost.
    r.step(vec![Event::PasteImage(ci)], false);
    assert_eq!(r.app.folder.len(), 2);
    r.close();
    let s = r.settled();
    assert!(
        s.says("Pasted image.png: will be saved in your Pictures") && s.says("Pasted image 2.png")
    );
    r.click("Cancel");
    // Pasted, then copied out again: delivered, no question about that one.
    r.step(vec![Event::Copy], false);
    assert_eq!(r.app.unsaved().len(), 1);
}

#[test]
fn in_a_text_field_ctrl_c_and_ctrl_v_are_about_text() {
    let t = Tmp::new("cliptext");
    let f = folder(&t, &["a.png"]);
    let mut r = Run::open(vec![f[0].clone()]);
    let other = picture(3, 3);
    clipboard::set(&other).unwrap();
    r.app.set_tool(Tool::Text);
    r.app.textbox = Some(TextBox {
        pos: pos2(2.0, 2.0),
        text: String::new(),
        focus: true,
        key: String::new(),
        layer: None,
        tex: None,
        drag: None,
    });
    r.frame();
    r.frame();
    r.step(vec![Event::Paste("hello".into())], false);
    assert_eq!(r.app.textbox.as_ref().unwrap().text, "hello");
    r.step(vec![Event::Copy], false);
    assert_eq!(
        clipboard::get(),
        Some(other),
        "the image clipboard was left alone"
    );
    assert_eq!(r.app.doc.as_ref().unwrap().path, f[0]);
}

#[test]
fn the_question_fits_its_box() {
    let t = Tmp::new("layout");
    let names: Vec<String> = (0..12)
        .map(|i| format!("a rather long photo name, the kind that phones and cameras like {i}.png"))
        .collect();
    let f = folder(&t, &names.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    let mut r = Run::open(vec![f[0].clone()]);
    for n in &names {
        r.go(n);
        r.flip();
    }
    r.close();
    let s = r.settled();
    let at = |t: &str| {
        s.texts
            .iter()
            .find(|(x, _)| x.starts_with(t))
            .unwrap_or_else(|| panic!("no {t}"))
            .1
    };
    let (save, lose, cancel) = (at("Save and close"), at("Close, lose edits"), at("Cancel"));
    assert!(save.right() < lose.left() && lose.right() < cancel.left());
    assert!((save.center().y - cancel.center().y).abs() < 3.0);
    let (title, more, note) = (
        at("12 photos have unsaved edits"),
        at("and 4 more"),
        at("Saving writes over the originals."),
    );
    assert!(
        title.bottom() < more.top() && more.bottom() <= note.top() && note.bottom() < save.top()
    );
    assert!(
        title.left() >= 430.0 && cancel.right() <= 890.0,
        "{title:?} {cancel:?}"
    );
}

#[test]
fn the_menu_switches_metadata_in_exports_on_and_off() {
    let t = Tmp::new("keepmenu");
    let p = t.file("a.jpg", &phone_jpeg());
    let mut r = Run::open(vec![p]);
    let exif = |name: &str| {
        let b = std::fs::read(t.0.join(name)).unwrap();
        b.windows(4).any(|w| w == b"Cam\0")
    };
    let export = |r: &mut Run, f| {
        r.app.export(f);
        r.until(|a| a.saving == 0);
        r.settled()
    };
    export(&mut r, OutFmt::Png);
    assert!(!exif("a.png"), "off at first");

    r.click("  •••  ");
    r.click("Preserve metadata");
    assert!(r.app.settings.preserve_metadata());
    assert!(export(&mut r, OutFmt::Webp).says("Saved a.webp"));
    assert!(exif("a.webp"));
    let s = export(&mut r, OutFmt::Bmp);
    assert!(s.says("Saved a.bmp. This couldn't be kept: the EXIF data"));

    r.app.add_to_batch(vec![t.0.join("a.jpg")]);
    r.app.start_batch(Job::Convert(OutFmt::Tga));
    r.until(|a| a.batch.as_ref().unwrap().run.as_ref().unwrap().reported);
    assert!(
        r.settled()
            .says("Done: 1 file saved next to the originals. a.jpg: This")
    );
    r.app.batch = None;

    if !r.settled().says("Preserve metadata") {
        r.click("  •••  ");
    }
    r.click("Preserve metadata");
    assert!(!r.app.settings.preserve_metadata());
    export(&mut r, OutFmt::Tiff);
    assert!(!exif("a.tif"));
}
