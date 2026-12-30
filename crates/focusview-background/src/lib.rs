//! Explicit subject detection. No GUI, download, catalog, idle thread or startup I/O.
#![forbid(unsafe_code)]
mod gaussian;
mod output;
mod service;
#[cfg(test)]
mod tests;
pub use service::{Command, Event, Output, Service};
mod render;
use focusview_analysis::Identity;
use focusview_models::{Reader, SUBJECT};
use focusview_onnx::{CpuSession, Element, Input, Runtime, TensorSpec};
use focusview_raster::{Filter, decode_file, flatten_q8, resize_rgba};
pub use output::export;
pub use render::{Effect, Rendered, render};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub type Result<T> = std::result::Result<T, String>;
pub const INPUT_SIZE: usize = 1024;
pub struct Subject {
    pub source: Identity,
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
    proof: focusview_image_output::Source,
}
impl Subject {
    /// Explicit supplied-mask constructor, also used for original-render probes.
    /// This does not claim a mask was produced by inference.
    pub fn from_mask(
        source: Identity,
        width: usize,
        height: usize,
        values: Vec<f32>,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        focusview_matte::correct(width, height, &values, &[], cancel)?;
        let proof = focusview_image_output::Source::from_identity(source.clone(), cancel)?;
        Ok(Self {
            source,
            width,
            height,
            values,
            proof,
        })
    }
    fn verify(&self, cancel: &AtomicBool) -> Result<()> {
        if &self.source != self.proof.identity() {
            return Err(
                "Subject source bytes changed; result discarded. Detect the source again.".into(),
            );
        }
        self.proof.verify(cancel)
    }
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Subject detection cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
/// Original auto-orient/profile/AlphaRemove→Q8 default-resize1024→RGB NCHW.
pub fn prepare_file(source: &Identity, cancel: &AtomicBool) -> Result<Vec<f32>> {
    check(cancel)?;
    let raster = decode_file(source, cancel)?;
    let width = raster.pixels.width();
    let height = raster.pixels.height();
    let alpha = raster.alpha && raster.background[3] != 255;
    let filter = if alpha
        || raster.palette
        || ((INPUT_SIZE * INPUT_SIZE) as f64 / (f64::from(width) * f64::from(height))) > 1.
    {
        Filter::Mitchell
    } else {
        Filter::Lanczos
    };
    let mut pixels = raster.pixels.into_raw();
    // Explicit RGB working-space policy also applies to model input. The legacy
    // CMYK PixelExport("RGB") exposes raw CMY, which is not an RGB color image.
    flatten_q8(
        &mut pixels,
        raster.cmyk,
        raster.alpha,
        raster.background,
        cancel,
    )?;
    let small = resize_rgba(
        width,
        height,
        &pixels,
        [INPUT_SIZE as u32; 2],
        filter,
        alpha,
        cancel,
    )?;
    pixels.fill(0);
    let plane = INPUT_SIZE * INPUT_SIZE;
    let mut values = vec![0.; 3 * plane];
    for (i, pixel) in small.as_chunks::<4>().0.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        for channel in 0..3 {
            values[channel * plane + i] = f32::from(pixel[channel]) / 255. - 0.5;
        }
    }
    check(cancel)?;
    if !source.current() {
        return Err("Subject source changed during preprocessing.".into());
    }
    Ok(values)
}
pub struct Detector {
    models: PathBuf,
    runtime: PathBuf,
    session: Option<CpuSession>,
}
impl Detector {
    pub fn new(models: PathBuf, runtime: PathBuf) -> Self {
        Self {
            models,
            runtime,
            session: None,
        }
    }
    fn session(&mut self, cancel: &AtomicBool) -> Result<&mut CpuSession> {
        if self.session.is_none() {
            let models = Arc::new(Reader::open(self.models.clone())?);
            let runtime = Runtime::load(self.runtime.clone(), cancel)?;
            self.session = Some(CpuSession::load(
                runtime,
                models,
                &SUBJECT.pin()?,
                &[TensorSpec {
                    name: "input",
                    element: Element::F32,
                    shape: &[1, 3, 1024, 1024],
                }],
                &[TensorSpec {
                    name: "output",
                    element: Element::F32,
                    shape: &[1, 1, 1024, 1024],
                }],
                cancel,
            )?);
        }
        Ok(self.session.as_mut().unwrap())
    }
    pub fn detect(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<Subject> {
        let proof = focusview_image_output::Source::from_identity(source.clone(), cancel)?;
        let mut values = prepare_file(source, cancel)?;
        let result = self.session(cancel).and_then(|session| {
            session.run(
                &[Input::F32 {
                    name: "input",
                    shape: &[1, 3, INPUT_SIZE, INPUT_SIZE],
                    data: &values,
                }],
                "output",
                cancel,
            )
        });
        values.fill(0.);
        let output = result?;
        if output.shape != [1, 1, 1024, 1024] {
            return Err("Subject model returned an unexpected matte shape.".into());
        }
        let normalized = focusview_matte::normalize(&output.values, cancel)?;
        check(cancel)?;
        proof.verify(cancel)?;
        Ok(Subject {
            source: source.clone(),
            width: INPUT_SIZE,
            height: INPUT_SIZE,
            values: normalized,
            proof,
        })
    }
    pub fn unload(&mut self) {
        self.session = None;
    }
}
