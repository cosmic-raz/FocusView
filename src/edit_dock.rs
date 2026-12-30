//! Minimalist industrial right editor dock: header, vector history actions,
//! icon+label underline tab strip, scrolling tool body, and clean 28 px save footer.
use super::*;
use crate::ui_accessibility::focus_visible;
use crate::ui_chrome::{self, Icon};

fn footer_button(ui: &mut Ui, label: &str, width: f32, primary: bool) -> egui::Response {
    let response = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            if primary {
                widgets.inactive.bg_fill = ui_chrome::ACCENT_SURFACE;
                widgets.inactive.weak_bg_fill = ui_chrome::ACCENT_SURFACE;
                widgets.inactive.bg_stroke = Stroke::new(1.0, ui_chrome::ACCENT);
                widgets.inactive.fg_stroke = Stroke::new(1.0, ui_chrome::TEXT_PRIMARY);
                widgets.hovered.bg_fill = Color32::from_rgb(38, 33, 28);
                widgets.hovered.weak_bg_fill = Color32::from_rgb(38, 33, 28);
                widgets.hovered.bg_stroke = Stroke::new(1.0, ui_chrome::ACCENT_HOVER);
                widgets.hovered.fg_stroke = Stroke::new(1.0, ui_chrome::TEXT_PRIMARY);
                widgets.active.bg_fill = Color32::from_rgb(44, 38, 32);
                widgets.active.weak_bg_fill = Color32::from_rgb(44, 38, 32);
                widgets.active.bg_stroke = Stroke::new(1.0, ui_chrome::ACCENT);
            } else {
                widgets.inactive.bg_fill = ui_chrome::SURFACE;
                widgets.inactive.weak_bg_fill = ui_chrome::SURFACE;
                widgets.inactive.bg_stroke = Stroke::new(1.0, ui_chrome::BORDER);
                widgets.inactive.fg_stroke = Stroke::new(1.0, ui_chrome::TEXT_PRIMARY);
                widgets.hovered.bg_fill = ui_chrome::SURFACE_HOVER;
                widgets.hovered.weak_bg_fill = ui_chrome::SURFACE_HOVER;
                widgets.hovered.bg_stroke = Stroke::new(1.0, ui_chrome::BORDER_HOVER);
                widgets.hovered.fg_stroke = Stroke::new(1.0, ui_chrome::TEXT_PRIMARY);
                widgets.active.bg_fill = ui_chrome::SURFACE_ACTIVE;
                widgets.active.weak_bg_fill = ui_chrome::SURFACE_ACTIVE;
                widgets.active.bg_stroke = Stroke::new(1.0, ui_chrome::ACCENT_HAIRLINE);
            }
            ui.add_sized(
                vec2(width.max(1.0), 28.0),
                egui::Button::new(RichText::new(label).size(12.0)).corner_radius(4),
            )
        })
        .inner;
    focus_visible(response)
}

impl EditorScreen {
    pub(super) fn docked_workspace(&mut self, ui: &mut Ui, blocked: bool) {
        egui::Panel::right("legacy-editor-dock")
            .exact_size(320.0)
            .resizable(false)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin {
                left: 16,
                right: 16,
                top: 14,
                bottom: 12,
            }))
            .show(ui, |ui| {
                let panel = ui.max_rect();
                ui.painter().vline(
                    panel.left() - 16.0,
                    panel.y_range(),
                    Stroke::new(1.0, ui_chrome::BORDER),
                );
                ui.style_mut().override_font_id = Some(FontId::proportional(12.0));
                ui_chrome::compact_controls(ui);
                ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
                ui.spacing_mut().interact_size.y = 28.0;
                ui.spacing_mut().button_padding = vec2(10.0, 4.0);
                ui.add_enabled_ui(!blocked, |ui| {
                    self.dock_heading(ui);
                    ui.add_space(10.0);
                    self.dock_history(ui);
                    ui.add_space(8.0);
                    self.dock_tabs(ui);
                });
                ui.add_space(10.0);
                self.dock_notices(ui);
                let footer_height = 64.0;
                let body_height = (ui.available_height() - footer_height - 12.0).max(24.0);
                ui.allocate_ui(vec2(ui.available_width(), body_height), |ui| {
                    // Reserve the full grid row so scroll padding never shifts the footer.
                    ui.set_min_height(body_height);
                    ui.set_width((ui.available_width() - 4.0).max(1.0));
                    egui::ScrollArea::vertical()
                        .id_salt("legacy-editor-tool-body")
                        .animated(false)
                        .max_height((body_height - 12.0).max(8.0))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_enabled_ui(
                                (!blocked || self.generating_pixels())
                                    && !self.confirm_leave
                                    && !self.loading
                                    && self.source.is_some(),
                                |ui| match self.tab {
                                    Tab::Geometry => self.crop_dock_ui(ui),
                                    Tab::Adjust => self.adjust_dock_ui(ui),
                                    Tab::Filters => self.filters_dock_ui(ui),
                                    Tab::Markup => self.markup_dock_ui(ui),
                                    Tab::Erase => self.local_erase_controls(ui),
                                    Tab::History => self.history_controls(ui, false),
                                },
                            );
                        });
                });
                ui.add_space(12.0);
                ui.add_enabled_ui(!blocked && !self.loading && self.source.is_some(), |ui| {
                    let half = (ui.available_width() - 8.0) * 0.5;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if footer_button(ui, "Save a copy", half, true).clicked() {
                            self.save_legacy_copy();
                        }
                        if footer_button(ui, "Save As…", half, false).clicked() {
                            self.request_native_save_as();
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if footer_button(ui, "Overwrite…", half, false).clicked() {
                            self.request_overwrite();
                        }
                        if footer_button(ui, "Revert", half, false).clicked() {
                            self.revert_and_close();
                        }
                    });
                });
            });
    }

    fn dock_heading(&mut self, ui: &mut Ui) {
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let filename = self
            .source_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        crate::ui_fonts::request(ui.ctx(), &filename);
        for (id, text, size, color, top, spacing) in [
            ("editor-heading", "Edit", 10.0, ui_chrome::ACCENT, 0.0, 1.4),
            (
                "editor-filename",
                filename.as_str(),
                12.0,
                ui_chrome::TEXT_SECONDARY,
                16.0,
                0.0,
            ),
        ] {
            let rect = Rect::from_min_size(
                header.left_top() + vec2(0.0, top),
                vec2(header.width() - 36.0, 16.0),
            );
            let mut job = egui::text::LayoutJob::simple(
                text.to_owned(),
                FontId::proportional(size),
                color,
                rect.width(),
            );
            job.sections[0].format.extra_letter_spacing = spacing;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            ui.painter()
                .with_clip_rect(rect)
                .galley(rect.min, galley, color);
            let response = ui.interact(rect, ui.make_persistent_id(id), Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Label, response.enabled(), text)
            });
            response.ctx.accesskit_node_builder(response.id, |node| {
                node.set_role(egui::accesskit::Role::Label);
                node.set_value(text);
                if id == "editor-filename"
                    && (self.loading || self.rendering || self.applying_gesture || self.saving)
                {
                    node.set_busy();
                }
            });
        }
        let close = Rect::from_min_size(header.right_top() - vec2(32.0, 0.0), vec2(32.0, 32.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(close), |ui| {
            if ui_chrome::action(ui, true, "\u{e711}", "Close editor", "Escape", false).clicked() {
                self.request_leave(EditorEvent::Exit);
            }
        });
    }

    fn dock_history(&mut self, ui: &mut Ui) {
        use ui_chrome::action;
        let minimum = ui.spacing().interact_size.y;
        ui.spacing_mut().interact_size.y = 32.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if action(
                ui,
                self.history.can_undo() || self.draft != self.history.current.adjustments,
                "\u{e7a7}",
                "Undo edit",
                "Ctrl+Z",
                false,
            )
            .clicked()
            {
                self.undo();
            }
            if action(
                ui,
                self.history.can_redo(),
                "\u{e7a6}",
                "Redo edit",
                "Ctrl+Y",
                false,
            )
            .clicked()
            {
                self.redo();
            }
            ui_chrome::separator(ui);
            let before = ui
                .scope(|ui| {
                    ui.spacing_mut().interact_size.y = 24.0;
                    ui.spacing_mut().button_padding = vec2(7.0, 0.0);
                    let stroke = if self.original_view {
                        Stroke::new(1.0, ui_chrome::ACCENT)
                    } else {
                        Stroke::new(1.0, ui_chrome::BORDER)
                    };
                    let fill = if self.original_view {
                        ui_chrome::ACCENT_SURFACE
                    } else {
                        ui_chrome::SURFACE
                    };
                    ui.add_sized(
                        vec2(50.0, 24.0),
                        egui::Button::new(RichText::new("Before").size(11.0).color(
                            if self.original_view {
                                ui_chrome::TEXT_PRIMARY
                            } else {
                                ui_chrome::TEXT_SECONDARY
                            },
                        ))
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(4),
                    )
                })
                .inner;
            before.ctx.accesskit_node_builder(before.id, |node| {
                node.set_toggled(self.original_view.into());
            });
            if focus_visible(before)
                .on_hover_text("Compare original snapshot")
                .clicked()
            {
                self.original_view = !self.original_view;
            }
            use ui_chrome::GlyphTransform::{Identity, MirrorX, QuarterTurn};
            for (glyph, label, geometry, transform) in [
                (
                    "\u{e7ad}",
                    "Rotate counterclockwise",
                    Geometry::CounterClockwise,
                    MirrorX,
                ),
                (
                    "\u{e7ad}",
                    "Rotate clockwise",
                    Geometry::Clockwise,
                    Identity,
                ),
                (
                    "\u{e8ab}",
                    "Flip horizontally",
                    Geometry::FlipHorizontal,
                    Identity,
                ),
                (
                    "\u{e8ab}",
                    "Flip vertically",
                    Geometry::FlipVertical,
                    QuarterTurn,
                ),
            ] {
                if ui_chrome::transformed_action(ui, true, glyph, label, "", false, transform)
                    .clicked()
                {
                    self.geometry(geometry, label);
                }
            }
        });
        ui.spacing_mut().interact_size.y = minimum;
    }

    fn dock_tabs(&mut self, ui: &mut Ui) {
        const TAB_HEIGHT: f32 = 28.0;
        let total_width = ui.available_width();
        let (strip_rect, _) = ui.allocate_exact_size(vec2(total_width, TAB_HEIGHT), Sense::hover());
        // Quiet full-width bottom hairline baseline across the tab strip (zero boxes).
        ui.painter().hline(
            strip_rect.x_range(),
            strip_rect.bottom() - 0.5,
            Stroke::new(1.0, ui_chrome::BORDER),
        );
        let tabs = [
            (Tab::Geometry, "Crop", Icon::Crop),
            (Tab::Adjust, "Adjust", Icon::Sliders),
            (Tab::Filters, "Filters", Icon::Filters),
            (Tab::Markup, "Draw", Icon::Pen),
            (Tab::Erase, "Erase", Icon::Eraser),
        ];
        let tab_width = total_width / tabs.len() as f32;
        for (idx, (tab, name, icon)) in tabs.into_iter().enumerate() {
            let selected = self.tab == tab;
            let rect = Rect::from_min_size(
                pos2(strip_rect.left() + idx as f32 * tab_width, strip_rect.top()),
                vec2(tab_width, TAB_HEIGHT),
            );
            let response = ui.interact(
                rect,
                ui.make_persistent_id(("editor-tab", name)),
                Sense::click(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
            });
            response.ctx.accesskit_node_builder(response.id, |node| {
                node.set_toggled(selected.into());
            });
            if response.hovered() && !selected {
                ui.painter().rect_filled(
                    rect.shrink2(vec2(1.0, 2.0)),
                    3.0,
                    ui_chrome::SURFACE_HOVER,
                );
            }
            if response.has_focus() && !response.hovered() {
                ui.painter().rect_stroke(
                    rect.shrink(1.0),
                    3.0,
                    Stroke::new(1.0, ui_chrome::ACCENT_HAIRLINE),
                    egui::StrokeKind::Inside,
                );
            }
            let text_color = if !ui.is_enabled() {
                ui_chrome::TEXT_MUTED
            } else if selected || response.hovered() {
                ui_chrome::TEXT_PRIMARY
            } else {
                ui_chrome::TEXT_SECONDARY
            };
            let icon_color = if !ui.is_enabled() {
                ui_chrome::TEXT_MUTED
            } else if selected {
                ui_chrome::ACCENT
            } else if response.hovered() {
                ui_chrome::TEXT_PRIMARY
            } else {
                ui_chrome::TEXT_SECONDARY
            };

            let font = FontId::proportional(10.5);
            let galley =
                ui.fonts_mut(|fonts| fonts.layout_no_wrap(name.to_owned(), font, text_color));
            let icon_sz = 11.0;
            let gap = 3.5;
            let content_w = icon_sz + gap + galley.size().x;
            let start_x = (rect.center().x - content_w * 0.5).max(rect.left() + 2.0);
            let center_y = rect.center().y - 1.0;
            let icon_rect = Rect::from_center_size(
                pos2(start_x + icon_sz * 0.5, center_y),
                vec2(icon_sz, icon_sz),
            );
            ui_chrome::icons::paint(ui.painter(), icon_rect, icon_sz, icon, icon_color);
            ui.painter().galley(
                pos2(start_x + icon_sz + gap, center_y - galley.size().y * 0.5),
                galley,
                text_color,
            );

            if selected {
                let underline = Rect::from_min_max(
                    pos2(rect.left() + 3.0, rect.bottom() - 1.5),
                    pos2(rect.right() - 3.0, rect.bottom()),
                );
                ui.painter().rect_filled(underline, 0.75, ui_chrome::ACCENT);
            }
            if focus_visible(response).clicked() {
                self.select_tab(tab);
            }
        }
    }

    fn dock_notices(&self, ui: &mut Ui) {
        for (message, failed) in self
            .command_status
            .as_ref()
            .map(|(s, f)| (s.as_str(), *f))
            .into_iter()
            .chain((!self.error.is_empty()).then_some((self.error.as_str(), true)))
        {
            crate::ui_fonts::request(ui.ctx(), message);
            crate::ui_accessibility::announce(
                ui.add(
                    egui::Label::new(RichText::new(message).size(10.5).color(if failed {
                        ui_chrome::ACCENT
                    } else {
                        ui_chrome::TEXT_SECONDARY
                    }))
                    .truncate(),
                ),
            )
            .on_hover_text(message);
        }
    }
}
