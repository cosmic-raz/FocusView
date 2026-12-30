// Background policy retains its original 1–64 sigma clamp.
use crate::Result;
use std::sync::atomic::AtomicBool;
pub(crate) fn blur(
    width: u32,
    height: u32,
    source: &[u8],
    alpha: bool,
    sigma: f64,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    focusview_raster::gaussian_q8(width, height, source, alpha, sigma.clamp(1., 64.), cancel)
}
