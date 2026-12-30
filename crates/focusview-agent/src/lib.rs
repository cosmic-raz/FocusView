//! Optional local orchestration. No GUI, HTTP, credential source, OS registry or
//! automatic startup work. Application adapters supply approved cloud jobs.
pub mod media;
pub mod skills;
pub mod task;
pub mod turn;
pub use focusview_cloud::{Cancellation, Error, Result};
