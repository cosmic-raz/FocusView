//! Minimalist industrial hairline sliders, micro-headers, and progress bars
//! layered cleanly over egui's keyboard and AccessKit accessibility input.
use super::*;
use crate::ui_accessibility::focus_visible;
use crate::ui_chrome;

const TRACK_COLOR: Color32 = Color32::from_rgb(42, 40, 38); // #2A2826
const ZERO_TICK_COLOR: Color32 = Color32::from_rgb(72, 68, 62);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SliderFormat {
    SignedInt,
    UnsignedInt,
    ExposureEv,
    Degrees,
    Percent,
    DecimalPercent,
}

impl SliderFormat {
    pub(super) fn format(self, value: f32) -> String {
        match self {
            Self::SignedInt => {
                let rounded = value.round() as i32;
                if rounded > 0 {
                    format!("+{rounded}")
                } else {
                    format!("{rounded}")
                }
            }
            Self::UnsignedInt => format!("{}", value.round().max(0.0) as i32),
            Self::ExposureEv => {
                let quantized = (value * 20.0).round() / 20.0;
                if quantized.abs() < 0.005 {
                    "0.00".into()
                } else if quantized > 0.0 {
                    format!("+{quantized:.2}")
                } else {
                    format!("{quantized:.2}")
                }
            }
            Self::Degrees => {
                let quantized = (value * 10.0).round() / 10.0;
                if quantized.abs() < 0.05 {
                    "0°".into()
                } else if (quantized - quantized.round()).abs() < 0.05 {
                    let deg = quantized.round() as i32;
                    if deg > 0 {
                        format!("+{deg}°")
                    } else {
                        format!("{deg}°")
                    }
                } else if quantized > 0.0 {
                    format!("+{quantized:.1}°")
                } else {
                    format!("{quantized:.1}°")
                }
            }
            Self::Percent => format!("{}%", value.round().clamp(0.0, 100.0) as i32),
            Self::DecimalPercent => format!("{value:.1}%"),
        }
    }
}

/// Custom minimalist labeled hairline slider with 2 px `#26262C` track,
/// bipolar/unipolar `#D96B27` active segment, 10 px `#ECECEF` thumb (`#D96B27` hover/drag ring),
/// right-aligned tabular numeric readout, and double-click reset on label or rail.
#[allow(clippy::too_many_arguments)]
pub(super) fn hairline_slider(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_value: f32,
    label: &str,
    accessible_name: &str,
    step: f64,
    format: SliderFormat,
) -> egui::Response {
    let width = ui.available_width().max(48.0);
    let (header_rect, header_resp) = ui.allocate_exact_size(vec2(width, 14.0), Sense::click());
    header_resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, header_resp.enabled(), label)
    });

    let modified = (*value - default_value).abs() > 0.005;
    let label_color = if !ui.is_enabled() {
        ui_chrome::TEXT_MUTED
    } else if modified || header_resp.hovered() {
        ui_chrome::TEXT_PRIMARY
    } else {
        ui_chrome::TEXT_SECONDARY
    };
    let readout_color = if !ui.is_enabled() {
        ui_chrome::TEXT_MUTED
    } else if modified {
        ui_chrome::TEXT_PRIMARY
    } else {
        ui_chrome::TEXT_SECONDARY
    };
    ui.painter().text(
        header_rect.left_center(),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(11.5),
        label_color,
    );
    ui.painter().text(
        header_rect.right_center(),
        Align2::RIGHT_CENTER,
        format.format(*value),
        FontId::monospace(10.5),
        readout_color,
    );

    let mut slider_resp =
        slider_with_default(ui, value, range, default_value, accessible_name, step, 18.0);
    if header_resp.double_clicked() && (*value - default_value).abs() > f32::EPSILON {
        *value = default_value;
        slider_resp.mark_changed();
    }
    slider_resp
}

#[cfg(test)]
pub(super) fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    name: &str,
    step: f64,
) -> egui::Response {
    let default_value = 0.0_f32.clamp(*range.start(), *range.end());
    slider_with_default(ui, value, range, default_value, name, step, 22.0)
}

fn slider_with_default(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_value: f32,
    name: &str,
    step: f64,
    row_height: f32,
) -> egui::Response {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::hover());
    let min = *range.start();
    let max = *range.end();
    let rect = Rect::from_center_size(row.center(), vec2(row.width(), 18.0));
    let mut response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.spacing_mut().interact_size.y = 18.0;
            ui.spacing_mut().slider_width = rect.width();
            ui.spacing_mut().slider_rail_height = 2.0;
            ui.visuals_mut().selection.bg_fill = Color32::TRANSPARENT;
            let widgets = &mut ui.visuals_mut().widgets;
            for widget in [
                &mut widgets.noninteractive,
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                widget.bg_fill = Color32::TRANSPARENT;
                widget.weak_bg_fill = Color32::TRANSPARENT;
                widget.bg_stroke = Stroke::NONE;
                widget.fg_stroke = Stroke::NONE;
            }
            ui.add(
                egui::Slider::new(value, range)
                    .step_by(step)
                    .show_value(false)
                    .handle_shape(egui::style::HandleShape::Circle),
            )
        })
        .inner;

    let pointer_double_click = ui.is_enabled()
        && ui.input(|i| {
            i.pointer
                .interact_pos()
                .is_some_and(|pos| rect.expand(3.0).contains(pos))
                && i.pointer
                    .button_double_clicked(egui::PointerButton::Primary)
        });
    if response.double_clicked() || pointer_double_click {
        *value = default_value;
        response.mark_changed();
    }

    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(name));

    let thumb_radius = 5.0; // 10 px circular thumb
    let rail_left = (row.left() + thumb_radius).min(row.center().x);
    let rail_right = (row.right() - thumb_radius).max(rail_left + 1.0);
    let track = Rect::from_min_max(
        pos2(rail_left, row.center().y - 1.0),
        pos2(rail_right, row.center().y + 1.0),
    );
    let span = (max - min).max(f32::EPSILON);
    let t = ((*value - min) / span).clamp(0.0, 1.0);
    let center = pos2(egui::lerp(rail_left..=rail_right, t), row.center().y);

    let painter = ui.painter();
    painter.rect_filled(track, 1.0, TRACK_COLOR);

    let bipolar = min < 0.0 && max > 0.0;
    let active_color = if ui.is_enabled() {
        ui_chrome::ACCENT
    } else {
        ui_chrome::TEXT_MUTED
    };
    if bipolar {
        let zero_t = ((0.0 - min) / span).clamp(0.0, 1.0);
        let zero_x = egui::lerp(rail_left..=rail_right, zero_t);
        painter.vline(
            zero_x,
            (row.center().y - 3.0)..=(row.center().y + 3.0),
            Stroke::new(1.0, ZERO_TICK_COLOR),
        );
        if (center.x - zero_x).abs() > 0.5 {
            let active = Rect::from_min_max(
                pos2(zero_x.min(center.x), track.top()),
                pos2(zero_x.max(center.x), track.bottom()),
            );
            painter.rect_filled(active, 1.0, active_color);
        }
    } else if center.x > track.left() + 0.5 {
        let active = Rect::from_min_max(track.min, pos2(center.x, track.bottom()));
        painter.rect_filled(active, 1.0, active_color);
    }

    let thumb_fill = if ui.is_enabled() {
        ui_chrome::TEXT_PRIMARY
    } else {
        ui_chrome::TEXT_MUTED
    };
    painter.circle_filled(center, thumb_radius, thumb_fill);
    if response.hovered() || response.dragged() || response.has_focus() {
        painter.circle_stroke(
            center,
            thumb_radius + 0.5,
            Stroke::new(1.5, ui_chrome::ACCENT),
        );
    } else {
        painter.circle_stroke(center, thumb_radius, Stroke::new(1.0, ui_chrome::CANVAS));
    }
    focus_visible(response)
}

pub(super) fn section(ui: &mut Ui, name: &str) {
    colored_section(ui, name, ui_chrome::TEXT_SECONDARY);
}

pub(super) fn colored_section(ui: &mut Ui, name: &str, color: Color32) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    let mut job =
        egui::text::LayoutJob::simple(name.into(), FontId::proportional(9.5), color, rect.width());
    job.sections[0].format.extra_letter_spacing = 1.4;
    let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
    ui.painter().galley(rect.min, text, color);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, response.enabled(), name)
    });
}

pub(super) fn group_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, ui_chrome::BORDER),
    );
}

pub(super) fn indeterminate_progress(ui: &mut Ui, name: &str) {
    let (track, response) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
    let motion = ui.style().animation_time > 0.0;
    let segment = track.width() * 0.29;
    let left = if motion {
        let phase = ui.input(|input| (input.time / 1.5).fract()) as f32;
        ui.ctx().request_repaint();
        egui::lerp(track.left() - segment..=track.right(), phase)
    } else {
        track.center().x - segment / 2.0
    };
    let value = Rect::from_min_size(pos2(left, track.top()), vec2(segment, track.height()))
        .intersect(track);
    let painter = ui.painter();
    painter.rect_filled(track, 1.5, TRACK_COLOR);
    if value.is_positive() {
        painter.rect_filled(value, 1.5, ui_chrome::ACCENT);
    }
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::ProgressIndicator);
        node.set_label(name);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_slider_keeps_keyboard_steps_and_accessible_range_at_three_scales() {
        for scale in [1., 1.25, 2.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            ctx.set_pixels_per_point(scale);
            let mut value = 0.;
            let (id, mut out) = {
                let mut id = None;
                let out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 120.))),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            id = Some(
                                slider(ui, &mut value, -45.0..=45.0, "Straighten angle", 0.1).id,
                            );
                        });
                    },
                );
                (id.unwrap(), out)
            };
            out.textures_delta.clear();
            let node = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .map(|(_, node)| node)
                .find(|node| node.label() == Some("Straighten angle"))
                .unwrap();
            assert_eq!(node.role(), egui::accesskit::Role::Slider);
            assert_eq!(node.min_numeric_value(), Some(-45.));
            assert_eq!(node.max_numeric_value(), Some(45.));
            ctx.memory_mut(|memory| memory.request_focus(id));
            let mut key_out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 120.))),
                    events: vec![egui::Event::Key {
                        key: Key::ArrowRight,
                        physical_key: Some(Key::ArrowRight),
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        slider(ui, &mut value, -45.0..=45.0, "Straighten angle", 0.1);
                    });
                },
            );
            key_out.textures_delta.clear();
            assert!(
                (value - 0.1).abs() < 0.0001,
                "Keyboard step at{scale}: {value}"
            );
        }
    }

    #[test]
    fn hairline_slider_formats_tabular_readouts_and_double_click_resets_to_default() {
        assert_eq!(SliderFormat::SignedInt.format(12.0), "+12");
        assert_eq!(SliderFormat::SignedInt.format(-8.0), "-8");
        assert_eq!(SliderFormat::SignedInt.format(0.0), "0");
        assert_eq!(SliderFormat::Degrees.format(0.0), "0°");
        assert_eq!(SliderFormat::Degrees.format(7.0), "+7°");
        assert_eq!(SliderFormat::Percent.format(65.0), "65%");

        for (initial, default_val, range, fmt, click_y) in [
            (
                38.0_f32,
                0.0_f32,
                -100.0..=100.0,
                SliderFormat::SignedInt,
                26.0_f32,
            ),
            (
                45.0_f32,
                100.0_f32,
                0.0..=100.0,
                SliderFormat::Percent,
                10.0_f32,
            ),
        ] {
            let ctx = egui::Context::default();
            let mut value = initial;
            let pos = pos2(120.0, click_y);
            let mut run = |time: f64, events: Vec<egui::Event>| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(284., 80.))),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE.inner_margin(4.0))
                            .show(ui, |ui| {
                                hairline_slider(
                                    ui,
                                    &mut value,
                                    range.clone(),
                                    default_val,
                                    "Control",
                                    "Control slider",
                                    1.0,
                                    fmt,
                                );
                            });
                    },
                );
                out.textures_delta.clear();
            };
            run(0.0, vec![]);
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(0.05, vec![egui::Event::PointerMoved(pos), click(true)]);
            run(0.08, vec![click(false)]);
            run(0.14, vec![click(true)]);
            run(0.16, vec![click(false)]);
            assert_eq!(value, default_val, "Double-click at y={click_y} must reset");
        }
    }
}
