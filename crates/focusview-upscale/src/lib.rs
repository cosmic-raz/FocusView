//! Explicit local super-resolution. No GUI, catalog, transport or startup work.
#![forbid(unsafe_code)]
mod engine;
mod service;
pub use service::{Command, Event, Output, Preview, Service};
mod plan;
pub use engine::{Enhanced, Progress, TILE_PADDING, TILE_SIZE, Upscaler};
pub use plan::{MAX_DIMENSION, MAX_OUTPUT_PIXELS, MAX_TILES, Plan, Scale, Tile, tile_count, tiles};
pub type Result<T> = std::result::Result<T, String>;
