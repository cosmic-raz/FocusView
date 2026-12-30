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
            "focusview-metadata-recovery-test-{}-{}-{}",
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
            &WriteValue::Title("saved owned title".into()),
            &cancel,
        )
        .unwrap();
        let journal = Journal::prepare(&stage, &self.0.join("state"), &cancel).unwrap();
        (stage, journal)
    }
    fn backup(&self, journal: &Journal) {
        let mut original = Guard::open_for_move(&self.path(), &AtomicBool::new(false)).unwrap();
        original
            .rename_to(&journal.backup_path(), &AtomicBool::new(false))
            .unwrap();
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
                .starts_with("focusview-metadata-recovery-test-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn intent_is_synced_before_photo_moves_and_reopen_and_duplicate_prepare_preserve_every_file() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    let bytes = fs::read(journal.path()).unwrap();
    let modified = fs::metadata(journal.path()).unwrap().modified().unwrap();
    assert_eq!(journal.inspect(&cancel).unwrap(), State::OriginalIntact);
    assert!(Journal::prepare(&stage, &f.0.join("state"), &cancel).is_err());
    let reopened = Journal::open(journal.path(), &cancel).unwrap();
    assert_eq!(reopened.inspect(&cancel).unwrap(), State::OriginalIntact);
    assert_eq!(
        reopened.restore_original(&cancel).unwrap(),
        State::OriginalIntact
    );
    assert_eq!(fs::read(journal.path()).unwrap(), bytes);
    assert_eq!(
        fs::metadata(journal.path()).unwrap().modified().unwrap(),
        modified
    );
    assert_eq!(fs::read(f.path()).unwrap(), PNG);
    stage.discard(&cancel).unwrap();
}

#[test]
fn restart_after_the_first_move_restores_only_the_proved_original_into_the_absent_path() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    f.backup(&journal);
    assert!(!f.path().exists());
    let journal_path = journal.path().to_path_buf();
    let backup = journal.backup_path();
    let stage_bytes = fs::read(stage.path()).unwrap();
    drop(journal);
    let restarted = Journal::open(&journal_path, &cancel).unwrap();
    assert_eq!(restarted.inspect(&cancel).unwrap(), State::RestoreAvailable);
    assert!(restarted.restore_original(&AtomicBool::new(true)).is_err());
    assert!(!f.path().exists());
    assert_eq!(fs::read(&backup).unwrap(), PNG);
    assert_eq!(
        restarted.restore_original(&cancel).unwrap(),
        State::OriginalIntact
    );
    assert_eq!(fs::read(f.path()).unwrap(), PNG);
    assert!(!backup.exists());
    assert_eq!(fs::read(stage.path()).unwrap(), stage_bytes);
    assert_eq!(restarted.inspect(&cancel).unwrap(), State::OriginalIntact);
    stage.discard(&cancel).unwrap();
}

#[test]
fn a_published_stage_is_recognized_after_restart_and_is_never_rolled_back_over_the_saved_photo() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    f.backup(&journal);
    let mut moved = Guard::open_for_move(stage.path(), &cancel).unwrap();
    moved.rename_to(&f.path(), &cancel).unwrap();
    drop(moved);
    let saved = fs::read(f.path()).unwrap();
    let reopened = Journal::open(journal.path(), &cancel).unwrap();
    assert_eq!(reopened.inspect(&cancel).unwrap(), State::Published);
    assert_eq!(
        reopened.restore_original(&cancel).unwrap(),
        State::Published
    );
    assert_eq!(
        info::read(&f.path(), &cancel, ".").unwrap().title.unwrap(),
        "saved owned title"
    );
    assert_eq!(fs::read(f.path()).unwrap(), saved);
    assert_eq!(fs::read(journal.backup_path()).unwrap(), PNG);
    drop(stage);
}

#[test]
fn explicit_finish_removes_only_verified_remainders_after_save_or_restore() {
    for case in 0..3 {
        let f = Fixture::new();
        let (stage, journal) = f.prepared();
        let cancel = AtomicBool::new(false);
        let root = stage.root().to_owned();
        if case == 1 {
            drop(journal.publish(&stage, &cancel, |_, _| Ok(())).unwrap());
        } else if case == 2 {
            f.backup(&journal);
            assert_eq!(
                journal.restore_original(&cancel).unwrap(),
                State::OriginalIntact
            );
        }
        drop(stage);
        let source = info::read(&f.path(), &cancel, ".").unwrap().source;
        Journal::open(journal.path(), &cancel)
            .unwrap()
            .finish(&cancel)
            .unwrap();
        assert!(source.still_matches(&cancel).unwrap());
        assert!(!root.exists());
        assert!(!journal.path().exists());
    }
}

#[test]
fn finish_preserves_changed_foreign_locked_or_cancelled_recovery_objects() {
    for case in 0..5 {
        let f = Fixture::new();
        let (stage, journal) = f.prepared();
        let cancel = AtomicBool::new(false);
        drop(journal.publish(&stage, &cancel, |_, _| Ok(())).unwrap());
        let root = stage.root().to_owned();
        drop(stage);
        let held = if case == 3 {
            Some(Guard::open_for_move(&journal.backup_path(), &cancel).unwrap())
        } else {
            None
        };
        match case {
            0 => fs::write(root.join("foreign.txt"), b"retain me").unwrap(),
            1 => fs::write(journal.backup_path(), b"changed backup").unwrap(),
            2 => fs::write(f.path(), b"foreign current photo").unwrap(),
            _ => {}
        }
        let current = fs::read(f.path()).unwrap();
        let backup = fs::read(journal.backup_path()).unwrap();
        let record = fs::read(journal.path()).unwrap();
        assert!(
            journal.finish(&AtomicBool::new(case == 4)).is_err(),
            "case{case}"
        );
        assert_eq!(fs::read(f.path()).unwrap(), current);
        assert_eq!(fs::read(journal.backup_path()).unwrap(), backup);
        assert_eq!(fs::read(journal.path()).unwrap(), record);
        assert!(root.exists());
        if case == 0 {
            assert_eq!(fs::read(root.join("foreign.txt")).unwrap(), b"retain me");
        }
        drop(held);
    }
}

#[test]
fn finish_resumes_after_owned_copy_or_directory_was_already_removed() {
    for remove_directory in [false, true] {
        let f = Fixture::new();
        let (stage, journal) = f.prepared();
        let cancel = AtomicBool::new(false);
        drop(journal.publish(&stage, &cancel, |_, _| Ok(())).unwrap());
        let root = stage.root().to_owned();
        drop(stage);
        let current = fs::read(f.path()).unwrap();
        // Simulate interruption between the bounded cleanup phases.
        fs::remove_file(journal.backup_path()).unwrap();
        if remove_directory {
            fs::remove_dir(&root).unwrap();
        }
        Journal::open(journal.path(), &cancel)
            .unwrap()
            .finish(&cancel)
            .unwrap();
        assert_eq!(fs::read(f.path()).unwrap(), current);
        assert!(!root.exists() && !journal.path().exists());
    }
}

#[test]
fn foreign_occupant_and_changed_backup_are_retained_and_cannot_be_recovered_by_guessing() {
    for foreign in [false, true] {
        let f = Fixture::new();
        let (stage, journal) = f.prepared();
        let cancel = AtomicBool::new(false);
        f.backup(&journal);
        if foreign {
            fs::write(f.path(), b"foreign original-path occupant").unwrap();
        } else {
            fs::write(journal.backup_path(), b"changed backup").unwrap();
        }
        let journal_bytes = fs::read(journal.path()).unwrap();
        let stage_bytes = fs::read(stage.path()).unwrap();
        assert!(matches!(
            journal.restore_original(&cancel).unwrap(),
            State::NeedsAttention(_)
        ));
        assert_eq!(fs::read(journal.path()).unwrap(), journal_bytes);
        assert_eq!(fs::read(stage.path()).unwrap(), stage_bytes);
        if foreign {
            assert_eq!(
                fs::read(f.path()).unwrap(),
                b"foreign original-path occupant"
            );
            assert_eq!(fs::read(journal.backup_path()).unwrap(), PNG);
        } else {
            assert!(!f.path().exists());
            assert_eq!(fs::read(journal.backup_path()).unwrap(), b"changed backup");
        }
        drop(stage);
    }
}

#[test]
fn the_final_held_handle_move_refuses_a_collision_arriving_after_recovery_inspection() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    f.backup(&journal);
    assert_eq!(journal.inspect(&cancel).unwrap(), State::RestoreAvailable);
    let mut held = Guard::open_for_move(&journal.backup_path(), &cancel).unwrap();
    fs::write(f.path(), b"late foreign occupant").unwrap();
    assert!(held.rename_to(&f.path(), &cancel).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"late foreign occupant");
    assert_eq!(fs::read(journal.backup_path()).unwrap(), PNG);
    drop(held);
    drop(stage);
}

#[test]
fn corrupt_foreign_future_and_oversized_journals_are_preserved_and_never_move_media() {
    let f = Fixture::new();
    let (stage, journal) = f.prepared();
    let cancel = AtomicBool::new(false);
    for mode in 0..4 {
        let path = f.0.join("state").join(format!("invalid-{mode}.ron"));
        let mut record = journal.record.clone();
        let bytes = match mode {
            0 => b"truncated (".to_vec(),
            1 => {
                record.schema = 999;
                ron::ser::to_string(&record).unwrap().into_bytes()
            }
            2 => {
                record.application = "foreign".into();
                ron::ser::to_string(&record).unwrap().into_bytes()
            }
            _ => vec![b'x'; MAX_JOURNAL as usize + 1],
        };
        fs::write(&path, &bytes).unwrap();
        assert!(Journal::open(&path, &cancel).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(f.path()).unwrap(), PNG);
    }
    f.backup(&journal);
    fs::write(journal.path(), b"changed outside the recovery owner").unwrap();
    assert!(journal.restore_original(&cancel).is_err());
    assert!(!f.path().exists());
    assert_eq!(fs::read(journal.backup_path()).unwrap(), PNG);
    drop(stage);
}
