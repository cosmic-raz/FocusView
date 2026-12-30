use super::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[test]
fn view_handoff_close_cancels_nonblocking_and_keeps_a_committed_result_without_reopening_ui() {
    let ctx = egui::Context::default();
    let (started, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let worker = Worker::start_with(ctx.clone(), move |flag| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        assert!(flag.load(std::sync::atomic::Ordering::Acquire));
        Report {
            result: Ok(Output::Receipt(Receipt {
                message: "accepted effect retained".into(),
                failed: false,
            })),
            copies: Vec::new(),
            cancelled: true,
        }
    })
    .unwrap();
    let mut panel = Panel::new(None);
    panel.worker = Some(worker);
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(panel.guard_close(true, &ctx), Some(false));
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while panel.guard_close(true, &ctx) != Some(true) {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(panel.take().unwrap().message, "accepted effect retained");
    assert!(panel.take().is_none());
    panel.open(
        &ctx,
        Handoff::Print,
        ModelInput::original(std::env::temp_dir().join("late.png")),
    );
    assert!(!panel.modal());
}
