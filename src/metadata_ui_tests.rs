use super::*;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[test]
fn hidden_and_accepted_close_info_never_start_a_late_native_reader() {
    let ctx = egui::Context::default();
    let mut panel = Panel::default();
    panel.sync(&ctx, None);
    assert!(panel.worker.is_none());
    assert_eq!(panel.guard_close(false), None);
    assert_eq!(panel.guard_close(true), Some(true));
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    panel.sync(
        &ctx,
        Some(Capture {
            pane: 0,
            generation: 1,
            stamp: crate::decoder::SourceStamp::read(&path).unwrap(),
            path,
        }),
    );
    assert!(panel.worker.is_none() && panel.capture.is_none());
}

#[test]
fn visible_info_uses_real_native_fields_for_the_captured_source_and_releases_hidden_payloads() {
    let path = std::env::temp_dir().join(format!(
        "focusview-info-rows-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    image::RgbaImage::from_pixel(2, 1, image::Rgba([90, 80, 70, 255]))
        .save(&path)
        .unwrap();
    let ctx = egui::Context::default();
    let mut panel = Panel::default();
    let capture = Capture {
        pane: 1,
        generation: 12,
        stamp: crate::decoder::SourceStamp::read(&path).unwrap(),
        path: path.clone(),
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        panel.sync(&ctx, Some(capture.clone()));
        if panel.info.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "{}", panel.message);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(panel.info.as_ref().unwrap().source.path(), path);
    assert_eq!(panel.fields.len(), 14);
    assert!(
        panel
            .fields
            .iter()
            .any(|(label, value)| *label == "Date taken" && value == MISSING)
    );
    assert!(
        panel
            .fields
            .iter()
            .any(|(label, value)| *label == "Created" && value.len() >= 17)
    );
    let info = Arc::downgrade(panel.info.as_ref().unwrap());
    let mut output = ctx.run_ui(Default::default(), |ui| panel.show(ui));
    output.textures_delta.clear();
    panel.sync(&ctx, None);
    assert!(panel.info.is_none() && panel.fields.is_empty() && info.upgrade().is_none());
    drop(panel);
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("focusview-info-rows-")
    );
    assert_eq!(
        path.canonicalize().unwrap().parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    std::fs::remove_file(path).unwrap();
}
