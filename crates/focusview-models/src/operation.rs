//! A single explicit bounded job, with no persistent idle thread or GUI dependency.
use crate::{FilePin, Reader, Result, Status, Writer, cancelled};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
};
#[derive(Clone, Debug)]
pub enum Action {
    Verify,
    Import(PathBuf),
    Remove,
}
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub name: String,
    pub index: usize,
    pub files: usize,
    pub copied: u64,
    pub total: u64,
}
pub struct Report {
    pub files: Vec<(String, Status)>,
}
pub struct Operation {
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    result: Receiver<Result<Report>>,
    thread: Option<JoinHandle<()>>,
}
impl Operation {
    pub fn start(root: PathBuf, pins: Vec<FilePin>, action: Action) -> Result<Self> {
        if !root.is_absolute() || pins.is_empty() || pins.len() > 32 {
            return Err("Model job needs an absolute private root and 1–32 pinned files.".into());
        }
        let mut names = std::collections::HashSet::new();
        let mut bytes = 0u64;
        for pin in &pins {
            if !names.insert(pin.name()) {
                return Err("Duplicate model job artifact.".into());
            }
            bytes = bytes
                .checked_add(pin.bytes())
                .ok_or("Model job byte count overflow")?;
        }
        if bytes > 1024 * 1024 * 1024 {
            return Err("Model set exceeds the 1 GiB job budget.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress {
            files: pins.len(),
            ..Default::default()
        }));
        let (send, result) = mpsc::sync_channel(1);
        let c = Arc::clone(&cancel);
        let p = Arc::clone(&progress);
        let thread = thread::Builder::new()
            .name("FocusView model files".into())
            .spawn(move || {
                let result = run(root, &pins, action, &c, &p);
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
    /// Finished means the worker has dropped all file handles/leases, not merely sent a result.
    pub fn poll(&mut self) -> Option<Result<Report>> {
        if !self.thread.as_ref().is_some_and(|t| t.is_finished()) {
            return None;
        }
        if self.thread.take().unwrap().join().is_err() {
            return Some(Err("Model worker failed; files must be rechecked.".into()));
        }
        Some(
            self.result
                .try_recv()
                .unwrap_or_else(|_| Err("Model worker exited without a result.".into())),
        )
    }
}
impl Drop for Operation {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn run(
    root: PathBuf,
    pins: &[FilePin],
    action: Action,
    cancel: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<Report> {
    cancelled(cancel)?;
    if matches!(action, Action::Verify | Action::Remove)
        && !root.try_exists().map_err(|e| e.to_string())?
    {
        return Ok(Report {
            files: pins
                .iter()
                .map(|p| (p.name().into(), Status::Missing))
                .collect(),
        });
    }
    let mut report = Report {
        files: Vec::with_capacity(pins.len()),
    };
    if matches!(action, Action::Verify) {
        let reader = Reader::open(root)?;
        for (i, pin) in pins.iter().enumerate() {
            cancelled(cancel)?;
            *progress.lock().map_err(|e| e.to_string())? = Progress {
                name: pin.name().into(),
                index: i,
                files: pins.len(),
                copied: 0,
                total: pin.bytes(),
            };
            report
                .files
                .push((pin.name().into(), reader.verify(pin, cancel)?));
        }
        return Ok(report);
    }
    let mut writer = Writer::open(root)?;
    for (i, pin) in pins.iter().enumerate() {
        cancelled(cancel)?;
        *progress.lock().map_err(|e| e.to_string())? = Progress {
            name: pin.name().into(),
            index: i,
            files: pins.len(),
            copied: 0,
            total: pin.bytes(),
        };
        match &action {
            Action::Import(source) => {
                if writer.verify(pin, cancel)? != Status::Verified {
                    writer.import(pin, &source.join(pin.name()), cancel, |copied, total| {
                        if let Ok(mut p) = progress.lock() {
                            p.copied = copied;
                            p.total = total;
                        }
                    })?;
                }
            }
            Action::Remove => writer.remove(pin, cancel)?,
            Action::Verify => unreachable!(),
        }
        report
            .files
            .push((pin.name().into(), writer.verify(pin, cancel)?));
    }
    cancelled(cancel)?;
    Ok(report)
}
