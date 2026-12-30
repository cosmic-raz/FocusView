use super::*;
use focusview_external_apps::{App, MAX_NAME};
fn default_name(path: &std::path::Path) -> String {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("External app");
    let mut result = String::new();
    let mut units = 0;
    for ch in name.chars() {
        units += ch.len_utf16();
        if units > MAX_NAME {
            break;
        }
        result.push(ch);
    }
    result
}
pub(super) fn edit(ui: &mut egui::Ui, id: egui::Id, label: &str, text: &mut String, limit: usize) {
    if ui.is_enabled() {
        crate::browser_ui::accept_accessible_value(ui.ctx(), id, text, limit);
    }
    let title = crate::ui_chrome::settings_field_label(ui, label);
    focus_visible(
        ui.add_sized(
            [ui.available_width(), 36.],
            egui::TextEdit::singleline(text)
                .id(id)
                .char_limit(limit)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(title.id),
    );
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_label(label);
        node.set_value(text.clone());
        if ui.is_enabled() {
            node.add_action(egui::accesskit::Action::SetValue);
        }
    });
    crate::ui_fonts::request(ui.ctx(), text);
}
impl Panel {
    pub(super) fn manager_ui(
        &mut self,
        ctx: &egui::Context,
        writable: bool,
        panel: Option<&mut egui::Ui>,
    ) -> Option<Action> {
        let initial = self.focus_new || self.opened_frame == Some(ctx.cumulative_frame_nr());
        if self.opened_frame == Some(ctx.cumulative_frame_nr()) {
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                i.consume_key(egui::Modifiers::NONE, egui::Key::Space);
            });
        }
        let mut action = None;
        let mut cancel = false;
        let mut add = false;
        let mut browse = false;
        let mut detect = false;
        let mut movement = 0;
        let mut remove = false;
        let mut cycle = None;
        let focus_before = ctx.memory(|memory| memory.focused());
        let editing = writable && !self.pending() && !self.action_busy();
        let embedded = panel.is_some();
        if embedded {
            self.request_details(ctx, true);
        }
        let card = egui::Frame::NONE;
        let mut draw = |ui: &mut egui::Ui| {
            if embedded {
                crate::ui_chrome::compact_controls(ui);
            } else {
                ui.spacing_mut().interact_size.y = 36.;
            }
            if !embedded {
                status(ui, &self.message);
            }
            let mut first = None;
            let gap = ui.spacing().item_spacing.y;
            let footer_rows = if ui.available_width() < 224. { 2. } else { 1. };
            let footer = footer_rows * (ui.spacing().interact_size.y + gap) + gap;
            let body_height = if embedded {
                (ui.available_height() - footer).max(1.)
            } else {
                crate::ui_accessibility::dialog_body_height(ui, footer)
            };
            egui::ScrollArea::vertical()
                .id_salt("external-manager-body")
                .animated(false)
                .min_scrolled_height(1.)
                .max_height(body_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if embedded {
                        use super::cards::CardAction;
                        if !self.message.is_empty() {
                            status(ui, &self.message);
                        }
                        if !writable {
                            ui.label("Settings are read-only or still loading.");
                        }
                        match self.app_cards(ui, editing) {
                            Some(CardAction::Detect) => detect = true,
                            Some(CardAction::Add) => add = true,
                            Some(CardAction::Browse(id)) => {
                                self.draft.selected = Some(id);
                                browse = true;
                            }
                            Some(CardAction::Move(id, delta)) => {
                                self.draft.selected = Some(id);
                                movement = delta;
                            }
                            Some(CardAction::Remove(id)) => {
                                self.draft.selected = Some(id);
                                remove = true;
                            }
                            None => {}
                        }
                        return;
                    }
                    let mut first_card = |ui: &mut egui::Ui| {
                        ui.label("Configure the applications shown in Open With.");
                        if !writable {
                            ui.label("Settings are read-only or still loading.");
                        }
                        ui.horizontal_wrapped(|ui| {
                            let response = focus_visible(ui.add_enabled(
                                editing && self.owner.is_some(),
                                egui::Button::new("Add application…"),
                            ));
                            first = response.enabled().then_some(response.id);
                            if response.clicked() {
                                add = true;
                            }
                            if focus_visible(ui.add_enabled(
                                editing && self.owner.is_some(),
                                egui::Button::new("Detect applications"),
                            ))
                            .clicked()
                            {
                                detect = true;
                            }
                        });
                        ui.small(format!("{} / 64 applications", self.draft.rows.len()));
                        let height = (ctx.content_rect().height() * 0.22).clamp(40., 160.);
                        let mut list_focus = false;
                        let list = egui::ScrollArea::vertical()
                            .id_salt("external-application-list")
                            .animated(false)
                            .min_scrolled_height(40.)
                            .max_height(height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for row in &self.draft.rows {
                                    let name = if row.app.display_name.is_empty() {
                                        "Unnamed application"
                                    } else {
                                        &row.app.display_name
                                    };
                                    crate::ui_fonts::request(ctx, name);
                                    let response = ui
                                        .scope_builder(
                                            egui::UiBuilder::new().id(egui::Id::new((
                                                "external-manager-row",
                                                self.draft_epoch,
                                                row.id,
                                            ))),
                                            |ui| {
                                                let selected = self.draft.selected == Some(row.id);
                                                let text = if selected {
                                                    egui::RichText::new(name)
                                                        .color(ui.visuals().selection.stroke.color)
                                                } else {
                                                    egui::RichText::new(name)
                                                };
                                                let response = focus_visible(
                                                    ui.add_sized(
                                                        [ui.available_width(), 36.],
                                                        egui::Button::new(text)
                                                            .selected(selected)
                                                            .wrap_mode(
                                                                egui::TextWrapMode::Truncate,
                                                            ),
                                                    ),
                                                );
                                                if selected {
                                                    crate::ui_chrome::paint_selection_indicator(
                                                        ui.painter(),
                                                        response.rect,
                                                    );
                                                }
                                                response
                                            },
                                        )
                                        .inner;
                                    ctx.accesskit_node_builder(response.id, |node| {
                                        node.set_label(format!("Configure {name}"))
                                    });
                                    if first.is_none() {
                                        first = Some(response.id);
                                    }
                                    if should_reveal_focus(&response) {
                                        list_focus = true;
                                    }
                                    if response.clicked() {
                                        response.request_focus();
                                        self.draft.selected = Some(row.id);
                                    }
                                    response
                                        .on_hover_text(row.app.executable.display().to_string());
                                }
                            });
                        // An inner scroll area consumes the row's scroll request. Also
                        // reveal that area's viewport inside the enclosing modal body.
                        if list_focus {
                            ui.scroll_to_rect(list.inner_rect, Some(egui::Align::Center));
                        }
                    };
                    card.show(ui, &mut first_card);
                    ui.add_enabled_ui(editing, |ui| {
                        if let Some(index) = self.draft.index() {
                            card.show(ui, |ui| {
                                let count = self.draft.rows.len();
                                let row = &mut self.draft.rows[index];
                                let name_id =
                                    egui::Id::new(("external-app-name", self.draft_epoch, row.id));
                                let path_id =
                                    egui::Id::new(("external-app-path", self.draft_epoch, row.id));
                                for id in [name_id, path_id] {
                                    if !self.fields.contains(&id) {
                                        self.fields.push(id);
                                    }
                                }
                                edit(
                                    ui,
                                    name_id,
                                    "APPLICATION NAME",
                                    &mut row.app.display_name,
                                    128,
                                );
                                let mut path = row.app.executable.to_string_lossy().into_owned();
                                edit(ui, path_id, "EXECUTABLE PATH", &mut path, 32767);
                                row.app.executable = PathBuf::from(path);
                                if focus_visible(ui.add_enabled(
                                    self.owner.is_some(),
                                    egui::Button::new("Browse executable…"),
                                ))
                                .clicked()
                                {
                                    browse = true;
                                }
                                focus_visible(
                                    ui.checkbox(&mut row.app.enabled, "Enable this application"),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    if focus_visible(
                                        ui.add_enabled(index > 0, egui::Button::new("Move up")),
                                    )
                                    .clicked()
                                    {
                                        movement = -1;
                                    }
                                    if focus_visible(ui.add_enabled(
                                        index + 1 < count,
                                        egui::Button::new("Move down"),
                                    ))
                                    .clicked()
                                    {
                                        movement = 1;
                                    }
                                    if focus_visible(ui.button("Remove application")).clicked() {
                                        remove = true;
                                    }
                                });
                            });
                        }
                        card.show(ui, |ui| {
                            let response = focus_visible(ui.checkbox(
                                &mut self.draft.switch_to_external,
                                "Switch to the external app after opening",
                            ));
                            if first.is_none() && response.enabled() {
                                first = Some(response.id);
                            }
                        });
                    });
                });
            ui.horizontal_wrapped(|ui| {
                if stable_control(
                    ui,
                    egui::Id::new("external-manager-save"),
                    editing,
                    egui::Button::new("Save applications"),
                )
                .clicked()
                {
                    match self.draft.config() {
                        Ok(config) => action = Some(Action::Save(config)),
                        Err(error) => self.message = error,
                    }
                }
                let last = stable_control(
                    ui,
                    egui::Id::new("external-manager-cancel"),
                    !self.pending(),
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
            });
        };
        let modal = if let Some(ui) = panel {
            draw(ui);
            None
        } else {
            Some(crate::ui_accessibility::dialog_frame(
                ctx,
                egui::Id::new("external-app-manager"),
                "EXTERNAL APPLICATIONS",
                580.,
                draw,
            ))
        };
        if let Some(modal) = modal {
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
            cancel |= !self.pending() && modal.should_close();
        }
        if initial {
            self.focus_new = false;
        }
        if cancel {
            self.finish_manager(ctx);
            return None;
        }
        if remove {
            if let Some(row_id) = self.draft.selected {
                for prefix in ["external-app-name", "external-app-path"] {
                    let id = egui::Id::new((prefix, self.draft_epoch, row_id));
                    ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(id));
                    self.fields.retain(|field| *field != id);
                }
            }
            self.draft.remove_selected();
            action = None;
        } else if movement != 0 {
            self.draft.move_selected(movement);
            action = None;
        }
        if detect {
            self.queue(Operation::Discover, String::new());
            action = None;
        }
        if add || browse {
            action = None;
            let picker = crate::viewer::native_file_dialog()
                .set_title("Select an external application")
                .add_filter("Windows application", &["exe"]);
            if let Some(path) = picker.pick_file() {
                if add {
                    let app = App {
                        display_name: default_name(&path),
                        executable: path,
                        ..Default::default()
                    };
                    if let Err(error) = self.draft.add(app) {
                        self.message = error;
                    }
                } else if let Some(index) = self.draft.index() {
                    self.draft.rows[index].app.executable = path;
                }
            }
        }
        action
    }
}
