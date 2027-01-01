//! VSCO-inspired Adjust grouping (LIGHT / COLOR / FINISH) and 3-column live
//! photo-thumbnail tonal Filters grid with Filter Strength hairline slider.
use super::*;
use crate::ui_accessibility::focus_visible;
use crate::ui_chrome::{self, Icon};
use controls::SliderFormat;

impl EditorScreen {
    pub(super) fn adjust_dock_ui(&mut self, ui: &mut Ui) {
        let before = self.draft;
        ui.spacing_mut().item_spacing.y = 6.0;

        ui.add_enabled_ui(!self.super_resolution.running(), |ui| {
            self.adjust_top_actions(ui);
        });
        ui.add_space(2.0);
        self.super_resolution_controls(ui);
        ui.add_enabled_ui(!self.super_resolution.running(), |ui| {
            self.tonal_adjustments(ui);
        });
        if self.draft != before {
            self.schedule();
        }
    }

    fn adjust_top_actions(&mut self, ui: &mut Ui) {
        let half = ((ui.available_width() - 6.0) * 0.5).max(40.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;

            // Compact ghost Auto enhance toggle button
            let auto_active = self.draft.auto_enhance;
            let (auto_fill, auto_stroke, auto_fg) = if auto_active {
                (
                    ui_chrome::ACCENT_SURFACE,
                    Stroke::new(1.0, ui_chrome::ACCENT),
                    ui_chrome::TEXT_PRIMARY,
                )
            } else {
                (
                    Color32::TRANSPARENT,
                    Stroke::new(1.0, ui_chrome::BORDER),
                    ui_chrome::TEXT_SECONDARY,
                )
            };
            let auto_btn = focus_visible(
                ui.add_sized(
                    vec2(half, 27.0),
                    egui::Button::new(RichText::new("   Auto enhance").size(11.5).color(auto_fg))
                        .fill(auto_fill)
                        .stroke(auto_stroke)
                        .corner_radius(4),
                ),
            );
            let icon_rect = Rect::from_center_size(
                pos2(auto_btn.rect.left() + 14.0, auto_btn.rect.center().y),
                vec2(11.0, 11.0),
            );
            ui_chrome::icons::paint(
                ui.painter(),
                icon_rect,
                11.0,
                Icon::Sparkle,
                if auto_active {
                    ui_chrome::ACCENT
                } else if auto_btn.hovered() {
                    ui_chrome::TEXT_PRIMARY
                } else {
                    ui_chrome::TEXT_SECONDARY
                },
            );
            auto_btn.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    auto_btn.enabled(),
                    "Auto enhance",
                )
            });
            auto_btn.ctx.accesskit_node_builder(auto_btn.id, |node| {
                node.set_toggled(auto_active.into());
            });
            if auto_btn.clicked() {
                self.draft.auto_enhance = !self.draft.auto_enhance;
                self.commit_draft();
            }

            // Compact ghost Reset adjustments button
            let has_manual = {
                let mut probe = self.draft;
                probe.filter = TonalFilter::None;
                probe.filter_strength = 100.0;
                !probe.is_identity()
            };
            let reset_btn = focus_visible(
                ui.add_sized(
                    vec2(half, 27.0),
                    egui::Button::new(RichText::new("Reset adjustments").size(11.5).color(
                        if has_manual {
                            ui_chrome::TEXT_PRIMARY
                        } else {
                            ui_chrome::TEXT_SECONDARY
                        },
                    ))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0, ui_chrome::BORDER))
                    .corner_radius(4),
                ),
            );
            if reset_btn.clicked() {
                let filter = self.draft.filter;
                let filter_strength = self.draft.filter_strength;
                self.draft = Adjustments {
                    filter,
                    filter_strength,
                    ..Default::default()
                };
                self.commit_draft();
            }
        });
    }

    fn tonal_adjustments(&mut self, ui: &mut Ui) {
        let pointer_down = ui.input(|i| i.pointer.primary_down());
        let mut commit_now = false;
        let mut check_commit = |resp: egui::Response| {
            if resp.drag_stopped()
                || resp.double_clicked()
                || (resp.changed() && !resp.dragged() && !pointer_down)
            {
                commit_now = true;
            }
        };
        controls::group_divider(ui);
        controls::section(ui, "LIGHT");
        check_commit(controls::hairline_slider(
            ui,
            &mut self.draft.exposure,
            -2.0..=2.0,
            0.0,
            "Exposure",
            "Exposure",
            0.05,
            SliderFormat::ExposureEv,
        ));
        for (value, name) in [
            (&mut self.draft.brightness, "Brightness"),
            (&mut self.draft.contrast, "Contrast"),
            (&mut self.draft.highlights, "Highlights"),
            (&mut self.draft.shadows, "Shadows"),
        ] {
            check_commit(controls::hairline_slider(
                ui,
                value,
                -100.0..=100.0,
                0.0,
                name,
                name,
                1.0,
                SliderFormat::SignedInt,
            ));
        }

        controls::group_divider(ui);
        controls::section(ui, "COLOR");
        for (value, name) in [
            (&mut self.draft.saturation, "Saturation"),
            (&mut self.draft.warmth, "Warmth"),
            (&mut self.draft.tint, "Tint"),
        ] {
            check_commit(controls::hairline_slider(
                ui,
                value,
                -100.0..=100.0,
                0.0,
                name,
                name,
                1.0,
                SliderFormat::SignedInt,
            ));
        }

        controls::group_divider(ui);
        controls::section(ui, "FINISH");
        for (value, name) in [
            (&mut self.draft.fade, "Fade"),
            (&mut self.draft.grain, "Grain"),
            (&mut self.draft.sharpness, "Sharpness"),
        ] {
            check_commit(controls::hairline_slider(
                ui,
                value,
                0.0..=100.0,
                0.0,
                name,
                name,
                1.0,
                SliderFormat::UnsignedInt,
            ));
        }
        check_commit(controls::hairline_slider(
            ui,
            &mut self.draft.clarity,
            -100.0..=100.0,
            0.0,
            "Clarity",
            "Clarity",
            1.0,
            SliderFormat::SignedInt,
        ));
        check_commit(controls::hairline_slider(
            ui,
            &mut self.draft.vignette,
            0.0..=100.0,
            0.0,
            "Vignette",
            "Vignette",
            1.0,
            SliderFormat::UnsignedInt,
        ));
        if commit_now {
            self.commit_draft();
        }
    }

    pub(super) fn filters_dock_ui(&mut self, ui: &mut Ui) {
        self.ensure_filter_thumbnails();
        ui.spacing_mut().item_spacing.y = 8.0;

        if self.draft.filter != TonalFilter::None {
            let before_strength = self.draft.filter_strength;
            let resp = controls::hairline_slider(
                ui,
                &mut self.draft.filter_strength,
                0.0..=100.0,
                100.0,
                "Strength",
                "Filter strength",
                1.0,
                SliderFormat::Percent,
            );
            if (self.draft.filter_strength - before_strength).abs() > f32::EPSILON {
                self.schedule();
            }
            if resp.drag_stopped()
                || resp.double_clicked()
                || (resp.changed() && !resp.dragged() && !ui.input(|i| i.pointer.primary_down()))
            {
                self.commit_draft();
            }
            controls::group_divider(ui);
        }

        const COLS: usize = 3;
        const GAP_X: f32 = 6.0;
        const GAP_Y: f32 = 8.0;
        const LABEL_H: f32 = 16.0;

        let total_w = ui.available_width().max(120.0);
        let tile_w = ((total_w - GAP_X * (COLS as f32 - 1.0)) / COLS as f32)
            .floor()
            .max(36.0);
        let thumb_h = (tile_w * 80.0 / 108.0).round().max(28.0);
        let tile_h = thumb_h + LABEL_H;

        let mut clicked_filter = None;
        for (row_idx, chunk) in TonalFilter::ALL.chunks(COLS).enumerate() {
            if row_idx > 0 {
                ui.add_space(0.0);
            }
            let (row_rect, _) = ui.allocate_exact_size(vec2(total_w, tile_h), Sense::hover());
            for (col_idx, &filter) in chunk.iter().enumerate() {
                let name = filter.display_name();
                let selected = self.draft.filter == filter;
                let preset_index = row_idx * COLS + col_idx;
                let tile_rect = Rect::from_min_size(
                    pos2(
                        row_rect.left() + col_idx as f32 * (tile_w + GAP_X),
                        row_rect.top(),
                    ),
                    vec2(tile_w, tile_h),
                );
                let thumb_rect = Rect::from_min_size(tile_rect.min, vec2(tile_w, thumb_h));
                let response = ui.interact(
                    tile_rect,
                    ui.make_persistent_id(("vsco-filter-tile", name)),
                    Sense::click(),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
                });
                response.ctx.accesskit_node_builder(response.id, |node| {
                    node.set_toggled(selected.into());
                });

                let painter = ui.painter();
                if let Some(tex) = self.filter_thumbnail(preset_index) {
                    painter.image(
                        tex.id(),
                        thumb_rect,
                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    // Clean matte placeholder while background worker builds the 16 thumbnails.
                    painter.rect_filled(thumb_rect, 4.0, ui_chrome::SURFACE);
                    let accent_hint = placeholder_tone(filter);
                    let swatch_bar = Rect::from_min_max(
                        pos2(thumb_rect.left() + 8.0, thumb_rect.bottom() - 8.0),
                        pos2(thumb_rect.right() - 8.0, thumb_rect.bottom() - 6.0),
                    );
                    painter.rect_filled(swatch_bar, 1.0, accent_hint);
                }

                if selected {
                    painter.rect_stroke(
                        thumb_rect,
                        4.0,
                        Stroke::new(1.5, ui_chrome::ACCENT),
                        egui::StrokeKind::Inside,
                    );
                } else if response.hovered() {
                    painter.rect_stroke(
                        thumb_rect,
                        4.0,
                        Stroke::new(1.0, ui_chrome::BORDER),
                        egui::StrokeKind::Inside,
                    );
                }
                if response.has_focus() && !selected {
                    painter.rect_stroke(
                        thumb_rect,
                        4.0,
                        Stroke::new(1.0, ui_chrome::ACCENT_HAIRLINE),
                        egui::StrokeKind::Inside,
                    );
                }

                let label_color = if !ui.is_enabled() {
                    ui_chrome::TEXT_MUTED
                } else if selected || response.hovered() {
                    ui_chrome::TEXT_PRIMARY
                } else {
                    ui_chrome::TEXT_SECONDARY
                };
                let font = FontId::proportional(11.0);
                let galley =
                    ui.fonts_mut(|fonts| fonts.layout_no_wrap(name.to_owned(), font, label_color));
                let label_pos = pos2(
                    tile_rect.center().x - galley.size().x * 0.5,
                    thumb_rect.bottom() + (LABEL_H - galley.size().y) * 0.5 + 1.0,
                );
                painter.galley(label_pos, galley, label_color);

                if focus_visible(response).clicked() {
                    clicked_filter = Some(filter);
                }
            }
            if row_idx + 1 < TonalFilter::ALL.len().div_ceil(COLS) {
                ui.add_space(GAP_Y - ui.spacing().item_spacing.y);
            }
        }

        if let Some(filter) = clicked_filter {
            self.draft.filter = filter;
            if filter == TonalFilter::None {
                self.draft.filter_strength = 100.0;
            }
            self.commit_draft();
            self.schedule();
        }
    }
}

fn placeholder_tone(filter: TonalFilter) -> Color32 {
    match filter {
        TonalFilter::None => Color32::from_rgb(76, 76, 84),
        TonalFilter::Clean => Color32::from_rgb(122, 126, 134),
        TonalFilter::Warm => Color32::from_rgb(154, 108, 66),
        TonalFilter::Cool => Color32::from_rgb(82, 118, 144),
        TonalFilter::Fade => Color32::from_rgb(104, 104, 110),
        TonalFilter::Punch => Color32::from_rgb(148, 92, 68),
        TonalFilter::Mono => Color32::from_rgb(116, 116, 116),
        TonalFilter::Vivid => Color32::from_rgb(152, 98, 78),
        TonalFilter::Matte => Color32::from_rgb(98, 96, 102),
        TonalFilter::Film => Color32::from_rgb(134, 112, 84),
        TonalFilter::Sepia => Color32::from_rgb(132, 98, 68),
        TonalFilter::Cyan => Color32::from_rgb(78, 126, 138),
        TonalFilter::Rose => Color32::from_rgb(138, 92, 116),
        TonalFilter::Noir => Color32::from_rgb(68, 68, 72),
        TonalFilter::Soft => Color32::from_rgb(124, 120, 126),
        TonalFilter::Dramatic => Color32::from_rgb(86, 82, 118),
    }
}
