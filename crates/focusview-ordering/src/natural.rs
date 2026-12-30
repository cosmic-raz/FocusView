use crate::{ordinal_compare, ordinal_tables::UPPER};
use std::{cmp::Ordering, iter::Peekable, str::EncodeUtf16};

// The reference's natural pass folds individual UTF-16 chars with invariant
// casing. OrdinalIgnoreCase deliberately excludes long-s; char casing does not.
fn fold(unit: u16) -> u16 {
    if unit < 128 {
        return (unit as u8).to_ascii_uppercase().into();
    }
    if unit == 0x17f {
        return b'S'.into();
    }
    let code = u32::from(unit);
    UPPER
        .binary_search_by_key(&code, |&(x, _)| x)
        .map_or(unit, |i| UPPER[i].1 as u16)
}
fn digit(unit: &u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(unit)
}
fn run(units: &mut Peekable<EncodeUtf16<'_>>) -> (usize, usize) {
    let (mut length, mut zeros) = (0, 0);
    while let Some(unit) = units.next_if(digit) {
        if zeros == length && unit == u16::from(b'0') {
            zeros += 1;
        }
        length += 1;
    }
    (length, zeros.min(length.saturating_sub(1)))
}
/// Numeric runs have no integer conversion or size cap. Ties use the original
/// run length, then ordinal ignore-case and raw UTF-16, matching the C# service.
/// Comparisons allocate nothing, including very long digit/Unicode filenames.
pub fn compare(left: &str, right: &str) -> Ordering {
    let mut a = left.encode_utf16().peekable();
    let mut b = right.encode_utf16().peekable();
    while let (Some(&x), Some(&y)) = (a.peek(), b.peek()) {
        if digit(&x) && digit(&y) {
            let (a_start, b_start) = (a.clone(), b.clone());
            let (a_len, a_zero) = run(&mut a);
            let (b_len, b_zero) = run(&mut b);
            let result = (a_len - a_zero)
                .cmp(&(b_len - b_zero))
                .then_with(|| {
                    a_start
                        .skip(a_zero)
                        .take(a_len - a_zero)
                        .cmp(b_start.skip(b_zero).take(b_len - b_zero))
                })
                .then_with(|| a_len.cmp(&b_len));
            if result != Ordering::Equal {
                return result;
            }
        } else {
            let result = fold(x).cmp(&fold(y));
            if result != Ordering::Equal {
                return result;
            }
            a.next();
            b.next();
        }
    }
    a.count()
        .cmp(&b.count())
        .then_with(|| ordinal_compare(left, right))
        .then_with(|| left.encode_utf16().cmp(right.encode_utf16()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_original_pair_signs_and_ordering_laws() {
        let golden: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tools/reference/ordering/natural-golden.json"
        ))
        .unwrap();
        let names: Vec<_> = golden["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        for row in golden["rows"].as_array().unwrap() {
            let left = names[row[0].as_u64().unwrap() as usize];
            let right = names[row[1].as_u64().unwrap() as usize];
            assert_eq!(
                compare(left, right) as i8 as i64,
                row[2].as_i64().unwrap(),
                "{left:?} / {right:?}"
            );
            assert_eq!(compare(left, right), compare(right, left).reverse());
        }
        let mut sorted = names.clone();
        sorted.sort_by(|a, b| compare(a, b));
        for i in 0..sorted.len() {
            for j in i..sorted.len() {
                assert_ne!(compare(sorted[i], sorted[j]), Ordering::Greater);
            }
        }
    }
    #[test]
    fn invariant_char_and_ordinal_casing_remain_distinct() {
        assert_eq!(fold(0x17f), u16::from(b'S'));
        assert_ne!(ordinal_compare("ſ", "S"), Ordering::Equal);
        assert_eq!(ordinal_compare("𐐀", "𐐨"), Ordering::Equal);
        assert_eq!(compare("𐐀", "𐐨"), Ordering::Less);
    }
    #[test]
    fn arbitrary_digit_runs_and_zero_suffixes() {
        let a = format!("x{}1", "0".repeat(20_000));
        assert_eq!(compare(&a, "x2"), Ordering::Less);
        assert_eq!(compare("a0b2", "a00b1"), Ordering::Less);
        assert_eq!(compare("0", "00"), Ordering::Less);
        assert_eq!(compare("file２", "file2"), Ordering::Greater);
    }
}
