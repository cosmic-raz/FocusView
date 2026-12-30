//! Independent per-user packages. No GUI, registry, network or profile access.
#![deny(unsafe_code)]
mod manifest;
mod paths;
mod transaction;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
pub use manifest::{APP_ID, Bundle, Manifest, Member};
pub use paths::validate_separate;
pub use transaction::{Installation, Outcome};
pub type Result<T> = std::result::Result<T, String>;
