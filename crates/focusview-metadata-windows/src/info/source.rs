//! Source admission, streamed proof and an exclusive no-replace move capability.
use super::*;
use focusview_file_identity::FileIdentity;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    time::SystemTime,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    path: PathBuf,
    identity: FileIdentity,
    bytes: u64,
    modified: SystemTime,
    created: SystemTime,
    sha256: [u8; 32],
}
impl Proof {
    pub(crate) fn valid(&self) -> bool {
        use std::os::windows::ffi::OsStrExt;
        self.path.is_absolute()
            && self.path.as_os_str().encode_wide().take(32768).count() <= 32767
            && !self.path.as_os_str().encode_wide().any(|v| v == 0)
            && self.identity.valid()
            && self.bytes <= crate::MAX_OS_SOURCE
    }
    pub(crate) fn matches_relocated(&self, actual: &Proof) -> bool {
        self.identity.same_file_object(actual.identity)
            && self.bytes == actual.bytes
            && self.modified == actual.modified
            && self.sha256 == actual.sha256
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }
    pub fn identity(&self) -> FileIdentity {
        self.identity
    }
    pub(crate) fn created(&self) -> SystemTime {
        self.created
    }
    /// Read-only revalidation. A writer must retain its own admitted guard
    /// through commit; a successful check alone does not reserve the path.
    pub fn still_matches(&self, cancel: &AtomicBool) -> Result<bool> {
        let mut guard = Guard::open(&self.path, cancel)?;
        Ok(guard.finish(cancel)? == *self)
    }
}
#[derive(Debug)]
pub(crate) struct Guard {
    file: File,
    proof: Proof,
}
fn digest(file: &mut File, cancel: &AtomicBool) -> Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    let mut bytes = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        check(cancel)?;
        let count = file.read(&mut bytes).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > crate::MAX_OS_SOURCE {
            return Err("Image information source exceeds512MiB.".into());
        }
        sha.update(&bytes[..count]);
    }
    Ok(sha.finalize().into())
}
impl Guard {
    pub(crate) fn file(&self) -> &File {
        &self.file
    }
    pub(crate) fn open(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        Self::open_impl(path, false, crate::MAX_OS_SOURCE, cancel)
    }
    pub(crate) fn open_bounded(path: &Path, limit: u64, cancel: &AtomicBool) -> Result<Self> {
        Self::open_impl(path, false, limit.min(crate::MAX_OS_SOURCE), cancel)
    }
    pub(crate) fn open_for_move(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        Self::open_impl(path, true, crate::MAX_OS_SOURCE, cancel)
    }
    fn open_impl(path: &Path, movable: bool, limit: u64, cancel: &AtomicBool) -> Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        check(cancel)?;
        if !path.is_absolute() || path.as_os_str().encode_wide().take(32768).count() > 32767 {
            return Err("Image information needs a bounded absolute source path.".into());
        }
        let lstat = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !lstat.is_file()
            || lstat.file_attributes() & 4 != 0
            || focusview_file_identity::is_reparse_or_link(path, &lstat)
            || lstat.len() > limit
        {
            return Err(
                "Image information requires an ordinary source no larger than512MiB.".into(),
            );
        }
        let mut options = OpenOptions::new();
        options.read(true);
        if lstat.file_attributes() & focusview_file_identity::FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0
        {
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        }
        if movable {
            use windows::Win32::Storage::FileSystem::{DELETE, FILE_GENERIC_READ};
            options
                .access_mode((FILE_GENERIC_READ | DELETE).0)
                .share_mode(FILE_SHARE_READ.0);
        } else {
            options.share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0);
        }
        let mut file = options.open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file()
            || meta.file_attributes() & 4 != 0
            || focusview_file_identity::is_file_reparse_or_link(&file, &meta)
            || meta.len() > limit
        {
            return Err(
                "Image information requires an ordinary source no larger than512MiB.".into(),
            );
        }
        let identity = focusview_file_identity::capture(path, &meta)
            .ok_or("Image information cannot safely identify this source.")?;
        let proof = Proof {
            path: path.to_path_buf(),
            identity,
            bytes: meta.len(),
            modified: meta.modified().map_err(|e| e.to_string())?,
            created: meta.created().map_err(|e| e.to_string())?,
            sha256: digest(&mut file, cancel)?,
        };
        Ok(Self { file, proof })
    }
    /// Move this held object to an absent path. The buffer uses the SDK layout
    /// and aligned storage; neither publication nor rollback may replace a path.
    pub(crate) fn rename_to(&mut self, destination: &Path, cancel: &AtomicBool) -> Result<Proof> {
        use std::{
            mem::{offset_of, size_of},
            os::windows::{ffi::OsStrExt, io::AsRawHandle},
        };
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle},
        };
        self.finish(cancel)?;
        let mut name = destination.as_os_str().encode_wide().collect::<Vec<_>>();
        if !destination.is_absolute() || name.contains(&0) || name.len() > 32767 {
            return Err("Metadata move refused an invalid destination.".into());
        }
        let name_bytes = name.len() * 2;
        name.push(0);
        let bytes = (offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2)
            .max(size_of::<FILE_RENAME_INFO>());
        let mut buffer = vec![0u64; bytes.div_ceil(8)];
        // SAFETY: aligned initialized storage covers the SDK header and complete
        // UTF16 name. The live held object has DELETE access. Replace=false and
        // null RootDirectory request an absolute, no-replace move of this object.
        unsafe {
            let header = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            std::ptr::write(header, FILE_RENAME_INFO::default());
            (*header).Anonymous.ReplaceIfExists = false;
            (*header).FileNameLength = name_bytes as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                std::ptr::addr_of_mut!((*header).FileName).cast::<u16>(),
                name.len(),
            );
            SetFileInformationByHandle(
                HANDLE(self.file.as_raw_handle()),
                FileRenameInfo,
                header.cast(),
                bytes as u32,
            )
            .map_err(|e| format!("Metadata no-replace move failed: {e}"))?;
        }
        self.proof.path = destination.to_path_buf();
        // NTFS name tunneling may change creation time. This is a known move of
        // our held object; retain the stable object key, data hash and mtime.
        let meta = self.file.metadata().map_err(|e| e.to_string())?;
        let identity = focusview_file_identity::capture(destination, &meta)
            .ok_or("Moved metadata source cannot be identified; retain the recovery journal.")?;
        if !self.proof.identity.same_file_object(identity) {
            return Err(
                "Moved metadata source has a different object key; retain the recovery journal."
                    .into(),
            );
        }
        self.proof.identity = identity;
        self.proof.created = meta.created().map_err(|e| e.to_string())?;
        // A successful no-replace move is committed even if cancellation
        // arrives immediately afterwards. Revalidation still checks the data.
        self.finish(&AtomicBool::new(false))
    }
    pub(crate) fn proof(&self) -> &Proof {
        &self.proof
    }
    pub(crate) fn finish(&mut self, cancel: &AtomicBool) -> Result<Proof> {
        check(cancel)?;
        let meta = self.file.metadata().map_err(|e| e.to_string())?;
        if meta.len() != self.proof.bytes
            || meta.modified().ok() != Some(self.proof.modified)
            || meta.created().ok() != Some(self.proof.created)
            || focusview_file_identity::capture(&self.proof.path, &meta)
                != Some(self.proof.identity)
            || digest(&mut self.file, cancel)? != self.proof.sha256
        {
            return Err("The source changed while reading image information.".into());
        }
        Ok(self.proof.clone())
    }
    pub(crate) fn copy_to(&mut self, output: &mut File, cancel: &AtomicBool) -> Result<()> {
        use std::io::Write;
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|e| e.to_string())?;
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            check(cancel)?;
            let count = self.file.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > self.proof.bytes {
                return Err("The source grew while staging metadata.".into());
            }
            output
                .write_all(&buffer[..count])
                .map_err(|e| e.to_string())?;
        }
        if total != self.proof.bytes {
            return Err("The source changed while staging metadata.".into());
        }
        output.sync_all().map_err(|e| e.to_string())?;
        self.finish(cancel)?;
        Ok(())
    }
}
