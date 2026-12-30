//! Accepted close intent and independent worker readiness composition.
use super::*;
impl Viewer {
    pub(super) fn request_window_close(&mut self, ctx: &egui::Context) {
        if self.preferences.quicklook_enabled
            && !self.explicit_quit
            && !self.close_intent.requested()
            && self.editor.is_none()
            && !self.file_worker.busy
            && !self.external.picker_needs_close()
        {
            self.hide_to_tray(ctx);
            return;
        }
        if let Some(editor) = &mut self.editor {
            editor.request_quit();
        } else {
            self.close_intent.update(true, false, false);
        }
        ctx.request_repaint();
    }
    fn guard_animation_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.animations = std::array::from_fn(|_| None);
        let mut ready = true;
        for worker in self.animation_workers.iter_mut().flatten() {
            ready &= worker.guard_close(true) == Some(true);
        }
        Some(ready)
    }
    pub(super) fn closing_ui(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG).inner_margin(24.0))
            .show(ui, |ui| {
                crate::ui_accessibility::announce(ui.label("Finishing work before closing…"));
                if self.file_worker.busy || self.external.picker_needs_close() {
                    crate::ui_accessibility::announce(ui.label(&self.global_message));
                }
            });
    }
    pub(super) fn maintain_close(&mut self, ctx: &egui::Context) {
        let present = self.editor.is_some();
        let close_req = ctx.input(|i| i.viewport().close_requested());
        if close_req
            && self.preferences.quicklook_enabled
            && !self.explicit_quit
            && !self.close_intent.requested()
            && !present
            && !self.file_worker.busy
            && !self.external.picker_needs_close()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_to_tray(ctx);
            return;
        }
        if !present && !self.close_intent.requested() && !close_req {
            return;
        }
        let event = self.editor.as_mut().and_then(|editor| editor.maintain(ctx));
        let accepted = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.quit_accepted());
        let quit = self.apply_editor_event(ctx, event);
        self.finish_close(ctx, present, accepted || quit);
    }

    pub(super) fn finish_close(
        &mut self,
        ctx: &egui::Context,
        editor_present: bool,
        editor_quit: bool,
    ) {
        let requested = self.close_intent.update(
            ctx.input(|i| i.viewport().close_requested()),
            editor_present,
            editor_quit,
        );
        if requested {
            self.quicklook.shutdown();
            self.stop_slideshow();
        }
        let file = self.file_worker.guard_close(requested);
        let library_files = self.library_jobs.guard_close(requested, ctx);
        let handoffs = self.handoffs.guard_close(requested, ctx);
        if requested {
            self.poll_file_result();
            self.poll_library_jobs(ctx);
        }
        #[cfg(windows)]
        let media = self.guard_media_close(ctx, requested);
        #[cfg(not(windows))]
        let media = None;
        #[cfg(windows)]
        let metadata = self.metadata.guard_close(requested);
        #[cfg(windows)]
        let metadata_write = self
            .metadata_save
            .guard_close(requested, ctx, &mut self.library);
        #[cfg(not(windows))]
        let metadata_write = None;
        #[cfg(windows)]
        let metadata_recovery =
            self.metadata_recovery
                .guard_close(requested, ctx, &mut self.library);
        #[cfg(not(windows))]
        let metadata_recovery = None;
        #[cfg(not(windows))]
        let metadata = None;
        let readiness = [
            file,
            library_files,
            handoffs,
            self.font_fallbacks.guard_close(requested),
            self.guard_animation_close(requested),
            self.prefetch.guard_close(requested),
            self.refinement.guard_close(requested),
            self.thumbnails.guard_close(requested),
            self.folder_tx.guard_close(requested),
            self.monitor.guard_close(requested),
            self.editor
                .as_mut()
                .and_then(|editor| editor.guard_close(requested)),
            // A committed rename/removal can relocate saved preferences. Take
            // its actual effect before sending the final settings snapshot.
            self.guard_settings_close(
                requested && file != Some(false) && library_files != Some(false),
            ),
            self.telemetry.guard_close(requested),
            metadata,
            metadata_write,
            metadata_recovery,
            self.browser.favorites.guard_close(requested),
            self.external.guard_close(ctx, requested),
            self.semantic.guard_close(requested, &mut self.library),
            self.library.guard_close(requested),
            self.analysis.guard_close(requested),
            self.models.guard_close(requested),
            self.background.guard_close(requested),
            self.upscale.guard_close(requested),
            self.erase.guard_close(requested),
            self.agent.guard_close(requested),
            self.slideshow.guard_close(requested),
            media,
        ];
        if requested && file == Some(false) && self.file_worker.busy {
            self.global_message = "Cancelling file operation safely before closing…".into();
        }
        if self.external.picker_needs_close() {
            self.global_message = "Close the Windows app picker to finish closing.".into();
        }
        if requested {
            // The ordinary UI stops rendering after close is accepted. These
            // owners finish cancellation and join only when their completion
            // queues are drained, including in minimized logic-only frames.
            // Run after every guard has stopped admission; readiness is checked
            // again on the next scheduled frame.
            self.library.poll(ctx);
            self.semantic.poll(ctx, &mut self.library);
            self.analysis.poll(ctx);
            self.models.poll(ctx);
            self.background.poll(ctx);
            self.upscale.poll(ctx);
            self.erase.poll(ctx);
            self.agent.poll(ctx);
        }
        let timed_out = self
            .close_intent
            .timed_out(crate::shutdown::SHUTDOWN_TIMEOUT);
        if timed_out && readiness.contains(&Some(false)) {
            tracing::warn!(
                "Viewer shutdown exceeded {:?}; proceeding with bounded close",
                crate::shutdown::SHUTDOWN_TIMEOUT
            );
        }
        crate::shutdown::finish_close(ctx, readiness, false, timed_out);
    }
}
