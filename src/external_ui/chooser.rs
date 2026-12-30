use super::*;
use std::path::Path;
impl Panel {
    pub(super) fn choose_ui(&mut self, ctx: &egui::Context, source: &Path) -> Option<Action> {
        let frame = ctx.cumulative_frame_nr();
        let initial = self.focus_new || self.opened_frame == Some(frame);
        let opening = self.opened_frame == Some(frame) || self.data_frame == Some(frame);
        if opening {
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                i.consume_key(egui::Modifiers::NONE, egui::Key::Space);
            });
        }
        let mut selected = None;
        let mut choose = false;
        let mut manage = false;
        let mut cancel = false;
        let mut cycle = None;
        let focus_before = ctx.memory(|memory| memory.focused());
        let name = crate::favorite_labels::display_name(source);
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("external-source-chooser"),
            "OPEN WITH",
            520.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                crate::ui_fonts::request(ctx, name);
                let source_label = ui.add(egui::Label::new(name).truncate());
                ctx.accesskit_node_builder(source_label.id, |node| {
                    node.set_description(format!("Source: {}", source.display()))
                });
                source_label.on_hover_text(source.display().to_string());
                ui.small("Opens the source file in the selected application.");
                status(ui, &self.message);
                let mut first = None;
                let footer = 3. * (36. + ui.spacing().item_spacing.y) + 14.;
                egui::ScrollArea::vertical()
                    .id_salt("external-source-body")
                    .animated(false)
                    .min_scrolled_height(36.)
                    .max_height(crate::ui_accessibility::dialog_body_height(ui, footer).max(36.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.owner.is_none() {
                            ui.label("External applications are unavailable in this window.");
                        }
                        if self.confirmed.apps.is_empty() {
                            ui.label("No configured applications.");
                        } else if self.data.is_none() && !self.failed {
                            ui.spinner();
                            crate::ui_accessibility::announce(
                                ui.label("Checking external applications…"),
                            );
                        }
                        for (index, app) in self.confirmed.apps.iter().enumerate() {
                            let row = self.data.as_ref().and_then(|data| data.get(index));
                            let enabled = app.enabled
                                && self.source_available
                                && row.is_some_and(|row| row.available)
                                && self.owner.is_some()
                                && !self.action_busy()
                                && !opening;
                            let suffix = if !app.enabled {
                                " (Disabled)"
                            } else if row.is_some_and(|row| !row.available) {
                                " (Unavailable)"
                            } else if row.is_none() && self.failed {
                                " (Not checked)"
                            } else if row.is_none() {
                                " (Checking…)"
                            } else {
                                ""
                            };
                            let text = format!("{}{suffix}", app.display_name);
                            crate::ui_fonts::request(ctx, &text);
                            let response = ui
                                .push_id(("external-app", index), |ui| {
                                    ui.horizontal(|ui| {
                                        if let Some(texture) = row.and_then(|row| row.icon.as_ref())
                                        {
                                            ui.add(
                                                egui::Image::new((
                                                    texture.id(),
                                                    egui::vec2(20., 20.),
                                                ))
                                                .alt_text(format!("{} icon", app.display_name)),
                                            );
                                        }
                                        focus_visible(stable_control(
                                            ui,
                                            egui::Id::new(("external-source-app", index)),
                                            enabled,
                                            egui::Button::new(&text)
                                                .wrap_mode(egui::TextWrapMode::Truncate),
                                        ))
                                    })
                                    .inner
                                })
                                .inner;
                            ctx.accesskit_node_builder(response.id, |node| {
                                node.set_label(format!(
                                    "Open {name} in {text} · {}",
                                    app.executable.display()
                                ))
                            });
                            if enabled && first.is_none() {
                                first = Some(response.id);
                            }
                            if response.clicked() {
                                selected = Some(index);
                            }
                            response.on_hover_text(app.executable.display().to_string());
                        }
                    });
                ui.separator();
                let picker = stable_control(
                    ui,
                    egui::Id::new("external-source-picker"),
                    self.owner.is_some()
                        && self.source_available
                        && !self.action_busy()
                        && !opening,
                    egui::Button::new("Choose another app…"),
                );
                if picker.clicked() {
                    choose = true;
                }
                if first.is_none() && picker.enabled() {
                    first = Some(picker.id);
                }
                let management = stable_control(
                    ui,
                    egui::Id::new("external-source-manage"),
                    true,
                    egui::Button::new("Manage applications…"),
                );
                if management.clicked() {
                    manage = true;
                }
                first.get_or_insert(management.id);
                let last = stable_control(
                    ui,
                    egui::Id::new("external-source-cancel"),
                    true,
                    egui::Button::new("Cancel"),
                );
                if initial {
                    last.request_focus();
                    self.focus_new = false;
                }
                if last.clicked() {
                    cancel = true;
                }
                cycle = Some((first.unwrap_or(last.id), last.id));
            },
        );
        if let Some((first, last)) = cycle {
            modal_focus(
                ctx,
                focus_before,
                initial,
                first,
                last,
                modal.response.layer_id,
            );
        }
        cancel |= modal.should_close();
        if cancel {
            self.close_view(ctx);
        } else if manage {
            self.open_manager(ctx);
        } else if choose {
            let owner = self.owner.unwrap();
            self.close_view(ctx);
            self.queue(
                Operation::Choose {
                    owner,
                    source: source.to_owned(),
                },
                String::new(),
            );
        } else if let Some(index) = selected {
            let app = self.confirmed.apps[index].clone();
            let label = format!("Opened {name} in {}.", app.display_name);
            self.close_view(ctx);
            self.queue(
                Operation::Launch {
                    app,
                    source: source.to_owned(),
                },
                label,
            );
        }
        None
    }
}
