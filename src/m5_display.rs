//! Lazy window-bound DXGI SDR tone-map policy. No display settings are changed.
//! Factory/COM ownership stays on one bounded background probe worker.
use std::{
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Dxgi::{
                Common::{
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
                },
                *,
            },
            Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow},
        },
    },
    core::Interface,
};

const SDR_REFERENCE_NITS: f32 = 80.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub monitor: usize,
    pub adapter: (u32, i32),
    pub name: String,
    pub color_space: i32,
    pub bits: u32,
    pub peak_bits: u32,
    pub min_bits: u32,
    pub full_frame_bits: u32,
    pub primaries_bits: [u32; 8],
}
impl Facts {
    fn sdr_peak(&self) -> Result<f32, String> {
        if ![8, 10, 12, 16].contains(&self.bits) {
            return Err("Display channel depth is missing or unsupported".into());
        }
        if self.color_space == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020.0 {
            return Ok(SDR_REFERENCE_NITS);
        }
        if self.color_space != DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709.0 {
            return Err(format!(
                "Display color space {} requires unaccepted advanced-color presentation",
                self.color_space
            ));
        }
        let peak = f32::from_bits(self.peak_bits);
        if !peak.is_finite() || !(1.0..=10000.0).contains(&peak) {
            return Err("Display peak luminance is missing or invalid".into());
        }
        Ok(peak)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Observation {
    Reference80,
    Pending,
    Unavailable(String),
    Output(Facts),
}
#[derive(Clone, Debug)]
struct Binding {
    generation: u64,
    observation: Observation,
}
impl Binding {
    fn accept(&mut self, observation: Observation) -> bool {
        if self.observation == observation {
            return false;
        }
        self.generation = self.generation.wrapping_add(1).max(1);
        self.observation = observation;
        true
    }
    fn target(&self) -> Result<Option<Target>, String> {
        let (nits, description) = match &self.observation {
            Observation::Pending => return Ok(None),
            Observation::Unavailable(error) => {
                return Err(format!("HDR display binding unavailable: {error}"));
            }
            Observation::Reference80 => (
                80.0,
                "explicit 80-nit reference (standalone acceptance)".into(),
            ),
            Observation::Output(facts) => {
                let nits = facts.sdr_peak()?;
                let mode = if facts.color_space == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020.0 {
                    "Windows HDR active (80-nit SDR reference)"
                } else {
                    "display-bound SDR"
                };
                (
                    nits,
                    format!(
                        "{mode} / {} / {} bpc / peak {nits:.4} nits",
                        facts.name, facts.bits
                    ),
                )
            }
        };
        Ok(Some(Target {
            generation: self.generation,
            nits,
            description,
        }))
    }
}
pub struct Target {
    pub generation: u64,
    pub nits: f32,
    pub description: String,
}
static BINDING: LazyLock<Mutex<Binding>> = LazyLock::new(|| {
    Mutex::new(Binding {
        generation: 1,
        // Library/manual helpers have no viewer HWND and retain their explicit
        // reference graph. Every real Viewer replaces this before opening media.
        observation: Observation::Reference80,
    })
});
static GENERATION: AtomicU64 = AtomicU64::new(1);
static NEEDED: AtomicBool = AtomicBool::new(false);
static WAITERS: AtomicUsize = AtomicUsize::new(0);
static REPAINT: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);
static THREADS: AtomicUsize = AtomicUsize::new(0);
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}
pub fn active_threads() -> usize {
    THREADS.load(Ordering::Acquire)
}
#[cfg(test)]
pub(crate) fn acceptance_target(nits: Option<f32>) {
    publish(match nits {
        Some(nits) => Observation::Output(Facts {
            monitor: 17,
            adapter: (2, 0),
            name: "synthetic acceptance display".into(),
            color_space: 0,
            bits: 8,
            peak_bits: nits.to_bits(),
            min_bits: 0,
            full_frame_bits: nits.to_bits(),
            primaries_bits: [0; 8],
        }),
        None => Observation::Unavailable("synthetic disconnect".into()),
    });
}
fn publish(observation: Observation) -> bool {
    let mut binding = BINDING.lock().unwrap_or_else(|e| e.into_inner());
    let changed = binding.accept(observation);
    GENERATION.store(binding.generation, Ordering::Release);
    if changed {
        tracing::info!(generation = binding.generation, binding = ?binding.observation, "HDR display binding changed");
    }
    changed
}
pub fn target(mut cancel: impl FnMut() -> bool) -> Result<Option<Target>, String> {
    struct WaiterGuard;
    impl Drop for WaiterGuard {
        fn drop(&mut self) {
            WAITERS.fetch_sub(1, Ordering::AcqRel);
        }
    }
    WAITERS.fetch_add(1, Ordering::AcqRel);
    let _waiter = WaiterGuard;
    if !NEEDED.swap(true, Ordering::AcqRel)
        && let Some(ctx) = REPAINT.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
    {
        ctx.request_repaint();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if cancel() {
            return Ok(None);
        }
        let target = BINDING.lock().unwrap_or_else(|e| e.into_inner()).target()?;
        if target.is_some() {
            return Ok(target);
        }
        if Instant::now() >= deadline {
            return Err("Display capability query timed out".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
pub fn description() -> String {
    let binding = BINDING.lock().unwrap_or_else(|e| e.into_inner());
    match binding.target() {
        Ok(Some(target)) => format!(
            "{} / generation {} · SDR output, not monitor calibration",
            target.description, target.generation
        ),
        Ok(None) if !NEEDED.load(Ordering::Acquire) => {
            "HDR display target is checked when needed".into()
        }
        Ok(None) => "Checking HDR display target…".into(),
        Err(error) => error,
    }
}
pub fn window_handle(cc: &eframe::CreationContext<'_>) -> Option<usize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as usize),
        _ => None,
    }
}

fn query(factory: &mut Option<IDXGIFactory1>, hwnd: usize) -> Result<Facts, String> {
    // SAFETY: borrowed scalar HWND is only used for read-only monitor lookup.
    // The probe never changes focus, bounds, display settings or input state.
    unsafe {
        let monitor = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONULL);
        if monitor.0.is_null() {
            return Err("Viewer has no current monitor".into());
        }
        if factory.as_ref().is_none_or(|f| !f.IsCurrent().as_bool()) {
            *factory = Some(CreateDXGIFactory1::<IDXGIFactory1>().map_err(|e| e.to_string())?);
        }
        let factory = factory.as_ref().ok_or("DXGI factory unavailable")?;
        for a in 0..16 {
            let adapter = match factory.EnumAdapters1(a) {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(error.to_string()),
            };
            for o in 0..16 {
                let output = match adapter.EnumOutputs(o) {
                    Ok(output) => output,
                    Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(error) => return Err(error.to_string()),
                };
                let base = output.GetDesc().map_err(|e| e.to_string())?;
                if base.Monitor != monitor || !base.AttachedToDesktop.as_bool() {
                    continue;
                }
                let desc = output
                    .cast::<IDXGIOutput6>()
                    .and_then(|o| o.GetDesc1())
                    .map_err(|e| e.to_string())?;
                if desc.Monitor != monitor || !desc.AttachedToDesktop.as_bool() {
                    return Err("Display binding changed during capability query".into());
                }
                let id = adapter.GetDesc1().map_err(|e| e.to_string())?.AdapterLuid;
                let count = desc
                    .DeviceName
                    .iter()
                    .position(|v| *v == 0)
                    .unwrap_or(desc.DeviceName.len());
                return Ok(Facts {
                    monitor: monitor.0 as usize,
                    adapter: (id.LowPart, id.HighPart),
                    name: String::from_utf16_lossy(&desc.DeviceName[..count]),
                    color_space: desc.ColorSpace.0,
                    bits: desc.BitsPerColor,
                    peak_bits: desc.MaxLuminance.to_bits(),
                    min_bits: desc.MinLuminance.to_bits(),
                    full_frame_bits: desc.MaxFullFrameLuminance.to_bits(),
                    primaries_bits: [
                        desc.RedPrimary[0],
                        desc.RedPrimary[1],
                        desc.GreenPrimary[0],
                        desc.GreenPrimary[1],
                        desc.BluePrimary[0],
                        desc.BluePrimary[1],
                        desc.WhitePoint[0],
                        desc.WhitePoint[1],
                    ]
                    .map(f32::to_bits),
                });
            }
        }
    }
    Err("Current monitor has no matched attached DXGI output".into())
}
struct ThreadSlot;
impl Drop for ThreadSlot {
    fn drop(&mut self) {
        THREADS.fetch_sub(1, Ordering::AcqRel);
    }
}
struct Worker {
    send: Option<SyncSender<usize>>,
    results: Receiver<Observation>,
    join: Option<JoinHandle<()>>,
}
impl Worker {
    fn new(ctx: eframe::egui::Context) -> Result<Self, String> {
        let (send, jobs) = mpsc::sync_channel(1);
        let (result, results) = mpsc::sync_channel(1);
        THREADS.fetch_add(1, Ordering::AcqRel);
        let slot = ThreadSlot;
        let join = std::thread::Builder::new()
            .name("focusview-display-probe".into())
            .spawn(move || {
                let _slot = slot;
                tracing::info!("HDR display probe worker started");
                let apartment = crate::windows_imaging::Apartment::enter();
                let mut factory = None;
                while let Ok(hwnd) = jobs.recv() {
                    let observation = match &apartment {
                        Ok(_) => query(&mut factory, hwnd)
                            .map(Observation::Output)
                            .unwrap_or_else(Observation::Unavailable),
                        Err(error) => Observation::Unavailable(error.clone()),
                    };
                    if result.send(observation).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                tracing::info!("HDR display probe worker exited");
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            send: Some(send),
            results,
            join: Some(join),
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.send.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
pub struct Monitor {
    hwnd: Option<usize>,
    worker: Option<Worker>,
    due: Instant,
    busy: bool,
    stopped: bool,
    last_monitor: Option<usize>,
    requested_monitor: Option<usize>,
}
impl Monitor {
    pub fn new(hwnd: Option<usize>, ctx: &eframe::egui::Context) -> Self {
        *REPAINT.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
        NEEDED.store(false, Ordering::Release);
        publish(if hwnd.is_some() {
            Observation::Pending
        } else {
            Observation::Unavailable("Viewer window handle unavailable".into())
        });
        Self {
            hwnd,
            worker: None,
            due: Instant::now(),
            busy: false,
            stopped: false,
            last_monitor: None,
            requested_monitor: None,
        }
    }
    pub fn stop(&mut self) {
        self.stopped = true;
        NEEDED.store(false, Ordering::Release);
        self.worker = None;
    }
    /// Publication occurs on the UI thread before result polling/invalidation.
    /// Ordinary SDR-only startup creates no probe thread, DXGI factory or device,
    /// and polling pauses when no HDR image or pending HDR decode is active.
    pub fn poll(&mut self, ctx: &eframe::egui::Context, hdr_active: bool) -> bool {
        if self.stopped {
            return false;
        }
        let waiters = WAITERS.load(Ordering::Acquire) > 0;
        if !hdr_active && !waiters && !self.busy {
            NEEDED.store(false, Ordering::Release);
            return false;
        }
        if !hdr_active && !NEEDED.load(Ordering::Acquire) {
            return false;
        }
        let mut changed = false;
        // Cheap read-only identity check; invalidate immediately on monitor
        // crossing instead of retaining old-display HDR during the poll delay.
        let monitor = self.hwnd.map(|hwnd| unsafe {
            MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONULL).0 as usize
        });
        if monitor != self.last_monitor {
            self.last_monitor = monitor;
            self.due = Instant::now();
            changed |= publish(Observation::Pending);
        }
        if let Some(worker) = &self.worker {
            match worker.results.try_recv() {
                Ok(result) => {
                    self.busy = false;
                    if self.requested_monitor == monitor {
                        changed |= publish(result);
                        self.due = Instant::now() + Duration::from_secs(1);
                    } else {
                        self.due = Instant::now();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.busy = false;
                    self.worker = None;
                    changed |= publish(Observation::Unavailable(
                        "Display probe worker disconnected".into(),
                    ));
                    self.due = Instant::now() + Duration::from_secs(1);
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !hdr_active && WAITERS.load(Ordering::Acquire) == 0 && !self.busy {
            NEEDED.store(false, Ordering::Release);
            return changed;
        }
        if !self.busy
            && Instant::now() >= self.due
            && let Some(hwnd) = self.hwnd
        {
            if self.worker.is_none() {
                match Worker::new(ctx.clone()) {
                    Ok(worker) => self.worker = Some(worker),
                    Err(error) => {
                        self.stopped = true;
                        return publish(Observation::Unavailable(error));
                    }
                }
            }
            if let Some(worker) = &self.worker
                && worker
                    .send
                    .as_ref()
                    .is_some_and(|send| send.try_send(hwnd).is_ok())
            {
                self.busy = true;
                self.requested_monitor = monitor;
            }
        }
        if hdr_active || self.busy || WAITERS.load(Ordering::Acquire) > 0 {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn facts() -> Facts {
        Facts {
            monitor: 17,
            adapter: (2, 0),
            name: "disposable display".into(),
            color_space: 0,
            bits: 8,
            peak_bits: 360.6536f32.to_bits(),
            min_bits: 0,
            full_frame_bits: 314f32.to_bits(),
            primaries_bits: [0; 8],
        }
    }
    #[test]
    fn only_verified_sdr_and_valid_observed_peak_form_a_target() {
        let mut facts = facts();
        assert_eq!(facts.sdr_peak().unwrap(), 360.6536);
        for value in [0.0, f32::NAN, f32::INFINITY, -1.0, 10001.0] {
            facts.peak_bits = value.to_bits();
            assert!(facts.sdr_peak().is_err());
        }
        facts.peak_bits = 400f32.to_bits();
        facts.color_space = DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020.0;
        assert_eq!(facts.sdr_peak().unwrap(), SDR_REFERENCE_NITS);
        facts.color_space = 99;
        assert!(facts.sdr_peak().is_err());
    }
    #[test]
    fn identical_observation_is_stable_and_every_binding_change_invalidates() {
        let mut binding = Binding {
            generation: 8,
            observation: Observation::Pending,
        };
        assert!(binding.target().unwrap().is_none());
        assert!(binding.accept(Observation::Output(facts())));
        assert_eq!(binding.target().unwrap().unwrap().generation, 9);
        assert!(!binding.accept(Observation::Output(facts())));
        let mut changed = facts();
        changed.monitor = 18;
        assert!(binding.accept(Observation::Output(changed.clone())));
        changed.peak_bits = 200f32.to_bits();
        assert!(binding.accept(Observation::Output(changed)));
        assert_eq!(binding.target().unwrap().unwrap().nits, 200.0);
        assert!(binding.accept(Observation::Unavailable("disconnected".into())));
        assert!(binding.target().is_err());
        assert!(!binding.accept(Observation::Unavailable("disconnected".into())));
        assert!(binding.accept(Observation::Output(facts())));
        assert_eq!(binding.generation, 13);
    }

    #[test]
    #[ignore = "manual read-only real viewer HWND display probe/resource/shutdown acceptance; FOCUSVIEW_HDR_ACCEPTANCE_HWND required"]
    fn record_window_bound_display_snapshot_and_probe_lifecycle() {
        let hwnd: usize = std::env::var("FOCUSVIEW_HDR_ACCEPTANCE_HWND")
            .expect("Pass the observed HWND of the owned acceptance viewer")
            .parse()
            .unwrap();
        assert_ne!(hwnd, 0);
        let worker = Worker::new(eframe::egui::Context::default()).unwrap();
        let mut baseline = None;
        let mut last = None;
        for n in 0..64 {
            worker.send.as_ref().unwrap().send(hwnd).unwrap();
            let observed = worker
                .results
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            let Observation::Output(facts) = observed else {
                panic!("Actual display probe failed: {observed:?}");
            };
            assert!(
                facts.sdr_peak().is_ok(),
                "attached output is outside this SDR acceptance: {facts:?}"
            );
            if let Some(previous) = &last {
                assert_eq!(
                    previous, &facts,
                    "physical display facts changed during acceptance"
                );
            }
            last = Some(facts);
            if n == 7 {
                baseline = Some(crate::m5_acceptance::resources());
            }
        }
        let end = crate::m5_acceptance::resources();
        let baseline = baseline.unwrap();
        assert!(
            end.1 <= baseline.1 + 8,
            "probe handle growth: {baseline:?}→{end:?}"
        );
        assert!(
            end.0 <= baseline.0 + 64 * 1024 * 1024,
            "probe private-byte growth: {baseline:?}→{end:?}"
        );
        let facts = last.unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts/m5-display-hdr-20261024");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("observed-peak.txt"),
            facts.sdr_peak().unwrap().to_string(),
        )
        .unwrap();
        let text = format!(
            "{facts:?}\n64 read-only window-bound probes; handles {}→{}; private bytes {}→{}\n",
            baseline.1, end.1, baseline.0, end.0
        );
        std::fs::write(root.join("probe-acceptance.txt"), &text).unwrap();
        drop(worker);
        let deadline = Instant::now() + Duration::from_secs(5);
        while active_threads() != 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("DISPLAY_PROBE_ACCEPTED={text}; owned MTA/factory exited");
    }

    #[test]
    #[ignore = "manual independent C# reference/real HDR graph/cache/cancellation acceptance; references required, run alone"]
    fn display_bound_hdr_fidelity_cache_cancellation_and_resources() {
        use sha2::{Digest, Sha256};
        use std::path::Path;
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = repo.join("artifacts/m5-hdr-20261023");
        let root = repo.join("artifacts/m5-display-hdr-20261024");
        let observed: f32 = std::fs::read_to_string(root.join("observed-peak.txt"))
            .expect("Run the owned-window display probe first")
            .parse()
            .unwrap();
        let mut report = String::new();
        let original = Sha256::digest(std::fs::read(source.join("01-pq-ramp.png")).unwrap());
        for (name, nits) in [
            ("reference80", 80.0),
            ("synthetic200", 200.0),
            ("observed", observed),
        ] {
            acceptance_target(Some(nits));
            for (file, reference) in [("01-pq-ramp.png", "ramp"), ("03-pq-alpha.png", "alpha")] {
                let path = source.join(file);
                let pixels =
                    crate::windows_imaging::decode_full(&path, 8192, 100_000_000, || false)
                        .unwrap()
                        .unwrap();
                assert_eq!(crate::m5_hdr::observed_output_nits(), nits);
                let expected =
                    std::fs::read(root.join(name).join(format!("csharp-{reference}.rgba")))
                        .expect("Independent C# reference missing; no fidelity acceptance");
                assert_eq!(pixels.rgba.len(), expected.len());
                let error = pixels
                    .rgba
                    .iter()
                    .zip(&expected)
                    .map(|(a, b)| (i16::from(*a) - i16::from(*b)).abs())
                    .max()
                    .unwrap();
                assert_eq!(error, 0, "{name}/{reference} independent graph error");
                std::fs::write(
                    root.join(format!("rust-{name}-{reference}.rgba")),
                    &pixels.rgba,
                )
                .unwrap();
                report.push_str(&format!(
                    "{name}/{reference}: output {nits} nits, full C# RGBA max error {error}\n"
                ));
            }
        }
        let ctx = eframe::egui::Context::default();
        let (send, receive, latest, control) = crate::decoder::start_worker(ctx);
        let path = source.join("01-pq-ramp.png");
        let run = |generation: u64, nits: f32, invalidate: bool| {
            acceptance_target(Some(nits));
            if invalidate {
                control.invalidate_display();
            }
            latest[0].store(generation, Ordering::Release);
            send.send(crate::decoder::DecodeRequest {
                pane: crate::model::Pane::Primary,
                generation,
                path: path.clone(),
            })
            .unwrap();
            let result = receive.recv_timeout(Duration::from_secs(20)).unwrap();
            assert_eq!(result.generation, generation);
            let pixels = result.frame.unwrap();
            (result.cache_hit, pixels)
        };
        let (cold, a) = run(1, 80.0, true);
        let (warm, b) = run(2, 80.0, false);
        assert!(!cold && warm);
        assert_eq!(a.rgba, b.rgba);
        let (changed, c) = run(3, 200.0, true);
        assert!(!changed);
        assert_ne!(a.description, c.description);
        assert_eq!(crate::m5_hdr::observed_output_nits(), 200.0);
        assert_eq!(
            a.stamp, c.stamp,
            "display identity must not change file metadata identity"
        );
        control.cancel();
        let mut changed_during_draw = false;
        let cancelled = crate::windows_imaging::decode_preview(
            &source.join("13-pq-cancel.png"),
            4096,
            100_000_000,
            || {
                if !changed_during_draw && crate::m5_hdr::active_draws() > 0 {
                    acceptance_target(Some(220.0));
                    changed_during_draw = true;
                }
                false
            },
        )
        .unwrap();
        assert!(changed_during_draw && cancelled.is_none());
        assert_eq!(crate::m5_hdr::active_draws(), 0);
        for _ in 0..8 {
            drop(run(4, observed, true));
        }
        let baseline = crate::m5_acceptance::resources();
        for n in 0..64 {
            drop(run(5 + n, if n % 2 == 0 { 200.0 } else { observed }, true));
        }
        let end = crate::m5_acceptance::resources();
        assert!(
            end.1 <= baseline.1 + 8,
            "HDR binding handle growth {baseline:?}→{end:?}"
        );
        assert!(
            end.0 <= baseline.0 + 128 * 1024 * 1024,
            "HDR binding private-byte growth {baseline:?}→{end:?}"
        );
        assert_eq!(Sha256::digest(std::fs::read(&path).unwrap()), original);
        report.push_str(&format!("warm CPU hit then target-change miss; file stamp unchanged; active native generation cancellation acknowledged; 64 target replacements handles {}→{}, private {}→{}; source SHA unchanged\n",baseline.1,end.1,baseline.0,end.0));
        drop(send);
        crate::m5_hdr::begin_shutdown();
        let deadline = Instant::now() + Duration::from_secs(10);
        while crate::m5_hdr::active_threads() != 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::write(root.join("graph-cache-resource-acceptance.txt"), &report).unwrap();
        println!("DISPLAY_HDR_GRAPH_ACCEPTED={report}; owned HDR worker exited");
    }
}
