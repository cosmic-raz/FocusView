//! Thread-owned system ICU C API; bounded buffers and system32-only dynamic loading.
use super::{MAX_KEY_BYTES, MAX_TEXT_UTF16, Result};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    marker::PhantomData,
};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn GetUserDefaultLocaleName(name: *mut u16, capacity: i32) -> i32;
}
/// Read the process user's locale on its worker; changes no Windows preference.
pub fn user_locale() -> Result<String> {
    let mut name = [0; 85];
    // SAFETY: exact writable capacity including the native terminator.
    let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    if !(2..=85).contains(&length) || name[length as usize - 1] != 0 {
        return Err("Windows user locale is unavailable".into());
    }
    String::from_utf16(&name[..length as usize - 1])
        .map_err(|_| "Windows locale is invalid UTF-16".into())
}
type Open = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void);
type Rules = unsafe extern "C" fn(*const c_void, *mut i32) -> *const u16;
type OpenRules =
    unsafe extern "C" fn(*const u16, i32, i32, i32, *mut c_void, *mut i32) -> *mut c_void;
type Attribute = unsafe extern "C" fn(*mut c_void, i32, i32, *mut i32);
type Key = unsafe extern "C" fn(*const c_void, *const u16, i32, *mut u8, i32) -> i32;
struct Module(*mut c_void);
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
impl Module {
    fn load() -> Result<Self> {
        let name: Vec<u16> = "icu.dll".encode_utf16().chain(Some(0)).collect();
        // SAFETY: fixed terminated name; OS-only dependency search, no app/current-directory loading.
        let handle = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x800) };
        if handle.is_null() {
            Err("System ICU is unavailable".into())
        } else {
            Ok(Self(handle))
        }
    }
    fn symbol(&self, name: &CStr) -> Result<*mut c_void> {
        // SAFETY: fixed documented symbol, terminated string, owned live module.
        let value = unsafe { GetProcAddress(self.0, name.as_ptr()) };
        if value.is_null() {
            Err(format!(
                "System ICU symbol unavailable: {}",
                name.to_string_lossy()
            ))
        } else {
            Ok(value)
        }
    }
}
#[derive(Clone, Copy)]
struct Api {
    open: Open,
    close: Close,
    rules: Rules,
    open_rules: OpenRules,
    attribute: Attribute,
    key: Key,
}
impl Api {
    fn load(module: &Module) -> Result<Self> {
        // SAFETY: pinned Windows SDK ICU declarations; each symbol has the corresponding C signature.
        unsafe {
            Ok(Self {
                open: std::mem::transmute::<*mut c_void, Open>(module.symbol(c"ucol_open")?),
                close: std::mem::transmute::<*mut c_void, Close>(module.symbol(c"ucol_close")?),
                rules: std::mem::transmute::<*mut c_void, Rules>(module.symbol(c"ucol_getRules")?),
                open_rules: std::mem::transmute::<*mut c_void, OpenRules>(
                    module.symbol(c"ucol_openRules")?,
                ),
                attribute: std::mem::transmute::<*mut c_void, Attribute>(
                    module.symbol(c"ucol_setAttribute")?,
                ),
                key: std::mem::transmute::<*mut c_void, Key>(module.symbol(c"ucol_getSortKey")?),
            })
        }
    }
}
struct Raw<'a> {
    handle: *mut c_void,
    api: &'a Api,
}
impl Drop for Raw<'_> {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                (self.api.close)(self.handle);
            }
        }
    }
}
pub struct Collator {
    handle: *mut c_void,
    api: Api,
    _module: Module,
    _thread: PhantomData<*mut ()>,
}
impl Collator {
    pub fn new(locale: &str) -> Result<Self> {
        if locale.is_empty() || locale.len() > 85 {
            return Err("Locale budget".into());
        }
        let locale = CString::new(locale).map_err(|_| "Locale contains NUL")?;
        let module = Module::load()?;
        let api = Api::load(&module)?;
        let mut status = 0;
        // SAFETY: terminated locale name and writable status, functions retain no borrowed Rust buffer.
        let base = Raw {
            handle: unsafe { (api.open)(locale.as_ptr(), &mut status) },
            api: &api,
        };
        if status > 0 || base.handle.is_null() {
            return Err(format!("ICU locale open failed: {status}"));
        }
        let mut length = 0;
        let pointer = unsafe { (api.rules)(base.handle, &mut length) };
        if !(0..=65536).contains(&length) || (length > 0 && pointer.is_null()) {
            return Err("ICU rule budget".into());
        }
        // SAFETY: ICU-owned immutable rule buffer with admitted length, alive until base is closed.
        let prefix = if length == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(pointer, length as usize) }
        };
        let rules = super::rules::append(prefix)?;
        status = 0;
        let mut custom = Raw {
            handle: unsafe {
                (api.open_rules)(
                    rules.as_ptr(),
                    rules.len() as i32,
                    -1,
                    1,
                    std::ptr::null_mut(),
                    &mut status,
                )
            },
            api: &api,
        };
        if status > 0 || custom.handle.is_null() {
            return Err(format!("ICU custom rules failed: {status}"));
        }
        status = 0;
        unsafe {
            (api.attribute)(custom.handle, 5, 1, &mut status);
        }
        if status > 0 {
            return Err(format!("ICU strength failed: {status}"));
        }
        let handle = custom.handle;
        custom.handle = std::ptr::null_mut();
        drop(custom);
        drop(base);
        Ok(Self {
            handle,
            api,
            _module: module,
            _thread: PhantomData,
        })
    }
    pub fn key(&self, text: &str) -> Result<Vec<u8>> {
        let mut short_input = [0; 256];
        let long_input;
        let input = if text.len() <= short_input.len() {
            let mut length = 0;
            for (index, unit) in text.encode_utf16().enumerate() {
                short_input[index] = unit;
                length = index + 1;
            }
            &short_input[..length]
        } else {
            long_input = text
                .encode_utf16()
                .take(MAX_TEXT_UTF16 + 1)
                .collect::<Vec<_>>();
            long_input.as_slice()
        };
        if input.len() > MAX_TEXT_UTF16 || input.contains(&0) {
            return Err("Sort input budget".into());
        }
        let mut short_output = [0; 256];
        // SAFETY: admitted immutable input, exact writable capacity and an owned live collator.
        let required = unsafe {
            (self.api.key)(
                self.handle,
                input.as_ptr(),
                input.len() as i32,
                short_output.as_mut_ptr(),
                short_output.len() as i32,
            )
        };
        if required <= 0 || required as usize > MAX_KEY_BYTES {
            return Err("Sort-key budget".into());
        }
        if required as usize <= short_output.len() {
            let output = &short_output[..required as usize];
            if output.last() != Some(&0) {
                return Err("Sort-key size changed".into());
            }
            return Ok(output.to_vec());
        }
        let mut output = vec![0; required as usize];
        // SAFETY: the input is unchanged and the output has the required capacity.
        let actual = unsafe {
            (self.api.key)(
                self.handle,
                input.as_ptr(),
                input.len() as i32,
                output.as_mut_ptr(),
                required,
            )
        };
        if actual != required || output.last() != Some(&0) {
            return Err("Sort-key size changed".into());
        }
        Ok(output)
    }
}
impl Drop for Collator {
    fn drop(&mut self) {
        unsafe {
            (self.api.close)(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_long_keys_match_the_icu_sizing_call() {
        let collator = Collator::new("en-US").unwrap();
        for text in [
            String::new(),
            "中文-ফটো.png".into(),
            "a".repeat(256),
            "😀".repeat(65),
            "中文-ফটো.png".repeat(100),
        ] {
            let input: Vec<_> = text.encode_utf16().collect();
            let reference_length = unsafe {
                (collator.api.key)(
                    collator.handle,
                    input.as_ptr(),
                    input.len() as i32,
                    std::ptr::null_mut(),
                    0,
                )
            };
            assert!(reference_length > 0);
            let mut reference = vec![0; reference_length as usize];
            let actual = unsafe {
                (collator.api.key)(
                    collator.handle,
                    input.as_ptr(),
                    input.len() as i32,
                    reference.as_mut_ptr(),
                    reference_length,
                )
            };
            assert_eq!(actual, reference_length);
            assert_eq!(collator.key(&text).unwrap(), reference);
        }
    }
}
