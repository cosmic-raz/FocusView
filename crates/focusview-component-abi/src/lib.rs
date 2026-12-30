//! No Rust layout, allocator, trait object, reference or unwind crosses the DLL
//! boundary. The creator destroys each opaque instance. Host callbacks and their
//! userdata stay valid until successful deactivation/destruction. Official code
//! is trusted in-process code, not a sandbox or third-party plugin interface.
use std::ffi::c_void;

pub const VERSION: u32 = 1;
pub const OK: u32 = 0;
pub const UNAVAILABLE: u32 = 1;
pub const CANCELLED: u32 = 2;
pub const INVALID: u32 = 3;
pub const FAILED: u32 = 4;
pub const DLL: &str = "focusview_filmstrip_component.dll";
pub const COMPONENT: &str = "focusview.filmstrip";
pub const ACTION: &str = "filmstrip.toggle";

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HostV1 {
    pub version: u32,
    pub size: u32,
    pub userdata: *mut c_void,
    pub available: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub toggle: Option<unsafe extern "C" fn(*mut c_void, u32) -> u32>,
    pub release: Option<unsafe extern "C" fn(*mut c_void, u32) -> u32>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ApiV1 {
    pub version: u32,
    pub size: u32,
    pub component_id: [u8; 64],
    pub action_id: [u8; 64],
    pub create: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub activate: Option<unsafe extern "C" fn(*mut c_void, *const HostV1, u32) -> u32>,
    pub available: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub invoke: Option<unsafe extern "C" fn(*mut c_void, u32) -> u32>,
    pub deactivate: Option<unsafe extern "C" fn(*mut c_void, u32) -> u32>,
    pub destroy: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
}
impl Default for ApiV1 {
    fn default() -> Self {
        Self {
            version: 0,
            size: 0,
            component_id: [0; 64],
            action_id: [0; 64],
            create: None,
            activate: None,
            available: None,
            invoke: None,
            deactivate: None,
            destroy: None,
        }
    }
}
pub type Entry = unsafe extern "C" fn(u32, *mut ApiV1, u32) -> u32;
pub const fn identifier(value: &str) -> [u8; 64] {
    let mut output = [0; 64];
    let bytes = value.as_bytes();
    let mut i = 0;
    assert!(bytes.len() < 64);
    while i < bytes.len() {
        output[i] = bytes[i];
        i += 1;
    }
    output
}
impl ApiV1 {
    pub fn valid(&self) -> bool {
        self.version == VERSION
            && self.size as usize == std::mem::size_of::<Self>()
            && self.component_id == identifier(COMPONENT)
            && self.action_id == identifier(ACTION)
            && self.create.is_some()
            && self.activate.is_some()
            && self.available.is_some()
            && self.invoke.is_some()
            && self.deactivate.is_some()
            && self.destroy.is_some()
    }
}
