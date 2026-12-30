//! Viewer composition for the shared bounded JPEG XL still decoder.
use std::path::Path;
pub fn decode(
    path: &Path,
    edge: u32,
    full: bool,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<crate::windows_imaging::NativeFrame>, String> {
    let Some(decoded) = focusview_raster::jxl::decode(path, &mut cancel, |width, height| {
        if full {
            crate::windows_imaging::full_pixel_bytes(width, height, edge)?;
        }
        Ok(())
    })?
    else {
        return Ok(None);
    };
    let (width, height) = decoded.pixels.dimensions();
    let depth = decoded.bit_depth;
    let output = if !full && width.max(height) > edge {
        image::DynamicImage::ImageRgba8(decoded.pixels)
            .thumbnail(edge, edge)
            .into_rgba8()
    } else {
        decoded.pixels
    };
    Ok(Some(crate::windows_imaging::NativeFrame {
        width: output.width(),
        height: output.height(),
        oriented_width: width,
        oriented_height: height,
        description: format!(
            "JPEG XL source: {depth} bits/channel → float sRGB normalization → straight RGBA8 display; orientation applied. SDR stills only."
        ),
        editor_safe: false,
        backend: crate::decoder::DecodeBackend::RustJxl,
        rgba: output.into_raw(),
    }))
}
