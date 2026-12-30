//! Verified two-move publication. Both final moves are handle-based/no-replace;
//! the journal and original backup survive success, failure and caller restart.
use super::*;

#[derive(Debug)]
pub struct Published {
    pub source: Proof,
    pub original_backup: Proof,
    // Keep the media and parent protected until catalog acknowledgement has
    // completed. A plain proof alone must not release the commit reservation.
    _leases: (Guard, Guard, std::fs::File),
}
#[derive(Clone, Copy)]
enum Phase {
    BackedUp,
    Published,
}
impl Journal {
    /// verify must compare complete source/stage pixel, profile, orientation and
    /// applicable untargeted metadata facts. It runs BEFORE acquiring exclusive
    /// move handles. Their fresh strong proofs then prevent a changed object or
    /// changed bytes from using a stale successful verification.
    ///
    /// This is recoverable two-move publication, not an atomic filesystem swap.
    /// The host must retain the catalog lease and persist its exact replacement
    /// authorization before calling. Successful cleanup/host UI are separate.
    pub fn publish(
        &self,
        stage: &StagedEdit,
        cancel: &AtomicBool,
        verify: impl FnOnce(&Proof, &Proof) -> Result<()>,
    ) -> Result<Published> {
        self.publish_with(stage, cancel, verify, |_| {})
    }
    fn publish_with(
        &self,
        stage: &StagedEdit,
        cancel: &AtomicBool,
        verify: impl FnOnce(&Proof, &Proof) -> Result<()>,
        mut phase: impl FnMut(Phase),
    ) -> Result<Published> {
        check(cancel)?;
        if stage.original() != &self.record.original
            || stage.information().source != self.record.staged
        {
            return Err(
                "The recovery journal does not describe this captured metadata edit.".into(),
            );
        }
        if self.inspect(cancel)? != State::OriginalIntact {
            return Err(format!(
                "Resolve the pending metadata transaction before publishing; recovery journal: {}.",
                self.path.display()
            ));
        }
        verify(&self.record.original, &self.record.staged)?;
        let parent = stage.hold_parent()?;
        let mut original = Guard::open_for_move(self.record.original.path(), cancel)?;
        let mut copy = Guard::open_for_move(self.record.staged.path(), cancel)?;
        if original.proof() != &self.record.original || copy.proof() != &self.record.staged {
            return Err(
                "Metadata source or stage changed after verification; nothing was moved.".into(),
            );
        }
        stage.check_publication_layout(cancel)?;
        if !self.proof.still_matches(cancel)? {
            return Err("Metadata recovery journal changed; nothing was moved.".into());
        }
        let backup = original.rename_to(&self.record.backup(), cancel)?;
        phase(Phase::BackedUp);
        let result = if cancel.load(std::sync::atomic::Ordering::Acquire) {
            Err("Metadata save was cancelled before publication.".into())
        } else {
            copy.rename_to(self.record.original.path(), cancel)
        };
        match result {
            Ok(source) => {
                phase(Phase::Published);
                // The source is committed. Late cancellation cannot relabel the
                // operation as cancelled or cause cleanup to delete the result.
                Ok(Published {
                    source,
                    original_backup: backup,
                    _leases: (copy, original, parent),
                })
            }
            Err(reason) => {
                // Rollback must complete independently of late cancellation,
                // and may only restore this held object into an absent path.
                match original.rename_to(self.record.original.path(), &AtomicBool::new(false)) {
                    Ok(_) => Err(format!(
                        "{reason} The original was restored; stage and journal were retained at {}.",
                        self.path.display()
                    )),
                    Err(rollback) => Err(format!(
                        "{reason} The original backup, stage and journal were retained; nothing was overwritten. Recovery is required: {rollback}; journal: {}.",
                        self.path.display()
                    )),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;
