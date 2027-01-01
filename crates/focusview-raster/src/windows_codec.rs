//! Lazy installed Windows codec with the viewer's oriented sRGB8 contract.
//! Owns only read-only streams/async decoding, never GUI or model sessions.
use crate::{Result, check, decode::Raster};
use std::{marker::PhantomData, path::Path, sync::atomic::AtomicBool};
use windows::{
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode,
    },
    Storage::Streams::IRandomAccessStream,
    Win32::System::WinRT::{
        CreateRandomAccessStreamOnFile, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
    },
    core::{PCWSTR, RuntimeType},
};
use windows_future::IAsyncOperation;

struct Apartment(PhantomData<*mut ()>);
impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: caller-thread !Send guard balances successful initialization.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|e| e.to_string())?;
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}
struct Stream(IRandomAccessStream);
impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
fn wait<T: RuntimeType>(operation: IAsyncOperation<T>, cancel: &AtomicBool) -> Result<T> {
    // Native cancellation can leave Windows.Graphics without a pixel provider.
    // Keep the operation and its inputs alive through completion, then discard.
    let result = operation.join();
    let _ = operation.Close();
    check(cancel)?;
    result.map_err(|e| e.to_string())
}
// Field declaration order guarantees `decoder` and `_stream` release their WinRT
// COM interfaces BEFORE `_apartment` calls `RoUninitialize()`.
struct OpenedDecoder {
    decoder: BitmapDecoder,
    _stream: Stream,
    _apartment: Apartment,
}

fn open_decoder(path: &Path, cancel: &AtomicBool, kind: &str) -> Result<OpenedDecoder> {
    check(cancel)?;
    let apartment = Apartment::enter()?;
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) || wide.len() >= 32767 {
        return Err(format!("Invalid {kind} source path"));
    }
    wide.push(0);
    // SAFETY: terminated path lives through the read-only (STGM_READ=0) call.
    let stream: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOnFile(PCWSTR(wide.as_ptr()), 0) }
            .map_err(|e| format!("Windows {kind} source could not be opened: {e}"))?;
    let stream = Stream(stream);
    let decoder = wait(
        BitmapDecoder::CreateAsync(&stream.0).map_err(|e| e.to_string())?,
        cancel,
    )
    .map_err(|e| format!("Installed Windows {kind} codec could not decode this source: {e}"))?;
    Ok(OpenedDecoder {
        decoder,
        _stream: stream,
        _apartment: apartment,
    })
}
pub(super) fn decode(path: &Path, cancel: &AtomicBool, kind: &str) -> Result<Raster> {
    let opened = open_decoder(path, cancel, kind)?;
    let decoder = &opened.decoder;
    let (width, height) = (
        decoder.PixelWidth().map_err(|e| e.to_string())?,
        decoder.PixelHeight().map_err(|e| e.to_string())?,
    );
    let (ow, oh) = (
        decoder.OrientedPixelWidth().map_err(|e| e.to_string())?,
        decoder.OrientedPixelHeight().map_err(|e| e.to_string())?,
    );
    let expected = canvas(width, height, ow, oh)?;
    let transform = BitmapTransform::new().map_err(|e| e.to_string())?;
    check(cancel)?;
    let provider = wait(
        decoder
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Rgba8,
                BitmapAlphaMode::Straight,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::ColorManageToSRgb,
            )
            .map_err(|e| e.to_string())?,
        cancel,
    )?;
    let data = provider.DetachPixelData().map_err(|e| e.to_string())?;
    if data.len() as u64 != expected {
        return Err(format!("Windows {kind} returned unexpected byte count"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(data.len())
        .map_err(|_| "Windows RGBA allocation failed")?;
    for chunk in data.chunks(256 * 1024) {
        check(cancel)?;
        bytes.extend_from_slice(chunk);
    }
    let pixels =
        image::RgbaImage::from_raw(ow, oh, bytes).ok_or("Invalid normalized Windows canvas")?;
    Ok(Raster {
        alpha: pixels.pixels().any(|p| p.0[3] != 255),
        pixels,
        palette: false,
        cmyk: false,
        background: [255; 4],
    })
}

/// Stored, un-oriented straight RGBA16 samples, without display color conversion.
/// This is a read-only integrity comparison, not a viewer rendering contract.
pub(super) fn integrity_pixels(path: &Path, cancel: &AtomicBool) -> Result<([u32; 2], [u8; 32])> {
    use sha2::{Digest, Sha256};
    let opened = open_decoder(path, cancel, "metadata integrity")?;
    let decoder = &opened.decoder;
    if decoder.FrameCount().map_err(|e| e.to_string())? != 1 {
        return Err(
            "Metadata integrity needs a single stored frame; the original is unchanged.".into(),
        );
    }
    let size = [
        decoder.PixelWidth().map_err(|e| e.to_string())?,
        decoder.PixelHeight().map_err(|e| e.to_string())?,
    ];
    let expected = super::metadata_integrity::pixel_bytes(size)?;
    let transform = BitmapTransform::new().map_err(|e| e.to_string())?;
    check(cancel)?;
    let provider = wait(
        decoder
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Rgba16,
                BitmapAlphaMode::Straight,
                &transform,
                ExifOrientationMode::IgnoreExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )
            .map_err(|e| e.to_string())?,
        cancel,
    )?;
    let data = provider.DetachPixelData().map_err(|e| e.to_string())?;
    if data.len() as u64 != expected {
        return Err("Windows returned an incomplete metadata integrity canvas.".into());
    }
    let mut digest = Sha256::new();
    for chunk in data.chunks(64 * 1024) {
        check(cancel)?;
        digest.update(chunk);
    }
    Ok((size, digest.finalize().into()))
}

fn canvas(width: u32, height: u32, ow: u32, oh: u32) -> Result<u64> {
    super::decode::dimensions(width, height)?;
    super::decode::dimensions(ow, oh)?;
    if !((width == ow && height == oh) || (width == oh && height == ow)) {
        return Err("Windows oriented dimensions are not a source-axis permutation".into());
    }
    Ok(u64::from(ow) * u64::from(oh) * 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_canvas_requires_complete_bounded_source_axes() {
        assert_eq!(canvas(6000, 4000, 6000, 4000).unwrap(), 96_000_000);
        assert_eq!(canvas(6000, 4000, 4000, 6000).unwrap(), 96_000_000);
        assert!(canvas(6000, 4000, 8000, 3000).is_err());
        assert!(canvas(0, 4000, 0, 4000).is_err());
        assert!(canvas(10001, 10000, 10001, 10000).is_err());
        assert_eq!(canvas(10000, 10000, 10000, 10000).unwrap(), 400_000_000);
    }
}
