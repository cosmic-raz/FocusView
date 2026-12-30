use super::*;
use std::time::{Duration, Instant};
fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn external_worker_keeps_one_explicit_action_and_acknowledges_cancellation() {
    let (entered, entry) = mpsc::sync_channel(1);
    let (release, blocked) = mpsc::sync_channel(1);
    let mut runtime = Runtime::start_with(egui::Context::default(), move |_, cancel| {
        entered.send(()).unwrap();
        blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(cancel.load(Ordering::Acquire));
        Err("Cancelled before launch".into())
    })
    .unwrap();
    let id = runtime.request(Operation::Discover).unwrap();
    entry.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(runtime.busy());
    assert!(
        runtime
            .request(Operation::Inspect {
                config: Config::default(),
                source: r"C:\owned\source.png".into()
            })
            .is_err()
    );
    runtime.cancel();
    release.send(()).unwrap();
    let mut result = None;
    until(|| {
        result = runtime.poll().unwrap();
        result.is_some()
    });
    let result = result.unwrap();
    assert_eq!(result.id, id);
    assert!(result.result.is_err());
    assert!(!runtime.busy());
    runtime.stop();
    until(|| runtime.stopped());
}
#[test]
fn external_worker_stop_and_drop_join_without_a_final_gui_poll() {
    for explicit_stop in [true, false] {
        let (entered, entry) = mpsc::sync_channel(1);
        let (release, blocked) = mpsc::sync_channel(1);
        let (finished, finish) = mpsc::sync_channel(1);
        struct Finished(mpsc::SyncSender<()>);
        impl Drop for Finished {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        let mut runtime = Runtime::start_with(egui::Context::default(), move |_, _| {
            let _finished = Finished(finished.clone());
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(Output::Chosen(false))
        })
        .unwrap();
        runtime.request(Operation::Discover).unwrap();
        entry.recv_timeout(Duration::from_secs(5)).unwrap();
        if explicit_stop {
            runtime.stop();
            assert!(!runtime.stopped());
        }
        release.send(()).unwrap();
        if explicit_stop {
            until(|| runtime.stopped());
        }
        drop(runtime);
        finish.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
#[test]
fn external_worker_panic_is_reported_and_stopping_refuses_new_requests() {
    let mut runtime = Runtime::start_with(egui::Context::default(), |_, _| {
        panic!("Intentional isolated external worker failure")
    })
    .unwrap();
    runtime.request(Operation::Discover).unwrap();
    until(|| runtime.poll().is_err());
    runtime.stop();
    until(|| runtime.stopped());
    assert!(runtime.request(Operation::Discover).is_err());
}
