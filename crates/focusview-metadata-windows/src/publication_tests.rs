use super::*;
use crate::{
    info,
    staged::{self, WriteValue},
};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
include!("info_png_fixture.rs");
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-metadata-publication-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("state")).unwrap();
        fs::write(root.join("owned.png"), PNG).unwrap();
        Self(root)
    }
    fn path(&self) -> PathBuf {
        self.0.join("owned.png")
    }
    fn prepared(&self) -> (StagedEdit, Journal) {
        let cancel = AtomicBool::new(false);
        let before = info::read(&self.path(), &cancel, ".").unwrap();
        let stage = staged::prepare(
            &before,
            &WriteValue::Title("published owned title".into()),
            &cancel,
        )
        .unwrap();
        let journal = Journal::prepare(&stage, &self.0.join("state"), &cancel).unwrap();
        (stage, journal)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let root = self.0.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-metadata-publication-test-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn actual_handle_publication_retains_the_original_and_success_survives_late_cancel() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    let expected = fs::read(stage.path()).unwrap();
    let created_before = info::read(&f.path(), &cancel, ".").unwrap().created_ticks;
    let receipt = journal
        .publish_with(
            &stage,
            &cancel,
            |old, new| {
                assert_eq!(fs::read(old.path()).unwrap(), PNG);
                assert_eq!(fs::read(new.path()).unwrap(), expected);
                Ok(())
            },
            |phase| {
                if matches!(phase, Phase::Published) {
                    cancel.store(true, Ordering::Release);
                }
            },
        )
        .unwrap();
    assert_eq!(fs::read(f.path()).unwrap(), expected);
    assert_eq!(
        info::read(&f.path(), &AtomicBool::new(false), ".")
            .unwrap()
            .created_ticks,
        created_before
    );
    assert_eq!(fs::read(journal.backup_path()).unwrap(), PNG);
    assert!(
        receipt
            .source
            .still_matches(&AtomicBool::new(false))
            .unwrap()
    );
    assert!(
        OpenOptions::new().write(true).open(f.path()).is_err(),
        "catalog acknowledgement still owns the source reservation"
    );
    assert!(fs::rename(f.path(), f.0.join("must-not-move-published.png")).is_err());
    assert!(
        receipt
            .original_backup
            .still_matches(&AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(
        Journal::open(journal.path(), &AtomicBool::new(false))
            .unwrap()
            .inspect(&AtomicBool::new(false))
            .unwrap(),
        State::Published
    );
    drop(stage);
}

#[test]
fn failed_verification_and_pre_cancel_never_move_the_original_or_stage() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    assert!(
        journal
            .publish(&stage, &cancel, |_, _| Err(
                "pixel/profile verification refused".into()
            ))
            .unwrap_err()
            .contains("verification refused")
    );
    assert!(
        journal
            .publish(&stage, &AtomicBool::new(true), |_, _| panic!(
                "pre-cancelled verifier must not run"
            ))
            .is_err()
    );
    assert_eq!(fs::read(f.path()).unwrap(), PNG);
    assert!(!journal.backup_path().exists());
    stage.discard(&cancel).unwrap();
}

#[test]
fn cancellation_after_the_first_move_restores_the_original_without_deleting_the_stage_or_journal() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    let error = journal
        .publish_with(
            &stage,
            &cancel,
            |_, _| Ok(()),
            |phase| {
                if matches!(phase, Phase::BackedUp) {
                    cancel.store(true, Ordering::Release);
                }
            },
        )
        .unwrap_err();
    assert!(error.contains("original was restored"), "{error}");
    assert_eq!(fs::read(f.path()).unwrap(), PNG);
    assert!(!journal.backup_path().exists());
    assert_eq!(
        journal.inspect(&AtomicBool::new(false)).unwrap(),
        State::OriginalIntact
    );
    stage.discard(&AtomicBool::new(false)).unwrap();
}

#[test]
fn a_foreign_occupant_between_moves_blocks_both_publication_and_rollback_and_retains_all_files() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    let staged = fs::read(stage.path()).unwrap();
    let error = journal
        .publish_with(
            &stage,
            &cancel,
            |_, _| Ok(()),
            |phase| {
                if matches!(phase, Phase::BackedUp) {
                    fs::write(f.path(), b"late foreign occupant").unwrap();
                }
            },
        )
        .unwrap_err();
    assert!(error.contains("Recovery is required"), "{error}");
    assert_eq!(fs::read(f.path()).unwrap(), b"late foreign occupant");
    assert_eq!(fs::read(journal.backup_path()).unwrap(), PNG);
    assert_eq!(fs::read(stage.path()).unwrap(), staged);
    assert!(matches!(
        journal.inspect(&cancel).unwrap(),
        State::NeedsAttention(_)
    ));
    fs::rename(f.path(), f.0.join("retained-foreign.png")).unwrap();
    assert_eq!(
        journal.restore_original(&cancel).unwrap(),
        State::OriginalIntact
    );
    assert_eq!(fs::read(f.path()).unwrap(), PNG);
    assert_eq!(
        fs::read(f.0.join("retained-foreign.png")).unwrap(),
        b"late foreign occupant"
    );
    stage.discard(&cancel).unwrap();
}

#[test]
fn panic_after_the_first_move_leaves_a_restart_recoverable_backup() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        journal.publish_with(
            &stage,
            &cancel,
            |_, _| Ok(()),
            |phase| {
                if matches!(phase, Phase::BackedUp) {
                    panic!("controlled crash before publication");
                }
            },
        )
    }));
    assert!(caught.is_err());
    assert!(!f.path().exists());
    let restarted = Journal::open(journal.path(), &cancel).unwrap();
    assert_eq!(
        restarted.restore_original(&cancel).unwrap(),
        State::OriginalIntact
    );
    assert_eq!(fs::read(f.path()).unwrap(), PNG);
    stage.discard(&cancel).unwrap();
}

#[test]
fn occupied_backup_and_source_changed_after_verification_cannot_overwrite_any_file() {
    for change_source in [false, true] {
        let f = Fixture::new();
        let (stage, journal) = f.prepared();
        let cancel = AtomicBool::new(false);
        if !change_source {
            fs::write(journal.backup_path(), b"foreign backup occupant").unwrap();
        }
        let error = journal
            .publish(&stage, &cancel, |_, _| {
                if change_source {
                    fs::rename(f.path(), f.0.join("retained-original.png")).unwrap();
                    fs::write(f.path(), PNG).unwrap();
                }
                Ok(())
            })
            .unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(fs::read(f.path()).unwrap(), PNG);
        if change_source {
            assert_eq!(fs::read(f.0.join("retained-original.png")).unwrap(), PNG);
        } else {
            assert_eq!(
                fs::read(journal.backup_path()).unwrap(),
                b"foreign backup occupant"
            );
        }
        drop(stage);
    }
}
