use crate::{Result, check};
use focusview_analysis::Identity;
use focusview_raster::{Filter, decode_file, flatten_q8, resize_rgba};
use std::sync::atomic::AtomicBool;
/// Auto-oriented source → sRGB/opaque → centered square → Q8 cubic 224 → NCHW.
/// Page-offset/profile/format acceptance is established by the independent oracle.
pub fn prepare_file(source: &Identity, cancel: &AtomicBool) -> Result<Vec<f32>> {
    check(cancel)?;
    let raster = decode_file(source, cancel)?;
    let width = raster.pixels.width();
    let height = raster.pixels.height();
    let alpha = raster.alpha;
    let cmyk = raster.cmyk;
    let background = raster.background;
    let mut pixels = raster.pixels.into_raw();
    let side = width.min(height);
    let x = (width - side) / 2;
    let y = (height - side) / 2;
    // Move the crop toward the beginning in place; never overwrite a later source row.
    for row in 0..side {
        check(cancel)?;
        let from = ((u64::from(y + row) * u64::from(width) + u64::from(x)) * 4) as usize;
        let to = row as usize * side as usize * 4;
        pixels.copy_within(from..from + side as usize * 4, to);
    }
    pixels.truncate(side as usize * side as usize * 4);
    flatten_q8(&mut pixels, cmyk, alpha, background, cancel)?;
    let small = resize_rgba(
        side,
        side,
        &pixels,
        [224, 224],
        Filter::Cubic,
        alpha && background[3] != 255,
        cancel,
    )?;
    pixels.fill(0);
    let plane = 224 * 224;
    let means = [0.48145466f32, 0.4578275f32, 0.40821073f32];
    // Preserve the pinned C# decimal constants; their actual f32 bits are golden-tested.
    #[allow(clippy::excessive_precision)]
    let deviations = [0.26862954f32, 0.26130258f32, 0.27577711f32];
    let mut values = vec![0.; plane * 3];
    for (i, pixel) in small.as_chunks::<4>().0.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        for channel in 0..3 {
            values[channel * plane + i] =
                (f32::from(pixel[channel]) / 255. - means[channel]) / deviations[channel];
        }
    }
    check(cancel)?;
    if !source.current() {
        return Err("CLIP source changed during preprocessing.".into());
    }
    Ok(values)
}
