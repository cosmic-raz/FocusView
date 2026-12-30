//! Official code is trusted in-process code. This adapter supplies no arbitrary
//! path/entrypoint discovery and makes no third-party sandbox/authenticity claim.
use focusview_component_abi as abi;
use focusview_components::{actions as a, runtime::*, *};
use std::path::Path;

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::load_filmstrip;
#[cfg(not(windows))]
pub fn load_filmstrip(_: &Path) -> Result<Box<dyn Component>> {
    Err(Error::UnsupportedLoadPolicy)
}

/// Fixed filename, canonical containment and no relative/current-directory
/// resolution. Loading still executes trusted code from the application folder.
pub fn official_path(application_directory: &Path) -> Result<std::path::PathBuf> {
    if !application_directory.is_absolute() {
        return Err(Error::InvalidDescriptor);
    }
    let base = application_directory
        .canonicalize()
        .map_err(|_| Error::FactoryMissing)?;
    let module = base
        .join(abi::DLL)
        .canonicalize()
        .map_err(|_| Error::FactoryMissing)?;
    if module.parent() != Some(base.as_path()) || !module.is_file() {
        return Err(Error::IdentityMismatch);
    }
    Ok(module)
}

fn status(code: u32, failure: Error) -> Result<()> {
    match code {
        abi::OK => Ok(()),
        abi::CANCELLED => Err(Error::Cancelled),
        _ => Err(failure),
    }
}
fn action_result(code: u32) -> a::ActionResult {
    match code {
        abi::OK => a::ActionResult::success(),
        abi::CANCELLED => a::ActionResult::new(a::Outcome::Cancelled, "action-cancelled"),
        abi::UNAVAILABLE => a::ActionResult::new(a::Outcome::Unavailable, "action-unavailable"),
        _ => a::ActionResult::new(a::Outcome::Failed, "component-action-failed"),
    }
}
fn result_status(result: a::ActionResult) -> u32 {
    match result.outcome {
        a::Outcome::Succeeded => abi::OK,
        a::Outcome::Cancelled => abi::CANCELLED,
        a::Outcome::Unavailable => abi::UNAVAILABLE,
        _ => abi::FAILED,
    }
}
