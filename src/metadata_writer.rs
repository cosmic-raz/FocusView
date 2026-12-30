//! One explicit captured save, lazy owned thread, one retained completion.
use crate::{
    library_ui::LibraryPanel,
    metadata_transaction::{self, Outcome, Request},
};
use eframe::egui;
use focusview_metadata_windows::{info::Info, staged::WriteValue};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
struct Worker {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Outcome>,
    join: Option<JoinHandle<()>>,
}
impl Worker {
    fn start(ctx: egui::Context, request: Request) -> Result<Self, String> {
        let path = request.captured.source.path().to_owned();
        Self::start_with(ctx, path, move |flag| {
            metadata_transaction::save(request, flag)
        })
    }
    fn start_with(
        ctx: egui::Context,
        path: std::path::PathBuf,
        run: impl FnOnce(&AtomicBool) -> Outcome + Send + 'static,
    ) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (sender, result) = mpsc::sync_channel(1);
        let join=thread::Builder::new().name("focusview-metadata-save".into()).spawn(move|| {
            let outcome=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&flag))).unwrap_or_else(|_| Outcome {path,published:false,message:"Metadata save stopped unexpectedly. Review its recovery records before retrying.".into(),journal:None});
            let _=sender.try_send(outcome); ctx.request_repaint();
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
    fn take(&mut self) -> Option<Outcome> {
        if !self.finished() {
            return None;
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.result.try_recv().ok()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
#[derive(Default)]
pub struct Controller {
    pending: Option<Request>,
    worker: Option<Worker>,
    outcome: Option<Outcome>,
    closing: bool,
    cancelling: bool,
}
impl Controller {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.worker.is_some()
    }
    pub fn begin(
        &mut self,
        captured: Arc<Info>,
        value: WriteValue,
        library: &mut LibraryPanel,
    ) -> Result<(), String> {
        self.begin_value(captured, value.into(), library)
    }
    pub fn begin_date(
        &mut self,
        captured: Arc<Info>,
        input: String,
        library: &mut LibraryPanel,
    ) -> Result<(), String> {
        self.begin_value(
            captured,
            metadata_transaction::Value::LocalDateInput(input),
            library,
        )
    }
    fn begin_value(
        &mut self,
        captured: Arc<Info>,
        value: metadata_transaction::Value,
        library: &mut LibraryPanel,
    ) -> Result<(), String> {
        if self.closing || self.busy() || self.outcome.is_some() {
            return Err("Finish the current metadata save first.".into());
        }
        let catalog = library.reserve_metadata()?;
        let recovery_directory = catalog
            .parent()
            .ok_or("Metadata recovery directory is unavailable.")?
            .join("metadata-recovery");
        self.pending = Some(Request {
            captured,
            value,
            catalog,
            recovery_directory,
        });
        self.cancelling = false;
        Ok(())
    }
    pub fn poll(&mut self, ctx: &egui::Context, library: &mut LibraryPanel) {
        if self.busy() {
            library.poll(ctx);
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
        if self.pending.is_some() && library.metadata_ready() {
            let request = self.pending.take().expect("pending save");
            let path = request.captured.source.path().to_owned();
            if self.cancelling {
                library.release_metadata(!self.closing);
                self.outcome = Some(Outcome {
                    path,
                    published: false,
                    message: "Metadata save cancelled; the image is unchanged.".into(),
                    journal: None,
                });
                return;
            }
            match Worker::start(ctx.clone(), request) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    library.release_metadata(!self.closing);
                    self.outcome = Some(Outcome {
                        path,
                        published: false,
                        message: error,
                        journal: None,
                    });
                }
            }
        }
        if self.worker.as_ref().is_some_and(Worker::finished) {
            self.outcome = self.worker.as_mut().and_then(Worker::take);
            self.worker = None;
            library.release_metadata(!self.closing);
        }
    }
    pub fn take(&mut self) -> Option<Outcome> {
        self.outcome.take()
    }
    pub fn cancel(&mut self) {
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
        if self.pending.take().is_some() {
            library.release_metadata(false);
        }
        self.cancel();
        self.poll(ctx, library);
        Some(!self.busy())
    }
}

#[cfg(test)]
#[path = "metadata_writer_tests.rs"]
mod tests;
