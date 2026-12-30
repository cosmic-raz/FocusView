use crate::{Result, Subject, check};
use focusview_matte::Stroke;
use focusview_raster::{Filter, decode_file, flatten_q8, resize_output_rgba, resize_rgba};
use std::sync::atomic::AtomicBool;
#[derive(Clone, Copy, Debug)]
pub enum Effect {
    Remove,
    Replace([u8; 4]),
    Blur { sigma: f64 },
}
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
/// The source is revalidated before decode and after composition. Preview caps
/// never exceed1600; None requests source dimensions within shared raster bounds.
pub fn render(
    subject: &Subject,
    effect: Effect,
    strokes: &[Stroke],
    max_dimension: Option<u32>,
    cancel: &AtomicBool,
) -> Result<Rendered> {
    check(cancel)?;
    subject.verify(cancel)?;
    if max_dimension.is_some_and(|cap| cap == 0 || cap > 1600) {
        return Err("Subject preview dimension must be 1–1600.".into());
    }
    let corrected = focusview_matte::correct(
        subject.width,
        subject.height,
        &subject.values,
        strokes,
        cancel,
    )?;
    let mut mask = Vec::with_capacity(corrected.len() * 4);
    for (i, value) in corrected.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        // C# multiplies in f32, then Math.Round uses ties-to-even in f64.
        let q = (*value * 255.).round_ties_even().clamp(0., 255.) as u8;
        mask.extend_from_slice(&[q, q, q, 255]);
    }
    let raster = decode_file(&subject.source, cancel)?;
    let mut width = raster.pixels.width();
    let mut height = raster.pixels.height();
    let alpha = raster.alpha;
    let palette = raster.palette;
    let mut source = raster.pixels.into_raw();
    // Preserve existing source alpha; the transparent subject output replaces it
    // with the matte, matching CopyAlpha. CMYK conversion shares the Q8 policy.
    if raster.cmyk {
        flatten_q8(&mut source, true, false, raster.background, cancel)?;
    }
    if let Some(cap) = max_dimension.filter(|cap| width.max(height) > *cap) {
        let ratio = f64::from(cap) / f64::from(width.max(height));
        let target = [
            (f64::from(width) * ratio + 0.5).floor().max(1.) as u32,
            (f64::from(height) * ratio + 0.5).floor().max(1.) as u32,
        ];
        source = resize_rgba(
            width,
            height,
            &source,
            target,
            if alpha || palette {
                Filter::Mitchell
            } else {
                Filter::Lanczos
            },
            alpha,
            cancel,
        )?;
        [width, height] = target;
    }
    let filter = if f64::from(width) * f64::from(height) > (subject.width * subject.height) as f64 {
        Filter::Mitchell
    } else {
        Filter::Lanczos
    };
    let mask = resize_output_rgba(
        subject.width as u32,
        subject.height as u32,
        &mask,
        [width, height],
        filter,
        false,
        cancel,
    )?;
    let background = if let Effect::Blur { sigma } = effect {
        Some(crate::gaussian::blur(
            width, height, &source, alpha, sigma, cancel,
        )?)
    } else {
        None
    };
    for (i, (pixel, matte)) in source
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(mask.as_chunks::<4>().0)
        .enumerate()
    {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        match effect {
            Effect::Remove => pixel[3] = matte[0],
            Effect::Replace(_) | Effect::Blur { .. } => {
                let background = if let Effect::Replace(color) = effect {
                    color
                } else {
                    background.as_ref().unwrap()[i * 4..i * 4 + 4]
                        .try_into()
                        .unwrap()
                };
                *pixel =
                    focusview_raster::over_q8([pixel[0], pixel[1], pixel[2], matte[0]], background);
            }
        }
    }
    check(cancel)?;
    subject.verify(cancel)?;
    Ok(Rendered {
        width,
        height,
        rgba: source,
    })
}
