//! Visible-only read-only existence checks. One owned joined task, at most 32 paths per batch.
//! Cancellation is checked between OS calls; an in-progress filesystem call must return before join.
use eframe::egui;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};
const LIMIT: usize = 32;
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Probe {
    pub path: PathBuf,
    pub folder: bool,
}
type Results = Vec<(Probe, bool)>;
struct Task {
    cancel: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    receive: mpsc::Receiver<Results>,
}
impl Task {
    fn start(probes: Vec<Probe>, ctx: egui::Context) -> Result<Self, String> {
        Self::start_with(probes, ctx, |probe| {
            std::fs::metadata(&probe.path).is_ok_and(|m| {
                if probe.folder {
                    m.is_dir()
                } else {
                    m.is_file()
                }
            })
        })
    }
    fn start_with(
        probes: Vec<Probe>,
        ctx: egui::Context,
        mut check: impl FnMut(&Probe) -> bool + Send + 'static,
    ) -> Result<Self, String> {
        if probes.len() > LIMIT {
            return Err("Favorite availability batch exceeds its limit".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (send, receive) = mpsc::sync_channel(1);
        let join = std::thread::Builder::new()
            .name("focusview-favorite-availability".into())
            .spawn(move || {
                let mut results = Vec::with_capacity(probes.len());
                for probe in probes {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let valid = check(&probe);
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    results.push((probe, valid));
                }
                let _ = send.try_send(results);
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            join: Some(join),
            receive,
        })
    }
    fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    fn finished(&self) -> bool {
        self.join.as_ref().is_none_or(|j| j.is_finished())
    }
    fn finish(&mut self) -> Option<Results> {
        if !self.finished() {
            return None;
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.receive.try_recv().ok()
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
#[derive(Default)]
pub struct Owner {
    task: Option<Task>,
    wanted: Vec<Probe>,
    cache: HashMap<Probe, bool>,
    active: bool,
    error: bool,
}
impl Owner {
    pub fn available(&self, path: &std::path::Path, folder: bool) -> Option<bool> {
        self.cache
            .get(&Probe {
                path: path.to_owned(),
                folder,
            })
            .copied()
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(task) = &mut self.task {
            if task.finished() {
                if let Some(results) = task.finish() {
                    for (probe, available) in results {
                        if self.active && self.wanted.contains(&probe) {
                            self.cache.insert(probe, available);
                        }
                    }
                } else if !task.cancel.load(Ordering::Acquire) {
                    self.error = true;
                }
                self.task = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(20));
            }
        }
    }
    pub fn sync(&mut self, ctx: &egui::Context, mut visible: Vec<Probe>) {
        self.poll(ctx);
        self.active = true;
        visible.truncate(LIMIT);
        self.wanted = visible;
        self.cache.retain(|probe, _| self.wanted.contains(probe));
        if self.task.is_some() || self.error {
            return;
        }
        let missing: Vec<_> = self
            .wanted
            .iter()
            .filter(|p| !self.cache.contains_key(*p))
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        match Task::start(missing, ctx.clone()) {
            Ok(task) => self.task = Some(task),
            Err(_) => self.error = true,
        }
    }
    pub fn hide(&mut self) {
        self.active = false;
        self.wanted.clear();
        self.cache.clear();
        self.error = false;
        if let Some(task) = &self.task {
            task.stop();
        }
    }
    pub fn failed(&self) -> bool {
        self.error
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.hide();
        self.task.as_ref().map(Task::finished)
    }
}
#[cfg(test)]
#[path = "favorite_availability_tests.rs"]
mod tests;
