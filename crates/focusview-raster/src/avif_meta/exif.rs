//! Read only the primary-associated EXIF IFD0 orientation. No metadata writes,
//! guessed transforms, unrelated thumbnail properties or unbounded collection.
use super::{BoxView, boxes, take, uint, unique};
const MAX_EXIF: usize = 256 * 1024;
#[cfg(test)]
mod tests;

pub(super) fn verify_no_transform(
    bytes: &[u8],
    meta: &[BoxView<'_>],
    item: u32,
    primary: u32,
) -> Result<(), String> {
    if describes_primary(unique(meta, b"iref")?, item, primary)? {
        no_orientation(&collect(bytes, meta, item)?)?;
    }
    Ok(())
}

fn describes_primary(mut data: &[u8], item: u32, primary: u32) -> Result<bool, String> {
    let version = uint(&mut data, 1)?;
    if version > 1 || uint(&mut data, 3)? != 0 {
        return Err("Unsupported AVIF EXIF reference header".into());
    }
    let size = if version == 0 { 2 } else { 4 };
    let mut found = None;
    for reference in boxes(data)? {
        if &reference.kind != b"cdsc" {
            continue;
        }
        let mut data = reference.data;
        let from = uint(&mut data, size)?;
        let count = uint(&mut data, 2)?;
        if count == 0 || count > 256 {
            return Err("Invalid AVIF EXIF reference count".into());
        }
        let mut targets = std::collections::HashSet::new();
        for _ in 0..count {
            if !targets.insert(uint(&mut data, size)?) {
                return Err("Duplicate AVIF EXIF reference target".into());
            }
        }
        if !data.is_empty() {
            return Err("Trailing AVIF EXIF reference bytes".into());
        }
        if from == item && found.replace(targets.contains(&primary)).is_some() {
            return Err("Duplicate AVIF EXIF reference".into());
        }
    }
    found.ok_or_else(|| "AVIF EXIF item has no verified image association".into())
}

fn number(data: &mut &[u8], size: u8) -> Result<u64, String> {
    Ok(take(data, size as usize)?
        .iter()
        .fold(0, |n, b| (n << 8) | u64::from(*b)))
}

fn collect(bytes: &[u8], meta: &[BoxView<'_>], item: u32) -> Result<Vec<u8>, String> {
    let mut data = unique(meta, b"iloc")?;
    let version = uint(&mut data, 1)?;
    if version > 2 || uint(&mut data, 3)? != 0 {
        return Err("Unsupported AVIF EXIF location header".into());
    }
    let sizes = take(&mut data, 2)?;
    let (offset, length, base, index) = (
        sizes[0] >> 4,
        sizes[0] & 15,
        sizes[1] >> 4,
        if version == 0 { 0 } else { sizes[1] & 15 },
    );
    if [offset, length, base, index]
        .iter()
        .any(|s| ![0, 4, 8].contains(s))
    {
        return Err("Unsupported AVIF EXIF location size".into());
    }
    let count = uint(&mut data, if version == 2 { 4 } else { 2 })?;
    if count > 256 {
        return Err("AVIF EXIF location count exceeds 256".into());
    }
    let mut result = None;
    let mut seen = std::collections::HashSet::new();
    let mut total_extents = 0;
    for _ in 0..count {
        let id = uint(&mut data, if version == 2 { 4 } else { 2 })?;
        if !seen.insert(id) {
            return Err("Duplicate AVIF EXIF item location".into());
        }
        let method = if version == 0 { 0 } else { uint(&mut data, 2)? };
        let reference = uint(&mut data, 2)?;
        let base = number(&mut data, base)?;
        let extents = uint(&mut data, 2)?;
        total_extents += extents;
        if extents > 128 || total_extents > 4096 {
            return Err("AVIF EXIF extent count exceeds budget".into());
        }
        let source = if id == item {
            if reference != 0 || method > 1 || extents == 0 {
                return Err("Unsupported AVIF EXIF item construction".into());
            }
            if method == 0 {
                bytes
            } else {
                unique(meta, b"idat")?
            }
        } else {
            &[]
        };
        let mut output = Vec::new();
        for _ in 0..extents {
            let index = number(&mut data, index)?;
            let offset = number(&mut data, offset)?;
            let length = number(&mut data, length)?;
            if id != item {
                continue;
            }
            if index != 0 || length == 0 || length > MAX_EXIF as u64 {
                return Err("Unsupported or oversized AVIF EXIF extent".into());
            }
            let start = base
                .checked_add(offset)
                .ok_or("AVIF EXIF offset overflow")?;
            let end = start
                .checked_add(length)
                .ok_or("AVIF EXIF extent overflow")?;
            let start = usize::try_from(start).map_err(|_| "AVIF EXIF offset overflow")?;
            let end = usize::try_from(end).map_err(|_| "AVIF EXIF extent overflow")?;
            let extent = source
                .get(start..end)
                .ok_or("AVIF EXIF extent outside source")?;
            if output.len() + extent.len() > MAX_EXIF {
                return Err("AVIF collected EXIF exceeds 256 KiB".into());
            }
            output
                .try_reserve_exact(extent.len())
                .map_err(|_| "AVIF EXIF allocation failed")?;
            output.extend_from_slice(extent);
        }
        if id == item {
            result = Some(output);
        }
    }
    if !data.is_empty() {
        return Err("Trailing AVIF EXIF location bytes".into());
    }
    result.ok_or_else(|| "AVIF EXIF item has no location".into())
}

fn no_orientation(data: &[u8]) -> Result<(), String> {
    let offset = data.get(..4).ok_or("Truncated AVIF EXIF offset")?;
    let offset = u32::from_be_bytes(offset.try_into().unwrap()) as usize;
    let start = offset
        .checked_add(4)
        .ok_or("AVIF EXIF TIFF offset overflow")?;
    let tiff = data.get(start..).ok_or("AVIF EXIF TIFF outside item")?;
    let little = match tiff.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return Err("Unsupported AVIF EXIF TIFF header".into()),
    };
    let read = |at: usize, size: usize| -> Result<u32, String> {
        let bytes = tiff
            .get(at..at.checked_add(size).ok_or("EXIF TIFF offset overflow")?)
            .ok_or("Truncated AVIF EXIF IFD0")?;
        let mut value = 0;
        if little {
            for (i, byte) in bytes.iter().enumerate() {
                value |= u32::from(*byte) << (i * 8);
            }
        } else {
            for byte in bytes {
                value = (value << 8) | u32::from(*byte);
            }
        }
        Ok(value)
    };
    let at = usize::try_from(read(4, 4)?).map_err(|_| "EXIF IFD0 offset overflow")?;
    if at < 8 {
        return Err("Invalid AVIF EXIF IFD0 offset".into());
    }
    let count = read(at, 2)? as usize;
    if count > 1024 {
        return Err("AVIF EXIF IFD0 exceeds 1024 entries".into());
    }
    let end = at
        .checked_add(2 + count * 12)
        .ok_or("EXIF IFD0 table overflow")?;
    read(end, 4)?; // Validate the complete IFD0; no next/sub-IFDs are traversed.
    let mut orientation = None;
    for i in 0..count {
        let at = at + 2 + i * 12;
        if read(at, 2)? != 274 {
            continue;
        }
        if read(at + 2, 2)? != 3 || read(at + 4, 4)? != 1 || orientation.is_some() {
            return Err("Invalid or duplicate AVIF EXIF orientation".into());
        }
        orientation = Some(read(at + 8, 2)?);
    }
    if orientation.is_some_and(|n| n != 1) {
        return Err("AVIF EXIF-only orientation is not normalized".into());
    }
    Ok(())
}
