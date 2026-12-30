//! Explicit recovery review and one joined worker. No filesystem/native calls
//! occur in rendering; the existing library owner hands over its catalog lease.
use crate::{
    library_ui::LibraryPanel,
    metadata_recovery::{self, Command, Report, Request},
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

struct Worker {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Report>,
    join: Option<JoinHandle<()>>,
}
impl Worker {
    fn start(ctx: egui::Context, request: Request) -> Result<Self, String> {
        Self::start_with(ctx, move |flag| metadata_recovery::run(request, flag))
    }
    fn start_with(
        ctx: egui::Context,
        run: impl FnOnce(&AtomicBool) -> Report + Send + 'static,
    ) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (sender, result) = mpsc::sync_channel(1);
        let join=thread::Builder::new().name("focusview-metadata-recovery".into()).spawn(move|| {
            let report=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||run(&flag))).unwrap_or_else(|_|Report {message:"Recovery stopped unexpectedly. All remaining records should be reviewed again.".into(),..Default::default()});
            let _=sender.try_send(report);ctx.request_repaint();
        }).map_err(|e|e.to_string())?;
        Ok(Self {
            cancel,
            result,
            join: Some(join),
        })
    }
    fn finished(&self) -> bool {
        self.join.as_ref().is_none_or(JoinHandle::is_finished)
    }
    fn take(&mut self) -> Option<Report> {
        if !self.finished() {
            return None;
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.result.try_recv().ok()
    }
}

#[cfg(test)]
#[path = "metadata_recovery_ui_tests.rs"]
mod tests;
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    pending: Option<Request>,
    worker: Option<Worker>,
    report: Report,
    changed: Vec<PathBuf>,
    cancelling: bool,
    closing: bool,
    focus: bool,
}
impl Panel {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.worker.is_some()
    }
    pub fn open(&mut self, library: &mut LibraryPanel) {
        if self.closing {
            return;
        }
        self.visible = true;
        self.focus = true;
        self.begin(Command::Review, library);
    }
    fn begin(&mut self, command: Command, library: &mut LibraryPanel) {
        if self.closing || self.busy() {
            return;
        }
        match library.reserve_metadata() {
            Ok(catalog) => {
                self.pending = Some(Request { catalog, command });
                self.cancelling = false;
            }
            Err(error) => self.report.message = error,
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context, library: &mut LibraryPanel) {
        if self.busy() {
            library.poll(ctx);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
        if self.pending.is_some() && library.metadata_ready() {
            let request = self.pending.take().expect("pending recovery");
            if self.cancelling {
                library.release_metadata(!self.closing);
                self.report.message =
                    "Recovery cancelled. Retained files remain available for review.".into();
            } else {
                match Worker::start(ctx.clone(), request) {
                    Ok(worker) => self.worker = Some(worker),
                    Err(error) => {
                        library.release_metadata(!self.closing);
                        self.report.message = error;
                    }
                }
            }
        }
        if self.worker.as_ref().is_some_and(Worker::finished) {
            if let Some(report) = self.worker.as_mut().and_then(Worker::take) {
                self.changed.extend(report.changed.iter().cloned());
                self.report = report;
            }
            self.worker = None;
            library.release_metadata(!self.closing);
        }
    }
    pub fn take_changed(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.changed)
    }
    fn cancel(&mut self) {
        self.cancelling = true;
        if let Some(worker) = &self.worker {
            worker.cancel.store(true, Ordering::Release);
        }
    }
    pub fn guard_close(
        &mut self,
        requested: bool,
        ctx: &egui::Context,
        library: &mut LibraryPanel,
    ) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        self.visible = false;
        self.cancel();
        self.poll(ctx, library);
        Some(!self.busy())
    }
    pub fn show(&mut self, ctx: &egui::Context, library: &mut LibraryPanel) {
        if !self.visible {
            return;
        }
        let busy = self.busy();
        let mut command = None;
        let mut close = false;
        let mut focus = None;
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("metadata-recovery"),
            "METADATA RECOVERY",
            620.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                let footer = 36. + 2. * ui.spacing().item_spacing.y;
                egui::ScrollArea::vertical().id_salt("metadata-recovery-body").animated(false).min_scrolled_height(24.)
                .max_height(crate::ui_accessibility::dialog_body_height(ui,footer)).auto_shrink([false,true]).show(ui,|ui| {
                    ui.label("Recover restores a verified original only when the image is missing. Finish keeps the current image and removes its verified recovery copy and record.");
                    if busy {ui.spinner();crate::ui_accessibility::announce(ui.label("Reviewing metadata recovery…"));}
                    if !self.report.message.is_empty(){crate::ui_accessibility::announce(ui.label(&self.report.message));}
                    if !busy && self.report.rows.is_empty(){ui.label("No recovery records found.");}
                    for row in &self.report.rows {
                        ui.separator();
                        ui.label(crate::browser::display_path(row.image.as_deref().unwrap_or(&row.journal)));
                        let eligible=match &row.state {
                            Ok(focusview_metadata_windows::recovery::State::OriginalIntact)=> {ui.label("Original image present; unused edit copy retained.");true}
                            Ok(focusview_metadata_windows::recovery::State::Published)=> {ui.label("Saved image present; original recovery copy retained.");true}
                            Ok(focusview_metadata_windows::recovery::State::RestoreAvailable)=> {ui.label("Image missing; verified original available to recover.");true}
                            Ok(focusview_metadata_windows::recovery::State::NeedsAttention(error))|Err(error)=> {ui.label(error);false}
                        };
                        ui.add_enabled_ui(!busy&&eligible,|ui|ui.horizontal_wrapped(|ui| {
                            if crate::ui_accessibility::focus_visible(ui.button("RECOVER / CHECK")).clicked(){command=Some(Command::Resolve {journal:row.journal.clone(),finish:false});}
                            if crate::ui_accessibility::focus_visible(ui.button("FINISH")).clicked(){command=Some(Command::Resolve {journal:row.journal.clone(),finish:true});}
                        }));
                    }
                });
                ui.horizontal(|ui| {
                    let refresh = ui.add_enabled(!busy, egui::Button::new("REFRESH RECOVERY"));
                    if refresh.clicked() {
                        command = Some(Command::Review);
                    }
                    let done = ui.button(if busy { "CANCEL REVIEW" } else { "CLOSE" });
                    if self.focus {
                        done.request_focus();
                        self.focus = false;
                    }
                    if done.clicked() {
                        close = true;
                    }
                    focus = Some((if busy { done.id } else { refresh.id }, done.id));
                });
            },
        );
        if let Some((first, last)) = focus {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        if close || modal.should_close() {
            self.visible = false;
            self.cancel();
        }
        if let Some(command) = command {
            self.begin(command, library);
        }
    }
}
