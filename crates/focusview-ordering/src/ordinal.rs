//! Factual .NET 8.0.30 ordinal casing, including its long-s exclusion.
use crate::ordinal_tables::UPPER;
use std::{cmp::Ordering, str::Chars};
fn upper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let code = c as u32;
    let mapped = UPPER
        .binary_search_by_key(&code, |&(x, _)| x)
        .map_or(code, |i| UPPER[i].1);
    char::from_u32(mapped).expect("ordinal table contains Unicode scalars")
}
pub(super) struct Units<'a> {
    chars: Chars<'a>,
    tail: Option<u16>,
}
impl Iterator for Units<'_> {
    type Item = u16;
    fn next(&mut self) -> Option<u16> {
        if let Some(t) = self.tail.take() {
            return Some(t);
        }
        let c = self.chars.next()?;
        if c.is_ascii() {
            return Some(u16::from((c as u8).to_ascii_uppercase()));
        }
        let mut buffer = [0; 2];
        let chars = upper(c).encode_utf16(&mut buffer);
        if chars.len() == 2 {
            self.tail = Some(chars[1]);
        }
        Some(chars[0])
    }
}
pub(super) fn units(value: &str) -> Units<'_> {
    Units {
        chars: value.chars(),
        tail: None,
    }
}
pub fn compare(left: &str, right: &str) -> Ordering {
    units(left).cmp(units(right))
}
pub fn key(value: &str) -> Vec<u16> {
    units(value).collect()
}

/// Ordinal-ignore-case key for native Windows paths. Invalid surrogate units
/// retain identity instead of being collapsed into replacement characters.
pub fn key_utf16(value: &[u16]) -> Vec<u16> {
    let mut result = Vec::with_capacity(value.len());
    for scalar in char::decode_utf16(value.iter().copied()) {
        match scalar {
            Ok(c) => {
                let mut buffer = [0; 2];
                result.extend_from_slice(upper(c).encode_utf16(&mut buffer));
            }
            Err(error) => result.push(error.unpaired_surrogate()),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_original_folder_change_identity_keeps_native_utf16_distinctions() {
        let reference: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tools/reference/ordering/ordinal-path-golden.json"
        ))
        .unwrap();
        let cases = reference["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 17);
        for case in cases {
            let read = |key: &str| {
                case[key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|u| u.as_u64().unwrap() as u16)
                    .collect::<Vec<_>>()
            };
            let left = read("left");
            let right = read("right");
            assert_eq!(
                key_utf16(&left) == key_utf16(&right),
                case["same"].as_bool().unwrap(),
                "{}",
                case["id"]
            );
            // The native-unit entry point retains the existing string contract.
            for units in [&left, &right] {
                if let Ok(text) = String::from_utf16(units) {
                    assert_eq!(key_utf16(units), key(&text));
                }
            }
        }
    }
}
