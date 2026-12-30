//! Captured displayed-view OS action coordinator and one joined task.
//! No raster/file work in rendering. Only owner-thread clipboard calls cross the UI boundary.
use crate::{
    handoff_runtime::{Output, Receipt, Report, Request, Worker},
    model_input::ModelInput,
};
use eframe::egui;
use focusview_external_apps::Handoff;
use std::sync::atomic::AtomicBool;

pub struct Panel {
    owner: Option<usize>,
    worker: Option<Worker>,
    kind: Option<Handoff>,
    receipt: Option<Receipt>,
    ready: Option<Report>,
    closing: bool,
    cancelled: bool,
    hidden: bool,
    focus: bool,
}
impl Panel {
    pub fn new(owner: Option<usize>) -> Self {
        Self {
            owner,
            worker: None,
            kind: None,
            receipt: None,
            ready: None,
            closing: false,
            cancelled: false,
            hidden: false,
            focus: false,
        }
    }
    pub fn modal(&self) -> bool {
        self.worker.is_some() || self.ready.is_some()
    }
    pub fn open(&mut self, ctx: &egui::Context, kind: Handoff, input: ModelInput) {
        if self.closing || self.modal() {
            return;
        }
        self.receipt = None;
        self.kind = Some(kind);
        self.cancelled = false;
        self.hidden = false;
        self.focus = true;
        let request = Request {
            kind,
            input: Box::new(input),
            owner: self.owner,
        };
        match Worker::start(ctx.clone(), request) {
            Ok(worker) => self.worker = Some(worker),
            Err(error) => self.error(error),
        }
    }
    fn error(&mut self, message: String) {
        self.receipt = Some(Receipt {
            message,
            failed: true,
        });
    }
    pub fn cancel_hide(&mut self) {
        self.cancelled = true;
        self.hidden = true;
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if self.worker.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        if self.worker.as_ref().is_some_and(Worker::finished) {
            let report = self.worker.as_mut().and_then(Worker::take);
            self.worker = None;
            self.ready = report;
        }
        if self.ready.as_ref().is_some_and(|r| {
            self.cancelled || self.closing || matches!(r.result, Ok(Output::Receipt(_)) | Err(_))
        }) && let Some(report) = self.ready.take()
        {
            self.finish(report);
        }
    }
    fn finish(&mut self, report: Report) {
        let cancelled = self.cancelled || self.closing || report.cancelled;
        match report.result {
            Ok(Output::Receipt(receipt)) => self.receipt = Some(receipt),
            #[cfg(windows)]
            Ok(Output::Clipboard(prepared)) => {
                if cancelled {
                    self.receipt = Some(Receipt {
                        message: "Copying the displayed image was cancelled.".into(),
                        failed: false,
                    });
                } else if let Some(owner) = self.owner {
                    match focusview_external_windows::handoff::copy_clipboard_image(
                        owner,
                        prepared,
                        &AtomicBool::new(false),
                    ) {
                        Ok(receipt) => {
                            self.receipt = Some(Receipt {
                                message: receipt.message,
                                failed: receipt.failed,
                            });
                        }
                        Err(error) => {
                            self.error(format!("Could not copy the displayed image: {error}"))
                        }
                    }
                } else {
                    self.error(
                        "The viewer window is unavailable for copying the displayed image.".into(),
                    );
                }
            }
            Err(error) => {
                self.receipt = Some(Receipt {
                    message: format!(
                        "{error}{}",
                        if report.copies.is_empty() {
                            ""
                        } else {
                            " Prepared copies remain available."
                        }
                    ),
                    failed: !cancelled,
                })
            }
        }
    }
    pub fn take(&mut self) -> Option<Receipt> {
        self.receipt.take()
    }
    pub fn guard_close(&mut self, requested: bool, ctx: &egui::Context) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        self.cancel_hide();
        self.poll(ctx);
        Some(self.worker.is_none() && self.ready.is_none())
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        if self.hidden {
            return;
        }
        if self.ready.is_some()
            && !ctx.input(|i| i.viewport().focused == Some(false))
            && let Some(report) = self.ready.take()
        {
            self.finish(report);
        }
        if let Some(worker) = &self.worker {
            let mut focus = None;
            let modal = crate::ui_accessibility::modal(
                ctx,
                egui::Id::new("displayed-view-handoff-progress"),
                "PREPARING DISPLAYED IMAGE",
                440.,
                |ui| {
                    crate::ui_accessibility::announce(ui.label("Preparing the captured media…"));
                    if let Some(kind) = self.kind {
                        ui.label(kind.label());
                    }
                    ui.spinner();
                    let cancel = ui.button("CANCEL");
                    if self.focus {
                        cancel.request_focus();
                        self.focus = false;
                    }
                    if cancel.clicked() {
                        worker.cancel();
                        self.cancelled = true;
                    }
                    focus = Some(cancel.id);
                },
            );
            if modal.should_close() {
                worker.cancel();
                self.cancelled = true;
            }
            if let Some(id) = focus {
                crate::ui_accessibility::modal_focus_wrap(ctx, id, id, modal.response.layer_id);
            }
        }
    }
}
#[cfg(test)]
#[path = "handoff_ui_tests.rs"]
mod tests;
