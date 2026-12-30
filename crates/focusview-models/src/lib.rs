//! Explicit local model operations. Constructing metadata starts no I/O/session.
//! The host owns transport and user intent; this package never contacts a server.
mod catalog;
mod operation;
mod store;
pub use catalog::{
    Artifact, CLIP, CLIP_REVISION, ERASE, FilePin, Manifest, RUNTIME_PACKAGE, SUBJECT, UPSCALE,
    runtime_pins,
};
pub use operation::{Action, Operation, Progress, Report};
pub use store::{Reader, Status, Writer};
pub type Result<T> = std::result::Result<T, String>;
pub(crate) fn cancelled(cancel: &std::sync::atomic::AtomicBool) -> Result<()> {
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        Err("Model operation cancelled; no partial artifact published.".into())
    } else {
        Ok(())
    }
}
