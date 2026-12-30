//! Compose captured drafts, library suspension and the joined metadata writer.
use super::*;
impl Viewer {
    pub(super) fn metadata_modal(&self) -> bool {
        self.metadata_edit.is_some()
            || self.metadata_save.busy()
            || self.metadata_recovery.visible
            || self.metadata_recovery.busy()
    }
    pub(super) fn poll_metadata_save(&mut self, ctx: &egui::Context) {
        self.metadata_recovery.poll(ctx, &mut self.library);
        let changed = self.metadata_recovery.take_changed();
        if !changed.is_empty() {
            self.metadata.sync(ctx, None);
            self.accept_file_effect(crate::file_actions::Effect {
                changed,
                ..Default::default()
            });
        }
        self.metadata_save.poll(ctx, &mut self.library);
        if let Some(outcome) = self.metadata_save.take() {
            let refresh = outcome.published || outcome.journal.is_some();
            if outcome.published {
                self.metadata_edit = None;
            } else if let Some(dialog) = self.metadata_edit.as_mut() {
                dialog.set_error(outcome.message.clone());
            }
            let mut message = if outcome.published {
                outcome.message
            } else {
                format!("METADATA SAVE FAILED · {}", outcome.message)
            };
            if let Some(journal) = outcome.journal {
                message.push_str(&format!(
                    " · Recovery: {}",
                    crate::browser::display_path(&journal)
                ));
            }
            if refresh {
                self.metadata.sync(ctx, None);
            }
            self.accept_file_effect(crate::file_actions::Effect {
                message,
                changed: if refresh {
                    vec![outcome.path]
                } else {
                    Vec::new()
                },
                failed: false,
                ..Default::default()
            });
        }
    }
    pub(super) fn show_metadata_edit(&mut self, ctx: &egui::Context) {
        self.metadata_recovery.show(ctx, &mut self.library);
        if self.metadata_recovery.visible || self.metadata_recovery.busy() {
            return;
        }
        if self.metadata_save.busy() {
            let modal = crate::ui_accessibility::modal(
                ctx,
                egui::Id::new("metadata-save-progress"),
                "SAVING METADATA",
                420.,
                |ui| {
                    crate::ui_accessibility::announce(ui.label("Finishing the metadata save…"));
                    ui.spinner();
                    if ui.button("CANCEL SAVE").clicked() {
                        self.metadata_save.cancel();
                    }
                },
            );
            if modal.should_close() {
                self.metadata_save.cancel();
            }
            return;
        }
        let Some(dialog) = self.metadata_edit.as_mut() else {
            return;
        };
        match dialog.show(ctx) {
            crate::metadata_edit_ui::Action::Pending => {}
            crate::metadata_edit_ui::Action::Cancel => self.metadata_edit = None,
            crate::metadata_edit_ui::Action::Save(value) => {
                let captured = dialog.captured.clone();
                match self.metadata_save.begin(captured, value, &mut self.library) {
                    Ok(()) => {}
                    Err(error) => dialog.set_error(error),
                }
            }
            crate::metadata_edit_ui::Action::SaveDate(input) => {
                let captured = dialog.captured.clone();
                if let Err(error) =
                    self.metadata_save
                        .begin_date(captured, input, &mut self.library)
                {
                    dialog.set_error(error);
                }
            }
        }
    }
}
