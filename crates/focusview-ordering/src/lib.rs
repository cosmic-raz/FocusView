//! Factual .NET8 ordering contracts, independent of GUI, filesystem and models.
mod natural;
mod ordinal;
mod ordinal_tables;
mod windows_path;
pub use natural::compare as natural_compare;
pub use ordinal::{compare as ordinal_compare, key as ordinal_key, key_utf16 as ordinal_key_utf16};
pub use windows_path::key as windows_path_key;
