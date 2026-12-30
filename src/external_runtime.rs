//! One lazy joined external-app worker. No process handles or native icons cross into GUI ownership.
use eframe::egui;
use focusview_external_apps::{App, Config};
use focusview_external_windows::{Discovery, Inspected};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    AppDetails,
    Inspect,
    Discover,
    Launch,
    Choose,
}
pub enum Operation {
    AppDetails(Vec<PathBuf>),
    Inspect { config: Config, source: PathBuf },
    Discover,
    Launch { app: App, source: PathBuf },
    Choose { owner: usize, source: PathBuf },
}
impl Operation {
    pub fn kind(&self) -> Kind {
        match self {
            Self::AppDetails(_) => Kind::AppDetails,
            Self::Inspect { .. } => Kind::Inspect,
            Self::Discover => Kind::Discover,
            Self::Launch { .. } => Kind::Launch,
            Self::Choose { .. } => Kind::Choose,
        }
    }
}
pub enum Output {
    AppDetails(Vec<Inspected>),
    Inspected {
        items: Vec<Inspected>,
        source_available: bool,
    },
    Discovered(Discovery),
    Launched(u32),
    Chosen(bool),
}
struct Job {
    id: u64,
    operation: Operation,
    cancel: Arc<AtomicBool>,
}
pub struct Event {
    pub id: u64,
    pub result: Result<Output, String>,
}
pub struct Runtime {
    send: Option<mpsc::SyncSender<Job>>,
    receive: mpsc::Receiver<Event>,
    join: Option<JoinHandle<()>>,
    cancel: Option<Arc<AtomicBool>>,
    current: Option<Kind>,
    next: u64,
}
fn execute(operation: Operation, cancel: &AtomicBool) -> Result<Output, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("External-app operation cancelled.".into());
    }
    match operation {
        Operation::AppDetails(paths) => {
            let apps = paths
                .into_iter()
                .map(|executable| App {
                    display_name: "Application".into(),
                    executable,
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            focusview_external_windows::inspect(&apps, cancel).map(Output::AppDetails)
        }
        Operation::Inspect { config, source } => {
            let items = focusview_external_windows::inspect(&config.apps, cancel)?;
            let source_available = focusview_external_windows::available(&source);
            if cancel.load(Ordering::Acquire) {
                return Err("External-app operation cancelled.".into());
            }
            Ok(Output::Inspected {
                items,
                source_available,
            })
        }
        Operation::Discover => focusview_external_windows::discover(cancel).map(Output::Discovered),
        Operation::Launch { app, source } => {
            focusview_external_windows::launch(&app, &source, cancel).map(Output::Launched)
        }
        Operation::Choose { owner, source } => {
            focusview_external_windows::choose(owner, &source, cancel).map(Output::Chosen)
        }
    }
}
impl Runtime {
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        Self::start_with(ctx, execute)
    }
    fn start_with(
        ctx: egui::Context,
        mut run: impl FnMut(Operation, &AtomicBool) -> Result<Output, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (send, incoming) = mpsc::sync_channel::<Job>(1);
        let (results, receive) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("focusview-external-apps".into())
            .spawn(move || {
                while let Ok(job) = incoming.recv() {
                    let result = run(job.operation, &job.cancel);
                    if results.try_send(Event { id: job.id, result }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            send: Some(send),
            receive,
            join: Some(join),
            cancel: None,
            current: None,
            next: 0,
        })
    }
    pub fn busy(&self) -> bool {
        self.current.is_some()
    }
    pub fn kind(&self) -> Option<Kind> {
        self.current
    }
    pub fn request(&mut self, operation: Operation) -> Result<u64, String> {
        if self.busy() {
            return Err("An external-app operation is already running.".into());
        }
        let send = self
            .send
            .as_ref()
            .ok_or("The external-app worker is stopping.")?;
        let id = self
            .next
            .checked_add(1)
            .ok_or("External-app sequence exhausted")?;
        let cancel = Arc::new(AtomicBool::new(false));
        let kind = operation.kind();
        send.try_send(Job {
            id,
            operation,
            cancel: cancel.clone(),
        })
        .map_err(|_| "The external-app worker is unavailable.")?;
        self.next = id;
        self.cancel = Some(cancel);
        self.current = Some(kind);
        Ok(id)
    }
    pub fn cancel(&self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }
    pub fn poll(&mut self) -> Result<Option<Event>, String> {
        match self.receive.try_recv() {
            Ok(event) => {
                self.current = None;
                self.cancel = None;
                Ok(Some(event))
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) if self.send.is_none() => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The external-app worker stopped unexpectedly.".into())
            }
        }
    }
    pub fn stopping(&self) -> bool {
        self.send.is_none()
    }
    pub fn stop(&mut self) {
        self.cancel();
        self.send = None;
    }
    pub fn stopped(&mut self) -> bool {
        if self.join.as_ref().is_some_and(|join| join.is_finished())
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        self.join.is_none()
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
#[cfg(test)]
#[path = "external_runtime_tests.rs"]
mod tests;
