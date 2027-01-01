use super::*;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR};

struct Module {
    handle: HMODULE,
    api: abi::ApiV1,
}
// SAFETY: HMODULE is a process-wide immutable module reference. ApiV1 is copied
// function pointers into that module. Arc owns FreeLibrary after all instances
// and actions are gone; per-instance calls are serialized by Instance's mutex.
unsafe impl Send for Module {}
unsafe impl Sync for Module {}
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.handle);
        }
    }
}
impl Module {
    fn load(directory: &Path) -> Result<Arc<Self>> {
        let path = official_path(directory)?;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: absolute canonical path, NUL-terminated UTF-16 and restricted
        // dependency search. Failure produces no module reference.
        let handle = unsafe {
            LoadLibraryExW(
                PCWSTR(path.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|_| Error::FactoryMissing)?;
        let mut module = Self {
            handle,
            api: abi::ApiV1::default(),
        };
        // SAFETY: fixed NUL-terminated symbol name, live module reference.
        let address =
            unsafe { GetProcAddress(handle, PCSTR(c"focusview_component_v1".as_ptr().cast())) }
                .ok_or(Error::IdentityMismatch)?;
        // SAFETY: this is the fixed trusted module's documented C entrypoint.
        // Third-party/untrusted DLL loading is intentionally unsupported.
        let entry: abi::Entry = unsafe { std::mem::transmute(address) };
        let status = unsafe {
            entry(
                abi::VERSION,
                &mut module.api,
                std::mem::size_of::<abi::ApiV1>() as u32,
            )
        };
        if status != abi::OK || !module.api.valid() {
            return Err(Error::IdentityMismatch);
        }
        Ok(Arc::new(module))
    }
}
struct Bridge {
    service: Arc<dyn FilmstripHost>,
}
fn callback(userdata: *mut c_void, f: impl FnOnce(&Bridge) -> u32) -> u32 {
    let ptr = userdata.cast::<Bridge>();
    if ptr.is_null() || !ptr.is_aligned() {
        return abi::INVALID;
    }
    // SAFETY: pointer is a stable aligned boxed Bridge, retained for the active instance.
    catch_unwind(AssertUnwindSafe(|| f(unsafe { &*ptr }))).unwrap_or(abi::FAILED)
}
unsafe extern "C" fn available(userdata: *mut c_void) -> u32 {
    callback(userdata, |b| {
        if b.service.available() {
            abi::OK
        } else {
            abi::UNAVAILABLE
        }
    })
}
fn cancellation(cancelled: u32) -> Cancellation {
    let cancel = Cancellation::default();
    if cancelled != 0 {
        cancel.cancel();
    }
    cancel
}
unsafe extern "C" fn toggle(userdata: *mut c_void, cancelled: u32) -> u32 {
    callback(userdata, |b| {
        result_status(b.service.toggle(&cancellation(cancelled)))
    })
}
unsafe extern "C" fn release(userdata: *mut c_void, cancelled: u32) -> u32 {
    callback(userdata, |b| {
        match b.service.release(&cancellation(cancelled)) {
            Ok(()) => abi::OK,
            Err(Error::Cancelled) => abi::CANCELLED,
            _ => abi::FAILED,
        }
    })
}
struct Instance {
    module: Arc<Module>,
    pointer: *mut c_void,
    bridge: *mut Bridge,
    retired_bridges: Vec<*mut Bridge>,
}
// SAFETY: the instance and Bridge are only accessed through an exclusive mutex
// guard. The official ABI has no thread affinity, retained callbacks are Send +
// Sync public service contracts, and no pointer is exposed outside this module.
unsafe impl Send for Instance {}
impl Instance {
    fn free_active_bridge(&mut self) {
        let ptr = std::mem::replace(&mut self.bridge, std::ptr::null_mut());
        if !ptr.is_null() {
            // SAFETY: allocated with Box::into_raw in activate() and no longer referenced by the module.
            unsafe {
                drop(Box::from_raw(ptr));
            }
        }
    }
    fn free_all_bridges(&mut self) {
        self.free_active_bridge();
        for ptr in self.retired_bridges.drain(..) {
            if !ptr.is_null() {
                // SAFETY: allocated with Box::into_raw and retained until module destruction.
                unsafe {
                    drop(Box::from_raw(ptr));
                }
            }
        }
    }
    fn destroy(&mut self) -> Result<()> {
        let ptr = std::mem::replace(&mut self.pointer, std::ptr::null_mut());
        if ptr.is_null() {
            self.free_all_bridges();
            return Ok(());
        }
        // SAFETY: module remains loaded; `self.pointer` was cleared first so a failed
        // disposal can never double-destroy `ptr` on subsequent `Drop`.
        let res = status(
            unsafe { self.module.api.destroy.expect("validated ABI")(ptr) },
            Error::DisposalFailed,
        );
        self.free_all_bridges();
        res
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.destroy();
    }
}
struct Filmstrip {
    id: Id,
    instance: Arc<Mutex<Instance>>,
    registration: Option<ActionLease>,
}
fn lock<T>(v: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    v.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
pub fn load_filmstrip(directory: &Path) -> Result<Box<dyn Component>> {
    let module = Module::load(directory)?;
    // SAFETY: validated trusted creator; no allocation crosses allocator boundary.
    let pointer = unsafe { module.api.create.expect("validated ABI")() };
    if pointer.is_null() {
        return Err(Error::ActivationFailed);
    }
    Ok(Box::new(Filmstrip {
        id: Id::new(abi::COMPONENT)?,
        instance: Arc::new(Mutex::new(Instance {
            module,
            pointer,
            bridge: std::ptr::null_mut(),
            retired_bridges: Vec::new(),
        })),
        registration: None,
    }))
}
impl Component for Filmstrip {
    fn id(&self) -> &Id {
        &self.id
    }
    fn activate(&mut self, context: &Context, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        if context.id() != &self.id {
            return Err(Error::IdentityMismatch);
        }
        if self.registration.is_some() {
            return Err(Error::InvalidState);
        }
        let mut instance = lock(&self.instance);
        if instance.pointer.is_null() {
            return Err(Error::InvalidState);
        }
        // Allocate via Box::into_raw and store the raw pointer BEFORE deriving
        // userdata so no Box move or MutexGuard retag invalidates provenance.
        let previous = std::mem::replace(&mut instance.bridge, std::ptr::null_mut());
        if !previous.is_null() {
            instance.retired_bridges.push(previous);
        }
        let bridge = Box::into_raw(Box::new(Bridge {
            service: context.filmstrip()?,
        }));
        instance.bridge = bridge;
        let host = abi::HostV1 {
            version: abi::VERSION,
            size: std::mem::size_of::<abi::HostV1>() as u32,
            userdata: bridge.cast(),
            available: Some(available),
            toggle: Some(toggle),
            release: Some(release),
        };
        status(
            unsafe {
                instance.module.api.activate.expect("validated ABI")(
                    instance.pointer,
                    &host,
                    u32::from(cancel.is_cancelled()),
                )
            },
            Error::ActivationFailed,
        )?;
        drop(instance);
        self.registration = Some(context.register(Arc::new(ToggleAction {
            descriptor: a::Descriptor {
                id: Id::new(abi::ACTION)?,
                name: "Toggle Filmstrip".into(),
                category: "Filmstrip".into(),
                owner: self.id.clone(),
                risk: a::Risk::Safe,
                parameters: vec![],
            },
            instance: self.instance.clone(),
        }))?);
        cancel.check()
    }
    fn deactivate(&mut self, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        let mut instance = lock(&self.instance);
        if !instance.pointer.is_null() {
            status(
                unsafe {
                    instance.module.api.deactivate.expect("validated ABI")(
                        instance.pointer,
                        u32::from(cancel.is_cancelled()),
                    )
                },
                Error::DeactivationFailed,
            )?;
        }
        self.registration.take();
        instance.free_active_bridge();
        Ok(())
    }
    fn dispose(&mut self) -> Result<()> {
        lock(&self.instance).destroy()?;
        self.registration.take();
        Ok(())
    }
}
struct ToggleAction {
    descriptor: a::Descriptor,
    instance: Arc<Mutex<Instance>>,
}
impl a::Action for ToggleAction {
    fn descriptor(&self) -> &a::Descriptor {
        &self.descriptor
    }
    fn available(&self) -> bool {
        let instance = lock(&self.instance);
        !instance.pointer.is_null()
            && unsafe {
                instance.module.api.available.expect("validated ABI")(instance.pointer) == abi::OK
            }
    }
    fn execute(&self, _: &a::Invocation, cancel: &Cancellation) -> a::ActionResult {
        let instance = lock(&self.instance);
        if instance.pointer.is_null() {
            return action_result(abi::UNAVAILABLE);
        }
        action_result(unsafe {
            instance.module.api.invoke.expect("validated ABI")(
                instance.pointer,
                u32::from(cancel.is_cancelled()),
            )
        })
    }
}
