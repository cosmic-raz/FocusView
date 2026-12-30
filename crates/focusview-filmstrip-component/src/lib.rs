//! This artifact depends only on the fixed public ABI. It has no application,
//! egui, filesystem, codec, model or network reference.
use focusview_component_abi::*;
use std::ffi::c_void;

#[derive(Default)]
struct Filmstrip {
    host: Option<HostV1>,
}
unsafe extern "C" fn create() -> *mut c_void {
    Box::into_raw(Box::<Filmstrip>::default()).cast()
}
unsafe extern "C" fn activate(instance: *mut c_void, host: *const HostV1, cancelled: u32) -> u32 {
    if instance.is_null() || host.is_null() {
        return INVALID;
    }
    if cancelled != 0 {
        return CANCELLED;
    }
    // SAFETY: the versioned contract requires a live instance from create and
    // a readable host table for this call; the table is copied, not retained.
    let (instance, host) = unsafe { (&mut *instance.cast::<Filmstrip>(), *host) };
    if instance.host.is_some()
        || host.version != VERSION
        || host.size as usize != std::mem::size_of::<HostV1>()
        || host.userdata.is_null()
        || host.available.is_none()
        || host.toggle.is_none()
        || host.release.is_none()
    {
        return INVALID;
    }
    instance.host = Some(host);
    OK
}
unsafe extern "C" fn available(instance: *mut c_void) -> u32 {
    if instance.is_null() {
        return UNAVAILABLE;
    }
    // SAFETY: a live instance is exclusively owned by the host runtime.
    let instance = unsafe { &*instance.cast::<Filmstrip>() };
    let Some(host) = instance.host else {
        return UNAVAILABLE;
    };
    // SAFETY: activate validates the callback; host lifetime covers activation.
    unsafe { host.available.expect("validated callback")(host.userdata) }
}
unsafe extern "C" fn invoke(instance: *mut c_void, cancelled: u32) -> u32 {
    if cancelled != 0 {
        return CANCELLED;
    }
    if instance.is_null() {
        return INVALID;
    }
    // SAFETY: a live instance is exclusively owned by the host runtime.
    let instance = unsafe { &*instance.cast::<Filmstrip>() };
    let Some(host) = instance.host else {
        return UNAVAILABLE;
    };
    // SAFETY: callbacks were validated and their userdata is retained by host.
    unsafe {
        if host.available.expect("validated callback")(host.userdata) != OK {
            return UNAVAILABLE;
        }
        host.toggle.expect("validated callback")(host.userdata, cancelled)
    }
}
unsafe extern "C" fn deactivate(instance: *mut c_void, cancelled: u32) -> u32 {
    if cancelled != 0 {
        return CANCELLED;
    }
    if instance.is_null() {
        return INVALID;
    }
    // SAFETY: unique runtime ownership serializes all instance mutations.
    let instance = unsafe { &mut *instance.cast::<Filmstrip>() };
    let Some(host) = instance.host else {
        return OK;
    };
    // SAFETY: callbacks/userdata are valid until this function succeeds.
    let status = unsafe { host.release.expect("validated callback")(host.userdata, cancelled) };
    if status == OK {
        instance.host = None;
    }
    status
}
unsafe extern "C" fn destroy(instance: *mut c_void) -> u32 {
    if instance.is_null() {
        return INVALID;
    }
    // SAFETY: only this module frees its allocation, exactly once. The host
    // cannot invoke the instance after successful destruction.
    drop(unsafe { Box::from_raw(instance.cast::<Filmstrip>()) });
    OK
}

/// # Safety
/// `out` must point to writable, aligned storage of `out_size` bytes. No module
/// function or instance may outlive the loaded library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn focusview_component_v1(
    version: u32,
    out: *mut ApiV1,
    out_size: u32,
) -> u32 {
    if version != VERSION || out.is_null() || out_size as usize != std::mem::size_of::<ApiV1>() {
        return INVALID;
    }
    let api = ApiV1 {
        version: VERSION,
        size: std::mem::size_of::<ApiV1>() as u32,
        component_id: identifier(COMPONENT),
        action_id: identifier(ACTION),
        create: Some(create),
        activate: Some(activate),
        available: Some(available),
        invoke: Some(invoke),
        deactivate: Some(deactivate),
        destroy: Some(destroy),
    };
    // SAFETY: validated caller-owned output storage; all fields initialized.
    unsafe {
        out.write(api);
    }
    OK
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_incompatible_handshake_without_writing_output() {
        let mut api = ApiV1::default();
        unsafe {
            assert_eq!(
                focusview_component_v1(2, &mut api, std::mem::size_of::<ApiV1>() as u32),
                INVALID
            );
            assert_eq!(api.version, 0);
            assert_eq!(focusview_component_v1(VERSION, &mut api, 1), INVALID);
            assert_eq!(
                focusview_component_v1(VERSION, std::ptr::null_mut(), 0),
                INVALID
            );
            assert_eq!(
                focusview_component_v1(VERSION, &mut api, std::mem::size_of::<ApiV1>() as u32),
                OK
            );
        }
        assert!(api.valid());
        api.version = 7;
        assert!(!api.valid());
    }
}
