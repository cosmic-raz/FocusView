//! One lazy joined displayed-view task. Image preparation and native worker
//! operations stay off the GUI; owner-window clipboard publication returns data.
use crate::model_input::ModelInput;
use eframe::egui;
use focusview_external_apps::Handoff;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
pub struct Request {
    pub kind: Handoff,
    pub input: Box<ModelInput>,
    pub owner: Option<usize>,
}
pub struct Receipt {
    pub message: String,
    pub failed: bool,
}
pub enum Output {
    Receipt(Receipt),
    #[cfg(windows)]
    Clipboard(focusview_external_windows::handoff::PreparedClipboardImage),
}
pub struct Report {
    pub result: Result<Output, String>,
    pub copies: Vec<PathBuf>,
    pub cancelled: bool,
}
fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Windows action cancelled; any already accepted Windows action is retained.".into())
    } else {
        Ok(())
    }
}
fn cache(kind: Handoff) -> Result<PathBuf, String> {
    if !kind.personalization() {
        let temporary = std::env::temp_dir();
        if temporary.is_absolute() {
            return Ok(temporary.join("FocusViewRust").join("displayed-copies"));
        }
        return Err("The independent temporary folder is unavailable.".into());
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("FocusViewRust").join("personalization"))
        .ok_or_else(|| "The independent local application-data folder is unavailable.".into())
}
pub(crate) fn prepare_with(
    request: Request,
    root: &Path,
    cancel: &AtomicBool,
    dispatch: impl FnOnce(Handoff, Vec<PathBuf>, Option<usize>, &AtomicBool) -> Result<Output, String>,
) -> Report {
    let mut copies = Vec::new();
    let result = (|| {
        check(cancel)?;
        let prepared =
            crate::view_handoff::materialize(&request.input, request.kind, root, cancel)?;
        if prepared.generated {
            copies.push(prepared.path.clone());
        }
        check(cancel)?;
        dispatch(request.kind, vec![prepared.path], request.owner, cancel)
    })();
    Report {
        result,
        copies,
        cancelled: cancel.load(Ordering::Acquire),
    }
}
fn dispatch(
    kind: Handoff,
    paths: Vec<PathBuf>,
    owner: Option<usize>,
    cancel: &AtomicBool,
) -> Result<Output, String> {
    #[cfg(windows)]
    {
        use focusview_external_windows::handoff as native;
        if kind == Handoff::CopyDisplayed {
            return native::prepare_clipboard_image(&paths[0], cancel).map(Output::Clipboard);
        }
        native::execute(kind, &paths[0], owner, cancel).map(|r| {
            Output::Receipt(Receipt {
                message: r.message,
                failed: r.failed,
            })
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, paths, owner, cancel);
        Err("Windows actions require Windows.".into())
    }
}
fn run(request: Request, cancel: &AtomicBool) -> Report {
    match cache(request.kind) {
        Ok(root) => prepare_with(request, &root, cancel, dispatch),
        Err(error) => Report {
            result: Err(error),
            copies: Vec::new(),
            cancelled: cancel.load(Ordering::Acquire),
        },
    }
}
pub struct Worker {
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<Report>,
    join: Option<JoinHandle<()>>,
}
fn unknown() -> Report {
    Report {
        result: Err("The Windows action stopped unexpectedly. Review Windows before trying the action again.".into()),
        copies: Vec::new(),
        cancelled: false,
    }
}
impl Worker {
    pub fn start(ctx: egui::Context, request: Request) -> Result<Self, String> {
        Self::start_with(ctx, move |flag| run(request, flag))
    }
    pub(crate) fn start_with(
        ctx: egui::Context,
        run: impl FnOnce(&AtomicBool) -> Report + Send + 'static,
    ) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (send, result) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("focusview-view-action".into())
            .spawn(move || {
                let report = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&flag)))
                    .unwrap_or_else(|_| unknown());
                let _ = send.try_send(report);
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            result,
            join: Some(join),
        })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn finished(&self) -> bool {
        self.join.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn take(&mut self) -> Option<Report> {
        if !self.finished() {
            return None;
        }
        let join = self.join.take()?;
        let _ = join.join();
        Some(self.result.try_recv().unwrap_or_else(|_| unknown()))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
#[cfg(test)]
#[path = "handoff_runtime_tests.rs"]
mod tests;
