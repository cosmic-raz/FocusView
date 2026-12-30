//! Actual pinned HTTPS acquisition; run only against a fresh disposable root.
use focusview_model_http::Download;
use focusview_models::{Manifest, Status, Writer};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
fn finish(root: &Path, files: Vec<Manifest>) -> serde_json::Value {
    let start = Instant::now();
    let mut job = Download::start(root.to_owned(), files).unwrap();
    let result = loop {
        if let Some(result) = job.poll() {
            break result;
        }
        assert!(start.elapsed() < Duration::from_secs(90));
        thread::sleep(Duration::from_millis(10));
    };
    let report = result.unwrap();
    assert!(report.files.iter().all(|(_, s)| *s == Status::Verified));
    drop(job);
    drop(Writer::open(root.to_owned()).unwrap());
    for entry in fs::read_dir(root).unwrap() {
        assert!(
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".part")
        );
    }
    json!({"elapsedMs":start.elapsed().as_secs_f64()*1000.,"filesVerified":report.files.len(),"writerLeaseReleased":true,"noPartialArtifact":true})
}
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    assert_eq!(
        args.len(),
        3,
        "acquire_probe <fresh absolute artifact root> <tiny|upscale|subject|erase>"
    );
    let root = PathBuf::from(&args[1]);
    assert!(
        root.is_absolute() && !root.exists(),
        "fresh private root required"
    );
    fs::create_dir(&root).unwrap();
    let files = match args[2].to_str().unwrap() {
        "tiny" => focusview_models::CLIP[2..]
            .iter()
            .map(|a| a.manifest().unwrap())
            .collect::<Vec<_>>(),
        "upscale" => vec![focusview_models::UPSCALE.manifest().unwrap()],
        "subject" => vec![focusview_models::SUBJECT.manifest().unwrap()],
        "erase" => vec![focusview_models::ERASE.manifest().unwrap()],
        _ => panic!("unknown public model set"),
    };
    let data = root.join("models");
    let cold = finish(&data, files.clone());
    let before: Vec<_> = files
        .iter()
        .map(|f| {
            let p = data.join(f.name());
            let bytes = fs::read(&p).unwrap();
            (
                f.name().to_owned(),
                bytes.len(),
                format!("{:x}", Sha256::digest(&bytes)),
                fs::metadata(p).unwrap().modified().unwrap(),
            )
        })
        .collect();
    let warm = finish(&data, files);
    let facts: Vec<_> = before
        .iter()
        .map(|(name, len, hash, stamp)| {
            let p = data.join(name);
            assert_eq!(&fs::metadata(&p).unwrap().modified().unwrap(), stamp);
            let bytes = fs::read(&p).unwrap();
            assert_eq!(&format!("{:x}", Sha256::digest(&bytes)), hash);
            json!({"name":name,"bytes":len,"sha256":hash,"warmBytesAndTimestampUnchanged":true})
        })
        .collect();
    fs::write(root.join("proof.json"),serde_json::to_vec_pretty(&json!({"scope":"actual WinHTTP pinned public model acquisition, no GUI or inference","cold":cold,"warm":warm,"artifacts":facts})).unwrap()).unwrap();
    println!("Actual HTTPS acquisition and warm verification passed; proof retained.");
}
