//! Route camera containers to installed Windows RAW, never a TIFF thumbnail.
//! Bounded IFD0 inspection only; this does not decode sensor data or follow IFDs.
use crate::{Result, check};
use image::ImageFormat;
use std::{
    io::{Read, Seek},
    path::Path,
    sync::atomic::AtomicBool,
};

fn named_raw(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        [
            "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "raf", "rw2", "pef",
            "rwl", "3fr", "erf", "kdc", "mef", "mos", "mrw", "x3f",
        ]
        .iter()
        .any(|ext| e.eq_ignore_ascii_case(ext))
    })
}

pub(super) fn route(
    input: &mut (impl Read + Seek),
    header: &[u8],
    length: u64,
    path: &Path,
    format: Option<ImageFormat>,
    cancel: &AtomicBool,
) -> Result<crate::tiff_meta::Metadata> {
    check(cancel)?;
    if format.is_some_and(|f| f != ImageFormat::Tiff) {
        return Ok(Default::default());
    }
    if format == Some(ImageFormat::Tiff)
        || matches!(header.get(..4), Some(b"II\x2a\x00" | b"MM\x00\x2a"))
    {
        let mut metadata = crate::tiff_meta::inspect(input, header, length, cancel)?;
        if named_raw(path) && !metadata.raw {
            if metadata.icc.is_some() {
                return Err("RAW-named TIFF ICC input has no accepted RAW marker; use a correctly named TIFF copy".into());
            }
            metadata.raw = true;
        }
        return Ok(metadata);
    }
    if named_raw(path) {
        return Ok(crate::tiff_meta::Metadata {
            raw: true,
            icc: None,
        });
    }
    Ok(Default::default())
}

#[cfg(test)]
mod tests;
