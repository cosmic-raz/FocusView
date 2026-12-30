//! Immutable name projection. Call on a worker; sort keys are computed once, with no path I/O.
use crate::{MAX_KEY_BYTES, MAX_TEXT_UTF16, Result};
pub const MAX_ENTRIES: usize = 250_000;
pub const MAX_WORK_BYTES: usize = 64 * 1024 * 1024;
pub struct Entry<'a> {
    pub name: &'a str,
    pub path: &'a str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub source: usize,
    pub duplicate: bool,
}
struct Work<'a> {
    source: usize,
    name: Vec<u8>,
    path: &'a str,
}
fn cancelled(check: &impl Fn() -> bool) -> Result<()> {
    if check() {
        Err("Locale projection cancelled".into())
    } else {
        Ok(())
    }
}
fn charge(used: &mut usize, more: usize, limit: usize) -> Result<()> {
    *used = used
        .checked_add(more)
        .ok_or("Locale projection size overflow")?;
    if *used > limit {
        return Err("Locale projection exceeds its working-memory budget".into());
    }
    Ok(())
}
/// Order one section by its culture key, then factual .NET ordinal path.
/// Equal culture keys mark duplicate display names; source indices address the immutable input.
pub fn project(
    entries: &[Entry<'_>],
    key: impl FnMut(&str) -> Result<Vec<u8>>,
    cancel: impl Fn() -> bool,
) -> Result<Vec<Item>> {
    project_budget(entries, key, cancel, MAX_WORK_BYTES)
}
fn project_budget(
    entries: &[Entry<'_>],
    mut key: impl FnMut(&str) -> Result<Vec<u8>>,
    cancel: impl Fn() -> bool,
    limit: usize,
) -> Result<Vec<Item>> {
    cancelled(&cancel)?;
    if entries.len() > MAX_ENTRIES {
        return Err("Locale projection entry budget exceeded".into());
    }
    let mut used = 0;
    let fixed = entries
        .len()
        .checked_mul(std::mem::size_of::<Work<'_>>() + std::mem::size_of::<Item>())
        .ok_or("Locale projection size overflow")?;
    charge(&mut used, fixed, limit)?;
    let mut work = Vec::with_capacity(entries.len());
    for (source, entry) in entries.iter().enumerate() {
        cancelled(&cancel)?;
        for text in [entry.name, entry.path] {
            // UTF-8 byte length bounds UTF-16 code units from above. Only long
            // strings need the slower exact code-unit count.
            if text.len() > MAX_TEXT_UTF16
                && text.encode_utf16().take(MAX_TEXT_UTF16 + 1).count() > MAX_TEXT_UTF16
            {
                return Err("Locale projection text budget exceeded".into());
            }
            if text.as_bytes().contains(&0) {
                return Err("Locale projection text contains NUL".into());
            }
        }
        let name = key(entry.name)?;
        if name.is_empty() || name.len() > MAX_KEY_BYTES {
            return Err("Locale projection sort-key budget exceeded".into());
        }
        charge(&mut used, name.capacity(), limit)?;
        cancelled(&cancel)?;
        work.push(Work {
            source,
            name,
            path: entry.path,
        });
    }
    cancelled(&cancel)?;
    // Comparator remains consistent if cancellation arrives during the bounded sort.
    work.sort_unstable_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| focusview_ordering::ordinal_compare(a.path, b.path))
    });
    cancelled(&cancel)?;
    let mut items: Vec<_> = work
        .iter()
        .map(|item| Item {
            source: item.source,
            duplicate: false,
        })
        .collect();
    for index in 1..work.len() {
        if work[index - 1].name == work[index].name {
            items[index - 1].duplicate = true;
            items[index].duplicate = true;
        }
    }
    cancelled(&cancel)?;
    Ok(items)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn duplicate_groups_and_ordinal_path_ties_keep_exact_source_identity() {
        let entries = [
            Entry {
                name: "z.png",
                path: r"C:\Z\z.png",
            },
            Entry {
                name: "a.png",
                path: r"C:\B\a.png",
            },
            Entry {
                name: "A.png",
                path: r"C:\A\A.png",
            },
            Entry {
                name: "solo.png",
                path: r"C:\A\solo.png",
            },
        ];
        let sorted = project(
            &entries,
            |name| Ok(name.to_ascii_lowercase().into_bytes()),
            || false,
        )
        .unwrap();
        assert_eq!(
            sorted,
            vec![
                Item {
                    source: 2,
                    duplicate: true
                },
                Item {
                    source: 1,
                    duplicate: true
                },
                Item {
                    source: 3,
                    duplicate: false
                },
                Item {
                    source: 0,
                    duplicate: false
                }
            ]
        );
    }
    #[test]
    fn cancellation_and_working_limits_refuse_without_publishing_partial_order() {
        let entries = [
            Entry {
                name: "b",
                path: r"C:\b",
            },
            Entry {
                name: "a",
                path: r"C:\a",
            },
        ];
        let calls = Cell::new(0);
        assert!(
            project(
                &entries,
                |name| {
                    calls.set(calls.get() + 1);
                    Ok(name.as_bytes().to_vec())
                },
                || calls.get() >= 1
            )
            .is_err()
        );
        assert_eq!(calls.get(), 1);
        calls.set(0);
        assert!(
            project_budget(
                &entries,
                |_| {
                    calls.set(calls.get() + 1);
                    Ok(vec![1])
                },
                || false,
                1
            )
            .is_err()
        );
        assert_eq!(calls.get(), 0);
        assert!(
            project(
                &[Entry {
                    name: "bad\0name",
                    path: r"C:\bad"
                }],
                |_| Ok(vec![1]),
                || false
            )
            .is_err()
        );
    }
    #[test]
    fn long_paths_remain_borrowed_inside_the_unchanged_working_budget() {
        let long_a = format!(r"C:\{}\a.png", "x".repeat(32000));
        let long_b = format!(r"C:\{}\b.png", "y".repeat(32000));
        let entries = [
            Entry {
                name: "same",
                path: &long_b,
            },
            Entry {
                name: "same",
                path: &long_a,
            },
        ];
        let items = project_budget(&entries, |_| Ok(vec![1, 0]), || false, 256).unwrap();
        assert_eq!(
            items,
            vec![
                Item {
                    source: 1,
                    duplicate: true
                },
                Item {
                    source: 0,
                    duplicate: true
                }
            ]
        );
    }
    #[test]
    fn long_unicode_inputs_are_budgeted_in_utf16_units() {
        let path = "😀".repeat(MAX_TEXT_UTF16 / 2);
        let at_limit = format!("{path}a");
        let over_limit = format!("{path}ab");
        for (path, accepted) in [(&at_limit, true), (&over_limit, false)] {
            let entries = [Entry { name: "x", path }];
            let calls = Cell::new(0);
            let result = project(
                &entries,
                |_| {
                    calls.set(calls.get() + 1);
                    Ok(vec![1])
                },
                || false,
            );
            assert_eq!(result.is_ok(), accepted);
            assert_eq!(calls.get(), usize::from(accepted));
        }
    }
    #[cfg(windows)]
    #[test]
    fn user_locale_and_real_keys_produce_culture_order_with_correct_duplicate_flags() {
        let locale = crate::user_locale().unwrap();
        let collator = crate::Collator::new(&locale).unwrap();
        let entries = [
            Entry {
                name: "b.png",
                path: r"C:\A\b.png",
            },
            Entry {
                name: "a.png",
                path: r"C:\B\a.png",
            },
            Entry {
                name: "A.png",
                path: r"C:\A\A.png",
            },
        ];
        let sorted = project(&entries, |name| collator.key(name), || false).unwrap();
        assert_eq!(
            sorted.iter().map(|row| row.source).collect::<Vec<_>>(),
            vec![2, 1, 0]
        );
        assert!(sorted[0].duplicate && sorted[1].duplicate && !sorted[2].duplicate);
    }
}
