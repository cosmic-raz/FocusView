//! Explicit local Places controls. No GPS/file/store work occurs on the UI.
use super::*;
impl LibraryPanel {
    pub(super) fn show_places_prompt(&mut self, ctx: &egui::Context) {
        use crate::ui_accessibility::{focus_visible, modal_focus_wrap};
        let can_enable = self.enabled && !self.busy && !self.stopping;
        let Some(focus_cancel) = self.places_prompt.as_mut() else {
            return;
        };
        let modal = crate::ui_accessibility::dialog_shell(ctx, egui::Id::new("library-places-enable"))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 80.).clamp(144., 476.));
                ctx.accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(egui::accesskit::Role::Dialog);
                    node.set_label("Enable Local Places?");
                    node.set_modal();
                });
                ui.label(
                    egui::RichText::new("ENABLE LOCAL PLACES?")
                        .size(11.)
                        .extra_letter_spacing(1.5)
                        .strong(),
                );
                ui.add_space(8.);
                egui::ScrollArea::vertical()
                    .id_salt("places-consent-copy")
                    .max_height((ctx.content_rect().height() - 140.).max(36.))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new("FocusView will read GPS coordinates already embedded in media under your watched folders and store them only in the local library index. It never uses your PC's current location and sends nothing to a map, cloud, or AI provider. Original files are unchanged.")
                                    .size(11.)
                                    .line_height(Some(18.))
                                    .color(egui::Color32::from_gray(142)),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(12.);
                ui.separator();
                ui.add_space(12.);
                let width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
                ui.horizontal(|ui| {
                    let enable = ui.add_enabled_ui(can_enable, |ui| {
                        focus_visible(ui.add_sized(
                            [width, 36.],
                            egui::Button::new(
                                egui::RichText::new("Enable Local Places").color(egui::Color32::BLACK),
                            )
                            .fill(crate::ui_chrome::ACCENT),
                        ))
                    }).inner;
                    let cancel = focus_visible(ui.add_sized([width, 36.], egui::Button::new("Cancel")));
                    if cancel.enabled() && std::mem::take(focus_cancel) {
                        cancel.request_focus();
                    }
                    modal_focus_wrap(ctx, enable.id, cancel.id, ui.layer_id());
                    (enable.clicked(), cancel.clicked())
                })
                .inner
            });
        let (enable, cancel) = modal.inner;
        let escape = modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if cancel || escape {
            self.places_prompt = None;
            self.query.view_mode = ViewMode::Timeline;
            self.queue_filter();
        } else if enable {
            self.places_prompt = None;
            self.send(Command::SetPlaces(true));
            self.places_read_pending = self.busy;
            self.queue_filter();
        }
    }

    pub(super) fn places_controls(&mut self, ui: &mut Ui) {
        let enabled = self.view.as_ref().is_some_and(|v| v.places.is_some());
        let checked = self
            .view
            .as_ref()
            .and_then(|v| v.places.as_ref())
            .map_or(0, |p| p.checked);
        egui::CollapsingHeader::new("PLACES · LOCAL GPS").id_salt("library-places").show(ui,|ui|{
            ui.label("Read GPS tags into this local library. No map service or upload is used.");
            ui.add_enabled_ui(self.enabled&&!self.busy&&!self.stopping,|ui|{
                if !enabled{
                    ui.label("Places is off. Enabling it records your choice; photos are read only when you request it.");
                    if ui.button("ENABLE PLACES").clicked(){self.send(Command::SetPlaces(true));}
                }else{
                    control_group(ui, |ui|{
                        if ui.button("READ ALL PLACES").clicked(){self.send(Command::EnrichAllPlaces);}
                        if ui.add_enabled(self.selected.as_ref().is_some_and(|p| !crate::m5_formats::audio(p)),egui::Button::new("READ SELECTED PLACE")).clicked(){self.send(Command::EnrichPlaces(vec![self.selected.clone().unwrap()]));}
                        if ui.button("DISABLE & FORGET PLACES").clicked(){self.send(Command::SetPlaces(false));}
                    });
                    ui.small("Read All checks every saved photo. Cancel keeps the previously saved results.");
                    ui.small("Forgetting clears cached places in this catalog. Source tags and preserved recovery copies remain.");
                    if ui.checkbox(&mut self.query.places_only,"ONLY ITEMS WITH A PLACE").changed(){self.query.offset=0;self.query_at=Some(Instant::now());}
                    ui.label(format!("{checked} checked · search place labels or coordinates"));
                    ui.small("JPEG, PNG and classic TIFF GPS headers; area labels currently support ASCII encoding.");
                }
            });
        });
    }
    pub(super) fn place_detail(&self, ui: &mut Ui, path: &std::path::Path) {
        if let Some(p) = self
            .view
            .as_ref()
            .and_then(|v| v.places.as_ref())
            .and_then(|p| p.locations.get(&path_key(path)))
        {
            ui.label(format!("Place: {}", p.display_text()));
            if !p.label().is_empty() {
                ui.label(p.coordinate_text());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_prompt_defaults_to_cancel_and_keeps_local_indexing_off() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut panel = LibraryPanel {
            enabled: true,
            query: Query {
                view_mode: ViewMode::Places,
                ..Default::default()
            },
            places_prompt: Some(true),
            ..Default::default()
        };
        let paint = |panel: &mut LibraryPanel, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1139., 586.),
                    )),
                    ..Default::default()
                },
                |_| panel.show_places_prompt(&ctx),
            );
            output.textures_delta.clear();
            output
        };
        paint(&mut panel, vec![]);
        let output = paint(&mut panel, vec![]);
        let accessibility = output.platform_output.accesskit_update.unwrap();
        assert!(
            accessibility
                .nodes
                .iter()
                .any(|(id, node)| { *id == accessibility.focus && node.label() == Some("Cancel") })
        );
        paint(
            &mut panel,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(!panel.modal_open());
        assert!(!panel.places_read_pending);
        assert_eq!(panel.query.view_mode, ViewMode::Timeline);
    }
}
