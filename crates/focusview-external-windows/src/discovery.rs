use crate::{Result, check};
use focusview_external_apps::{App, normalize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
const MAX_DIRECTORY_ENTRIES: usize = 512;
#[derive(Default)]
pub struct Discovery {
    pub apps: Vec<App>,
    pub limited: bool,
}
pub(super) struct Roots {
    pub program_files: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub system: Option<PathBuf>,
}
enum Known {
    Photoshop,
    Illustrator,
    Paint,
    CapCut,
    Affinity,
    Gimp,
}
const KNOWN: [(&str, &[&str], Known); 6] = [
    ("Adobe Photoshop", &["Photoshop.exe"], Known::Photoshop),
    (
        "Adobe Illustrator",
        &["Illustrator.exe"],
        Known::Illustrator,
    ),
    ("Paint", &["mspaint.exe"], Known::Paint),
    ("CapCut", &["CapCut.exe"], Known::CapCut),
    (
        "Affinity Photo",
        &["Photo.exe", "AffinityPhoto2.exe"],
        Known::Affinity,
    ),
    (
        "GIMP",
        &["gimp-3.0.exe", "gimp-2.10.exe", "gimp.exe"],
        Known::Gimp,
    ),
];
fn directories(
    root: &Path,
    needle: &str,
    prefix: bool,
    descending: bool,
    cancel: &AtomicBool,
    limited: &mut bool,
) -> Result<Vec<PathBuf>> {
    check(cancel)?;
    let Ok(entries) = std::fs::read_dir(root) else {
        return Ok(Vec::new());
    };
    let mut result = Vec::new();
    for (index, entry) in entries.enumerate() {
        check(cancel)?;
        if index == MAX_DIRECTORY_ENTRIES {
            *limited = true;
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if (if prefix {
            name.starts_with(needle)
        } else {
            name.contains(needle)
        }) && std::fs::metadata(entry.path()).is_ok_and(|kind| kind.is_dir())
        {
            result.push(entry.path());
        }
    }
    if descending {
        result.sort_by(|a, b| {
            focusview_ordering::ordinal_compare(
                b.to_str().unwrap_or_default(),
                a.to_str().unwrap_or_default(),
            )
        });
    }
    Ok(result)
}
fn candidates(
    kind: &Known,
    roots: &Roots,
    cancel: &AtomicBool,
    limited: &mut bool,
) -> Result<Vec<PathBuf>> {
    let mut result = Vec::new();
    match kind {
        Known::Photoshop | Known::Illustrator => {
            if let Some(base) = &roots.program_files {
                let name = if matches!(kind, Known::Photoshop) {
                    "adobe photoshop"
                } else {
                    "adobe illustrator"
                };
                for dir in directories(&base.join("Adobe"), name, true, true, cancel, limited)? {
                    result.push(dir.join(if matches!(kind, Known::Photoshop) {
                        "Photoshop.exe"
                    } else {
                        r"Support Files\Contents\Windows\Illustrator.exe"
                    }));
                }
            }
        }
        Known::Paint => {
            if let Some(base) = &roots.system {
                result.push(base.join("mspaint.exe"));
            }
        }
        Known::CapCut => {
            if let Some(base) = &roots.program_files {
                result.push(base.join("CapCut/CapCut.exe"));
            }
            if let Some(base) = &roots.local_app_data {
                for dir in directories(&base.join("CapCut/Apps"), "", true, true, cancel, limited)?
                {
                    result.push(dir.join("CapCut.exe"));
                    result.push(dir.join("CapCut/CapCut.exe"));
                }
            }
        }
        Known::Affinity => {
            if let Some(base) = &roots.program_files {
                for dir in directories(
                    &base.join("Affinity"),
                    "photo",
                    false,
                    false,
                    cancel,
                    limited,
                )? {
                    result.push(dir.join("Photo.exe"));
                    result.push(dir.join("AffinityPhoto2.exe"));
                }
            }
        }
        Known::Gimp => {
            if let Some(base) = &roots.program_files {
                for dir in directories(base, "gimp", true, false, cancel, limited)? {
                    for name in ["gimp-3.0.exe", "gimp-2.10.exe", "gimp.exe"] {
                        result.push(dir.join("bin").join(name));
                    }
                }
            }
        }
    }
    Ok(result)
}
fn detect(
    roots: &Roots,
    cancel: &AtomicBool,
    mut registered: impl FnMut(&[&str], &AtomicBool) -> Result<Option<PathBuf>>,
) -> Result<Discovery> {
    let mut result = Discovery::default();
    for (name, aliases, kind) in KNOWN {
        check(cancel)?;
        let found = registered(aliases, cancel)?;
        let found = match found {
            Some(path) => Some(path),
            None => {
                let mut found = None;
                for candidate in candidates(&kind, roots, cancel, &mut result.limited)? {
                    check(cancel)?;
                    if crate::available(&candidate) {
                        found = Some(candidate);
                        break;
                    }
                }
                found
            }
        };
        if let Some(executable) = found {
            result.apps.push(App {
                display_name: name.into(),
                executable,
                enabled: true,
                order: result.apps.len() as i32,
            });
        }
    }
    result.apps = normalize(result.apps);
    Ok(result)
}
pub fn discover(cancel: &AtomicBool) -> Result<Discovery> {
    check(cancel)?;
    #[cfg(windows)]
    {
        let roots = crate::native::roots()?;
        detect(&roots, cancel, crate::native::registered)
    }
    #[cfg(not(windows))]
    {
        Err("Windows external-app discovery is unavailable.".into())
    }
}
#[cfg(test)]
#[path = "discovery_tests.rs"]
mod tests;
