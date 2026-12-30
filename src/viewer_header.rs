//! Minimal legacy title area; native commands retain the existing close guard.
use super::*;
#[cfg(test)]
#[path = "viewer_header_tests.rs"]
mod tests;

impl Viewer {
    pub(super) fn top_bar(&mut self, ui: &mut Ui) {
        if self.quicklook_preview {
            self.quickview_top_bar(ui);
            return;
        }
        let ctx = ui.ctx().clone();
        egui::Panel::top("focusview-titlebar")
            .exact_size(crate::ui_chrome::title_height(ui.available_width()))
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                const CAPTION_WIDTH: f32 = 138.;
                let caption =
                    Rect::from_min_max(rect.min, pos2(rect.right() - CAPTION_WIDTH, rect.bottom()));
                let identity_label = crate::ui_chrome::window_label();
                let identity_font = FontId::proportional(12.);
                let identity_color = CREAM.gamma_multiply(0.7);
                let identity = ui.painter().layout_no_wrap(
                    identity_label,
                    identity_font.clone(),
                    identity_color,
                );
                let filename_width = 2. * (caption.right() - 12. - rect.center().x).max(0.);
                let clear_left =
                    2. * (rect.center().x - rect.left() - 22. - identity.size().x).max(0.);
                let centered_width = filename_width.min(clear_left);
                let compact_identity = centered_width < 36.
                    && (self.editor.is_some() || self.nav.selected_path(self.nav.active).is_some());
                let identity = if compact_identity {
                    ui.painter().layout_no_wrap(
                        "FocusView".to_owned(),
                        identity_font,
                        identity_color,
                    )
                } else {
                    identity
                };
                let identity_pos = rect.left_center() + vec2(16., -identity.size().y / 2.);
                let identity_right = identity_pos.x + identity.size().x;
                ui.painter().galley(identity_pos, identity, CREAM);
                let path = self
                    .editor
                    .as_ref()
                    .map(|e| &e.source_path)
                    .or_else(|| self.nav.selected_path(self.nav.active));
                if let Some(path) = path {
                    let name = if self.nav.compare && self.editor.is_none() {
                        path.file_stem()
                    } else {
                        path.file_name()
                    }
                    .unwrap_or_default()
                    .to_string_lossy();
                    crate::ui_fonts::request(&ctx, &name);
                    let title_y = rect.center().y + 6.;
                    let filename = if compact_identity {
                        Rect::from_min_max(
                            pos2(
                                (identity_right + 8.).min(caption.right() - 44.),
                                title_y - 9.,
                            ),
                            pos2(caption.right() - 8., title_y + 9.),
                        )
                    } else {
                        Rect::from_center_size(
                            pos2(rect.center().x, title_y),
                            vec2(centered_width, 18.),
                        )
                    };
                    ui.put(
                        filename,
                        egui::Label::new(RichText::new(name).size(11.).color(CREAM)).truncate(),
                    )
                    .on_hover_text(format!(
                        "{}\n{}",
                        crate::browser::display_path(path),
                        self.monitor.status()
                    ));
                }
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            rect.right_top() - vec2(CAPTION_WIDTH, 0.),
                            vec2(CAPTION_WIDTH, 32.),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Min)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.;
                        ui.spacing_mut().interact_size = vec2(46., 32.);
                        ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                        let widgets = &mut ui.visuals_mut().widgets;
                        widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                        widgets.inactive.bg_stroke = Stroke::NONE;
                        widgets.hovered.weak_bg_fill = crate::ui_chrome::SURFACE_HOVER;
                        widgets.hovered.bg_stroke = Stroke::NONE;
                        widgets.active.weak_bg_fill = crate::ui_chrome::SURFACE_ACTIVE;
                        widgets.active.bg_stroke = Stroke::NONE;
                        for (icon, name, command) in [
                            (
                                crate::ui_chrome::Icon::WindowMinimize,
                                "Minimize",
                                egui::ViewportCommand::Minimized(true),
                            ),
                            (
                                if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
                                    crate::ui_chrome::Icon::WindowRestore
                                } else {
                                    crate::ui_chrome::Icon::WindowMaximize
                                },
                                if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
                                    "Restore"
                                } else {
                                    "Maximize"
                                },
                                egui::ViewportCommand::Maximized(
                                    !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                                ),
                            ),
                            (
                                crate::ui_chrome::Icon::Close,
                                "Close",
                                egui::ViewportCommand::Close,
                            ),
                        ] {
                            let response = ui.add_sized(
                                vec2(46., 32.),
                                egui::Button::new("").corner_radius(0).sense(Sense::CLICK),
                            );
                            let icon_color = if !response.enabled() {
                                crate::ui_chrome::TEXT_MUTED
                            } else if response.hovered() {
                                CREAM
                            } else {
                                QUIET
                            };
                            crate::ui_chrome::icons::paint(
                                ui.painter(),
                                response.rect,
                                10.,
                                icon,
                                icon_color,
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    response.enabled(),
                                    name,
                                )
                            });
                            if response.clicked() {
                                if command == egui::ViewportCommand::Close {
                                    self.request_window_close(&ctx);
                                } else {
                                    ctx.send_viewport_cmd(command);
                                }
                            }
                        }
                    },
                );
                if self.settings_error.is_some()
                    || self.settings.as_ref().is_some_and(|s| s.readonly)
                {
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(Rect::from_min_size(
                            rect.left_top() + vec2(110., 8.),
                            vec2(130., 24.),
                        )),
                        |ui| self.settings_status(ui),
                    );
                }
                // Register after passive title labels so they cannot cover the
                // drag target. Leave the real settings controls interactive.
                let drag_rects = if self.settings_error.is_some()
                    || self.settings.as_ref().is_some_and(|s| s.readonly)
                {
                    vec![
                        Rect::from_min_max(
                            caption.min,
                            pos2(caption.left() + 110., caption.bottom()),
                        ),
                        Rect::from_min_max(pos2(caption.left() + 240., caption.top()), caption.max),
                    ]
                } else {
                    vec![caption]
                };
                let menu_open = egui::Popup::is_any_open(&ctx);
                #[cfg(windows)]
                if let Some(window) = &self.native_gestures {
                    // An upward-opening command menu can overlap the title area.
                    // Win32 caption hit testing must let those clicks reach egui.
                    let captions = if self.fullscreen || menu_open {
                        vec![]
                    } else {
                        drag_rects
                            .iter()
                            .map(|rect| {
                                crate::native_window_gestures::Bounds::from_points(
                                    [rect.left(), rect.top(), rect.right(), rect.bottom()],
                                    ctx.pixels_per_point(),
                                )
                            })
                            .collect()
                    };
                    window.set_captions(captions);
                }
                if menu_open {
                    return;
                }
                for (index, rect) in drag_rects.into_iter().enumerate() {
                    let drag = ui.interact(
                        rect,
                        ui.id().with(("window-drag", index)),
                        Sense::CLICK | Sense::DRAG,
                    );
                    if drag.double_clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(
                            !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                        ));
                    } else if drag.drag_started() {
                        self.begin_window_drag(&ctx);
                    }
                }
            });
    }

    fn quickview_top_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("focusview-quickview-bar")
            .exact_size(38.)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(PANEL))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter();
                // Industrial 1.5 px top vermilion accent hairline + crisp bottom divider.
                painter.hline(
                    rect.x_range(),
                    rect.top() + 0.75,
                    Stroke::new(1.5, ACCENT.gamma_multiply(0.85)),
                );
                painter.hline(
                    rect.x_range(),
                    rect.bottom() - 0.5,
                    Stroke::new(1., DIVIDER),
                );

                // Left: vermilion square marker + QUICKVIEW tag + filename + folder position
                let mut left_x = rect.left() + 14.;
                let cy = rect.center().y;
                painter.rect_filled(
                    Rect::from_center_size(pos2(left_x + 3., cy), vec2(5., 5.)),
                    1.,
                    ACCENT,
                );
                left_x += 12.;

                let tag = ui.fonts_mut(|fonts| {
                    let mut job = egui::text::LayoutJob::simple(
                        "QUICKVIEW".to_owned(),
                        FontId::proportional(9.5),
                        ACCENT,
                        f32::INFINITY,
                    );
                    job.sections[0].format.extra_letter_spacing = 1.8;
                    fonts.layout_job(job)
                });
                let tag_w = tag.size().x;
                painter.galley(pos2(left_x, cy - tag.size().y * 0.5), tag, ACCENT);
                left_x += tag_w + 14.;

                // Right controls: [Open in FocusView] + [Close]
                const RIGHT_CONTROLS_W: f32 = 176.;
                let controls_rect = Rect::from_min_max(
                    pos2(
                        (rect.right() - RIGHT_CONTROLS_W).max(left_x + 40.),
                        rect.top(),
                    ),
                    rect.right_bottom(),
                );

                // Filename + (index/total) clipped cleanly before right controls
                let title_max_x = (controls_rect.left() - 10.).max(left_x + 20.);
                if let Some(path) = self.nav.selected_path(self.nav.active) {
                    let fname = path.file_name().unwrap_or_default().to_string_lossy();
                    crate::ui_fonts::request(&ctx, &fname);
                    let counter = if self.nav.files.len() > 1
                        && let Some(idx) = self.nav.selected[self.nav.active.index()]
                    {
                        format!("  {} / {}", idx + 1, self.nav.files.len())
                    } else {
                        String::new()
                    };
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        &fname,
                        0.,
                        egui::TextFormat {
                            font_id: FontId::proportional(11.5),
                            color: CREAM,
                            ..Default::default()
                        },
                    );
                    if !counter.is_empty() {
                        job.append(
                            &counter,
                            0.,
                            egui::TextFormat {
                                font_id: FontId::proportional(10.5),
                                color: QUIET,
                                ..Default::default()
                            },
                        );
                    }
                    let title_rect = Rect::from_min_max(
                        pos2(left_x, rect.top() + 2.),
                        pos2(title_max_x, rect.bottom() - 2.),
                    );
                    ui.put(
                        title_rect,
                        egui::Label::new(job).truncate().selectable(false),
                    );
                }

                let mut promote = false;
                let mut dismiss = false;
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(controls_rect)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        ui.add_space(6.);
                        let close_btn = ui
                            .add_sized(
                                vec2(28., 26.),
                                egui::Button::new("")
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(4),
                            )
                            .on_hover_text("Close QuickView (Esc)");
                        if close_btn.hovered() {
                            ui.painter().rect_filled(
                                close_btn.rect,
                                4.,
                                crate::ui_chrome::SURFACE_HOVER,
                            );
                        }
                        crate::ui_chrome::icons::paint(
                            ui.painter(),
                            close_btn.rect,
                            10.,
                            crate::ui_chrome::Icon::Close,
                            if close_btn.hovered() { CREAM } else { QUIET },
                        );
                        if close_btn.clicked() {
                            dismiss = true;
                        }

                        let open_btn = ui
                            .add_sized(
                                vec2(128., 24.),
                                egui::Button::new(
                                    RichText::new("Open in FocusView").size(10.5).color(CREAM),
                                )
                                .fill(crate::ui_chrome::SURFACE)
                                .stroke(Stroke::new(1., DIVIDER))
                                .corner_radius(4),
                            )
                            .on_hover_text("Open in full FocusView (Enter)");
                        if open_btn.hovered() {
                            ui.painter().rect_stroke(
                                open_btn.rect,
                                4.,
                                Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if open_btn.clicked() {
                            promote = true;
                        }
                    },
                );

                // Drag strip across the title region so the floating QuickView window is movable.
                let drag_rect =
                    Rect::from_min_max(rect.min, pos2(controls_rect.left(), rect.bottom()));
                #[cfg(windows)]
                if let Some(window) = &self.native_gestures {
                    window.set_captions(vec![crate::native_window_gestures::Bounds::from_points(
                        [
                            drag_rect.left(),
                            drag_rect.top(),
                            drag_rect.right(),
                            drag_rect.bottom(),
                        ],
                        ctx.pixels_per_point(),
                    )]);
                }
                let drag = ui.interact(
                    drag_rect,
                    ui.id().with("quickview-drag"),
                    Sense::CLICK | Sense::DRAG,
                );
                if drag.double_clicked() {
                    promote = true;
                } else if drag.drag_started() {
                    self.begin_window_drag(&ctx);
                }

                if promote {
                    self.promote_quicklook_to_app(&ctx);
                } else if dismiss {
                    self.hide_to_tray(&ctx);
                }
            });
    }
}
