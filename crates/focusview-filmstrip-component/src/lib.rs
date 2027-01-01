//! This artifact depends only on the fixed public ABI. It has no application,
//! egui, filesystem, codec, model or network reference.
use focusview_component_abi::*;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Default)]
struct Filmstrip {
    host: Option<HostV1>,
}
unsafe extern "C" fn create() -> *mut c_void {
    catch_unwind(|| Box::into_raw(Box::<Filmstrip>::default()).cast())
        .unwrap_or(std::ptr::null_mut())
}
unsafe extern "C" fn activate(instance: *mut c_void, host: *const HostV1, cancelled: u32) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        let inst_ptr = instance.cast::<Filmstrip>();
        if inst_ptr.is_null() || !inst_ptr.is_aligned() || host.is_null() || !host.is_aligned() {
            return INVALID;
        }
        if cancelled != 0 {
            return CANCELLED;
        }
        // SAFETY: the versioned contract requires a live aligned instance from create and
        // a readable aligned host table for this call; the table is copied, not retained.
        let (instance, host) = unsafe { (&mut *inst_ptr, *host) };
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
    }))
    .unwrap_or(FAILED)
}
unsafe extern "C" fn available(instance: *mut c_void) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        let inst_ptr = instance.cast::<Filmstrip>();
        if inst_ptr.is_null() || !inst_ptr.is_aligned() {
            return UNAVAILABLE;
        }
        // SAFETY: a live instance is exclusively owned by the host runtime.
        let instance = unsafe { &*inst_ptr };
        let Some(host) = instance.host else {
            return UNAVAILABLE;
        };
        // SAFETY: activate validates the callback; host lifetime covers activation.
        unsafe { host.available.expect("validated callback")(host.userdata) }
    }))
    .unwrap_or(UNAVAILABLE)
}
unsafe extern "C" fn invoke(instance: *mut c_void, cancelled: u32) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if cancelled != 0 {
            return CANCELLED;
        }
        let inst_ptr = instance.cast::<Filmstrip>();
        if inst_ptr.is_null() || !inst_ptr.is_aligned() {
            return INVALID;
        }
        // SAFETY: a live instance is exclusively owned by the host runtime.
        let instance = unsafe { &*inst_ptr };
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
    }))
    .unwrap_or(FAILED)
}
unsafe extern "C" fn deactivate(instance: *mut c_void, cancelled: u32) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if cancelled != 0 {
            return CANCELLED;
        }
        let inst_ptr = instance.cast::<Filmstrip>();
        if inst_ptr.is_null() || !inst_ptr.is_aligned() {
            return INVALID;
        }
        // SAFETY: unique runtime ownership serializes all instance mutations.
        let instance = unsafe { &mut *inst_ptr };
        let Some(host) = instance.host else {
            return OK;
        };
        // SAFETY: callbacks/userdata are valid until this function succeeds.
        let status = unsafe { host.release.expect("validated callback")(host.userdata, cancelled) };
        if status == OK {
            instance.host = None;
        }
        status
    }))
    .unwrap_or(FAILED)
}
unsafe extern "C" fn destroy(instance: *mut c_void) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        let inst_ptr = instance.cast::<Filmstrip>();
        if inst_ptr.is_null() || !inst_ptr.is_aligned() {
            return INVALID;
        }
        // SAFETY: only this module frees its allocation, exactly once. The host
        // cannot invoke the instance after successful destruction.
        drop(unsafe { Box::from_raw(inst_ptr) });
        OK
    }))
    .unwrap_or(FAILED)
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
    catch_unwind(AssertUnwindSafe(|| {
        if version != VERSION
            || out.is_null()
            || !out.is_aligned()
            || out_size as usize != std::mem::size_of::<ApiV1>()
        {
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
        // SAFETY: validated caller-owned aligned output storage; all fields initialized.
        unsafe {
            out.write(api);
        }
        OK
    }))
    .unwrap_or(FAILED)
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
