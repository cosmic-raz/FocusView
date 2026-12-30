use super::*;
use std::{
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
};
pub struct Download {
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    result: Receiver<Result<Report>>,
    thread: Option<JoinHandle<()>>,
}
impl Download {
    /// Explicit verified package acquisition. Loaded runtime sessions retain the
    /// store lease; the UI also enforces the process-resident restart guard.
    pub fn package(root: PathBuf, package: focusview_model_package::Package) -> Result<Self> {
        Self::package_with(root, package, || Native)
    }
    pub(crate) fn package_with<T: Transport + 'static, F: FnOnce() -> T + Send + 'static>(
        root: PathBuf,
        package: focusview_model_package::Package,
        factory: F,
    ) -> Result<Self> {
        validate(&root, std::slice::from_ref(package.archive()))?;
        Self::launch(root, Plan::Package(package), factory)
    }
    /// Explicit activation only. Warm verified files make no HTTP requests.
    pub fn start(root: PathBuf, files: Vec<Manifest>) -> Result<Self> {
        Self::start_with(root, files, || Native)
    }
    pub(crate) fn start_with<T: Transport + 'static, F: FnOnce() -> T + Send + 'static>(
        root: PathBuf,
        files: Vec<Manifest>,
        factory: F,
    ) -> Result<Self> {
        validate(&root, &files)?;
        Self::launch(root, Plan::Files(files), factory)
    }
    fn launch<T: Transport + 'static, F: FnOnce() -> T + Send + 'static>(
        root: PathBuf,
        plan: Plan,
        factory: F,
    ) -> Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress {
            files: match &plan {
                Plan::Files(files) => files.len(),
                Plan::Package(_) => 1,
            },
            ..Default::default()
        }));
        let (send, result) = mpsc::sync_channel(1);
        let (c, p) = (cancel.clone(), progress.clone());
        let thread = thread::Builder::new()
            .name("focusview-model-download".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match plan {
                        Plan::Files(files) => run(root, &files, &mut factory(), &c, &p),
                        Plan::Package(package) => {
                            run_package(root, &package, &mut factory(), &c, &p)
                        }
                    }))
                    .unwrap_or_else(|_| {
                        Err("Model download worker panicked; its resources were released.".into())
                    });
                let _ = send.send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            progress,
            result,
            thread: Some(thread),
        })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn progress(&self) -> Progress {
        self.progress.lock().map(|p| p.clone()).unwrap_or_default()
    }
    pub fn poll(&mut self) -> Option<Result<Report>> {
        if !self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        let thread = self.thread.take().unwrap();
        if thread.join().is_err() {
            return Some(Err("Model download worker failed.".into()));
        }
        Some(
            self.result
                .try_recv()
                .unwrap_or_else(|_| Err("Model download worker returned no result.".into())),
        )
    }
}
enum Plan {
    Files(Vec<Manifest>),
    Package(focusview_model_package::Package),
}
impl Drop for Download {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
