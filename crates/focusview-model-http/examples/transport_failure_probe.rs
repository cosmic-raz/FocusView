//! Native failure/cancel/drop observations, only against fresh private roots.
use focusview_model_http::Download;
use focusview_models::{Manifest, Writer};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
fn clean(root: &Path) {
    assert!(root.is_dir());
    assert!(!root.join("probe.bin").exists());
    assert!(!root.join("real_esrgan_x2.onnx").exists());
    for entry in fs::read_dir(root).unwrap() {
        assert!(
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".part")
        );
    }
    drop(Writer::open(root.to_owned()).unwrap());
}
fn rejected(root: &Path, uri: &str) -> serde_json::Value {
    let pin = Manifest::new("probe.bin", 1, &"0".repeat(64), uri).unwrap();
    let mut job = Download::start(root.to_owned(), vec![pin]).unwrap();
    let start = Instant::now();
    let error = loop {
        if let Some(result) = job.poll() {
            break result
                .err()
                .expect("failure endpoint unexpectedly installed a verified artifact");
        }
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(10));
    };
    drop(job);
    clean(root);
    json!({"error":error,"elapsedMs":start.elapsed().as_secs_f64()*1000.,"noPublishedOrPartialArtifact":true,"writerLeaseReleased":true})
}
fn interrupted(root: &Path, drop_active: bool) -> serde_json::Value {
    let mut job = Download::start(
        root.to_owned(),
        vec![focusview_models::UPSCALE.manifest().unwrap()],
    )
    .unwrap();
    let start = Instant::now();
    let copied = loop {
        let p = job.progress();
        if p.copied > 0 && p.copied < p.total {
            break p.copied;
        }
        assert!(
            job.poll().is_none(),
            "request completed before active-body cancellation could be observed"
        );
        assert!(start.elapsed() < Duration::from_secs(60));
        thread::sleep(Duration::from_millis(2));
    };
    let trigger = Instant::now();
    let error = if drop_active {
        drop(job);
        "active Drop cancelled and joined".to_owned()
    } else {
        job.cancel();
        let error = loop {
            if let Some(result) = job.poll() {
                break result
                    .err()
                    .expect("cancellation arrived after publication");
            }
            assert!(trigger.elapsed() < Duration::from_secs(15));
            thread::sleep(Duration::from_millis(5));
        };
        drop(job);
        error
    };
    let elapsed = trigger.elapsed().as_secs_f64() * 1000.;
    clean(root);
    json!({"copiedAtTrigger":copied,"error":error,"cancelOrDropObservedMs":elapsed,"noPublishedOrPartialArtifact":true,"writerLeaseReleased":true,"scope":"single actual active-body observation; no general upper bound or matched performance claim"})
}
fn main() {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("fresh absolute evidence root required"),
    );
    assert!(root.is_absolute() && !root.exists());
    fs::create_dir(&root).unwrap();
    let expired = rejected(&root.join("expired"), "https://expired.badssl.com/");
    let self_signed = rejected(&root.join("self-signed"), "https://self-signed.badssl.com/");
    let missing = rejected(
        &root.join("missing"),
        "https://huggingface.co/Xenova/clip-vit-base-patch32/resolve/6ef1ebc8b0766a7a8d11b146462c99cdf74dd22d/focusview-intentionally-missing.onnx",
    );
    let cancel = interrupted(&root.join("cancel"), false);
    let drop_active = interrupted(&root.join("drop"), true);
    let proof = json!({"expired":expired,"selfSigned":self_signed,"missing":missing,"cancel":cancel,"activeDrop":drop_active,"scope":"actual WinHTTP public-endpoint and active-body probes; no GUI, inference or owner data"});
    fs::write(
        root.join("proof.json"),
        serde_json::to_vec_pretty(&proof).unwrap(),
    )
    .unwrap();
    assert!(
        proof["expired"]["error"]
            .as_str()
            .unwrap()
            .contains("80072F8F"),
        "expired endpoint did not produce a native TLS security failure"
    );
    assert!(
        proof["selfSigned"]["error"]
            .as_str()
            .unwrap()
            .contains("80072F8F"),
        "self-signed endpoint did not produce a native TLS security failure"
    );
    assert!(
        proof["missing"]["error"]
            .as_str()
            .unwrap()
            .contains("HTTP404")
    );
    println!("TLS failures, HTTP404, active cancel and Drop probes passed; proof retained.");
}
