//! Public contracts and session ownership. No GUI, filesystem, loader, HTTP or
//! model dependency. Linked/embedded surfaces are distinct from managed runtimes.
#![forbid(unsafe_code)]

pub mod actions;
pub mod catalog;
pub mod contracts;
pub mod host;
pub mod registry;
pub mod runtime;

pub use contracts::*;

pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
