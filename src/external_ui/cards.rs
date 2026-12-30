//! Per-application cards in the resizable Settings window.
use super::*;
use egui::{RichText, Sense, Stroke, vec2};

pub(super) enum CardAction {
    Detect,
    Add,
    Browse(u64),
    Move(u64, isize),
    Remove(u64),
}

fn switch(ui: &mut egui::Ui, value: &mut bool, name: &str) {
    use crate::ui_chrome::{
        ACCENT, ACCENT_HAIRLINE, ACCENT_SURFACE, BORDER, SURFACE, TEXT_PRIMARY, TEXT_SECONDARY,
    };
    let (rect, response) = ui.allocate_exact_size(vec2(58., 24.), Sense::click());
    if response.clicked() {
        *value = !*value;
    }
    let response = focus_visible(response);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, name)
    });
    let painter = ui.painter();
    let track = egui::Rect::from_center_size(rect.left_center() + vec2(15., 0.), vec2(30., 16.));
    painter.rect(
        track,
        8.,
        if *value { ACCENT_SURFACE } else { SURFACE },
        Stroke::new(1., if *value { ACCENT_HAIRLINE } else { BORDER }),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(
        track.center() + vec2(if *value { 6.5 } else { -6.5 }, 0.),
        4.5,
        if *value { ACCENT } else { TEXT_SECONDARY },
    );
    painter.text(
        rect.left_center() + vec2(36., 0.),
        egui::Align2::LEFT_CENTER,
        if *value { "On" } else { "Off" },
        egui::FontId::proportional(11.),
        if *value { TEXT_PRIMARY } else { TEXT_SECONDARY },
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            4.,
            Stroke::new(1., ACCENT_HAIRLINE),
            egui::StrokeKind::Inside,
        );
    }
    response.on_hover_text(name);
}

impl Panel {
    pub(super) fn app_cards(&mut self, ui: &mut egui::Ui, editing: bool) -> Option<CardAction> {
        crate::ui_chrome::compact_controls(ui);
        let mut action = None;
        let owner = self.owner.is_some();
        ui.horizontal_wrapped(|ui| {
            if focus_visible(
                ui.add_enabled(editing && owner, egui::Button::new("Detect installed apps")),
            )
            .clicked()
            {
                action = Some(CardAction::Detect);
            }
            if focus_visible(ui.add_enabled(
                editing && owner && self.draft.rows.len() < focusview_external_apps::MAX_APPS,
                egui::Button::new("Add app"),
            ))
            .clicked()
            {
                action = Some(CardAction::Add);
            }
        });
        let card = crate::ui_chrome::settings_card_frame();
        ui.add_enabled_ui(editing, |ui| {
            card.show(ui, |ui| {
                ui.set_width(ui.available_width());
                crate::ui_chrome::section_heading(ui, "AFTER OPENING");
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Switch to external app after opening");
                    switch(
                        ui,
                        &mut self.draft.switch_to_external,
                        "Switch to external app after opening",
                    );
                });
                ui.small("Turn this off to keep browsing in FocusView after sending a file.");
            });
            let count = self.draft.rows.len();
            if count == 0 {
                ui.label("No applications added yet.");
            }
            for (index, row) in self.draft.rows.iter_mut().enumerate() {
                let id = row.id;
                let name_id = egui::Id::new(("external-app-name", self.draft_epoch, id));
                let path_id = egui::Id::new(("external-app-path", self.draft_epoch, id));
                for field in [name_id, path_id] {
                    if !self.fields.contains(&field) {
                        self.fields.push(field);
                    }
                }
                let detail = self.details.get(&row.app.executable);
                ui.push_id((self.draft_epoch, id), |ui| {
                    card.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if let Some(icon) = detail.and_then(|d| d.icon.as_ref()) {
                                ui.image((icon.id(), vec2(20., 20.)));
                            }
                            if ui.is_enabled() {
                                crate::browser_ui::accept_accessible_value(
                                    ui.ctx(),
                                    name_id,
                                    &mut row.app.display_name,
                                    focusview_external_apps::MAX_NAME,
                                );
                            }
                            let response = focus_visible(
                                ui.add_sized(
                                    [ui.available_width(), 28.],
                                    egui::TextEdit::singleline(&mut row.app.display_name)
                                        .id(name_id)
                                        .vertical_align(egui::Align::Center)
                                        .hint_text("Application name")
                                        .char_limit(focusview_external_apps::MAX_NAME),
                                ),
                            );
                            ui.ctx().accesskit_node_builder(response.id, |n| {
                                n.set_label("Application name")
                            });
                        });
                        let path = row.app.executable.display().to_string();
                        ui.add(
                            egui::Label::new(RichText::new(&path).monospace().small()).truncate(),
                        )
                        .on_hover_text(&path);
                        ui.small(match detail {
                            Some(d) if d.available => "Available",
                            Some(_) => "Unavailable",
                            None => "Checking availability…",
                        });
                        ui.horizontal_wrapped(|ui| {
                            switch(
                                ui,
                                &mut row.app.enabled,
                                &format!("Enable {} in Open With", row.app.display_name),
                            );
                            for (delta, enabled, icon, label) in [
                                (-1, index > 0, crate::ui_chrome::Icon::ArrowUp, "Move up"),
                                (
                                    1,
                                    index + 1 < count,
                                    crate::ui_chrome::Icon::ArrowDown,
                                    "Move down",
                                ),
                            ] {
                                let button = egui::Button::new("").min_size(vec2(27., 27.));
                                let r = focus_visible(ui.add_enabled(enabled, button));
                                let stroke_color = if !enabled || !ui.is_enabled() {
                                    crate::ui_chrome::TEXT_MUTED
                                } else if r.hovered() {
                                    crate::ui_chrome::TEXT_PRIMARY
                                } else {
                                    crate::ui_chrome::TEXT_SECONDARY
                                };
                                crate::ui_chrome::icons::paint(
                                    ui.painter(),
                                    r.rect,
                                    12.5,
                                    icon,
                                    stroke_color,
                                );
                                ui.ctx().accesskit_node_builder(r.id, |n| {
                                    n.set_label(format!("{label}: {}", row.app.display_name))
                                });
                                if r.on_hover_text(label).clicked() {
                                    action = Some(CardAction::Move(id, delta));
                                }
                            }
                            if focus_visible(ui.button("Remove")).clicked() {
                                action = Some(CardAction::Remove(id));
                            }
                        });
                        ui.collapsing("Change executable", |ui| {
                            let mut path = row.app.executable.to_string_lossy().into_owned();
                            super::manager::edit(ui, path_id, "EXECUTABLE PATH", &mut path, 32767);
                            row.app.executable = PathBuf::from(path);
                            if focus_visible(ui.add_enabled(owner, egui::Button::new("Browse…")))
                                .clicked()
                            {
                                action = Some(CardAction::Browse(id));
                            }
                        });
                    })
                });
            }
        });
        action
    }
}
