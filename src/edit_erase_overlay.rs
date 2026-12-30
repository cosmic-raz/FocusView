//! Draw each erase stroke as a single translucent, round-joined shape.
use eframe::egui::{self, Color32, Pos2, Rect};
use focusview_matte::erase::Stroke;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Transform};

const MAX_PIXELS: f32 = 1_048_576.;

#[derive(Default)]
pub(super) struct Overlay {
    texture: Option<egui::TextureHandle>,
    geometry: Option<(Rect, Rect, f32)>,
}

impl Overlay {
    pub(super) fn invalidate(&mut self) {
        self.geometry = None;
    }

    pub(super) fn show<'a>(
        &mut self,
        ui: &egui::Ui,
        image: Rect,
        visible: Rect,
        strokes: impl Iterator<Item = &'a Stroke>,
    ) {
        let scale = ui.ctx().pixels_per_point();
        let pixels = (visible.size() * scale).ceil();
        if !pixels.x.is_finite() || !pixels.y.is_finite() || pixels.min_elem() < 1. {
            return;
        }
        let geometry = (image, visible, scale);
        if self.geometry != Some(geometry) {
            self.geometry = Some(geometry);
            let edge = ui.input(|i| i.max_texture_side).min(4096) as f32;
            let reduction = (MAX_PIXELS / (pixels.x * pixels.y))
                .sqrt()
                .min(edge / pixels.max_elem())
                .min(1.);
            let width = (pixels.x * reduction).floor().max(1.) as u32;
            let height = (pixels.y * reduction).floor().max(1.) as u32;
            if let Some(pixels) = rasterize(image, visible, [width, height], strokes) {
                match &mut self.texture {
                    Some(texture) => texture.set(pixels, egui::TextureOptions::LINEAR),
                    None => {
                        self.texture = Some(ui.ctx().load_texture(
                            "local-erase-mask",
                            pixels,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
            } else {
                self.texture = None;
            }
        }
        if let Some(texture) = &self.texture {
            ui.painter().with_clip_rect(visible).image(
                texture.id(),
                visible,
                Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
        }
    }
}

fn rasterize<'a>(
    image: Rect,
    visible: Rect,
    [width, height]: [u32; 2],
    strokes: impl Iterator<Item = &'a Stroke>,
) -> Option<egui::ColorImage> {
    let mut strokes = strokes.peekable();
    strokes.peek()?;
    let mut pixmap = Pixmap::new(width, height)?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(217, 107, 39, 89);
    let transform = Transform::from_scale(
        width as f32 / visible.width(),
        height as f32 / visible.height(),
    );
    for stroke in strokes {
        let radius = (stroke.radius * image.size().min_elem()).max(1.);
        let mut points = stroke.points.iter().map(|p| {
            image.min - visible.min + egui::vec2(p.x * image.width(), p.y * image.height())
        });
        let Some(start) = points.next() else { continue };
        let mut path = PathBuilder::new();
        path.move_to(start.x, start.y);
        let mut last = start;
        for point in points {
            if point != last {
                path.line_to(point.x, point.y);
                last = point;
            }
        }
        if let Some(path) = path.finish() {
            let style = tiny_skia::Stroke {
                width: radius * 2.,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pixmap.stroke_path(&path, &paint, &style, transform, None);
        } else if let Some(dot) = PathBuilder::from_circle(start.x, start.y, radius) {
            pixmap.fill_path(&dot, &paint, FillRule::Winding, transform, None);
        }
    }
    Some(egui::ColorImage::from_rgba_premultiplied(
        [width as usize, height as usize],
        pixmap.data(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use focusview_matte::Point;

    #[test]
    fn round_erase_taps_and_joins_have_the_same_opacity() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(40., 40.));
        let origin = Point { x: 0.5, y: 0.5 };
        let tap = Stroke {
            radius: 0.15,
            points: vec![origin, origin],
        };
        let corner = Stroke {
            radius: tap.radius,
            points: vec![Point { x: 0.2, y: 0.5 }, origin, Point { x: 0.5, y: 0.8 }],
        };
        for stroke in [&tap, &corner] {
            let image = rasterize(rect, rect, [40, 40], std::iter::once(stroke)).unwrap();
            let alpha = |x: usize, y: usize| image.pixels[y * 40 + x].a();
            assert_eq!(alpha(20, 20), 89);
            assert_eq!(alpha(23, 17), 89);
            assert_eq!(alpha(25, 15), 0);
        }
    }
}
