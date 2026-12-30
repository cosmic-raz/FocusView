//! Pause the optional service before an explicit host metadata transaction.
//! No second catalog writer is started until the existing owner and watcher join.
use super::*;
pub(super) struct Reservation {
    enabled: bool,
    watch: bool,
}
impl LibraryPanel {
    #[cfg(test)]
    pub(crate) fn with_catalog(path: PathBuf) -> Self {
        Self {
            catalog_override: Some(path),
            ..Self::default()
        }
    }
    pub fn reserve_metadata(&mut self) -> Result<PathBuf, String> {
        if self.closing
            || self.stopping
            || self.busy
            || self.metadata_reservation.is_some()
            || self.photos.is_some()
            || self.photo_result.is_some()
            || self.stamps.is_some()
            || self.stamp_result.is_some()
        {
            return Err("Wait for the current library operation before saving metadata.".into());
        }
        let path = self.storage_path()?;
        self.metadata_reservation = Some(Reservation {
            enabled: self.enabled,
            watch: self.watch_enabled,
        });
        self.deactivate();
        Ok(path)
    }
    pub fn metadata_ready(&self) -> bool {
        self.metadata_reservation.is_some() && self.service.is_none() && self.watch.is_none()
    }
    pub fn release_metadata(&mut self, resume: bool) {
        let Some(reservation) = self.metadata_reservation.take() else {
            return;
        };
        if !resume || self.closing {
            return;
        }
        if reservation.enabled {
            self.activate();
            if reservation.watch && self.enabled {
                match focusview_library_watch::Monitor::start() {
                    Ok(watch) => {
                        self.watch = Some(watch);
                        self.watch_enabled = true;
                    }
                    Err(error) => self.status = error,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservation_joins_existing_catalog_and_watcher_before_borrow_and_restores_activation() {
        let root = std::env::temp_dir().join(format!(
            "focusview-library-metadata-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("catalog.ron");
        let ctx = egui::Context::default();
        let mut panel = LibraryPanel::with_catalog(path.clone());
        panel.activate();
        let end = Instant::now() + Duration::from_secs(10);
        while panel.busy || panel.query_at.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        panel.watch = Some(focusview_library_watch::Monitor::start().unwrap());
        panel.watch_enabled = true;
        assert_eq!(panel.reserve_metadata().unwrap(), path);
        assert!(!panel.metadata_ready());
        assert!(!panel.can_select_photos());
        assert!(panel.request_photo_paths(1).is_err());
        assert!(panel.request_photo_stamps(false).is_err());
        while !panel.metadata_ready() {
            panel.poll(&ctx);
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(focusview_library::Store::open(path, Limits::default()).is_ok());
        panel.activate();
        assert!(
            panel.service.is_none(),
            "reservation blocks new service admission"
        );
        panel.release_metadata(true);
        assert!(
            panel.service.is_some()
                && panel.enabled
                && panel.watch_enabled
                && panel.watch.is_some()
        );
        panel.guard_close(true);
        while panel.service.is_some() || panel.watch.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(panel.metadata_reservation.is_none());
        let absolute = root.canonicalize().unwrap();
        assert_eq!(
            absolute.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            absolute
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-library-metadata-")
        );
        std::fs::remove_dir_all(absolute).unwrap();
    }
}
