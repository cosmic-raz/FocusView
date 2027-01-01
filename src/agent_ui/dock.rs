//! Native-style right dock. Provider, review and media policy stay with the Agent.
use super::*;
use crate::{
    ui_accessibility::{announce, focus_visible},
    ui_chrome::{
        ACCENT, BORDER, Icon, PANEL, RIGHT_DOCK_MIN_WIDTH, SURFACE, SURFACE_HOVER, TEXT_MUTED,
        TEXT_PRIMARY, TEXT_SECONDARY, icons, menu_selectable, menu_selectable_value,
        right_dock_width_limit, section_heading, style_menu_popup,
    },
};
use egui::{Color32, RichText, Stroke, Ui, pos2, vec2};

pub(crate) const SIDE_BY_SIDE_MIN_WIDTH: f32 = 290.;

fn composer_shortcut(ui: &Ui, key: egui::Key, expected: egui::Modifiers) -> bool {
    ui.input_mut(|input| {
        let matches = |event: &egui::Event| {
            matches!(event, egui::Event::Key {
                key: actual, modifiers, pressed: true, repeat: false, ..
            } if *actual == key && modifiers.matches_exact(expected))
        };
        let pressed = input.events.iter().any(matches);
        if pressed {
            input.events.retain(|event| !matches(event));
        }
        pressed
    })
}

fn ghost_icon_selector(
    ui: &mut Ui,
    width: f32,
    height: f32,
    icon: Icon,
    icon_color: Color32,
    label: &str,
    label_color: Color32,
) -> egui::Response {
    let width = width.max(28.);
    let button = egui::Button::new("")
        .frame_when_inactive(false)
        .min_size(vec2(width, height));
    let response = ui.add_sized(vec2(width, height), button);
    let rect = response.rect;
    let hovered = response.hovered() || response.has_focus();
    if hovered && ui.is_enabled() {
        ui.painter().rect_filled(rect, 4., SURFACE_HOVER);
    }
    let icon_rect =
        egui::Rect::from_center_size(pos2(rect.left() + 10., rect.center().y), vec2(13., 13.));
    icons::paint(ui.painter(), icon_rect, 12., icon, icon_color);
    let chev_rect =
        egui::Rect::from_center_size(pos2(rect.right() - 8., rect.center().y), vec2(9., 9.));
    icons::paint(
        ui.painter(),
        chev_rect,
        8.5,
        Icon::ChevronDown,
        if hovered { TEXT_PRIMARY } else { TEXT_MUTED },
    );
    let text_left = rect.left() + 19.;
    let text_right = (rect.right() - 15.).max(text_left);
    let max_text_width = (text_right - text_left).max(0.);
    if max_text_width > 4. {
        let mut job = egui::text::LayoutJob::single_section(
            label.to_owned(),
            egui::TextFormat::simple(egui::FontId::proportional(10.5), label_color),
        );
        job.wrap = egui::text::TextWrapping {
            max_width: max_text_width,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let pos = pos2(text_left, rect.center().y - galley.size().y * 0.5);
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .galley(pos, galley, label_color);
    }
    response
}

impl Panel {
    pub fn show_dock(&mut self, ui: &mut Ui, preferred_width: &mut f32) {
        let opening = self.drop_surface.take().is_none();
        if !self.visible {
            return;
        }
        if let Err(error) = self.ensure_backend() {
            self.error(error);
        }
        self.poll_thumb_worker(ui.ctx());
        self.ensure_catalog_probed();
        self.poll_catalog(ui.ctx());
        let maximum = right_dock_width_limit(ui.available_width());
        let width = (*preferred_width).min(maximum);
        let enabled = ui.is_enabled() && !self.consent_open();
        let dock = egui::Panel::right("focusview-agent-dock")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(PANEL))
            .show(ui, |ui| {
                let bounds = ui.max_rect();
                ui.set_min_size(bounds.size());
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(egui::accesskit::Role::Group);
                    node.set_label("FocusView AI assistant");
                });
                ui.painter()
                    .vline(bounds.left(), bounds.y_range(), Stroke::new(1., BORDER));
                let grip = egui::Rect::from_min_size(bounds.min, vec2(8., bounds.height()));
                let grip = ui
                    .add_enabled_ui(enabled, |ui| {
                        focus_visible(ui.interact(
                            grip,
                            ui.make_persistent_id("agent-dock-resize"),
                            egui::Sense::click_and_drag(),
                        ))
                    })
                    .inner;
                grip.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        enabled,
                        "Resize AI assistant panel",
                    )
                });
                grip.ctx.accesskit_node_builder(grip.id, |node| {
                    node.set_description("Use Left and Right Arrow keys to resize");
                });
                let grip = grip.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                if grip.clicked() {
                    grip.request_focus();
                }
                let key_delta = if enabled && (grip.has_focus() || grip.gained_focus()) {
                    ui.memory_mut(|memory| {
                        memory.set_focus_lock_filter(
                            grip.id,
                            egui::EventFilter {
                                horizontal_arrows: true,
                                ..Default::default()
                            },
                        );
                    });
                    ui.input_mut(|input| {
                        let left = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                        let right = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight);
                        (i32::from(left) - i32::from(right)) as f32 * 16.
                    })
                } else {
                    0.
                };
                let pointer_delta = if enabled { -grip.drag_delta().x } else { 0. };
                if key_delta + pointer_delta != 0. && maximum >= RIGHT_DOCK_MIN_WIDTH {
                    *preferred_width =
                        (width + key_delta + pointer_delta).clamp(RIGHT_DOCK_MIN_WIDTH, maximum);
                    ui.ctx().request_repaint();
                }
                let compact = width < 250.;
                egui::Frame::NONE
                    .inner_margin(if compact {
                        egui::Margin {
                            left: 10,
                            right: 6,
                            top: 6,
                            bottom: 4,
                        }
                    } else {
                        egui::Margin {
                            left: 14,
                            right: 12,
                            top: 12,
                            bottom: 10,
                        }
                    })
                    .show(ui, |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            self.dock_contents(ui, width, compact, opening)
                        });
                    });
                bounds
            });
        let bounds = dock.inner;
        let dock = dock.response;
        if self.visible {
            self.drop_surface = Some((dock.layer_id, bounds));
            let os_hover = !self.busy()
                && dock.ctx.rect_contains_pointer(dock.layer_id, bounds)
                && dock.ctx.input(|input| !input.raw.hovered_files.is_empty());
            let (internal_active, internal_hover) = self.drag_highlight;
            if os_hover || (internal_active && !self.busy()) {
                let painter = dock.ctx.layer_painter(dock.layer_id);
                let highlighted = os_hover || internal_hover;
                if highlighted {
                    painter.rect_filled(
                        bounds.shrink(4.),
                        6.,
                        crate::ui_chrome::ACCENT_SURFACE.gamma_multiply(0.55),
                    );
                }
                painter.rect_stroke(
                    bounds.shrink(4.),
                    6.,
                    Stroke::new(
                        if highlighted { 1.5 } else { 1. },
                        if highlighted {
                            ACCENT
                        } else {
                            crate::ui_chrome::ACCENT_HAIRLINE
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                if highlighted {
                    let badge_rect = egui::Rect::from_center_size(
                        pos2(bounds.center().x, bounds.center().y),
                        vec2((bounds.width() - 28.).clamp(120., 200.), 32.),
                    );
                    painter.rect_filled(badge_rect, 6., PANEL);
                    painter.rect_stroke(
                        badge_rect,
                        6.,
                        Stroke::new(1., ACCENT),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Drop image to attach",
                        egui::FontId::proportional(11.),
                        TEXT_PRIMARY,
                    );
                }
            }
        }
    }

    fn dock_contents(&mut self, ui: &mut Ui, dock_width: f32, compact: bool, opening: bool) {
        crate::ui_chrome::compact_controls(ui);
        let dock = ui.max_rect().intersect(ui.clip_rect());
        let short = compact && dock.height() < 185.;
        let side_by_side = dock_width >= SIDE_BY_SIDE_MIN_WIDTH;
        let layout = egui::Layout::top_down(egui::Align::Min);
        let prompt_id = ui.make_persistent_id("agent-message");
        let focused = ui
            .memory(|memory| memory.has_focus(prompt_id) || memory.had_focus_last_frame(prompt_id));
        let dock_keys = ui.is_enabled()
            && !egui::Popup::is_any_open(ui.ctx())
            && (focused
                || ui
                    .memory(|m| m.focused())
                    .and_then(|id| ui.ctx().read_response(id))
                    .is_some_and(|widget| dock.contains(widget.rect.center())));
        if dock_keys && composer_shortcut(ui, egui::Key::Escape, egui::Modifiers::NONE) {
            ui.memory_mut(|memory| memory.surrender_focus(prompt_id));
            self.action = Some(Action::FocusViewer);
        }
        let new_shortcut = dock_keys && composer_shortcut(ui, egui::Key::N, egui::Modifiers::CTRL);
        if (opening || std::mem::take(&mut self.focus_prompt_next_frame))
            && ui.is_enabled()
            && !self.busy()
        {
            ui.memory_mut(|memory| memory.request_focus(prompt_id));
        }
        let mut close = false;
        let header =
            egui::Rect::from_min_size(dock.min, vec2(dock.width(), if short { 26. } else { 32. }));
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("agent-header")
                .max_rect(header)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                close = crate::ui_chrome::action(
                    ui,
                    true,
                    "\u{e711}",
                    "Close AI assistant",
                    "Ctrl+Alt+A",
                    false,
                )
                .clicked();
                let new = focus_visible(
                    ui.add(
                        egui::Button::new(RichText::new("New").size(10.5).color(TEXT_SECONDARY))
                            .frame_when_inactive(false)
                            .min_size(vec2(32., 24.)),
                    ),
                );
                new.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        new.enabled(),
                        "Start a new AI conversation",
                    )
                });
                if new.clicked() || new_shortcut {
                    self.new_conversation();
                    ui.memory_mut(|memory| memory.request_focus(prompt_id));
                }
                if !compact {
                    let hist_color = if self.history_open {
                        ACCENT
                    } else {
                        TEXT_SECONDARY
                    };
                    let hist = focus_visible(
                        ui.add(
                            egui::Button::new(
                                RichText::new("History").size(10.5).color(hist_color),
                            )
                            .frame_when_inactive(false)
                            .min_size(vec2(44., 24.)),
                        ),
                    )
                    .on_hover_text("Browse saved FocusView AI chats");
                    if hist.clicked() {
                        self.history_open = !self.history_open;
                        if self.history_open {
                            self.refresh_history();
                        }
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.;
                        section_heading(ui, "FOCUSVIEW AI");
                        ui.add(
                            egui::Label::new(
                                RichText::new(self.header_subtitle())
                                    .size(9.)
                                    .color(TEXT_MUTED),
                            )
                            .truncate(),
                        );
                    });
                }
            },
        );
        if close {
            self.hide();
            ui.ctx().request_repaint();
            return;
        }
        let mut content_top = (header.bottom() + if short { 3. } else { 5. }).min(dock.bottom());
        if !short && !compact && !self.history_open && dock.height() >= 260. {
            let skill_bar =
                egui::Rect::from_min_size(pos2(dock.left(), content_top), vec2(dock.width(), 24.));
            content_top = (skill_bar.bottom() + 4.).min(dock.bottom());
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-skill-bar")
                    .max_rect(skill_bar)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| self.skill_selector_bar(ui, self.busy()),
            );
        }
        let available = egui::Rect::from_min_max(pos2(dock.left(), content_top), dock.max);
        let attach_count = usize::from(self.chosen_input.is_some()) + self.extra_inputs.len();
        let has_image_chips = attach_count > 0;
        let has_context_btn =
            !has_image_chips && (self.is_video_active || self.compare_inputs.is_some());
        let attach_per_row = ((dock_width - 42.).max(48.) / 48.).floor().max(1.) as usize;
        let attach_rows = if has_image_chips {
            attach_count.div_ceil(attach_per_row).min(2)
        } else {
            0
        };
        let attach_h = if attach_rows >= 2 {
            96.
        } else if attach_rows == 1 {
            50.
        } else if has_context_btn {
            26.
        } else {
            0.
        };
        let base_height = if side_by_side {
            122_f32
        } else if compact {
            144.
        } else {
            148.
        };
        let height = (base_height + attach_h).min(available.height().max(0.));
        let composer = egui::Rect::from_min_max(
            pos2(available.left(), available.bottom() - height),
            available.max,
        );
        let messages = egui::Rect::from_min_max(
            available.min,
            pos2(
                available.right(),
                (composer.top() - 6.).max(available.top()),
            ),
        );
        if messages.height() > 4. {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-transcript")
                    .max_rect(messages)
                    .layout(layout),
                |ui| self.conversation_content(ui),
            );
        }
        let composer_inner = egui::Rect::from_min_max(
            pos2(
                composer.left(),
                (composer.top() + 2.).min(composer.bottom()),
            ),
            composer.max,
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("agent-composer")
                .max_rect(composer_inner)
                .layout(layout),
            |ui| {
                ui.set_min_size(composer_inner.size().max(egui::Vec2::ZERO));
                ui.set_clip_rect(composer_inner.intersect(ui.clip_rect()));
                self.composer(ui, prompt_id, focused, compact, short, side_by_side);
            },
        );
    }

    fn header_subtitle(&self) -> String {
        if self.mode != Mode::Chat {
            return self.mode.label().to_owned();
        }
        if let Some(file) = &self.viewport.current_file {
            if let Some((idx, total)) = self.viewport.index_in_folder {
                return format!("{file} · {idx}/{total}");
            }
            return file.clone();
        }
        "Private streaming chat".into()
    }

    fn skill_selector_bar(&mut self, ui: &mut Ui, busy: bool) {
        let active_label = if let Some(path) = &self.selected_custom_skill {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            self.settings.builtin_skill.short_label().to_owned()
        };
        let is_specialized = self.selected_custom_skill.is_some()
            || self.settings.builtin_skill != presets::BuiltinSkill::General;
        ui.add_enabled_ui(!busy, |ui| {
            let text_label = format!("Skill: {active_label}");
            let galley = ui.painter().layout_no_wrap(
                text_label.clone(),
                egui::FontId::proportional(9.5),
                if is_specialized {
                    TEXT_PRIMARY
                } else {
                    TEXT_SECONDARY
                },
            );
            let pill_w = (galley.size().x + 26.).clamp(72., 168.);
            let pill_h = 20.;
            let (rect, pill) = ui.allocate_exact_size(vec2(pill_w, pill_h), egui::Sense::click());
            let pill = focus_visible(pill)
                .on_hover_text("Choose a built-in FocusView photography skill or custom .md skill");
            let hovered = pill.hovered() || pill.has_focus();
            ui.painter().rect_filled(
                rect,
                4.,
                if is_specialized {
                    crate::ui_chrome::ACCENT_SURFACE
                } else if hovered {
                    SURFACE_HOVER
                } else {
                    SURFACE
                },
            );
            ui.painter().rect_stroke(
                rect,
                4.,
                Stroke::new(
                    1.,
                    if is_specialized {
                        crate::ui_chrome::ACCENT_HAIRLINE
                    } else {
                        BORDER
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let text_pos = pos2(rect.left() + 7., rect.center().y - galley.size().y * 0.5);
            ui.painter()
                .with_clip_rect(rect.intersect(ui.clip_rect()))
                .galley(text_pos, galley, TEXT_PRIMARY);
            let chev_rect = egui::Rect::from_center_size(
                pos2(rect.right() - 9., rect.center().y),
                vec2(9., 9.),
            );
            icons::paint(
                ui.painter(),
                chev_rect,
                8.5,
                Icon::ChevronDown,
                if hovered || is_specialized {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                },
            );
            if pill.clicked() {
                self.refresh_custom_skills();
            }
            egui::Popup::menu(&pill).show(|ui| {
                style_menu_popup(ui);
                ui.set_min_width(210.);
                section_heading(ui, "BUILT-IN SKILLS");
                for skill in presets::BuiltinSkill::ALL {
                    let selected = self.selected_custom_skill.is_none()
                        && self.settings.builtin_skill == skill;
                    if menu_selectable(ui, selected, skill.label()).clicked() {
                        self.settings.builtin_skill = skill;
                        self.selected_custom_skill = None;
                        self.status = format!("Active skill: {}.", skill.label());
                        ui.close();
                    }
                }
                if !self.custom_skills.is_empty() {
                    ui.separator();
                    section_heading(ui, "CUSTOM SKILLS (.MD)");
                    let list = self.custom_skills.clone();
                    for custom in list {
                        let selected = self
                            .selected_custom_skill
                            .as_ref()
                            .is_some_and(|p| p == &custom.path);
                        if menu_selectable(ui, selected, &custom.name).clicked() {
                            self.selected_custom_skill = Some(custom.path);
                            self.status = format!("Active custom skill: {}.", custom.name);
                            ui.close();
                        }
                    }
                }
                ui.separator();
                if focus_visible(
                    ui.add(
                        egui::Button::new(
                            RichText::new("Open skills folder…")
                                .size(10.5)
                                .color(TEXT_SECONDARY),
                        )
                        .frame_when_inactive(false),
                    ),
                )
                .clicked()
                {
                    self.open_skills_folder();
                    ui.close();
                }
            });
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new("Type / for commands")
                    .size(9.)
                    .color(TEXT_MUTED),
            );
        });
    }

    fn new_conversation(&mut self) {
        self.stop();
        self.conversation.reset();
        self.session_id = history::new_session_id();
        self.cli_session_id = None;
        self.history_open = false;
        self.applied_rename_cards.clear();
        self.generated_card_cache.clear();
        self.transcript.clear();
        self.prompt.clear();
        self.generated = None;
        self.texture = None;
        self.status = "New private conversation ready.".into();
    }

    fn trigger_slash_command(&mut self, cmd: &presets::SlashCommand) {
        self.mode = Mode::Chat;
        self.history_open = false;
        if cmd.attach_compare {
            if self.compare_inputs.is_some() {
                self.attach_compare_pair();
            } else {
                self.status = "Open Compare view (C) to compare two images.".into();
                self.prompt.clear();
                return;
            }
        } else if cmd.attach_current && self.current_input.is_some() && self.chosen_input.is_none()
        {
            self.attach = true;
        }
        self.prompt = cmd.prompt.to_owned();
        match self.begin_message(true) {
            Ok(()) => {
                if self.draft.is_none() && self.image_permission.is_none() {
                    self.prompt.clear();
                }
            }
            Err(error) => self.error(error),
        }
    }

    fn composer(
        &mut self,
        ui: &mut Ui,
        prompt_id: egui::Id,
        focused: bool,
        compact: bool,
        short: bool,
        side_by_side: bool,
    ) {
        let busy = self.busy();
        let slash_matches = if !busy && !self.history_open {
            presets::matching_slash_commands(&self.prompt)
        } else {
            Vec::new()
        };
        let slash_tab = focused
            && ui.is_enabled()
            && !busy
            && !slash_matches.is_empty()
            && composer_shortcut(ui, egui::Key::Tab, egui::Modifiers::NONE);
        let submit = focused
            && ui.is_enabled()
            && !busy
            && composer_shortcut(ui, egui::Key::Enter, egui::Modifiers::NONE);
        if (slash_tab || submit) && !slash_matches.is_empty() {
            let picked = slash_matches[0];
            self.trigger_slash_command(picked);
            return;
        }
        let content = ui.max_rect().intersect(ui.clip_rect());
        let row_height = if short { 24. } else { 26. };
        let status_height = 14.;
        let card_rect = egui::Rect::from_min_max(
            content.min,
            pos2(
                content.right(),
                (content.bottom() - status_height).max(content.top()),
            ),
        );
        let status_rect = egui::Rect::from_min_max(
            pos2(content.left() + 2., card_rect.bottom() + 2.),
            content.max,
        );

        let card_stroke = if focused {
            Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE)
        } else {
            Stroke::new(1., BORDER)
        };
        let pad_x = if compact { 6. } else { 9. };
        let pad_y = if compact { 5. } else { 7. };
        ui.painter().rect_filled(card_rect, 10., SURFACE);
        ui.painter()
            .rect_stroke(card_rect, 10., card_stroke, egui::StrokeKind::Inside);

        let inner = card_rect.shrink2(vec2(pad_x, pad_y));
        let has_images = self.chosen_input.is_some() || !self.extra_inputs.is_empty();
        let has_context_btn =
            !has_images && (self.is_video_active || self.compare_inputs.is_some());
        let top_h = if has_images {
            46.
        } else if has_context_btn {
            24.
        } else {
            0.
        };
        let toolbar_h = if side_by_side {
            row_height
        } else {
            row_height * 2. + 3.
        };

        // 1. Top row(s) inside the rounded composer card: square thumbnail tiles (Antigravity-style, up to 10)
        let mut cursor_y = inner.top();
        if has_images {
            let mut paths: Vec<PathBuf> = Vec::new();
            if let Some(primary) = &self.chosen_input {
                paths.push(primary.path.clone());
            }
            for extra in &self.extra_inputs {
                paths.push(extra.path.clone());
            }
            let per_row = ((inner.width().max(48.) + 6.) / 48.).floor().max(1.) as usize;
            let row_count = paths.len().div_ceil(per_row).min(2);
            let strip_h = if row_count >= 2 { 90. } else { 44. };
            let thumb_rect = egui::Rect::from_min_size(
                pos2(inner.left(), cursor_y),
                vec2(inner.width().max(0.), strip_h),
            );
            cursor_y = thumb_rect.bottom() + 4.;
            let mut remove_idx: Option<usize> = None;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-attachment-tiles")
                    .max_rect(thumb_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 5.);
                        for (idx, path) in paths.iter().enumerate() {
                            let thumb = self.load_attachment_thumb(ui.ctx(), path);
                            let name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            let (tile_rect, tile_resp) =
                                ui.allocate_exact_size(vec2(42., 42.), egui::Sense::hover());
                            let _ = tile_resp.on_hover_text(&name);
                            paint_square_thumb(ui.painter(), tile_rect, thumb.as_ref());
                            // Corner × dismiss badge on each thumbnail tile
                            if !busy {
                                let badge = egui::Rect::from_center_size(
                                    pos2(tile_rect.right() - 7., tile_rect.top() + 7.),
                                    vec2(14., 14.),
                                );
                                let close_resp = ui
                                    .interact(
                                        badge,
                                        ui.make_persistent_id(("agent-thumb-remove", idx)),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_text(format!("Remove {name}"));
                                ui.painter().circle_filled(
                                    badge.center(),
                                    7.,
                                    if close_resp.hovered() {
                                        ACCENT
                                    } else {
                                        Color32::from_rgba_unmultiplied(12, 12, 14, 220)
                                    },
                                );
                                ui.painter().circle_stroke(
                                    badge.center(),
                                    7.,
                                    Stroke::new(1., BORDER),
                                );
                                ui.painter().text(
                                    badge.center() - vec2(0., 0.5),
                                    egui::Align2::CENTER_CENTER,
                                    "×",
                                    egui::FontId::proportional(10.),
                                    TEXT_PRIMARY,
                                );
                                if close_resp.clicked() {
                                    remove_idx = Some(idx);
                                }
                            }
                        }
                    });
                },
            );
            if let Some(idx) = remove_idx {
                if idx == 0 {
                    if !self.extra_inputs.is_empty() {
                        self.chosen_input = Some(self.extra_inputs.remove(0));
                    } else {
                        self.chosen_input = None;
                        self.attach = false;
                    }
                } else if idx - 1 < self.extra_inputs.len() {
                    self.extra_inputs.remove(idx - 1);
                }
                self.status = "Attachment removed.".into();
            }
        } else if has_context_btn {
            let ctx_rect = egui::Rect::from_min_size(
                pos2(inner.left(), cursor_y),
                vec2(inner.width().max(0.), top_h),
            );
            cursor_y = ctx_rect.bottom() + 3.;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-context-attach")
                    .max_rect(ctx_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    if self.is_video_active {
                        if focus_visible(
                            ui.add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new("Capture current video frame")
                                        .size(9.5)
                                        .color(TEXT_SECONDARY),
                                )
                                .fill(PANEL)
                                .stroke(Stroke::new(1., BORDER))
                                .corner_radius(4),
                            ),
                        )
                        .clicked()
                        {
                            self.action = Some(Action::CaptureVideoFrame { auto_prompt: None });
                        }
                    } else if self.compare_inputs.is_some() {
                        if focus_visible(
                            ui.add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new("Attach both compare panes")
                                        .size(9.5)
                                        .color(TEXT_SECONDARY),
                                )
                                .fill(PANEL)
                                .stroke(Stroke::new(1., BORDER))
                                .corner_radius(4),
                            ),
                        )
                        .clicked()
                        {
                            self.attach_compare_pair();
                        }
                    }
                },
            );
        }

        // 2. Bottom toolbar rect pinned inside the card
        let toolbar_rect = egui::Rect::from_min_max(
            pos2(inner.left(), (inner.bottom() - toolbar_h).max(cursor_y)),
            inner.max,
        );

        // 3. Middle prompt editor rect: ALWAYS occupies all space between thumbnails and toolbar
        let message = egui::Rect::from_min_max(
            pos2(inner.left(), cursor_y),
            pos2(inner.right(), (toolbar_rect.top() - 4.).max(cursor_y)),
        );
        if message.is_positive() {
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-composer-message")
                    .max_rect(message)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.set_clip_rect(message);
                    ui.add_enabled_ui(!busy, |ui| {
                        let prompt = ui.add(
                            egui::TextEdit::multiline(&mut self.prompt)
                                .id(prompt_id)
                                .char_limit(32000)
                                .desired_rows(2)
                                .desired_width(message.width())
                                .min_size(message.size())
                                .font(egui::FontId::proportional(11.5))
                                .hint_text(
                                    egui::RichText::new(
                                        if self.draft.as_ref().is_some_and(|d| d.inline_card) {
                                            "Confirm attachment above (Enter to send)…"
                                        } else if self.task.is_some() {
                                            "Waiting for response…"
                                        } else {
                                            "Ask FocusView AI…"
                                        },
                                    )
                                    .size(11.)
                                    .color(TEXT_MUTED),
                                )
                                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                                    left: 2,
                                    right: 2,
                                    top: 2,
                                    bottom: 0,
                                }))
                                .return_key(egui::KeyboardShortcut::new(
                                    egui::Modifiers::SHIFT,
                                    egui::Key::Enter,
                                )),
                        );
                        prompt.ctx.accesskit_node_builder(prompt.id, |node| {
                            node.set_label("AI message");
                        });
                        focus_visible(prompt);
                    });
                },
            );
        }

        // 4. Bottom toolbar row inside the rounded composer card
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("agent-composer-footer")
                .max_rect(toolbar_rect)
                .layout(egui::Layout::bottom_up(egui::Align::Min)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.;
                    let attach_btn = egui::Button::new("")
                        .frame_when_inactive(false)
                        .min_size(vec2(row_height, row_height));
                    let attach = focus_visible(ui.add_enabled(!busy, attach_btn));
                    icons::paint(
                        ui.painter(),
                        attach.rect,
                        12.,
                        Icon::Plus,
                        if !busy && attach.hovered() {
                            TEXT_PRIMARY
                        } else if !busy {
                            TEXT_SECONDARY
                        } else {
                            TEXT_MUTED
                        },
                    );
                    attach
                        .clone()
                        .on_hover_text("Attach image…")
                        .widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                attach.enabled(),
                                "Choose image…",
                            )
                        });
                    if attach.clicked()
                        && let Some(path) = crate::viewer::native_file_dialog().pick_file()
                    {
                        self.append_or_stage_attachment(&path);
                    }
                    let middle = (ui.available_width() - row_height - 3.).max(28.);
                    if side_by_side {
                        let shield_w = (middle * 0.36).clamp(62., 86.);
                        let sparkle_w = (middle - shield_w - 3.).max(68.);
                        self.shield_access_selector(ui, shield_w, row_height, busy);
                        self.sparkle_model_selector(ui, sparkle_w, row_height, busy);
                    } else {
                        self.sparkle_model_selector(ui, middle, row_height, busy);
                    }
                    if self.task.is_some() {
                        let stop = ui
                            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let button = egui::Button::new("")
                                    .frame_when_inactive(false)
                                    .min_size(vec2(row_height, row_height));
                                let r = focus_visible(ui.add(button));
                                ui.painter().circle_filled(
                                    r.rect.center(),
                                    row_height * 0.45,
                                    crate::ui_chrome::ACCENT_SURFACE,
                                );
                                ui.painter().circle_stroke(
                                    r.rect.center(),
                                    row_height * 0.45,
                                    Stroke::new(1., ACCENT),
                                );
                                ui.painter().rect_filled(
                                    egui::Rect::from_center_size(r.rect.center(), vec2(8., 8.)),
                                    1.5,
                                    ACCENT,
                                );
                                r
                            })
                            .inner
                            .on_hover_text("Stop current operation");
                        stop.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                stop.enabled(),
                                "Cancel current operation",
                            )
                        });
                        if stop.clicked() {
                            self.stop();
                        }
                    } else {
                        let can_send = !busy && !self.prompt.trim().is_empty();
                        let review = ui
                            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let button = egui::Button::new("")
                                    .frame_when_inactive(false)
                                    .min_size(vec2(row_height, row_height));
                                let r = focus_visible(ui.add_enabled(can_send, button));
                                if can_send {
                                    ui.painter().circle_filled(
                                        r.rect.center(),
                                        row_height * 0.45,
                                        crate::ui_chrome::ACCENT_SURFACE,
                                    );
                                    ui.painter().circle_stroke(
                                        r.rect.center(),
                                        row_height * 0.45,
                                        Stroke::new(1., ACCENT),
                                    );
                                }
                                icons::paint(
                                    ui.painter(),
                                    r.rect,
                                    12.,
                                    Icon::Send,
                                    if can_send { ACCENT } else { TEXT_MUTED },
                                );
                                r
                            })
                            .inner
                            .on_hover_text("Send message (Enter)");
                        review.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                review.enabled(),
                                "Send message",
                            )
                        });
                        if review.clicked() || submit {
                            match self.begin_message(true) {
                                Ok(()) => {
                                    if self.draft.is_none() && self.image_permission.is_none() {
                                        self.prompt.clear();
                                    }
                                }
                                Err(error) => self.error(error),
                            }
                        }
                    }
                });
                if !side_by_side {
                    ui.horizontal(|ui| {
                        let w = ui.available_width();
                        self.shield_access_selector(ui, w, row_height, busy);
                    });
                }
            },
        );

        // 5. Subtle status line neatly below the rounded card
        if status_rect.is_positive() {
            let active_mark_count = if self.active_annotation_path.as_ref().is_some_and(|p| {
                self.current_input
                    .as_ref()
                    .is_some_and(|c| crate::live_folder::same_path(&c.path, p))
            }) {
                self.active_annotations.len()
            } else {
                0
            };
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-composer-status")
                    .max_rect(status_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    let status = if self.backend.as_ref().is_some_and(Backend::fixture)
                        && self.status.starts_with("Agent is dormant.")
                    {
                        "Local fixture session · no network or real credentials"
                    } else if self
                        .backend
                        .as_ref()
                        .is_some_and(|backend| !backend.can_send())
                        && self.status.starts_with("Agent is dormant.")
                    {
                        "Network is disabled for this session."
                    } else {
                        &self.status
                    };
                    if active_mark_count > 0 {
                        let mark_text = if active_mark_count == 1 {
                            "● 1 mark · ".to_owned()
                        } else {
                            format!("● {active_mark_count} marks · ")
                        };
                        ui.label(RichText::new(mark_text).size(9.).color(ACCENT));
                    }
                    announce(
                        ui.add(
                            egui::Label::new(RichText::new(status).size(9.).color(TEXT_MUTED))
                                .truncate(),
                        ),
                    );
                },
            );
        }
    }

    fn shield_access_selector(&mut self, ui: &mut Ui, width: f32, height: f32, busy: bool) {
        let short_label = match self.settings.access {
            AccessMode::AskForApproval => {
                if width >= 118. {
                    "Ask for approval"
                } else {
                    "Ask"
                }
            }
            AccessMode::FullAccess => {
                if width >= 104. {
                    "Full access"
                } else {
                    "Auto"
                }
            }
        };
        let icon_color = match self.settings.access {
            AccessMode::AskForApproval => ACCENT,
            AccessMode::FullAccess => TEXT_SECONDARY,
        };
        let response = ui
            .add_enabled_ui(!busy, |ui| {
                let trigger = ghost_icon_selector(
                    ui,
                    width,
                    height,
                    Icon::Shield,
                    icon_color,
                    short_label,
                    TEXT_SECONDARY,
                );
                egui::Popup::menu(&trigger).show(|ui| {
                    style_menu_popup(ui);
                    ui.set_min_width(156.);
                    section_heading(ui, "APPROVAL");
                    menu_selectable_value(
                        ui,
                        &mut self.settings.access,
                        AccessMode::AskForApproval,
                        "Ask for approval",
                    );
                    menu_selectable_value(
                        ui,
                        &mut self.settings.access,
                        AccessMode::FullAccess,
                        "Full access",
                    );
                });
                trigger
            })
            .inner;
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_label("Agent image permissions");
        });
        focus_visible(response).on_hover_text("Image approval mode");
    }

    fn sparkle_model_selector(&mut self, ui: &mut Ui, width: f32, height: f32, busy: bool) {
        let prior = (self.settings.provider, self.mode, self.settings.skill);
        let configured = self.configured_provider_list();
        let offline = self
            .backend
            .as_ref()
            .is_some_and(|backend| !backend.can_send());
        let no_keys = configured.is_empty() || offline;
        let active_model = if self.mode == Mode::Chat {
            self.settings.selected().chat.as_str()
        } else {
            self.settings.selected().image.as_str()
        };
        let display_model = active_model
            .rsplit_once('/')
            .map_or(active_model, |(_, tail)| tail);
        let label = if no_keys {
            "Connect AI…".to_owned()
        } else if self.settings.provider == focusview_cloud::Provider::CodexCli
            && display_model.eq_ignore_ascii_case("default")
        {
            "ChatGPT · CLI".to_owned()
        } else if self.settings.provider == focusview_cloud::Provider::AntigravityCli
            && display_model.eq_ignore_ascii_case("default")
        {
            "Antigravity · CLI".to_owned()
        } else if display_model.is_empty() {
            self.settings.provider.profile().name.to_owned()
        } else {
            display_model.to_owned()
        };
        let options = ui
            .add_enabled_ui(!busy, |ui| {
                let trigger = ghost_icon_selector(
                    ui,
                    width,
                    height,
                    Icon::Sparkle,
                    if no_keys { TEXT_MUTED } else { ACCENT },
                    &label,
                    if no_keys {
                        TEXT_SECONDARY
                    } else {
                        TEXT_PRIMARY
                    },
                );
                egui::Popup::menu(&trigger).show(|ui| {
                    style_menu_popup(ui);
                    ui.set_min_width(214.);
                    if configured.is_empty() {
                        ui.label(
                            RichText::new("No AI provider connected yet.")
                                .size(10.5)
                                .color(TEXT_SECONDARY),
                        );
                        if !offline
                            && focus_visible(
                                ui.add(
                                    egui::Button::new(
                                        RichText::new("Connect with OpenRouter…").color(ACCENT),
                                    )
                                    .frame_when_inactive(false),
                                ),
                            )
                            .clicked()
                        {
                            if let Err(error) = self.start_openrouter_oauth() {
                                self.error(error);
                            }
                            ui.close();
                        }
                        let link = focus_visible(
                            ui.add(
                                egui::Button::new(
                                    RichText::new("Open AI Providers settings…")
                                        .color(TEXT_PRIMARY),
                                )
                                .frame_when_inactive(false),
                            ),
                        );
                        if link.clicked() {
                            self.settings_visible = true;
                            ui.close();
                        }
                    } else {
                        ui.horizontal(|ui| {
                            section_heading(ui, "MODELS");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let refresh_label = if self.refreshing_models {
                                        "Refreshing…"
                                    } else {
                                        "Refresh models"
                                    };
                                    let refresh = focus_visible(
                                        ui.add_enabled(
                                            !self.refreshing_models && !offline,
                                            egui::Button::new(
                                                RichText::new(refresh_label)
                                                    .size(10.)
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .frame_when_inactive(false)
                                            .min_size(vec2(0., 22.)),
                                        ),
                                    );
                                    if refresh.clicked() {
                                        self.refresh_live_models();
                                    }
                                },
                            );
                        });
                        let multi_provider = configured.len() > 1;
                        let mut picked: Option<(focusview_cloud::Provider, String)> = None;
                        egui::ScrollArea::vertical()
                            .id_salt("agent-configured-models")
                            .max_height(210.)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (idx, provider) in configured.iter().copied().enumerate() {
                                    let models = self.available_models(provider);
                                    if models.is_empty() {
                                        continue;
                                    }
                                    if multi_provider {
                                        if idx > 0 {
                                            ui.add_space(4.);
                                        }
                                        section_heading(
                                            ui,
                                            &provider.profile().name.to_ascii_uppercase(),
                                        );
                                    }
                                    let current_for_provider =
                                        self.settings.models.get(&provider).map(|m| {
                                            if self.mode == Mode::Chat {
                                                m.chat.as_str()
                                            } else {
                                                m.image.as_str()
                                            }
                                        });
                                    for model in models {
                                        let is_selected = self.settings.provider == provider
                                            && current_for_provider == Some(model.as_str());
                                        if menu_selectable(ui, is_selected, &model).clicked() {
                                            picked = Some((provider, model));
                                        }
                                    }
                                }
                            });
                        if let Some((provider, model)) = picked {
                            self.settings.provider = provider;
                            if let Some(entry) = self.settings.models.get_mut(&provider) {
                                if self.mode == Mode::Chat {
                                    entry.chat = model;
                                } else {
                                    entry.image = model;
                                }
                            }
                            ui.close();
                        }
                        ui.separator();
                        if focus_visible(
                            ui.add(
                                egui::Button::new("AI Providers & subscriptions…")
                                    .frame_when_inactive(false),
                            ),
                        )
                        .clicked()
                        {
                            self.settings_visible = true;
                            ui.close();
                        }
                    }
                    ui.separator();
                    section_heading(ui, "MODE");
                    for mode in [Mode::Chat, Mode::Generate, Mode::Edit] {
                        menu_selectable_value(ui, &mut self.mode, mode, mode.label());
                    }
                    if self.mode == Mode::Chat {
                        ui.separator();
                        section_heading(ui, "WORKFLOW");
                        for skill in [
                            settings::Skill::Chat,
                            settings::Skill::Viewer,
                            settings::Skill::Custom,
                        ] {
                            menu_selectable_value(
                                ui,
                                &mut self.settings.skill,
                                skill,
                                skill.label(),
                            );
                        }
                        ui.checkbox(
                            &mut self.settings.see_current_image,
                            "Always see currently opened image",
                        );
                    }
                    if (self.chosen_input.is_some() || !self.extra_inputs.is_empty())
                        && ui
                            .add(
                                egui::Button::new("Clear attached image")
                                    .frame_when_inactive(false),
                            )
                            .clicked()
                    {
                        self.chosen_input = None;
                        self.extra_inputs.clear();
                    }
                    ui.checkbox(&mut self.settings.session_context, "Include folder context");
                });
                trigger
            })
            .inner;
        options.ctx.accesskit_node_builder(options.id, |node| {
            node.set_label("AI provider and message options");
        });
        focus_visible(options).on_hover_text("Select AI model and options");
        if prior != (self.settings.provider, self.mode, self.settings.skill) {
            self.conversation.reset();
            self.cli_session_id = None;
            self.streaming.clear();
        }
    }

    fn history_drawer(&mut self, ui: &mut Ui) {
        let mut load_id: Option<String> = None;
        let mut delete_id: Option<String> = None;
        ui.horizontal(|ui| {
            section_heading(ui, "SAVED CHATS");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if focus_visible(
                    ui.add(
                        egui::Button::new(
                            RichText::new("Back to chat")
                                .size(10.)
                                .color(TEXT_SECONDARY),
                        )
                        .frame_when_inactive(false),
                    ),
                )
                .clicked()
                {
                    self.history_open = false;
                }
            });
        });
        ui.add_space(4.);
        if self.history_items.is_empty() {
            ui.label(
                RichText::new(
                    "No saved chats yet. Completed chats are automatically saved locally on this PC.",
                )
                .size(10.5)
                .color(TEXT_MUTED),
            );
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("agent-history-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                for item in &self.history_items {
                    let is_current = item.id == self.session_id;
                    egui::Frame::NONE
                        .fill(SURFACE)
                        .stroke(Stroke::new(
                            1.,
                            if is_current {
                                crate::ui_chrome::ACCENT_HAIRLINE
                            } else {
                                BORDER
                            },
                        ))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let open_btn = focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new(&item.title)
                                                .size(10.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .frame_when_inactive(false)
                                        .truncate(),
                                    ),
                                );
                                if open_btn.clicked() {
                                    load_id = Some(item.id.clone());
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×").size(11.).color(TEXT_MUTED),
                                                )
                                                .frame_when_inactive(false)
                                                .min_size(vec2(18., 18.)),
                                            )
                                            .on_hover_text("Delete saved chat")
                                            .clicked()
                                        {
                                            delete_id = Some(item.id.clone());
                                        }
                                    },
                                );
                            });
                            let mut meta = Vec::new();
                            if let Some(folder) = &item.folder_name {
                                meta.push(folder.clone());
                            }
                            if let Some(file) = &item.active_file {
                                meta.push(file.clone());
                            }
                            meta.push(history::format_relative_age(item.updated_unix));
                            meta.push(format!("{} msgs", item.message_count));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(meta.join(" · ")).size(9.).color(TEXT_MUTED),
                                )
                                .truncate(),
                            );
                        });
                }
            });
        if let Some(id) = delete_id {
            self.delete_history_session(&id);
        } else if let Some(id) = load_id {
            self.load_history_session(&id);
        }
    }

    fn conversation_content(&mut self, ui: &mut Ui) {
        if self.history_open {
            self.history_drawer(ui);
            return;
        }
        let mut applied_grade: Option<focusview_edit::edit_model::Adjustments> = None;
        let mut copied_now: Option<usize> = None;
        let mut copied_custom: Option<(String, String)> = None;
        let mut metadata_write: Option<(Option<String>, Option<String>)> = None;
        let mut open_sibling: Option<String> = None;
        let mut compare_sibling: Option<String> = None;
        let mut toggle_favorite = false;
        let mut apply_rename: Option<(usize, cards::RenameProposal)> = None;
        let mut undo_rename = false;
        let mut open_generated: Option<PathBuf> = None;
        let mut save_generated: Option<PathBuf> = None;
        let mut compare_generated: Option<PathBuf> = None;
        let mut inline_approve = false;
        let mut inline_decline = false;
        let mut quick_action: Option<(String, bool, bool, bool)> = None;
        let mut picked_slash: Option<&'static presets::SlashCommand> = None;

        // Pre-warm cached thumbnails for visible user bubbles and inline generated images.
        let visible_start = self.transcript.len().saturating_sub(14);
        let bubble_paths: Vec<PathBuf> = self.transcript[visible_start..]
            .iter()
            .filter(|e| e.role == "YOU")
            .flat_map(|e| e.attachment_paths.iter().cloned())
            .collect();
        for p in &bubble_paths {
            let _ = self.load_attachment_thumb(ui.ctx(), p);
        }
        let mut inline_paths: Vec<PathBuf> = Vec::new();
        for (offset, entry) in self.transcript[visible_start..].iter().enumerate() {
            if entry.role != "ASSISTANT" {
                continue;
            }
            let idx = visible_start + offset;
            let content_len = entry.content.len();
            let cached_paths = match self.generated_card_cache.get(&idx) {
                Some((len, _, paths)) if *len == content_len => paths.clone(),
                _ => {
                    let snippet: String = entry.content.chars().take(8000).collect();
                    let sanitized = cards::sanitize_leaked_temp_links(
                        &snippet,
                        self.viewport.current_file.as_deref(),
                    );
                    let (after_grade, _) = super::grade::extract_grade(&sanitized);
                    let (after_meta, _) = cards::extract_metadata(&after_grade);
                    let (after_rename, _) = cards::extract_rename(&after_meta);
                    let (body, extracted) = cards::extract_generated_images(&after_rename);
                    self.generated_card_cache
                        .insert(idx, (content_len, body, extracted.clone()));
                    extracted
                }
            };
            inline_paths.extend(cached_paths);
        }
        for p in &inline_paths {
            let _ = self.load_inline_image_thumb(ui.ctx(), p);
        }

        let slash_matches = if !self.busy() {
            presets::matching_slash_commands(&self.prompt)
        } else {
            Vec::new()
        };
        let slash_h = if slash_matches.is_empty() {
            0.
        } else {
            (slash_matches.len().min(5) as f32 * 30. + 22.).min(ui.available_height() * 0.55)
        };
        let total_rect = ui.available_rect_before_wrap();
        let scroll_rect = egui::Rect::from_min_max(
            total_rect.min,
            pos2(
                total_rect.right(),
                (total_rect.bottom() - slash_h).max(total_rect.top()),
            ),
        );

        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("agent-messages-scroll-wrap")
                .max_rect(scroll_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("agent-conversation")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 11.;
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            let empty = self.transcript.is_empty()
                                && self.streaming.is_empty()
                                && self.generated.is_none()
                                && self.draft.is_none();
                            if empty && !self.busy() {
                                self.quick_action_chips(ui, &mut quick_action);
                            }
                            let copied_idx = self
                                .copied_index
                                .filter(|(_, at)| {
                                    at.elapsed() < std::time::Duration::from_millis(1500)
                                })
                                .map(|(i, _)| i);
                            let can_act =
                                self.current_input.is_some() || self.chosen_input.is_some();
                            let current_file = self.viewport.current_file.as_deref();
                            let siblings = &self.viewport.sibling_files;
                            let selected_files = &self.viewport.selected_files;
                            let is_favorite = self.viewport.is_favorite;
                            let thumbs = &self.attachment_thumbs;
                            let inline_thumbs = &self.inline_image_thumbs;
                            let applied_renames = &self.applied_rename_cards;
                            let has_undo = self.has_rename_undo;
                            let generated_cache = &self.generated_card_cache;
                            let total = self.transcript.len();
                            let start = total.saturating_sub(14);
                            let last_assistant_idx = self.transcript[start..]
                                .iter()
                                .enumerate()
                                .rev()
                                .find(|(_, e)| e.role == "ASSISTANT")
                                .map(|(o, _)| start + o);
                            for (offset, entry) in self.transcript[start..].iter().enumerate() {
                                let idx = start + offset;
                                let precomputed_generated = generated_cache
                                    .get(&idx)
                                    .filter(|(len, _, _)| *len == entry.content.len())
                                    .map(|(_, body, paths)| (body.as_str(), paths.as_slice()));
                                let card_out = message_card(
                                    ui,
                                    entry,
                                    copied_idx == Some(idx),
                                    can_act,
                                    current_file,
                                    siblings,
                                    selected_files,
                                    is_favorite,
                                    last_assistant_idx == Some(idx),
                                    thumbs,
                                    inline_thumbs,
                                    applied_renames.contains(&idx),
                                    has_undo,
                                    precomputed_generated,
                                );
                                if card_out.copied {
                                    let snippet: String =
                                        entry.content.chars().take(8000).collect();
                                    ui.ctx().copy_text(snippet);
                                    copied_now = Some(idx);
                                }
                                if let Some((label, text)) = card_out.copy_text {
                                    copied_custom = Some((label, text));
                                }
                                if let Some(adj) = card_out.apply_grade {
                                    applied_grade = Some(adj);
                                }
                                if let Some(mw) = card_out.write_metadata {
                                    metadata_write = Some(mw);
                                }
                                if let Some(name) = card_out.open_sibling {
                                    open_sibling = Some(name);
                                }
                                if let Some(name) = card_out.compare_sibling {
                                    compare_sibling = Some(name);
                                }
                                if card_out.toggle_favorite {
                                    toggle_favorite = true;
                                }
                                if let Some(prop) = card_out.apply_rename {
                                    apply_rename = Some((idx, prop));
                                }
                                if card_out.undo_rename {
                                    undo_rename = true;
                                }
                                if let Some(path) = card_out.open_generated {
                                    open_generated = Some(path);
                                }
                                if let Some(path) = card_out.save_generated {
                                    save_generated = Some(path);
                                }
                                if let Some(path) = card_out.compare_generated {
                                    compare_generated = Some(path);
                                }
                            }
                            if !self.streaming.is_empty() {
                                let stream_entry = history::ChatEntry::new(
                                    "STREAMING",
                                    cards::sanitize_leaked_temp_links(
                                        &self.streaming,
                                        self.viewport.current_file.as_deref(),
                                    ),
                                );
                                let _ = message_card(
                                    ui,
                                    &stream_entry,
                                    false,
                                    false,
                                    current_file,
                                    &[],
                                    &[],
                                    false,
                                    false,
                                    thumbs,
                                    inline_thumbs,
                                    false,
                                    false,
                                    None,
                                );
                            } else if self.task.is_some() && self.preparing.is_none() {
                                let elapsed =
                                    self.task_started_at.map_or(0, |t| t.elapsed().as_secs());
                                ui.horizontal(|ui| {
                                    ui.add_space(2.);
                                    ui.add(egui::Spinner::new().size(12.).color(ACCENT));
                                    ui.label(
                                        RichText::new(if elapsed >= 2 {
                                            format!("Thinking… {elapsed}s")
                                        } else {
                                            "Thinking…".into()
                                        })
                                        .size(10.5)
                                        .color(TEXT_MUTED),
                                    );
                                });
                                ui.ctx()
                                    .request_repaint_after(std::time::Duration::from_millis(250));
                            }
                            if let Some(draft) = self.draft.as_mut().filter(|d| d.inline_card) {
                                if !egui::Popup::is_any_open(ui.ctx())
                                    && composer_shortcut(
                                        ui,
                                        egui::Key::Enter,
                                        egui::Modifiers::NONE,
                                    )
                                {
                                    inline_approve = true;
                                }
                                inline_review_card(
                                    ui,
                                    draft,
                                    self.task.is_none(),
                                    &mut inline_approve,
                                    &mut inline_decline,
                                );
                            }
                            self.generated_preview(ui);
                        });
                    });
            },
        );

        if !slash_matches.is_empty() && slash_h > 20. {
            let popup_rect = egui::Rect::from_min_max(
                pos2(
                    total_rect.left(),
                    (total_rect.bottom() - slash_h + 4.).max(total_rect.top()),
                ),
                total_rect.max,
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt("agent-slash-palette")
                    .max_rect(popup_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    egui::Frame::NONE
                        .fill(SURFACE)
                        .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            section_heading(ui, "COMMANDS · ENTER OR CLICK");
                            egui::ScrollArea::vertical()
                                .id_salt("agent-slash-list")
                                .max_height((slash_h - 24.).max(24.))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.;
                                    for cmd in &slash_matches {
                                        let row = ui.horizontal(|ui| {
                                            let btn = focus_visible(
                                                ui.add(
                                                    egui::Button::new(
                                                        RichText::new(cmd.command)
                                                            .font(egui::FontId::monospace(10.5))
                                                            .color(ACCENT),
                                                    )
                                                    .frame_when_inactive(false),
                                                ),
                                            );
                                            let lbl = ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{} — {}",
                                                        cmd.label, cmd.description
                                                    ))
                                                    .size(9.5)
                                                    .color(TEXT_SECONDARY),
                                                )
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                            );
                                            btn.clicked() || lbl.clicked()
                                        });
                                        if row.inner {
                                            picked_slash = Some(*cmd);
                                        }
                                    }
                                });
                        });
                },
            );
        }

        if let Some(idx) = copied_now {
            self.copied_index = Some((idx, std::time::Instant::now()));
        }
        if let Some((label, text)) = copied_custom {
            ui.ctx().copy_text(text);
            self.status = format!("Copied {label} to clipboard.");
        }
        if let Some(adj) = applied_grade {
            self.action = Some(Action::ApplyGrade(adj));
        }
        if let Some((title, keywords)) = metadata_write {
            self.action = Some(Action::WriteMetadata { title, keywords });
        }
        if let Some(name) = open_sibling {
            self.action = Some(Action::OpenSibling(name));
        }
        if let Some(name) = compare_sibling {
            self.action = Some(Action::CompareSibling(name));
        }
        if toggle_favorite {
            self.action = Some(Action::ToggleFavorite);
        }
        if let Some((card_index, proposal)) = apply_rename {
            self.action = Some(Action::ApplyBatchRename {
                card_index,
                proposal,
            });
        } else if undo_rename {
            self.action = Some(Action::UndoLastRename);
        }
        if let Some(path) = open_generated {
            self.action = Some(Action::Open(path));
        } else if let Some(path) = save_generated {
            self.action = Some(Action::SaveGeneratedToFolder(path));
        } else if let Some(path) = compare_generated {
            self.action = Some(Action::ComparePreview(path));
        }
        if let Some(cmd) = picked_slash {
            self.trigger_slash_command(cmd);
        }
        if inline_approve && let Err(error) = self.approve() {
            self.error(error);
        }
        if inline_decline {
            self.decline();
        }
        if let Some((prompt, attach_current, attach_compare, capture_video)) = quick_action {
            self.mode = Mode::Chat;
            if capture_video {
                self.action = Some(Action::CaptureVideoFrame {
                    auto_prompt: Some(prompt),
                });
            } else {
                if attach_compare {
                    self.attach_compare_pair();
                } else if attach_current {
                    self.attach = true;
                }
                self.prompt = prompt;
                if let Err(error) = self.begin_message(true) {
                    self.error(error);
                }
            }
        }
    }

    fn quick_action_chips(&self, ui: &mut Ui, picked: &mut Option<(String, bool, bool, bool)>) {
        let configured = self.configured_provider_list();
        if configured.is_empty() {
            return;
        }
        let has_photo = self.current_input.is_some() || self.chosen_input.is_some();
        let chips: &[(&str, &str, bool, bool, bool)] = if self.compare_inputs.is_some() {
            &[
                (
                    "Compare both shots",
                    "Compare these two photos side-by-side: sharpness, exposure, color balance, composition, and which is stronger.",
                    false,
                    true,
                    false,
                ),
                (
                    "Which is sharper?",
                    "Inspect both photos closely and tell me which one has better focus and micro-contrast, and why.",
                    false,
                    true,
                    false,
                ),
            ]
        } else if self.is_video_active {
            &[
                (
                    "Analyze current frame",
                    "Analyze this video frame: lighting, framing, subject, and any visual details worth noting.",
                    false,
                    false,
                    true,
                ),
                (
                    "Suggest thumbnail & title",
                    "Based on this video frame, suggest 3 punchy thumbnail title ideas and composition improvements.",
                    false,
                    false,
                    true,
                ),
            ]
        } else if has_photo {
            &[
                (
                    "Stock & commercial QC",
                    "Review this photo for commercial stock platforms like Adobe Stock: inspect realism, technical sharpness, lighting, copy space, distracting elements, and give concrete improvements.",
                    true,
                    false,
                    false,
                ),
                (
                    "Title & SEO keywords",
                    "Generate commercial stock metadata for this photo. Return a fenced ```focusview-metadata JSON block containing: title (<= 70 chars), description, category, and keywords (array of 35 ranked search terms).",
                    true,
                    false,
                    false,
                ),
                (
                    "Critique shot",
                    "Give a concise photography critique of this photo: composition, lighting, color, and one concrete improvement.",
                    true,
                    false,
                    false,
                ),
                (
                    "Suggest color grade",
                    "Suggest a tasteful non-destructive color grade for this photo. Briefly explain the look, then include a fenced ```focusview-grade JSON block with keys chosen from: name, exposure (-2..2), brightness (-100..100), contrast (-100..100), highlights (-100..100), shadows (-100..100), saturation (-100..100), warmth (-100..100), tint (-100..100), clarity (-100..100), fade (0..100), grain (0..100), sharpness (0..100), vignette (0..100), filter (Clean/Warm/Cool/Fade/Punch/Mono/Vivid/Matte/Film/Sepia/Cyan/Rose/Noir/Soft/Dramatic), filter_strength (0..100).",
                    true,
                    false,
                    false,
                ),
                (
                    "Reverse-engineer prompt",
                    "Reverse-engineer a detailed, reusable image generation prompt capturing the lighting, lens, subject, and style of this photo.",
                    true,
                    false,
                    false,
                ),
                (
                    "Extract text",
                    "Transcribe all legible text visible in this image accurately, preserving line breaks.",
                    true,
                    false,
                    false,
                ),
            ]
        } else {
            return;
        };

        ui.add_space(4.);
        section_heading(ui, "QUICK ACTIONS");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5., 5.);
            for &(label, prompt, attach_cur, attach_cmp, cap_vid) in chips {
                let btn = focus_visible(
                    ui.add(
                        egui::Button::new(RichText::new(label).size(10.).color(TEXT_PRIMARY))
                            .fill(SURFACE)
                            .stroke(Stroke::new(1., BORDER))
                            .corner_radius(4),
                    ),
                );
                if btn.clicked() {
                    *picked = Some((prompt.to_owned(), attach_cur, attach_cmp, cap_vid));
                }
            }
        });
    }

    pub(super) fn poll_thumb_worker(&mut self, ctx: &egui::Context) {
        let mut completed = Vec::new();
        if let Some(worker) = &self.thumb_worker {
            while let Ok(item) = worker.rx.try_recv() {
                completed.push(item);
            }
        }
        for item in completed {
            self.inflight_thumbs
                .remove(&(item.path.clone(), item.inline));
            self.thumb_touch_clock = self.thumb_touch_clock.wrapping_add(1);
            let tick = self.thumb_touch_clock;
            if item.inline {
                Self::evict_oldest_thumb(
                    &mut self.inline_image_thumbs,
                    &mut self.inline_thumb_lru,
                    32,
                );
                let tex = item.image.map(|color| {
                    ctx.load_texture(
                        format!("agent-inline-gen-{}", item.path.to_string_lossy()),
                        color,
                        egui::TextureOptions::LINEAR,
                    )
                });
                self.inline_image_thumbs.insert(item.path.clone(), tex);
                self.inline_thumb_lru.insert(item.path, tick);
            } else {
                Self::evict_oldest_thumb(
                    &mut self.attachment_thumbs,
                    &mut self.attachment_thumb_lru,
                    160,
                );
                let tex = item.image.map(|color| {
                    ctx.load_texture(
                        format!("agent-attach-thumb-{}", item.path.to_string_lossy()),
                        color,
                        egui::TextureOptions::LINEAR,
                    )
                });
                self.attachment_thumbs.insert(item.path.clone(), tex);
                self.attachment_thumb_lru.insert(item.path, tick);
            }
        }
    }

    fn evict_oldest_thumb(
        map: &mut std::collections::BTreeMap<PathBuf, Option<egui::TextureHandle>>,
        lru: &mut std::collections::BTreeMap<PathBuf, u64>,
        cap: usize,
    ) {
        while map.len() >= cap {
            let oldest = lru
                .iter()
                .min_by_key(|(_, tick)| *tick)
                .map(|(k, _)| k.clone())
                .or_else(|| map.keys().next().cloned());
            let Some(victim) = oldest else {
                break;
            };
            map.remove(&victim);
            lru.remove(&victim);
        }
    }

    fn queue_thumb_decode(
        &mut self,
        ctx: &egui::Context,
        path: &std::path::Path,
        max_edge: u32,
        inline: bool,
    ) {
        if self.closing || self.backend.as_ref().is_some_and(Backend::fixture) {
            return;
        }
        let key = (path.to_path_buf(), inline);
        if self.inflight_thumbs.contains(&key) || self.inflight_thumbs.len() >= 64 {
            return;
        }
        if self.thumb_worker.is_none() {
            let (job_tx, job_rx) = std::sync::mpsc::channel::<ThumbJob>();
            let (done_tx, done_rx) = std::sync::mpsc::channel::<ThumbDecoded>();
            let wake = ctx.clone();
            if let Ok(join) = std::thread::Builder::new()
                .name("focusview-agent-thumbs".into())
                .spawn(move || {
                    while let Ok(job) = job_rx.recv() {
                        let image = decode_bounded_agent_thumb(&job.path, job.max_edge, job.inline);
                        if done_tx
                            .send(ThumbDecoded {
                                path: job.path,
                                inline: job.inline,
                                image,
                            })
                            .is_err()
                        {
                            break;
                        }
                        wake.request_repaint();
                    }
                })
            {
                self.thumb_worker = Some(ThumbWorker {
                    tx: Some(job_tx),
                    rx: done_rx,
                    join: Some(join),
                });
            }
        }
        if let Some(tx) = self.thumb_worker.as_ref().and_then(|w| w.tx.as_ref())
            && tx
                .send(ThumbJob {
                    path: path.to_path_buf(),
                    max_edge,
                    inline,
                })
                .is_ok()
        {
            self.inflight_thumbs.insert(key);
        }
    }

    fn load_attachment_thumb(
        &mut self,
        ctx: &egui::Context,
        path: &std::path::Path,
    ) -> Option<egui::TextureHandle> {
        if let Some(existing) = self.attachment_thumbs.get(path).cloned() {
            self.thumb_touch_clock = self.thumb_touch_clock.wrapping_add(1);
            self.attachment_thumb_lru
                .insert(path.to_path_buf(), self.thumb_touch_clock);
            return existing;
        }
        self.queue_thumb_decode(ctx, path, 64, false);
        None
    }

    fn load_inline_image_thumb(
        &mut self,
        ctx: &egui::Context,
        path: &std::path::Path,
    ) -> Option<egui::TextureHandle> {
        if let Some(existing) = self.inline_image_thumbs.get(path).cloned() {
            self.thumb_touch_clock = self.thumb_touch_clock.wrapping_add(1);
            self.inline_thumb_lru
                .insert(path.to_path_buf(), self.thumb_touch_clock);
            return existing;
        }
        self.queue_thumb_decode(ctx, path, 512, true);
        None
    }

    fn generated_preview(&mut self, ui: &mut Ui) {
        let Some(output) = &self.generated else {
            return;
        };
        ui.label(
            RichText::new(format!(
                "Unsaved preview · {} × {}",
                output.size()[0],
                output.size()[1]
            ))
            .size(10.)
            .color(TEXT_SECONDARY),
        );
        let texture = self.texture.get_or_insert_with(|| {
            let pixels = &output.preview;
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [pixels.width() as usize, pixels.height() as usize],
                pixels.as_raw(),
            );
            ui.ctx().load_texture(
                "agent-generated-preview",
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        ui.add(egui::Image::new(&*texture).max_size(vec2(ui.available_width(), 140.)));
        let path = ui.label(
            RichText::new("New PNG copy path")
                .size(10.)
                .color(TEXT_SECONDARY),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.output_path)
                .char_limit(32767)
                .desired_width(ui.available_width()),
        )
        .labelled_by(path.id);
        ui.add_enabled_ui(self.task.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if focus_visible(ui.button("Choose copy path…")).clicked()
                    && let Some(path) = crate::viewer::native_file_dialog()
                        .add_filter("PNG copy", &["png"])
                        .set_file_name("focusview-ai-copy.png")
                        .save_file()
                {
                    self.output_path = path.to_string_lossy().into_owned();
                }
                if focus_visible(ui.add_enabled(
                    !self.output_path.is_empty(),
                    egui::Button::new("Save new PNG copy"),
                ))
                .clicked()
                    && let Err(error) = self.save_preview()
                {
                    self.error(error);
                }
            });
        });
        if let Some(path) = self.last_copy.clone() {
            ui.horizontal_wrapped(|ui| {
                if focus_visible(ui.button("Open saved copy")).clicked() {
                    self.action = Some(Action::Open(path.clone()));
                }
                if focus_visible(ui.button("Compare with original")).clicked() {
                    self.action = Some(Action::ComparePreview(path));
                }
            });
        }
    }
}

fn inline_review_card(
    ui: &mut Ui,
    draft: &mut Draft,
    enabled: bool,
    approve: &mut bool,
    decline: &mut bool,
) {
    egui::Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("CONFIRM ATTACHMENT").size(9.).color(ACCENT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            draft.review.provider.profile().name,
                            draft.model
                        ))
                        .size(9.)
                        .color(TEXT_MUTED),
                    );
                });
            });
            if let Some(source) = &draft.source {
                let extra_count = draft.extra_sources.len();
                let kb = draft.review.attachment_bytes.div_ceil(1024);
                let meta = if extra_count > 0 {
                    format!("{} metadata-free JPEGs · {} KB total", 1 + extra_count, kb)
                } else {
                    format!(
                        "Metadata-free JPEG · {} × {} · {} KB",
                        source.size[0], source.size[1], kb
                    )
                };
                ui.label(RichText::new(meta).size(9.5).color(TEXT_SECONDARY));
                let texture = draft.attachment_texture.get_or_insert_with(|| {
                    let pixels = &source.preview;
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [pixels.width() as usize, pixels.height() as usize],
                        pixels.as_raw(),
                    );
                    ui.ctx().load_texture(
                        "agent-inline-preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    )
                });
                ui.add(egui::Image::new(&*texture).max_size(vec2(ui.available_width(), 108.)));
            }
            ui.add_space(4.);
            ui.horizontal(|ui| {
                let send_btn = focus_visible(
                    ui.add_enabled(
                        enabled,
                        egui::Button::new(RichText::new("Send now").size(10.5).color(TEXT_PRIMARY))
                            .fill(crate::ui_chrome::ACCENT_SURFACE)
                            .stroke(Stroke::new(1., ACCENT))
                            .corner_radius(4),
                    ),
                );
                if send_btn.clicked() {
                    *approve = true;
                }
                if focus_visible(
                    ui.add(
                        egui::Button::new(RichText::new("Cancel").size(10.5).color(TEXT_SECONDARY))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1., BORDER))
                            .corner_radius(4),
                    ),
                )
                .clicked()
                {
                    *decline = true;
                }
            });
        });
}

struct CardOutput {
    copied: bool,
    copy_text: Option<(String, String)>,
    apply_grade: Option<focusview_edit::edit_model::Adjustments>,
    write_metadata: Option<(Option<String>, Option<String>)>,
    open_sibling: Option<String>,
    compare_sibling: Option<String>,
    toggle_favorite: bool,
    apply_rename: Option<cards::RenameProposal>,
    undo_rename: bool,
    open_generated: Option<PathBuf>,
    save_generated: Option<PathBuf>,
    compare_generated: Option<PathBuf>,
}

fn paint_square_thumb(
    painter: &egui::Painter,
    tile_rect: egui::Rect,
    thumb: Option<&egui::TextureHandle>,
) {
    painter.rect_filled(tile_rect, 6., crate::ui_chrome::CANVAS);
    if let Some(tex) = thumb {
        let sz = tex.size_vec2();
        let uv = if sz.x > sz.y && sz.y > 0. {
            let inset = (1.0 - sz.y / sz.x) * 0.5;
            egui::Rect::from_min_max(pos2(inset, 0.), pos2(1.0 - inset, 1.))
        } else if sz.y > sz.x && sz.x > 0. {
            let inset = (1.0 - sz.x / sz.y) * 0.5;
            egui::Rect::from_min_max(pos2(0., inset), pos2(1., 1.0 - inset))
        } else {
            egui::Rect::from_min_max(pos2(0., 0.), pos2(1., 1.))
        };
        painter.image(tex.id(), tile_rect.shrink(1.), uv, Color32::WHITE);
    }
    painter.rect_stroke(
        tile_rect,
        6.,
        Stroke::new(1., BORDER),
        egui::StrokeKind::Inside,
    );
}

#[allow(clippy::too_many_arguments)]
fn message_card(
    ui: &mut Ui,
    entry: &history::ChatEntry,
    just_copied: bool,
    can_act: bool,
    current_file: Option<&str>,
    siblings: &[String],
    selected_files: &[String],
    is_favorite: bool,
    is_latest_assistant: bool,
    thumbs: &std::collections::BTreeMap<PathBuf, Option<egui::TextureHandle>>,
    inline_thumbs: &std::collections::BTreeMap<PathBuf, Option<egui::TextureHandle>>,
    rename_applied: bool,
    has_rename_undo: bool,
    precomputed_generated: Option<(&str, &[PathBuf])>,
) -> CardOutput {
    let role = entry.role.as_str();
    let is_user = role == "YOU";
    let is_error = role == "ERROR";
    let is_assistant = role == "ASSISTANT";
    let is_streaming = role == "STREAMING";
    let mut output = CardOutput {
        copied: false,
        copy_text: None,
        apply_grade: None,
        write_metadata: None,
        open_sibling: None,
        compare_sibling: None,
        toggle_favorite: false,
        apply_rename: None,
        undo_rename: false,
        open_generated: None,
        save_generated: None,
        compare_generated: None,
    };
    let snippet: String = entry.content.chars().take(8000).collect();
    let sanitized = if is_assistant || is_streaming {
        cards::sanitize_leaked_temp_links(&snippet, current_file)
    } else {
        snippet
    };
    let (after_grade, grade) = if is_assistant {
        super::grade::extract_grade(&sanitized)
    } else {
        (sanitized, None)
    };
    let (after_meta, metadata) = if is_assistant {
        cards::extract_metadata(&after_grade)
    } else {
        (after_grade, None)
    };
    let (after_rename, rename_proposal) = if is_assistant {
        cards::extract_rename(&after_meta)
    } else {
        (after_meta, None)
    };
    let (body, generated_images) = if is_assistant {
        if let Some((cached_body, cached_paths)) = precomputed_generated {
            (cached_body.to_owned(), cached_paths.to_vec())
        } else {
            cards::extract_generated_images(&after_rename)
        }
    } else {
        (after_rename, Vec::new())
    };
    let mentioned_siblings = if is_assistant && !siblings.is_empty() {
        cards::find_mentioned_siblings(&body, current_file, siblings)
    } else {
        Vec::new()
    };

    // Natural user message: soft right-aligned obsidian chat bubble with Antigravity-style square thumbnails.
    if is_user {
        let max_bubble = (ui.available_width() * 0.88).max(120.);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            egui::Frame::NONE
                .fill(SURFACE)
                .stroke(Stroke::new(1., BORDER))
                .corner_radius(11)
                .inner_margin(egui::Margin::symmetric(11, 7))
                .show(ui, |ui| {
                    ui.set_max_width(max_bubble);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 5.;
                        if !entry.attachments.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(5., 5.);
                                for (i, name) in entry.attachments.iter().enumerate() {
                                    let thumb = entry
                                        .attachment_paths
                                        .get(i)
                                        .and_then(|p| thumbs.get(p))
                                        .and_then(|opt| opt.as_ref());
                                    if let Some(tex) = thumb {
                                        let (tile_rect, resp) = ui.allocate_exact_size(
                                            vec2(44., 44.),
                                            egui::Sense::hover(),
                                        );
                                        let _ = resp.on_hover_text(name);
                                        paint_square_thumb(ui.painter(), tile_rect, Some(tex));
                                    } else {
                                        egui::Frame::NONE
                                            .fill(PANEL)
                                            .stroke(Stroke::new(1., BORDER))
                                            .corner_radius(4)
                                            .inner_margin(egui::Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(name)
                                                        .size(9.)
                                                        .color(TEXT_SECONDARY),
                                                );
                                            });
                                    }
                                }
                            });
                        }
                        ui.add(
                            egui::Label::new(RichText::new(&body).size(11.5).color(TEXT_PRIMARY))
                                .selectable(true)
                                .wrap(),
                        );
                    });
                });
        });
        return output;
    }

    // Calm vermilion-hairline error notice.
    if is_error {
        egui::Frame::NONE
            .fill(crate::ui_chrome::ACCENT_SURFACE)
            .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Couldn't complete request")
                        .size(9.5)
                        .color(ACCENT),
                );
                ui.add(
                    egui::Label::new(RichText::new(&body).size(11.).color(TEXT_PRIMARY))
                        .selectable(true)
                        .wrap(),
                );
            });
        return output;
    }

    // Natural flowing assistant prose directly on the canvas (like Antigravity / Claude).
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 2,
            right: 4,
            top: 2,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.;
            if !is_assistant && !is_streaming {
                ui.label(RichText::new(role).size(9.).color(TEXT_MUTED));
            }
            render_markdown_message(ui, &body);
            if is_streaming {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(10.).color(ACCENT));
                    ui.label(RichText::new("Responding…").size(9.).color(TEXT_MUTED));
                });
            }
            if let Some(proposal) = grade {
                ui.add_space(4.);
                egui::Frame::NONE
                    .fill(SURFACE)
                    .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(&proposal.title)
                                .size(11.)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6., 3.);
                            for (k, v) in &proposal.summary {
                                ui.label(
                                    RichText::new(format!("{k} {v}"))
                                        .size(9.5)
                                        .color(TEXT_SECONDARY),
                                );
                            }
                        });
                        ui.add_space(4.);
                        let apply = focus_visible(
                            ui.add_enabled(
                                can_act,
                                egui::Button::new(
                                    RichText::new("Apply in Editor")
                                        .size(10.5)
                                        .color(TEXT_PRIMARY),
                                )
                                .fill(crate::ui_chrome::ACCENT_SURFACE)
                                .stroke(Stroke::new(1., ACCENT))
                                .corner_radius(4),
                            ),
                        );
                        if apply.clicked() {
                            output.apply_grade = Some(proposal.adjustments);
                        }
                    });
            }
            if let Some(meta) = metadata {
                ui.add_space(4.);
                egui::Frame::NONE
                    .fill(SURFACE)
                    .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("STOCK METADATA").size(8.5).color(ACCENT));
                            if !meta.category.is_empty() {
                                ui.label(
                                    RichText::new(format!("· {}", meta.category))
                                        .size(8.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                        });
                        if !meta.title.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&meta.title)
                                        .size(11.)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        }
                        if !meta.description.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&meta.description)
                                        .size(10.)
                                        .color(TEXT_SECONDARY),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        }
                        if !meta.keywords.is_empty() {
                            ui.add_space(2.);
                            let preview: Vec<&str> =
                                meta.keywords.iter().take(14).map(String::as_str).collect();
                            let suffix = if meta.keywords.len() > 14 {
                                format!(" (+{} more)", meta.keywords.len() - 14)
                            } else {
                                String::new()
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{} keywords: {}{}",
                                        meta.keywords.len(),
                                        preview.join(", "),
                                        suffix
                                    ))
                                    .size(9.5)
                                    .color(TEXT_MUTED),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        }
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5., 4.);
                            if !meta.title.is_empty()
                                && focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Copy title")
                                                .size(9.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(PANEL)
                                        .stroke(Stroke::new(1., BORDER))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                            {
                                output.copy_text = Some(("title".into(), meta.title.clone()));
                            }
                            if !meta.keywords.is_empty()
                                && focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Copy keywords")
                                                .size(9.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(PANEL)
                                        .stroke(Stroke::new(1., BORDER))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                            {
                                output.copy_text = Some(("keywords".into(), meta.keywords_csv()));
                            }
                            if can_act
                                && !meta.title.is_empty()
                                && focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Write title…")
                                                .size(9.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(crate::ui_chrome::ACCENT_SURFACE)
                                        .stroke(Stroke::new(1., ACCENT))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                            {
                                output.write_metadata = Some((Some(meta.title.clone()), None));
                            }
                            if can_act
                                && !meta.keywords.is_empty()
                                && focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Write keywords…")
                                                .size(9.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(crate::ui_chrome::ACCENT_SURFACE)
                                        .stroke(Stroke::new(1., ACCENT))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                            {
                                output.write_metadata = Some((None, Some(meta.keywords_csv())));
                            }
                        });
                    });
            }
            if let Some(proposal) = rename_proposal {
                let preview = proposal.preview_pairs(siblings, selected_files);
                ui.add_space(4.);
                egui::Frame::NONE
                    .fill(SURFACE)
                    .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(9, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let scope_note = match &proposal {
                            cards::RenameProposal::Pattern { scope, .. } => {
                                format!("· {}", scope.label())
                            }
                            cards::RenameProposal::Explicit(_) => "· custom names".into(),
                        };
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("BATCH RENAME").size(8.5).color(ACCENT));
                            ui.label(
                                RichText::new(format!("{} files {scope_note}", preview.len()))
                                    .size(8.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                        if preview.is_empty() && !rename_applied {
                            ui.label(
                                RichText::new(
                                    "No matching files in the current folder need renaming.",
                                )
                                .size(10.)
                                .color(TEXT_MUTED),
                            );
                        } else {
                            for (old_n, new_n) in preview.iter().take(6) {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{old_n}  →  {new_n}"))
                                            .font(egui::FontId::monospace(9.5))
                                            .color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                );
                            }
                            if preview.len() > 6 {
                                ui.label(
                                    RichText::new(format!("… and {} more", preview.len() - 6))
                                        .size(9.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                        }
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6., 4.);
                            if rename_applied {
                                ui.label(RichText::new("✓ Rename applied").size(10.).color(ACCENT));
                                if has_rename_undo
                                    && focus_visible(
                                        ui.add(
                                            egui::Button::new(
                                                RichText::new("Undo rename")
                                                    .size(9.5)
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .fill(PANEL)
                                            .stroke(Stroke::new(1., BORDER))
                                            .corner_radius(4),
                                        ),
                                    )
                                    .clicked()
                                {
                                    output.undo_rename = true;
                                }
                            } else if !preview.is_empty()
                                && focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new(format!(
                                                "Apply rename ({} {})",
                                                preview.len(),
                                                if preview.len() == 1 { "file" } else { "files" }
                                            ))
                                            .size(10.)
                                            .color(TEXT_PRIMARY),
                                        )
                                        .fill(crate::ui_chrome::ACCENT_SURFACE)
                                        .stroke(Stroke::new(1., ACCENT))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                            {
                                output.apply_rename = Some(proposal);
                            }
                        });
                    });
            }
            if is_assistant && !generated_images.is_empty() {
                for img_path in &generated_images {
                    ui.add_space(4.);
                    let name = img_path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    egui::Frame::NONE
                        .fill(SURFACE)
                        .stroke(Stroke::new(1., BORDER))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(tex) = inline_thumbs.get(img_path).and_then(|o| o.as_ref())
                            {
                                let avail_w = ui.available_width().clamp(80., 360.);
                                let sz = tex.size_vec2();
                                let aspect = if sz.y > 0. {
                                    (sz.x / sz.y).clamp(0.35, 3.0)
                                } else {
                                    1.0
                                };
                                let mut draw_w = avail_w;
                                let mut draw_h = draw_w / aspect;
                                if draw_h > 250. {
                                    draw_h = 250.;
                                    draw_w = (draw_h * aspect).min(avail_w);
                                }
                                let (img_rect, img_resp) = ui.allocate_exact_size(
                                    vec2(draw_w, draw_h),
                                    egui::Sense::click(),
                                );
                                let img_resp = img_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Click to open in FocusView");
                                ui.painter()
                                    .rect_filled(img_rect, 5., crate::ui_chrome::CANVAS);
                                ui.painter().image(
                                    tex.id(),
                                    img_rect.shrink(1.),
                                    egui::Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                                    Color32::WHITE,
                                );
                                ui.painter().rect_stroke(
                                    img_rect,
                                    5.,
                                    Stroke::new(
                                        1.,
                                        if img_resp.hovered() {
                                            crate::ui_chrome::ACCENT_HAIRLINE
                                        } else {
                                            BORDER
                                        },
                                    ),
                                    egui::StrokeKind::Inside,
                                );
                                if img_resp.clicked() {
                                    output.open_generated = Some(img_path.clone());
                                }
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&name).size(9.5).color(TEXT_SECONDARY),
                                )
                                .truncate(),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(5., 4.);
                                if focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Open in Viewer")
                                                .size(9.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(crate::ui_chrome::ACCENT_SURFACE)
                                        .stroke(Stroke::new(1., ACCENT))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                                {
                                    output.open_generated = Some(img_path.clone());
                                }
                                if focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Save to folder")
                                                .size(9.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(PANEL)
                                        .stroke(Stroke::new(1., BORDER))
                                        .corner_radius(4),
                                    ),
                                )
                                .clicked()
                                {
                                    output.save_generated = Some(img_path.clone());
                                }
                                if can_act
                                    && focus_visible(
                                        ui.add(
                                            egui::Button::new(
                                                RichText::new("Compare")
                                                    .size(9.5)
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .fill(PANEL)
                                            .stroke(Stroke::new(1., BORDER))
                                            .corner_radius(4),
                                        ),
                                    )
                                    .clicked()
                                {
                                    output.compare_generated = Some(img_path.clone());
                                }
                            });
                        });
                }
            }
            if is_assistant && !mentioned_siblings.is_empty() {
                ui.add_space(3.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5., 4.);
                    for name in &mentioned_siblings {
                        if focus_visible(
                            ui.add(
                                egui::Button::new(
                                    RichText::new(format!("Open {name}"))
                                        .size(9.5)
                                        .color(TEXT_PRIMARY),
                                )
                                .fill(SURFACE)
                                .stroke(Stroke::new(1., BORDER))
                                .corner_radius(5),
                            ),
                        )
                        .clicked()
                        {
                            output.open_sibling = Some(name.clone());
                        }
                        if focus_visible(
                            ui.add(
                                egui::Button::new(
                                    RichText::new(format!("Compare {name}"))
                                        .size(9.5)
                                        .color(TEXT_SECONDARY),
                                )
                                .fill(SURFACE)
                                .stroke(Stroke::new(1., BORDER))
                                .corner_radius(5),
                            ),
                        )
                        .clicked()
                        {
                            output.compare_sibling = Some(name.clone());
                        }
                    }
                });
            }
            // Quiet unobtrusive footer row beneath the reply (Copy, Favorite, model tag).
            if is_assistant {
                ui.add_space(2.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let copy_text = if just_copied { "Copied" } else { "Copy" };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(copy_text).size(9.).color(if just_copied {
                                    ACCENT
                                } else {
                                    TEXT_MUTED
                                }),
                            )
                            .frame_when_inactive(false)
                            .min_size(vec2(0., 16.)),
                        )
                        .clicked()
                    {
                        output.copied = true;
                    }
                    if is_latest_assistant && can_act && current_file.is_some() {
                        let fav_label = if is_favorite {
                            "★ Favorited"
                        } else {
                            "☆ Favorite"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(fav_label).size(9.).color(if is_favorite {
                                        ACCENT
                                    } else {
                                        TEXT_MUTED
                                    }),
                                )
                                .frame_when_inactive(false)
                                .min_size(vec2(0., 16.)),
                            )
                            .clicked()
                        {
                            output.toggle_favorite = true;
                        }
                    }
                    if let Some(model) = &entry.model
                        && !model.is_empty()
                    {
                        let short = model.rsplit_once('/').map_or(model.as_str(), |(_, t)| t);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(short).size(8.5).color(TEXT_MUTED))
                                    .truncate(),
                            );
                        });
                    }
                });
            }
        });
    output
}

fn render_markdown_message(ui: &mut Ui, text: &str) {
    let mut in_code = false;
    let mut code_buf = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_code {
                render_code_block(ui, &code_buf);
                code_buf.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            if !code_buf.is_empty() {
                code_buf.push('\n');
            }
            code_buf.push_str(line);
            continue;
        }
        if trimmed.is_empty() {
            ui.add_space(3.);
            continue;
        }
        if let Some(heading) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            ui.add(
                egui::Label::new(
                    RichText::new(heading.trim())
                        .size(11.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                )
                .selectable(true),
            );
            continue;
        }
        if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            let job = build_inline_markdown_job(bullet, Some("•  "));
            ui.add(egui::Label::new(job).selectable(true).wrap());
            continue;
        }
        if let Some((num_prefix, rest)) = split_numbered_item(trimmed) {
            let prefix = format!("{num_prefix} ");
            let job = build_inline_markdown_job(rest, Some(&prefix));
            ui.add(egui::Label::new(job).selectable(true).wrap());
            continue;
        }
        let job = build_inline_markdown_job(trimmed, None);
        ui.add(egui::Label::new(job).selectable(true).wrap());
    }
    if !code_buf.is_empty() {
        render_code_block(ui, &code_buf);
    }
}

fn split_numbered_item(line: &str) -> Option<(&str, &str)> {
    let dot = line.find(". ")?;
    if dot == 0 || dot > 3 {
        return None;
    }
    let digits = &line[..dot];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((&line[..=dot], line[dot + 2..].trim_start()))
}

fn render_code_block(ui: &mut Ui, code: &str) {
    egui::Frame::NONE
        .fill(crate::ui_chrome::CANVAS)
        .stroke(Stroke::new(1., BORDER))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    RichText::new(code)
                        .font(egui::FontId::monospace(10.))
                        .color(TEXT_PRIMARY),
                )
                .selectable(true)
                .wrap(),
            );
        });
}

fn build_inline_markdown_job(line: &str, prefix: Option<&str>) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let normal = egui::TextFormat::simple(egui::FontId::proportional(11.5), TEXT_PRIMARY);
    let strong = egui::TextFormat {
        font_id: egui::FontId::proportional(11.5),
        color: Color32::WHITE,
        ..Default::default()
    };
    let italic = egui::TextFormat {
        font_id: egui::FontId::proportional(11.5),
        color: TEXT_SECONDARY,
        italics: true,
        ..Default::default()
    };
    let link_fmt = egui::TextFormat {
        font_id: egui::FontId::proportional(11.5),
        color: ACCENT,
        underline: Stroke::new(1., ACCENT),
        ..Default::default()
    };
    let code_fmt = egui::TextFormat {
        font_id: egui::FontId::monospace(10.5),
        color: TEXT_PRIMARY,
        background: crate::ui_chrome::CANVAS,
        ..Default::default()
    };
    if let Some(p) = prefix {
        job.append(
            p,
            0.,
            egui::TextFormat::simple(egui::FontId::proportional(11.5), ACCENT),
        );
    }
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;
    while i < bytes.len() {
        // **bold**
        if i + 1 < bytes.len()
            && &bytes[i..i + 2] == b"**"
            && let Some(end_rel) = line[i + 2..].find("**")
        {
            if i > plain_start {
                job.append(&line[plain_start..i], 0., normal.clone());
            }
            let inner = &line[i + 2..i + 2 + end_rel];
            if !inner.is_empty() {
                job.append(inner, 0., strong.clone());
            }
            i = i + 2 + end_rel + 2;
            plain_start = i;
            continue;
        }
        // *italic* (single asterisk, non-space inside)
        if bytes[i] == b'*'
            && i + 1 < bytes.len()
            && bytes[i + 1] != b'*'
            && bytes[i + 1] != b' '
            && let Some(end_rel) = line[i + 1..].find('*')
            && end_rel > 0
            && !line[i + 1..i + 1 + end_rel].ends_with(' ')
        {
            if i > plain_start {
                job.append(&line[plain_start..i], 0., normal.clone());
            }
            let inner = &line[i + 1..i + 1 + end_rel];
            job.append(inner, 0., italic.clone());
            i = i + 1 + end_rel + 1;
            plain_start = i;
            continue;
        }
        // [label](url)
        if bytes[i] == b'['
            && let Some(close_br) = line[i + 1..].find("](")
            && let Some(close_pa) = line[i + 1 + close_br + 2..].find(')')
        {
            if i > plain_start {
                job.append(&line[plain_start..i], 0., normal.clone());
            }
            let label = &line[i + 1..i + 1 + close_br];
            let url = &line[i + 1 + close_br + 2..i + 1 + close_br + 2 + close_pa];
            if !label.is_empty() {
                let fmt = if url.starts_with("http://") || url.starts_with("https://") {
                    link_fmt.clone()
                } else {
                    normal.clone()
                };
                job.append(label, 0., fmt);
            }
            i = i + 1 + close_br + 2 + close_pa + 1;
            plain_start = i;
            continue;
        }
        // `inline code`
        if bytes[i] == b'`'
            && let Some(end_rel) = line[i + 1..].find('`')
        {
            if i > plain_start {
                job.append(&line[plain_start..i], 0., normal.clone());
            }
            let inner = &line[i + 1..i + 1 + end_rel];
            if !inner.is_empty() {
                job.append(inner, 0., code_fmt.clone());
            }
            i = i + 1 + end_rel + 1;
            plain_start = i;
            continue;
        }
        i += 1;
    }
    if plain_start < line.len() {
        job.append(&line[plain_start..], 0., normal);
    }
    job
}

fn decode_bounded_agent_thumb(
    path: &std::path::Path,
    max_edge: u32,
    inline: bool,
) -> Option<egui::ColorImage> {
    if inline {
        if !cards::is_safe_generated_preview_file(path) {
            return None;
        }
    } else {
        if !path.is_absolute()
            || !cards::is_local_drive_path(path)
            || !crate::m5_formats::image(path)
        {
            return None;
        }
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.is_file()
            || focusview_file_identity::is_reparse_or_link(path, &meta)
            || meta.len() == 0
            || meta.len() > 64 * 1024 * 1024
        {
            return None;
        }
    }
    // Use bounded ImageReader limits first to block decompression bombs, falling back
    // to FocusView's native WIC/RAW/AVIF/JXL thumbnail pipeline for camera RAW/HEIC/AVIF.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    if let Ok(reader) = image::ImageReader::open(path)
        && let Ok(mut reader) = reader.with_guessed_format()
    {
        reader.limits(limits);
        if let Ok((w, h)) = reader.into_dimensions()
            && w > 0
            && h > 0
            && w <= 16_384
            && h <= 16_384
            && (w as u64).saturating_mul(h as u64) <= 100_000_000
            && let Ok(reader2) = image::ImageReader::open(path)
            && let Ok(mut reader2) = reader2.with_guessed_format()
        {
            let mut limits2 = image::Limits::default();
            limits2.max_image_width = Some(16_384);
            limits2.max_image_height = Some(16_384);
            limits2.max_alloc = Some(256 * 1024 * 1024);
            reader2.limits(limits2);
            if let Ok(img) = reader2.decode() {
                let thumb = img.thumbnail(max_edge, max_edge).to_rgba8();
                return Some(egui::ColorImage::from_rgba_unmultiplied(
                    [thumb.width() as usize, thumb.height() as usize],
                    thumb.as_raw(),
                ));
            }
        }
    }
    if !inline && let Ok(Some(px)) = crate::thumbnails::decode_thumb(path, || false) {
        return Some(egui::ColorImage::from_rgba_unmultiplied(px.size, &px.rgba));
    }
    None
}
