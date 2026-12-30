//! Bounded, move-only GPU texture residency cache.
//!
//! Retains a few previously displayed textures so back/forward navigation
//! can reuse a GPU allocation. This is distinct from the decoder's CPU cache.
//! Storage owns one TextureHandle per entry; callers own the currently
//! presented texture. File signatures are compared after asynchronous
//! validation, not by blocking the UI thread on filesystem metadata.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const GPU_CACHE_BUDGET_BYTES: usize = 64 * 1024 * 1024;

struct Entry<T> {
    value: T,
    bytes: usize,
    touched: u64,
}

/// A cache of prior (not current) presented frames.
/// Accounting is for estimated RGBA texture payloads, not total driver/GPU memory.
pub struct RecentFrames<T> {
    entries: HashMap<PathBuf, Entry<T>>,
    budget: usize,
    used: usize,
    clock: u64,
}

impl<T> RecentFrames<T> {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget,
            used: 0,
            clock: 0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.used = 0;
    }

    pub fn invalidate(&mut self, stale: impl Fn(&Path) -> bool) {
        let paths: Vec<_> = self.entries.keys().filter(|p| stale(p)).cloned().collect();
        for path in paths {
            self.take(&path);
        }
    }

    pub fn take(&mut self, path: &Path) -> Option<T> {
        let entry = self.entries.remove(path)?;
        self.used = self.used.saturating_sub(entry.bytes);
        Some(entry.value)
    }

    pub fn insert(&mut self, path: PathBuf, bytes: usize, value: T) {
        self.take(&path);
        if bytes > self.budget {
            return;
        }
        while self.used.saturating_add(bytes) > self.budget {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(key, _)| key.clone());
            let Some(key) = oldest else { break };
            self.take(&key);
        }
        self.clock = self.clock.wrapping_add(1);
        self.used += bytes;
        self.entries.insert(
            path,
            Entry {
                value,
                bytes,
                touched: self.clock,
            },
        );
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.used
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisiting_an_image_reuses_its_frame() {
        let mut cache = RecentFrames::new(100);
        cache.insert("photo1".into(), 30, 14);
        cache.insert("photo2".into(), 50, 27);
        assert_eq!(cache.take(Path::new("photo1")), Some(14));
        assert_eq!(cache.bytes(), 50);
        assert_eq!(cache.take(Path::new("photo2")), Some(27));
        assert_eq!(cache.bytes(), 0);
    }

    #[test]
    fn least_recently_presented_frame_evicted_at_budget() {
        let mut cache = RecentFrames::new(70);
        cache.insert("one".into(), 30, "one");
        cache.insert("two".into(), 30, "two");
        // Move "one" to the newest position (mimics re-presentation).
        let one = cache.take(Path::new("one")).unwrap();
        cache.insert("one".into(), 30, one);
        cache.insert("three".into(), 30, "three");
        assert_eq!(cache.take(Path::new("two")), None);
        assert_eq!(cache.take(Path::new("one")), Some("one"));
        assert_eq!(cache.take(Path::new("three")), Some("three"));
    }

    #[test]
    fn oversized_textures_are_not_retained() {
        let mut cache = RecentFrames::new(20);
        cache.insert("small".into(), 10, 1);
        cache.insert("large".into(), 50, 2);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.take(Path::new("large")), None);
        assert_eq!(cache.take(Path::new("small")), Some(1));
    }

    #[test]
    fn clearing_releases_every_cached_frame() {
        let mut cache = RecentFrames::new(100);
        cache.insert("one".into(), 30, 1);
        cache.insert("two".into(), 30, 2);
        cache.clear();
        assert_eq!(cache.bytes(), 0);
        assert_eq!(cache.len(), 0);
    }
}
