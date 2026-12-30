//! Own-window placement capture and bounded restore. No disk or settings writes.
use crate::preferences_file::{Placement, Point};
use eframe::egui::{self, Rect, pos2, vec2};
#[derive(Clone, Copy, Debug)]
struct Scales {
    native: f64,
    zoom: f32,
}
fn capture_size(pixels: [u32; 2], scales: Scales) -> Point {
    // Placement survives restarts; transient UI zoom is not part of native
    // window geometry and is not persisted with these fields.
    let scale = scales.native;
    Point {
        x: (f64::from(pixels[0]) / scale) as f32,
        y: (f64::from(pixels[1]) / scale) as f32,
    }
}
pub struct Access {
    capture: Box<dyn Fn() -> Option<Placement>>,
    restore: Box<dyn Fn(&Placement) -> bool>,
    initial: Option<Placement>,
}
impl Access {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let window = cc.winit_window()?.clone();
        let capture = Box::new(move || {
            if window.is_minimized() == Some(true) {
                return None;
            }
            let point = |p: (i32, i32)| Point {
                x: p.0 as f32,
                y: p.1 as f32,
            };
            let physical = window.inner_size();
            let size = capture_size(
                [physical.width, physical.height],
                Scales {
                    native: window.scale_factor(),
                    zoom: 1.,
                },
            );
            Some(Placement {
                inner_position_pixels: window.inner_position().ok().map(|p| point((p.x, p.y))),
                outer_position_pixels: window.outer_position().ok().map(|p| point((p.x, p.y))),
                fullscreen: window.fullscreen().is_some(),
                maximized: window.is_maximized(),
                inner_size_points: Some(size),
            })
        });
        let initial = capture();
        let window = cc.winit_window()?.clone();
        let context = cc.egui_ctx.clone();
        let restore = Box::new(move |placement: &Placement| {
            let scales = Scales {
                native: window.scale_factor(),
                zoom: context.zoom_factor(),
            };
            let monitors: Vec<_> = window
                .available_monitors()
                .take(32)
                .map(|m| {
                    let p = m.position();
                    let s = m.size();
                    Rect::from_min_size(
                        pos2(p.x as f32, p.y as f32),
                        vec2(s.width as f32, s.height as f32),
                    )
                })
                .collect();
            let commands = commands(placement, scales, &monitors);
            if commands.is_empty() {
                return false;
            }
            for command in commands {
                context.send_viewport_cmd(command);
            }
            true
        });
        Some(Self {
            capture,
            restore,
            initial,
        })
    }
    pub fn capture(&self) -> Option<Placement> {
        (self.capture)()
    }
    pub fn restore_if_untouched(&self, placement: &Placement) -> bool {
        // A resize/move made while asynchronous settings load was pending wins.
        if self.capture() != self.initial {
            return false;
        }
        (self.restore)(placement)
    }
}
fn finite(point: &Point) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && point.x.abs() <= 1_000_000.
        && point.y.abs() <= 1_000_000.
}
fn commands(
    placement: &Placement,
    scales: Scales,
    monitors: &[Rect],
) -> Vec<egui::ViewportCommand> {
    let scale = scales.native as f32 * scales.zoom;
    if !scales.native.is_finite()
        || scales.native <= 0.
        || !scales.zoom.is_finite()
        || scales.zoom <= 0.
        || !scale.is_finite()
        || !(0.25..=8.).contains(&scale)
    {
        return vec![];
    }
    let Some(size) = placement.inner_size_points.as_ref().filter(|p| finite(p)) else {
        return vec![];
    };
    let mut size = vec2(size.x.clamp(600., 16384.), size.y.clamp(400., 16384.));
    let position = placement
        .outer_position_pixels
        .as_ref()
        .filter(|p| finite(p))
        .map(|p| pos2(p.x, p.y));
    let screens: Vec<_> = monitors
        .iter()
        .filter(|r| r.is_finite() && r.is_positive())
        .collect();
    if screens.is_empty() {
        return vec![];
    }
    let screen = position
        .and_then(|p| screens.iter().copied().find(|r| r.contains(p)))
        .or_else(|| screens.first().copied());
    let mut out = vec![];
    if let Some(screen) = screen {
        let native = scales.native as f32;
        size = size.min((screen.size() / native - vec2(0., 40.)).max(vec2(100., 100.)));
        if let Some(position) = position {
            let max = (screen.max - size * native).max(screen.min);
            let p = position.clamp(screen.min, max) / scale;
            out.push(egui::ViewportCommand::OuterPosition(p));
        }
    }
    // Viewport commands use current egui points; convert only at this boundary.
    out.push(egui::ViewportCommand::InnerSize(size / scales.zoom));
    out.push(egui::ViewportCommand::Maximized(placement.maximized));
    out.push(egui::ViewportCommand::Fullscreen(placement.fullscreen));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_placement_restores_at_three_scales_including_a_negative_origin_monitor() {
        let screens = [
            Rect::from_min_size(pos2(-1920., 0.), vec2(1920., 1080.)),
            Rect::from_min_size(egui::Pos2::ZERO, vec2(2560., 1440.)),
        ];
        for scale in [1., 1.5, 2.] {
            let placement = Placement {
                outer_position_pixels: Some(Point { x: -1800., y: 50. }),
                inner_size_points: Some(Point { x: 900., y: 600. }),
                ..Default::default()
            };
            let commands = commands(
                &placement,
                Scales {
                    native: f64::from(scale),
                    zoom: 1.,
                },
                &screens,
            );
            assert!(
                matches!(commands[0],egui::ViewportCommand::OuterPosition(p) if (p.x*scale+1800.).abs()<0.01)
            );
            assert!(
                matches!(commands[1],egui::ViewportCommand::InnerSize(s) if s.x<=1920./scale && s.y<=1080./scale)
            );
        }
    }
    #[test]
    fn stale_or_nonfinite_placement_cannot_restore_a_window_off_screen() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1920., 1080.));
        let mut placement = Placement {
            outer_position_pixels: Some(Point {
                x: 900000.,
                y: -900000.,
            }),
            inner_size_points: Some(Point {
                x: 16000.,
                y: 16000.,
            }),
            ..Default::default()
        };
        let out = commands(
            &placement,
            Scales {
                native: 1.5,
                zoom: 1.,
            },
            &[screen],
        );
        assert!(
            matches!(out[0],egui::ViewportCommand::OuterPosition(p) if p.x>=0. && p.y>=0. && p.x<1280. && p.y<720.)
        );
        placement.inner_size_points.as_mut().unwrap().x = f32::NAN;
        assert!(
            commands(
                &placement,
                Scales {
                    native: 1.,
                    zoom: 1.
                },
                &[screen]
            )
            .is_empty()
        );
        assert!(
            commands(
                &placement,
                Scales {
                    native: f64::INFINITY,
                    zoom: 1.
                },
                &[screen]
            )
            .is_empty()
        );
    }

    #[test]
    fn physical_window_geometry_survives_capture_and_restore_at_different_ui_zooms() {
        let screen = Rect::from_min_size(pos2(-1920., 0.), vec2(1920., 1080.));
        for native in [1., 1.25, 1.5, 2.] {
            for capture_zoom in [1., 1.5, 2.] {
                let size = capture_size(
                    [1200, 800],
                    Scales {
                        native,
                        zoom: capture_zoom,
                    },
                );
                assert!(
                    (f64::from(size.x) * native - 1200.).abs() < 0.1
                        && (f64::from(size.y) * native - 800.).abs() < 0.1,
                    "UI zoom changed the saved physical window size: dpi{native}/zoom{capture_zoom}: {size:?}"
                );
                for zoom in [1., 1.5, 2.] {
                    let scales = Scales { native, zoom };
                    let placement = Placement {
                        outer_position_pixels: Some(Point { x: -1800., y: 50. }),
                        inner_size_points: Some(size.clone()),
                        ..Default::default()
                    };
                    let out = commands(&placement, scales, &[screen]);
                    let pixels_per_point = native as f32 * zoom;
                    assert!(
                        matches!(out[0], egui::ViewportCommand::OuterPosition(p) if (p.x*pixels_per_point+1800.).abs()<0.1 && (p.y*pixels_per_point-50.).abs()<0.1)
                    );
                    assert!(
                        matches!(out[1], egui::ViewportCommand::InnerSize(s) if (s.x*pixels_per_point-1200.).abs()<0.1 && (s.y*pixels_per_point-800.).abs()<0.1),
                        "Restored physical size changed with UI zoom: capture{capture_zoom}/restore{scales:?}: {out:?}"
                    );
                }
            }
        }
    }
}
