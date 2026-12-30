//! M5/Phase-2 media-format inventory for still images, animations, video, and audio.
/// Extension recognition only: optional Windows image codecs and on-demand `libmpv-2.dll`
/// are runtime dependent. Never treat extension admission as proof of decodability.
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Native,
    Portable,
    PortableIcon,
    RustJxl,
    RustAvif,
    ManagedWebP,
    OptionalWindows,
    Video,
    Audio,
}

pub const NATIVE: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "bmp", "dib", "tif", "tiff",
];
pub const PORTABLE: &[&str] = &["gif"];
pub const PORTABLE_ICON: &[&str] = &["ico"];
pub const RUST_JXL: &[&str] = &["jxl"];
pub const RUST_AVIF: &[&str] = &["avif"];
pub const MANAGED_WEBP: &[&str] = &["webp"];
pub const OPTIONAL_WINDOWS: &[&str] = &[
    "heic", "heif", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "raf", "rw2",
    "pef", "rwl", "3fr", "erf", "kdc", "mef", "mos", "mrw", "x3f",
];
pub const VIDEO: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "asf", "ts", "m2ts", "mts", "flv", "mpg",
    "mpeg", "ogv", "vob", "mxf", "3gp",
];
pub const AUDIO: &[&str] = &[
    "mp3", "flac", "wav", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wma", "ac3", "eac3", "dts",
    "mka", "aiff", "aif", "alac", "wv", "ape", "dsf", "amr",
];

pub const MEDIA_EXTENSIONS: &[&str] = &[
    // Native still formats
    "jpg", "jpeg", "jpe", "jfif", "png", "bmp", "dib", "tif", "tiff",
    // Portable / managed still & animated formats
    "gif", "webp", "heic", "heif", "avif", "jxl", "ico", // Camera RAW formats
    "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "raf", "rw2", "pef", "rwl",
    "3fr", "erf", "kdc", "mef", "mos", "mrw", "x3f", // Video formats (libmpv)
    "mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "asf", "ts", "m2ts", "mts", "flv", "mpg",
    "mpeg", "ogv", "vob", "mxf", "3gp", // Audio formats (libmpv)
    "mp3", "flac", "wav", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wma", "ac3", "eac3", "dts",
    "mka", "aiff", "aif", "alac", "wv", "ape", "dsf", "amr",
];

pub const ROUTE_SLICES: &[(&[&str], Route)] = &[
    (NATIVE, Route::Native),
    (PORTABLE, Route::Portable),
    (PORTABLE_ICON, Route::PortableIcon),
    (RUST_JXL, Route::RustJxl),
    (RUST_AVIF, Route::RustAvif),
    (MANAGED_WEBP, Route::ManagedWebP),
    (OPTIONAL_WINDOWS, Route::OptionalWindows),
    (VIDEO, Route::Video),
    (AUDIO, Route::Audio),
];

pub fn classify(path: &Path) -> Option<Route> {
    if path
        .file_name()?
        .to_str()?
        .to_ascii_lowercase()
        .starts_with(".focusview-")
    {
        return None; // Ignore incomplete internal staging/export artifacts.
    }
    let ext = path.extension()?.to_str()?;
    for &(list, route) in ROUTE_SLICES {
        if list.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            return Some(route);
        }
    }
    None
}
pub fn browsable(path: &Path) -> bool {
    classify(path).is_some()
}
pub fn audio(path: &Path) -> bool {
    classify(path) == Some(Route::Audio)
}
pub fn video(path: &Path) -> bool {
    classify(path) == Some(Route::Video)
}
pub fn playback(path: &Path) -> bool {
    video(path) || audio(path)
}
pub fn image(path: &Path) -> bool {
    classify(path).is_some_and(|route| !matches!(route, Route::Audio | Route::Video))
}
pub fn native(path: &Path) -> bool {
    matches!(
        classify(path),
        Some(
            Route::Native
                | Route::OptionalWindows
                | Route::RustJxl
                | Route::RustAvif
                | Route::ManagedWebP
        )
    )
}
pub fn optional_codec_message() -> &'static str {
    "A compatible Windows image codec is unavailable or could not decode this file"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn accepted_csharp_image_extensions_route_through_actual_decoder_policy() {
        for ext in NATIVE {
            let p = std::path::PathBuf::from(format!("photo.{}", ext.to_ascii_uppercase()));
            assert_eq!(classify(&p), Some(Route::Native));
            assert!(browsable(&p));
        }
        for ext in OPTIONAL_WINDOWS {
            let p = std::path::PathBuf::from(format!("image.{}", ext.to_ascii_uppercase()));
            assert_eq!(classify(&p), Some(Route::OptionalWindows));
            assert!(browsable(&p));
            assert!(native(&p));
        }
        for ext in PORTABLE {
            let p = std::path::PathBuf::from(format!("anim.{ext}"));
            assert_eq!(classify(&p), Some(Route::Portable));
            assert!(!native(&p));
        }
        for ext in VIDEO {
            let p = std::path::PathBuf::from(format!("video.{ext}"));
            assert_eq!(classify(&p), Some(Route::Video));
            assert!(video(&p) && playback(&p) && browsable(&p) && !image(&p));
        }
    }

    #[test]
    fn incomplete_exports_and_unknown_files_do_not_enter_the_viewer() {
        assert_eq!(classify(Path::new(".focusview-frame-fff.png")), None);
        assert_eq!(classify(Path::new(".FOCUSVIEW-edit-abc.png")), None);
        assert_eq!(classify(Path::new("not_media.txt")), None);
    }

    #[test]
    fn m9_audio_routes_are_browsable_but_not_image_inputs() {
        for ext in AUDIO {
            let path = std::path::PathBuf::from(format!("track.{}", ext.to_uppercase()));
            assert!(audio(&path) && playback(&path) && browsable(&path));
            assert!(!native(&path) && !image(&path) && !video(&path));
        }
        assert!(!browsable(Path::new(".focusview-test.mp3")));
    }

    #[test]
    fn extended_audio_and_video_routes_match_library_and_saved_sessions() {
        use crate::audio_sessions::{Repeat, Session};
        let folder = std::env::temp_dir().join("focusview-phase2-route-policy");
        let tracks: Vec<_> = ["ogg", "opus", "ac3", "eac3", "dts", "mka", "aiff", "dsf"]
            .iter()
            .map(|ext| folder.join(format!("track.{}", ext.to_uppercase())))
            .collect();
        let policy = crate::library_jobs::policy();
        for path in &tracks {
            assert_eq!(classify(path), Some(Route::Audio));
            assert!(playback(path) && browsable(path) && !image(path));
            assert!(policy.audio.iter().any(|ext| {
                path.extension()
                    .unwrap()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(ext)
            }));
            assert!(policy.extensions.iter().any(|ext| {
                path.extension()
                    .unwrap()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(ext)
            }));
        }
        for vext in ["mkv", "webm", "ts", "flv", "mpg", "ogv", "vob", "mxf"] {
            let vpath = folder.join(format!("clip.{vext}"));
            assert_eq!(classify(&vpath), Some(Route::Video));
            assert!(policy.video.iter().any(|e| e.eq_ignore_ascii_case(vext)));
        }
        let session = Session {
            version: 1,
            folder,
            tracks: tracks.clone(),
            current: tracks[2].clone(),
            position_ms: 1234,
            volume: 1.25,
            muted: false,
            rate: 1.25,
            repeat: Repeat::Off,
            equalizer: [0; 10],
        };
        assert!(session.valid());
        assert_eq!(session.resolve(&tracks), Some((tracks, 2, 1234)));
        assert!(!browsable(Path::new(".focusview-temp.opus")));
    }

    #[test]
    fn file_dialog_inventory_and_all_route_slices_never_diverge_or_duplicate() {
        let mut route_union = HashSet::new();
        for &(slice, expected_route) in ROUTE_SLICES {
            assert!(!slice.is_empty());
            for &ext in slice {
                assert!(
                    route_union.insert(ext),
                    "duplicate extension '{ext}' across ROUTE_SLICES"
                );
                assert!(
                    MEDIA_EXTENSIONS.contains(&ext),
                    "missing dialog extension '{ext}' in MEDIA_EXTENSIONS"
                );
                assert_eq!(
                    classify(Path::new(&format!("fixture.{ext}"))),
                    Some(expected_route)
                );
            }
        }
        let mut dialog_set = HashSet::new();
        for &ext in MEDIA_EXTENSIONS {
            assert!(
                dialog_set.insert(ext),
                "duplicate extension '{ext}' in MEDIA_EXTENSIONS"
            );
            assert!(
                route_union.contains(ext),
                "MEDIA_EXTENSIONS contains unclassified extension '{ext}'"
            );
        }
        assert_eq!(route_union.len(), dialog_set.len());
    }
}
