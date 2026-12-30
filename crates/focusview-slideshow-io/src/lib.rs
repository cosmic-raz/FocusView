//! No startup service. One explicit task owns and joins one read-only worker.
use focusview_slideshow::Playlist;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread::JoinHandle,
};
type Result = std::result::Result<Playlist, String>;
fn prepare(paths: Vec<PathBuf>, cancel: &AtomicBool) -> Result {
    let snapshot = Playlist::new(paths)?;
    let mut available = Vec::new();
    for path in snapshot.paths() {
        if cancel.load(Ordering::Acquire) {
            return Err("Slideshow preparation cancelled.".into());
        }
        let valid = std::fs::metadata(path).is_ok_and(|m| m.is_file());
        if cancel.load(Ordering::Acquire) {
            return Err("Slideshow preparation cancelled.".into());
        }
        if valid {
            available.push(path.clone());
        }
    }
    Playlist::new(available)
}
pub struct Task {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    receiver: Receiver<Result>,
}
impl Task {
    pub fn start(
        paths: Vec<PathBuf>,
        notify: impl FnOnce() + Send + 'static,
    ) -> std::result::Result<Self, String> {
        if paths.len() > focusview_slideshow::MAX_ITEMS {
            return Err("The selected slideshow exceeds the item limit.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("focusview-playlist-prepare".into())
            .spawn(move || {
                let result = prepare(paths, &stop);
                let _ = sender.send(result);
                notify();
            })
            .map_err(|_| "The slideshow check could not start.")?;
        Ok(Self {
            cancel,
            thread: Some(thread),
            receiver,
        })
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn poll(&mut self) -> Option<Result> {
        if !self.thread.as_ref()?.is_finished() {
            return None;
        }
        let joined = self.thread.take().unwrap().join();
        if joined.is_err() {
            return Some(Err("The slideshow check failed.".into()));
        }
        Some(
            self.receiver
                .try_recv()
                .unwrap_or_else(|_| Err("The slideshow check returned no result.".into())),
        )
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::AtomicU64,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "focusview-playlist-io-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let p = self.0.canonicalize().unwrap();
            assert_eq!(
                p.parent(),
                Some(std::env::temp_dir().canonicalize().unwrap().as_path())
            );
            assert!(
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-playlist-io-")
            );
            std::fs::remove_dir_all(p).unwrap();
        }
    }
    #[test]
    fn availability_is_read_only_and_keeps_selected_order() {
        let f = Fixture::new();
        let a = f.0.join("a.png");
        let b = f.0.join("b.png");
        std::fs::write(&a, b"first").unwrap();
        std::fs::write(&b, b"second").unwrap();
        let list = prepare(
            vec![
                b.clone(),
                f.0.join("missing.png"),
                f.0.clone(),
                a.clone(),
                b.clone(),
            ],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(list.paths(), [b.clone(), a.clone()]);
        assert_eq!(std::fs::read(a).unwrap(), b"first");
        assert_eq!(std::fs::read(b).unwrap(), b"second");
    }
    #[test]
    fn cancellation_and_insufficient_availability_do_not_publish_a_partial_playlist() {
        let f = Fixture::new();
        let a = f.0.join("a.png");
        let b = f.0.join("b.png");
        std::fs::write(&a, b"first").unwrap();
        assert!(prepare(vec![a.clone(), b.clone()], &AtomicBool::new(true)).is_err());
        assert!(prepare(vec![a, b], &AtomicBool::new(false)).is_err());
    }
    #[test]
    fn explicit_task_returns_after_its_worker_is_joined() {
        let f = Fixture::new();
        let paths: Vec<_> = (0..3)
            .map(|i| {
                let p = f.0.join(format!("{i}.png"));
                std::fs::write(&p, b"synthetic").unwrap();
                p
            })
            .collect();
        let notified = Arc::new(AtomicBool::new(false));
        let signal = notified.clone();
        let mut task = Task::start(paths, move || signal.store(true, Ordering::Release)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = task.poll() {
                assert_eq!(result.unwrap().len(), 3);
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(notified.load(Ordering::Acquire));
        assert!(task.thread.is_none());
    }
}
