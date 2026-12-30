//! Composition only: capture the active viewer/editor input and present receipts.
use super::*;
use focusview_external_apps::Handoff;
impl Viewer {
    pub(super) fn request_handoff(&mut self, ctx: &egui::Context, kind: Handoff) {
        let input = if let Some(editor) = &self.editor {
            editor.model_input()
        } else {
            self.nav
                .selected_path(self.nav.active)
                .cloned()
                .map(|path| self.viewer_model_input(path))
        };
        let Some(input) = input else {
            self.global_message =
                "Open a ready image or finish the current edit gesture first.".into();
            return;
        };
        if (kind.personalization()
            || kind == Handoff::CopyDisplayed
            || (kind == Handoff::Print && crate::m5_formats::audio(&input.path)))
            && crate::m5_formats::playback(&input.path)
        {
            self.global_message = "Open an image before using this destination.".into();
            return;
        }
        self.handoffs.open(ctx, kind, input);
    }
    pub(super) fn handoff_ready(&self) -> bool {
        self.nav.selected_path(self.nav.active).is_some()
            && !self.handoffs.modal()
            && !self.file_worker.busy
            && !self.orientation.pending()
    }
    pub(super) fn handoff_menu(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(self.handoff_ready(), |ui| {
            for kind in Handoff::ALL {
                if ui.button(kind.label()).clicked() {
                    self.request_handoff(ui.ctx(), kind);
                    ui.close();
                }
            }
        });
    }
    pub(super) fn poll_handoffs(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) {
            self.handoffs.cancel_hide();
        }
        self.handoffs.poll(ctx);
        if let Some(receipt) = self.handoffs.take() {
            self.accept_handoff_receipt(receipt);
        }
    }
    pub(super) fn accept_handoff_receipt(&mut self, receipt: crate::handoff_runtime::Receipt) {
        let message = if receipt.failed {
            format!("WINDOWS ACTION FAILED · {}", receipt.message)
        } else {
            receipt.message
        };
        self.global_message = message;
        if let Some(editor) = &mut self.editor {
            editor.show_command_status(&self.global_message, receipt.failed);
        }
    }
    pub(super) fn show_handoffs(&mut self, ctx: &egui::Context) {
        self.poll_handoffs(ctx);
        self.handoffs.show(ctx);
        self.poll_handoffs(ctx);
    }
}
