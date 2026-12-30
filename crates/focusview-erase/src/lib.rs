//! Optional local erase engine. No GUI, catalog, transport or startup I/O.
#![forbid(unsafe_code)]
mod service;
use focusview_matte::erase::{Context, Stroke, plan, rasterize};
use focusview_models::{ERASE, Reader};
use focusview_onnx::{CpuSession, Element, Input, Runtime, TensorSpec};
use focusview_raster::{Filter, Raster, flatten_q8, gaussian_q8, over_q8, resize_output_rgba};
pub use service::{Command, Event, Output, Preview, Service};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub type Result<T> = std::result::Result<T, String>;
const EDGE: u32 = 512;
#[derive(Clone, Copy, Debug)]
pub enum Stage {
    Preparing,
    Inpainting,
    Composing,
}
pub struct Erased {
    pub size: [u32; 2],
    pub context: Context,
    pub rgba: Vec<u8>,
}
pub struct Eraser {
    models: PathBuf,
    runtime: PathBuf,
    session: Option<CpuSession>,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Erase cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
fn filter(from: [u32; 2], to: [u32; 2], palette: bool) -> Filter {
    if palette || u64::from(to[0]) * u64::from(to[1]) > u64::from(from[0]) * u64::from(from[1]) {
        Filter::Mitchell
    } else {
        Filter::Lanczos
    }
}
impl Eraser {
    pub fn new(models: PathBuf, runtime: PathBuf) -> Self {
        Self {
            models,
            runtime,
            session: None,
        }
    }
    pub fn unload(&mut self) {
        self.session = None;
    }
    fn session(&mut self, cancel: &AtomicBool) -> Result<&mut CpuSession> {
        if self.session.is_none() {
            check(cancel)?;
            let files = Arc::new(Reader::open(self.models.clone())?);
            let runtime = Runtime::load(self.runtime.clone(), cancel)?;
            self.session = Some(CpuSession::load(
                runtime,
                files,
                &ERASE.pin()?,
                &[
                    TensorSpec {
                        name: "image",
                        element: Element::F32,
                        shape: &[1, 3, 512, 512],
                    },
                    TensorSpec {
                        name: "mask",
                        element: Element::F32,
                        shape: &[1, 1, 512, 512],
                    },
                ],
                &[TensorSpec {
                    name: "output",
                    element: Element::F32,
                    shape: &[1, 3, 512, 512],
                }],
                cancel,
            )?);
        }
        Ok(self.session.as_mut().unwrap())
    }
    /// Input is decoded/oriented/profile-corrected. Caller owns source proof and
    /// publication. Like the reference, erase flattens source alpha to RGB.
    pub fn apply(
        &mut self,
        raster: Raster,
        strokes: &[Stroke],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Stage),
    ) -> Result<Erased> {
        check(cancel)?;
        progress(Stage::Preparing);
        let size = [raster.pixels.width(), raster.pixels.height()];
        let context = plan(size, strokes, cancel)?;
        let mask = rasterize(size, strokes, context, [EDGE, EDGE], cancel)?;
        if !mask.iter().any(|&v| v != 0) {
            return Err("Nothing is marked at model resolution. Use a larger erase brush.".into());
        }
        let palette = raster.palette;
        let mut source = raster.pixels.into_raw();
        flatten_q8(
            &mut source,
            raster.cmyk,
            raster.alpha,
            raster.background,
            cancel,
        )?;
        let mut patch = vec![0; context.width as usize * context.height as usize * 4];
        for y in 0..context.height {
            check(cancel)?;
            let at = (((context.y + y) * size[0] + context.x) * 4) as usize;
            let to = (y * context.width * 4) as usize;
            patch[to..to + context.width as usize * 4]
                .copy_from_slice(&source[at..at + context.width as usize * 4]);
        }
        let resized = resize_output_rgba(
            context.width,
            context.height,
            &patch,
            [EDGE, EDGE],
            filter([context.width, context.height], [EDGE, EDGE], palette),
            false,
            cancel,
        )?;
        patch.fill(0);
        drop(patch);
        let plane = (EDGE * EDGE) as usize;
        let mut image = vec![0f32; plane * 3];
        let mut mask_input = vec![0f32; plane];
        for (i, p) in resized.as_chunks::<4>().0.iter().enumerate() {
            if i % 4096 == 0 {
                check(cancel)?;
            }
            for c in 0..3 {
                image[c * plane + i] = f32::from(p[2 - c]) / 255.;
            }
            mask_input[i] = if mask[i] == 0 { 0. } else { 1. };
        }
        progress(Stage::Inpainting);
        let run = self.session(cancel)?.run(
            &[
                Input::F32 {
                    name: "image",
                    shape: &[1, 3, 512, 512],
                    data: &image,
                },
                Input::F32 {
                    name: "mask",
                    shape: &[1, 1, 512, 512],
                    data: &mask_input,
                },
            ],
            "output",
            cancel,
        );
        image.fill(0.);
        mask_input.fill(0.);
        let generated = run?;
        if generated.shape != [1, 3, 512, 512] {
            return Err("Erase model returned unexpected dimensions.".into());
        }
        let rgba = convert(&generated.values, cancel)?;
        progress(Stage::Composing);
        let filter = filter([EDGE, EDGE], [context.width, context.height], false);
        let mut patch = resize_output_rgba(
            EDGE,
            EDGE,
            &rgba,
            [context.width, context.height],
            filter,
            false,
            cancel,
        )?;
        let mut gray = vec![0; plane * 4];
        for (i, &v) in mask.iter().enumerate() {
            gray[i * 4..i * 4 + 4].copy_from_slice(&[v, v, v, 255]);
        }
        let gray = resize_output_rgba(
            EDGE,
            EDGE,
            &gray,
            [context.width, context.height],
            filter,
            false,
            cancel,
        )?;
        let sigma = (f64::from(context.width.min(context.height)) / f64::from(EDGE)).clamp(0.6, 3.);
        let alpha = gaussian_q8(context.width, context.height, &gray, false, sigma, cancel)?;
        for y in 0..context.height {
            check(cancel)?;
            for x in 0..context.width {
                let at = ((y * context.width + x) * 4) as usize;
                let to = (((context.y + y) * size[0] + context.x + x) * 4) as usize;
                let background = source[to..to + 4].try_into().unwrap();
                source[to..to + 4].copy_from_slice(&over_q8(
                    [patch[at], patch[at + 1], patch[at + 2], alpha[at]],
                    background,
                ));
            }
        }
        patch.fill(0);
        check(cancel)?;
        Ok(Erased {
            size,
            context,
            rgba: source,
        })
    }
}
fn convert(values: &[f32], cancel: &AtomicBool) -> Result<Vec<u8>> {
    check(cancel)?;
    let plane = (EDGE * EDGE) as usize;
    if values.len() != plane * 3 || values.iter().any(|v| !v.is_finite()) {
        return Err("Erase model returned invalid pixel values.".into());
    }
    let low = values.iter().copied().fold(f32::INFINITY, f32::min);
    let high = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let scale = if high <= 1.5 && low >= -0.5 { 255. } else { 1. };
    let mut rgba = vec![0; plane * 4];
    for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        for c in 0..3 {
            p[c] = (values[(2 - c) * plane + i] * scale)
                .round_ties_even()
                .clamp(0., 255.) as u8;
        }
        p[3] = 255;
    }
    Ok(rgba)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bgr_output_range_ties_alpha_and_invalid_data_are_guarded() {
        let c = AtomicBool::new(false);
        let plane = (EDGE * EDGE) as usize;
        let mut values = vec![0.; plane * 3];
        values[0] = 0.5 / 255.;
        values[plane] = 1.5 / 255.;
        values[plane * 2] = 2.5 / 255.;
        assert_eq!(&convert(&values, &c).unwrap()[..4], &[2, 2, 0, 255]);
        values[0] = 2.;
        assert_eq!(&convert(&values, &c).unwrap()[..4], &[0, 0, 2, 255]);
        values[0] = f32::NAN;
        assert!(convert(&values, &c).is_err());
        values[0] = f32::INFINITY;
        assert!(convert(&values, &c).is_err());
        assert!(convert(&[], &c).is_err());
        assert!(convert(&values, &AtomicBool::new(true)).is_err());
    }
}
