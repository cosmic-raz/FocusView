use crate::{Entry, Hit, Identity, Limits, Result, Snapshot, Store};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};
/// Constructed and called on the analysis worker. Native handles never cross UI threads.
pub trait Backend {
    fn recognize(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<String>;
    fn recognize_bitmap(
        &mut self,
        _source: &Identity,
        _bitmap: &dyn crate::Bitmap,
        _cancel: &AtomicBool,
    ) -> Result<String> {
        Err("Loaded-image OCR is unavailable in this backend.".into())
    }
    fn hash_revision(&self) -> Option<u32> {
        None
    }
    fn average_hash(&mut self, _source: &Identity, _cancel: &AtomicBool) -> Result<u64> {
        Err("Image similarity preprocessing is unavailable in this backend.".into())
    }
}
pub enum Command {
    Recognize(Vec<PathBuf>),
    RecognizeCurrent {
        source: PathBuf,
        bitmap: Arc<dyn crate::Bitmap>,
    },
    Search(String),
    Similar {
        source: PathBuf,
        candidates: Vec<PathBuf>,
    },
    Clear,
}
#[derive(Debug)]
pub enum Event {
    Ready {
        generation: u64,
        entries: usize,
        message: String,
        text: Option<String>,
        text_source: Option<PathBuf>,
        hits: Vec<Hit>,
    },
    Error {
        message: String,
        fatal: bool,
    },
}
pub struct Service {
    tx: Option<SyncSender<Command>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    busy: bool,
    handle: Option<JoinHandle<()>>,
}
impl Service {
    pub fn start<B, F>(path: PathBuf, limits: Limits, factory: F) -> Result<Self>
    where
        B: Backend + 'static,
        F: FnOnce() -> Result<B> + Send + 'static,
    {
        let (tx, commands) = mpsc::sync_channel(1);
        let (events, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (c, s, p) = (cancel.clone(), stop.clone(), progress.clone());
        let handle = thread::Builder::new()
            .name("focusview-analysis".into())
            .spawn(move || {
                let setup = Store::open(path, limits)
                    .and_then(|(store, snapshot)| Ok((store, snapshot, factory()?)));
                let (mut store, mut snapshot, mut backend) = match setup {
                    Ok(v) => v,
                    Err(message) => {
                        let _ = events.try_send(Event::Error {
                            message,
                            fatal: true,
                        });
                        return;
                    }
                };
                let _ = events.try_send(ready(
                    &snapshot,
                    "Local analysis enabled; no images analyzed.".into(),
                    None,
                    Vec::new(),
                ));
                while let Ok(command) = commands.recv() {
                    if s.load(Ordering::Acquire) {
                        break;
                    }
                    p.store(0, Ordering::Relaxed);
                    let outcome = run(
                        command,
                        &mut backend,
                        &mut store,
                        &mut snapshot,
                        limits,
                        &c,
                        &p,
                    )
                    .unwrap_or_else(|message| Event::Error {
                        message,
                        fatal: false,
                    });
                    if events.try_send(outcome).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx: Some(tx),
            rx,
            cancel,
            stop,
            progress,
            busy: true,
            handle: Some(handle),
        })
    }
    pub fn submit(&mut self, command: Command) -> Result<()> {
        if self.busy || self.stop.load(Ordering::Acquire) {
            return Err("Local analysis is busy or stopping.".into());
        }
        self.cancel.store(false, Ordering::Release);
        self.tx
            .as_ref()
            .ok_or("Local analysis stopped")?
            .try_send(command)
            .map_err(|_| "Local analysis worker is unavailable")?;
        self.busy = true;
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(e) => {
                self.busy = false;
                Some(e)
            }
            Err(_) => None,
        }
    }
    pub fn is_busy(&self) -> bool {
        self.busy
    }
    pub fn progress(&self) -> usize {
        self.progress.load(Ordering::Relaxed)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn request_stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.cancel();
        self.tx.take();
    }
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn finish(&mut self) -> Result<()> {
        if !self.is_finished() {
            return Err("Local analysis is still stopping.".into());
        }
        if let Some(handle) = self.handle.take() {
            handle
                .join()
                .map_err(|_| "Local analysis worker panicked")?;
        }
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.request_stop();
    }
}
pub(crate) fn ready(
    snapshot: &Snapshot,
    message: String,
    text: Option<String>,
    hits: Vec<Hit>,
) -> Event {
    Event::Ready {
        generation: snapshot.generation,
        entries: snapshot.entries.len(),
        message,
        text,
        text_source: None,
        hits,
    }
}
pub(crate) fn cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Cancelled; analysis cache unchanged.".into())
    } else {
        Ok(())
    }
}
fn run<B: Backend>(
    command: Command,
    backend: &mut B,
    store: &mut Store,
    snapshot: &mut Snapshot,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Event> {
    cancelled(cancel)?;
    match command {
        Command::RecognizeCurrent { source, bitmap } => crate::bitmap::run(
            source,
            bitmap.as_ref(),
            backend,
            store,
            snapshot,
            limits,
            (cancel, progress),
        ),
        Command::Similar { source, candidates } => crate::similarity::run(
            source,
            candidates,
            backend,
            store,
            snapshot,
            limits,
            (cancel, progress),
        ),
        Command::Clear => {
            store.clear(cancel)?;
            *snapshot = Snapshot::default();
            Ok(ready(
                snapshot,
                "Local OCR text and visual hashes cleared.".into(),
                Some(String::new()),
                Vec::new(),
            ))
        }
        Command::Search(query) => {
            let query = query.trim().to_lowercase();
            if query.len() > 1024 {
                return Err("Text search is limited to 1024 bytes.".into());
            }
            let mut hits = Vec::new();
            if !query.is_empty() {
                for (i, entry) in snapshot.entries.values().enumerate() {
                    cancelled(cancel)?;
                    progress.store(i + 1, Ordering::Relaxed);
                    if let Some(text) = &entry.ocr
                        && text.to_lowercase().contains(&query)
                        && entry.source.current()
                    {
                        hits.push(Hit {
                            path: PathBuf::from(&entry.source.path),
                            excerpt: text.chars().take(180).collect(),
                            distance: None,
                        });
                        if hits.len() == 50 {
                            break;
                        }
                    }
                }
            }
            Ok(ready(
                snapshot,
                format!("{} current OCR matches (up to 50).", hits.len()),
                None,
                hits,
            ))
        }
        Command::Recognize(paths) => {
            if paths.is_empty() || paths.len() > 1000 {
                return Err("Run OCR on 1â€“1000 images per batch.".into());
            }
            let single = paths.len() == 1;
            let mut text = None;
            let mut text_source = None;
            let mut updates = Vec::new();
            let mut reused = 0;
            let mut skipped = 0;
            let mut first_error = None;
            for (i, path) in paths.iter().enumerate() {
                cancelled(cancel)?;
                let result = (|| {
                    let identity = Identity::capture(path)?;
                    if single {
                        text_source = Some(PathBuf::from(&identity.path));
                    }
                    if let Some(cached) = snapshot.current(&identity)
                        && let Some(cached_text) = &cached.ocr
                    {
                        reused += 1;
                        return Ok(cached_text.clone());
                    }
                    let recognized = backend.recognize(&identity, cancel)?.trim().to_owned();
                    cancelled(cancel)?;
                    if recognized.len() > 64 * 1024 {
                        return Err("Recognized text exceeds 64 KiB per image.".into());
                    }
                    if !identity.current() {
                        return Err("Source changed during OCR; result discarded.".into());
                    }
                    let hash = snapshot
                        .current(&identity)
                        .and_then(|entry| entry.average_hash);
                    let hash_revision = snapshot
                        .current(&identity)
                        .map_or(0, |entry| entry.hash_revision);
                    updates.push(Entry {
                        source: identity,
                        ocr: Some(recognized.clone()),
                        average_hash: hash,
                        hash_revision,
                    });
                    Ok(recognized)
                })();
                cancelled(cancel)?;
                match result {
                    Ok(value) => {
                        if single {
                            text = Some(value);
                        }
                    }
                    Err(message) => {
                        skipped += 1;
                        if first_error.is_none() {
                            first_error = Some(message);
                        }
                    }
                }
                progress.store(i + 1, Ordering::Relaxed);
            }
            if single && skipped > 0 {
                return Err(first_error.unwrap_or_else(|| "Image OCR failed".into()));
            }
            let count = updates.len();
            if !updates.is_empty() {
                let next = snapshot.updated(updates, limits)?;
                cancelled(cancel)?;
                store.commit(&next, cancel)?;
                *snapshot = next;
            }
            let detail =
                first_error.map_or(String::new(), |e| format!(" First skipped image: {e}"));
            let mut event = ready(
                snapshot,
                format!(
                    "OCR: {count} scanned, {reused} cached, {skipped} skipped. No image bytes left this PC.{detail}"
                ),
                text,
                Vec::new(),
            );
            if let Event::Ready {
                text_source: result_source,
                ..
            } = &mut event
            {
                *result_source = text_source;
            }
            Ok(event)
        }
    }
}
