//! Worker-owned locale sort keys. This package has no GUI, registry, media or network access.
//! Each Windows collator owns a system32-only ICU module and is neither Send nor Sync.
//! Rules retain the accepted .NET8 IgnoreCase kana/width distinctions; the system DLL is not shipped.
pub type Result<T> = std::result::Result<T, String>;
pub const MAX_TEXT_UTF16: usize = 32767;
pub const MAX_KEY_BYTES: usize = 1024 * 1024;
mod projection;
pub use projection::{Entry, Item, MAX_ENTRIES, MAX_WORK_BYTES, project};
#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod rules;
#[cfg(windows)]
pub use native::{Collator, user_locale};
#[cfg(not(windows))]
pub fn user_locale() -> Result<String> {
    Err("Windows user locale is unavailable on this platform".into())
}
#[cfg(not(windows))]
pub struct Collator;
#[cfg(not(windows))]
impl Collator {
    pub fn new(_: &str) -> Result<Self> {
        Err("Windows locale sorting is unavailable on this platform".into())
    }
    pub fn key(&self, _: &str) -> Result<Vec<u8>> {
        Err("Windows locale sorting is unavailable on this platform".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_rules_are_bounded_and_preserve_prefix() {
        let prefix: Vec<u16> = "&z < a".encode_utf16().collect();
        let rules = rules::append(&prefix).unwrap();
        assert!(rules.starts_with(&prefix));
        assert!(rules.ends_with(&[38, 97, 61, 97]));
        assert!(rules::append(&vec![0; 65536]).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn actual_original_five_culture_comparisons_match_binary_key_order() {
        let oracle: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/original-icu.json")).unwrap();
        let mut compared = 0;
        for case in oracle["cultures"].as_array().unwrap() {
            let locale = case["name"].as_str().unwrap();
            let collator = Collator::new(locale).unwrap();
            let names: Vec<_> = case["names"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| name.as_str().unwrap())
                .collect();
            let keys: Vec<_> = names
                .iter()
                .map(|name| collator.key(name).unwrap())
                .collect();
            let expected = case["comparisons"].as_array().unwrap();
            for (i, a) in keys.iter().enumerate() {
                for (j, b) in keys.iter().enumerate() {
                    let sign = match a.cmp(b) {
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => 0,
                        std::cmp::Ordering::Greater => 1,
                    };
                    assert_eq!(
                        sign,
                        expected[i * names.len() + j].as_i64().unwrap(),
                        "{locale}: {} / {}",
                        names[i],
                        names[j]
                    );
                    compared += 1;
                }
            }
        }
        assert_eq!(compared, 4205);
    }
    #[cfg(windows)]
    #[test]
    fn native_input_budgets_and_module_lifetimes() {
        assert!(Collator::new("").is_err());
        assert!(Collator::new("en\0US").is_err());
        assert!(Collator::new(&"x".repeat(86)).is_err());
        for _ in 0..12 {
            let a = Collator::new("en-US").unwrap();
            let b = Collator::new("tr-TR").unwrap();
            assert!(a.key("bad\0name").is_err());
            assert!(a.key(&"😀".repeat(16384)).is_err());
            let same = a.key("A.png").unwrap();
            assert_eq!(same, a.key("a.png").unwrap());
            drop(a);
            assert!(b.key("বাংলা.png").unwrap().last() == Some(&0));
        }
    }
}
