//! Explicit read-only integrity facts for metadata edits. Native access lives in
//! the codec leaf; the caller owns strong source proof and transaction lifetime.
use crate::{Result, check};
use image::{ColorType, ExtendedColorType, ImageDecoder, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::BufReader, path::Path, sync::atomic::AtomicBool};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Integrity {
    pub size: [u32; 2],
    pub stored_color: ColorType,
    pub original_color: ExtendedColorType,
    pub orientation: u8,
    pub icc_sha256: Option<[u8; 32]>,
    /// Straight RGBA16, stored axes, no color management. Low sample bits and
    /// hidden colors are compared, with one source buffer alive at a time.
    pub pixels_sha256: [u8; 32],
}
const MAX_PIXELS_BYTES: u64 = 256 * 1024 * 1024;
pub(super) fn pixel_bytes(size: [u32; 2]) -> Result<u64> {
    let bytes = u64::from(size[0])
        .checked_mul(u64::from(size[1]))
        .and_then(|v| v.checked_mul(8))
        .ok_or("Metadata pixel verification dimensions overflow; the original is unchanged.")?;
    if size.contains(&0) || bytes > MAX_PIXELS_BYTES {
        return Err("Metadata pixel verification exceeds the256MiB RGBA16 budget; the original is unchanged.".into());
    }
    Ok(bytes)
}

/// Header facts plus full native samples. No write, cache, worker or network is
/// started here. The caller MUST bracket this snapshot with its strong digest/
/// object guard; successful path-based decoding alone does not reserve a source.
pub fn capture(path: &Path, cancel: &AtomicBool) -> Result<Integrity> {
    check(cancel)?;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let lstat = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !path.is_absolute()
        || !lstat.is_file()
        || lstat.file_attributes() & 4 != 0
        || focusview_file_identity::is_reparse_or_link(path, &lstat)
        || lstat.len() > 512 * 1024 * 1024
    {
        return Err("Metadata integrity needs a bounded ordinary image source.".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    if lstat.file_attributes() & focusview_file_identity::FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0 {
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file()
        || metadata.file_attributes() & 4 != 0
        || focusview_file_identity::is_file_reparse_or_link(&file, &metadata)
        || metadata.len() > 512 * 1024 * 1024
    {
        return Err("Metadata integrity needs a bounded ordinary image source.".into());
    }
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Tiff | ImageFormat::Bmp)
    ) {
        return Err(
            "Metadata integrity is not available for this image format; the original is unchanged."
                .into(),
        );
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_PIXELS_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let size = [decoder.dimensions().0, decoder.dimensions().1];
    pixel_bytes(size)?;
    let stored_color = decoder.color_type();
    let original_color = decoder.original_color_type();
    if !matches!(
        original_color,
        ExtendedColorType::L8
            | ExtendedColorType::La8
            | ExtendedColorType::Rgb8
            | ExtendedColorType::Rgba8
            | ExtendedColorType::L16
            | ExtendedColorType::La16
            | ExtendedColorType::Rgb16
            | ExtendedColorType::Rgba16
    ) {
        return Err("Metadata integrity cannot prove preservation of these original channels or packed samples.".into());
    }
    if !matches!(
        stored_color,
        ColorType::L8
            | ColorType::La8
            | ColorType::Rgb8
            | ColorType::Rgba8
            | ColorType::L16
            | ColorType::La16
            | ColorType::Rgb16
            | ColorType::Rgba16
    ) {
        return Err("Metadata integrity cannot prove preservation of these sample types.".into());
    }
    let orientation = decoder.orientation().map_err(|e| e.to_string())?.to_exif();
    let icc = decoder.icc_profile().map_err(|e| e.to_string())?;
    check(cancel)?;
    let icc_sha256 = match icc {
        Some(icc) => {
            if icc.len() > crate::profile::MAX_ICC {
                return Err("Metadata integrity profile exceeds4MiB.".into());
            }
            Some(Sha256::digest(&icc).into())
        }
        None => None,
    };
    drop(decoder);
    let (native_size, pixels_sha256) = crate::windows_codec::integrity_pixels(path, cancel)?;
    if native_size != size {
        return Err("Native and container metadata integrity dimensions disagree.".into());
    }
    check(cancel)?;
    Ok(Integrity {
        size,
        stored_color,
        original_color,
        orientation,
        icc_sha256,
        pixels_sha256,
    })
}

#[cfg(test)]
#[path = "metadata_integrity_tests.rs"]
mod tests;
