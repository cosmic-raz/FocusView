//! Windows-native scaled, oriented, sRGB preview decoding.
//!
//! Matches the finalized C# ImageDecodeService's Windows.Graphics.Imaging
//! transform/ExifOrientation/ColorManageToSRgb contract, without loading .NET.
//! No WinRT object escapes the decoder thread: only bounded owned RGBA bytes.
//! Cancellation discards stale results after the current bitmap operation drains.
//! Each worker retains its decoder and stream until that operation finishes.
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform,
    ColorManagementMode, ExifOrientationMode,
};
use windows::Storage::Streams::IRandomAccessStream;
use windows::Win32::System::WinRT::{
    CreateRandomAccessStreamOnFile, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::core::{PCWSTR, RuntimeType};
use windows_future::IAsyncOperation;

pub const OUTPUT_LIMIT_BYTES: usize = 64 * 1024 * 1024;
pub const FINAL_OUTPUT_LIMIT_BYTES: usize = 400_000_000;
pub const FINAL_MAX_EDGE: u32 = 16_384;

/// Returns true when `path` carries Windows cloud-files / offline recall attributes
/// (`FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`)
/// so background thumbnail scanning never triggers unintended OneDrive/cloud hydration.
pub(crate) fn is_cloud_placeholder_or_offline(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const CLOUD_RECALL_MASK: u32 = 0x0000_1000 | 0x0004_0000 | 0x0040_0000;
    std::fs::symlink_metadata(path)
        .map(|m| (m.file_attributes() & CLOUD_RECALL_MASK) != 0)
        .unwrap_or(false)
}

#[path = "windows_shell_thumbnail.rs"]
pub(crate) mod shell_thumbnail;

#[derive(Debug, serde::Serialize)]
pub struct CodecInfo {
    pub name: String,
    pub id: String,
    pub extensions: Vec<String>,
}
/// Explicit/lazy capability inspection. Advertising an extension is not proof
/// that a particular encoded variant will decode successfully.
pub fn installed_codecs() -> Result<Vec<CodecInfo>, String> {
    let _apartment = Apartment::enter()?;
    let codecs = BitmapDecoder::GetDecoderInformationEnumerator().map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for codec in codecs.into_iter().take(128) {
        let extensions = codec
            .FileExtensions()
            .map_err(|e| e.to_string())?
            .into_iter()
            .take(128)
            .map(|e| e.to_string())
            .collect();
        result.push(CodecInfo {
            name: codec.FriendlyName().map_err(|e| e.to_string())?.to_string(),
            id: format!("{:?}", codec.CodecId().map_err(|e| e.to_string())?),
            extensions,
        });
    }
    Ok(result)
}

/// Full source pixels are never silently downscaled and called final. Reject
/// oversized surfaces before asking Windows to allocate/extract pixel data.
pub fn full_pixel_bytes(width: u32, height: u32, gpu_edge: u32) -> Result<usize, String> {
    let edge = gpu_edge.min(FINAL_MAX_EDGE);
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(4))
        .ok_or("Full-resolution size overflow")?;
    if width == 0 || height == 0 || width.max(height) > edge {
        return Err("Source exceeds the single-texture dimension limit; preview retained".into());
    }
    if bytes > FINAL_OUTPUT_LIMIT_BYTES as u64 {
        return Err("Source exceeds the 400 MiB final-surface budget; preview retained".into());
    }
    usize::try_from(bytes).map_err(|_| "Full-resolution output exceeds address space".into())
}

#[derive(Debug)]
pub struct NativeFrame {
    pub width: u32,
    pub height: u32,
    pub oriented_width: u32,
    pub oriented_height: u32,
    pub description: String,
    pub editor_safe: bool,
    pub backend: crate::decoder::DecodeBackend,
    pub rgba: Vec<u8>,
}

/// Pure integer geometry: never upscale, round the shorter edge, keep at least
/// one pixel, and reject impossible sizes before initiating native pixel work.
pub fn preview_dimensions(width: u32, height: u32, edge: u32) -> Result<(u32, u32), String> {
    if width == 0 || height == 0 || edge == 0 || edge > 4096 {
        return Err("Invalid native preview dimensions or edge limit".into());
    }
    let longest = u64::from(width.max(height));
    if longest <= u64::from(edge) {
        return Ok((width, height));
    }
    let scale = |n: u32| ((u64::from(n) * u64::from(edge) + longest / 2) / longest).max(1) as u32;
    Ok((scale(width), scale(height)))
}

fn checked_pixel_bytes(width: u32, height: u32) -> Result<usize, String> {
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(4))
        .ok_or("Native output size overflow")?;
    if width == 0 || height == 0 || bytes > OUTPUT_LIMIT_BYTES as u64 {
        return Err("Native RGBA preview exceeds the 64 MiB output budget".into());
    }
    usize::try_from(bytes).map_err(|_| "Native preview size exceeds address space".into())
}

/// Must be declared before all native values so they drop before RoUninitialize.
/// Guard cannot migrate to another thread.
pub(crate) struct Apartment(std::marker::PhantomData<*mut ()>);
impl Apartment {
    pub(crate) fn enter() -> Result<Self, String> {
        // SAFETY: all caller code runs on a dedicated decoder/test thread.
        // A successful call (including S_FALSE) is balanced exactly once.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|e| format!("Windows imaging initialization failed: {e}"))?;
        Ok(Self(std::marker::PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: !Send guard balances this thread's successful initialization.
        unsafe { RoUninitialize() };
    }
}

struct ReadStream(IRandomAccessStream);
impl Drop for ReadStream {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

fn await_native<T: RuntimeType>(
    operation: IAsyncOperation<T>,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Option<T>, String> {
    // Windows.Graphics can dereference an uninitialized pixel provider when
    // native cancellation skips the decode pipeline. Drain the operation on
    // its worker, with the stream and decoder alive, before discarding results.
    let result = operation.join();
    let _ = operation.Close();
    if cancelled() {
        return Ok(None);
    }
    result
        .map(Some)
        .map_err(|e| format!("Windows image decode failed: {e}"))
}

/// Await apartment-bound WinRT results without moving them through callbacks.
/// Used only on owned workers. Cancel and retain the operation until terminal.
pub(crate) fn await_local<T: RuntimeType>(
    operation: IAsyncOperation<T>,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<T>, String> {
    let mut requested = false;
    while operation.Status().map_err(|e| e.to_string())? == windows_future::AsyncStatus::Started {
        if cancelled() && !requested {
            requested = true;
            let _ = operation.Cancel();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = operation.GetResults();
    let _ = operation.Close();
    if requested || cancelled() {
        return Ok(None);
    }
    result.map(Some).map_err(|e| e.to_string())
}

/// Read-only file decode; paths use exact UTF-16, never lossy UTF-8 conversion.
/// Native scaling occurs before extracting pixels into application-owned memory.
pub fn decode_preview<F>(
    path: &Path,
    max_edge: u32,
    max_source_pixels: u64,
    cancelled: F,
) -> Result<Option<NativeFrame>, String>
where
    F: FnMut() -> bool,
{
    decode_preview_sized(
        path,
        crate::decoder::PreviewSize::square(max_edge),
        max_source_pixels,
        cancelled,
    )
}

pub(crate) fn decode_preview_sized<F>(
    path: &Path,
    size: crate::decoder::PreviewSize,
    max_source_pixels: u64,
    cancelled: F,
) -> Result<Option<NativeFrame>, String>
where
    F: FnMut() -> bool,
{
    decode_pixels(path, size, max_source_pixels, false, cancelled)
}

/// Exact oriented source-size RGBA8 with the same EXIF and sRGB contract as
/// the preview. Budget/texture limits are checked before native pixel decode.
pub fn decode_full<F>(
    path: &Path,
    gpu_edge: u32,
    max_source_pixels: u64,
    cancelled: F,
) -> Result<Option<NativeFrame>, String>
where
    F: FnMut() -> bool,
{
    decode_pixels(
        path,
        crate::decoder::PreviewSize::square(gpu_edge.min(FINAL_MAX_EDGE)),
        max_source_pixels,
        true,
        cancelled,
    )
}

fn decode_pixels<F>(
    path: &Path,
    size: crate::decoder::PreviewSize,
    max_source_pixels: u64,
    full_resolution: bool,
    mut cancelled: F,
) -> Result<Option<NativeFrame>, String>
where
    F: FnMut() -> bool,
{
    if cancelled() {
        return Ok(None);
    }
    let max_edge = size.longest();
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("avif"))
    {
        return crate::m5_avif::decode(path, max_edge, full_resolution, cancelled);
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    {
        let Some(still) = crate::m5_gif::preview(
            path,
            if full_resolution { u32::MAX } else { max_edge },
            cancelled,
        )?
        else {
            return Ok(None);
        };
        if full_resolution {
            full_pixel_bytes(still.source_size[0], still.source_size[1], max_edge)?;
        }
        return Ok(Some(NativeFrame {
            width: still.pixels.width(),
            height: still.pixels.height(),
            oriented_width: still.source_size[0],
            oriented_height: still.source_size[1],
            rgba: still.pixels.into_raw(),
            backend: crate::decoder::DecodeBackend::ManagedGif,
            description: still.description,
            editor_safe: false,
        }));
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webp"))
    {
        let Some(still) = crate::m5_webp::preview(
            path,
            if full_resolution { u32::MAX } else { max_edge },
            cancelled,
        )?
        else {
            return Ok(None);
        };
        if full_resolution {
            full_pixel_bytes(still.source_size[0], still.source_size[1], max_edge)?;
        }
        return Ok(Some(NativeFrame {
            width: still.pixels.width(),
            height: still.pixels.height(),
            oriented_width: still.source_size[0],
            oriented_height: still.source_size[1],
            rgba: still.pixels.into_raw(),
            backend: crate::decoder::DecodeBackend::ManagedWebP,
            description: still.description,
            editor_safe: false,
        }));
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jxl"))
    {
        return crate::m5_jxl::decode(path, max_edge, full_resolution, cancelled);
    }
    if crate::m5_color::requires_normalization(path)? {
        return crate::m5_color::decode_profiled_png(path, max_edge, full_resolution, cancelled);
    }
    crate::m5_heif::check_windows_color_policy(path)?;
    let _apartment = Apartment::enter()?;
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut wide: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    if wide.contains(&0) || wide.len() >= 32767 {
        return Err("Invalid native image path".into());
    }
    wide.push(0);
    // SAFETY: null-terminated UTF-16 outlives the call; accessMode=0 is Read,
    // and the generated COM binding enforces the requested stream interface.
    let stream: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOnFile(PCWSTR(wide.as_ptr()), 0) }
            .map_err(|e| format!("Could not open native image stream: {e}"))?;
    let stream = ReadStream(stream);
    if cancelled() {
        return Ok(None);
    }
    decode_stream_sized(
        &stream.0,
        size,
        max_source_pixels,
        full_resolution,
        &mut cancelled,
    )
}

fn decode_stream(
    stream: &IRandomAccessStream,
    max_edge: u32,
    max_source_pixels: u64,
    full_resolution: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<NativeFrame>, String> {
    decode_stream_sized(
        stream,
        crate::decoder::PreviewSize::square(max_edge),
        max_source_pixels,
        full_resolution,
        cancelled,
    )
}

fn decode_stream_sized(
    stream: &IRandomAccessStream,
    size: crate::decoder::PreviewSize,
    max_source_pixels: u64,
    full_resolution: bool,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<NativeFrame>, String> {
    let opening = BitmapDecoder::CreateAsync(stream).map_err(|e| e.to_string())?;
    let Some(decoder) = await_native(opening, &mut cancelled)? else {
        return Ok(None);
    };
    let format = decoder.BitmapPixelFormat().map_err(|e| e.to_string())?;
    let alpha = decoder.BitmapAlphaMode().map_err(|e| e.to_string())?;
    let editor_safe = matches!(
        format,
        BitmapPixelFormat::Rgba8 | BitmapPixelFormat::Bgra8 | BitmapPixelFormat::Gray8
    );
    let format_name = match format {
        BitmapPixelFormat::Rgba16 => "RGBA16 (16 bits/channel)",
        BitmapPixelFormat::Gray16 => "GRAY16 (16 bits/channel)",
        BitmapPixelFormat::Rgba8 => "RGBA8",
        BitmapPixelFormat::Bgra8 => "BGRA8",
        BitmapPixelFormat::Gray8 => "GRAY8",
        _ => "unspecified native format",
    };
    let alpha_name = match alpha {
        BitmapAlphaMode::Premultiplied => "premultiplied",
        BitmapAlphaMode::Straight => "straight",
        BitmapAlphaMode::Ignore => "opaque",
        _ => "unspecified",
    };
    let description = format!(
        "Windows decoded source: {format_name}, {alpha_name} alpha → sRGB RGBA8 display. Monitor profile/HDR output not verified."
    );
    let width = decoder.PixelWidth().map_err(|e| e.to_string())?;
    let height = decoder.PixelHeight().map_err(|e| e.to_string())?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > max_source_pixels {
        return Err("Image exceeds the native decoder's source-pixel safety limit".into());
    }
    let oriented_width = decoder.OrientedPixelWidth().map_err(|e| e.to_string())?;
    let oriented_height = decoder.OrientedPixelHeight().map_err(|e| e.to_string())?;
    let swaps_axes = oriented_width == height && oriented_height == width && width != height;
    let max_edge = size.longest();
    let (scaled_width, scaled_height) = if full_resolution {
        full_pixel_bytes(oriented_width, oriented_height, max_edge)?;
        (width, height)
    } else {
        let stored_bounds = if swaps_axes { size.transpose() } else { size };
        if stored_bounds.0 == stored_bounds.1 {
            preview_dimensions(width, height, max_edge)?
        } else {
            if stored_bounds.0 == 0 || stored_bounds.1 == 0 || max_edge > 4096 {
                return Err("Invalid native preview dimensions or edge limit".into());
            }
            stored_bounds.fit(width, height)
        }
    };
    let (output_width, output_height) = if swaps_axes {
        (scaled_height, scaled_width)
    } else {
        (scaled_width, scaled_height)
    };
    let expected_bytes = if full_resolution {
        full_pixel_bytes(output_width, output_height, max_edge)?
    } else {
        checked_pixel_bytes(output_width, output_height)?
    };
    if cancelled() {
        return Ok(None);
    }
    let transform = BitmapTransform::new().map_err(|e| e.to_string())?;
    transform
        .SetInterpolationMode(BitmapInterpolationMode::Fant)
        .map_err(|e| e.to_string())?;
    transform
        .SetScaledWidth(scaled_width)
        .map_err(|e| e.to_string())?;
    transform
        .SetScaledHeight(scaled_height)
        .map_err(|e| e.to_string())?;
    let pending_pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Straight,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )
        .map_err(|e| e.to_string())?;
    let Some(provider) = await_native(pending_pixels, &mut cancelled)? else {
        return Ok(None);
    };
    let pixels = provider.DetachPixelData().map_err(|e| e.to_string())?;
    if pixels.len() != expected_bytes {
        return Err(format!(
            "Native decoder returned {} bytes; expected {expected_bytes}",
            pixels.len()
        ));
    }
    if cancelled() {
        return Ok(None);
    }
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(expected_bytes)
        .map_err(|_| "Could not allocate native RGBA preview")?;
    // Copy in bounded chunks with cancellation checks; a Vec cannot adopt the
    // WinRT allocator's Array pointer. The Array drops before closing the stream.
    for chunk in pixels.chunks(256 * 1024) {
        if cancelled() {
            return Ok(None);
        }
        rgba.extend_from_slice(chunk);
    }
    Ok(Some(NativeFrame {
        width: output_width,
        height: output_height,
        oriented_width,
        oriented_height,
        description,
        editor_safe,
        backend: crate::decoder::DecodeBackend::WindowsNative,
        rgba,
    }))
}

/// Lazy Shell/Windows video thumbnail, without creating a MediaPlayer or audio.
pub fn decode_video_thumbnail(
    path: &Path,
    edge: u32,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Option<NativeFrame>, String> {
    use std::time::Instant;
    use windows::Storage::{
        FileProperties::{ThumbnailMode, ThumbnailOptions, ThumbnailType},
        StorageFile,
    };
    use windows::core::Interface;
    if cancelled() {
        return Ok(None);
    }
    let cloud_only = is_cloud_placeholder_or_offline(path);
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut timed_cancel = || cancelled() || Instant::now() >= deadline;
    let _apartment = Apartment::enter()?;
    let op = StorageFile::GetFileFromPathAsync(&crate::native_shell::storage_path(path)?)
        .map_err(|e| e.to_string())?;
    let Some(file) = await_local(op, &mut timed_cancel)? else {
        if Instant::now() >= deadline {
            return Err("Windows video thumbnail request timed out".into());
        }
        return Ok(None);
    };
    let options = if cloud_only {
        ThumbnailOptions::ResizeThumbnail | ThumbnailOptions::ReturnOnlyIfCached
    } else {
        ThumbnailOptions::ResizeThumbnail
    };
    let op = file
        .GetThumbnailAsync(ThumbnailMode::VideosView, edge, options)
        .map_err(|e| e.to_string())?;
    let Some(thumbnail) = await_local(op, &mut timed_cancel)? else {
        if Instant::now() >= deadline {
            return Err("Windows video thumbnail request timed out".into());
        }
        return Ok(None);
    };
    if thumbnail.Type().map_err(|e| e.to_string())? != ThumbnailType::Image {
        return Err("No video frame thumbnail is available from Windows".into());
    }
    let stream = ReadStream(thumbnail.cast().map_err(|e| e.to_string())?);
    decode_stream(&stream.0, edge, 16_000_000, false, &mut timed_cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "explicit local installed Windows decoder inventory"]
    fn record_installed_m5_codecs() {
        let codecs = installed_codecs().unwrap();
        println!("{codecs:#?}");
        let folder =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-native-acceptance-20261023");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("windows-codecs.txt"), format!("{codecs:#?}")).unwrap();
    }

    #[test]
    #[ignore = "manual independently generated installed-codec and CMYK fixture acceptance"]
    fn verify_m5_installed_format_fixtures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts/m5-native-acceptance-20261023/format-fixtures");
        let mut report = String::new();
        for (name, width, height, expected, tolerance) in [
            ("avif-709.avif", 240, 150, [128, 64, 32], 4),
            ("avif-patches.avif", 240, 150, [128, 65, 32], 4),
            ("avif-magick.avif", 240, 150, [128, 64, 32], 4),
            ("heic-709.heic", 240, 150, [128, 64, 32], 4),
            ("jxl-patches.jxl", 240, 150, [128, 64, 32], 2),
            ("cmyk-profiled.jpg", 240, 150, [149, 92, 67], 4),
        ] {
            let path = root.join(name);
            let before = std::fs::read(&path).unwrap();
            let preview = match decode_preview(&path, 4096, 100_000_000, || false) {
                Ok(Some(frame)) => frame,
                Err(error) if name == "jxl-patches.jxl" && error.contains("0x88982F8B") => {
                    report.push_str(&format!("{name}: codec advertised but failed component initialization: {error}; NOT verified supported\n"));
                    continue;
                }
                result => panic!("{name}: {result:?}"),
            };
            let full = decode_full(&path, 8192, 100_000_000, || false)
                .unwrap()
                .unwrap();
            println!("{name}: {:?}", &full.rgba[..4]);
            assert_eq!((full.width, full.height), (width, height), "{name}");
            assert_eq!(preview.rgba, full.rgba, "{name}");
            let thumbnail = decode_preview(&path, 80, 100_000_000, || false)
                .unwrap()
                .unwrap();
            assert_eq!(
                (thumbnail.width, thumbnail.height),
                (80, 50),
                "{name}: thumbnail aspect ratio"
            );
            for (actual, expected) in full.rgba[..3].iter().zip(expected) {
                assert!(
                    (i32::from(*actual) - expected).abs() <= tolerance,
                    "{name}: {actual} vs {expected}"
                );
            }
            assert_eq!(before, std::fs::read(&path).unwrap());
            report.push_str(&format!("{name}: {width}x{height}, first pixel {:?}, preview/full exact, source unchanged; {}\n",&full.rgba[..4],full.description));
        }
        let dng = decode_preview(
            &root.join("neutral-synthetic.dng"),
            4096,
            100_000_000,
            || false,
        );
        match dng {
            Ok(Some(frame)) => { assert_eq!((frame.width,frame.height),(320,240)); report.push_str(&format!("Synthetic DNG: 320x240, first pixel {:?}; decode succeeded, photometric/camera parity NOT certified\n",&frame.rgba[..4])); },
            result => report.push_str(&format!("Synthetic DNG: conditional decoder unavailable/unsupported: {result:?}; NOT verified supported\n")),
        }
        std::fs::write(
            root.parent().unwrap().join("format-fixture-results.txt"),
            &report,
        )
        .unwrap();
        println!("{report}");
    }
    #[test]
    #[ignore = "manual CC0 camera RAW fixture acceptance; source files remain local"]
    fn verify_m5_real_camera_raw_fixtures() {
        use sha2::{Digest, Sha256};
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-continue-20261023/raw-cc0");
        let mut report = String::new();
        for name in ["Sony-a7III.ARW", "Ricoh-GR-III.DNG"] {
            let path = root.join(name);
            let before = Sha256::digest(std::fs::read(&path).unwrap());
            assert!(
                decode_preview(&path, 1024, 100_000_000, || true)
                    .unwrap()
                    .is_none()
            );
            let timer = std::time::Instant::now();
            let preview = decode_preview(&path, 1024, 100_000_000, || false)
                .unwrap()
                .unwrap();
            let millis = timer.elapsed().as_secs_f64() * 1000.0;
            assert!(preview.width.max(preview.height) <= 1024);
            assert!(
                u64::from(preview.oriented_width) * u64::from(preview.oriented_height) > 20_000_000
            );
            let (low, high) = preview
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .fold((255u8, 0u8), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
            assert!(
                high - low > 100,
                "RAW must present real scene contrast, not a blank surface"
            );
            image::save_buffer(
                root.join(format!("{name}-windows.png")),
                &preview.rgba,
                preview.width,
                preview.height,
                image::ColorType::Rgba8,
            )
            .unwrap();
            assert_eq!(before, Sha256::digest(std::fs::read(&path).unwrap()));
            report.push_str(&format!("{name}: source {}x{}, preview {}x{}, {:.2}ms, range {low}..{high}, source SHA unchanged; {}\n",preview.oriented_width,preview.oriented_height,preview.width,preview.height,millis,preview.description));
        }
        std::fs::write(root.join("windows-results.txt"), &report).unwrap();
        println!("{report}");
    }
    use image::{ImageEncoder, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "focusview-native-{}-{nonce}-{label}",
                std::process::id()
            ));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn load(path: &Path, edge: u32) -> NativeFrame {
        decode_preview(path, edge, 100_000_000, || false)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn geometry_never_upscales_and_stays_in_budget() {
        assert_eq!(preview_dimensions(8000, 4000, 4096).unwrap(), (4096, 2048));
        assert_eq!(preview_dimensions(4000, 8000, 2048).unwrap(), (1024, 2048));
        assert_eq!(preview_dimensions(320, 200, 4096).unwrap(), (320, 200));
        assert_eq!(preview_dimensions(1, 100_000, 4096).unwrap(), (1, 4096));
        assert!(preview_dimensions(0, 10, 4096).is_err());
        assert!(preview_dimensions(10, 10, 0).is_err());
        assert!(preview_dimensions(10, 10, 8192).is_err());
        assert_eq!(checked_pixel_bytes(4096, 4096).unwrap(), OUTPUT_LIMIT_BYTES);
        assert!(checked_pixel_bytes(u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn full_surface_limits_reject_without_downscaling() {
        assert_eq!(full_pixel_bytes(6000, 4000, 8192).unwrap(), 96_000_000);
        assert_eq!(
            full_pixel_bytes(10_000, 10_000, 16_384).unwrap(),
            400_000_000
        );
        assert!(full_pixel_bytes(16_384, 6_400, 16_384).is_err());
        assert!(full_pixel_bytes(9000, 16, 8192).is_err());
        assert!(full_pixel_bytes(17_000, 16, 32_768).is_err());
        assert!(full_pixel_bytes(5000, 16, 4096).is_err());
        assert!(full_pixel_bytes(0, 16, 8192).is_err());
        assert!(full_pixel_bytes(u32::MAX, u32::MAX, u32::MAX).is_err());
    }

    #[test]
    fn full_and_preview_keep_orientation_and_source_geometry() {
        let fixture = Fixture::new("final-orientation");
        let path = fixture.path("rotated.jpg");
        std::fs::write(&path, jpeg_with_orientation(6)).unwrap();
        let preview = load(&path, 32);
        let full = decode_full(&path, 8192, 100_000_000, || false)
            .unwrap()
            .unwrap();
        assert_eq!((full.width, full.height), (64, 96));
        assert_eq!(
            (preview.oriented_width, preview.oriented_height),
            (full.oriented_width, full.oriented_height)
        );
        assert!(full.width > preview.width && full.height > preview.height);
    }

    #[test]
    fn rgba_and_straight_alpha_survive_native_png_decode() {
        let fixture = Fixture::new("alpha");
        let path = fixture.path("alpha.png");
        RgbaImage::from_pixel(3, 2, Rgba([12, 34, 56, 128]))
            .save(&path)
            .unwrap();
        let native = load(&path, 4096);
        assert_eq!((native.width, native.height), (3, 2));
        assert_eq!((native.oriented_width, native.oriented_height), (3, 2));
        assert_eq!(&native.rgba[..4], &[12, 34, 56, 128]);
        assert_eq!(native.rgba.len(), 24);
        // No decoder/stream handle may remain in the CPU/GPU cache.
        std::fs::rename(&path, fixture.path("renamed.png")).expect("native handles released");
    }

    #[test]
    fn scaled_jpeg_is_bounded_without_full_source_rgba_output() {
        let fixture = Fixture::new("scaled");
        let path = fixture.path("large.jpg");
        RgbImage::from_pixel(6000, 1000, Rgb([245, 85, 26]))
            .save(&path)
            .unwrap();
        let native = load(&path, 1500);
        assert_eq!((native.width, native.height), (1500, 250));
        assert_eq!(
            (native.oriented_width, native.oriented_height),
            (6000, 1000)
        );
        assert_eq!(native.rgba.len(), 1500 * 250 * 4);
        assert!((native.rgba[0] as i32 - 245).abs() < 4);
    }

    #[test]
    fn bmp_and_tiff_use_the_same_native_pixel_contract() {
        let fixture = Fixture::new("formats");
        for (name, format) in [
            ("source.bmp", ImageFormat::Bmp),
            ("source.tiff", ImageFormat::Tiff),
        ] {
            let path = fixture.path(name);
            RgbImage::from_pixel(7, 5, Rgb([33, 66, 99]))
                .save_with_format(&path, format)
                .unwrap();
            let native = load(&path, 4096);
            assert_eq!((native.width, native.height), (7, 5));
            assert_eq!(&native.rgba[..4], &[33, 66, 99, 255]);
        }
    }

    #[test]
    fn unicode_path_and_readonly_original_are_preserved() {
        let fixture = Fixture::new("unicode");
        let path = fixture.path("বাংলা-画像-é.png");
        RgbaImage::from_pixel(8, 5, Rgba([5, 9, 17, 255]))
            .save(&path)
            .unwrap();
        let before = std::fs::read(&path).unwrap();
        let original_permissions = std::fs::metadata(&path).unwrap().permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).unwrap();
        let decoded = decode_preview(&path, 4096, 100_000_000, || false);
        let after = std::fs::read(&path).unwrap();
        std::fs::set_permissions(&path, original_permissions).unwrap();
        assert!(decoded.unwrap().is_some());
        assert_eq!(before, after);
    }

    #[test]
    fn malformed_sources_and_oversized_headers_fail_safely() {
        let fixture = Fixture::new("invalid");
        let path = fixture.path("corrupt.png");
        std::fs::write(&path, b"not an image").unwrap();
        assert!(decode_preview(&path, 4096, 100_000_000, || false).is_err());
        let valid = fixture.path("bounded.png");
        RgbaImage::from_pixel(20, 20, Rgba([0, 0, 0, 255]))
            .save(&valid)
            .unwrap();
        assert!(decode_preview(&valid, 4096, 100, || false).is_err());
        assert!(
            decode_preview(Path::new("Z:/not-present/image.jpg"), 4096, 100, || true)
                .unwrap()
                .is_none()
        );
    }

    fn jpeg_with_orientation(orientation: u16) -> Vec<u8> {
        let mut source = RgbImage::new(96, 64);
        for (x, y, pixel) in source.enumerate_pixels_mut() {
            let i = (y / 32) * 3 + (x / 32);
            *pixel = Rgb(match i {
                0 => [230, 20, 30],
                1 => [20, 230, 30],
                2 => [20, 30, 230],
                3 => [230, 230, 20],
                4 => [230, 20, 230],
                _ => [20, 230, 230],
            });
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 98)
            .encode_image(&source)
            .unwrap();
        // Minimal little-endian TIFF IFD containing EXIF Orientation (SHORT).
        let mut app1 = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        app1.extend_from_slice(&orientation.to_le_bytes());
        app1.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut tagged = vec![0xff, 0xd8, 0xff, 0xe1];
        tagged.extend_from_slice(&u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        tagged.extend_from_slice(&app1);
        tagged.extend_from_slice(&jpeg[2..]);
        tagged
    }

    #[test]
    fn all_eight_exif_orientations_match_asymmetric_reference_grid() {
        let fixture = Fixture::new("orientation");
        // Values are source cell indices in output row-major order.
        let expected = [
            vec![0, 1, 2, 3, 4, 5],
            vec![2, 1, 0, 5, 4, 3],
            vec![5, 4, 3, 2, 1, 0],
            vec![3, 4, 5, 0, 1, 2],
            vec![0, 3, 1, 4, 2, 5],
            vec![3, 0, 4, 1, 5, 2],
            vec![5, 2, 4, 1, 3, 0],
            vec![2, 5, 1, 4, 0, 3],
        ];
        let colors = [
            [230, 20, 30],
            [20, 230, 30],
            [20, 30, 230],
            [230, 230, 20],
            [230, 20, 230],
            [20, 230, 230],
        ];
        for orientation in 1u16..=8 {
            let path = fixture.path(&format!("orientation-{orientation}.jpg"));
            std::fs::write(&path, jpeg_with_orientation(orientation)).unwrap();
            let decoded = load(&path, 4096);
            let (columns, rows) = if orientation >= 5 { (2, 3) } else { (3, 2) };
            assert_eq!((decoded.width, decoded.height), (columns * 32, rows * 32));
            for (index, original) in expected[(orientation - 1) as usize].iter().enumerate() {
                let x = (index as u32 % columns) * 32 + 16;
                let y = (index as u32 / columns) * 32 + 16;
                let offset = ((y * decoded.width + x) * 4) as usize;
                for (channel, expected_channel) in colors[*original].iter().enumerate() {
                    assert!(
                        (decoded.rgba[offset + channel] as i32 - *expected_channel).abs() < 12,
                        "orientation {orientation}, cell {index}, channel {channel}"
                    );
                }
            }
        }
    }

    #[test]
    fn embedded_linear_rgb_profile_is_converted_to_srgb_not_ignored() {
        // A reproducible linear-sRGB matrix profile generated with LittleCMS2.
        // It is test data created for this project, not a redistributed photo.
        let hex = concat!(
            "000002586c636d73044000006d6e74725247422058595a2007ea00010001000000000000616373704150504c0000000000000000000000000000000000000000000000000000f6d6000100000000d32d6c636d7300000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000b646573630000010800000034637072740000013c0000004c777470740000018800000014636861640000019c0000002c7258595a000001c8000000146258595a000001dc000000146758595a000001f0000000147254524300000204000000106754524300000214000000106254524300000224000000106368726d0000023400000024",
            "6d6c756300000000000000010000000c656e5553000000180000001c0052004700420020006200750069006c0074002d0069006e6d6c756300000000000000010000000c656e5553000000300000001c004e006f00200063006f0070007900720069006700680074002c002000750073006500200066007200650065006c007958595a20000000000000f6d6000100000000d32d736633320000000000010c42000005defffff325000007930000fd90fffffba1fffffda2000003dc0000c06e58595a200000000000006fa0000038f50000039058595a20000000000000249f00000f840000b6c358595a2000000000000062970000b787000018d97061726100000000000000000001000070617261000000000000000000010000706172610000000000000000000100006368726d00000000000300000000a3d70000547b00004ccd0000999a0000266600000f5c"
        );
        let profile: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let fixture = Fixture::new("icc");
        let path = fixture.path("linear-rgb.png");
        let image = RgbaImage::from_pixel(8, 8, Rgba([128, 64, 32, 255]));
        let mut png = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder.set_icc_profile(profile).unwrap();
        encoder
            .write_image(image.as_raw(), 8, 8, image::ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(&path, png).unwrap();
        let decoded = load(&path, 4096);
        // Analytical sRGB encoding of the linear input (including 8-bit rounding).
        let expected = [188i32, 137, 99];
        for (channel, expected) in expected.into_iter().enumerate() {
            assert!(
                (decoded.rgba[channel] as i32 - expected).abs() <= 4,
                "ICC conversion channel {channel}: {} vs {expected}",
                decoded.rgba[channel]
            );
        }
    }

    /// Explicit developer acceptance command; normal CI never creates a native
    /// UI fixture set. Every invocation creates a fresh ignored directory.
    #[test]
    #[ignore = "manual native UI acceptance fixtures"]
    fn emit_native_acceptance_fixtures() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!("native-imaging-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("01-normal.jpg"), jpeg_with_orientation(1)).unwrap();
        std::fs::write(root.join("02-portrait-exif6.jpg"), jpeg_with_orientation(6)).unwrap();
        let mut alpha = RgbaImage::new(192, 96);
        for (x, _, p) in alpha.enumerate_pixels_mut() {
            *p = if x < 96 {
                Rgba([245, 85, 26, 255])
            } else {
                Rgba([245, 85, 26, 128])
            };
        }
        alpha.save(root.join("03-alpha.png")).unwrap();
        std::fs::write(root.join("04-corrupt.jpg"), b"not a jpeg").unwrap();
        let oriented = load(&root.join("02-portrait-exif6.jpg"), 4096);
        assert_eq!((oriented.width, oriented.height), (64, 96));
        println!("NATIVE_ACCEPTANCE_FOLDER={}", root.display());
        println!(
            "NATIVE_ORIENTED_FILE={}",
            root.join("02-portrait-exif6.jpg").display()
        );
    }

    #[test]
    fn cancelled_native_pixel_request_drains_before_the_next_thumbnail() {
        use windows::Storage::StorageFile;

        let fixture = Fixture::new("cancelled-pixels");
        let path = fixture.path("thumbnail.png");
        let color = [12, 34, 56, 255];
        RgbaImage::from_pixel(1024, 512, Rgba(color))
            .save(&path)
            .unwrap();

        {
            let _apartment = Apartment::enter().unwrap();
            let file = StorageFile::GetFileFromPathAsync(
                &crate::native_shell::storage_path(&path).unwrap(),
            )
            .unwrap()
            .join()
            .unwrap();
            let stream = file.OpenReadAsync().unwrap().join().unwrap();
            let decoder = BitmapDecoder::CreateAsync(&stream).unwrap().join().unwrap();
            let transform = BitmapTransform::new().unwrap();
            transform.SetScaledWidth(256).unwrap();
            transform.SetScaledHeight(128).unwrap();

            // Supersede a real pixel operation after submission, while its
            // inputs still belong to the worker. Reuse the same live decoder.
            for _ in 0..8 {
                let operation = decoder
                    .GetPixelDataTransformedAsync(
                        BitmapPixelFormat::Rgba8,
                        BitmapAlphaMode::Straight,
                        &transform,
                        ExifOrientationMode::RespectExifOrientation,
                        ColorManagementMode::ColorManageToSRgb,
                    )
                    .unwrap();
                assert!(await_native(operation, &mut || true).unwrap().is_none());
            }
        }

        let thumb = crate::thumbnails::decode_thumb(&path, || false)
            .unwrap()
            .unwrap();
        assert_eq!(thumb.size, [256, 128]);
        assert_eq!(&thumb.rgba[..4], &color);
        std::fs::rename(&path, fixture.path("renamed.png")).expect("native handles released");
    }
}
