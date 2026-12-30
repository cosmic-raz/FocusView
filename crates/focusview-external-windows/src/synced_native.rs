//! Read-only configured locations, bounded to64 OneDrive roots. No login data.
use super::*;
use crate::synced_sources::{Inputs, MAX_ROOTS};
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn accounts(hive: HKEY, location: &str, cancel: &AtomicBool, result: &mut Inputs) -> Result<()> {
    check(cancel)?;
    let location = wide(location)?;
    let mut key = ptr::null_mut();
    if unsafe { RegOpenKeyExW(hive, location.as_ptr(), 0, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return Ok(());
    }
    let key = Key(key);
    for index in 0..MAX_ROOTS {
        check(cancel)?;
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                key.0,
                index as u32,
                name.as_mut_ptr(),
                &mut length,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if rc == windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS {
            return Ok(());
        }
        if rc != ERROR_SUCCESS || length as usize >= name.len() {
            continue;
        }
        if result.one_drive.len() == MAX_ROOTS {
            result.limited = true;
            return Ok(());
        }
        name[length as usize] = 0;
        let value = wide("UserFolder")?;
        let mut buffer = vec![0u16; LIMIT + 1];
        let mut bytes = (buffer.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(
                key.0,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if rc != ERROR_SUCCESS
            || bytes < 2
            || bytes as usize > buffer.len() * 2
            || !bytes.is_multiple_of(2)
        {
            continue;
        }
        let units = &buffer[..bytes as usize / 2];
        let end = units.iter().position(|&x| x == 0).unwrap_or(units.len());
        if let Ok(text) = String::from_utf16(&units[..end]) {
            result.one_drive.push(PathBuf::from(text));
        }
    }
    result.limited = true;
    Ok(())
}
pub(crate) fn inputs(cancel: &AtomicBool) -> Result<Inputs> {
    check(cancel)?;
    let _apartment = Apartment::new()?;
    let mut result = Inputs {
        profile: folder(&FOLDERID_Profile),
        pictures: folder(&FOLDERID_Pictures),
        ..Default::default()
    };
    for name in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        check(cancel)?;
        if let Some(value) = std::env::var_os(name) {
            result.one_drive.push(PathBuf::from(value));
        }
    }
    accounts(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\OneDrive\Accounts",
        cancel,
        &mut result,
    )?;
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synced_registry_reader_accepts_only_userfolder_and_observes_cancellation() {
        // A nonexistent disposable path exercises native open/refusal without
        // reading the owner's configured accounts or creating any registry key.
        let mut result = Inputs::default();
        accounts(
            HKEY_CURRENT_USER,
            &format!(r"Software\FocusViewRustTests\Absent-{}", std::process::id()),
            &AtomicBool::new(false),
            &mut result,
        )
        .unwrap();
        assert!(result.one_drive.is_empty() && !result.limited);
        assert!(
            accounts(
                HKEY_CURRENT_USER,
                "unused",
                &AtomicBool::new(true),
                &mut result
            )
            .is_err()
        );
    }
}
