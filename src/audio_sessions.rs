//! Bounded, versioned folder-scoped audio bookmarks with case-insensitive Windows
//! path normalization and rename relocation. No file discovery or disk I/O.
use crate::live_folder::{path_key, same_path};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

pub const MAX_TRACKS: usize = 1024;
const MAX_SESSIONS: usize = 8;
const MAX_PATH_BYTES: usize = 4096;
const MAX_SESSION_BYTES: usize = 128 * 1024;
pub const MAX_POSITION_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub folder: PathBuf,
    pub tracks: Vec<PathBuf>,
    pub current: PathBuf,
    pub position_ms: u64,
    /// Linear volume fraction `0.0..=1.5` (`0%..=150%`).
    pub volume: f64,
    pub muted: bool,
    pub rate: f64,
    pub repeat: Repeat,
    #[serde(default)]
    pub equalizer: [i8; 10],
}

fn path_size(p: &Path) -> Option<usize> {
    let text = p.to_str()?;
    (!text.contains('\0') && p.is_absolute() && text.len() <= MAX_PATH_BYTES).then_some(text.len())
}

fn is_within_or_same_folder(path: &Path, old_root: &Path) -> Option<PathBuf> {
    let p_key = path_key(path);
    let root_key = path_key(old_root);
    if p_key == root_key {
        return Some(PathBuf::new());
    }
    let sep = u16::from(b'\\');
    if p_key.len() > root_key.len()
        && p_key.starts_with(&root_key)
        && p_key.get(root_key.len()) == Some(&sep)
    {
        // Reconstruct relative suffix from components after old_root.
        let tail_utf16 = &p_key[root_key.len() + 1..];
        let tail = String::from_utf16_lossy(tail_utf16);
        // Preserve original file_name casing when relocating direct child files.
        if !tail.contains('\\')
            && let Some(name) = path.file_name()
        {
            return Some(PathBuf::from(name));
        }
        return Some(PathBuf::from(tail));
    }
    None
}

impl Session {
    pub fn valid(&self) -> bool {
        if self.version != 1
            || self.tracks.is_empty()
            || self.tracks.len() > MAX_TRACKS
            || self.position_ms > MAX_POSITION_MS
            || !self.volume.is_finite()
            || !(0.0..=1.5).contains(&self.volume)
            || !self.rate.is_finite()
            || !(0.25..=4.0).contains(&self.rate)
            || self.equalizer.iter().any(|&g| !(-12..=12).contains(&g))
        {
            return false;
        }
        let Some(mut bytes) = path_size(&self.folder) else {
            return false;
        };
        let Some(current_bytes) = path_size(&self.current) else {
            return false;
        };
        bytes += current_bytes;
        let mut seen = HashSet::with_capacity(self.tracks.len());
        let mut has_current = false;
        for path in &self.tracks {
            let Some(n) = path_size(path) else {
                return false;
            };
            bytes += n;
            if bytes > MAX_SESSION_BYTES
                || !path.parent().is_some_and(|p| same_path(p, &self.folder))
                || !crate::m5_formats::audio(path)
                || !seen.insert(path_key(path))
            {
                return false;
            }
            has_current |= same_path(path, &self.current);
        }
        has_current
    }

    /// Resolves only against the already admitted folder inventory using case-insensitive
    /// normalized Windows path keys, returning the canonical `PathBuf` spellings from `files`.
    pub fn resolve(&self, files: &[PathBuf]) -> Option<(Vec<PathBuf>, usize, u64)> {
        if !self.valid() {
            return None;
        }
        let mut available: HashMap<Vec<u16>, &PathBuf> = HashMap::with_capacity(files.len());
        for f in files {
            available.entry(path_key(f)).or_insert(f);
        }
        let mut tracks = Vec::with_capacity(self.tracks.len());
        let mut seen = HashSet::new();
        for stored in &self.tracks {
            let key = path_key(stored);
            if let Some(&actual) = available.get(&key)
                && seen.insert(key)
            {
                tracks.push(actual.clone());
            }
        }
        if tracks.is_empty() {
            return None;
        }
        let current = tracks.iter().position(|p| same_path(p, &self.current));
        Some((
            tracks,
            current.unwrap_or(0),
            if current.is_some() {
                self.position_ms
            } else {
                0
            },
        ))
    }

    fn relocate(&mut self, old: &Path, new: &Path) {
        if same_path(&self.folder, old) {
            self.folder = new.to_path_buf();
            for track in &mut self.tracks {
                if let Some(rel) = is_within_or_same_folder(track, old) {
                    *track = new.join(rel);
                }
            }
            if let Some(rel) = is_within_or_same_folder(&self.current, old) {
                self.current = new.join(rel);
            }
            return;
        }
        if let Some(rel_folder) = is_within_or_same_folder(&self.folder, old) {
            let new_folder = new.join(rel_folder);
            for track in &mut self.tracks {
                if let Some(name) = track.file_name().map(PathBuf::from) {
                    *track = new_folder.join(name);
                }
            }
            if let Some(name) = self.current.file_name().map(PathBuf::from) {
                self.current = new_folder.join(name);
            }
            self.folder = new_folder;
            return;
        }
        for track in &mut self.tracks {
            if same_path(track, old) {
                *track = new.to_path_buf();
            }
        }
        if same_path(&self.current, old) {
            self.current = new.to_path_buf();
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sessions {
    entries: Vec<Session>,
}

impl Sessions {
    pub fn sanitize(&mut self) {
        let mut seen = HashSet::new();
        self.entries
            .retain(|s| s.valid() && seen.insert(path_key(&s.folder)));
        self.entries.truncate(MAX_SESSIONS);
    }

    pub fn get(&self, folder: &Path) -> Option<&Session> {
        self.entries.iter().find(|s| same_path(&s.folder, folder))
    }

    pub fn save(&mut self, session: Session) -> Result<(), &'static str> {
        if !session.valid() {
            return Err("Playlist exceeds saved-session limits or contains invalid paths.");
        }
        if self.entries.len() >= MAX_SESSIONS && self.get(&session.folder).is_none() {
            return Err("Eight saved sessions already exist. Forget one before saving another.");
        }
        self.entries
            .retain(|s| !same_path(&s.folder, &session.folder));
        self.entries.insert(0, session);
        Ok(())
    }

    pub fn forget(&mut self, folder: &Path) {
        self.entries.retain(|s| !same_path(&s.folder, folder));
    }

    pub fn relocate(&mut self, old: &Path, new: &Path) {
        if !old.is_absolute() || !new.is_absolute() || same_path(old, new) {
            return;
        }
        for entry in &mut self.entries {
            entry.relocate(old, new);
        }
        self.sanitize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Session {
        let folder = std::env::temp_dir().join("focusview-audio-bookmark-policy");
        let tracks = vec![
            folder.join("a.wav"),
            folder.join("b.mp3"),
            folder.join("c.flac"),
        ];
        Session {
            version: 1,
            folder,
            current: tracks[1].clone(),
            tracks,
            position_ms: 12345,
            volume: 0.3,
            muted: true,
            rate: 2.,
            repeat: Repeat::One,
            equalizer: [0; 10],
        }
    }

    #[test]
    fn m9_b3_roundtrip_and_missing_current() {
        let s = fixture();
        let mut store = Sessions::default();
        store.save(s.clone()).unwrap();
        let raw = ron::to_string(&store).unwrap();
        let mut read: Sessions = ron::from_str(&raw).unwrap();
        read.sanitize();
        assert_eq!(store, read);
        let (tracks, cursor, pos) = s.resolve(&s.tracks).unwrap();
        assert_eq!(tracks, s.tracks);
        assert_eq!((cursor, pos), (1, 12345));
        let (tracks, cursor, pos) = s.resolve(&[s.tracks[2].clone()]).unwrap();
        assert_eq!(tracks, vec![s.tracks[2].clone()]);
        assert_eq!((cursor, pos), (0, 0));
        assert!(s.resolve(&[]).is_none());
        read.forget(&s.folder);
        assert!(read.get(&s.folder).is_none());
    }

    #[test]
    fn case_insensitive_windows_paths_and_extended_prefixes_match_and_relocate() {
        let upper_folder = PathBuf::from(r"C:\Music\FocusViewAlbum");
        let lower_folder = PathBuf::from(r"c:\music\focusviewalbum\");
        let verbatim_folder = PathBuf::from(r"\\?\C:\Music\FocusViewAlbum");

        let s = Session {
            version: 1,
            folder: upper_folder.clone(),
            tracks: vec![
                PathBuf::from(r"c:\music\focusviewalbum\01-Intro.FLAC"),
                PathBuf::from(r"\\?\C:\Music\FocusViewAlbum\02-Main.mp3"),
            ],
            current: PathBuf::from(r"C:\MUSIC\FOCUSVIEWALBUM\02-main.MP3"),
            position_ms: 9876,
            volume: 1.4,
            muted: false,
            rate: 1.25,
            repeat: Repeat::All,
            equalizer: [4, 3, 0, 0, 0, 0, 0, 0, 2, 2],
        };
        assert!(
            s.valid(),
            "mixed-case & verbatim Windows paths must validate"
        );

        let mut store = Sessions::default();
        store.save(s).unwrap();
        assert!(store.get(&lower_folder).is_some());
        assert!(store.get(&verbatim_folder).is_some());

        let disk_files = vec![
            PathBuf::from(r"C:\Music\FocusViewAlbum\01-Intro.flac"),
            PathBuf::from(r"C:\Music\FocusViewAlbum\02-Main.mp3"),
        ];
        let (resolved, cursor, pos) = store
            .get(&lower_folder)
            .unwrap()
            .resolve(&disk_files)
            .expect("case-insensitive resolve");
        assert_eq!(resolved, disk_files);
        assert_eq!((cursor, pos), (1, 9876));

        // Relocate a single renamed track (case-insensitively).
        store.relocate(
            Path::new(r"c:\music\focusviewalbum\02-main.mp3"),
            Path::new(r"C:\Music\FocusViewAlbum\02-Finale.mp3"),
        );
        assert_eq!(
            store.get(&upper_folder).unwrap().current,
            PathBuf::from(r"C:\Music\FocusViewAlbum\02-Finale.mp3")
        );

        // Relocate the entire album folder.
        let moved_folder = PathBuf::from(r"C:\Music\RenamedAlbum");
        store.relocate(&lower_folder, &moved_folder);
        assert!(store.get(&upper_folder).is_none());
        let relocated = store.get(&moved_folder).expect("relocated folder session");
        assert_eq!(
            relocated.current,
            PathBuf::from(r"C:\Music\RenamedAlbum\02-Finale.mp3")
        );
        assert_eq!(relocated.equalizer[0], 4);
    }

    #[test]
    fn m9_b3_capacity_does_not_evict_existing_saved_session() {
        let mut store = Sessions::default();
        let sample = fixture();
        for i in 0..MAX_SESSIONS {
            let folder = sample.folder.join(i.to_string());
            let current = folder.join("01.wav");
            store
                .save(Session {
                    folder,
                    tracks: vec![current.clone()],
                    current,
                    ..sample.clone()
                })
                .unwrap();
        }
        assert!(store.save(sample.clone()).is_err());
        assert_eq!(store.entries.len(), MAX_SESSIONS);
        let first = store.entries[0].folder.clone();
        store.forget(&first);
        store.save(sample.clone()).unwrap();
        assert_eq!(store.get(&sample.folder), Some(&sample));
    }

    #[test]
    fn m9_b3_rejects_unsafe_or_future_session() {
        let s = fixture();
        let dup_case = s.current.to_string_lossy().to_uppercase().into();
        for bad in [
            Session {
                version: 2,
                ..s.clone()
            },
            Session {
                volume: f64::NAN,
                ..s.clone()
            },
            Session {
                volume: 1.6,
                ..s.clone()
            },
            Session {
                position_ms: u64::MAX,
                ..s.clone()
            },
            Session {
                rate: 99.,
                ..s.clone()
            },
            Session {
                tracks: vec![PathBuf::from("relative.wav")],
                ..s.clone()
            },
            Session {
                tracks: vec![s.current.clone(), dup_case],
                ..s.clone()
            },
            Session {
                tracks: vec![s.current.clone(), s.folder.join("image.png")],
                ..s.clone()
            },
        ] {
            assert!(!bad.valid());
            assert!(Sessions::default().save(bad).is_err());
        }
    }
}
