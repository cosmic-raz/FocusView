//! External-app configuration and source-path planning. No GUI, process, file
//! content, registry, clipboard, image materialization or network operations.
#![forbid(unsafe_code)]
use focusview_ordering::{ordinal_compare, ordinal_key};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
pub const MAX_APPS: usize = 64;
pub const MAX_NAME: usize = 128;
pub const MAX_PATH: usize = 32767;
pub type Result<T> = std::result::Result<T, String>;
mod foreground;
mod handoff;
pub use foreground::Reclaim;
pub use handoff::Handoff;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    pub display_name: String,
    pub executable: PathBuf,
    pub enabled: bool,
    pub order: i32,
}
impl Default for App {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            executable: PathBuf::new(),
            enabled: true,
            order: 0,
        }
    }
}
/// Confirmed external-app settings are separate from an editor's pending draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub apps: Vec<App>,
    pub switch_to_external: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            apps: Vec::new(),
            switch_to_external: true,
        }
    }
}
impl Config {
    pub fn normalized(mut self) -> Self {
        self.apps = normalize(self.apps);
        self
    }
}
fn full_path(value: &Path) -> Result<PathBuf> {
    let text = value
        .to_str()
        .ok_or("Application paths must be valid Unicode")?
        .trim();
    if text.is_empty()
        || text.contains('\0')
        || text.encode_utf16().take(MAX_PATH + 1).count() > MAX_PATH
    {
        return Err("An ordinary bounded file path is required.".into());
    }
    // Like the accepted Windows Path.GetFullPath contract, absolute() resolves
    // lexical . and .. without opening the file or checking its existence.
    let path = std::path::absolute(text).map_err(|e| e.to_string())?;
    if path
        .to_str()
        .is_none_or(|text| text.encode_utf16().take(MAX_PATH + 1).count() > MAX_PATH)
    {
        return Err("Resolved file path exceeds its budget.".into());
    }
    Ok(path)
}
pub fn executable(value: &Path) -> Result<PathBuf> {
    let path = full_path(value)?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("The external app must identify a Windows .exe file.".into());
    }
    Ok(path)
}
/// First valid path wins, including disabled entries. Bound before sorting,
/// matching the accepted original normalizer rather than sorting then taking.
pub fn normalize(source: Vec<App>) -> Vec<App> {
    let mut result = Vec::with_capacity(MAX_APPS);
    let mut seen = BTreeSet::new();
    for app in source {
        let name = app.display_name.trim();
        if name.is_empty()
            || name.contains('\0')
            || name.encode_utf16().take(MAX_NAME + 1).count() > MAX_NAME
        {
            continue;
        }
        let Ok(path) = executable(&app.executable) else {
            continue;
        };
        let Some(text) = path.to_str() else {
            continue;
        };
        if !seen.insert(ordinal_key(text)) {
            continue;
        }
        result.push(App {
            display_name: name.into(),
            executable: path,
            enabled: app.enabled,
            order: app.order,
        });
        if result.len() == MAX_APPS {
            break;
        }
    }
    result.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| ordinal_compare(&a.display_name, &b.display_name))
    });
    for (index, app) in result.iter_mut().enumerate() {
        app.order = index as i32;
    }
    result
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    name: String,
    executable: PathBuf,
    source: PathBuf,
    directory: PathBuf,
}
impl LaunchPlan {
    pub fn new(app: &App, source: &Path) -> Result<Self> {
        let name = app.display_name.trim();
        if name.is_empty()
            || name.contains('\0')
            || name.encode_utf16().take(MAX_NAME + 1).count() > MAX_NAME
        {
            return Err("The external app needs a bounded display name.".into());
        }
        let executable = executable(&app.executable)?;
        let source = full_path(source)?;
        let directory = executable
            .parent()
            .ok_or("Executable has no parent directory")?
            .to_path_buf();
        Ok(Self {
            name: name.into(),
            executable,
            source,
            directory,
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn executable(&self) -> &Path {
        &self.executable
    }
    pub fn source(&self) -> &Path {
        &self.source
    }
    pub fn working_directory(&self) -> &Path {
        &self.directory
    }
    /// Native execution must pass this one OS argument through Command::arg;
    /// no shell command line, exported view or string quoting is constructed.
    pub fn arguments(&self) -> [&std::ffi::OsStr; 1] {
        [self.source.as_os_str()]
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    fn app(v: &serde_json::Value) -> App {
        App {
            display_name: v["DisplayName"].as_str().unwrap().into(),
            executable: v["ExecutablePath"].as_str().unwrap().into(),
            enabled: v["Enabled"].as_bool().unwrap(),
            order: v["Order"].as_i64().unwrap() as i32,
        }
    }
    fn data() -> serde_json::Value {
        serde_json::from_str(include_str!("../tests/fixtures/original.json")).unwrap()
    }
    #[test]
    fn all_nine_actual_original_normalization_lists_match_without_executable_reads() {
        let d = data();
        let cases = d["normalized"].as_array().unwrap();
        assert_eq!(cases.len(), 9);
        for case in cases {
            let source = case["input"].as_array().unwrap().iter().map(app).collect();
            let expected: Vec<_> = case["output"].as_array().unwrap().iter().map(app).collect();
            assert_eq!(normalize(source), expected, "{}", case["id"]);
        }
    }
    #[test]
    fn actual_original_launch_plans_preserve_one_structured_original_source_argument() {
        let d = data();
        let cases = d["plans"].as_array().unwrap();
        assert_eq!(cases.len(), 4);
        for case in cases {
            let input = &case["input"];
            let actual = LaunchPlan::new(
                &app(&input["app"]),
                Path::new(input["source"].as_str().unwrap()),
            );
            assert_eq!(
                actual.is_ok(),
                case["accepted"].as_bool().unwrap(),
                "{}",
                case["id"]
            );
            if let Ok(plan) = actual {
                let expected = &case["plan"];
                assert_eq!(plan.name(), expected["DisplayName"].as_str().unwrap());
                assert_eq!(
                    plan.executable(),
                    Path::new(expected["ExecutablePath"].as_str().unwrap())
                );
                assert_eq!(
                    plan.source(),
                    Path::new(expected["FilePath"].as_str().unwrap())
                );
                assert_eq!(plan.arguments(), [plan.source().as_os_str()]);
                assert_eq!(
                    plan.working_directory(),
                    plan.executable().parent().unwrap()
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
mod boundary_tests {
    use super::*;
    #[test]
    fn paths_are_bounded_by_utf16_units_not_utf8_bytes_without_opening_them() {
        let path = PathBuf::from(format!(r"C:\{}.exe", "漢".repeat(20_000)));
        assert!(path.as_os_str().len() > MAX_PATH);
        let app = App {
            display_name: "Editor".into(),
            executable: path.clone(),
            ..Default::default()
        };
        assert_eq!(normalize(vec![app.clone()])[0].executable, path);
        assert_eq!(
            LaunchPlan::new(&app, Path::new(r"C:\synthetic\source.png"))
                .unwrap()
                .executable(),
            path
        );
        assert!(executable(Path::new(&format!(r"C:\{}.exe", "漢".repeat(MAX_PATH)))).is_err());
        assert!(executable(Path::new("bad\0path.exe")).is_err());
    }
    #[test]
    fn preferences_roundtrip_normalized_order_enabled_and_foreground_defaults() {
        let config:Config=serde_json::from_str(r#"{"apps":[{"display_name":" Editor ","executable":"C:\\Tools\\editor.exe","order":40}]}"#).unwrap();
        assert!(config.switch_to_external && config.apps[0].enabled);
        let mut config = config.normalized();
        assert_eq!(config.apps[0].display_name, "Editor");
        assert_eq!(config.apps[0].order, 0);
        config.apps[0].enabled = false;
        config.switch_to_external = false;
        let saved = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&saved).unwrap(), config);
    }
}
