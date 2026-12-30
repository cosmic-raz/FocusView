use crate::{Result, Runtime, check};
use focusview_models::{FilePin, Reader};
use ort::{
    logging::LogLevel,
    memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType},
    session::{RunOptions, Session, SessionInputValue, builder::GraphOptimizationLevel},
    value::{TensorElementType, TensorRef, ValueType},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
struct RunCompletion<'a> {
    finished: &'a AtomicBool,
    observer: std::thread::Thread,
}
impl Drop for RunCompletion<'_> {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::Release);
        self.observer.unpark();
    }
}
const MAX_BYTES: usize = 64 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    I64,
    F32,
}
impl Element {
    fn native(self) -> TensorElementType {
        match self {
            Self::I64 => TensorElementType::Int64,
            Self::F32 => TensorElementType::Float32,
        }
    }
}
#[derive(Clone, Copy)]
pub struct TensorSpec {
    pub name: &'static str,
    pub element: Element,
    pub shape: &'static [i64],
}
pub enum Input<'a> {
    I64 {
        name: &'a str,
        shape: &'a [usize],
        data: &'a [i64],
    },
    F32 {
        name: &'a str,
        shape: &'a [usize],
        data: &'a [f32],
    },
}
impl Input<'_> {
    fn info(&self) -> (&str, &[usize], Element, usize) {
        match self {
            Self::I64 { name, shape, data } => (*name, shape, Element::I64, data.len()),
            Self::F32 { name, shape, data } => (*name, shape, Element::F32, data.len()),
        }
    }
}
pub struct Output {
    pub shape: Vec<i64>,
    pub values: Vec<f32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionProvider {
    Cpu,
    DirectMl,
}
impl ExecutionProvider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::DirectMl => "DirectML",
        }
    }
}
pub struct CpuSession {
    // Drop native resources before releasing the file-set leases.
    session: Session,
    _runtime: Arc<Runtime>,
    _models: Arc<Reader>,
    inputs: Vec<TensorSpec>,
    outputs: Vec<TensorSpec>,
    provider: ExecutionProvider,
}
#[cfg(windows)]
fn windows_directml() -> Result<&'static libloading::os::windows::Library> {
    static SYSTEM_LIBRARY: std::sync::OnceLock<Result<libloading::os::windows::Library>> =
        std::sync::OnceLock::new();
    // Pin the optional dependency to the operating system directory before
    // ONNX Runtime registers DirectML. A missing system DLL takes the CPU path.
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    // SAFETY: LoadLibraryEx resolves the fixed name in System32 with the
    // platform's dependency search restricted to that directory.
    SYSTEM_LIBRARY
        .get_or_init(|| {
            unsafe {
                libloading::os::windows::Library::load_with_flags(
                    "DirectML.dll",
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            }
            .map_err(|error| format!("System DirectML unavailable: {error}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn matches(actual: &ValueType, spec: TensorSpec) -> bool {
    matches!(actual,ValueType::Tensor{ty,shape,..} if *ty==spec.element.native()&&shape.len()==spec.shape.len()&&shape.iter().zip(spec.shape).all(|(&a,&b)|a<=0||b<=0||a==b))
}
fn shape_bytes(shape: &[usize], element: Element, len: usize) -> Result<usize> {
    if shape.is_empty() || shape.len() > 8 || shape.contains(&0) {
        return Err("Tensor needs 1–8 positive dimensions.".into());
    }
    let count = shape
        .iter()
        .try_fold(1usize, |a, &b| a.checked_mul(b))
        .ok_or("Tensor dimensions overflow")?;
    let size = match element {
        Element::I64 => 8,
        Element::F32 => 4,
    };
    let bytes = count
        .checked_mul(size)
        .ok_or("Tensor byte count overflow")?;
    if count != len || bytes > MAX_BYTES {
        return Err("Tensor length/64 MiB budget mismatch.".into());
    }
    Ok(bytes)
}
impl CpuSession {
    pub fn load(
        runtime: Arc<Runtime>,
        models: Arc<Reader>,
        pin: &FilePin,
        inputs: &[TensorSpec],
        outputs: &[TensorSpec],
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::load_with_preference(
            runtime,
            models,
            pin,
            inputs,
            outputs,
            cancel,
            ExecutionProvider::Cpu,
        )
    }

    pub fn load_prefer_directml(
        runtime: Arc<Runtime>,
        models: Arc<Reader>,
        pin: &FilePin,
        inputs: &[TensorSpec],
        outputs: &[TensorSpec],
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::load_with_preference(
            runtime,
            models,
            pin,
            inputs,
            outputs,
            cancel,
            ExecutionProvider::DirectMl,
        )
    }

    fn load_with_preference(
        runtime: Arc<Runtime>,
        models: Arc<Reader>,
        pin: &FilePin,
        inputs: &[TensorSpec],
        outputs: &[TensorSpec],
        cancel: &AtomicBool,
        preference: ExecutionProvider,
    ) -> Result<Self> {
        use ort::session::builder::SessionBuilder;
        check(cancel)?;
        if inputs.is_empty() || inputs.len() > 8 || outputs.is_empty() || outputs.len() > 8 {
            return Err("Model contract exceeds tensor count budget.".into());
        }
        let path = models.verified_path(pin, cancel)?;
        let threads = (std::thread::available_parallelism().map_or(1, usize::from) / 2).clamp(1, 6);
        let builder = || -> Result<SessionBuilder> {
            Session::builder()
                .map_err(|e| e.to_string())?
                .with_optimization_level(GraphOptimizationLevel::All)
                .map_err(|e| e.to_string())?
                .with_parallel_execution(false)
                .map_err(|e| e.to_string())?
                .with_log_level(LogLevel::Error)
                .map_err(|e| e.to_string())
        };
        #[cfg(windows)]
        let directml = || -> Result<Session> {
            windows_directml()?;
            builder()?
                .with_memory_pattern(false)
                .map_err(|e| e.to_string())?
                .with_execution_providers([ort::ep::DirectML::default()
                    .with_device_id(0)
                    .build()
                    .error_on_failure()])
                .map_err(|e| e.to_string())?
                .commit_from_file(&path)
                .map_err(|e| e.to_string())
        };
        #[cfg(windows)]
        let candidate = (preference == ExecutionProvider::DirectMl)
            .then(|| directml().ok())
            .flatten();
        #[cfg(not(windows))]
        let candidate: Option<Session> = {
            let _ = preference;
            None
        };
        check(cancel)?;
        let (session, provider) = if let Some(session) = candidate {
            (session, ExecutionProvider::DirectMl)
        } else {
            let session = builder()?
                .with_inter_threads(1)
                .map_err(|e| e.to_string())?
                .with_intra_threads(threads)
                .map_err(|e| e.to_string())?
                .commit_from_file(path)
                .map_err(|e| e.to_string())?;
            (session, ExecutionProvider::Cpu)
        };
        check(cancel)?;
        if session.inputs().len() != inputs.len()
            || inputs.iter().any(|&spec| {
                !session
                    .inputs()
                    .iter()
                    .any(|x| x.name() == spec.name && matches(x.dtype(), spec))
            })
            || outputs.iter().any(|&spec| {
                !session
                    .outputs()
                    .iter()
                    .any(|x| x.name() == spec.name && matches(x.dtype(), spec))
            })
        {
            return Err("Pinned model does not match its named tensor contract.".into());
        }
        Ok(Self {
            session,
            _runtime: runtime,
            _models: models,
            inputs: inputs.to_vec(),
            outputs: outputs.to_vec(),
            provider,
        })
    }
    pub fn provider(&self) -> ExecutionProvider {
        self.provider
    }
    /// Serial worker call. A scoped observer forwards cancellation to native
    /// RunOptions and joins before options/session resources can be released.
    pub fn run(
        &mut self,
        inputs: &[Input<'_>],
        output: &str,
        cancel: &AtomicBool,
    ) -> Result<Output> {
        check(cancel)?;
        if inputs.len() != self.inputs.len() {
            return Err("Model input count mismatch.".into());
        }
        let output_spec = self
            .outputs
            .iter()
            .find(|x| x.name == output && x.element == Element::F32)
            .ok_or("Unknown/non-float requested output")?;
        let mut total = 0usize;
        let mut values: Vec<(&str, SessionInputValue<'_>)> = Vec::new();
        for input in inputs {
            let (name, shape, kind, len) = input.info();
            let spec = self
                .inputs
                .iter()
                .find(|x| x.name == name && x.element == kind)
                .ok_or("Unknown input name/type")?;
            if values.iter().any(|(old, _)| *old == name)
                || shape.len() != spec.shape.len()
                || shape
                    .iter()
                    .zip(spec.shape)
                    .any(|(&a, &b)| b > 0 && a != b as usize)
            {
                return Err("Input tensor dimensions/name mismatch.".into());
            }
            total = total
                .checked_add(shape_bytes(shape, kind, len)?)
                .ok_or("Tensor total overflow")?;
            if total > MAX_BYTES {
                return Err("Model inputs exceed 64 MiB.".into());
            }
            let value = match input {
                Input::I64 { shape, data, .. } => {
                    TensorRef::from_array_view((shape.to_vec(), *data))
                        .map_err(|e| e.to_string())?
                        .into_dyn()
                        .into()
                }
                Input::F32 { shape, data, .. } => {
                    if !data.iter().all(|x| x.is_finite()) {
                        return Err("Input tensor has non-finite values.".into());
                    }
                    TensorRef::from_array_view((shape.to_vec(), *data))
                        .map_err(|e| e.to_string())?
                        .into_dyn()
                        .into()
                }
            };
            values.push((name, value));
        }
        // I/O binding keeps exactly one requested output while retaining the
        // safely shareable no-preallocated-output RunOptions variant. Selected
        // output RunOptions cannot be shared across threads in ort's safe API.
        let mut binding = self.session.create_binding().map_err(|e| e.to_string())?;
        for (name, value) in &values {
            binding
                .bind_input(*name, &**value)
                .map_err(|e| e.to_string())?;
        }
        let memory = MemoryInfo::new(
            AllocationDevice::CPU,
            0,
            AllocatorType::Arena,
            MemoryType::Default,
        )
        .map_err(|e| e.to_string())?;
        binding
            .bind_output_to_device(output, &memory)
            .map_err(|e| e.to_string())?;
        let options = RunOptions::new().map_err(|e| e.to_string())?;
        let finished = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let observer = std::thread::Builder::new()
                .name("focusview-onnx-cancel".into())
                .stack_size(128 * 1024)
                .spawn_scoped(scope, || {
                    while !finished.load(Ordering::Acquire) {
                        if cancel.load(Ordering::Acquire) {
                            let _ = options.terminate();
                            break;
                        }
                        std::thread::park_timeout(std::time::Duration::from_millis(5));
                    }
                })
                .map_err(|e| {
                    format!("Cannot start bounded inference cancellation observer: {e}")
                })?;
            // Also signals on unwind, so scope's implicit join cannot wait on
            // an observer whose native caller panicked before normal completion.
            let completion = RunCompletion {
                finished: &finished,
                observer: observer.thread().clone(),
            };
            let native = self.session.run_binding_with_options(&binding, &options);
            drop(completion);
            observer
                .join()
                .map_err(|_| "Inference cancellation observer panicked")?;
            let native = native.map_err(|e| {
                if cancel.load(Ordering::Acquire) {
                    format!("Local inference cancelled: {e}")
                } else {
                    e.to_string()
                }
            })?;
            check(cancel)?;
            let result = native.get(output).ok_or("Requested model output missing")?;
            let (shape, data) = result
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            if shape.len() != output_spec.shape.len()
                || shape
                    .iter()
                    .zip(output_spec.shape)
                    .any(|(&a, &b)| a <= 0 || (b > 0 && a != b))
                || data.len() > MAX_BYTES / 4
                || !data.iter().all(|x| x.is_finite())
            {
                return Err("Model output violates shape/finite-value/64 MiB contract.".into());
            }
            Ok(Output {
                shape: shape.to_vec(),
                values: data.to_vec(),
            })
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_reject_overflows_empty_and_mismatched_tensors() {
        assert!(shape_bytes(&[usize::MAX, 2], Element::F32, 1).is_err());
        assert!(shape_bytes(&[], Element::F32, 1).is_err());
        assert!(shape_bytes(&[0, 512], Element::F32, 0).is_err());
        assert!(shape_bytes(&[512], Element::F32, 511).is_err());
        assert!(shape_bytes(&[MAX_BYTES], Element::F32, MAX_BYTES).is_err());
        assert_eq!(shape_bytes(&[1, 77], Element::I64, 77).unwrap(), 616);
    }
}
