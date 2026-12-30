//! Native OCR is initialized only on an explicit recognition request.
//! This adapter has no GUI, network, model downloader or catalog dependency.
#[derive(Default)]
pub struct NativeOcr;
impl focusview_analysis::Backend for NativeOcr {
    fn recognize_bitmap(
        &mut self,
        source: &focusview_analysis::Identity,
        bitmap: &dyn focusview_analysis::Bitmap,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> focusview_analysis::Result<String> {
        #[cfg(windows)]
        {
            native::recognize_bitmap(source, bitmap, cancel)
        }
        #[cfg(not(windows))]
        {
            let _ = (source, bitmap, cancel);
            Err("Local OCR requires Windows recognition languages.".into())
        }
    }
    fn recognize(
        &mut self,
        source: &focusview_analysis::Identity,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> focusview_analysis::Result<String> {
        #[cfg(windows)]
        {
            native::recognize(source, cancel)
        }
        #[cfg(not(windows))]
        {
            let _ = (source, cancel);
            Err("Local OCR requires Windows recognition languages.".into())
        }
    }
}
#[cfg(windows)]
mod native {
    use focusview_analysis::{Identity, Result};
    use std::{
        marker::PhantomData,
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };
    use windows::{
        Graphics::Imaging::{
            BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform,
            ColorManagementMode, ExifOrientationMode, SoftwareBitmap,
        },
        Media::Ocr::OcrEngine,
        Storage::Streams::{DataWriter, IRandomAccessStream},
        Win32::System::WinRT::{
            CreateRandomAccessStreamOnFile, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        },
        core::{Interface, PCWSTR, RuntimeType},
    };
    use windows_future::IAsyncOperation;
    struct Apartment(PhantomData<*mut ()>);
    impl Apartment {
        fn enter() -> Result<Self> {
            // SAFETY: worker-only, !Send guard balances successful initialization.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
                .map_err(|e| format!("Windows OCR initialization failed: {e}"))?;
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
    struct Bitmap(SoftwareBitmap);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            let _ = self.0.Close();
        }
    }
    struct Writer(DataWriter);
    impl Drop for Writer {
        fn drop(&mut self) {
            let _ = self.0.Close();
        }
    }
    fn check(cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            Err("OCR cancelled; no result published.".into())
        } else {
            Ok(())
        }
    }
    fn wait<T: RuntimeType + Interface>(
        operation: IAsyncOperation<T>,
        cancel: &AtomicBool,
    ) -> Result<T> {
        let mut requested = false;
        loop {
            let status = match operation.Status() {
                Ok(status) => status,
                Err(error) => {
                    let _ = operation.Close();
                    return Err(error.to_string());
                }
            };
            if status != windows_future::AsyncStatus::Started {
                break;
            }
            if !requested && cancel.load(Ordering::Acquire) {
                requested = true;
                let _ = operation.Cancel();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let result = operation.GetResults();
        let _ = operation.Close();
        if requested || cancel.load(Ordering::Acquire) {
            // A successfully completed bitmap still needs Close on cancellation.
            if let Ok(value) = result
                && let Ok(close) = value.cast::<windows::Foundation::IClosable>()
            {
                let _ = close.Close();
            }
            return Err("OCR cancelled; no result published.".into());
        }
        result.map_err(|e| e.to_string())
    }
    pub(super) fn recognize(source: &Identity, cancel: &AtomicBool) -> Result<String> {
        check(cancel)?;
        let _apartment = Apartment::enter()?;
        if !source.current() {
            return Err("OCR source is no longer current.".into());
        }
        let engine=OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_|"Windows OCR has no installed recognition language. Add a Windows language pack and try again.".to_owned())?;
        let maximum = OcrEngine::MaxImageDimension().map_err(|e| e.to_string())?;
        if maximum == 0 || maximum > 16384 {
            return Err("Windows OCR reported an unsupported bitmap limit.".into());
        }
        let wide: Vec<u16> = source
            .path
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: NUL-terminated path lives through the call; STGM_READ=0.
        let stream: IRandomAccessStream =
            unsafe { CreateRandomAccessStreamOnFile(PCWSTR(wide.as_ptr()), 0) }
                .map_err(|e| format!("OCR source cannot be opened read-only: {e}"))?;
        let stream = Stream(stream);
        let decoder = wait(
            BitmapDecoder::CreateAsync(&stream.0).map_err(|e| e.to_string())?,
            cancel,
        )?;
        let width = decoder.PixelWidth().map_err(|e| e.to_string())?;
        let height = decoder.PixelHeight().map_err(|e| e.to_string())?;
        let (scaled_width, scaled_height) = super::scaled_dimensions(width, height, maximum)?;
        let transform = BitmapTransform::new().map_err(|e| e.to_string())?;
        transform
            .SetScaledWidth(scaled_width)
            .map_err(|e| e.to_string())?;
        transform
            .SetScaledHeight(scaled_height)
            .map_err(|e| e.to_string())?;
        let operation = decoder
            .GetSoftwareBitmapTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::ColorManageToSRgb,
            )
            .map_err(|e| e.to_string())?;
        let bitmap = Bitmap(wait(operation, cancel)?);
        check(cancel)?;
        let result = wait(
            engine
                .RecognizeAsync(&bitmap.0)
                .map_err(|e| e.to_string())?,
            cancel,
        )?;
        let text = result.Text().map_err(|e| e.to_string())?.to_string();
        check(cancel)?;
        if text.len() > 64 * 1024 {
            return Err("Windows OCR text exceeds the per-image budget.".into());
        }
        if !source.current() {
            return Err("OCR source changed; result discarded.".into());
        }
        Ok(text.trim().to_owned())
    }
    pub(super) fn recognize_bitmap(
        source: &Identity,
        pixels: &dyn focusview_analysis::Bitmap,
        cancel: &AtomicBool,
    ) -> Result<String> {
        check(cancel)?;
        focusview_analysis::validate_bitmap(pixels)?;
        if !source.current() || !pixels.is_current(source) {
            return Err("Loaded OCR source is no longer current.".into());
        }
        let _apartment = Apartment::enter()?;
        let engine=OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_|"Windows OCR has no installed recognition language. Add a Windows language pack and try again.".to_owned())?;
        let maximum = OcrEngine::MaxImageDimension().map_err(|e| e.to_string())?;
        let [width, height] = pixels.dimensions();
        if maximum == 0 || maximum > 16384 || width.max(height) > maximum {
            return Err("Loaded bitmap exceeds the installed Windows OCR dimension limit.".into());
        }
        // The original current-image API converts its SoftwareBitmap to BGRA8
        // premultiplied. Reuse Windows' conversion, including alpha rounding.
        let straight = {
            let writer = Writer(DataWriter::new().map_err(|e| e.to_string())?);
            for chunk in pixels.rgba().chunks(256 * 1024) {
                check(cancel)?;
                writer.0.WriteBytes(chunk).map_err(|e| e.to_string())?;
            }
            let buffer = writer.0.DetachBuffer().map_err(|e| e.to_string())?;
            Bitmap(
                SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
                    &buffer,
                    BitmapPixelFormat::Rgba8,
                    width as i32,
                    height as i32,
                    BitmapAlphaMode::Straight,
                )
                .map_err(|e| e.to_string())?,
            )
        };
        check(cancel)?;
        let bitmap = Bitmap(
            SoftwareBitmap::ConvertWithAlpha(
                &straight.0,
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
            )
            .map_err(|e| e.to_string())?,
        );
        drop(straight);
        check(cancel)?;
        let result = wait(
            engine
                .RecognizeAsync(&bitmap.0)
                .map_err(|e| e.to_string())?,
            cancel,
        )?;
        let text = result.Text().map_err(|e| e.to_string())?.to_string();
        check(cancel)?;
        if text.len() > 64 * 1024 {
            return Err("Windows OCR text exceeds the per-image budget.".into());
        }
        if !source.current() || !pixels.is_current(source) {
            return Err("Loaded OCR source changed; result discarded.".into());
        }
        Ok(text.trim().to_owned())
    }
}
fn scaled_dimensions(
    width: u32,
    height: u32,
    maximum: u32,
) -> focusview_analysis::Result<(u32, u32)> {
    if width == 0
        || height == 0
        || maximum == 0
        || u64::from(width) * u64::from(height) > 100_000_000
    {
        return Err("OCR source is empty or exceeds the 100 megapixel budget.".into());
    }
    let scale = (f64::from(maximum) / f64::from(width.max(height))).min(1.0);
    // C# Math.Round uses ties-to-even. Preserve its scaling contract.
    Ok((
        ((f64::from(width) * scale).round_ties_even() as u32).max(1),
        ((f64::from(height) * scale).round_ties_even() as u32).max(1),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_aspect_preserving_scale() {
        assert_eq!(scaled_dimensions(4000, 2000, 2000).unwrap(), (2000, 1000));
        assert_eq!(scaled_dimensions(9, 5, 100).unwrap(), (9, 5));
        assert_eq!(scaled_dimensions(1, 10000, 100).unwrap(), (1, 100));
        assert!(scaled_dimensions(100000, 100000, 2600).is_err());
        assert!(scaled_dimensions(0, 5, 2600).is_err());
    }
}
