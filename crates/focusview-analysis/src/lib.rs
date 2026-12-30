//! Optional local analysis. No GUI, OCR runtime, codecs, network or model dependency.
mod bitmap;
mod model;
mod service;
mod similarity;
mod store;
pub use bitmap::{Bitmap, validate_bitmap};
pub use model::*;
pub use service::{Backend, Command, Event, Service};
pub use store::Store;
pub type Result<T> = std::result::Result<T, String>;
