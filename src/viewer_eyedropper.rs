//! A DPI-scaled color sampling cursor for the viewer's image stage.
use crate::ui_accessibility::high_contrast;
use eframe::egui::{self, CustomCursorImage};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Eyedropper {
    image: Option<CustomCursorImage>,
    accessibility: Option<(Instant, bool)>,
}

impl Eyedropper {
    pub(super) fn show(&mut self, ctx: &egui::Context) {
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        let now = Instant::now();
        if self.accessibility.is_none_or(|(checked, _)| {
            now.saturating_duration_since(checked) >= Duration::from_secs(1)
        }) {
            self.accessibility = Some((now, high_contrast()));
        }
        if self.accessibility.is_some_and(|(_, fallback)| fallback) {
            return;
        }

        // Cursor sizes follow the monitor DPI, independently of the app zoom.
        let size = match ctx.native_pixels_per_point().unwrap_or(1.) {
            scale if scale >= 1.75 => 64,
            scale if scale >= 1.5 => 48,
            _ => 32,
        };
        let cursor = self.image.get_or_insert_with(|| rasterize(size));
        if cursor.size[0] != size {
            *cursor = rasterize(size);
        }
        ctx.set_cursor_image(Some(cursor.clone()));
    }
}

fn rasterize(size: u16) -> CustomCursorImage {
    let hotspot = match size {
        64 => [13, 56],
        48 => [9, 42],
        _ => [6, 28],
    };
    let scale = f32::from(size) / 32.;
    let mut rgba = Vec::with_capacity(usize::from(size).pow(2) * 4);
    let steps = [0.125, 0.375, 0.625, 0.875];

    for y in 0..size {
        for x in 0..size {
            let mut coverage = 0;
            let mut light = 0;
            for sy in steps {
                for sx in steps {
                    let dx = (f32::from(x) + sx - f32::from(hotspot[0])) / scale;
                    let dy = (f32::from(y) + sy - f32::from(hotspot[1])) / scale;
                    let along = (dx - dy) * std::f32::consts::FRAC_1_SQRT_2;
                    let across = ((dx + dy) * std::f32::consts::FRAC_1_SQRT_2).abs();
                    let depth = outline_depth(along, across);
                    if depth > 0. {
                        coverage += 1;
                        light += u16::from(depth > 1.45);
                    }
                }
            }
            if coverage == 0 {
                rgba.extend([0; 4]);
                continue;
            }
            let blend = |cream: u16| (7 + (cream - 7) * light / coverage) as u8;
            rgba.extend([
                blend(245),
                blend(245),
                blend(220),
                (255 * coverage / 16) as u8,
            ]);
        }
    }
    CustomCursorImage {
        rgba: rgba.into(),
        size: [size, size],
        hotspot,
    }
}

fn outline_depth(along: f32, across: f32) -> f32 {
    // The pipe and rubber bulb have rounded ends. The collar has square ends.
    let capsule = |start, end, radius| radius - (along - along.clamp(start, end)).hypot(across);
    let tip = capsule(0.6, 3., 1.5);
    let pipe = capsule(3.5, 17., 2.7);
    let collar = (along - 15.).min(19.8 - along).min(5.1 - across);
    let bulb = capsule(19., 28., 4.);
    tip.max(pipe).max(collar).max(bulb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_cursor_keeps_its_tip_and_alpha_at_supported_sizes() {
        for (size, hotspot) in [(32, [6, 28]), (48, [9, 42]), (64, [13, 56])] {
            let cursor = rasterize(size);
            assert_eq!(cursor.size, [size; 2]);
            assert_eq!(cursor.hotspot, hotspot);
            let alpha = |x, y| cursor.rgba[usize::from(y * size + x) * 4 + 3];
            assert!(alpha(hotspot[0], hotspot[1]) >= 127);
            assert_eq!(alpha(0, 0), 0);
            assert_eq!(alpha(size - 1, size - 1), 0);
            assert!(
                cursor
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .contains(&[245, 245, 220, 255])
            );
        }
    }
}
