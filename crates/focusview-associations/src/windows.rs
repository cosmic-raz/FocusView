//! Per-user registry only. Test roots are nested under a private volatile key;
//! no test writes affect actual Open With registration or UserChoice.
use super::*;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
    System::Registry::*,
};
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
pub fn status(plan: &Plan) -> Result<Status> {
    Ok(plan.classify(&Registry::current_user().snapshot()?))
}
pub fn previous_copy(plan: &Plan) -> Result<Option<Plan>> {
    Ok(plan.previous_copy(&Registry::current_user().snapshot()?))
}
pub fn replace_registered(plan: &Plan, previous: &Plan) -> Result<()> {
    if !plan.executable().is_file() {
        return Err(Error::InvalidPath);
    }
    plan.replace_registered(previous, &mut Registry::current_user())
}
pub fn register(plan: &Plan) -> Result<()> {
    if !plan.executable().is_file() {
        return Err(Error::InvalidPath);
    }
    plan.register(&mut Registry::current_user())
}
pub fn unregister(plan: &Plan) -> Result<bool> {
    let removed = plan.unregister(&mut Registry::current_user())?;
    cleanup_legacy_focusview_rust_registration(plan.executable());
    Ok(removed)
}
fn cleanup_legacy_focusview_rust_registration(executable: &Path) {
    let Some(cap_key) = open(
        HKEY_CURRENT_USER,
        r"Software\FocusViewRust\Capabilities",
        KEY_READ,
    )
    .ok()
    .flatten() else {
        return;
    };
    let exe_str = executable.to_string_lossy();
    let owned = matches!(
        query(&cap_key, "ApplicationPath"),
        Ok(Some(Value::Text(v))) if v.eq_ignore_ascii_case(&exe_str)
    );
    drop(cap_key);
    if !owned {
        return;
    }
    if let Ok(Some(reg_key)) = open(HKEY_CURRENT_USER, REGISTERED, KEY_WRITE) {
        unsafe {
            let _ = RegDeleteValueW(reg_key.0, wide("FocusView Rust").as_ptr());
        }
    }
    for tree in [
        r"Software\FocusViewRust",
        r"Software\Classes\FocusViewRust.Media.1",
        r"Software\Classes\Applications\focusview-rust.exe",
    ] {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, wide(tree).as_ptr());
        }
    }
}
pub fn open_default_apps() -> Result<()> {
    let uri = wide("ms-settings:defaultapps?registeredAppUser=FocusView");
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            ptr::null_mut(),
            wide("open").as_ptr(),
            uri.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    if result as isize <= 32 {
        Err(Error::Io)
    } else {
        Ok(())
    }
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn open(root: HKEY, path: &str, access: u32) -> Result<Option<Key>> {
    let name = wide(path);
    let mut handle = ptr::null_mut();
    let result = unsafe { RegOpenKeyExW(root, name.as_ptr(), 0, access, &mut handle) };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if result != ERROR_SUCCESS || handle.is_null() {
        return Err(Error::Io);
    }
    Ok(Some(Key(handle)))
}
fn create(root: HKEY, path: &str, volatile: bool) -> Result<Key> {
    let name = wide(path);
    let mut handle = ptr::null_mut();
    let result = unsafe {
        RegCreateKeyExW(
            root,
            name.as_ptr(),
            0,
            ptr::null(),
            if volatile {
                REG_OPTION_VOLATILE
            } else {
                REG_OPTION_NON_VOLATILE
            },
            KEY_READ | KEY_WRITE,
            ptr::null(),
            &mut handle,
            ptr::null_mut(),
        )
    };
    if result != ERROR_SUCCESS || handle.is_null() {
        return Err(Error::Io);
    }
    Ok(Key(handle))
}
fn address_allowed(address: &Address) -> bool {
    !address.key.contains('\0')
        && !address.name.contains('\0')
        && address.key.len() <= 16384
        && address.name.len() <= 32767
        && (if address.key == REGISTERED {
            address.name == APPLICATION
        } else {
            [CAPABILITIES, PROG_KEY, APP_KEY]
                .iter()
                .any(|root| address.key == *root || address.key.starts_with(&format!("{root}\\")))
        })
}
pub struct Registry {
    root: HKEY,
    _owned: Option<Key>,
    test_path: Option<String>,
}
impl Registry {
    pub fn current_user() -> Self {
        Self {
            root: HKEY_CURRENT_USER,
            _owned: None,
            test_path: None,
        }
    }
    pub fn isolated(name: &str) -> Result<Self> {
        if name.is_empty()
            || name.len() > 64
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::InvalidPath);
        }
        let path = format!(r"Software\FocusView\Tests\{name}");
        // Avoid adopting or deleting an existing test key on a nonce collision.
        if open(HKEY_CURRENT_USER, &path, KEY_READ)?.is_some() {
            return Err(Error::Conflict);
        }
        let key = create(HKEY_CURRENT_USER, &path, true)?;
        Ok(Self {
            root: key.0,
            _owned: Some(key),
            test_path: Some(path),
        })
    }
}
impl Drop for Registry {
    fn drop(&mut self) {
        if let Some(path) = &self.test_path {
            self._owned.take();
            // SAFETY: exact validated private test nonce path, created by this
            // instance. This never targets the live Classes/RegisteredApps tree.
            unsafe {
                RegDeleteTreeW(HKEY_CURRENT_USER, wide(path).as_ptr());
            }
        }
    }
}
fn decode(kind: u32, data: Vec<u8>) -> Value {
    if kind == REG_SZ && data.len().is_multiple_of(2) {
        let mut text: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        if text.last() == Some(&0) {
            text.pop();
        }
        if let Ok(text) = String::from_utf16(&text) {
            return Value::Text(text);
        }
    }
    Value::Other(kind, data)
}
fn query(key: &Key, name: &str) -> Result<Option<Value>> {
    let name = wide(name);
    let mut kind = 0;
    let mut size = 0;
    let result = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            ptr::null_mut(),
            &mut size,
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if result != ERROR_SUCCESS {
        return Err(Error::Io);
    }
    if size > 65536 {
        return Err(Error::Limit);
    }
    let mut data = vec![0; size as usize];
    let result = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            data.as_mut_ptr(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS || size as usize > data.len() {
        return Err(Error::Changed);
    }
    data.truncate(size as usize);
    Ok(Some(decode(kind, data)))
}
fn enumerate(
    root: HKEY,
    path: &str,
    depth: usize,
    output: &mut Snapshot,
    keys: &mut Vec<String>,
) -> Result<()> {
    if depth > 16 || keys.len() > 1024 || output.len() > 4096 {
        return Err(Error::Limit);
    }
    let Some(key) = open(root, path, KEY_READ)? else {
        return Ok(());
    };
    keys.push(path.into());
    for index in 0..4097 {
        let mut name = vec![0u16; 32768];
        let mut name_len = name.len() as u32;
        let mut kind = 0;
        let mut data = vec![0u8; 65536];
        let mut data_len = data.len() as u32;
        let status = unsafe {
            RegEnumValueW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut data_len,
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status != ERROR_SUCCESS {
            return Err(Error::Limit);
        }
        if output.len() == 4096 {
            return Err(Error::Limit);
        }
        let name = String::from_utf16(&name[..name_len as usize]).map_err(|_| Error::Io)?;
        data.truncate(data_len as usize);
        output.insert(Address::new(path, name), decode(kind, data));
    }
    for index in 0..1025 {
        let mut name = [0u16; 256];
        let mut size = name.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut size,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status != ERROR_SUCCESS {
            return Err(Error::Limit);
        }
        let name = String::from_utf16(&name[..size as usize]).map_err(|_| Error::Io)?;
        enumerate(root, &format!("{path}\\{name}"), depth + 1, output, keys)?;
    }
    Ok(())
}
impl Store for Registry {
    fn snapshot(&self) -> Result<Snapshot> {
        let mut result = Snapshot::new();
        let mut keys = vec![];
        for root in [CAPABILITIES, PROG_KEY, APP_KEY] {
            enumerate(self.root, root, 0, &mut result, &mut keys)?;
        }
        let address = Address::new(REGISTERED, APPLICATION);
        if let Some(value) = self.get(&address)? {
            result.insert(address, value);
        }
        Ok(result)
    }
    fn get(&self, address: &Address) -> Result<Option<Value>> {
        if !address_allowed(address) {
            return Err(Error::InvalidPath);
        }
        match open(self.root, &address.key, KEY_READ)? {
            Some(key) => query(&key, &address.name),
            None => Ok(None),
        }
    }
    fn set(&mut self, address: &Address, value: Option<&Value>) -> Result<()> {
        if !address_allowed(address) {
            return Err(Error::InvalidPath);
        }
        let key = if value.is_some() {
            create(self.root, &address.key, self.test_path.is_some())?
        } else {
            let Some(key) = open(self.root, &address.key, KEY_WRITE)? else {
                return Ok(());
            };
            key
        };
        let name = wide(&address.name);
        let status = if let Some(value) = value {
            let (kind, data) = match value {
                Value::Text(text) => (
                    REG_SZ,
                    wide(text)
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect::<Vec<_>>(),
                ),
                Value::Other(kind, bytes) => (*kind, bytes.clone()),
            };
            if data.len() > 65536 {
                return Err(Error::Limit);
            }
            unsafe {
                RegSetValueExW(
                    key.0,
                    name.as_ptr(),
                    0,
                    kind,
                    data.as_ptr(),
                    data.len() as u32,
                )
            }
        } else {
            unsafe { RegDeleteValueW(key.0, name.as_ptr()) }
        };
        if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
    fn remove_empty_keys(&mut self) -> Result<()> {
        let mut data = Snapshot::new();
        let mut keys = vec![];
        for root in [CAPABILITIES, PROG_KEY, APP_KEY] {
            enumerate(self.root, root, 0, &mut data, &mut keys)?;
        }
        keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
        for path in keys {
            let Some(key) = open(self.root, &path, KEY_READ)? else {
                continue;
            };
            let mut values = 0;
            let mut subkeys = 0;
            let status = unsafe {
                RegQueryInfoKeyW(
                    key.0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                    &mut subkeys,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut values,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                return Err(Error::Io);
            }
            drop(key);
            if values == 0 && subkeys == 0 {
                unsafe {
                    RegDeleteKeyW(self.root, wide(&path).as_ptr());
                }
            }
        }
        Ok(())
    }
    fn notify(&self) {
        if self.test_path.is_none() {
            unsafe {
                windows_sys::Win32::UI::Shell::SHChangeNotify(
                    0x08000000,
                    0,
                    ptr::null(),
                    ptr::null(),
                );
            }
        }
    }
}
