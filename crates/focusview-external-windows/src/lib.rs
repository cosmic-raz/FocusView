//! Explicit local external-app I/O. No ordinary-startup service or image export.
#![deny(unsafe_code)]
use focusview_external_apps::{App, LaunchPlan};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug)]
pub struct Icon {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}
pub struct Inspected {
    pub app: App,
    pub available: bool,
    pub icon: Option<Icon>,
}
mod discovery;
pub mod synced_sources;
pub use discovery::{Discovery, discover};
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod handoff;
#[cfg(windows)]
#[allow(unsafe_code)]
mod native;
#[cfg(windows)]
mod shell_path;
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("External-app operation cancelled.".into())
    } else {
        Ok(())
    }
}
pub fn available(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file())
}
/// Explicit worker-side inspection; never call from the GUI's paint loop.
pub fn inspect(apps: &[App], cancel: &AtomicBool) -> Result<Vec<Inspected>> {
    check(cancel)?;
    if apps.len() > focusview_external_apps::MAX_APPS {
        return Err("External-app inspection exceeds its limit.".into());
    }
    let mut result = Vec::with_capacity(apps.len());
    for app in focusview_external_apps::normalize(apps.to_vec()) {
        check(cancel)?;
        let available = available(&app.executable);
        #[cfg(windows)]
        let icon = if available {
            native::icon(&app.executable)
        } else {
            None
        };
        #[cfg(not(windows))]
        let icon = None;
        check(cancel)?;
        result.push(Inspected {
            app,
            available,
            icon,
        });
    }
    Ok(result)
}
/// The external app owns its lifetime after launch. Dropping Child closes our
/// process handles without terminating or waiting for the user's editor.
pub fn launch(app: &App, source: &Path, cancel: &AtomicBool) -> Result<u32> {
    check(cancel)?;
    if !app.enabled {
        return Err("This external app is disabled.".into());
    }
    let plan = LaunchPlan::new(app, source)?;
    if !available(plan.executable()) {
        return Err(format!(
            "{} is unavailable at the configured path.",
            plan.name()
        ));
    }
    if !available(plan.source()) {
        return Err("The source file is no longer available.".into());
    }
    check(cancel)?;
    let child = std::process::Command::new(plan.executable())
        .args(plan.arguments())
        .current_dir(plan.working_directory())
        .spawn()
        .map_err(|e| format!("Could not open {}: {e}", plan.name()))?;
    Ok(child.id())
}
/// Explicit Windows picker for one original source. It does not change the
/// extension default on supported Windows10+ (SHOpenWithDialog/OAIF_EXEC).
/// Call on an owned worker. The OS modal must close before its call can join.
pub fn choose(owner: usize, source: &Path, cancel: &AtomicBool) -> Result<bool> {
    check(cancel)?;
    if !available(source) {
        return Err("The source file is unavailable.".into());
    }
    #[cfg(windows)]
    {
        native::choose(owner, source, cancel)
    }
    #[cfg(not(windows))]
    {
        let _ = owner;
        Err("The Windows application picker is unavailable.".into())
    }
}
