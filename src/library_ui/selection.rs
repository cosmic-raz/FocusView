//! Typed whole-snapshot selection for optional consumers; no inference dependency.
use super::*;
pub(super) enum Job {
    Queued { filter: Option<Query>, owned: bool },
    Waiting { owned: bool },
}
impl Job {
    fn owned(&self) -> bool {
        match self {
            Self::Queued { owned, .. } | Self::Waiting { owned } => *owned,
        }
    }
}
pub(super) type Selection = Result<(u64, Vec<focusview_library::PhotoStamp>), String>;
impl LibraryPanel {
    pub fn can_select_photos(&self) -> bool {
        self.metadata_reservation.is_none()
            && !self.stopping
            && self.photos.is_none()
            && self.photo_result.is_none()
            && self.stamps.is_none()
            && self.stamp_result.is_none()
    }
    pub fn request_photo_stamps(&mut self, filtered: bool) -> Result<(), String> {
        if self.metadata_reservation.is_some()
            || self.stopping
            || self.photos.is_some()
            || self.photo_result.is_some()
            || self.stamps.is_some()
            || self.stamp_result.is_some()
        {
            return Err("Library selection is busy or stopping.".into());
        }
        let filter = filtered.then(|| self.query.clone());
        let owned = self.service.is_none();
        if owned {
            self.activate();
        }
        if self.service.is_none() || !self.enabled {
            return Err(self.status.clone());
        }
        self.stamps = Some(Job::Queued { filter, owned });
        Ok(())
    }
    pub fn take_photo_stamps(&mut self) -> Option<Selection> {
        self.stamp_result.take()
    }
    pub fn cancel_photo_stamps(&mut self) {
        if let Some(job) = self.stamps.take() {
            if job.owned() && !self.visible {
                self.deactivate();
            } else if matches!(job, Job::Waiting { .. })
                && let Some(service) = &self.service
            {
                service.cancel();
            }
        }
        self.stamp_result = None;
    }
    pub(super) fn finish_stamps(&mut self, result: Selection) {
        if let Some(job) = self.stamps.take() {
            self.stamp_result = Some(result);
            if job.owned() && !self.visible {
                self.deactivate();
            }
        }
    }
    pub(super) fn fail_stamps(&mut self, error: &str, fatal: bool) {
        if matches!(self.stamps, Some(Job::Waiting { .. })) || (fatal && self.stamps.is_some()) {
            self.finish_stamps(Err(error.to_owned()));
        }
    }
    pub(super) fn poll_stamps(&mut self) {
        if !self.busy
            && !self.stopping
            && let Some(Job::Queued { filter, owned }) = &self.stamps
        {
            let (filter, owned) = (filter.clone(), *owned);
            self.send(Command::PhotoStamps(filter));
            if self.busy {
                self.stamps = Some(Job::Waiting { owned });
            } else {
                self.finish_stamps(Err(self.status.clone()));
            }
        }
    }
}
