//! Explicit finalization after catalog acknowledgement. Delete only the proved
//! transaction remainder and immutable journal; never the current photo.
use super::*;
use crate::staged::cleanup::{Directory, disposition};

impl Journal {
    /// The host must acknowledge any catalog replacement first. Retain the
    /// journal if cleanup fails; an empty/missing stage is restartable after an
    /// interrupted cleanup. No recursive deletion or foreign-object removal.
    pub fn finish(&self, cancel: &AtomicBool) -> Result<()> {
        check(cancel)?;
        let mut journal = Guard::open_for_move(&self.path, cancel)?;
        if journal.proof() != &self.proof {
            return Err("Metadata recovery journal changed; nothing was removed.".into());
        }
        let mut current = Guard::open_for_move(self.original_path(), cancel)?;
        let actual = current.finish(cancel)?;
        let expected_remainder = if self.record.original.matches_relocated(&actual) {
            &self.record.staged
        } else if self.record.staged.matches_relocated(&actual) {
            &self.record.original
        } else {
            return Err("The image changed; recovery files were retained.".into());
        };
        let root = self.record.staged.path().parent().expect("validated stage");
        let expected_path = if expected_remainder == &self.record.original {
            self.backup_path()
        } else {
            self.record.staged.path().to_owned()
        };
        match fs::symlink_metadata(root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
            Ok(_) => {
                let directory = Directory::open(root)?;
                let mut entries = fs::read_dir(root).map_err(|e| e.to_string())?;
                match entries.next().transpose().map_err(|e| e.to_string())? {
                    None => directory.discard_empty(root)?,
                    Some(entry) => {
                        if entry.path() != expected_path || entries.next().is_some() {
                            return Err(
                                "Unexpected metadata recovery contents; everything was retained."
                                    .into(),
                            );
                        }
                        let mut remainder = Guard::open(&expected_path, cancel)?;
                        let proof = remainder.finish(cancel)?;
                        if !expected_remainder.matches_relocated(&proof) {
                            return Err(
                                "Metadata recovery copy changed; everything was retained.".into()
                            );
                        }
                        drop(remainder);
                        directory.discard(
                            root,
                            self.original_path().parent().expect("validated parent"),
                            &proof,
                            cancel,
                        )?;
                    }
                }
                drop(directory);
            }
        }
        // A late cancel can retain this small record after owned data cleanup;
        // reopening it still recognizes the held current photo and can finish.
        check(cancel)?;
        journal.finish(cancel)?;
        disposition(journal.file())
    }
}
