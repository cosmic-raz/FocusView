//! Viewer adapter for the shared bounded PNG color header.
pub use focusview_raster::png_header::*;

#[cfg(test)]
fn crc(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for &byte in bytes {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(value & 1));
        }
    }
    !value
}
#[cfg(test)]
pub(crate) fn chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut bytes = kind.to_vec();
    bytes.extend_from_slice(payload);
    let mut output = (payload.len() as u32).to_be_bytes().to_vec();
    output.extend_from_slice(&bytes);
    output.extend_from_slice(&crc(&bytes).to_be_bytes());
    output
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_crc_duplicates_and_light_units_are_checked() {
        assert_eq!(crc(b"123456789"), 0xcbf4_3926);
        let path = std::env::temp_dir().join(format!("fv-png-header-{}.png", std::process::id()));
        let mut head = b"\x89PNG\r\n\x1a\n".to_vec();
        head.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 16, 6, 0, 0, 0]));
        head.extend(chunk(b"cICP", &[9, 16, 0, 1]));
        let mut clli = 10_000_000u32.to_be_bytes().to_vec();
        clli.extend(2_030_000u32.to_be_bytes());
        head.extend(chunk(b"cLLI", &clli));
        let mut valid = head.clone();
        valid.extend(chunk(b"IDAT", &[]));
        std::fs::write(&path, &valid).unwrap();
        let meta = inspect(&path).unwrap();
        assert_eq!(meta.cicp, Some([9, 16, 0, 1]));
        assert_eq!(meta.max_cll, Some(1000.0));
        assert_eq!(meta.depth, 16);
        head.extend(chunk(b"cICP", &[9, 16, 0, 1]));
        head.extend(chunk(b"IDAT", &[]));
        std::fs::write(&path, &head).unwrap();
        assert!(inspect(&path).unwrap_err().contains("Duplicate"));
        valid[50] ^= 1;
        std::fs::write(&path, &valid).unwrap();
        assert!(inspect(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
