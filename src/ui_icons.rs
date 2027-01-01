//! Unified minimalist 1.25–1.5 px stroke vector painter icons.
//! Eliminates font-metric asymmetry, smiley chat glyphs, and missing-glyph tofu (`□`).
use crate::ui_chrome::GlyphTransform;
use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, epaint::PathShape, vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Canonical glyph code reserved for FocusView's 4-point AI Sparkle icon.
pub const SPARKLE_GLYPH: &str = "\u{f001}";
/// Canonical glyph code reserved for FocusView's approval Shield icon.
pub const SHIELD_GLYPH: &str = "\u{f002}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Sparkle,
    Shield,
    Folder,
    DropImport,
    StarOutline,
    StarFilled,
    RotateCw,
    FlipHorizontal,
    EditPen,
    Fullscreen,
    MoreHorizontal,
    Sort,
    Filmstrip,
    Info,
    Link,
    Wipe,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Refresh,
    Close,
    Plus,
    Send,
    ChevronDown,
    ChevronRight,
    Check,
    Settings,
    Providers,
    Components,
    Keyboard,
    Copy,
    RevealFolder,
    ExternalOpen,
    Print,
    Display,
    Canvas,
    Compare,
    Histogram,
    Eyedropper,
    Sliders,
    Save,
    Rename,
    Trash,
    Search,
    Play,
    Pause,
    StepBack,
    StepForward,
    Volume,
    Mute,
    Undo,
    Redo,
    Crop,
    Filters,
    Pen,
    Pencil,
    Highlighter,
    Line,
    Arrow,
    Eraser,
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    Subtitles,
    Pip,
    ExitFullscreen,
    Repeat,
    RepeatOne,
    Shuffle,
    QueueList,
    Bookmark,
    Snapshot,
    StageFile,
    StageFolder,
    Cutout,
    AnnotateBrush,
    AnnotateBox,
    AnnotateArrow,
}

impl Icon {
    pub fn from_glyph(glyph: &str) -> Option<Self> {
        match glyph {
            SPARKLE_GLYPH | "\u{e8bd}" => Some(Self::Sparkle),
            SHIELD_GLYPH => Some(Self::Shield),
            "\u{e8b7}" => Some(Self::Folder),
            "\u{e8b5}" => Some(Self::DropImport),
            "\u{e734}" | "☆" => Some(Self::StarOutline),
            "\u{e735}" | "★" => Some(Self::StarFilled),
            "\u{e7ad}" => Some(Self::RotateCw),
            "\u{e8ab}" => Some(Self::FlipHorizontal),
            "\u{e70f}" => Some(Self::EditPen),
            "\u{e740}" => Some(Self::Fullscreen),
            "\u{e712}" => Some(Self::MoreHorizontal),
            "\u{e8cb}" => Some(Self::Sort),
            "\u{e8b9}" => Some(Self::Filmstrip),
            "\u{e946}" => Some(Self::Info),
            "\u{e71b}" => Some(Self::Link),
            "\u{e89a}" => Some(Self::Wipe),
            "\u{e72b}" => Some(Self::ArrowLeft),
            "\u{e72a}" => Some(Self::ArrowRight),
            "\u{e74a}" => Some(Self::ArrowUp),
            "\u{e74b}" => Some(Self::ArrowDown),
            "\u{e72c}" => Some(Self::Refresh),
            "\u{e711}" | "\u{e8bb}" => Some(Self::Close),
            "\u{e710}" => Some(Self::Plus),
            "\u{e724}" => Some(Self::Send),
            "\u{e70d}" => Some(Self::ChevronDown),
            "\u{e76c}" => Some(Self::ChevronRight),
            "\u{e73e}" => Some(Self::Check),
            "\u{e713}" => Some(Self::Settings),
            "\u{e950}" => Some(Self::Providers),
            "\u{e74c}" => Some(Self::Components),
            "\u{e765}" => Some(Self::Keyboard),
            "\u{e8c8}" => Some(Self::Copy),
            "\u{e8da}" => Some(Self::RevealFolder),
            "\u{e8a7}" | "\u{e8e5}" => Some(Self::ExternalOpen),
            "\u{e749}" => Some(Self::Print),
            "\u{e771}" => Some(Self::Display),
            "\u{e81e}" => Some(Self::Canvas),
            "\u{e8a9}" => Some(Self::Compare),
            "\u{e9d9}" => Some(Self::Histogram),
            "\u{e7e6}" => Some(Self::Eyedropper),
            "\u{e9e9}" => Some(Self::Sliders),
            "\u{e74e}" => Some(Self::Save),
            "\u{e8ac}" => Some(Self::Rename),
            "\u{e74d}" => Some(Self::Trash),
            "\u{e721}" => Some(Self::Search),
            "\u{e768}" => Some(Self::Play),
            "\u{e769}" => Some(Self::Pause),
            "\u{e892}" => Some(Self::StepBack),
            "\u{e893}" => Some(Self::StepForward),
            "\u{e767}" => Some(Self::Volume),
            "\u{e74f}" => Some(Self::Mute),
            "\u{e7a7}" => Some(Self::Undo),
            "\u{e7a6}" => Some(Self::Redo),
            "\u{e7a8}" => Some(Self::Crop),
            "\u{e790}" => Some(Self::Filters),
            "\u{e75c}" => Some(Self::Eraser),
            "\u{e921}" => Some(Self::WindowMinimize),
            "\u{e922}" => Some(Self::WindowMaximize),
            "\u{e923}" => Some(Self::WindowRestore),
            "\u{ed1e}" => Some(Self::Subtitles),
            "\u{e944}" => Some(Self::Pip),
            "\u{e73f}" => Some(Self::ExitFullscreen),
            "\u{e8ee}" => Some(Self::Repeat),
            "\u{e8ed}" => Some(Self::RepeatOne),
            "\u{e8b1}" => Some(Self::Shuffle),
            "\u{e90b}" => Some(Self::QueueList),
            "\u{e8a4}" => Some(Self::Bookmark),
            "\u{e722}" => Some(Self::Snapshot),
            "\u{e8b3}" => Some(Self::Cutout),
            _ => None,
        }
    }
}

struct Canvas<'a> {
    painter: &'a Painter,
    center: Pos2,
    radius: f32,
    stroke: Stroke,
    transform: GlyphTransform,
}

impl<'a> Canvas<'a> {
    fn new(
        painter: &'a Painter,
        rect: Rect,
        size: f32,
        stroke_width: f32,
        color: Color32,
        transform: GlyphTransform,
    ) -> Self {
        Self {
            painter,
            center: rect.center(),
            radius: size * 0.5,
            stroke: Stroke::new(stroke_width, color),
            transform,
        }
    }

    /// Maps normalized coordinates `[-1.0, 1.0]` into screen space.
    fn pt(&self, x: f32, y: f32) -> Pos2 {
        let (tx, ty) = match self.transform {
            GlyphTransform::Identity => (x, y),
            GlyphTransform::MirrorX => (-x, y),
            GlyphTransform::QuarterTurn => (-y, x),
        };
        self.center + vec2(tx * self.radius, ty * self.radius)
    }

    fn line(&self, a: (f32, f32), b: (f32, f32)) {
        self.painter
            .line_segment([self.pt(a.0, a.1), self.pt(b.0, b.1)], self.stroke);
    }

    fn open_path(&self, pts: &[(f32, f32)]) {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.painter
            .add(Shape::Path(PathShape::line(mapped, self.stroke)));
    }

    fn closed_path(&self, pts: &[(f32, f32)]) {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.painter
            .add(Shape::Path(PathShape::closed_line(mapped, self.stroke)));
    }

    fn closed_filled(&self, pts: &[(f32, f32)], fill: Color32) {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.painter.add(Shape::Path(PathShape::convex_polygon(
            mapped,
            fill,
            self.stroke,
        )));
    }

    fn arc(&self, cx: f32, cy: f32, r: f32, start_angle: f32, sweep: f32, steps: usize) {
        let steps = steps.max(4);
        let pts: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let t = i as f32 / steps as f32;
                let a = start_angle + sweep * t;
                self.pt(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        self.painter
            .add(Shape::Path(PathShape::line(pts, self.stroke)));
    }

    fn dot(&self, x: f32, y: f32, pixel_radius: f32) {
        self.painter
            .circle_filled(self.pt(x, y), pixel_radius, self.stroke.color);
    }
}

pub fn paint_glyph(
    painter: &Painter,
    rect: Rect,
    size: f32,
    glyph: &str,
    color: Color32,
    transform: GlyphTransform,
) -> bool {
    if let Some(icon) = Icon::from_glyph(glyph) {
        paint_transformed(painter, rect, size, icon, color, transform);
        true
    } else {
        false
    }
}

pub fn paint(painter: &Painter, rect: Rect, size: f32, icon: Icon, color: Color32) {
    paint_transformed(painter, rect, size, icon, color, GlyphTransform::Identity);
}

pub fn paint_with_stroke(
    painter: &Painter,
    rect: Rect,
    size: f32,
    stroke_width: f32,
    icon: Icon,
    color: Color32,
    transform: GlyphTransform,
) {
    let c = Canvas::new(painter, rect, size, stroke_width, color, transform);
    draw_icon(&c, icon);
}

pub fn paint_transformed(
    painter: &Painter,
    rect: Rect,
    size: f32,
    icon: Icon,
    color: Color32,
    transform: GlyphTransform,
) {
    let stroke_width = if size >= 22.0 {
        1.5
    } else if size <= 11.0 {
        1.25
    } else {
        1.35
    };
    paint_with_stroke(painter, rect, size, stroke_width, icon, color, transform);
}

fn draw_icon(c: &Canvas<'_>, icon: Icon) {
    let color = c.stroke.color;
    match icon {
        Icon::Sparkle => {
            // Minimalist 4-point concave sparkle matching adjacent 1.35 px navbar strokes.
            let tips = [(0.0, -0.92), (0.92, 0.0), (0.0, 0.92), (-0.92, 0.0)];
            let waist = 0.22;
            let controls = [
                (waist, -waist),
                (waist, waist),
                (-waist, waist),
                (-waist, -waist),
            ];
            let mut pts = Vec::with_capacity(32);
            for i in 0..4 {
                let p0 = tips[i];
                let ctrl = controls[i];
                let p2 = tips[(i + 1) % 4];
                for step in 0..8 {
                    let t = step as f32 / 8.0;
                    let u = 1.0 - t;
                    let x = u * u * p0.0 + 2.0 * u * t * ctrl.0 + t * t * p2.0;
                    let y = u * u * p0.1 + 2.0 * u * t * ctrl.1 + t * t * p2.1;
                    pts.push((x, y));
                }
            }
            c.closed_path(&pts);
        }
        Icon::Shield => {
            // Crisp industrial geometric shield outline.
            let mut pts = vec![(0.0, -0.88), (0.72, -0.64), (0.72, -0.04)];
            for step in 1..=6 {
                let t = step as f32 / 6.0;
                let u = 1.0 - t;
                let x = u * u * 0.72 + 2.0 * u * t * 0.56;
                let y = u * u * (-0.04) + 2.0 * u * t * 0.58 + t * t * 0.90;
                pts.push((x, y));
            }
            for step in 1..=6 {
                let t = step as f32 / 6.0;
                let u = 1.0 - t;
                let x = 2.0 * u * t * (-0.56) + t * t * (-0.72);
                let y = u * u * 0.90 + 2.0 * u * t * 0.58 + t * t * (-0.04);
                pts.push((x, y));
            }
            pts.push((-0.72, -0.64));
            c.closed_path(&pts);
        }
        Icon::Folder => {
            // Minimalist 1.3 px folder with clean top-left tab — zero tofu.
            c.closed_path(&[
                (-0.86, -0.58),
                (-0.22, -0.58),
                (-0.04, -0.34),
                (0.86, -0.34),
                (0.86, 0.68),
                (-0.86, 0.68),
            ]);
        }
        Icon::DropImport => {
            // Minimalist tray + centered downward import arrow for Welcome card.
            c.open_path(&[(-0.78, 0.24), (-0.78, 0.74), (0.78, 0.74), (0.78, 0.24)]);
            c.line((0.0, -0.76), (0.0, 0.30));
            c.open_path(&[(-0.38, -0.06), (0.0, 0.32), (0.38, -0.06)]);
        }
        Icon::StarOutline | Icon::StarFilled => {
            let mut ring = Vec::with_capacity(10);
            for i in 0..10 {
                let angle = -FRAC_PI_2 + (i as f32) * (PI / 5.0);
                let r = if i % 2 == 0 { 0.88 } else { 0.38 };
                ring.push((r * angle.cos(), r * angle.sin()));
            }
            if icon == Icon::StarFilled {
                // Concave 5-point star filled cleanly via triangle fan around origin.
                let mut mesh = Mesh::default();
                let center_idx = mesh.vertices.len() as u32;
                mesh.colored_vertex(c.pt(0.0, 0.0), color);
                for &(x, y) in &ring {
                    mesh.colored_vertex(c.pt(x, y), color);
                }
                for i in 0..10u32 {
                    let a = center_idx + 1 + i;
                    let b = center_idx + 1 + ((i + 1) % 10);
                    mesh.add_triangle(center_idx, a, b);
                }
                c.painter.add(Shape::mesh(mesh));
            }
            c.closed_path(&ring);
        }
        Icon::RotateCw => {
            let cy = 0.04_f32;
            let r = 0.68_f32;
            let start = 0.34 * PI;
            let sweep = 1.44 * PI;
            let end = start + sweep;
            c.arc(0.0, cy, r, start, sweep, 20);
            let ex = r * end.cos();
            let ey = cy + r * end.sin();
            // Unit tangent along clockwise (+angle) arc at exact endpoint.
            let tx = -end.sin();
            let ty = end.cos();
            let nx = -ty;
            let ny = tx;
            let back = 0.38_f32;
            let wing = 0.28_f32;
            c.open_path(&[
                (ex - tx * back + nx * wing, ey - ty * back + ny * wing),
                (ex, ey),
                (ex - tx * back - nx * wing, ey - ty * back - ny * wing),
            ]);
        }
        Icon::FlipHorizontal => {
            c.line((0.0, -0.82), (0.0, 0.82));
            c.closed_path(&[(-0.26, -0.52), (-0.84, 0.0), (-0.26, 0.52)]);
            c.closed_path(&[(0.26, -0.52), (0.84, 0.0), (0.26, 0.52)]);
        }
        Icon::EditPen => {
            c.closed_path(&[
                (-0.76, 0.76),
                (-0.62, 0.22),
                (0.42, -0.82),
                (0.82, -0.42),
                (-0.22, 0.62),
            ]);
            c.line((0.22, -0.62), (0.62, -0.22));
        }
        Icon::Fullscreen => {
            c.open_path(&[(-0.78, -0.32), (-0.78, -0.78), (-0.32, -0.78)]);
            c.open_path(&[(0.32, -0.78), (0.78, -0.78), (0.78, -0.32)]);
            c.open_path(&[(0.78, 0.32), (0.78, 0.78), (0.32, 0.78)]);
            c.open_path(&[(-0.32, 0.78), (-0.78, 0.78), (-0.78, 0.32)]);
        }
        Icon::MoreHorizontal => {
            let dot_r = (c.radius * 0.19).clamp(1.2, 1.8);
            c.dot(-0.62, 0.0, dot_r);
            c.dot(0.0, 0.0, dot_r);
            c.dot(0.62, 0.0, dot_r);
        }
        Icon::Sort => {
            c.line((-0.38, -0.72), (-0.38, 0.72));
            c.open_path(&[(-0.68, -0.40), (-0.38, -0.72), (-0.08, -0.40)]);
            c.line((0.38, -0.72), (0.38, 0.72));
            c.open_path(&[(0.08, 0.40), (0.38, 0.72), (0.68, 0.40)]);
        }
        Icon::Filmstrip => {
            // Main stage frame on top + 3 crisp thumbnail tiles underneath.
            c.closed_path(&[(-0.82, -0.74), (0.82, -0.74), (0.82, 0.14), (-0.82, 0.14)]);
            c.closed_path(&[(-0.82, 0.34), (-0.34, 0.34), (-0.34, 0.76), (-0.82, 0.76)]);
            c.closed_path(&[(-0.24, 0.34), (0.24, 0.34), (0.24, 0.76), (-0.24, 0.76)]);
            c.closed_path(&[(0.34, 0.34), (0.82, 0.34), (0.82, 0.76), (0.34, 0.76)]);
        }
        Icon::Info => {
            c.painter.circle_stroke(c.center, c.radius * 0.84, c.stroke);
            c.line((0.0, -0.06), (0.0, 0.46));
            c.dot(0.0, -0.42, (c.radius * 0.13).max(1.0));
        }
        Icon::Link => {
            c.arc(-0.34, 0.0, 0.42, 0.5 * PI, PI, 10);
            c.line((-0.34, -0.42), (-0.08, -0.42));
            c.line((-0.34, 0.42), (-0.08, 0.42));
            c.arc(0.34, 0.0, 0.42, -0.5 * PI, PI, 10);
            c.line((0.08, -0.42), (0.34, -0.42));
            c.line((0.08, 0.42), (0.34, 0.42));
            c.line((-0.26, 0.0), (0.26, 0.0));
        }
        Icon::Wipe => {
            c.closed_path(&[(-0.78, -0.68), (0.78, -0.68), (0.78, 0.68), (-0.78, 0.68)]);
            c.line((0.0, -0.84), (0.0, 0.84));
        }
        Icon::ArrowLeft => {
            c.line((0.76, 0.0), (-0.72, 0.0));
            c.open_path(&[(-0.20, -0.52), (-0.74, 0.0), (-0.20, 0.52)]);
        }
        Icon::ArrowRight => {
            c.line((-0.76, 0.0), (0.72, 0.0));
            c.open_path(&[(0.20, -0.52), (0.74, 0.0), (0.20, 0.52)]);
        }
        Icon::ArrowUp => {
            c.line((0.0, 0.76), (0.0, -0.72));
            c.open_path(&[(-0.52, -0.20), (0.0, -0.74), (0.52, -0.20)]);
        }
        Icon::ArrowDown => {
            c.line((0.0, -0.76), (0.0, 0.72));
            c.open_path(&[(-0.52, 0.20), (0.0, 0.74), (0.52, 0.20)]);
        }
        Icon::Refresh => {
            c.arc(0.0, 0.0, 0.72, 0.22 * PI, 1.52 * PI, 18);
            c.open_path(&[(0.34, -0.78), (0.74, -0.44), (0.28, -0.28)]);
        }
        Icon::Close => {
            c.line((-0.58, -0.58), (0.58, 0.58));
            c.line((0.58, -0.58), (-0.58, 0.58));
        }
        Icon::Plus => {
            c.line((-0.68, 0.0), (0.68, 0.0));
            c.line((0.0, -0.68), (0.0, 0.68));
        }
        Icon::Send => {
            c.line((0.0, 0.72), (0.0, -0.68));
            c.open_path(&[(-0.52, -0.18), (0.0, -0.70), (0.52, -0.18)]);
        }
        Icon::ChevronDown => {
            c.open_path(&[(-0.56, -0.24), (0.0, 0.32), (0.56, -0.24)]);
        }
        Icon::ChevronRight => {
            c.open_path(&[(-0.24, -0.56), (0.32, 0.0), (-0.24, 0.56)]);
        }
        Icon::Check => {
            c.open_path(&[(-0.68, 0.04), (-0.18, 0.54), (0.72, -0.46)]);
        }
        Icon::Settings | Icon::Sliders => {
            // Precision Leica/Resolve horizontal tuning rails.
            c.line((-0.80, -0.44), (0.80, -0.44));
            c.line((-0.80, 0.44), (0.80, 0.44));
            c.line((0.26, -0.68), (0.26, -0.20));
            c.line((-0.26, 0.20), (-0.26, 0.68));
        }
        Icon::Providers => {
            // Minimalist AI node cluster / sparkle.
            draw_icon(c, Icon::Sparkle);
        }
        Icon::Components => {
            for (x0, y0) in [(-0.78, -0.78), (0.14, -0.78), (-0.78, 0.14), (0.14, 0.14)] {
                let (x1, y1) = (x0 + 0.64, y0 + 0.64);
                c.closed_path(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
            }
        }
        Icon::Keyboard => {
            c.closed_path(&[(-0.86, -0.54), (0.86, -0.54), (0.86, 0.54), (-0.86, 0.54)]);
            for x in [-0.46, 0.0, 0.46] {
                c.dot(x, -0.14, 1.0);
            }
            c.line((-0.42, 0.22), (0.42, 0.22));
        }
        Icon::Copy => {
            c.closed_path(&[(-0.32, -0.32), (0.78, -0.32), (0.78, 0.78), (-0.32, 0.78)]);
            c.open_path(&[
                (-0.32, 0.36),
                (-0.78, 0.36),
                (-0.78, -0.78),
                (0.36, -0.78),
                (0.36, -0.32),
            ]);
        }
        Icon::RevealFolder => {
            draw_icon(c, Icon::Folder);
            c.line((-0.14, 0.16), (0.38, 0.16));
            c.open_path(&[(0.16, -0.04), (0.38, 0.16), (0.16, 0.36)]);
        }
        Icon::ExternalOpen => {
            c.open_path(&[
                (0.12, -0.74),
                (-0.76, -0.74),
                (-0.76, 0.76),
                (0.74, 0.76),
                (0.74, -0.12),
            ]);
            c.line((-0.08, 0.08), (0.78, -0.78));
            c.open_path(&[(0.26, -0.78), (0.78, -0.78), (0.78, -0.26)]);
        }
        Icon::Print => {
            c.open_path(&[(-0.50, -0.32), (-0.50, -0.76), (0.50, -0.76), (0.50, -0.32)]);
            c.open_path(&[
                (-0.50, 0.38),
                (-0.82, 0.38),
                (-0.82, -0.32),
                (0.82, -0.32),
                (0.82, 0.38),
                (0.50, 0.38),
            ]);
            c.closed_path(&[(-0.50, 0.12), (0.50, 0.12), (0.50, 0.78), (-0.50, 0.78)]);
        }
        Icon::Display => {
            c.closed_path(&[(-0.84, -0.68), (0.84, -0.68), (0.84, 0.38), (-0.84, 0.38)]);
            c.line((0.0, 0.38), (0.0, 0.74));
            c.line((-0.42, 0.74), (0.42, 0.74));
        }
        Icon::Canvas => {
            c.closed_path(&[(-0.76, -0.76), (0.76, -0.76), (0.76, 0.76), (-0.76, 0.76)]);
            c.line((-0.76, 0.76), (0.76, -0.76));
        }
        Icon::Compare => {
            c.closed_path(&[(-0.82, -0.68), (0.82, -0.68), (0.82, 0.68), (-0.82, 0.68)]);
            c.line((0.0, -0.68), (0.0, 0.68));
        }
        Icon::Histogram => {
            c.line((-0.82, 0.72), (0.82, 0.72));
            c.line((-0.52, 0.72), (-0.52, 0.12));
            c.line((-0.16, 0.72), (-0.16, -0.58));
            c.line((0.20, 0.72), (0.20, -0.22));
            c.line((0.56, 0.72), (0.56, 0.28));
        }
        Icon::Eyedropper => {
            c.closed_path(&[
                (-0.76, 0.76),
                (-0.56, 0.26),
                (0.18, -0.48),
                (0.48, -0.18),
                (-0.26, 0.56),
            ]);
            c.line((0.06, -0.62), (0.62, -0.06));
            c.line((0.34, -0.34), (0.74, -0.74));
        }
        Icon::Save => {
            c.closed_path(&[
                (-0.76, -0.76),
                (0.46, -0.76),
                (0.76, -0.46),
                (0.76, 0.76),
                (-0.76, 0.76),
            ]);
            c.closed_path(&[(-0.42, -0.76), (0.34, -0.76), (0.34, -0.24), (-0.42, -0.24)]);
            c.closed_path(&[(-0.46, 0.18), (0.46, 0.18), (0.46, 0.76), (-0.46, 0.76)]);
        }
        Icon::Rename => {
            c.line((0.0, -0.76), (0.0, 0.76));
            c.line((-0.36, -0.76), (0.36, -0.76));
            c.line((-0.36, 0.76), (0.36, 0.76));
            c.open_path(&[(-0.42, -0.36), (-0.78, -0.36), (-0.78, 0.36), (-0.42, 0.36)]);
            c.open_path(&[(0.42, -0.36), (0.78, -0.36), (0.78, 0.36), (0.42, 0.36)]);
        }
        Icon::Trash => {
            c.line((-0.78, -0.48), (0.78, -0.48));
            c.open_path(&[(-0.28, -0.48), (-0.28, -0.76), (0.28, -0.76), (0.28, -0.48)]);
            c.open_path(&[(-0.56, -0.48), (-0.48, 0.76), (0.48, 0.76), (0.56, -0.48)]);
            c.line((-0.16, -0.14), (-0.16, 0.44));
            c.line((0.16, -0.14), (0.16, 0.44));
        }
        Icon::Search => {
            c.arc(-0.14, -0.14, 0.56, 0.0, TAU, 18);
            c.line((0.26, 0.26), (0.78, 0.78));
        }
        Icon::Play => {
            c.closed_filled(&[(-0.52, -0.68), (0.68, 0.0), (-0.52, 0.68)], color);
        }
        Icon::Pause => {
            c.line((-0.36, -0.66), (-0.36, 0.66));
            c.line((0.36, -0.66), (0.36, 0.66));
        }
        Icon::StepBack => {
            c.line((-0.62, -0.62), (-0.62, 0.62));
            c.closed_path(&[(0.58, -0.60), (-0.34, 0.0), (0.58, 0.60)]);
        }
        Icon::StepForward => {
            c.line((0.62, -0.62), (0.62, 0.62));
            c.closed_path(&[(-0.58, -0.60), (0.34, 0.0), (-0.58, 0.60)]);
        }
        Icon::Volume => {
            c.closed_path(&[
                (-0.78, -0.28),
                (-0.38, -0.28),
                (0.08, -0.68),
                (0.08, 0.68),
                (-0.38, 0.28),
                (-0.78, 0.28),
            ]);
            c.arc(0.14, 0.0, 0.44, -0.32 * PI, 0.64 * PI, 8);
            c.arc(0.14, 0.0, 0.72, -0.32 * PI, 0.64 * PI, 10);
        }
        Icon::Mute => {
            c.closed_path(&[
                (-0.78, -0.28),
                (-0.38, -0.28),
                (0.08, -0.68),
                (0.08, 0.68),
                (-0.38, 0.28),
                (-0.78, 0.28),
            ]);
            c.line((0.34, -0.28), (0.80, 0.28));
            c.line((0.80, -0.28), (0.34, 0.28));
        }
        Icon::Undo => {
            c.line((-0.66, -0.26), (0.24, -0.26));
            c.arc(0.24, 0.18, 0.44, -FRAC_PI_2, PI, 12);
            c.line((0.24, 0.62), (-0.34, 0.62));
            c.open_path(&[(-0.26, -0.62), (-0.68, -0.26), (-0.26, 0.10)]);
        }
        Icon::Redo => {
            c.line((0.66, -0.26), (-0.24, -0.26));
            c.arc(-0.24, 0.18, 0.44, -FRAC_PI_2, -PI, 12);
            c.line((-0.24, 0.62), (0.34, 0.62));
            c.open_path(&[(0.26, -0.62), (0.68, -0.26), (0.26, 0.10)]);
        }
        Icon::Crop => {
            c.open_path(&[(-0.46, -0.84), (-0.46, 0.46), (0.84, 0.46)]);
            c.open_path(&[(-0.84, -0.46), (0.46, -0.46), (0.46, 0.84)]);
        }
        Icon::Filters => {
            c.arc(0.0, -0.28, 0.43, 0.0, TAU, 18);
            c.arc(-0.27, 0.24, 0.43, 0.0, TAU, 18);
            c.arc(0.27, 0.24, 0.43, 0.0, TAU, 18);
        }
        Icon::Pen => {
            c.closed_path(&[
                (-0.78, 0.78),
                (-0.50, -0.06),
                (0.20, -0.48),
                (0.48, -0.20),
                (0.06, 0.50),
            ]);
            c.closed_path(&[(0.20, -0.48), (0.50, -0.78), (0.78, -0.50), (0.48, -0.20)]);
            c.line((-0.78, 0.78), (-0.18, 0.18));
            c.dot(-0.15, 0.15, (c.radius * 0.13).clamp(0.9, 1.4));
        }
        Icon::Pencil => {
            c.closed_path(&[
                (-0.78, 0.78),
                (-0.64, 0.26),
                (0.40, -0.78),
                (0.78, -0.40),
                (-0.26, 0.64),
            ]);
            c.line((-0.64, 0.26), (-0.26, 0.64));
            c.line((0.20, -0.58), (0.58, -0.20));
        }
        Icon::Highlighter => {
            c.closed_path(&[(-0.50, 0.14), (0.26, -0.62), (0.70, -0.18), (-0.06, 0.58)]);
            c.open_path(&[(-0.50, 0.14), (-0.76, 0.52), (-0.34, 0.58), (-0.06, 0.58)]);
            c.line((-0.78, 0.78), (0.58, 0.78));
        }
        Icon::Line => {
            c.line((-0.66, 0.66), (0.66, -0.66));
            let r = (c.radius * 0.16).clamp(1.1, 1.6);
            c.dot(-0.66, 0.66, r);
            c.dot(0.66, -0.66, r);
        }
        Icon::Arrow => {
            c.line((-0.70, 0.70), (0.68, -0.68));
            c.open_path(&[(0.08, -0.68), (0.68, -0.68), (0.68, -0.08)]);
        }
        Icon::Eraser => {
            c.closed_path(&[
                (-0.78, 0.20),
                (-0.04, -0.54),
                (0.56, 0.06),
                (-0.18, 0.80),
                (-0.54, 0.80),
            ]);
            c.line((-0.44, -0.14), (0.16, 0.46));
            c.line((-0.18, 0.80), (0.78, 0.80));
        }
        Icon::WindowMinimize => {
            c.line((-0.62, 0.0), (0.62, 0.0));
        }
        Icon::WindowMaximize => {
            c.closed_path(&[(-0.58, -0.58), (0.58, -0.58), (0.58, 0.58), (-0.58, 0.58)]);
        }
        Icon::WindowRestore => {
            c.closed_path(&[(-0.68, -0.30), (0.30, -0.30), (0.30, 0.68), (-0.68, 0.68)]);
            c.open_path(&[
                (-0.30, -0.30),
                (-0.30, -0.68),
                (0.68, -0.68),
                (0.68, 0.30),
                (0.30, 0.30),
            ]);
        }
        Icon::Subtitles => {
            // Minimalist Closed Captions (CC) cinema frame with dual geometric C arcs.
            c.closed_path(&[(-0.88, -0.58), (0.88, -0.58), (0.88, 0.58), (-0.88, 0.58)]);
            c.arc(-0.32, 0.0, 0.25, 0.28 * PI, 1.44 * PI, 10);
            c.arc(0.34, 0.0, 0.25, 0.28 * PI, 1.44 * PI, 10);
        }
        Icon::Pip => {
            // Outer display frame + bottom-right floating inset window.
            c.closed_path(&[(-0.86, -0.64), (0.86, -0.64), (0.86, 0.64), (-0.86, 0.64)]);
            c.closed_filled(
                &[(0.06, -0.02), (0.68, -0.02), (0.68, 0.46), (0.06, 0.46)],
                color,
            );
        }
        Icon::ExitFullscreen => {
            c.open_path(&[(-0.82, -0.34), (-0.34, -0.34), (-0.34, -0.82)]);
            c.open_path(&[(0.34, -0.82), (0.34, -0.34), (0.82, -0.34)]);
            c.open_path(&[(0.82, 0.34), (0.34, 0.34), (0.34, 0.82)]);
            c.open_path(&[(-0.34, 0.82), (-0.34, 0.34), (-0.82, 0.34)]);
        }
        Icon::Repeat | Icon::RepeatOne => {
            c.open_path(&[(-0.72, -0.10), (-0.72, -0.44), (0.64, -0.44)]);
            c.open_path(&[(0.36, -0.70), (0.68, -0.44), (0.36, -0.18)]);
            c.open_path(&[(0.72, 0.10), (0.72, 0.44), (-0.64, 0.44)]);
            c.open_path(&[(-0.36, 0.18), (-0.68, 0.44), (-0.36, 0.70)]);
            if icon == Icon::RepeatOne {
                c.line((0.02, -0.20), (0.02, 0.22));
                c.line((-0.10, -0.10), (0.02, -0.20));
            }
        }
        Icon::Shuffle => {
            c.open_path(&[(-0.80, -0.44), (-0.28, -0.44), (0.28, 0.44), (0.74, 0.44)]);
            c.open_path(&[(-0.80, 0.44), (-0.28, 0.44), (0.28, -0.44), (0.74, -0.44)]);
            c.open_path(&[(0.48, -0.68), (0.76, -0.44), (0.48, -0.20)]);
            c.open_path(&[(0.48, 0.20), (0.76, 0.44), (0.48, 0.68)]);
        }
        Icon::QueueList => {
            c.closed_filled(&[(-0.82, -0.62), (-0.42, -0.42), (-0.82, -0.22)], color);
            c.line((-0.18, -0.42), (0.82, -0.42));
            c.line((-0.82, 0.08), (0.82, 0.08));
            c.line((-0.82, 0.56), (0.82, 0.56));
        }
        Icon::Bookmark => {
            c.closed_path(&[
                (-0.56, -0.78),
                (0.56, -0.78),
                (0.56, 0.78),
                (0.0, 0.34),
                (-0.56, 0.78),
            ]);
        }
        Icon::Snapshot => {
            c.closed_path(&[
                (-0.84, -0.42),
                (-0.42, -0.42),
                (-0.26, -0.66),
                (0.26, -0.66),
                (0.42, -0.42),
                (0.84, -0.42),
                (0.84, 0.66),
                (-0.84, 0.66),
            ]);
            c.arc(0.0, 0.12, 0.34, 0.0, TAU, 16);
        }
        Icon::StageFile => {
            // Single image frame with subtle horizon mountain ridge and sun dot.
            c.closed_path(&[(-0.78, -0.66), (0.78, -0.66), (0.78, 0.66), (-0.78, 0.66)]);
            c.open_path(&[
                (-0.74, 0.44),
                (-0.22, -0.06),
                (0.14, 0.28),
                (0.44, 0.02),
                (0.74, 0.36),
            ]);
            c.dot(0.38, -0.32, (c.radius * 0.14).clamp(1.1, 1.8));
        }
        Icon::StageFolder => {
            // 2x2 contact sheet / gallery grid.
            c.closed_path(&[
                (-0.78, -0.78),
                (-0.12, -0.78),
                (-0.12, -0.12),
                (-0.78, -0.12),
            ]);
            c.closed_path(&[(0.12, -0.78), (0.78, -0.78), (0.78, -0.12), (0.12, -0.12)]);
            c.closed_path(&[(-0.78, 0.12), (-0.12, 0.12), (-0.12, 0.78), (-0.78, 0.78)]);
            c.closed_path(&[(0.12, 0.12), (0.78, 0.12), (0.78, 0.78), (0.12, 0.78)]);
        }
        Icon::Cutout => {
            // Foreground frame lifted over subtle background corner marks (remove background).
            c.closed_path(&[(-0.56, -0.56), (0.56, -0.56), (0.56, 0.56), (-0.56, 0.56)]);
            c.open_path(&[(-0.82, -0.34), (-0.82, -0.82), (-0.34, -0.82)]);
            c.open_path(&[(0.34, 0.82), (0.82, 0.82), (0.82, 0.34)]);
        }
        Icon::AnnotateBrush => {
            // Freehand curved highlight stroke.
            c.open_path(&[(-0.74, 0.56), (-0.34, -0.34), (0.14, 0.24), (0.68, -0.54)]);
            c.dot(-0.74, 0.56, (c.radius * 0.14).clamp(1.0, 1.8));
        }
        Icon::AnnotateBox => {
            // Cornered focus rectangle for region selection.
            c.open_path(&[(-0.76, -0.26), (-0.76, -0.76), (-0.26, -0.76)]);
            c.open_path(&[(0.26, -0.76), (0.76, -0.76), (0.76, -0.26)]);
            c.open_path(&[(0.76, 0.26), (0.76, 0.76), (0.26, 0.76)]);
            c.open_path(&[(-0.26, 0.76), (-0.76, 0.76), (-0.76, 0.26)]);
        }
        Icon::AnnotateArrow => {
            // Diagonal callout arrow pointing upper-right.
            c.line((-0.66, 0.66), (0.64, -0.64));
            c.open_path(&[(0.06, -0.64), (0.64, -0.64), (0.64, -0.06)]);
        }
    }
}
