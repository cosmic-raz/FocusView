use crate::{
    Result, Store, UNIX_EPOCH_TICKS,
    source::{capture_expected, logical_path},
};
use focusview_analysis::Identity;
use focusview_semantic::{
    DIMENSION, MAX_QUERY_BYTES,
    index::{Entry, FileIdentity, Hit, MAX_ENTRIES, path_key},
    quantize,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};
pub trait Backend: Send + 'static {
    fn revision(&self) -> &str;
    fn verify(&mut self, cancel: &AtomicBool) -> Result<()>;
    fn image(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<[f32; DIMENSION]>;
    fn text(&mut self, query: &str, cancel: &AtomicBool) -> Result<[f32; DIMENSION]>;
    fn unload(&mut self);
}
pub enum Command {
    Index(Vec<FileIdentity>),
    /// Final fresh-catalog reconciliation; performs no model verification/inference.
    Reconcile(Vec<FileIdentity>),
    Search {
        query: String,
        eligible: Vec<FileIdentity>,
        maximum: usize,
    },
    Clear,
    Recover,
    Unload,
}
#[derive(Clone, Debug)]
pub struct Report {
    pub entries: usize,
    pub generation: u64,
    pub stored_bytes: u64,
    pub last_error: Option<String>,
    pub recovery_required: bool,
}
impl Report {
    fn read(store: &Store) -> Self {
        Self {
            entries: store.snapshot().entries().len(),
            generation: store.snapshot().generation(),
            stored_bytes: store.stored_bytes(),
            last_error: store.last_error().map(str::to_owned),
            recovery_required: store.recovery_required(),
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Progress {
    pub examined: usize,
    pub total: usize,
    pub added: usize,
    pub cached: usize,
    pub skipped: usize,
    pub checkpointed: usize,
}
#[derive(Default)]
struct Counters {
    examined: AtomicUsize,
    total: AtomicUsize,
    added: AtomicUsize,
    cached: AtomicUsize,
    skipped: AtomicUsize,
    checkpointed: AtomicUsize,
}
impl Counters {
    fn read(&self) -> Progress {
        Progress {
            examined: self.examined.load(Ordering::Acquire),
            total: self.total.load(Ordering::Acquire),
            added: self.added.load(Ordering::Acquire),
            cached: self.cached.load(Ordering::Acquire),
            skipped: self.skipped.load(Ordering::Acquire),
            checkpointed: self.checkpointed.load(Ordering::Acquire),
        }
    }
    fn clear(&self) {
        for field in [
            &self.examined,
            &self.total,
            &self.added,
            &self.cached,
            &self.skipped,
            &self.checkpointed,
        ] {
            field.store(0, Ordering::Release);
        }
    }
}
pub enum Outcome {
    Ready,
    Indexed { first_error: Option<String> },
    Reconciled,
    Found(Vec<Hit>),
    Cleared,
    Recovered(PathBuf),
    Unloaded,
    Cancelled,
    Failed(String),
}
pub struct Event {
    pub operation: u64,
    pub outcome: Outcome,
    pub report: Option<Report>,
    pub progress: Progress,
}
struct Request {
    operation: u64,
    command: Command,
}
pub struct Service {
    sender: Option<SyncSender<Request>>,
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    progress: Arc<Counters>,
    worker: Option<JoinHandle<()>>,
    next: u64,
    closing: bool,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Semantic operation cancelled; finished checkpoints preserved.".into())
    } else {
        Ok(())
    }
}
fn now_ticks() -> Result<i64> {
    let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    i64::try_from(nanos.div_euclid(100) + i128::from(UNIX_EPOCH_TICKS))
        .map_err(|_| "Semantic clock outside range".into())
}
fn frozen(files: Vec<FileIdentity>) -> Result<Vec<FileIdentity>> {
    if files.len() > MAX_ENTRIES {
        return Err("Select at most 250,000 semantic photos.".into());
    }
    let mut unique = BTreeMap::new();
    for file in files {
        if !Path::new(&file.path).is_absolute() || file.size < 0 {
            return Err("Semantic selections need absolute paths and nonnegative sizes.".into());
        }
        let file = FileIdentity::new(&logical_path(&file.path), file.size, file.modified_ticks)?;
        unique.insert(path_key(&file.path), file);
    }
    Ok(unique.into_values().collect())
}
fn index<B: Backend>(
    files: Vec<FileIdentity>,
    backend: &mut B,
    store: &mut Store,
    cancel: &AtomicBool,
    progress: &Counters,
) -> Result<Outcome> {
    check(cancel)?;
    let files = frozen(files)?;
    if files.is_empty() {
        return Err("Select saved photos before building the semantic index.".into());
    }
    backend.verify(cancel)?;
    check(cancel)?;
    store.apply(Vec::new(), &files, now_ticks()?, cancel)?;
    let mut pending = Vec::new();
    for file in &files {
        check(cancel)?;
        if store
            .snapshot()
            .find_current(&file.path, file.size, file.modified_ticks)?
            .is_some()
        {
            progress.cached.fetch_add(1, Ordering::Release);
        } else {
            pending.push(file);
        }
    }
    progress.total.store(pending.len(), Ordering::Release);
    let interval = pending.len().div_ceil(20).clamp(50, 5000);
    let mut checkpoint = Vec::with_capacity(interval);
    let mut first_error = None;
    for (i, file) in pending.iter().enumerate() {
        check(cancel)?;
        let result = (|| {
            let source = capture_expected(file)?;
            let values = backend.image(&source, cancel)?;
            check(cancel)?;
            if !source.current() {
                return Err("Source changed while encoding; skipped.".into());
            }
            Entry::new(
                &file.path,
                file.size,
                file.modified_ticks,
                &quantize(&values)?,
            )
        })();
        match result {
            Ok(entry) => {
                checkpoint.push(entry);
                progress.added.fetch_add(1, Ordering::Release);
            }
            Err(error) => {
                check(cancel)?;
                progress.skipped.fetch_add(1, Ordering::Release);
                if first_error.is_none() {
                    first_error = Some(error.chars().take(512).collect::<String>());
                }
            }
        }
        if checkpoint.len() >= interval || i + 1 == pending.len() {
            let count = checkpoint.len();
            store.checkpoint(std::mem::take(&mut checkpoint), now_ticks()?, cancel)?;
            progress.checkpointed.fetch_add(count, Ordering::Release);
        }
        progress.examined.store(i + 1, Ordering::Release);
    }
    check(cancel)?;
    store.apply(Vec::new(), &files, now_ticks()?, cancel)?;
    Ok(Outcome::Indexed { first_error })
}
fn run<B: Backend>(
    command: Command,
    backend: &mut B,
    store: &mut Store,
    cancel: &AtomicBool,
    progress: &Counters,
) -> Result<Outcome> {
    check(cancel)?;
    if store.recovery_required() && !matches!(command, Command::Recover | Command::Unload) {
        return Err(
            "Preserve the oversized index using explicit recovery before rebuilding or searching."
                .into(),
        );
    }
    match command {
        Command::Index(files) => index(files, backend, store, cancel, progress),
        Command::Reconcile(files) => {
            let files = frozen(files)?;
            store.apply(Vec::new(), &files, now_ticks()?, cancel)?;
            Ok(Outcome::Reconciled)
        }
        Command::Search {
            query,
            eligible,
            maximum,
        } => {
            if query.trim().is_empty() || query.len() > MAX_QUERY_BYTES {
                return Err("Enter a description of 1–4096 UTF-8 bytes.".into());
            }
            if maximum == 0 || maximum > 500 {
                return Err("Semantic UI searches return 1–500 results.".into());
            }
            if store.snapshot().entries().is_empty() {
                return Err("Build the local semantic index before searching by meaning.".into());
            }
            let eligible = frozen(eligible)?;
            backend.verify(cancel)?;
            let query = backend.text(&query, cancel)?;
            check(cancel)?;
            let mut paths = BTreeSet::new();
            for file in eligible {
                check(cancel)?;
                if store
                    .snapshot()
                    .find_current(&file.path, file.size, file.modified_ticks)?
                    .is_some()
                {
                    paths.insert(path_key(&file.path));
                }
            }
            Ok(Outcome::Found(store.snapshot().search(
                &query,
                Some(&paths),
                maximum,
                cancel,
            )?))
        }
        Command::Clear => {
            store.clear(cancel)?;
            Ok(Outcome::Cleared)
        }
        Command::Recover => store.recover(cancel).map(Outcome::Recovered),
        Command::Unload => {
            backend.unload();
            Ok(Outcome::Unloaded)
        }
    }
}
impl Service {
    /// Explicit activation only. Host construction must remain separate/lazy.
    pub fn start<B: Backend>(path: PathBuf, mut backend: B) -> Result<Self> {
        let revision = backend.revision().to_owned();
        let (sender, requests) = mpsc::sync_channel::<Request>(1);
        let (results, events) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(true));
        let progress = Arc::new(Counters::default());
        let (signal, counters) = (Arc::clone(&cancel), Arc::clone(&progress));
        let worker = thread::Builder::new()
            .name("focusview-semantic-index".into())
            .spawn(move || {
                let mut store = match Store::open(path, &revision, &signal) {
                    Ok(store) => store,
                    Err(error) => {
                        let _ = results.send(Event {
                            operation: 0,
                            outcome: Outcome::Failed(error),
                            report: None,
                            progress: counters.read(),
                        });
                        backend.unload();
                        return;
                    }
                };
                let _ = results.send(Event {
                    operation: 0,
                    outcome: Outcome::Ready,
                    report: Some(Report::read(&store)),
                    progress: counters.read(),
                });
                while let Ok(request) = requests.recv() {
                    let outcome = match run(
                        request.command,
                        &mut backend,
                        &mut store,
                        &signal,
                        &counters,
                    ) {
                        Ok(value) => value,
                        Err(error) => {
                            if signal.load(Ordering::Acquire) {
                                Outcome::Cancelled
                            } else {
                                Outcome::Failed(error)
                            }
                        }
                    };
                    let _ = results.send(Event {
                        operation: request.operation,
                        outcome,
                        report: Some(Report::read(&store)),
                        progress: counters.read(),
                    });
                }
                backend.unload();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            sender: Some(sender),
            events,
            cancel,
            busy,
            progress,
            worker: Some(worker),
            next: 1,
            closing: false,
        })
    }
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }
    pub fn progress(&self) -> Progress {
        self.progress.read()
    }
    pub fn submit(&mut self, command: Command) -> Result<u64> {
        if self.closing || self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err("Semantic service is closed; deactivate and reopen.".into());
        }
        let following = self
            .next
            .checked_add(1)
            .ok_or("Semantic operation sequence exhausted")?;
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("A semantic operation is already active.".into());
        }
        self.cancel.store(false, Ordering::Release);
        self.progress.clear();
        let operation = self.next;
        self.next = following;
        if self
            .sender
            .as_ref()
            .unwrap()
            .try_send(Request { operation, command })
            .is_err()
        {
            self.busy.store(false, Ordering::Release);
            return Err("Semantic worker is unavailable.".into());
        }
        Ok(operation)
    }
    pub fn poll(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => {
                self.busy.store(false, Ordering::Release);
                Some(event)
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                if self.worker.as_ref().is_some_and(JoinHandle::is_finished) && !self.closing {
                    let failed = self.worker.take().unwrap().join().is_err();
                    self.sender.take();
                    self.busy.store(false, Ordering::Release);
                    if failed {
                        return Some(Event{operation:self.next.saturating_sub(1),outcome:Outcome::Failed("Semantic worker stopped unexpectedly; finished checkpoints preserved. Deactivate and reopen.".into()),report:None,progress:self.progress()});
                    }
                }
                None
            }
        }
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn begin_close(&mut self) {
        self.closing = true;
        self.cancel();
        self.sender.take();
    }
    pub fn finish_close(&mut self) -> bool {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
        self.worker.is_none()
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.begin_close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
