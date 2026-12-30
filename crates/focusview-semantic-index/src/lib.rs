//! Optional local semantic state. Construction/activation is supplied by the host.
//! No GUI, codec, model session, HTTP transport or library activation dependency.
#![forbid(unsafe_code)]
mod service;
mod source;
mod store;
pub use service::{Backend, Command, Event, Outcome, Progress, Report, Service};
pub use source::{capture_file, file_from_source, logical_path};
pub use store::Store;
pub type Result<T> = std::result::Result<T, String>;
pub const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
