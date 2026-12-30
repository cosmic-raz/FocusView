//! Responsive editor commands. Image work and unsaved-change policy stay with
//! their existing owners; narrow headers expose secondary commands in More.
use super::*;
use crate::ui_accessibility::focus_visible;

impl EditorScreen {
    pub(super) fn toolbar(&mut self, ui: &mut Ui, blocked: bool) {
        let compact = ui.available_width() < 1000.;
        let compact_tools = ui.available_width() < 700.;
        egui::Panel::top("editor-top")
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(8.0))
            .show(ui, |ui| {
                ui.add_enabled_ui(!blocked, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("FOCUSVIEW / EDIT").strong().color(ACCENT));
                        ui.label(if self.dirty() {
                            "● UNSAVED"
                        } else {
                            "SAVED / ORIGINAL"
                        });
                        if !compact {
                            ui.separator();
                            self.history_controls(ui, false);
                        }
                        // Reserve the command group before composing the nested menu.
                        // A child menu given only the tail of a wrapped row can wrap
                        // its caption a letter at a time before the row advances.
                        ui.allocate_ui_with_layout(
                            vec2(if compact { 260. } else { 600. }, 36.),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if focus_visible(
                                    ui.add_enabled(
                                        self.source.is_some(),
                                        egui::Button::new(
                                            RichText::new("SAVE A COPY")
                                                .color(crate::ui_chrome::TEXT_PRIMARY),
                                        )
                                        .fill(crate::ui_chrome::ACCENT_SURFACE)
                                        .stroke(Stroke::new(1., crate::ui_chrome::ACCENT)),
                                    ),
                                )
                                .on_hover_text("Ctrl+S · never overwrite original")
                                .clicked()
                                {
                                    self.open_save();
                                }
                                if focus_visible(ui.button("DONE")).clicked() {
                                    self.request_leave(EditorEvent::Exit);
                                }
                                let ready = self.model_input().is_some();
                                if !compact {
                                    self.optional_controls(ui, ready, false);
                                }
                                ui.add_enabled_ui(compact || ready, |ui| {
                                    let menu = ui.menu_button("MORE", |ui| {
                                        egui::ScrollArea::vertical()
                                            .id_salt("editor-more-scroll")
                                            .max_height(
                                                (ui.ctx().content_rect().height() - 64.).max(100.),
                                            )
                                            .animated(false)
                                            .show(ui, |ui| {
                                                ui.spacing_mut().interact_size.y = 36.;
                                                if compact_tools
                                                    && focus_visible(ui.add_enabled(
                                                        self.source.is_some() && !self.loading,
                                                        egui::Button::new("EDIT TOOLS…"),
                                                    ))
                                                    .clicked()
                                                {
                                                    self.compact_tools_open = true;
                                                    ui.close();
                                                }
                                                if compact {
                                                    self.history_controls(ui, true);
                                                    self.optional_controls(ui, ready, true);
                                                    ui.separator();
                                                }
                                                ui.add_enabled_ui(ready, |ui| {
                                                    for kind in
                                                        focusview_external_apps::Handoff::ALL
                                                    {
                                                        if focus_visible(ui.button(kind.label()))
                                                            .clicked()
                                                        {
                                                            self.completed =
                                                                Some(EditorEvent::Handoff(kind));
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                            });
                                    });
                                    focus_visible(menu.response);
                                });
                            },
                        );
                    });
                });
            });
    }

    pub(super) fn history_controls(&mut self, ui: &mut Ui, menu: bool) {
        if focus_visible(ui.add_enabled(
            self.source.is_some()
                && (self.history.can_undo() || self.draft != self.history.current.adjustments),
            egui::Button::new("UNDO"),
        ))
        .on_hover_text("Ctrl+Z")
        .clicked()
        {
            self.undo();
            if menu {
                ui.close();
            }
        }
        if focus_visible(ui.add_enabled(self.history.can_redo(), egui::Button::new("REDO")))
            .on_hover_text("Ctrl+Y")
            .clicked()
        {
            self.redo();
            if menu {
                ui.close();
            }
        }
        if focus_visible(ui.button("RESET")).clicked() {
            self.commit(Recipe::default(), "Reset all");
            self.crop_enabled = false;
            self.view.fit();
            if menu {
                ui.close();
            }
        }
        if focus_visible(ui.selectable_label(self.original_view, "BEFORE"))
            .on_hover_text("Original snapshot")
            .clicked()
        {
            self.original_view = !self.original_view;
            if menu {
                ui.close();
            }
        }
    }

    fn optional_controls(&mut self, ui: &mut Ui, ready: bool, menu: bool) {
        if focus_visible(ui.add_enabled(ready, egui::Button::new("ERASE"))).clicked() {
            self.select_tab(Tab::Erase);
            self.compact_tools_open = true;
            if menu {
                ui.close();
            }
        }
        for (label, event) in [
            ("UPSCALE", EditorEvent::Upscale),
            ("AGENT", EditorEvent::Agent),
        ] {
            if focus_visible(ui.add_enabled(ready, egui::Button::new(label))).clicked() {
                self.completed = Some(event);
                if menu {
                    ui.close();
                }
            }
        }
    }
}
