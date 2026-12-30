//! Safe dynamic `libmpv-2.dll` C-ABI v2 loader and RAII FFI wrappers.
//!
//! Uses `LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`
//! (never ambient working-directory or PATH search), verifies `mpv_client_api_version() >= (2 << 16)`,
//! and enforces strict drop ordering (`mpv_terminate_destroy` always runs before `FreeLibrary`).

use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int, c_ulong, c_void},
    mem::MaybeUninit,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::Arc,
};

pub const MPV_CLIENT_API_MIN_VERSION: u32 = 2 << 16;

pub const MPV_ERROR_SUCCESS: c_int = 0;
pub const MPV_ERROR_EVENT_QUEUE_FULL: c_int = -1;
pub const MPV_ERROR_NOMEM: c_int = -2;
pub const MPV_ERROR_UNINITIALIZED: c_int = -3;
pub const MPV_ERROR_INVALID_PARAMETER: c_int = -4;
pub const MPV_ERROR_OPTION_NOT_FOUND: c_int = -5;
pub const MPV_ERROR_OPTION_FORMAT: c_int = -6;
pub const MPV_ERROR_OPTION_ERROR: c_int = -7;
pub const MPV_ERROR_PROPERTY_NOT_FOUND: c_int = -8;
pub const MPV_ERROR_PROPERTY_FORMAT: c_int = -9;
pub const MPV_ERROR_PROPERTY_UNAVAILABLE: c_int = -10;
pub const MPV_ERROR_PROPERTY_ERROR: c_int = -11;
pub const MPV_ERROR_COMMAND: c_int = -12;
pub const MPV_ERROR_LOADING_FAILED: c_int = -13;
pub const MPV_ERROR_AO_INIT_FAILED: c_int = -14;
pub const MPV_ERROR_VO_INIT_FAILED: c_int = -15;
pub const MPV_ERROR_NOTHING_TO_PLAY: c_int = -16;
pub const MPV_ERROR_UNKNOWN_FORMAT: c_int = -17;
pub const MPV_ERROR_UNSUPPORTED: c_int = -18;
pub const MPV_ERROR_NOT_IMPLEMENTED: c_int = -19;
pub const MPV_ERROR_GENERIC: c_int = -20;

pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_OSD_STRING: c_int = 2;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;
pub const MPV_FORMAT_NODE: c_int = 6;
pub const MPV_FORMAT_NODE_ARRAY: c_int = 7;
pub const MPV_FORMAT_NODE_MAP: c_int = 8;
pub const MPV_FORMAT_BYTE_ARRAY: c_int = 9;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_LOG_MESSAGE: c_int = 2;
pub const MPV_EVENT_GET_PROPERTY_REPLY: c_int = 3;
pub const MPV_EVENT_SET_PROPERTY_REPLY: c_int = 4;
pub const MPV_EVENT_COMMAND_REPLY: c_int = 5;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_CLIENT_MESSAGE: c_int = 16;
pub const MPV_EVENT_VIDEO_RECONFIG: c_int = 17;
pub const MPV_EVENT_AUDIO_RECONFIG: c_int = 18;
pub const MPV_EVENT_SEEK: c_int = 20;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;
pub const MPV_EVENT_QUEUE_OVERFLOW: c_int = 24;
pub const MPV_EVENT_HOOK: c_int = 25;

pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;
pub const MPV_END_FILE_REASON_REDIRECT: c_int = 5;

#[repr(C)]
pub struct mpv_handle {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Copy, Clone)]
pub union mpv_node_u {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double_: f64,
    pub list: *mut mpv_node_list,
    pub ba: *mut mpv_byte_array,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct mpv_node {
    pub u: mpv_node_u,
    pub format: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct mpv_node_list {
    pub num: c_int,
    pub values: *mut mpv_node,
    pub keys: *mut *mut c_char,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct mpv_byte_array {
    pub data: *mut c_void,
    pub size: usize,
}

#[repr(C)]
pub struct mpv_event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_end_file {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct mpv_event_log_message {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

/// Pure owned Rust representation of an `mpv_node` tree, copied safely out of C memory.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeValue {
    None,
    String(String),
    Flag(bool),
    Int64(i64),
    Double(f64),
    Array(Vec<NodeValue>),
    Map(BTreeMap<String, NodeValue>),
}

impl NodeValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Flag(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int64(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Double(d) => Some(*d),
            Self::Int64(n) => Some(*n as f64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[NodeValue]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&BTreeMap<String, NodeValue>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    /// Recursively converts a borrowed C `mpv_node` with a bounded depth guard.
    ///
    /// # Safety
    /// `node` must point to a valid `mpv_node` owned by libmpv for the duration of this call.
    pub unsafe fn from_raw(node: &mpv_node) -> Self {
        // SAFETY: caller guarantees `node` is a valid `mpv_node` tree from libmpv.
        unsafe { Self::from_raw_bounded(node, 0) }
    }

    unsafe fn from_raw_bounded(node: &mpv_node, depth: usize) -> Self {
        if depth > 12 {
            return Self::None;
        }
        match node.format {
            MPV_FORMAT_STRING | MPV_FORMAT_OSD_STRING => {
                // SAFETY: format tag guarantees `u.string` is active.
                let ptr = unsafe { node.u.string };
                if ptr.is_null() {
                    Self::None
                } else {
                    // SAFETY: libmpv guarantees NUL-terminated string.
                    let text = unsafe { CStr::from_ptr(ptr) }
                        .to_string_lossy()
                        .chars()
                        .take(4096)
                        .collect();
                    Self::String(text)
                }
            }
            MPV_FORMAT_FLAG => {
                // SAFETY: format tag guarantees `u.flag` is active.
                Self::Flag(unsafe { node.u.flag } != 0)
            }
            MPV_FORMAT_INT64 => {
                // SAFETY: format tag guarantees `u.int64` is active.
                Self::Int64(unsafe { node.u.int64 })
            }
            MPV_FORMAT_DOUBLE => {
                // SAFETY: format tag guarantees `u.double_` is active.
                Self::Double(unsafe { node.u.double_ })
            }
            MPV_FORMAT_NODE_ARRAY => {
                // SAFETY: format tag guarantees `u.list` is active.
                let list_ptr = unsafe { node.u.list };
                if list_ptr.is_null() {
                    return Self::Array(Vec::new());
                }
                // SAFETY: non-null `mpv_node_list` from libmpv.
                let list = unsafe { &*list_ptr };
                let count = list.num.clamp(0, 4096) as usize;
                if count == 0 || list.values.is_null() {
                    return Self::Array(Vec::new());
                }
                let mut out = Vec::with_capacity(count);
                for idx in 0..count {
                    // SAFETY: `idx < count <= list.num` and `list.values` is non-null.
                    let elem = unsafe { &*list.values.add(idx) };
                    out.push(unsafe { Self::from_raw_bounded(elem, depth + 1) });
                }
                Self::Array(out)
            }
            MPV_FORMAT_NODE_MAP => {
                // SAFETY: format tag guarantees `u.list` is active.
                let list_ptr = unsafe { node.u.list };
                if list_ptr.is_null() {
                    return Self::Map(BTreeMap::new());
                }
                // SAFETY: non-null `mpv_node_list` from libmpv.
                let list = unsafe { &*list_ptr };
                let count = list.num.clamp(0, 4096) as usize;
                if count == 0 || list.values.is_null() || list.keys.is_null() {
                    return Self::Map(BTreeMap::new());
                }
                let mut map = BTreeMap::new();
                for idx in 0..count {
                    // SAFETY: `idx < count <= list.num`; `keys` and `values` are non-null.
                    let key_ptr = unsafe { *list.keys.add(idx) };
                    if key_ptr.is_null() {
                        continue;
                    }
                    // SAFETY: libmpv map keys are NUL-terminated strings.
                    let key = unsafe { CStr::from_ptr(key_ptr) }
                        .to_string_lossy()
                        .chars()
                        .take(256)
                        .collect::<String>();
                    // SAFETY: `idx < count <= list.num`.
                    let val = unsafe { &*list.values.add(idx) };
                    map.insert(key, unsafe { Self::from_raw_bounded(val, depth + 1) });
                }
                Self::Map(map)
            }
            _ => Self::None,
        }
    }
}

#[allow(non_camel_case_types)]
pub struct MpvFunctions {
    pub mpv_client_api_version: unsafe extern "C" fn() -> c_ulong,
    pub mpv_create: unsafe extern "C" fn() -> *mut mpv_handle,
    pub mpv_initialize: unsafe extern "C" fn(ctx: *mut mpv_handle) -> c_int,
    pub mpv_terminate_destroy: unsafe extern "C" fn(ctx: *mut mpv_handle),
    pub mpv_set_option_string: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int,
    pub mpv_set_property: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int,
    pub mpv_set_property_string: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int,
    pub mpv_get_property: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int,
    pub mpv_get_property_string:
        unsafe extern "C" fn(ctx: *mut mpv_handle, name: *const c_char) -> *mut c_char,
    pub mpv_observe_property: unsafe extern "C" fn(
        mpv: *mut mpv_handle,
        reply_userdata: u64,
        name: *const c_char,
        format: c_int,
    ) -> c_int,
    pub mpv_command:
        unsafe extern "C" fn(ctx: *mut mpv_handle, args: *const *const c_char) -> c_int,
    pub mpv_command_async: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        reply_userdata: u64,
        args: *const *const c_char,
    ) -> c_int,
    pub mpv_wait_event: unsafe extern "C" fn(ctx: *mut mpv_handle, timeout: f64) -> *mut mpv_event,
    pub mpv_wakeup: unsafe extern "C" fn(ctx: *mut mpv_handle),
    pub mpv_free: unsafe extern "C" fn(data: *mut c_void),
    pub mpv_free_node_contents: unsafe extern "C" fn(node: *mut mpv_node),
    pub mpv_error_string: unsafe extern "C" fn(error: c_int) -> *const c_char,
    pub mpv_request_log_messages:
        unsafe extern "C" fn(ctx: *mut mpv_handle, min_level: *const c_char) -> c_int,
}

#[cfg(windows)]
struct ModuleGuard(windows::Win32::Foundation::HMODULE);

#[cfg(windows)]
impl Drop for ModuleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: uniquely owned HMODULE loaded by LoadLibraryExW; dropped only after
            // all Arc<MpvLibrary> owners (including every MpvHandle) have been destroyed.
            unsafe {
                let _ = windows::Win32::Foundation::FreeLibrary(self.0);
            }
        }
    }
}

#[cfg(not(windows))]
struct ModuleGuard;

/// Process-loaded `libmpv-2.dll` symbol table with RAII `FreeLibrary` lifetime.
pub struct MpvLibrary {
    path: PathBuf,
    api_version: u32,
    pub fns: MpvFunctions,
    _module: ModuleGuard,
}

// SAFETY: `HMODULE` and resolved immutable C function pointers in `libmpv-2.dll`
// are thread-safe to share across threads; libmpv handles synchronize per-instance access.
unsafe impl Send for MpvLibrary {}
unsafe impl Sync for MpvLibrary {}

impl MpvLibrary {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn api_version(&self) -> u32 {
        self.api_version
    }

    pub fn api_version_display(&self) -> String {
        format!("{}.{}", self.api_version >> 16, self.api_version & 0xFFFF)
    }

    pub fn error_message(&self, code: c_int) -> String {
        // SAFETY: `mpv_error_string` returns a static NUL-terminated string for any `c_int`.
        let ptr = unsafe { (self.fns.mpv_error_string)(code) };
        if ptr.is_null() {
            format!("mpv error {code}")
        } else {
            // SAFETY: static NUL-terminated string from libmpv.
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        }
    }

    /// Safely loads `libmpv-2.dll` from an explicit validated absolute path using
    /// `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`.
    pub fn load(path: &Path) -> Result<Arc<Self>, String> {
        if !path.is_absolute() {
            return Err("libmpv-2.dll path must be absolute.".into());
        }
        let meta = std::fs::symlink_metadata(path)
            .map_err(|e| format!("Cannot inspect {}: {e}", path.display()))?;
        if !meta.is_file() || focusview_file_identity::is_reparse_or_link(path, &meta) {
            return Err("Refusing to load libmpv-2.dll through a symlink or reparse link.".into());
        }
        for ancestor in path.ancestors().skip(1) {
            if let Ok(dir_meta) = std::fs::symlink_metadata(ancestor)
                && focusview_file_identity::is_reparse_or_link(ancestor, &dir_meta)
            {
                return Err(
                    "Refusing to load libmpv-2.dll from a junction or symlink directory.".into(),
                );
            }
        }
        #[cfg(windows)]
        {
            Self::load_windows(path)
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err("Dynamic libmpv-2.dll loading requires Windows.".into())
        }
    }

    #[cfg(windows)]
    fn load_windows(path: &Path) -> Result<Arc<Self>, String> {
        use std::os::windows::ffi::OsStrExt;
        use windows::{
            Win32::System::LibraryLoader::{
                GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
                LoadLibraryExW,
            },
            core::{PCSTR, PCWSTR},
        };

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.is_empty() || wide.contains(&0) {
            return Err("Invalid libmpv-2.dll path.".into());
        }
        wide.push(0);

        // SAFETY: validated NUL-terminated absolute UTF-16 path; restricted search flags
        // prevent CWD or ambient PATH DLL hijacking.
        let handle = unsafe {
            LoadLibraryExW(
                PCWSTR(wide.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|e| format!("Could not load {}: {e}", path.display()))?;

        let guard = ModuleGuard(handle);

        macro_rules! resolve {
            ($sym:literal, $ty:ty) => {{
                let c_name = concat!($sym, "\0");
                // SAFETY: `handle` is a live HMODULE and `c_name` is NUL-terminated ASCII.
                let proc = unsafe { GetProcAddress(handle, PCSTR(c_name.as_ptr())) }
                    .ok_or_else(|| format!("libmpv-2.dll is missing required symbol '{}'", $sym))?;
                // SAFETY: `FARPROC` is a valid non-null function pointer matching the
                // documented libmpv v2 C ABI signature `$ty`.
                unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(proc) }
            }};
        }

        let fns = MpvFunctions {
            mpv_client_api_version: resolve!(
                "mpv_client_api_version",
                unsafe extern "C" fn() -> c_ulong
            ),
            mpv_create: resolve!("mpv_create", unsafe extern "C" fn() -> *mut mpv_handle),
            mpv_initialize: resolve!(
                "mpv_initialize",
                unsafe extern "C" fn(*mut mpv_handle) -> c_int
            ),
            mpv_terminate_destroy: resolve!(
                "mpv_terminate_destroy",
                unsafe extern "C" fn(*mut mpv_handle)
            ),
            mpv_set_option_string: resolve!(
                "mpv_set_option_string",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int
            ),
            mpv_set_property: resolve!(
                "mpv_set_property",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int
            ),
            mpv_set_property_string: resolve!(
                "mpv_set_property_string",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int
            ),
            mpv_get_property: resolve!(
                "mpv_get_property",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int
            ),
            mpv_get_property_string: resolve!(
                "mpv_get_property_string",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char) -> *mut c_char
            ),
            mpv_observe_property: resolve!(
                "mpv_observe_property",
                unsafe extern "C" fn(*mut mpv_handle, u64, *const c_char, c_int) -> c_int
            ),
            mpv_command: resolve!(
                "mpv_command",
                unsafe extern "C" fn(*mut mpv_handle, *const *const c_char) -> c_int
            ),
            mpv_command_async: resolve!(
                "mpv_command_async",
                unsafe extern "C" fn(*mut mpv_handle, u64, *const *const c_char) -> c_int
            ),
            mpv_wait_event: resolve!(
                "mpv_wait_event",
                unsafe extern "C" fn(*mut mpv_handle, f64) -> *mut mpv_event
            ),
            mpv_wakeup: resolve!("mpv_wakeup", unsafe extern "C" fn(*mut mpv_handle)),
            mpv_free: resolve!("mpv_free", unsafe extern "C" fn(*mut c_void)),
            mpv_free_node_contents: resolve!(
                "mpv_free_node_contents",
                unsafe extern "C" fn(*mut mpv_node)
            ),
            mpv_error_string: resolve!(
                "mpv_error_string",
                unsafe extern "C" fn(c_int) -> *const c_char
            ),
            mpv_request_log_messages: resolve!(
                "mpv_request_log_messages",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char) -> c_int
            ),
        };

        // SAFETY: `mpv_client_api_version` takes no arguments and returns a pure integer version.
        let api_version = unsafe { (fns.mpv_client_api_version)() };
        if api_version < MPV_CLIENT_API_MIN_VERSION {
            return Err(format!(
                "Unsupported libmpv client ABI version {}.{}: ABI v2.0+ is required.",
                api_version >> 16,
                api_version & 0xFFFF
            ));
        }

        Ok(Arc::new(Self {
            path: path.to_path_buf(),
            api_version,
            fns,
            _module: guard,
        }))
    }
}

/// RAII owner of an `mpv_handle`.
///
/// Field declaration order (`raw` then `lib`) plus explicit `Drop` ensures
/// `mpv_terminate_destroy` completes BEFORE `Arc<MpvLibrary>` can ever drop and call `FreeLibrary`.
pub struct MpvInstance {
    raw: NonNull<mpv_handle>,
    lib: Arc<MpvLibrary>,
}

// SAFETY: `MpvInstance` owns a unique `mpv_handle` and can be moved to its worker thread.
unsafe impl Send for MpvInstance {}

impl MpvInstance {
    pub fn create(lib: Arc<MpvLibrary>) -> Result<Self, String> {
        // SAFETY: `mpv_create` allocates a fresh independent client context or returns NULL.
        let ptr = unsafe { (lib.fns.mpv_create)() };
        let raw = NonNull::new(ptr).ok_or_else(|| "mpv_create returned NULL".to_owned())?;
        Ok(Self { raw, lib })
    }

    pub fn lib(&self) -> &Arc<MpvLibrary> {
        &self.lib
    }

    pub fn as_ptr(&self) -> *mut mpv_handle {
        self.raw.as_ptr()
    }

    pub fn non_null(&self) -> NonNull<mpv_handle> {
        self.raw
    }

    pub fn initialize(&self) -> Result<(), String> {
        // SAFETY: `self.raw` is a live uninitialized `mpv_handle`.
        let rc = unsafe { (self.lib.fns.mpv_initialize)(self.raw.as_ptr()) };
        self.check(rc)
    }

    pub fn request_log_messages(&self, level: &CStr) -> Result<(), String> {
        // SAFETY: live `mpv_handle` and valid NUL-terminated level string.
        let rc =
            unsafe { (self.lib.fns.mpv_request_log_messages)(self.raw.as_ptr(), level.as_ptr()) };
        self.check(rc)
    }

    pub fn set_option_str(&self, name: &CStr, value: &str) -> Result<(), String> {
        let val = CString::new(value).map_err(|_| "Option contains interior NUL")?;
        // SAFETY: live `mpv_handle`, valid NUL-terminated strings outliving the call.
        let rc = unsafe {
            (self.lib.fns.mpv_set_option_string)(self.raw.as_ptr(), name.as_ptr(), val.as_ptr())
        };
        self.check(rc)
    }

    pub fn set_property_str(&self, name: &CStr, value: &str) -> Result<(), String> {
        let val = CString::new(value).map_err(|_| "Property value contains interior NUL")?;
        // SAFETY: live `mpv_handle`, valid NUL-terminated strings outliving the call.
        let rc = unsafe {
            (self.lib.fns.mpv_set_property_string)(self.raw.as_ptr(), name.as_ptr(), val.as_ptr())
        };
        self.check(rc)
    }

    pub fn set_property_flag(&self, name: &CStr, value: bool) -> Result<(), String> {
        let mut flag: c_int = c_int::from(value);
        // SAFETY: live `mpv_handle`, `MPV_FORMAT_FLAG` expects a valid `*mut c_int`.
        let rc = unsafe {
            (self.lib.fns.mpv_set_property)(
                self.raw.as_ptr(),
                name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&raw mut flag).cast(),
            )
        };
        self.check(rc)
    }

    pub fn set_property_i64(&self, name: &CStr, mut value: i64) -> Result<(), String> {
        // SAFETY: live `mpv_handle`, `MPV_FORMAT_INT64` expects a valid `*mut i64`.
        let rc = unsafe {
            (self.lib.fns.mpv_set_property)(
                self.raw.as_ptr(),
                name.as_ptr(),
                MPV_FORMAT_INT64,
                (&raw mut value).cast(),
            )
        };
        self.check(rc)
    }

    pub fn set_property_f64(&self, name: &CStr, mut value: f64) -> Result<(), String> {
        // SAFETY: live `mpv_handle`, `MPV_FORMAT_DOUBLE` expects a valid `*mut f64`.
        let rc = unsafe {
            (self.lib.fns.mpv_set_property)(
                self.raw.as_ptr(),
                name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&raw mut value).cast(),
            )
        };
        self.check(rc)
    }

    pub fn get_property_string(&self, name: &CStr) -> Option<String> {
        // SAFETY: live `mpv_handle` and NUL-terminated property name.
        let ptr =
            unsafe { (self.lib.fns.mpv_get_property_string)(self.raw.as_ptr(), name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        struct StringGuard<'a> {
            ptr: *mut c_char,
            lib: &'a MpvLibrary,
        }
        impl Drop for StringGuard<'_> {
            fn drop(&mut self) {
                // SAFETY: `self.ptr` was allocated by `mpv_get_property_string`.
                unsafe {
                    (self.lib.fns.mpv_free)(self.ptr.cast());
                }
            }
        }
        let guard = StringGuard {
            ptr,
            lib: &self.lib,
        };
        // SAFETY: non-null NUL-terminated string allocated by libmpv.
        Some(
            unsafe { CStr::from_ptr(guard.ptr) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn get_property_node(&self, name: &CStr) -> Result<NodeValue, String> {
        let mut node = MaybeUninit::<mpv_node>::uninit();
        // SAFETY: live `mpv_handle` and writable `mpv_node` destination.
        let rc = unsafe {
            (self.lib.fns.mpv_get_property)(
                self.raw.as_ptr(),
                name.as_ptr(),
                MPV_FORMAT_NODE,
                node.as_mut_ptr().cast(),
            )
        };
        self.check(rc)?;
        // SAFETY: `mpv_get_property` returned 0 (`MPV_ERROR_SUCCESS`), initializing `node`.
        let mut node = unsafe { node.assume_init() };
        struct NodeGuard<'a> {
            node: *mut mpv_node,
            lib: &'a MpvLibrary,
        }
        impl Drop for NodeGuard<'_> {
            fn drop(&mut self) {
                // SAFETY: `self.node` was initialized by `mpv_get_property(..., MPV_FORMAT_NODE, ...)`.
                unsafe {
                    (self.lib.fns.mpv_free_node_contents)(self.node);
                }
            }
        }
        let _guard = NodeGuard {
            node: &raw mut node,
            lib: &self.lib,
        };
        // SAFETY: `node` remains valid until `_guard` drops at scope exit.
        Ok(unsafe { NodeValue::from_raw(&node) })
    }

    pub fn observe_property(
        &self,
        userdata: u64,
        name: &CStr,
        format: c_int,
    ) -> Result<(), String> {
        // SAFETY: live `mpv_handle` and NUL-terminated property name.
        let rc = unsafe {
            (self.lib.fns.mpv_observe_property)(self.raw.as_ptr(), userdata, name.as_ptr(), format)
        };
        self.check(rc)
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s).map_err(|_| "Command argument contains interior NUL"))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: `ptrs` is a NULL-terminated array of valid NUL-terminated C strings
        // backed by `owned`, which outlives `mpv_command`.
        let rc = unsafe { (self.lib.fns.mpv_command)(self.raw.as_ptr(), ptrs.as_ptr()) };
        self.check(rc)
    }

    pub fn command_async(&self, userdata: u64, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s).map_err(|_| "Command argument contains interior NUL"))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: `ptrs` is a NULL-terminated array of valid C strings copied synchronously by libmpv.
        let rc =
            unsafe { (self.lib.fns.mpv_command_async)(self.raw.as_ptr(), userdata, ptrs.as_ptr()) };
        self.check(rc)
    }

    pub fn wait_event(&self, timeout_secs: f64) -> Option<&mpv_event> {
        // SAFETY: single-worker call on live `mpv_handle`; returned pointer stays valid until
        // the next `mpv_wait_event` or `mpv_terminate_destroy` on this handle.
        let ptr = unsafe { (self.lib.fns.mpv_wait_event)(self.raw.as_ptr(), timeout_secs) };
        if ptr.is_null() {
            None
        } else {
            // SAFETY: non-null event pointer owned by `self.raw` until next wait/destroy.
            Some(unsafe { &*ptr })
        }
    }

    fn check(&self, rc: c_int) -> Result<(), String> {
        if rc >= MPV_ERROR_SUCCESS {
            Ok(())
        } else {
            Err(self.lib.error_message(rc))
        }
    }
}

impl Drop for MpvInstance {
    fn drop(&mut self) {
        // SAFETY: `self.raw` is uniquely owned and `self.lib` keeps `HMODULE` alive
        // throughout `mpv_terminate_destroy`.
        unsafe {
            (self.lib.fns.mpv_terminate_destroy)(self.raw.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpv_node_conversion_handles_nested_maps_and_arrays_without_ub() {
        let k_id = CString::new("id").unwrap();
        let k_type = CString::new("type").unwrap();
        let k_selected = CString::new("selected").unwrap();
        let v_audio = CString::new("audio").unwrap();

        let mut map_keys = [
            k_id.as_ptr().cast_mut(),
            k_type.as_ptr().cast_mut(),
            k_selected.as_ptr().cast_mut(),
        ];
        let mut map_vals = [
            mpv_node {
                u: mpv_node_u { int64: 2 },
                format: MPV_FORMAT_INT64,
            },
            mpv_node {
                u: mpv_node_u {
                    string: v_audio.as_ptr().cast_mut(),
                },
                format: MPV_FORMAT_STRING,
            },
            mpv_node {
                u: mpv_node_u { flag: 1 },
                format: MPV_FORMAT_FLAG,
            },
        ];
        let mut inner_map = mpv_node_list {
            num: 3,
            values: map_vals.as_mut_ptr(),
            keys: map_keys.as_mut_ptr(),
        };
        let mut array_elems = [mpv_node {
            u: mpv_node_u {
                list: &raw mut inner_map,
            },
            format: MPV_FORMAT_NODE_MAP,
        }];
        let mut outer_list = mpv_node_list {
            num: 1,
            values: array_elems.as_mut_ptr(),
            keys: std::ptr::null_mut(),
        };
        let root = mpv_node {
            u: mpv_node_u {
                list: &raw mut outer_list,
            },
            format: MPV_FORMAT_NODE_ARRAY,
        };

        let converted = unsafe { NodeValue::from_raw(&root) };
        let items = converted.as_array().expect("outer array");
        assert_eq!(items.len(), 1);
        let map = items[0].as_map().expect("inner map");
        assert_eq!(map.get("id").and_then(NodeValue::as_i64), Some(2));
        assert_eq!(map.get("type").and_then(NodeValue::as_str), Some("audio"));
        assert_eq!(map.get("selected").and_then(NodeValue::as_bool), Some(true));
    }

    #[test]
    fn loader_rejects_relative_and_missing_paths() {
        assert!(MpvLibrary::load(Path::new("libmpv-2.dll")).is_err());
        let missing = std::env::temp_dir().join("focusview-nonexistent-libmpv-2.dll");
        assert!(MpvLibrary::load(&missing).is_err());
    }
}
