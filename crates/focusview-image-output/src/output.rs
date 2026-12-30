use crate::{Result, Source, check};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
static NONCE: AtomicU64 = AtomicU64::new(0);
pub struct Destination {
    path: PathBuf,
}
fn ordinary_parent(parent: &Path) -> Result<()> {
    for ancestor in parent.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).map_err(|e| e.to_string())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("Image output needs an ordinary existing folder.".into());
        }
        if focusview_file_identity::is_reparse_or_link(ancestor, &metadata) {
            return Err("Image output does not follow reparse points.".into());
        }
    }
    Ok(())
}
impl Destination {
    /// Admit before expensive work; publication still refuses a later collision.
    pub fn new(path: &Path) -> Result<Self> {
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            return Err("Save a copy to a new absolute PNG filename.".into());
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("PNG filename is missing or unsupported")?;
        if name.encode_utf16().count() > 255
            || name.ends_with(['.', ' '])
            || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        {
            return Err("PNG filename contains an unsupported character, length or ending.".into());
        }
        let stem = name.split('.').next().unwrap().to_ascii_uppercase();
        if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err("Reserved PNG filename; choose another name.".into());
        }
        let parent = path.parent().ok_or("Output folder missing")?;
        ordinary_parent(parent)?;
        let path = parent
            .canonicalize()
            .map_err(|e| e.to_string())?
            .join(path.file_name().unwrap());
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                return Err(
                    "That destination exists. Choose a new filename; nothing was overwritten."
                        .into(),
                );
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        Ok(Self { path })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}
struct Stage {
    dir: PathBuf,
    file: PathBuf,
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.dir);
    }
}
struct Writer<'a> {
    file: fs::File,
    cancel: &'a AtomicBool,
    written: u64,
}
impl Write for Writer<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        check(self.cancel).map_err(io::Error::other)?;
        if self
            .written
            .checked_add(bytes.len() as u64)
            .is_none_or(|n| n > 512 * 1024 * 1024)
        {
            return Err(io::Error::other(
                "PNG exceeds the 512 MiB encoded-output budget",
            ));
        }
        let n = self.file.write(bytes)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
pub(crate) fn publish(
    source: &Source,
    target: Destination,
    size: [u32; 2],
    rgba: &[u8],
    cancel: &AtomicBool,
) -> Result<[u32; 2]> {
    check(cancel)?;
    let pixels = u64::from(size[0]) * u64::from(size[1]);
    if size.contains(&0)
        || size.iter().any(|&n| n > 65535)
        || pixels > 100_000_000
        || pixels * 4 != rgba.len() as u64
    {
        return Err("Invalid or oversized PNG dimensions/bytes (100 MP limit).".into());
    }
    source.verify(cancel)?;
    let parent = target.path.parent().ok_or("Output folder missing")?;
    ordinary_parent(parent)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = parent.join(format!(
        ".focusview-image-copy-{}-{stamp}-{}.tmp",
        std::process::id(),
        NONCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let stage = Stage {
        file: dir.join("rendered.png"),
        dir,
    };
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&stage.file)
        .map_err(|e| e.to_string())?;
    let mut writer = Writer {
        file,
        cancel,
        written: 0,
    };
    {
        let mut encoder = png::Encoder::new(&mut writer, size[0], size[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut png = encoder.write_header().map_err(|e| e.to_string())?;
        png.write_image_data(rgba).map_err(|e| e.to_string())?;
        png.finish().map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())?;
    writer.file.sync_all().map_err(|e| e.to_string())?;
    drop(writer);
    check(cancel)?;
    source.verify(cancel)?;
    ordinary_parent(parent)?;
    publish_no_overwrite(&stage.file, &target.path).map_err(|e| {
        format!("Cannot publish a new PNG copy; existing destination preserved: {e}")
    })?;
    Ok(size)
}

fn publish_no_overwrite(staged: &Path, target: &Path) -> io::Result<()> {
    match fs::hard_link(staged, target) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(err)
            if matches!(err.raw_os_error(), Some(1 | 17 | 50))
                || err.kind() == io::ErrorKind::Unsupported =>
        {
            focusview_file_identity::move_file_no_replace(staged, target)
        }
        Err(err) => Err(err),
    }
}

#[cfg(all(test, windows))]
mod move_fallback_tests {
    use super::*;
    #[test]
    fn move_file_no_replace_publishes_new_file_and_refuses_existing_destination() {
        let dir = std::env::temp_dir().join(format!(
            "focusview-move-fallback-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let staged = dir.join("staged.png");
        let target = dir.join("target.png");
        fs::write(&staged, b"new-image").unwrap();
        focusview_file_identity::move_file_no_replace(&staged, &target).unwrap();
        assert!(!staged.exists());
        assert_eq!(fs::read(&target).unwrap(), b"new-image");

        let second = dir.join("second.png");
        fs::write(&second, b"must-not-overwrite").unwrap();
        assert!(focusview_file_identity::move_file_no_replace(&second, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"new-image");
        assert_eq!(fs::read(&second).unwrap(), b"must-not-overwrite");
        fs::remove_dir_all(&dir).unwrap();
    }
}
