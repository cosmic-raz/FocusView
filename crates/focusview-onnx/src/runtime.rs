use crate::{Result, check};
use focusview_models::Reader;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};
struct Initialization {
    path: Option<PathBuf>,
    ready: bool,
}
impl Initialization {
    fn begin(&mut self, path: &Path) -> Result<bool> {
        if let Some(existing) = &self.path {
            if existing != path {
                return Err("ONNX Runtime is already loaded from a different installation; restart before changing it.".into());
            }
            if !self.ready {
                return Err("A previous ONNX Runtime load did not finish. Restart FocusView before trying again.".into());
            }
            return Ok(false);
        }
        // A failed native environment setup can still leave the library mapped.
        // Keep the attempted installation resident until the process exits.
        self.path = Some(path.to_owned());
        Ok(true)
    }
}
static INITIALIZED: Mutex<Initialization> = Mutex::new(Initialization {
    path: None,
    ready: false,
});
pub use focusview_models::runtime_pins;
pub struct Runtime {
    _lease: Reader,
    build_info: &'static str,
}
impl Runtime {
    /// Pure process state. No filesystem discovery or native activation. The
    /// runtime stays resident after session unload; install/remove require restart.
    pub fn restart_required_for_changes() -> bool {
        INITIALIZED
            .lock()
            .map_or(true, |state| state.path.is_some())
    }
    /// Called on a worker only after explicit model activation. No ambient DLL search.
    /// Sessions unload with their owners; the ORT library/environment lives to process exit,
    /// like the C# native dependency. Changing its installation requires a restart.
    pub fn load(directory: PathBuf, cancel: &AtomicBool) -> Result<Arc<Self>> {
        check(cancel)?;
        if !cfg!(all(windows, target_arch = "x86_64")) {
            return Err("The pinned runtime is Windows x64 only.".into());
        }
        let lease = Reader::open(directory)?;
        let pins = runtime_pins()?;
        let path = lease.verified_path(&pins[0], cancel)?;
        let _ = lease.verified_path(&pins[1], cancel)?;
        let mut initialized = INITIALIZED.lock().map_err(|e| e.to_string())?;
        check(cancel)?;
        if initialized.begin(&path)? {
            let accepted = ort::init_from(&path)
                .map_err(|e| format!("Cannot load the verified ONNX Runtime: {e}"))?
                .with_name("FocusViewRust.LocalModels")
                .with_telemetry(false)
                .with_execution_providers([ort::ep::CPU::default().build()])
                .commit();
            if !accepted {
                return Err(
                    "Another ONNX environment was configured before the verified runtime.".into(),
                );
            }
            initialized.ready = true;
        }
        let build_info = ort::info();
        check(cancel)?;
        Ok(Arc::new(Self {
            _lease: lease,
            build_info,
        }))
    }
    pub fn build_info(&self) -> &str {
        self.build_info
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_load_cannot_be_reused_and_ready_load_cannot_change_installation() {
        let mut state = Initialization {
            path: None,
            ready: false,
        };
        let first = Path::new("first-private-installation");
        let second = Path::new("second-private-installation");
        assert!(state.path.is_none());
        assert!(state.begin(first).unwrap());
        assert!(state.path.is_some());
        assert!(state.begin(first).unwrap_err().contains("Restart"));
        assert!(state.begin(second).unwrap_err().contains("restart"));
        assert_eq!(state.path.as_deref(), Some(first));
        state.ready = true;
        assert!(!state.begin(first).unwrap());
        assert!(state.begin(second).is_err());
        assert!(state.ready);
    }
}
