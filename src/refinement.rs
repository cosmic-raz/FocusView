//! Settled-image refinement: one worker, one pending job and one completed
//! result. No full-size pixels enter either navigation cache. A later open or
//! navigation cancels both queued and in-flight work by ticket and pane identity.
use crate::decoder::{MAX_SOURCE_PIXELS, SourceStamp};
use crate::model::Pane;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "refinement_lifecycle_tests.rs"]
mod lifecycle_tests;

pub const SETTLE_DELAY: Duration = Duration::from_millis(300);

#[derive(Default, Debug, PartialEq, Eq)]
pub enum DetailState {
    #[default]
    Preview,
    Queued(u64),
    SourceResolution,
    Limited(String),
}
impl DetailState {
    pub fn label(&self) -> &str {
        match self {
            Self::Preview => "PREVIEW",
            Self::Queued(_) => "REFINING TO SOURCE RESOLUTION",
            Self::SourceResolution => "SOURCE RESOLUTION / RGBA8",
            Self::Limited(reason) => reason,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DetailRequest {
    pub pane: Pane,
    pub generation: u64,
    pub path: PathBuf,
    pub stamp: SourceStamp,
    pub source_size: [u32; 2],
    pub gpu_edge: u32,
}
impl DetailRequest {
    pub fn matches(
        &self,
        pane: Pane,
        generation: u64,
        path: &std::path::Path,
        stamp: SourceStamp,
        source_size: [u32; 2],
    ) -> bool {
        self.pane == pane
            && self.generation == generation
            && self.path == path
            && self.stamp == stamp
            && self.source_size == source_size
    }
}

pub struct DetailPixels {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}
pub struct DetailResult {
    pub ticket: u64,
    pub request: DetailRequest,
    pub pixels: Result<DetailPixels, String>,
    pub elapsed_ms: u64,
}
struct Job {
    ticket: u64,
    request: DetailRequest,
}
#[derive(Default)]
struct Slots {
    pending: Option<Job>,
    result: Option<DetailResult>,
}
struct Shared {
    slots: Mutex<Slots>,
    wake: Condvar,
    ticket: AtomicU64,
    stop: AtomicBool,
}
impl Shared {
    fn current(&self, ticket: u64) -> bool {
        !self.stop.load(Ordering::Acquire) && self.ticket.load(Ordering::Acquire) == ticket
    }
    fn cancel(&self) {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        self.ticket.fetch_add(1, Ordering::AcqRel);
        slots.pending = None;
        slots.result = None;
    }
}
struct Exit {
    shared: Arc<Shared>,
    repaint: eframe::egui::Context,
}
impl Drop for Exit {
    fn drop(&mut self) {
        let mut slots = self.shared.slots.lock().unwrap_or_else(|p| p.into_inner());
        self.shared.stop.store(true, Ordering::Release);
        slots.pending = None;
        let result = slots.result.take();
        drop(slots);
        drop(result);
        self.repaint.request_repaint();
    }
}

pub struct DetailWorker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}
impl DetailWorker {
    pub fn start(repaint: eframe::egui::Context) -> Self {
        Self::start_with(repaint, |request, cancel| decode_detail(request, cancel))
    }
    fn start_with(
        repaint: eframe::egui::Context,
        mut read: impl FnMut(&DetailRequest, &dyn Fn() -> bool) -> Result<DetailPixels, String>
        + Send
        + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            slots: Mutex::new(Slots::default()),
            wake: Condvar::new(),
            ticket: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("focusview-source-refinement".into())
            .spawn(move || {
                let _exit = Exit {
                    shared: worker.clone(),
                    repaint: repaint.clone(),
                };
                loop {
                    let job = {
                        let mut slots = worker.slots.lock().unwrap_or_else(|e| e.into_inner());
                        while slots.pending.is_none() && !worker.stop.load(Ordering::Acquire) {
                            slots = worker.wake.wait(slots).unwrap_or_else(|e| e.into_inner());
                        }
                        if worker.stop.load(Ordering::Acquire) {
                            return;
                        }
                        slots.pending.take().expect("pending job")
                    };
                    if !worker.current(job.ticket) {
                        continue;
                    }
                    let began = Instant::now();
                    let pixels = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read(&job.request, &|| !worker.current(job.ticket))
                    }))
                    .unwrap_or_else(|_| {
                        Err("Source refinement failed; preview retained. Reopen to retry.".into())
                    });
                    // Publication and cancellation share this lock: no stale large
                    // result can remain retained after cancel() returns.
                    let mut slots = worker.slots.lock().unwrap_or_else(|e| e.into_inner());
                    if !worker.current(job.ticket) {
                        continue;
                    }
                    slots.result = Some(DetailResult {
                        ticket: job.ticket,
                        request: job.request,
                        pixels,
                        elapsed_ms: began.elapsed().as_millis() as u64,
                    });
                    drop(slots);
                    repaint.request_repaint();
                }
            })
            .expect("could not start source-resolution worker");
        Self {
            shared,
            thread: Some(thread),
        }
    }
    pub fn schedule(&self, request: DetailRequest) -> Result<u64, String> {
        let mut slots = self.shared.slots.lock().unwrap_or_else(|e| e.into_inner());
        if self.shared.stop.load(Ordering::Acquire)
            || self.thread.as_ref().is_none_or(JoinHandle::is_finished)
        {
            return Err("Source refinement is stopping or unavailable; preview retained.".into());
        }
        let ticket = self
            .shared
            .ticket
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        slots.pending = Some(Job { ticket, request });
        slots.result = None;
        drop(slots);
        self.shared.wake.notify_one();
        Ok(ticket)
    }
    pub fn cancel(&self) {
        self.shared.cancel();
    }
    pub fn take(&self) -> Option<DetailResult> {
        self.shared
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .result
            .take()
    }
    fn stop(&mut self) {
        let mut slots = self.shared.slots.lock().unwrap_or_else(|p| p.into_inner());
        self.shared.stop.store(true, Ordering::Release);
        self.shared.ticket.fetch_add(1, Ordering::AcqRel);
        slots.pending = None;
        drop(slots);
        self.shared.wake.notify_one();
    }
    fn stopped(&mut self) -> bool {
        if self.thread.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(join) = self.thread.take()
        {
            let _ = join.join();
        }
        self.thread.is_none()
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.stop();
        Some(self.stopped())
    }
    #[cfg(test)]
    fn finish(mut self) {
        self.stop();
        self.thread.take().unwrap().join().unwrap();
    }
}
impl Drop for DetailWorker {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.thread.take() {
            let _ = join.join();
        }
    }
}

fn decode_detail<F>(request: &DetailRequest, mut cancelled: F) -> Result<DetailPixels, String>
where
    F: FnMut() -> bool,
{
    if cancelled() {
        return Err("Refinement superseded".into());
    }
    if SourceStamp::read(&request.path)? != request.stamp {
        return Err("Source changed since preview; reopen to refresh".into());
    }
    #[cfg(windows)]
    {
        let Some(frame) = crate::windows_imaging::decode_full(
            &request.path,
            request.gpu_edge,
            MAX_SOURCE_PIXELS,
            &mut cancelled,
        )?
        else {
            return Err("Refinement superseded".into());
        };
        if cancelled() {
            return Err("Refinement superseded".into());
        }
        if [frame.oriented_width, frame.oriented_height] != request.source_size
            || SourceStamp::read(&request.path)? != request.stamp
        {
            return Err("Source changed during refinement; preview retained".into());
        }
        if (frame.width, frame.height) != (frame.oriented_width, frame.oriented_height) {
            return Err("Native output is not source resolution".into());
        }
        Ok(DetailPixels {
            width: frame.width as usize,
            height: frame.height as usize,
            rgba: frame.rgba,
        })
    }
    #[cfg(not(windows))]
    {
        Err("Source refinement requires the Windows native decoder".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use std::time::{SystemTime, UNIX_EPOCH};
    pub(super) fn fixture() -> (PathBuf, DetailRequest) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "focusview-detail-{}-{nonce}.png",
            std::process::id()
        ));
        RgbaImage::from_fn(5000, 16, |x, _| {
            if x % 2 == 0 {
                Rgba([255, 0, 0, 128])
            } else {
                Rgba([0, 0, 255, 255])
            }
        })
        .save(&path)
        .unwrap();
        let request = DetailRequest {
            pane: Pane::Primary,
            generation: 8,
            stamp: SourceStamp::read(&path).unwrap(),
            path: path.clone(),
            source_size: [5000, 16],
            gpu_edge: 8192,
        };
        (path, request)
    }
    #[test]
    fn different_pane_generation_path_or_signature_is_not_the_same_image() {
        let (path, request) = fixture();
        assert!(request.matches(Pane::Primary, 8, &path, request.stamp, [5000, 16]));
        assert!(!request.matches(Pane::Compare, 8, &path, request.stamp, [5000, 16]));
        assert!(!request.matches(Pane::Primary, 9, &path, request.stamp, [5000, 16]));
        assert!(!request.matches(
            Pane::Primary,
            8,
            std::path::Path::new("other.png"),
            request.stamp,
            [5000, 16]
        ));
        assert!(!request.matches(Pane::Primary, 8, &path, request.stamp, [5000, 17]));
        std::fs::remove_file(path).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn worker_restores_one_pixel_detail_beyond_preview_edge() {
        let (path, request) = fixture();
        let worker = DetailWorker::start(eframe::egui::Context::default());
        let ticket = worker.schedule(request).unwrap();
        let start = Instant::now();
        let result = loop {
            if let Some(result) = worker.take() {
                break result;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(result.ticket, ticket);
        let frame = result.pixels.unwrap();
        assert_eq!((frame.width, frame.height), (5000, 16));
        assert_eq!(&frame.rgba[..8], &[255, 0, 0, 128, 0, 0, 255, 255]);
        drop(frame);
        worker.finish();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn canceled_job_cannot_publish_or_retain_large_pixels() {
        let (path, request) = fixture();
        let worker = DetailWorker::start(eframe::egui::Context::default());
        let ticket = worker.schedule(request).unwrap();
        worker.cancel();
        assert!(!worker.shared.current(ticket));
        assert!(worker.take().is_none());
        assert!(worker.shared.slots.lock().unwrap().pending.is_none());
        worker.finish();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[ignore = "manual progressive native UI fixtures"]
    fn emit_progressive_acceptance_fixtures() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!("progressive-fixtures-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        let image = image::RgbImage::from_fn(6000, 2000, |x, y| {
            if y > 800 && y < 1200 {
                image::Rgb(if x % 2 == 0 {
                    [245, 85, 26]
                } else {
                    [26, 85, 245]
                })
            } else {
                image::Rgb([
                    ((x / 32) % 256) as u8,
                    ((y / 8) % 256) as u8,
                    ((x / 64 + y / 16) % 256) as u8,
                ])
            }
        });
        image.save(root.join("01-full-detail.png")).unwrap();
        drop(image);
        image::RgbImage::from_pixel(9000, 32, image::Rgb([245, 85, 26]))
            .save(root.join("02-over-texture-limit.png"))
            .unwrap();
        RgbaImage::from_pixel(300, 200, Rgba([245, 85, 26, 255]))
            .save(root.join("03-already-source.png"))
            .unwrap();
        println!("PROGRESSIVE_FIXTURE_FOLDER={}", root.display());
        println!(
            "PROGRESSIVE_FIXTURE_IMAGE={}",
            root.join("01-full-detail.png").display()
        );
    }

    #[test]
    fn changed_source_is_rejected_before_decoding() {
        let (path, request) = fixture();
        std::fs::write(&path, b"changed source").unwrap();
        assert!(decode_detail(&request, || false).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
