use super::*;
use std::time::{Duration, Instant};

fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn active_font_close_cancels_and_joins_without_a_ui_pass_and_refuses_late_loading() {
    let ctx = egui::Context::default();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let task = Task::start_with(ctx.clone(), INDIC, FONT_LIMIT, move |_, _, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        Some(("controlled cancelled font".into(), vec![90; 16]))
    })
    .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let shared = Arc::downgrade(&task.cancel);
    let mut fonts = Fallbacks {
        task: Some(task),
        pending: CJK | KOREAN,
        ..Default::default()
    };
    assert_eq!(fonts.guard_close(false), None);
    assert_eq!(fonts.guard_close(true), Some(false));
    assert!(fonts.task.is_some() && fonts.pending == 0);
    release_tx.send(()).unwrap();
    wait(|| fonts.guard_close(true) == Some(true));
    assert!(acknowledged.load(Ordering::Acquire) && shared.upgrade().is_none());
    let mut out = ctx.run_ui(Default::default(), |ui| {
        request(ui.ctx(), "中文 한국어 বাংলা");
        fonts.poll(ui.ctx());
    });
    out.textures_delta.clear();
    assert!(fonts.task.is_none() && fonts.attempted == 0 && fonts.bytes == 0);
}
#[test]
fn fallback_drop_joins_an_active_read_without_consuming_its_result() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let task = Task::start_with(
        egui::Context::default(),
        CJK,
        FONT_LIMIT,
        move |_, _, cancel| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
            None
        },
    )
    .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let shared = Arc::downgrade(&task.cancel);
    let fonts = Fallbacks {
        task: Some(task),
        ..Default::default()
    };
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let owner = thread::spawn(move || {
        dropping_tx.send(()).unwrap();
        drop(fonts);
        done_tx.send(()).unwrap();
    });
    dropping_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let detached = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    release_tx.send(()).unwrap();
    if !detached {
        done_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    }
    owner.join().unwrap();
    assert!(!detached && acknowledged.load(Ordering::Acquire));
    assert!(shared.upgrade().is_none());
}
#[test]
fn a_font_reader_panic_leaves_a_joined_empty_result_instead_of_a_stuck_task() {
    let mut task = Task::start_with(egui::Context::default(), CJK, FONT_LIMIT, |_, _, _| {
        panic!("controlled fallback panic")
    })
    .unwrap();
    wait(|| task.stopped());
    assert!(task.result.try_recv().unwrap().is_none());
}
