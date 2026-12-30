use focusview_semantic::index::{Entry, Snapshot, path_key};
use sha2::{Digest, Sha256};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    collections::BTreeSet,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Instant,
};
struct Measured;
static TRACK: AtomicBool = AtomicBool::new(false);
static BYTES: AtomicUsize = AtomicUsize::new(0);
// Benchmark-only instrumentation; product packages continue to forbid unsafe code.
// Every operation delegates to System with the original pointer and layout.
unsafe impl GlobalAlloc for Measured {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            BYTES.fetch_add(l.size(), Ordering::Relaxed);
        }
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            BYTES.fetch_add(l.size(), Ordering::Relaxed);
        }
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if TRACK.load(Ordering::Relaxed) {
            BYTES.fetch_add(n, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Measured = Measured;
fn main() -> Result<(), String> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    if a.len() != 2 {
        return Err("Expected count and NEW owned output".into());
    }
    let count: usize = a[0].parse().map_err(|_| "Invalid count")?;
    if ![50000, 250000].contains(&count) {
        return Err("Only bounded acceptance counts".into());
    }
    let output = PathBuf::from(&a[1]);
    if !output.is_absolute()
        || output.exists()
        || output
            .parent()
            .and_then(|p| p.file_name())
            .is_none_or(|n| !n.to_string_lossy().starts_with("m6-semantic-perf-"))
    {
        return Err("New owned artifact output required".into());
    }
    let build = Instant::now();
    let mut entries = Vec::with_capacity(count);
    let mut input = Sha256::new();
    for row in 0..count {
        let path = format!(r"C:\FocusViewSynthetic\semantic-bench\image-{row:06}.png");
        let mut state = (row as u32 + 1).wrapping_mul(2654435761);
        let vector: [i8; 512] = std::array::from_fn(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8 as i8
        });
        input.update(path.as_bytes());
        input.update([0]);
        input.update(vector.map(|v| v as u8));
        entries.push(Entry::new(&path, 17, 621355968000010000, &vector)?);
    }
    let snapshot = Snapshot::new("semantic-perf-v1", 0, 621355968000000000, entries)?;
    let input_sha = format!("{:X}", input.finalize());
    let eligible: BTreeSet<_> = snapshot
        .entries()
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, e)| path_key(&e.file().path))
        .collect();
    let query: Vec<f32> = (0..512)
        .map(|i| ((i * 13) % 101 - 50) as f32 / 50.)
        .collect();
    let build_ms = build.elapsed().as_secs_f64() * 1000.;
    let cancel = AtomicBool::new(false);
    let mut cases = Vec::new();
    for (k, filtered) in [(100, false), (500, false), (500, true)] {
        let filter = filtered.then_some(&eligible);
        for _ in 0..12 {
            std::hint::black_box(snapshot.search(&query, filter, k, &cancel)?);
        }
        let mut ms = Vec::new();
        let mut allocations = Vec::new();
        let mut hits = Vec::new();
        for _ in 0..15 {
            BYTES.store(0, Ordering::Relaxed);
            TRACK.store(true, Ordering::Relaxed);
            let start = Instant::now();
            let next = snapshot.search(std::hint::black_box(&query), filter, k, &cancel)?;
            let elapsed = start.elapsed();
            TRACK.store(false, Ordering::Relaxed);
            allocations.push(BYTES.load(Ordering::Relaxed));
            ms.push(elapsed.as_secs_f64() * 1000.);
            hits = next;
        }
        cases.push(serde_json::json!({"k":k,"filtered":filtered,"ms":ms,"allocations":allocations,"hits":hits.iter().map(|h|serde_json::json!({"path":h.path,"score_bits":format!("{:016X}",h.score.to_bits())})).collect::<Vec<_>>()}));
    }
    let value = serde_json::json!({"engine":"rust","processor_count":std::thread::available_parallelism().map(|n|n.get()).unwrap_or(0),"count":count,"input_sha256":input_sha,"build_ms":build_ms,"cases":cases});
    let file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&output)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer(file, &value).map_err(|e| e.to_string())?;
    println!("Rust benchmark {count}: 3 cases x 15 samples; input {input_sha}");
    Ok(())
}
