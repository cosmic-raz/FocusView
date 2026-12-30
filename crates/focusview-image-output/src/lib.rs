//! Read-only source identity and explicit protected sRGB8 PNG publication.
//! No GUI, image decoder, inference, catalog, transport or startup work.
#![forbid(unsafe_code)]
mod output;
#[cfg(test)]
mod tests;
use focusview_analysis::Identity;
pub use output::Destination;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub type Result<T> = std::result::Result<T, String>;
pub const MAX_SOURCE_BYTES: u64 = 128 * 1024 * 1024;
#[derive(Clone, Debug)]
pub struct Source {
    identity: Identity,
    sha256: [u8; 32],
}
pub(crate) fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Image copy cancelled; unpublished result discarded.".into())
    } else {
        Ok(())
    }
}
fn fingerprint(source: &Identity, cancel: &AtomicBool) -> Result<[u8; 32]> {
    check(cancel)?;
    if source.bytes == 0 || source.bytes > MAX_SOURCE_BYTES {
        return Err("Image source exceeds the 1 byte–128 MiB budget.".into());
    }
    if !source.current() {
        return Err("Image source changed or disappeared; result discarded.".into());
    }
    let mut file = File::open(&source.path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut total = 0u64;
    loop {
        check(cancel)?;
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > source.bytes {
            return Err("Image source grew while reading; result discarded.".into());
        }
        digest.update(&buffer[..n]);
    }
    check(cancel)?;
    if total != source.bytes || !source.current() {
        return Err("Image source changed while reading; result discarded.".into());
    }
    Ok(digest.finalize().into())
}
impl Source {
    pub fn capture(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        Self::from_identity(Identity::capture(path)?, cancel)
    }
    pub fn from_identity(identity: Identity, cancel: &AtomicBool) -> Result<Self> {
        let sha256 = fingerprint(&identity, cancel)?;
        Ok(Self { identity, sha256 })
    }
    pub fn identity(&self) -> &Identity {
        &self.identity
    }
    pub fn matches_sha256(&self, expected: &[u8; 32]) -> bool {
        &self.sha256 == expected
    }
    pub fn verify(&self, cancel: &AtomicBool) -> Result<()> {
        if fingerprint(&self.identity, cancel)? != self.sha256 {
            return Err(
                "Image source bytes changed; result discarded. Generate the image again.".into(),
            );
        }
        Ok(())
    }
    /// Publish exactly one complete new PNG. The successful hard-link creation
    /// is the commit point; later cancellation cannot relabel it as unpublished.
    pub fn publish_png(
        &self,
        destination: Destination,
        size: [u32; 2],
        rgba: &[u8],
        cancel: &AtomicBool,
    ) -> Result<[u32; 2]> {
        output::publish(self, destination, size, rgba, cancel)
    }
}
