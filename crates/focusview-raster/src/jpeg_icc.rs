//! Bounded APP2 ICC collection. Broken declarations cannot become unmanaged RGB.
//! Metadata only: this neither decodes JPEG pixels nor scans entropy-coded data.
use crate::{Result, check, profile::MAX_ICC};
use std::sync::atomic::AtomicBool;

pub(super) fn extract(encoded: &[u8], cancel: &AtomicBool) -> Result<Option<Vec<u8>>> {
    check(cancel)?;
    if !encoded.starts_with(b"\xff\xd8") {
        return Err("Invalid JPEG metadata source".into());
    }
    let mut parts = [None; 256];
    let mut count = 0u8;
    let mut size = 0usize;
    let mut at = 2;
    loop {
        check(cancel)?;
        if encoded.get(at) != Some(&0xff) {
            return Err("Truncated or invalid JPEG metadata marker".into());
        }
        while encoded.get(at) == Some(&0xff) {
            at += 1;
        }
        let marker = *encoded.get(at).ok_or("Truncated JPEG marker")?;
        at += 1;
        if matches!(marker, 0xda | 0xd9) {
            break;
        }
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            continue;
        }
        let length = encoded
            .get(at..at + 2)
            .ok_or("Truncated JPEG segment size")?;
        let length = usize::from(u16::from_be_bytes(length.try_into().unwrap()));
        if length < 2 {
            return Err("Invalid JPEG segment size".into());
        }
        let payload = encoded
            .get(at + 2..at + length)
            .ok_or("Truncated JPEG segment")?;
        at += length;
        if marker != 0xe2 || !payload.starts_with(b"ICC_PROFILE\0") {
            continue;
        }
        if payload.len() < 14 {
            return Err("Truncated JPEG ICC sequence".into());
        }
        let (sequence, declared) = (payload[12], payload[13]);
        if sequence == 0
            || declared == 0
            || sequence > declared
            || (count != 0 && count != declared)
            || parts[usize::from(sequence)].is_some()
        {
            return Err("Invalid or duplicate JPEG ICC sequence".into());
        }
        count = declared;
        size = size
            .checked_add(payload.len() - 14)
            .ok_or("JPEG ICC size overflow")?;
        if size > MAX_ICC {
            return Err("JPEG ICC profile exceeds 4 MiB".into());
        }
        parts[usize::from(sequence)] = Some(&payload[14..]);
    }
    if count == 0 {
        return Ok(None);
    }
    let ordered = &parts[1..=usize::from(count)];
    if size == 0 || ordered.iter().any(Option::is_none) {
        return Err("JPEG ICC profile has missing or empty data".into());
    }
    let mut profile = Vec::new();
    profile
        .try_reserve_exact(size)
        .map_err(|_| "JPEG ICC allocation failed")?;
    for part in ordered {
        check(cancel)?;
        profile.extend_from_slice(part.unwrap());
    }
    Ok(Some(profile))
}

#[cfg(test)]
mod tests;
