//! Lazy 8/10/12-bit AVIF SDR decoding with explicit AV1 frame/thread bounds. rav1d is
//! BSD-2-Clause; avif-parse is unmodified MPL-2.0 (see third-party notices).
//! Decoder pointers never leave the calling worker thread.
use rav1d::{
    include::dav1d::{
        data::Dav1dData,
        dav1d::{Dav1dContext, Dav1dSettings},
        picture::Dav1dPicture,
    },
    src::lib::*,
};
use std::{
    mem::MaybeUninit,
    ptr::NonNull,
    sync::atomic::{AtomicUsize, Ordering},
};

const MAX_PIXELS: u32 = 16_000_000;
const MAX_FILE: u64 = 64 * 1024 * 1024;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}
fn permit(cancel: &mut impl FnMut() -> bool) -> Option<Permit> {
    loop {
        if cancel() {
            return None;
        }
        let n = ACTIVE.load(Ordering::Acquire);
        if n < 2
            && ACTIVE
                .compare_exchange(n, n + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            return Some(Permit);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
struct Input(Dav1dData);
impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: owns a default-or-initialized data reference, released once.
        unsafe { dav1d_data_unref(Some(NonNull::from(&mut self.0))) };
    }
}
struct Picture(Dav1dPicture);
impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: owns the initialized picture reference, released once.
        unsafe { dav1d_picture_unref(Some(NonNull::from(&mut self.0))) };
    }
}
struct Decoder(Option<Dav1dContext>);
impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: closes the exclusively owned context and nulls the option.
        unsafe { dav1d_close(Some(NonNull::from(&mut self.0))) };
    }
}
impl Decoder {
    fn new() -> Result<Self, String> {
        let mut settings = MaybeUninit::<Dav1dSettings>::uninit();
        // SAFETY: the API initializes all settings fields in the supplied storage.
        unsafe {
            dav1d_default_settings(NonNull::from(&mut settings).cast());
        }
        let mut settings = unsafe { settings.assume_init() };
        settings.n_threads = 2;
        settings.max_frame_delay = 1;
        settings.frame_size_limit = MAX_PIXELS;
        settings.strict_std_compliance = 1;
        let mut decoder = Self(None);
        // SAFETY: default allocator/settings remain valid through open; output belongs to decoder.
        let result = unsafe {
            dav1d_open(
                Some(NonNull::from(&mut decoder.0)),
                Some(NonNull::from(&mut settings)),
            )
        };
        if result.0 != 0 {
            return Err(format!("AVIF decoder initialization failed ({})", result.0));
        }
        Ok(decoder)
    }
    fn frame(&mut self, bytes: &[u8]) -> Result<Picture, String> {
        let mut input = Input(Dav1dData::default());
        // SAFETY: allocation is owned by input's RAII reference; the returned buffer has bytes.len() writable bytes.
        let dest = unsafe { dav1d_data_create(Some(NonNull::from(&mut input.0)), bytes.len()) };
        if dest.is_null() {
            return Err("AVIF bitstream allocation failed".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest, bytes.len());
        }
        // This context has no outstanding picture when receiving a new still item.
        let ctx = self.0.ok_or("AVIF context missing")?;
        // SAFETY: exclusively owned valid context and data, with reference-counted transfer through the decoder API.
        let result = unsafe { dav1d_send_data(Some(ctx), Some(NonNull::from(&mut input.0))) };
        if result.0 != 0 {
            return Err(format!("AVIF bitstream decode failed ({})", result.0));
        }
        let mut picture = Picture(Dav1dPicture::default());
        // SAFETY: initialized output storage receives one independently referenced picture.
        let result = unsafe { dav1d_get_picture(Some(ctx), Some(NonNull::from(&mut picture.0))) };
        if result.0 != 0 {
            return Err(format!("AVIF picture unavailable ({})", result.0));
        }
        Ok(picture)
    }
}
mod pipeline;
pub fn active_decodes() -> usize {
    ACTIVE.load(Ordering::Acquire)
}
pub use pipeline::{Frame, decode};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matrix_references_range_endpoints_and_malformed_input() {
        assert_eq!(pipeline::rgb16(16, 128, 128, 8, 6, false).unwrap(), [0; 3]);
        assert_eq!(
            pipeline::rgb16(235, 128, 128, 8, 1, false).unwrap(),
            [65535; 3]
        );
        assert_eq!(
            pipeline::rgb16(80, 101, 163, 8, 6, true)
                .unwrap()
                .map(|s| ((u32::from(s) + 128) / 257) as u8),
            [129, 64, 32]
        );
        assert!(pipeline::rgb16(80, 101, 163, 8, 10, true).is_err());
        let path = std::env::temp_dir().join(format!("fv-bad-avif-{}.avif", std::process::id()));
        std::fs::write(&path, b"bad").unwrap();
        assert!(decode(&path, 4096, false, || true).unwrap().is_none());
        assert!(decode(&path, 4096, false, || false).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
