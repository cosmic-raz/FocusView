use crate::{Plan, Result, Scale, tiles};
use focusview_models::{Reader, UPSCALE};
use focusview_onnx::{CpuSession, Element, ExecutionProvider, Input, Runtime, TensorSpec};
use focusview_raster::{Filter, Raster, flatten_q8, resize_output_rgba};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub const TILE_SIZE: u32 = 128;
pub const TILE_PADDING: u32 = 16;
// The shared raster output contract bounds every intermediate at 100 MP.
// Admission happens before model access; Enhance 1x still runs a 2x pass.
const MAX_INTERMEDIATE_PIXELS: u64 = 100_000_000;
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub pass: u32,
    pub passes: u32,
    pub completed: usize,
    pub total: usize,
}
pub struct Enhanced {
    pub plan: Plan,
    pub rgba: Vec<u8>,
    pub provider: ExecutionProvider,
}
pub struct Upscaler {
    models: PathBuf,
    runtime: PathBuf,
    session: Option<CpuSession>,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Super-resolution cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
fn allocate(bytes: usize) -> Result<Vec<u8>> {
    if bytes > 400_000_000 {
        return Err("Super-resolution buffer exceeds 400 MB.".into());
    }
    let mut v = Vec::new();
    v.try_reserve_exact(bytes)
        .map_err(|_| "Cannot reserve the bounded super-resolution buffer")?;
    v.resize(bytes, 0);
    Ok(v)
}
impl Upscaler {
    /// No filesystem access, native environment, session or thread.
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
            self.session = Some(CpuSession::load_prefer_directml(
                runtime,
                files,
                &UPSCALE.pin()?,
                &[TensorSpec {
                    name: "input",
                    element: Element::F32,
                    shape: &[1, 3, -1, -1],
                }],
                &[TensorSpec {
                    name: "output",
                    element: Element::F32,
                    shape: &[1, 3, -1, -1],
                }],
                cancel,
            )?);
        }
        Ok(self.session.as_mut().unwrap())
    }
    /// Consumes an already decoded/auto-oriented/profile-corrected raster.
    /// The caller owns source identity/fingerprint and protected publication.
    pub fn apply(
        &mut self,
        raster: Raster,
        scale: Scale,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Enhanced> {
        check(cancel)?;
        let source = [raster.pixels.width(), raster.pixels.height()];
        let plan = Plan::new(source, scale)?;
        let factor = 1u64 << plan.passes;
        if u64::from(source[0]) * u64::from(source[1]) * factor * factor > MAX_INTERMEDIATE_PIXELS {
            return Err("The model's intermediate output exceeds this build's 100 MP limit. Choose a smaller source or scale.".into());
        }
        let total = plan.total_tiles(TILE_SIZE)?;
        let mut rgba = raster.pixels.into_raw();
        if rgba.len() as u64 != u64::from(source[0]) * u64::from(source[1]) * 4 {
            return Err("Invalid super-resolution raster length.".into());
        }
        let alpha = if raster.alpha {
            Some(
                rgba.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[3])
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        // Match ordinary RGB AlphaRemove; retain the explicit RGB boundary for
        // unprofiled CMYK instead of exposing raw CMY as RGB to the network.
        flatten_q8(
            &mut rgba,
            raster.cmyk,
            raster.alpha,
            raster.background,
            cancel,
        )?;
        let mut current = allocate(rgba.len() / 4 * 3)?;
        for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
            if i % 4096 == 0 {
                check(cancel)?;
            }
            current[i * 3..i * 3 + 3].copy_from_slice(&p[..3]);
        }
        rgba.fill(0);
        drop(rgba);
        let mut size = source;
        let mut completed = 0;
        let session = self.session(cancel)?;
        let provider = session.provider();
        for pass in 1..=plan.passes {
            let next = one_pass(
                session,
                size,
                &current,
                Progress {
                    pass,
                    passes: plan.passes,
                    completed,
                    total,
                },
                cancel,
                progress,
            )?;
            current.fill(0);
            current = next;
            size = [size[0] * 2, size[1] * 2];
            completed = progress_count(source, pass)?;
        }
        let mut rgba = allocate(current.len() / 3 * 4)?;
        for (i, p) in current.as_chunks::<3>().0.iter().enumerate() {
            if i % 4096 == 0 {
                check(cancel)?;
            }
            rgba[i * 4..i * 4 + 3].copy_from_slice(p);
            rgba[i * 4 + 3] = 255;
        }
        current.fill(0);
        drop(current);
        if plan.scale == Scale::Enhance {
            rgba = resize_output_rgba(
                size[0],
                size[1],
                &rgba,
                plan.target,
                Filter::Lanczos,
                false,
                cancel,
            )?;
        }
        if let Some(alpha) = alpha {
            let mut mask = allocate(alpha.len() * 4)?;
            for (i, a) in alpha.into_iter().enumerate() {
                if i % 4096 == 0 {
                    check(cancel)?;
                }
                mask[i * 4..i * 4 + 4].copy_from_slice(&[a, a, a, 255]);
            }
            let mask = resize_output_rgba(
                source[0],
                source[1],
                &mask,
                plan.target,
                Filter::Lanczos,
                false,
                cancel,
            )?;
            for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                if i % 4096 == 0 {
                    check(cancel)?;
                }
                p[3] = mask[i * 4];
            }
        }
        check(cancel)?;
        Ok(Enhanced {
            plan,
            rgba,
            provider,
        })
    }
}
fn progress_count(source: [u32; 2], passes: u32) -> Result<usize> {
    let mut size = source;
    let mut total = 0;
    for _ in 0..passes {
        total += crate::tile_count(size, TILE_SIZE)?;
        size = [size[0] * 2, size[1] * 2];
    }
    Ok(total)
}
fn one_pass(
    session: &mut CpuSession,
    size: [u32; 2],
    rgb: &[u8],
    mut state: Progress,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>> {
    let output_size = [size[0] * 2, size[1] * 2];
    let mut output = allocate(output_size[0] as usize * output_size[1] as usize * 3)?;
    for tile in tiles(size, TILE_SIZE, TILE_PADDING)? {
        check(cancel)?;
        let ([width, height], mut values) = tile_input(size, rgb, tile.context(), cancel)?;
        let plane = (width * height) as usize;
        let result = session.run(
            &[Input::F32 {
                name: "input",
                shape: &[1, 3, height as usize, width as usize],
                data: &values,
            }],
            "output",
            cancel,
        );
        values.fill(0.);
        let generated = result?;
        if generated.shape != [1, 3, i64::from(height * 2), i64::from(width * 2)] {
            return Err("Upscale model returned unexpected tile dimensions.".into());
        }
        let mut pixels = convert(&generated.values, plane * 4, cancel)?;
        let [ox, oy, ow, oh] = tile.output();
        let [crop_x, crop_y] = tile.crop();
        for y in 0..oh {
            check(cancel)?;
            let from = (((crop_y + y) * width * 2 + crop_x) * 3) as usize;
            let to = (((oy + y) * output_size[0] + ox) * 3) as usize;
            output[to..to + ow as usize * 3].copy_from_slice(&pixels[from..from + ow as usize * 3]);
        }
        pixels.fill(0);
        state.completed += 1;
        progress(state);
    }
    check(cancel)?;
    Ok(output)
}
// The x2 network's pixel-unshuffle requires even axes. The C# service fails on
// odd contexts. Repeat only the last context row/column, then crop using the
// unchanged plan. Even contexts are byte-for-byte unchanged; no full-image pad.
fn tile_input(
    size: [u32; 2],
    rgb: &[u8],
    [cx, cy, cw, ch]: [u32; 4],
    cancel: &AtomicBool,
) -> Result<([u32; 2], Vec<f32>)> {
    check(cancel)?;
    if cw == 0
        || ch == 0
        || cw > TILE_SIZE + 2 * TILE_PADDING
        || ch > TILE_SIZE + 2 * TILE_PADDING
        || cx.checked_add(cw).is_none_or(|v| v > size[0])
        || cy.checked_add(ch).is_none_or(|v| v > size[1])
        || u64::from(size[0])
            .checked_mul(u64::from(size[1]))
            .and_then(|v| v.checked_mul(3))
            != Some(rgb.len() as u64)
    {
        return Err("Invalid bounded upscale tile context.".into());
    }
    let width = cw.next_multiple_of(2);
    let height = ch.next_multiple_of(2);
    let plane = (width * height) as usize;
    let mut values = vec![0.; plane * 3];
    for y in 0..height {
        check(cancel)?;
        for x in 0..width {
            let from = (((cy + y.min(ch - 1)) * size[0] + cx + x.min(cw - 1)) * 3) as usize;
            let to = (y * width + x) as usize;
            for channel in 0..3 {
                values[channel * plane + to] = f32::from(rgb[from + channel]) / 255.;
            }
        }
    }
    Ok(([width, height], values))
}
fn convert(values: &[f32], plane: usize, cancel: &AtomicBool) -> Result<Vec<u8>> {
    check(cancel)?;
    if plane == 0 || plane > 102400 || values.len() != plane * 3 {
        return Err("Invalid bounded upscale output tensor.".into());
    }
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for (i, &value) in values.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        if !value.is_finite() {
            return Err("Upscale model returned a non-finite pixel.".into());
        }
        min = min.min(value);
        max = max.max(value);
    }
    let multiplier = if max <= 1.5 && min >= -0.5 { 255. } else { 1. };
    let mut out = allocate(values.len())?;
    for i in 0..plane {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        for c in 0..3 {
            out[i * 3 + c] = (values[c * plane + i] * multiplier)
                .round_ties_even()
                .clamp(0., 255.) as u8;
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn odd_context_repeats_only_its_last_edge_and_preserves_nchw() {
        let c = AtomicBool::new(false);
        let pixels = [0, 1, 2, 10, 20, 30, 40, 50, 60, 70, 80, 90];
        let (size, values) = tile_input([4, 1], &pixels, [1, 0, 3, 1], &c).unwrap();
        assert_eq!(size, [4, 2]);
        let expected = [
            10, 40, 70, 70, 10, 40, 70, 70, 20, 50, 80, 80, 20, 50, 80, 80, 30, 60, 90, 90, 30, 60,
            90, 90,
        ];
        assert_eq!(values, expected.map(|v| v as f32 / 255.));
        let (size, values) = tile_input([2, 2], &pixels, [0, 0, 2, 2], &c).unwrap();
        assert_eq!(size, [2, 2]);
        assert_eq!(
            values,
            [0, 10, 40, 70, 1, 20, 50, 80, 2, 30, 60, 90].map(|v| v as f32 / 255.)
        );
        for context in [
            [0, 0, 0, 1],
            [3, 0, 2, 1],
            [0, 0, 4, 2],
            [u32::MAX, 0, 1, 1],
            [0, 0, 161, 1],
        ] {
            assert!(tile_input([4, 1], &pixels, context, &c).is_err());
        }
        assert!(tile_input([4, 1], &pixels, [0, 0, 4, 1], &AtomicBool::new(true)).is_err());
        assert!(tile_input([4, 1], &pixels[..11], [0, 0, 4, 1], &c).is_err());
    }
    #[test]
    fn output_range_heuristic_ties_clamp_and_nonfinite_are_preserved() {
        let c = AtomicBool::new(false);
        assert_eq!(
            convert(
                &[
                    0.5 / 255.,
                    1.5 / 255.,
                    2.5 / 255.,
                    3.5 / 255.,
                    4.5 / 255.,
                    5.5 / 255.
                ],
                2,
                &c
            )
            .unwrap(),
            [0, 2, 4, 2, 4, 6]
        );
        assert_eq!(convert(&[0., 1., 2.], 1, &c).unwrap(), [0, 1, 2]);
        assert_eq!(convert(&[-0.5, 0.5, 1.5], 1, &c).unwrap(), [0, 128, 255]);
        assert!(convert(&[0., f32::NAN, 0.], 1, &c).is_err());
        assert!(convert(&[0., f32::INFINITY, 0.], 1, &c).is_err());
        assert!(convert(&[], 0, &c).is_err());
        assert!(convert(&[0.; 3], 2, &c).is_err());
        assert!(convert(&[0.; 3], 1, &AtomicBool::new(true)).is_err());
        assert!(allocate(400_000_001).is_err());
    }
}
