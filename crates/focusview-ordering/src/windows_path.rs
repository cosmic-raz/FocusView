//! Pure lexical Windows path keys shared by ephemeral viewer and playlist state.
use crate::ordinal_key_utf16;

// UTF-16 spellings of \\?\ and \\?\UNC\; prefix spelling matches existing policy.
const EXTENDED: &[u16] = &[92, 92, 63, 92];
const EXTENDED_UNC: &[u16] = &[92, 92, 63, 92, 85, 78, 67, 92];

/// Normalize slash and extended drive/UNC aliases, retaining all native units.
/// Callers keep their own trailing-separator and path-admission policy.
pub fn key(units: &[u16]) -> Vec<u16> {
    let units = units
        .iter()
        .map(|&u| {
            if u == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                u
            }
        })
        .collect::<Vec<_>>();
    let units = if let Some(tail) = units.strip_prefix(EXTENDED_UNC) {
        [92, 92].into_iter().chain(tail.iter().copied()).collect()
    } else if let Some(tail) = units.strip_prefix(EXTENDED) {
        tail.to_vec()
    } else {
        units
    };
    ordinal_key_utf16(&units)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_units_survive_extended_unc_drive_and_slash_normalization() {
        let plain = r"C:\Photos\Σ"
            .encode_utf16()
            .chain([0xd800])
            .collect::<Vec<_>>();
        let extended = r"\\?\c:\photos\ς"
            .encode_utf16()
            .chain([0xd800])
            .collect::<Vec<_>>();
        assert_eq!(key(&plain), key(&extended));
        let unc = r"\\?\UNC\Server\Share\Σ"
            .encode_utf16()
            .chain([0xdc00])
            .collect::<Vec<_>>();
        let slash = "//server/share/ς"
            .encode_utf16()
            .chain([0xdc00])
            .collect::<Vec<_>>();
        assert_eq!(key(&unc), key(&slash));
        let other = "//server/share/ς"
            .encode_utf16()
            .chain([0xdc01])
            .collect::<Vec<_>>();
        assert_ne!(key(&unc), key(&other));
    }
}
