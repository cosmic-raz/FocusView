//! HEIF admission precedes the shared, lazy installed Windows decoder.
use crate::{Result, check, decode::Raster};
use std::{path::Path, sync::atomic::AtomicBool};

pub(super) fn decode(path: &Path, cancel: &AtomicBool) -> Result<Raster> {
    check(cancel)?;
    crate::heif::validate_windows_color(&crate::heif::read_metadata(path)?)?;
    crate::windows_codec::decode(path, cancel, "HEIF")
}
