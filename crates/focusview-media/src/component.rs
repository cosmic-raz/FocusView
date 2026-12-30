//! Dynamic `libmpv-2.dll` discovery, PE/ABI validation, on-demand installer, and uninstaller.
//!
//! Never calls `LoadLibraryExW` or scans disk at photo-viewer startup.

use crate::ffi::MpvLibrary;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
};

pub const LIBMPV_DLL_NAME: &str = "libmpv-2.dll";
pub const RECEIPT_FILE_NAME: &str = "media-engine-receipt.json";
pub const RELEASE_PAGE_URL: &str = "https://github.com/cosmic-raz/FocusView/releases";

const MIN_DLL_BYTES: u64 = 512;
const MAX_DLL_BYTES: u64 = 256 * 1024 * 1024;
static STAGE_NONCE: AtomicU64 = AtomicU64::new(1);

/// Cached process-wide `MpvLibrary` handle so active sessions share one `HMODULE`
/// and explicit Uninstall can release the cached reference (`FreeLibrary`) before deleting.
static CACHED_LIBRARY: LazyLock<Mutex<Option<Arc<MpvLibrary>>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaEngineSource {
    BundledAppLocal,
    UserInstalled,
    DebugOverride,
}

impl MediaEngineSource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::BundledAppLocal => "APP-LOCAL BUNDLED",
            Self::UserInstalled => "USER COMPONENT STORE",
            Self::DebugOverride => "DEBUG OVERRIDE",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MediaEngineStatus {
    Installed {
        path: PathBuf,
        source: MediaEngineSource,
        api_version: Option<u32>,
    },
    NotInstalled,
    Installing {
        progress: Option<f32>,
        stage: String,
    },
    Error(String),
}

impl MediaEngineStatus {
    pub fn is_installed(&self) -> bool {
        matches!(self, Self::Installed { .. })
    }

    pub fn is_installing(&self) -> bool {
        matches!(self, Self::Installing { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaEngineRelease {
    pub version: &'static str,
    pub url: &'static str,
    pub archive_name: &'static str,
    pub archive_bytes: u64,
    pub archive_sha256: &'static str,
    /// `Some("libmpv-2.dll")` (or path inside ZIP) for a `.zip` release asset,
    /// or `None` when the asset itself is a direct `libmpv-2.dll` binary.
    pub zip_member_path: Option<&'static str>,
    pub dll_bytes: u64,
    pub dll_sha256: &'static str,
}

/// Official pinned release descriptor under `https://github.com/cosmic-raz/FocusView/releases/...`.
///
/// Remains `None` until the release binary asset and its exact SHA-256 digest are published on
/// GitHub Releases; local `libmpv-2.dll` import and app-local bundled `libmpv-2.dll` work immediately.
pub const PUBLISHED_RELEASE: Option<MediaEngineRelease> = None;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInstallReceipt {
    pub schema: u32,
    pub dll_name: String,
    pub bytes: u64,
    pub sha256: String,
    pub api_version: u32,
    pub origin: String,
}

/// Resolves `%LOCALAPPDATA%\FocusViewRust\components\media` (or `<FOCUSVIEW_PROFILE_DIR>\components\media`
/// when isolated in tests/portable mode). Performs no filesystem I/O.
pub fn default_component_store_dir() -> Result<PathBuf, String> {
    if let Some(isolated) = std::env::var_os("FOCUSVIEW_PROFILE_DIR") {
        let root = PathBuf::from(isolated);
        if !root.is_absolute() || root.as_os_str().len() > 32767 {
            return Err("FOCUSVIEW_PROFILE_DIR must be an absolute directory.".into());
        }
        return Ok(root.join("components").join("media"));
    }
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| "LOCALAPPDATA environment variable is unavailable.".to_owned())?;
    Ok(local_app_data
        .join("FocusViewRust")
        .join("components")
        .join("media"))
}

fn candidate_is_safe_regular_file(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < MIN_DLL_BYTES || meta.len() > MAX_DLL_BYTES {
        return false;
    }
    if focusview_file_identity::is_reparse_or_link(path, &meta) {
        return false;
    }
    for ancestor in path.ancestors().skip(1) {
        if let Ok(dir_meta) = fs::symlink_metadata(ancestor)
            && focusview_file_identity::is_reparse_or_link(ancestor, &dir_meta)
        {
            return false;
        }
    }
    true
}

/// Discovers `libmpv-2.dll` using explicit directory roots without calling `LoadLibraryExW`:
/// 1. App-local sibling `<exe_dir>\libmpv-2.dll`
/// 2. User component store `<store_dir>\libmpv-2.dll`
/// 3. Debug/test-only override `debug_override` (`FOCUSVIEW_LIBMPV_PATH`)
pub fn discover_libmpv_in(
    exe_dir: Option<&Path>,
    store_dir: Option<&Path>,
    debug_override: Option<&Path>,
) -> Option<(PathBuf, MediaEngineSource)> {
    if let Some(dir) = exe_dir {
        let bundled = dir.join(LIBMPV_DLL_NAME);
        if candidate_is_safe_regular_file(&bundled) {
            return Some((bundled, MediaEngineSource::BundledAppLocal));
        }
    }
    if let Some(dir) = store_dir {
        let installed = dir.join(LIBMPV_DLL_NAME);
        if candidate_is_safe_regular_file(&installed) {
            return Some((installed, MediaEngineSource::UserInstalled));
        }
    }
    if let Some(custom) = debug_override
        && candidate_is_safe_regular_file(custom)
    {
        return Some((custom.to_path_buf(), MediaEngineSource::DebugOverride));
    }
    None
}

/// Discovers `libmpv-2.dll` in standard runtime locations without loading the DLL.
pub fn discover_libmpv() -> Option<(PathBuf, MediaEngineSource)> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let store_dir = default_component_store_dir().ok();
    #[cfg(any(test, debug_assertions))]
    let debug_override = std::env::var_os("FOCUSVIEW_LIBMPV_PATH").map(PathBuf::from);
    #[cfg(not(any(test, debug_assertions)))]
    let debug_override: Option<PathBuf> = None;

    discover_libmpv_in(
        exe_dir.as_deref(),
        store_dir.as_deref(),
        debug_override.as_deref(),
    )
}

pub fn read_receipt(store_dir: &Path) -> Option<MediaInstallReceipt> {
    let path = store_dir.join(RECEIPT_FILE_NAME);
    if !candidate_is_safe_regular_file_small(&path) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.len() > 64 * 1024 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn candidate_is_safe_regular_file_small(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    meta.is_file()
        && meta.len() <= 64 * 1024
        && !focusview_file_identity::is_reparse_or_link(path, &meta)
}

/// Loads `libmpv-2.dll` on demand (or reuses the already-loaded `Arc<MpvLibrary>` if the path matches).
pub fn load_or_get_library() -> Result<(Arc<MpvLibrary>, MediaEngineSource), String> {
    let (path, source) = discover_libmpv().ok_or_else(|| {
        "Media Engine (libmpv-2.dll) is not installed. Install or locate libmpv-2.dll in Settings → Components.".to_owned()
    })?;
    let mut guard = CACHED_LIBRARY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(existing) = guard.as_ref()
        && existing.path() == path
    {
        return Ok((Arc::clone(existing), source));
    }
    let loaded = MpvLibrary::load(&path)?;
    *guard = Some(Arc::clone(&loaded));
    Ok((loaded, source))
}

/// Drops the cached `Arc<MpvLibrary>` reference if no active playback sessions hold a clone.
/// Returns `Err` if a playback session is still holding `libmpv-2.dll` open.
pub fn clear_cached_library() -> Result<(), String> {
    let mut guard = CACHED_LIBRARY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(existing) = guard.as_ref()
        && Arc::strong_count(existing) > 1
    {
        return Err(
            "Stop active audio/video playback before replacing or uninstalling libmpv-2.dll."
                .into(),
        );
    }
    *guard = None;
    Ok(())
}

/// Validates that `header` begins with a valid Windows PE DLL image matching the current CPU architecture.
pub fn validate_pe_dll_bytes(header: &[u8]) -> Result<(), String> {
    if header.len() < 0x100 || &header[0..2] != b"MZ" {
        return Err("Selected file is not a valid Windows PE DLL (missing MZ header).".into());
    }
    let pe_offset = u32::from_le_bytes(
        header[0x3C..0x40]
            .try_into()
            .map_err(|_| "Truncated DOS header")?,
    ) as usize;
    if pe_offset < 0x40 || pe_offset.saturating_add(24) > header.len() {
        return Err("Selected file has an invalid or truncated PE header.".into());
    }
    if &header[pe_offset..pe_offset + 4] != b"PE\0\0" {
        return Err("Selected file is missing the PE\\0\\0 signature.".into());
    }
    let machine = u16::from_le_bytes(
        header[pe_offset + 4..pe_offset + 6]
            .try_into()
            .map_err(|_| "Truncated COFF header")?,
    );
    let expected_machine: u16 = if cfg!(target_arch = "x86_64") {
        0x8664
    } else if cfg!(target_arch = "aarch64") {
        0xAA64
    } else {
        0x014C
    };
    if machine != expected_machine {
        return Err(format!(
            "DLL architecture mismatch (PE machine {machine:#06x}, expected {expected_machine:#06x}). Choose a 64-bit Windows libmpv-2.dll."
        ));
    }
    let characteristics = u16::from_le_bytes(
        header[pe_offset + 22..pe_offset + 24]
            .try_into()
            .map_err(|_| "Truncated COFF characteristics")?,
    );
    const IMAGE_FILE_DLL: u16 = 0x2000;
    if characteristics & IMAGE_FILE_DLL == 0 {
        return Err("Selected PE binary is an executable, not a dynamic library (.dll).".into());
    }
    Ok(())
}

fn ensure_safe_store_dir(store_dir: &Path) -> Result<(), String> {
    if !store_dir.is_absolute() {
        return Err("Component store directory must be an absolute path.".into());
    }
    for ancestor in store_dir.ancestors() {
        if let Ok(meta) = fs::symlink_metadata(ancestor)
            && focusview_file_identity::is_reparse_or_link(ancestor, &meta)
        {
            return Err("Component store refuses symlink or junction directories.".into());
        }
    }
    fs::create_dir_all(store_dir).map_err(|e| {
        format!(
            "Cannot create component directory {}: {e}",
            store_dir.display()
        )
    })?;
    let meta = fs::symlink_metadata(store_dir).map_err(|e| e.to_string())?;
    if !meta.is_dir() || focusview_file_identity::is_reparse_or_link(store_dir, &meta) {
        return Err("Component store path is not a safe directory.".into());
    }
    Ok(())
}

struct StageDir(PathBuf);
impl Drop for StageDir {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join(LIBMPV_DLL_NAME));
        let _ = fs::remove_file(self.0.join(RECEIPT_FILE_NAME));
        let _ = fs::remove_dir(&self.0);
    }
}

/// Validates and atomically installs a local `libmpv-2.dll` into `store_dir`.
///
/// Stages into a private subdirectory first so `source_path` cannot be swapped between
/// PE/ABI validation and publication, preserves and rolls back any existing installed DLL
/// on error, and writes `media-engine-receipt.json`.
pub fn install_local_libmpv(
    source_path: &Path,
    store_dir: &Path,
    cancel: &AtomicBool,
) -> Result<MediaInstallReceipt, String> {
    install_local_libmpv_with_validator(source_path, store_dir, cancel, |staged_dll| {
        let lib = MpvLibrary::load(staged_dll)?;
        let ver = lib.api_version();
        drop(lib);
        Ok(ver)
    })
}

pub fn install_local_libmpv_with_validator(
    source_path: &Path,
    store_dir: &Path,
    cancel: &AtomicBool,
    validate_abi: impl FnOnce(&Path) -> Result<u32, String>,
) -> Result<MediaInstallReceipt, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Media Engine installation cancelled.".into());
    }
    if !source_path.is_absolute() {
        return Err("Choose an absolute path to libmpv-2.dll.".into());
    }
    if !source_path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
    {
        return Err("Choose a .dll file (libmpv-2.dll).".into());
    }
    let src_meta = fs::symlink_metadata(source_path)
        .map_err(|e| format!("Cannot read {}: {e}", source_path.display()))?;
    if !src_meta.is_file() || focusview_file_identity::is_reparse_or_link(source_path, &src_meta) {
        return Err("Selected DLL must be an ordinary file, not a symlink or junction.".into());
    }
    if src_meta.len() < MIN_DLL_BYTES || src_meta.len() > MAX_DLL_BYTES {
        return Err("Selected DLL size is outside the valid 512 B – 256 MiB bounds.".into());
    }

    ensure_safe_store_dir(store_dir)?;
    clear_cached_library()?;

    let target_dll = store_dir.join(LIBMPV_DLL_NAME);
    if source_path == target_dll {
        return Err("Selected libmpv-2.dll is already in the FocusView component store.".into());
    }

    let nonce = STAGE_NONCE.fetch_add(1, Ordering::Relaxed);
    let stage_dir = store_dir.join(format!(".stage-{}-{nonce}", std::process::id()));
    fs::create_dir(&stage_dir).map_err(|e| format!("Cannot create staging folder: {e}"))?;
    let stage = StageDir(stage_dir);
    let staged_dll = stage.0.join(LIBMPV_DLL_NAME);

    // Stream copy + PE header check + SHA-256 hash into private staged file.
    let mut reader = File::open(source_path)
        .map_err(|e| format!("Cannot open {}: {e}", source_path.display()))?;
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged_dll)
        .map_err(|e| format!("Cannot create staged DLL: {e}"))?;

    let mut hasher = Sha256::new();
    let mut total_bytes = 0u64;
    let mut header_buf = Vec::with_capacity(4096);
    let mut chunk = vec![0u8; 128 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Media Engine installation cancelled.".into());
        }
        let n = reader.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total_bytes = total_bytes
            .checked_add(n as u64)
            .ok_or("DLL size overflow")?;
        if total_bytes > MAX_DLL_BYTES {
            return Err("Selected DLL exceeds the 256 MiB safety limit.".into());
        }
        if header_buf.len() < 4096 {
            let take = (4096 - header_buf.len()).min(n);
            header_buf.extend_from_slice(&chunk[..take]);
        }
        hasher.update(&chunk[..n]);
        writer.write_all(&chunk[..n]).map_err(|e| e.to_string())?;
    }
    writer.sync_all().map_err(|e| e.to_string())?;
    drop(writer);
    drop(reader);

    validate_pe_dll_bytes(&header_buf)?;
    let api_version = validate_abi(&staged_dll)?;
    let sha256 = format!("{:x}", hasher.finalize());

    publish_staged_dll(
        &staged_dll,
        store_dir,
        MediaInstallReceipt {
            schema: 1,
            dll_name: LIBMPV_DLL_NAME.to_owned(),
            bytes: total_bytes,
            sha256,
            api_version,
            origin: "local-import".to_owned(),
        },
        nonce,
    )
}

fn publish_staged_dll(
    staged_dll: &Path,
    store_dir: &Path,
    receipt: MediaInstallReceipt,
    nonce: u64,
) -> Result<MediaInstallReceipt, String> {
    let target_dll = store_dir.join(LIBMPV_DLL_NAME);
    let backup_dll = store_dir.join(format!(".backup-{}-{nonce}.dll", std::process::id()));
    let had_existing = target_dll.exists();

    if had_existing {
        let meta = fs::symlink_metadata(&target_dll).map_err(|e| e.to_string())?;
        if focusview_file_identity::is_reparse_or_link(&target_dll, &meta) {
            return Err("Refusing to replace a symlink/reparse target in component store.".into());
        }
        move_no_replace_portable(&target_dll, &backup_dll).map_err(|e| {
            format!("Cannot stage existing libmpv-2.dll backup (is playback active?): {e}")
        })?;
    }

    if let Err(err) = move_no_replace_portable(staged_dll, &target_dll) {
        if had_existing {
            let _ = move_no_replace_portable(&backup_dll, &target_dll);
        }
        return Err(format!("Could not publish libmpv-2.dll: {err}"));
    }

    let receipt_bytes = serde_json::to_vec_pretty(&receipt).map_err(|e| e.to_string())?;
    let receipt_target = store_dir.join(RECEIPT_FILE_NAME);
    let receipt_stage = store_dir.join(format!(".receipt-{}-{nonce}.tmp", std::process::id()));
    if let Err(err) = (|| -> Result<(), String> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&receipt_stage)
            .map_err(|e| e.to_string())?;
        f.write_all(&receipt_bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        fs::rename(&receipt_stage, &receipt_target).map_err(|e| e.to_string())
    })() {
        let _ = fs::remove_file(&receipt_stage);
        let _ = fs::remove_file(&target_dll);
        if had_existing {
            let _ = move_no_replace_portable(&backup_dll, &target_dll);
        }
        return Err(format!("Could not write Media Engine receipt: {err}"));
    }

    if had_existing {
        let _ = fs::remove_file(&backup_dll);
    }
    Ok(receipt)
}

fn move_no_replace_portable(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        focusview_file_identity::move_file_no_replace(from, to)
    }
    #[cfg(not(windows))]
    {
        if to.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Destination exists",
            ));
        }
        fs::rename(from, to)
    }
}

/// Downloads and verifies a pinned `MediaEngineRelease` via `focusview-model-http`
/// (HTTPS port 443, SSRF-safe, SHA-256 verified before publication) and installs it into `store_dir`.
pub fn install_pinned_release(
    release: MediaEngineRelease,
    store_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Option<f32>, &str),
) -> Result<MediaInstallReceipt, String> {
    install_pinned_release_with_validator(release, store_dir, cancel, &mut on_progress, |dll| {
        let lib = MpvLibrary::load(dll)?;
        let ver = lib.api_version();
        drop(lib);
        Ok(ver)
    })
}

pub fn install_pinned_release_with_validator(
    release: MediaEngineRelease,
    store_dir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Option<f32>, &str),
    validate_abi: impl FnOnce(&Path) -> Result<u32, String>,
) -> Result<MediaInstallReceipt, String> {
    ensure_safe_store_dir(store_dir)?;
    clear_cached_library()?;

    let nonce = STAGE_NONCE.fetch_add(1, Ordering::Relaxed);
    let download_stage = store_dir.join(format!(".dl-stage-{}-{nonce}", std::process::id()));
    fs::create_dir(&download_stage).map_err(|e| e.to_string())?;
    struct CleanupDownload(PathBuf);
    impl Drop for CleanupDownload {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = CleanupDownload(download_stage.clone());

    on_progress(Some(0.0), "Connecting to HTTPS release host…");
    let mut download = if let Some(member_in_zip) = release.zip_member_path {
        let archive = focusview_models::Manifest::new(
            release.archive_name,
            release.archive_bytes,
            release.archive_sha256,
            release.url,
        )?;
        let pin =
            focusview_models::FilePin::new(LIBMPV_DLL_NAME, release.dll_bytes, release.dll_sha256)?;
        let pkg =
            focusview_model_package::Package::new(archive, vec![(member_in_zip.to_owned(), pin)])?;
        focusview_model_http::Download::package(download_stage.clone(), pkg)?
    } else {
        let manifest = focusview_models::Manifest::new(
            LIBMPV_DLL_NAME,
            release.dll_bytes,
            release.dll_sha256,
            release.url,
        )?;
        focusview_model_http::Download::start(download_stage.clone(), vec![manifest])?
    };

    loop {
        if cancel.load(Ordering::Acquire) {
            download.cancel();
            return Err("Media Engine download cancelled.".into());
        }
        if let Some(outcome) = download.poll() {
            outcome?;
            break;
        }
        let p = download.progress();
        let frac = (p.total > 0).then(|| (p.copied as f32 / p.total as f32).clamp(0.0, 1.0));
        on_progress(frac, "Downloading & verifying SHA-256…");
        std::thread::sleep(std::time::Duration::from_millis(25));
    }

    on_progress(Some(1.0), "Validating libmpv ABI v2…");
    let verified_dll = download_stage.join(LIBMPV_DLL_NAME);
    install_local_libmpv_with_validator(&verified_dll, store_dir, cancel, validate_abi).map(
        |mut r| {
            r.origin = format!("release-{}", release.version);
            if let Ok(bytes) = serde_json::to_vec_pretty(&r) {
                let _ = fs::write(store_dir.join(RECEIPT_FILE_NAME), bytes);
            }
            r
        },
    )
}

/// Unloads any cached `libmpv-2.dll` handle and deletes the user-installed DLL + receipt from `store_dir`.
pub fn uninstall_user_libmpv(store_dir: &Path) -> Result<(), String> {
    if !store_dir.is_absolute() {
        return Err("Component store path must be absolute.".into());
    }
    clear_cached_library()?;
    let dll = store_dir.join(LIBMPV_DLL_NAME);
    let receipt = store_dir.join(RECEIPT_FILE_NAME);
    let mut removed_any = false;

    for target in [&dll, &receipt] {
        if let Ok(meta) = fs::symlink_metadata(target) {
            if focusview_file_identity::is_reparse_or_link(target, &meta) {
                return Err("Refusing to remove a symlink/reparse point.".into());
            }
            fs::remove_file(target)
                .map_err(|e| format!("Could not remove {}: {e}", target.display()))?;
            removed_any = true;
        }
    }
    if !removed_any {
        return Err("No user-installed Media Engine DLL was found to remove.".into());
    }
    Ok(())
}

/// Non-blocking UI state manager for Media Engine discovery, installation, and removal.
///
/// Performs zero disk or DLL operations until `refresh_status()`, `start_local_import()`,
/// or `start_release_download()` is explicitly called.
pub struct MediaComponentInstaller {
    cached_status: Option<MediaEngineStatus>,
    cancel: Arc<AtomicBool>,
    shared_stage: Arc<Mutex<(Option<f32>, String)>>,
    worker: Option<JoinHandle<Result<MediaInstallReceipt, String>>>,
}

impl Default for MediaComponentInstaller {
    fn default() -> Self {
        Self {
            cached_status: None,
            cancel: Arc::new(AtomicBool::new(false)),
            shared_stage: Arc::new(Mutex::new((None, String::new()))),
            worker: None,
        }
    }
}

impl MediaComponentInstaller {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lazily inspects discovered `libmpv-2.dll` paths without calling `LoadLibraryExW`.
    pub fn status(&mut self) -> MediaEngineStatus {
        self.poll();
        if self.worker.is_some() {
            let (progress, stage) = self
                .shared_stage
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            return MediaEngineStatus::Installing { progress, stage };
        }
        if let Some(status) = &self.cached_status {
            return status.clone();
        }
        let status = Self::probe_status();
        self.cached_status = Some(status.clone());
        status
    }

    pub fn refresh_status(&mut self) -> MediaEngineStatus {
        self.poll();
        if self.worker.is_none() {
            self.cached_status = Some(Self::probe_status());
        }
        self.status()
    }

    fn probe_status() -> MediaEngineStatus {
        let Some((path, source)) = discover_libmpv() else {
            return MediaEngineStatus::NotInstalled;
        };
        let loaded_ver = CACHED_LIBRARY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .filter(|lib| lib.path() == path)
            .map(|lib| lib.api_version());
        let receipt_ver = (source == MediaEngineSource::UserInstalled)
            .then(|| {
                default_component_store_dir()
                    .ok()
                    .and_then(|dir| read_receipt(&dir))
                    .map(|r| r.api_version)
            })
            .flatten();
        MediaEngineStatus::Installed {
            path,
            source,
            api_version: loaded_ver.or(receipt_ver),
        }
    }

    /// Polls any active background install task. Returns `Some(Ok/Err)` once when a job finishes.
    pub fn poll(&mut self) -> Option<Result<MediaInstallReceipt, String>> {
        if !self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        let handle = self.worker.take()?;
        let outcome = handle
            .join()
            .unwrap_or_else(|_| Err("Media Engine installer worker panicked.".into()));
        match &outcome {
            Ok(_) => {
                self.cached_status = Some(Self::probe_status());
            }
            Err(err) => {
                self.cached_status = Some(MediaEngineStatus::Error(err.clone()));
            }
        }
        Some(outcome)
    }

    pub fn start_local_import(
        &mut self,
        source_path: PathBuf,
        on_wake: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        if self.worker.is_some() {
            return Err("Media Engine installation is already in progress.".into());
        }
        let store_dir = default_component_store_dir()?;
        clear_cached_library()?;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        let stage = Arc::clone(&self.shared_stage);
        *stage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (None, "Validating & installing local libmpv-2.dll…".into());

        self.worker = Some(
            std::thread::Builder::new()
                .name("focusview-media-install".into())
                .spawn(move || {
                    let res = install_local_libmpv(&source_path, &store_dir, &cancel);
                    on_wake();
                    res
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    pub fn start_release_download(
        &mut self,
        on_wake: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        if self.worker.is_some() {
            return Err("Media Engine installation is already in progress.".into());
        }
        let Some(release) = PUBLISHED_RELEASE else {
            let msg = format!(
                "No pinned Media Engine release hash is published yet at {RELEASE_PAGE_URL}. Click 'Locate libmpv-2.dll…' to import a local 64-bit libmpv-2.dll (ABI v2+), or place libmpv-2.dll next to FocusView.exe."
            );
            self.cached_status = Some(MediaEngineStatus::Error(msg.clone()));
            return Err(msg);
        };
        let store_dir = default_component_store_dir()?;
        clear_cached_library()?;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        let stage = Arc::clone(&self.shared_stage);
        *stage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (Some(0.0), "Preparing Media Engine download…".into());

        self.worker = Some(
            std::thread::Builder::new()
                .name("focusview-media-download".into())
                .spawn(move || {
                    let res = install_pinned_release(release, &store_dir, &cancel, |pct, text| {
                        *stage
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            (pct, text.to_owned());
                        on_wake();
                    });
                    on_wake();
                    res
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn uninstall(&mut self) -> Result<(), String> {
        if self.worker.is_some() {
            return Err("Cancel or finish the active Media Engine installation first.".into());
        }
        if let Some((_, source)) = discover_libmpv()
            && source == MediaEngineSource::BundledAppLocal
        {
            return Err(
                "libmpv-2.dll is bundled in the application folder; remove it from the app folder if using the Core edition."
                    .into(),
            );
        }
        let store_dir = default_component_store_dir()?;
        uninstall_user_libmpv(&store_dir)?;
        self.cached_status = Some(Self::probe_status());
        Ok(())
    }
}

impl Drop for MediaComponentInstaller {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_pe_dll_bytes(tag: u8) -> Vec<u8> {
        let mut buf = vec![0u8; 1024];
        buf[0] = b'M';
        buf[1] = b'Z';
        let pe_offset: u32 = 0x80;
        buf[0x3C..0x40].copy_from_slice(&pe_offset.to_le_bytes());
        let p = pe_offset as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");
        let machine: u16 = if cfg!(target_arch = "x86_64") {
            0x8664
        } else if cfg!(target_arch = "aarch64") {
            0xAA64
        } else {
            0x014C
        };
        buf[p + 4..p + 6].copy_from_slice(&machine.to_le_bytes());
        let characteristics: u16 = 0x2002; // IMAGE_FILE_EXECUTABLE_IMAGE | IMAGE_FILE_DLL
        buf[p + 22..p + 24].copy_from_slice(&characteristics.to_le_bytes());
        buf[512] = tag;
        buf
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = STAGE_NONCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "fv-media-comp-{label}-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn discovery_priority_prefers_app_local_then_user_store_then_override() {
        let tmp = TempDir::new("discover");
        let exe_dir = tmp.0.join("app");
        let store_dir = tmp.0.join("store");
        let override_dir = tmp.0.join("override");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(&store_dir).unwrap();
        fs::create_dir_all(&override_dir).unwrap();

        let dll_bytes = synthetic_pe_dll_bytes(1);
        let override_dll = override_dir.join("custom-mpv.dll");
        fs::write(&override_dll, &dll_bytes).unwrap();

        assert_eq!(
            discover_libmpv_in(Some(&exe_dir), Some(&store_dir), None),
            None
        );
        assert_eq!(
            discover_libmpv_in(Some(&exe_dir), Some(&store_dir), Some(&override_dll)),
            Some((override_dll.clone(), MediaEngineSource::DebugOverride))
        );

        let store_dll = store_dir.join(LIBMPV_DLL_NAME);
        fs::write(&store_dll, &dll_bytes).unwrap();
        assert_eq!(
            discover_libmpv_in(Some(&exe_dir), Some(&store_dir), Some(&override_dll)),
            Some((store_dll, MediaEngineSource::UserInstalled))
        );

        let bundled_dll = exe_dir.join(LIBMPV_DLL_NAME);
        fs::write(&bundled_dll, &dll_bytes).unwrap();
        assert_eq!(
            discover_libmpv_in(Some(&exe_dir), Some(&store_dir), Some(&override_dll)),
            Some((bundled_dll, MediaEngineSource::BundledAppLocal))
        );
    }

    #[test]
    fn pe_validation_rejects_non_pe_wrong_arch_and_exe_headers() {
        assert!(validate_pe_dll_bytes(b"not a pe file").is_err());

        let valid = synthetic_pe_dll_bytes(7);
        assert!(validate_pe_dll_bytes(&valid).is_ok());

        let mut exe_only = valid.clone();
        exe_only[0x80 + 22..0x80 + 24].copy_from_slice(&0x0002u16.to_le_bytes());
        assert!(validate_pe_dll_bytes(&exe_only).is_err());

        let mut wrong_arch = valid;
        wrong_arch[0x80 + 4..0x80 + 6].copy_from_slice(&0x9999u16.to_le_bytes());
        assert!(validate_pe_dll_bytes(&wrong_arch).is_err());
    }

    #[test]
    fn local_install_rollback_preserves_existing_dll_and_uninstall_cleans_store() {
        let tmp = TempDir::new("install-rollback");
        let src_dir = tmp.0.join("src");
        let store_dir = tmp.0.join("store");
        fs::create_dir_all(&src_dir).unwrap();

        let good_v1 = src_dir.join("libmpv-2.dll");
        let v1_bytes = synthetic_pe_dll_bytes(0xA1);
        fs::write(&good_v1, &v1_bytes).unwrap();

        let cancel = AtomicBool::new(false);
        let receipt =
            install_local_libmpv_with_validator(&good_v1, &store_dir, &cancel, |_| Ok(2 << 16))
                .expect("valid v1 install");
        assert_eq!(receipt.api_version, 2 << 16);
        assert_eq!(receipt.bytes, v1_bytes.len() as u64);
        assert_eq!(fs::read(store_dir.join(LIBMPV_DLL_NAME)).unwrap(), v1_bytes);
        assert_eq!(read_receipt(&store_dir), Some(receipt));

        // Failed ABI v2 upgrade must leave existing v1 installation completely intact!
        let bad_v2 = src_dir.join("bad-abi-libmpv-2.dll");
        let bad_bytes = synthetic_pe_dll_bytes(0xB2);
        fs::write(&bad_v2, &bad_bytes).unwrap();
        let failed = install_local_libmpv_with_validator(&bad_v2, &store_dir, &cancel, |_| {
            Err("Simulated ABI v1 mismatch".into())
        });
        assert!(failed.is_err());
        assert_eq!(
            fs::read(store_dir.join(LIBMPV_DLL_NAME)).unwrap(),
            v1_bytes,
            "existing DLL must survive failed replacement"
        );

        // Successful upgrade replaces cleanly and cleans staging/backup files.
        let good_v2 = src_dir.join("good-v2-libmpv-2.dll");
        let v2_bytes = synthetic_pe_dll_bytes(0xC3);
        fs::write(&good_v2, &v2_bytes).unwrap();
        let receipt2 = install_local_libmpv_with_validator(&good_v2, &store_dir, &cancel, |_| {
            Ok((2 << 16) | 3)
        })
        .expect("valid v2 upgrade");
        assert_eq!(receipt2.api_version, (2 << 16) | 3);
        assert_eq!(fs::read(store_dir.join(LIBMPV_DLL_NAME)).unwrap(), v2_bytes);

        // Uninstall deletes both DLL and receipt.
        uninstall_user_libmpv(&store_dir).expect("uninstall");
        assert!(!store_dir.join(LIBMPV_DLL_NAME).exists());
        assert!(!store_dir.join(RECEIPT_FILE_NAME).exists());
        assert!(uninstall_user_libmpv(&store_dir).is_err());
    }

    #[test]
    fn release_installer_enforces_https_ssrf_policy_without_network() {
        let tmp = TempDir::new("ssrf");
        let store_dir = tmp.0.join("store");
        let cancel = AtomicBool::new(false);
        let dummy_sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

        for unsafe_url in [
            "http://github.com/cosmic-raz/FocusView/releases/download/v1/libmpv-2.dll",
            "https://localhost/libmpv-2.dll",
            "https://127.0.0.1/libmpv-2.dll",
            "https://github.com:8443/cosmic-raz/FocusView/libmpv-2.dll",
        ] {
            let bad = MediaEngineRelease {
                version: "test",
                url: unsafe_url,
                archive_name: LIBMPV_DLL_NAME,
                archive_bytes: 1024,
                archive_sha256: dummy_sha,
                zip_member_path: None,
                dll_bytes: 1024,
                dll_sha256: dummy_sha,
            };
            let res = install_pinned_release_with_validator(
                bad,
                &store_dir,
                &cancel,
                &mut |_, _| {},
                |_| Ok(2 << 16),
            );
            assert!(res.is_err(), "must reject unsafe URL {unsafe_url}");
        }
    }
}
