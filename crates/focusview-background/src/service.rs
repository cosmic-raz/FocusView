//! One command/one response. Native detector ownership and large masks stay here.
use crate::{Detector, Effect, Rendered, Result, Subject, check, export, render};
use focusview_analysis::Identity;
use focusview_matte::Stroke;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
};
pub enum Command {
    Detect {
        source: PathBuf,
        effect: Effect,
    },
    Preview {
        source: Identity,
        effect: Effect,
        strokes: Vec<Stroke>,
    },
    Export {
        source: Identity,
        effect: Effect,
        strokes: Vec<Stroke>,
        target: PathBuf,
    },
    Unload,
}
pub enum Output {
    Preview {
        source: Identity,
        image: Rendered,
        detected: bool,
    },
    Exported {
        source: Identity,
        target: PathBuf,
        size: [u32; 2],
    },
    Unloaded,
}
pub struct Event {
    pub id: u64,
    pub result: Result<Output>,
    pub fatal: bool,
}
struct Request {
    id: u64,
    command: Command,
}
pub struct Service {
    tx: Option<SyncSender<Request>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    busy: bool,
    active: u64,
    disconnected: bool,
}
trait Backend {
    fn detect(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<Subject>;
    fn unload(&mut self);
}
impl Backend for Detector {
    fn detect(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<Subject> {
        Detector::detect(self, source, cancel)
    }
    fn unload(&mut self) {
        Detector::unload(self)
    }
}
fn validate(command: &Command) -> Result<()> {
    let effect = match command {
        Command::Detect { source, effect } => {
            if !source.is_absolute() || source.as_os_str().len() > 32768 {
                return Err("Choose an absolute bounded image path.".into());
            }
            Some(effect)
        }
        Command::Preview {
            effect, strokes, ..
        }
        | Command::Export {
            effect, strokes, ..
        } => {
            focusview_matte::validate_strokes(strokes)?;
            Some(effect)
        }
        Command::Unload => None,
    };
    if effect.is_some_and(|e| matches!(e,Effect::Blur{sigma}if !sigma.is_finite())) {
        return Err("Blur needs a finite radius.".into());
    }
    Ok(())
}
fn run<B: Backend>(
    command: Command,
    backend: &mut B,
    subject: &mut Option<Subject>,
    cancel: &AtomicBool,
) -> Result<Output> {
    check(cancel)?;
    match command {
        Command::Unload => {
            *subject = None;
            backend.unload();
            Ok(Output::Unloaded)
        }
        Command::Detect { source, effect } => {
            let source = Identity::capture(&source)?;
            let detected = backend.detect(&source, cancel)?;
            let image = render(&detected, effect, &[], Some(1600), cancel)?;
            *subject = Some(detected);
            Ok(Output::Preview {
                source,
                image,
                detected: true,
            })
        }
        Command::Preview {
            source,
            effect,
            strokes,
        } => {
            let subject = subject
                .as_ref()
                .filter(|s| s.source == source)
                .ok_or("Detect this source before refining it")?;
            let image = render(subject, effect, &strokes, Some(1600), cancel)?;
            Ok(Output::Preview {
                source,
                image,
                detected: false,
            })
        }
        Command::Export {
            source,
            effect,
            strokes,
            target,
        } => {
            let subject = subject
                .as_ref()
                .filter(|s| s.source == source)
                .ok_or("Detect this source before exporting it")?;
            let size = export(subject, effect, &strokes, &target, cancel)?;
            Ok(Output::Exported {
                source,
                target,
                size,
            })
        }
    }
}
impl Service {
    /// Explicit activation only. Constructor starts no inference or filesystem work.
    pub fn start(models: PathBuf, runtime: PathBuf) -> Result<Self> {
        Self::start_with(move || Detector::new(models, runtime))
    }
    fn start_with<B: Backend + 'static, F: FnOnce() -> B + Send + 'static>(
        factory: F,
    ) -> Result<Self> {
        let (tx, commands) = mpsc::sync_channel::<Request>(1);
        let (events, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (c, s) = (cancel.clone(), stop.clone());
        let handle = thread::Builder::new()
            .name("focusview-subject".into())
            .spawn(move || {
                let mut backend = factory();
                let mut subject = None;
                while let Ok(request) = commands.recv() {
                    if s.load(Ordering::Acquire) {
                        break;
                    }
                    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(request.command, &mut backend, &mut subject, &c)
                    }));
                    let fatal = caught.is_err();
                    let result = caught.unwrap_or_else(|_| {
                        Err(
                            "Background worker panicked; resources released. Start it again."
                                .into(),
                        )
                    });
                    if events
                        .try_send(Event {
                            id: request.id,
                            result,
                            fatal,
                        })
                        .is_err()
                        || fatal
                    {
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
            handle: Some(handle),
            busy: false,
            active: 0,
            disconnected: false,
        })
    }
    pub fn submit(&mut self, id: u64, command: Command) -> Result<()> {
        if self.busy || self.stop.load(Ordering::Acquire) || self.is_finished() {
            return Err("Background worker is busy or stopping.".into());
        }
        validate(&command)?;
        self.cancel.store(false, Ordering::Release);
        self.tx
            .as_ref()
            .ok_or("Background worker stopped")?
            .try_send(Request { id, command })
            .map_err(|_| "Background worker is unavailable")?;
        self.active = id;
        self.busy = true;
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(event) => {
                self.busy = false;
                Some(event)
            }
            Err(TryRecvError::Disconnected)
                if !self.disconnected && !self.stop.load(Ordering::Acquire) =>
            {
                self.disconnected = true;
                self.busy = false;
                Some(Event {
                    id: self.active,
                    result: Err("Background worker stopped unexpectedly; start it again.".into()),
                    fatal: true,
                })
            }
            _ => None,
        }
    }
    pub fn is_busy(&self) -> bool {
        self.busy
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
            return Err("Background worker is still stopping.".into());
        }
        if let Some(handle) = self.handle.take() {
            handle.join().map_err(|_| "Background worker panicked")?;
        }
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fixture;
    use std::{
        sync::atomic::AtomicUsize,
        time::{Duration, Instant},
    };
    struct Fake {
        calls: Arc<AtomicUsize>,
        unloads: Arc<AtomicUsize>,
        dropped: Arc<AtomicUsize>,
        panic: bool,
        block: bool,
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl Backend for Fake {
        fn detect(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<Subject> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(!self.panic, "injected worker failure");
            if self.block {
                while !cancel.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(1));
                }
                return Err("Injected cancellable operation stopped".into());
            }
            Subject::from_mask(source.clone(), 2, 2, vec![0., 1., 0.5, 0.75], cancel)
        }
        fn unload(&mut self) {
            self.unloads.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn setup(
        panic: bool,
        block: bool,
    ) -> (
        Service,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
    ) {
        let (calls, unloads, dropped) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let (a, b, c) = (calls.clone(), unloads.clone(), dropped.clone());
        (
            Service::start_with(move || Fake {
                calls: a,
                unloads: b,
                dropped: c,
                panic,
                block,
            })
            .unwrap(),
            calls,
            unloads,
            dropped,
        )
    }
    fn event(service: &mut Service) -> Event {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(event) = service.poll() {
                return event;
            }
            assert!(Instant::now() < deadline, "worker reply deadline");
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn stop(service: &mut Service) {
        service.request_stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !service.is_finished() {
            assert!(Instant::now() < deadline, "worker shutdown deadline");
            thread::sleep(Duration::from_millis(1));
        }
        service.finish().unwrap();
    }
    #[test]
    fn serial_admission_source_identity_unload_and_resource_drop() {
        let fixture = Fixture::new();
        let (mut service, calls, unloads, dropped) = setup(false, false);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        service
            .submit(
                41,
                Command::Detect {
                    source: PathBuf::from(&fixture.subject.source.path),
                    effect: Effect::Remove,
                },
            )
            .unwrap();
        assert!(service.submit(42, Command::Unload).is_err());
        let reply = event(&mut service);
        assert_eq!(reply.id, 41);
        assert!(!reply.fatal);
        assert!(matches!(
            reply.result,
            Ok(Output::Preview { detected: true, .. })
        ));
        let mut stale = fixture.subject.source.clone();
        stale.bytes += 1;
        service
            .submit(
                43,
                Command::Preview {
                    source: stale,
                    effect: Effect::Remove,
                    strokes: vec![],
                },
            )
            .unwrap();
        assert!(event(&mut service).result.is_err());
        service
            .submit(
                44,
                Command::Preview {
                    source: fixture.subject.source.clone(),
                    effect: Effect::Remove,
                    strokes: vec![],
                },
            )
            .unwrap();
        assert!(matches!(
            event(&mut service).result,
            Ok(Output::Preview {
                detected: false,
                ..
            })
        ));
        service.submit(45, Command::Unload).unwrap();
        assert!(matches!(event(&mut service).result, Ok(Output::Unloaded)));
        assert_eq!(unloads.load(Ordering::SeqCst), 1);
        service
            .submit(
                46,
                Command::Preview {
                    source: fixture.subject.source.clone(),
                    effect: Effect::Remove,
                    strokes: vec![],
                },
            )
            .unwrap();
        assert!(event(&mut service).result.is_err());
        stop(&mut service);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn cancellation_and_active_shutdown_release_worker_without_publication() {
        let fixture = Fixture::new();
        let (mut service, calls, _, dropped) = setup(false, true);
        service
            .submit(
                7,
                Command::Detect {
                    source: PathBuf::from(&fixture.subject.source.path),
                    effect: Effect::Remove,
                },
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while calls.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        service.cancel();
        let reply = event(&mut service);
        assert_eq!(reply.id, 7);
        assert!(reply.result.is_err());
        assert!(!reply.fatal);
        service
            .submit(
                8,
                Command::Detect {
                    source: PathBuf::from(&fixture.subject.source.path),
                    effect: Effect::Remove,
                },
            )
            .unwrap();
        stop(&mut service);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read_dir(&fixture.root).unwrap().count(), 1);
    }
    #[test]
    fn panic_reports_fatal_and_oversized_requests_never_reach_detector() {
        let fixture = Fixture::new();
        let (mut service, calls, _, dropped) = setup(true, false);
        assert!(
            service
                .submit(
                    1,
                    Command::Preview {
                        source: fixture.subject.source.clone(),
                        effect: Effect::Remove,
                        strokes: vec![
                            Stroke {
                                mode: focusview_matte::Mode::Protect,
                                radius: 0.1,
                                points: vec![]
                            };
                            129
                        ]
                    }
                )
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        service
            .submit(
                2,
                Command::Detect {
                    source: PathBuf::from(&fixture.subject.source.path),
                    effect: Effect::Remove,
                },
            )
            .unwrap();
        let reply = event(&mut service);
        assert!(reply.fatal && reply.result.is_err());
        stop(&mut service);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }
}
