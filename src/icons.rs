//! Line icons drawn with the egui painter on a 24-unit grid.

use eframe::egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Open,
    Folder,
    Grid,
    Crop,
    RotL,
    RotR,
    FlipH,
    FlipV,
    Adjust,
    Resize,
    Pen,
    Text,
    Magic,
    Undo,
    Redo,
    Prev,
    Next,
    Trash,
    Copy,
    Save,
    Fit,
    Info,
    Close,
    Strip,
    Full,
    Menu,
}

pub fn paint(p: &Painter, r: Rect, icon: Icon, c: Color32) {
    let s = r.width().min(r.height()) / 24.0;
    let o = r.center() - vec2(12.0 * s, 12.0 * s);
    let pt = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let st = Stroke::new((1.7 * s).max(1.0), c);
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };
    let closed = |pts: &[(f32, f32)]| {
        p.add(Shape::closed_line(pts.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };
    let arc = |cx: f32, cy: f32, rad: f32, a0: f32, a1: f32| -> Vec<Pos2> {
        (0..=28)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / 28.0;
                pt(cx + rad * a.cos(), cy + rad * a.sin())
            })
            .collect()
    };
    let head = |tip: Pos2, dir: (f32, f32)| {
        let (dx, dy) = dir;
        let l = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (ux, uy) = (dx / l, dy / l);
        let k = 4.2 * s;
        let base = pos2(tip.x - ux * k, tip.y - uy * k);
        p.add(Shape::convex_polygon(
            vec![tip, pos2(base.x - uy * k * 0.7, base.y + ux * k * 0.7), pos2(base.x + uy * k * 0.7, base.y - ux * k * 0.7)],
            c,
            Stroke::NONE,
        ));
    };
    let rr = |x0: f32, y0: f32, x1: f32, y1: f32, rad: f32| {
        p.rect_stroke(
            Rect::from_min_max(pt(x0, y0), pt(x1, y1)),
            CornerRadius::same((rad * s).round() as u8),
            st,
            StrokeKind::Middle,
        );
    };
    let dot = |x: f32, y: f32, rad: f32| {
        p.circle_filled(pt(x, y), rad * s, c);
    };
    use std::f32::consts::PI;
    match icon {
        Icon::Open => {
            rr(3.0, 4.5, 21.0, 19.5, 2.5);
            dot(8.5, 9.5, 1.7);
            line(&[(3.5, 17.5), (9.0, 12.5), (13.0, 16.0), (16.0, 13.0), (20.5, 17.0)]);
        }
        Icon::Folder => {
            closed(&[(3.0, 6.0), (9.0, 6.0), (11.0, 8.0), (21.0, 8.0), (21.0, 18.5), (3.0, 18.5)]);
        }
        Icon::Grid => {
            rr(4.0, 4.0, 10.5, 10.5, 1.5);
            rr(13.5, 4.0, 20.0, 10.5, 1.5);
            rr(4.0, 13.5, 10.5, 20.0, 1.5);
            rr(13.5, 13.5, 20.0, 20.0, 1.5);
        }
        Icon::Crop => {
            line(&[(6.5, 2.5), (6.5, 17.5), (21.5, 17.5)]);
            line(&[(2.5, 6.5), (17.5, 6.5), (17.5, 21.5)]);
        }
        Icon::RotL => {
            let a0 = -0.8 * PI;
            p.add(Shape::line(arc(12.0, 13.0, 7.0, a0, 0.75 * PI), st));
            head(pt(12.0 + 7.0 * a0.cos(), 13.0 + 7.0 * a0.sin()), (a0.sin(), -a0.cos()));
        }
        Icon::RotR => {
            let a1 = 1.8 * PI;
            p.add(Shape::line(arc(12.0, 13.0, 7.0, 0.25 * PI, a1), st));
            head(pt(12.0 + 7.0 * a1.cos(), 13.0 + 7.0 * a1.sin()), (-a1.sin(), a1.cos()));
        }
        Icon::FlipH => {
            line(&[(12.0, 3.0), (12.0, 21.0)]);
            closed(&[(9.0, 6.0), (9.0, 18.0), (3.0, 18.0)]);
            p.add(Shape::convex_polygon(vec![pt(15.0, 6.0), pt(21.0, 18.0), pt(15.0, 18.0)], c, Stroke::NONE));
        }
        Icon::FlipV => {
            line(&[(3.0, 12.0), (21.0, 12.0)]);
            closed(&[(6.0, 9.0), (18.0, 9.0), (18.0, 3.0)]);
            p.add(Shape::convex_polygon(vec![pt(6.0, 15.0), pt(18.0, 15.0), pt(18.0, 21.0)], c, Stroke::NONE));
        }
        Icon::Adjust => {
            for (y, k) in [(6.0, 9.0), (12.0, 16.0), (18.0, 7.0)] {
                line(&[(3.5, y), (20.5, y)]);
                p.circle_filled(pt(k, y), 2.6 * s, c);
            }
        }
        Icon::Resize => {
            rr(3.5, 10.5, 13.5, 20.5, 1.5);
            line(&[(12.0, 12.0), (20.5, 3.5)]);
            line(&[(14.5, 3.5), (20.5, 3.5), (20.5, 9.5)]);
        }
        Icon::Pen => {
            closed(&[(4.0, 20.0), (5.0, 15.5), (16.0, 4.5), (19.5, 8.0), (8.5, 19.0)]);
            line(&[(13.5, 7.0), (17.0, 10.5)]);
        }
        Icon::Text => {
            line(&[(5.0, 7.0), (5.0, 4.5), (19.0, 4.5), (19.0, 7.0)]);
            line(&[(12.0, 4.5), (12.0, 19.5)]);
            line(&[(9.0, 19.5), (15.0, 19.5)]);
        }
        Icon::Magic => {
            line(&[(4.0, 20.0), (14.5, 9.5)]);
            line(&[(17.0, 2.5), (17.0, 8.5)]);
            line(&[(14.0, 5.5), (20.0, 5.5)]);
            line(&[(19.5, 12.0), (19.5, 16.0)]);
            line(&[(17.5, 14.0), (21.5, 14.0)]);
            dot(9.0, 5.0, 1.1);
        }
        Icon::Undo | Icon::Redo => {
            let f = |x: f32| if icon == Icon::Undo { x } else { 24.0 - x };
            let mut pts = vec![pt(f(4.5), 9.0), pt(f(14.0), 9.0)];
            for q in arc(14.0, 14.25, 5.25, -PI / 2.0, PI / 2.0) {
                let lx = (q.x - o.x) / s;
                pts.push(pt(f(lx), (q.y - o.y) / s));
            }
            pts.push(pt(f(8.0), 19.5));
            p.add(Shape::line(pts, st));
            line(&[(f(8.5), 5.0), (f(4.5), 9.0), (f(8.5), 13.0)]);
        }
        Icon::Prev => line(&[(15.0, 5.0), (8.0, 12.0), (15.0, 19.0)]),
        Icon::Next => line(&[(9.0, 5.0), (16.0, 12.0), (9.0, 19.0)]),
        Icon::Trash => {
            line(&[(4.0, 6.5), (20.0, 6.5)]);
            line(&[(9.0, 6.5), (9.5, 3.5), (14.5, 3.5), (15.0, 6.5)]);
            line(&[(6.0, 6.5), (7.0, 20.5), (17.0, 20.5), (18.0, 6.5)]);
            line(&[(10.0, 10.5), (10.0, 16.5)]);
            line(&[(14.0, 10.5), (14.0, 16.5)]);
        }
        Icon::Copy => {
            rr(8.5, 8.5, 20.5, 20.5, 2.0);
            line(&[(15.5, 8.5), (15.5, 3.5), (3.5, 3.5), (3.5, 15.5), (8.5, 15.5)]);
        }
        Icon::Save => {
            line(&[(12.0, 3.0), (12.0, 15.0)]);
            line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            line(&[(4.0, 15.0), (4.0, 20.0), (20.0, 20.0), (20.0, 15.0)]);
        }
        Icon::Fit => {
            line(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            line(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
            line(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]);
            line(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]);
        }
        Icon::Full => {
            line(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            line(&[(4.0, 4.0), (10.0, 10.0)]);
            line(&[(15.0, 20.0), (20.0, 20.0), (20.0, 15.0)]);
            line(&[(20.0, 20.0), (14.0, 14.0)]);
        }
        Icon::Info => {
            p.circle_stroke(pt(12.0, 12.0), 9.0 * s, st);
            line(&[(12.0, 11.0), (12.0, 17.0)]);
            dot(12.0, 7.6, 1.2);
        }
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Strip => {
            rr(3.0, 6.0, 21.0, 18.0, 2.0);
            line(&[(9.0, 6.0), (9.0, 18.0)]);
            line(&[(15.0, 6.0), (15.0, 18.0)]);
        }
        Icon::Menu => {
            dot(5.5, 12.0, 1.7);
            dot(12.0, 12.0, 1.7);
            dot(18.5, 12.0, 1.7);
        }
    }
}
