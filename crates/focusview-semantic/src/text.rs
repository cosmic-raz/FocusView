// WebUtility HTML decoding/table behavior derived from .NET 8.0.30 (MIT).
// Copyright (c) .NET Foundation and Contributors; see third_party/dotnet-LICENSE.txt.
// Modifications: bounded UTF-8 Rust text scanner, deterministic Unicode lookup tables.
use crate::{dotnet_tables as data, entities::ENTITIES};
fn within(ranges: &[(u32, u32)], c: u32) -> bool {
    let i = ranges.partition_point(|&(start, _)| start <= c);
    i > 0 && c <= ranges[i - 1].1
}
fn white(c: char) -> bool {
    within(data::WHITESPACE, c as u32)
}
pub(super) fn class(c: char) -> u8 {
    let c = c as u32;
    if within(data::LETTERS, c) {
        1
    } else if within(data::NUMBERS, c) {
        2
    } else if within(data::WHITESPACE, c) {
        3
    } else {
        0
    }
}
fn lower(c: char) -> char {
    data::LOWER
        .binary_search_by_key(&(c as u32), |&(from, _)| from)
        .map_or(c, |i| char::from_u32(data::LOWER[i].1).unwrap())
}
fn numeric(entity: &str) -> Option<char> {
    let mut value = entity.strip_prefix('#')?;
    let number = if let Some(hex) = value.strip_prefix(['x', 'X']) {
        let hex = hex.trim_end_matches('\0');
        if hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()?
    } else {
        value = value
            .trim_end_matches('\0')
            .trim_matches(|c: char| matches!(c, '\u{0009}'..='\u{000D}' | ' '));
        let negative = value.starts_with('-');
        let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let number = digits.parse::<u32>().ok()?;
        if negative && number != 0 {
            return None;
        }
        number
    };
    char::from_u32(number)
}
fn decode(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(at) = rest.find('&') {
        output.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest[1..]
            .find([';', '&'])
            .map(|i| i + 1)
            .filter(|&i| rest.as_bytes()[i] == b';')
        else {
            output.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = if entity.len() > 1 && entity.starts_with('#') {
            numeric(entity)
        } else {
            ENTITIES
                .binary_search_by_key(&entity, |&(name, _)| name)
                .ok()
                .map(|i| ENTITIES[i].1)
        };
        if let Some(c) = decoded {
            output.push(c);
        } else {
            output.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    output.push_str(rest);
    output
}
pub(super) fn clean(input: &str) -> String {
    let decoded = decode(&decode(input));
    let mut output = String::with_capacity(decoded.len());
    let mut space = false;
    for c in decoded.chars() {
        if white(c) {
            space = !output.is_empty();
        } else {
            if space {
                output.push(' ');
                space = false;
            }
            output.push(lower(c));
        }
    }
    output
}
fn alias(c: char) -> char {
    data::ALIASES
        .binary_search_by_key(&(c as u32), |&(from, _)| from)
        .map_or(c, |i| char::from_u32(data::ALIASES[i].1).unwrap())
}
pub(super) fn pieces(cleaned: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut rest = cleaned;
    while !rest.is_empty() {
        let first = rest.chars().next().unwrap();
        let class = class(first);
        if class == 3 {
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let special = [
            "<|startoftext|>",
            "<|endoftext|>",
            "'s",
            "'t",
            "'re",
            "'ve",
            "'m",
            "'ll",
            "'d",
        ]
        .into_iter()
        .find_map(|token| {
            let mut end = 0;
            let mut chars = rest.char_indices();
            for expected in token.chars() {
                let (at, c) = chars.next()?;
                if alias(c) != expected {
                    return None;
                }
                end = at + c.len_utf8();
            }
            Some(end)
        });
        let end = special.unwrap_or_else(|| {
            if class == 2 {
                return first.len_utf8();
            }
            let mut end = 0;
            for (at, c) in rest.char_indices() {
                if self::class(c) != class {
                    break;
                }
                end = at + c.len_utf8();
            }
            end
        });
        result.push(&rest[..end]);
        rest = &rest[end..];
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_csharp_cleaning_and_regex_traces_match() {
        #[derive(serde::Deserialize)]
        struct Case {
            query: String,
            cleaned: String,
            pieces: Vec<String>,
        }
        #[derive(serde::Deserialize)]
        struct Oracle {
            results: Vec<Case>,
        }
        let oracle: Oracle =
            serde_json::from_str(include_str!("../tests/data/csharp-tokenizer.json")).unwrap();
        for (index, case) in oracle.results.iter().enumerate() {
            let value = clean(&case.query);
            assert_eq!(value, case.cleaned, "clean case {index}");
            assert_eq!(pieces(&value), case.pieces, "pieces case {index}");
        }
    }
    #[test]
    fn html4_double_decode_and_unknown_html5_names_keep_reference_behavior() {
        assert_eq!(
            clean(" &amp;lt;CAT&amp;gt; &NotEqualTilde; &apos;DOG&apos; "),
            "<cat> &notequaltilde; 'dog'"
        );
        assert_eq!(clean("&# +65; &#-0; &#x41\0; &#xD800;"), "a \0 a &#xd800;");
    }
    #[test]
    fn pinned_case_and_utf16_categories_preserve_reference_boundaries() {
        assert_eq!(clean("İ I ı K ſ Σ"), "İ i ı k ſ σ");
        assert_eq!(pieces("a𐐨!b 𝟙𝟚 ⅻ²"), vec!["a", "𐐨!", "b", "𝟙𝟚", "ⅻ", "²"]);
        assert_eq!(pieces("she's 123"), vec!["she", "'s", "1", "2", "3"]);
    }
}
