#![cfg(windows)]
use focusview_component_abi as abi;
use focusview_components::{actions as a, catalog, host::Host, runtime::*, *};
use focusview_components_windows::{load_filmstrip, official_path};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "focusview-component-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn install(&self) {
        // The dev-dependency builds both the rlib and the independent cdylib.
        let dll = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(abi::DLL);
        assert!(
            dll.is_file(),
            "Cargo must build the Filmstrip cdylib: {}",
            dll.display()
        );
        std::fs::copy(dll, self.0.join(abi::DLL)).unwrap();
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
struct Strip {
    visible: AtomicBool,
    toggles: AtomicUsize,
    releases: AtomicUsize,
}
impl FilmstripHost for Strip {
    fn available(&self) -> bool {
        true
    }
    fn toggle(&self, cancel: &Cancellation) -> a::ActionResult {
        if cancel.is_cancelled() {
            return a::ActionResult::new(a::Outcome::Cancelled, "cancelled");
        }
        self.visible.fetch_xor(true, Ordering::SeqCst);
        self.toggles.fetch_add(1, Ordering::SeqCst);
        a::ActionResult::success()
    }
    fn release(&self, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        self.visible.store(false, Ordering::SeqCst);
        self.releases.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
#[test]
fn actual_dll_activation_action_deactivation_and_reload_are_scoped() {
    let directory = Directory::new();
    directory.install();
    let strip = Arc::new(Strip {
        visible: AtomicBool::new(false),
        toggles: AtomicUsize::new(0),
        releases: AtomicUsize::new(0),
    });
    let component = Id::new(catalog::FILMSTRIP).unwrap();
    let host = Arc::new(
        Host::official(
            &BTreeMap::new(),
            &[component.clone()].into(),
            [component.clone()].into(),
        )
        .unwrap(),
    );
    let actions = a::Registry::default();
    let service = strip.clone();
    let registry = actions.clone();
    let mut runtime = Runtime::new(host, move |id| {
        Ok(ContextLease::new(
            id.clone(),
            registry.clone(),
            Services {
                filmstrip: Some(service.clone()),
            },
        ))
    });
    let path = directory.0.clone();
    let factory = runtime
        .register_factory(component.clone(), Arc::new(move || load_filmstrip(&path)))
        .unwrap();
    assert!(actions.descriptors().is_empty());
    for _ in 0..3 {
        runtime
            .activate(&component, &Cancellation::default())
            .unwrap();
        assert_eq!(actions.descriptors().len(), 1);
        let invocation = a::Invocation {
            id: Id::new(abi::ACTION).unwrap(),
            source: a::Source::Keyboard,
            arguments: BTreeMap::new(),
        };
        assert_eq!(
            actions
                .execute(&invocation, &a::DefaultPolicy, &Cancellation::default())
                .outcome,
            a::Outcome::Succeeded
        );
        assert!(strip.visible.load(Ordering::SeqCst));
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert_eq!(
            runtime.deactivate(&component, &cancelled),
            Err(Error::Cancelled)
        );
        assert!(runtime.is_active(&component));
        runtime
            .deactivate(&component, &Cancellation::default())
            .unwrap();
        assert!(!strip.visible.load(Ordering::SeqCst));
        assert!(actions.descriptors().is_empty());
    }
    assert_eq!(strip.toggles.load(Ordering::SeqCst), 3);
    assert_eq!(strip.releases.load(Ordering::SeqCst), 3);
    drop(factory);
    drop(runtime);
    // Successful rename proves no loaded instance/action retains the DLL file.
    std::fs::rename(directory.0.join(abi::DLL), directory.0.join("released.dll")).unwrap();
}
#[test]
fn missing_or_noncomponent_dll_fails_without_actions() {
    let directory = Directory::new();
    assert_eq!(
        load_filmstrip(&directory.0).err(),
        Some(Error::FactoryMissing)
    );
    assert_eq!(
        official_path(std::path::Path::new(".")),
        Err(Error::InvalidDescriptor)
    );
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("version.dll");
    std::fs::copy(system, directory.0.join(abi::DLL)).unwrap();
    assert_eq!(
        load_filmstrip(&directory.0).err(),
        Some(Error::IdentityMismatch)
    );
}
#[test]
fn handshake_checks_version_identity_size_and_every_function() {
    let mut api = abi::ApiV1::default();
    // This direct dev-dependency call checks the handshake data only. The
    // separate test above executes the independently loaded DLL's functions.
    assert_eq!(
        unsafe {
            focusview_filmstrip_component::focusview_component_v1(
                abi::VERSION,
                &mut api,
                std::mem::size_of::<abi::ApiV1>() as u32,
            )
        },
        abi::OK
    );
    assert!(api.valid());
    let mut bad = api;
    bad.size -= 1;
    assert!(!bad.valid());
    let mut bad = api;
    bad.version += 1;
    assert!(!bad.valid());
    let mut bad = api;
    bad.component_id = abi::identifier("other.component");
    assert!(!bad.valid());
    let mut bad = api;
    bad.action_id = abi::identifier("other.action");
    assert!(!bad.valid());
    let mut bad = api;
    bad.create = None;
    assert!(!bad.valid());
    let mut bad = api;
    bad.activate = None;
    assert!(!bad.valid());
    let mut bad = api;
    bad.available = None;
    assert!(!bad.valid());
    let mut bad = api;
    bad.invoke = None;
    assert!(!bad.valid());
    let mut bad = api;
    bad.deactivate = None;
    assert!(!bad.valid());
    let mut bad = api;
    bad.destroy = None;
    assert!(!bad.valid());
}
