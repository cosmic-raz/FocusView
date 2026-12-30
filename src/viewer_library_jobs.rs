//! Apply retained library file effects before the final settings snapshot.
use super::*;
impl Viewer {
    pub(super) fn poll_library_jobs(&mut self, ctx: &egui::Context) {
        self.library_jobs.poll(ctx);
        self.poll_handoffs(ctx);
        if let Some(report) = self.library_jobs.take() {
            self.library.file_job_status(&report.effect.message);
            self.accept_file_effect(report.effect);
        }
        if let Some(path) = self.library_jobs.take_source() {
            self.library.add_synced_source(path);
        }
    }
}
