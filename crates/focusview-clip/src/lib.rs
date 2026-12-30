//! Lazy, optional local CLIP adapter. Construction starts no I/O/native session.
mod image;
use focusview_analysis::Identity;
use focusview_models::{CLIP, Reader};
use focusview_onnx::{CpuSession, Element, Input, Runtime, TensorSpec};
use focusview_semantic::{DIMENSION, Tokenizer};
pub use image::prepare_file;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
pub type Result<T> = std::result::Result<T, String>;
/// Q8 first-frame/orientation/physical crop/Cubic224 + native JPEG 3.2.1 policy,
/// with installed Windows full working-SDR RAW instead of TIFF thumbnails.
/// Revision3 also normalizes declared PNG/JPEG/TIFF SDR color before preprocessing.
/// Persistent image embeddings must include this revision alongside model pins.
pub const IMAGE_PREPROCESSING_REVISION: u32 = 3;
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("CLIP operation cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
pub struct Encoder {
    models_dir: PathBuf,
    runtime_dir: PathBuf,
    text: Option<CpuSession>,
    vision: Option<CpuSession>,
    tokenizer: Option<Tokenizer>,
    models: Option<Arc<Reader>>,
    runtime: Option<Arc<Runtime>>,
}
impl Encoder {
    pub fn new(models_dir: PathBuf, runtime_dir: PathBuf) -> Self {
        Self {
            models_dir,
            runtime_dir,
            text: None,
            vision: None,
            tokenizer: None,
            models: None,
            runtime: None,
        }
    }
    /// Explicit integrity check only; creates no native environment or session.
    pub fn verify(&mut self, cancel: &AtomicBool) -> Result<()> {
        let files = self.files(cancel)?;
        for artifact in CLIP {
            files.verified_path(&artifact.pin()?, cancel)?;
        }
        let runtime = Reader::open(self.runtime_dir.clone())?;
        for pin in focusview_onnx::runtime_pins()? {
            runtime.verified_path(&pin, cancel)?;
        }
        check(cancel)
    }
    fn files(&mut self, cancel: &AtomicBool) -> Result<Arc<Reader>> {
        check(cancel)?;
        if self.models.is_none() {
            self.models = Some(Arc::new(Reader::open(self.models_dir.clone())?));
        }
        Ok(Arc::clone(self.models.as_ref().unwrap()))
    }
    fn session(&mut self, vision: bool, cancel: &AtomicBool) -> Result<&mut CpuSession> {
        check(cancel)?;
        if (vision && self.vision.is_none()) || (!vision && self.text.is_none()) {
            let models = self.files(cancel)?;
            if self.runtime.is_none() {
                self.runtime = Some(Runtime::load(self.runtime_dir.clone(), cancel)?);
            }
            let (pin, input, output) = if vision {
                (
                    CLIP[1].pin()?,
                    TensorSpec {
                        name: "pixel_values",
                        element: Element::F32,
                        shape: &[1, 3, 224, 224],
                    },
                    TensorSpec {
                        name: "image_embeds",
                        element: Element::F32,
                        shape: &[1, 512],
                    },
                )
            } else {
                (
                    CLIP[0].pin()?,
                    TensorSpec {
                        name: "input_ids",
                        element: Element::I64,
                        shape: &[1, 77],
                    },
                    TensorSpec {
                        name: "text_embeds",
                        element: Element::F32,
                        shape: &[1, 512],
                    },
                )
            };
            let session = CpuSession::load(
                Arc::clone(self.runtime.as_ref().unwrap()),
                models,
                &pin,
                &[input],
                &[output],
                cancel,
            )?;
            if vision {
                self.vision = Some(session);
            } else {
                self.text = Some(session);
            }
        }
        Ok(if vision {
            self.vision.as_mut().unwrap()
        } else {
            self.text.as_mut().unwrap()
        })
    }
    pub fn encode_text(&mut self, text: &str, cancel: &AtomicBool) -> Result<[f32; DIMENSION]> {
        check(cancel)?;
        if text.len() > 4096 {
            return Err("CLIP query exceeds the 4096-byte budget.".into());
        }
        if self.tokenizer.is_none() {
            let files = self.files(cancel)?;
            let vocab = files.verified_path(&CLIP[3].pin()?, cancel)?;
            let merges = files.verified_path(&CLIP[2].pin()?, cancel)?;
            self.tokenizer = Some(Tokenizer::from_bytes(
                &std::fs::read(vocab).map_err(|e| e.to_string())?,
                &std::fs::read(merges).map_err(|e| e.to_string())?,
            )?);
        }
        let tokens = self.tokenizer.as_mut().unwrap().tokenize(text, cancel)?;
        let output = self.session(false, cancel)?.run(
            &[Input::I64 {
                name: "input_ids",
                shape: &[1, 77],
                data: &tokens,
            }],
            "text_embeds",
            cancel,
        )?;
        check(cancel)?;
        focusview_semantic::normalize(&output.values)
    }
    pub fn encode_image(
        &mut self,
        source: &Identity,
        cancel: &AtomicBool,
    ) -> Result<[f32; DIMENSION]> {
        let mut values = prepare_file(source, cancel)?;
        let result = self.session(true, cancel).and_then(|session| {
            session.run(
                &[Input::F32 {
                    name: "pixel_values",
                    shape: &[1, 3, 224, 224],
                    data: &values,
                }],
                "image_embeds",
                cancel,
            )
        });
        values.fill(0.);
        let output = result?;
        check(cancel)?;
        if !source.current() {
            return Err("CLIP image source changed during inference.".into());
        }
        focusview_semantic::normalize(&output.values)
    }
    pub fn unload(&mut self) {
        self.text = None;
        self.vision = None;
        self.tokenizer = None;
        self.models = None;
        self.runtime = None;
    }
}
