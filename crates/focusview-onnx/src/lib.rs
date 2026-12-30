//! Explicit local inference sessions. No startup discovery or automatic download.
mod runtime;
mod session;
pub use runtime::{Runtime, runtime_pins};
pub use session::{CpuSession, Element, ExecutionProvider, Input, Output, TensorSpec};
pub type Result<T> = std::result::Result<T, String>;
pub(crate) fn check(cancel: &std::sync::atomic::AtomicBool) -> Result<()> {
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        Err("Inference cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
