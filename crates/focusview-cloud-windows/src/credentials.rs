use super::*;
use std::ptr;
use windows_sys::Win32::Security::Credentials::*;

fn checked_wide(value: &str) -> Result<Vec<u16>> {
    if value.is_empty() || value.contains('\0') {
        return Err(Error::InvalidRequest);
    }
    let mut units: Vec<u16> = value.encode_utf16().collect();
    if units.len() > 512 {
        return Err(Error::InvalidRequest);
    }
    units.push(0);
    Ok(units)
}
struct Native(*mut CREDENTIALW);
impl Drop for Native {
    fn drop(&mut self) {
        // SAFETY: CredRead returns a private OS-allocated buffer released exactly
        // once with CredFree. Scrub the bounded returned blob copy before free.
        unsafe {
            if !self.0.is_null() {
                let credential = &*self.0;
                if !credential.CredentialBlob.is_null() && credential.CredentialBlobSize <= 2560 {
                    for index in 0..credential.CredentialBlobSize as usize {
                        ptr::write_volatile(credential.CredentialBlob.add(index), 0);
                    }
                }
                CredFree(self.0.cast());
            }
        }
    }
}
fn load(target: &str) -> Result<Option<Native>> {
    let target = checked_wide(target)?;
    let mut pointer = ptr::null_mut();
    // SAFETY: stable NUL-terminated target and writable pointer slot; no
    // enumeration or fallback to a C#/owner credential namespace.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut pointer) } == 0 {
        if std::io::Error::last_os_error().raw_os_error() == Some(1168) {
            return Ok(None);
        }
        return Err(Error::Credential);
    }
    if pointer.is_null() {
        return Err(Error::Credential);
    }
    Ok(Some(Native(pointer)))
}
pub fn has(target: &str) -> Result<bool> {
    Ok(load(target)?.is_some())
}
pub fn read(target: &str) -> Result<Option<Secret>> {
    let Some(native) = load(target)? else {
        return Ok(None);
    };
    // SAFETY: live private credential allocation; validate pointer/count before
    // borrowing the blob and copy into a secret which clears its own allocation.
    let credential = unsafe { &*native.0 };
    if credential.CredentialBlob.is_null()
        || credential.CredentialBlobSize == 0
        || credential.CredentialBlobSize > 2560
    {
        return Err(Error::Credential);
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(
            credential.CredentialBlob,
            credential.CredentialBlobSize as usize,
        )
    };
    Secret::new(std::str::from_utf8(bytes).map_err(|_| Error::Credential)?).map(Some)
}
pub fn save(target: &str, secret: &Secret) -> Result<()> {
    let mut target = checked_wide(target)?;
    let mut username = checked_wide("FocusViewRust")?;
    // CredWrite only reads this blob. The immutable secret outlives the call;
    // Windows copies it into its protected per-user credential store.
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: secret.expose().len() as u32,
        CredentialBlob: secret.expose().as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: username.as_mut_ptr(),
        ..Default::default()
    };
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        Err(Error::Credential)
    } else {
        Ok(())
    }
}
pub fn remove(target: &str) -> Result<()> {
    let target = checked_wide(target)?;
    // SAFETY: exact bounded Rust-only target; deleting a missing key is idempotent.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0
        && std::io::Error::last_os_error().raw_os_error() != Some(1168)
    {
        Err(Error::Credential)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupt_isolated_blob_is_refused_and_can_be_replaced_or_removed() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let target = format!(
            "FocusViewRust/CloudAI/Test/{}-{nonce}/Corrupt",
            std::process::id()
        );
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = remove(&self.0);
            }
        }
        let _cleanup = Cleanup(target.clone());
        assert!(read(&target).unwrap().is_none());
        for mut bytes in [vec![0xff, 0xfe], vec![b'a', 0, b'b'], Vec::new()] {
            let mut name = checked_wide(&target).unwrap();
            let raw = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: name.as_mut_ptr(),
                CredentialBlobSize: bytes.len() as u32,
                CredentialBlob: bytes.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // Only this freshly named disposable Rust test target is mutated.
            assert_ne!(unsafe { CredWriteW(&raw, 0) }, 0);
            assert_eq!(read(&target).err(), Some(Error::Credential));
            let replacement = Secret::new("synthetic-recovered-key").unwrap();
            save(&target, &replacement).unwrap();
            assert_eq!(
                read(&target).unwrap().unwrap().expose(),
                replacement.expose()
            );
            remove(&target).unwrap();
            assert!(!has(&target).unwrap());
        }
    }
}
