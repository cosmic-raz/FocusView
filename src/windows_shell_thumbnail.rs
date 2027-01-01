//! Pinned reference's Windows ListView thumbnail contract, on the owned worker.
//! No WinRT object or borrowed pixels escape. Submitted operations drain before
//! cancellation discards their results, including the bitmap pixel operation.
use super::{Apartment, ReadStream, await_local, decode_stream};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Storage::{
        FileProperties::{ThumbnailMode, ThumbnailOptions, ThumbnailType},
        StorageFile,
        Streams::IRandomAccessStream,
    },
    core::Interface,
};

pub struct ShellThumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
pub fn decode(
    path: &Path,
    edge: u32,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<ShellThumbnail>, String> {
    let _apartment = Apartment::enter()?;
    decode_mode_in_apartment(path, edge, false, cancelled)
}
pub fn decode_in_apartment(
    path: &Path,
    edge: u32,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<ShellThumbnail>, String> {
    decode_mode_in_apartment(path, edge, false, cancelled)
}
pub fn decode_audio_art(
    path: &Path,
    edge: u32,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<ShellThumbnail>, String> {
    let _apartment = Apartment::enter()?;
    decode_mode_in_apartment(path, edge, true, cancelled)
}
pub fn decode_audio_art_in_apartment(
    path: &Path,
    edge: u32,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<ShellThumbnail>, String> {
    decode_mode_in_apartment(path, edge, true, cancelled)
}
fn decode_mode_in_apartment(
    path: &Path,
    edge: u32,
    audio_art: bool,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<ShellThumbnail>, String> {
    if cancelled() {
        return Ok(None);
    }
    if edge == 0 || edge > 256 {
        return Err("Invalid browser thumbnail edge".into());
    }
    let cloud_only = super::is_cloud_placeholder_or_offline(path);
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut timed_cancel = || cancelled() || Instant::now() >= deadline;
    let Some(file) = await_local(
        StorageFile::GetFileFromPathAsync(&crate::native_shell::storage_path(path)?)
            .map_err(|e| e.to_string())?,
        &mut timed_cancel,
    )?
    else {
        if Instant::now() >= deadline {
            return Err("Windows thumbnail request timed out".into());
        }
        return Ok(None);
    };
    let options = if cloud_only {
        ThumbnailOptions::UseCurrentScale | ThumbnailOptions::ReturnOnlyIfCached
    } else {
        ThumbnailOptions::UseCurrentScale
    };
    let Some(thumbnail) = await_local(
        file.GetThumbnailAsync(
            if audio_art {
                ThumbnailMode::MusicView
            } else {
                ThumbnailMode::ListView
            },
            edge,
            options,
        )
        .map_err(|e| e.to_string())?,
        &mut timed_cancel,
    )?
    else {
        if Instant::now() >= deadline {
            return Err("Windows thumbnail request timed out".into());
        }
        return Ok(None);
    };
    if audio_art && thumbnail.Type().ok() != Some(ThumbnailType::Image) {
        return Ok(None);
    }
    let stream = ReadStream(
        thumbnail
            .cast::<IRandomAccessStream>()
            .map_err(|e| e.to_string())?,
    );
    if stream.0.Size().map_err(|e| e.to_string())? > 8 * 1024 * 1024 {
        return Err("Windows thumbnail exceeds the stream budget".into());
    }
    let Some(pixels) = decode_stream(&stream.0, edge, 4_194_304, false, &mut timed_cancel)? else {
        if Instant::now() >= deadline {
            return Err("Windows thumbnail stream decode timed out".into());
        }
        return Ok(None);
    };
    Ok(Some(ShellThumbnail {
        width: pixels.width,
        height: pixels.height,
        rgba: pixels.rgba,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_preview_is_bounded_preserves_source_and_releases_native_handles() {
        let root = std::env::temp_dir().join(format!(
            "fv-shell-thumb-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("owned-\u{09ac}\u{09be}\u{0982}\u{09b2}\u{09be}.png");
        let color = [12u8, 34, 56, 255];
        image::RgbaImage::from_pixel(600, 360, image::Rgba(color))
            .save(&path)
            .unwrap();
        let original = std::fs::read(&path).unwrap();
        let source = path.clone();
        let preview = std::thread::spawn(move || decode(&source, 256, || false))
            .join()
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(preview.width > 0 && preview.height > 0);
        assert!(preview.width <= 256 && preview.height <= 256);
        assert_eq!(
            preview.rgba.len(),
            preview.width as usize * preview.height as usize * 4
        );
        assert!(
            preview
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| (0..3).all(|i| p[i].abs_diff(color[i]) <= 3)),
            "Shell returned no authored image pixels"
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let renamed = root.join("owned-renamed.png");
        std::fs::rename(&path, &renamed).expect("native thumbnail handles must have released");
        assert!(decode(&path, 256, || true).unwrap().is_none());
        std::fs::remove_file(renamed).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
