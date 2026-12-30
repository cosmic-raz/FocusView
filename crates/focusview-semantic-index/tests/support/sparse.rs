//! Private oversized-fixture allocation; no product dependency or skipped check.
pub fn set_len(file: &std::fs::File, length: u64) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::{
            ffi::c_void,
            os::windows::{fs::MetadataExt, io::AsRawHandle},
            ptr,
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                device: *mut c_void,
                code: u32,
                input: *const c_void,
                input_bytes: u32,
                output: *mut c_void,
                output_bytes: u32,
                returned: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
        }
        // Windows SDK FSCTL_SET_SPARSE (winioctl.h); null input means set sparse.
        const FSCTL_SET_SPARSE: u32 = 0x000900c4;
        let mut returned = 0;
        // SAFETY: only a newly created, exclusively owned disposable fixture;
        // live synchronous File handle and returned DWORD. No input/output
        // buffers, overlapped operation, path interpretation or handle transfer.
        if unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_SPARSE,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        if file.metadata()?.file_attributes() & 0x200 == 0 {
            return Err(std::io::Error::other(
                "Oversized test fixture was not marked sparse",
            ));
        }
    }
    file.set_len(length)?;
    assert_eq!(
        file.metadata()?.len(),
        length,
        "full oversized boundary remains exercised"
    );
    Ok(())
}
