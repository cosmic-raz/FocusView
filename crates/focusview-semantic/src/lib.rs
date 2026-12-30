//! Model-independent CLIP contracts and reference-compatible text processing.
//! No filesystem activation, GUI, transport or native session is owned here.
mod dotnet_tables;
mod entities;
pub mod index;
pub mod index_codec;
mod ordinal;
mod text;
mod tokenizer;
mod vector;
pub use tokenizer::{CONTEXT, MAX_QUERY_BYTES, Tokenizer};
pub use vector::{DIMENSION, cosine, normalize, quantize};
pub type Result<T> = std::result::Result<T, String>;
