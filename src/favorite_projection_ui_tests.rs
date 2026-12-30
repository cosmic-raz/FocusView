use super::*;
use crate::favorite_paths::Paths;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
fn capture(name: &str) -> Capture {
    Capture {
        folders: Paths::default(),
        images: vec![PathBuf::from(format!(r"C:\owned-nonexistent\{name}.png"))].into(),
    }
}
fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn ready(owner: &mut Owner, ctx: &egui::Context, source: &Capture) {
    until(|| {
        owner.sync(ctx, source.clone());
        assert!(owner.error().is_none(), "{:?}", owner.error());
        owner.data().is_some()
    });
}
#[test]
fn favorite_owner_reuses_weak_cache_without_retaining_old_path_data() {
    let ctx = egui::Context::default();
    let mut owner = Owner::default();
    let source = capture("same");
    let weak = source.images.snapshot();
    ready(&mut owner, &ctx, &source);
    let cached = owner.data.as_ref().unwrap().clone();
    owner.hide();
    assert!(owner.current.is_none());
    assert!(owner.data.is_none());
    owner.sync(&ctx, source.clone());
    assert!(Arc::ptr_eq(owner.data.as_ref().unwrap(), &cached));
    owner.hide();
    drop(source);
    until(|| {
        owner.poll(&ctx);
        owner.runtime.is_none()
    });
    assert!(!weak.alive(), "Cached indices must not retain path strings");
    assert!(!owner.cache.as_ref().unwrap().images.alive());
    let replacement = capture("new");
    ready(&mut owner, &ctx, &replacement);
    assert!(!Arc::ptr_eq(owner.data.as_ref().unwrap(), &cached));
}
#[test]
fn favorite_owner_supersedes_pending_data_and_resets_cancelled_close() {
    let ctx = egui::Context::default();
    let mut owner = Owner::default();
    let old = Capture {
        folders: Paths::default(),
        images: (0..10000)
            .map(|i| PathBuf::from(format!(r"C:\owned\{i}.png")))
            .collect(),
    };
    let weak = old.images.snapshot();
    owner.sync(&ctx, old.clone());
    drop(old);
    let new = capture("latest");
    ready(&mut owner, &ctx, &new);
    assert_eq!(owner.data().unwrap().rows.len(), 1);
    assert_eq!(owner.current.as_ref().unwrap().images, new.images);
    assert!(!weak.alive());
    let _ = owner.guard_close(true);
    assert!(owner.data().is_none());
    assert!(owner.current.is_none());
    assert!(owner.guard_close(false).is_none());
    ready(&mut owner, &ctx, &new);
    owner.hide();
    until(|| {
        owner.poll(&ctx);
        owner.runtime.is_none()
    });
    let empty = Capture {
        folders: Paths::default(),
        images: Paths::default(),
    };
    owner.sync(&ctx, empty);
    assert!(owner.data().unwrap().rows.is_empty());
    assert!(owner.runtime.is_none());
}
