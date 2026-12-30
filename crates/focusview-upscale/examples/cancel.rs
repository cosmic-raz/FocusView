//! Explicit real-model cancellation/reuse probe; no GUI or source media.
use focusview_models::{Reader, UPSCALE, Writer};
use focusview_onnx::{CpuSession, Element, Input, Runtime, TensorSpec};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Write,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
fn hash(values: &[f32]) -> String {
    let mut h = Sha256::new();
    for x in values {
        h.update(x.to_le_bytes());
    }
    format!("{h:x}", h = h.finalize())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    assert_eq!(
        args.len(),
        3,
        "Pass private models, runtime and NEW JSON output"
    );
    assert!(args.iter().all(|p| p.is_absolute()));
    let cancel = AtomicBool::new(false);
    let models = Arc::new(Reader::open(args[0].clone())?);
    let runtime = Runtime::load(args[1].clone(), &cancel)?;
    let mut session = CpuSession::load(
        Arc::clone(&runtime),
        Arc::clone(&models),
        &UPSCALE.pin()?,
        &[TensorSpec {
            name: "input",
            element: Element::F32,
            shape: &[1, 3, -1, -1],
        }],
        &[TensorSpec {
            name: "output",
            element: Element::F32,
            shape: &[1, 3, -1, -1],
        }],
        &cancel,
    )?;
    let data: Vec<f32> = (0..3 * 160 * 160)
        .map(|i| ((i * 37 + 11) % 256) as f32 / 255.)
        .collect();
    let input = [Input::F32 {
        name: "input",
        shape: &[1, 3, 160, 160],
        data: &data,
    }];
    let start = Instant::now();
    let baseline = session.run(&input, "output", &cancel)?;
    let baseline_time = start.elapsed();
    let delay = (baseline_time / 4).clamp(Duration::from_millis(2), Duration::from_millis(20));
    let start = Instant::now();
    let cancelled = std::thread::scope(|scope| {
        let trigger = scope.spawn(|| {
            std::thread::sleep(delay);
            cancel.store(true, Ordering::Release);
        });
        let result = session.run(&input, "output", &cancel);
        trigger.join().unwrap();
        result
    });
    let cancelled_time = start.elapsed();
    let error = cancelled
        .err()
        .ok_or("Native inference completed before cancellation; probe must be repeated")?;
    assert!(
        error.to_lowercase().contains("terminate"),
        "Need native termination evidence, not just a pre/post cancellation check: {error}"
    );
    let resumed = session.run(&input, "output", &AtomicBool::new(false))?;
    assert_eq!(baseline.shape, resumed.shape);
    assert!(
        baseline
            .values
            .iter()
            .zip(&resumed.values)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
    let proof = serde_json::json!({"shape":baseline.shape,"baseline_sha256":hash(&baseline.values),"reused_sha256":hash(&resumed.values),"native_termination_error":error,"trigger_delay_ms":delay.as_secs_f64()*1000.,"unmatched_baseline_ms":baseline_time.as_secs_f64()*1000.,"unmatched_cancelled_ms":cancelled_time.as_secs_f64()*1000.,"session_reuse_bit_exact":true,"observer_joined":true});
    drop(session);
    drop(models);
    drop(runtime);
    assert!(Writer::open(args[0].clone()).is_ok());
    assert!(Writer::open(args[1].clone()).is_ok());
    File::create_new(&args[2])?.write_all(serde_json::to_string_pretty(&proof)?.as_bytes())?;
    println!("Actual native termination, exact session reuse and released leases verified");
    Ok(())
}
