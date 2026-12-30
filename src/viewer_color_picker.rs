//! Samples the primary pane's already loaded bitmap at the displayed pixel.
use super::*;
use focusview_edit::Orientation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Sample {
    generation: u64,
    orientation: Orientation,
    rgb: [u8; 3],
}

impl Viewer {
    pub(super) fn toggle_color_picker(&mut self) {
        self.preferences.color_picker = !self.preferences.color_picker;
        self.color_sample = None;
    }

    pub(super) fn current_sample(&self) -> Option<[u8; 3]> {
        let sample = self.color_sample?;
        let surface = &self.panes[0];
        let shown = surface.presented.as_ref()?;
        (!surface.loading
            && self.nav.generations[0] == sample.generation
            && self.orientation.confirmed.get(&shown.path) == sample.orientation)
            .then_some(sample.rgb)
    }

    pub(super) fn sample_color(&mut self, response: &egui::Response, image: Rect, clip: Rect) {
        if !self.preferences.color_picker || self.slideshow.active() || response.dragged() {
            return;
        }
        let Some(pointer) = response.hover_pos().filter(|p| clip.contains(*p)) else {
            return;
        };
        let surface = &self.panes[0];
        let Some(shown) = surface.presented.as_ref() else {
            return;
        };
        let Some(bitmap) = crate::analysis_ui::current::available(
            surface.loading,
            &shown.path,
            self.nav.selected_path(Pane::Primary).map(PathBuf::as_path),
            shown.analysis_bitmap.as_ref(),
        ) else {
            return;
        };
        let orientation = self.orientation.confirmed.get(&shown.path);
        let size = bitmap.dimensions();
        let Some(position) = displayed_pixel(image, pointer, orientation.dimensions(size)) else {
            return;
        };
        let Ok(pixels) = crate::telemetry_pixels::Pixels::new(bitmap.rgba(), size) else {
            return;
        };
        let Some(rgb) = pixels.sample(orientation, position) else {
            return;
        };
        self.eyedropper.show(&response.ctx);
        let sample = Sample {
            generation: self.nav.generations[0],
            orientation,
            rgb,
        };
        if self.color_sample != Some(sample) {
            self.color_sample = Some(sample);
            // Info is laid out before the stage and will use the new sample next frame.
            response.ctx.request_repaint();
        }
    }
}

fn displayed_pixel(image: Rect, pointer: Pos2, size: [u32; 2]) -> Option<[u32; 2]> {
    if !image.is_positive()
        || !image.contains(pointer)
        || pointer.x >= image.right()
        || pointer.y >= image.bottom()
        || size.contains(&0)
    {
        return None;
    }
    let relative = (pointer - image.min) / image.size();
    Some([
        ((relative.x * size[0] as f32) as u32).min(size[0] - 1),
        ((relative.y * size[1] as f32) as u32).min(size[1] - 1),
    ])
}

pub(super) fn swatch(ui: &mut Ui, sample: Option<[u8; 3]>) {
    let [r, g, b] = sample.unwrap_or_default();
    let width = ui.available_width();
    egui::Frame::NONE
        .stroke(Stroke::new(1., DIVIDER))
        .corner_radius(4)
        .show(ui, |ui| {
            ui.set_width((width - 2.).max(0.));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.;
                let edge = 58.0_f32.min(width * 0.35);
                let (rect, _) = ui.allocate_exact_size(vec2(edge, 58.), Sense::hover());
                if sample.is_some() {
                    ui.painter()
                        .rect_filled(rect, 3., Color32::from_rgb(r, g, b));
                }
                ui.vertical(|ui| {
                    ui.set_max_width((width - edge - 14.).max(0.));
                    ui.spacing_mut().item_spacing.y = 2.;
                    ui.add_space(15.);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("#{r:02X}{g:02X}{b:02X}"))
                                .font(super::shortcut_reference::bold_monospace(14.)),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("rgb({r}, {g}, {b})"))
                                .font(super::shortcut_reference::monospace(10.))
                                .color(QUIET),
                        )
                        .truncate(),
                    );
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_pixel_coordinates_exclude_the_border_and_respect_rotated_dimensions() {
        let image = Rect::from_min_size(pos2(120., 50.), vec2(80., 120.));
        let orientation = Orientation::from_parts(1, true);
        let size = [3, 2];
        let pixels = crate::telemetry_pixels::Pixels::new(
            &[
                1, 2, 3, 255, 5, 6, 7, 255, 9, 10, 11, 255, 13, 14, 15, 255, 17, 18, 19, 255, 21,
                22, 23, 128,
            ],
            size,
        )
        .unwrap();
        let displayed = orientation.dimensions(size);
        let point = displayed_pixel(image, pos2(159.9, 131.), displayed).unwrap();
        assert_eq!(point, [0, 2]);
        assert_eq!(pixels.sample(orientation, point), Some([13, 14, 15]));
        let opposite = displayed_pixel(image, pos2(120., 50.), displayed).unwrap();
        assert_eq!(pixels.sample(orientation, opposite), Some([11, 11, 12]));
        assert_eq!(
            displayed_pixel(image, image.right_bottom(), displayed),
            None
        );
        assert_eq!(displayed_pixel(image, pos2(119.9, 80.), displayed), None);
    }
}
