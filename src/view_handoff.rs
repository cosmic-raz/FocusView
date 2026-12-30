//! Worker-side full-resolution displayed-view materialization. Composes the
//! existing read-only raster, shared edit renderer and protected copy encoder.
use crate::{
    edit_worker::{EditSource, ExportFormat, ExportOptions},
    model_input::ModelInput,
};
use focusview_external_apps::Handoff;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
pub struct Materialized {
    pub path: PathBuf,
    pub generated: bool,
}
fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Displayed-view preparation cancelled.".into())
    } else {
        Ok(())
    }
}
fn has_edits(input: &ModelInput) -> bool {
    match &input.edits {
        None => false,
        Some(focusview_edit::InputEdits::ViewerOrientation(o)) => !o.is_identity(),
        Some(focusview_edit::InputEdits::Snapshot {
            recipe,
            orientation,
            ..
        }) => !orientation.is_identity() || *recipe != Default::default(),
    }
}
/// Generated files remain available to external applications after this call
/// and after viewer close, like the original temporary/personalization copies.
/// This function never dispatches a native action or changes a source file.
pub fn materialize(
    input: &ModelInput,
    kind: Handoff,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Materialized, String> {
    check(cancel)?;
    if !input.path.is_absolute()
        || input.path.as_os_str().is_empty()
        || input
            .path
            .to_str()
            .is_none_or(|s| s.contains('\0') || s.encode_utf16().take(32768).count() > 32767)
    {
        return Err("The displayed source needs a bounded absolute Windows file path.".into());
    }
    if !fs::metadata(&input.path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("The displayed media is no longer an available file.".into());
    }
    let stopped = || cancel.load(Ordering::Acquire);
    if !has_edits(input) && !kind.personalization() {
        if let Some(expected) = input.edits.as_ref().and_then(|e| e.source_sha256())
            && crate::edit_worker::fingerprint(&input.path, &stopped)? != *expected
        {
            return Err(
                "The captured editor source changed. Reopen it before sharing the displayed view."
                    .into(),
            );
        }
        check(cancel)?;
        return Ok(Materialized {
            path: input.path.clone(),
            generated: false,
        });
    }
    let sha256 = crate::edit_worker::fingerprint(&input.path, &stopped)?;
    if input
        .edits
        .as_ref()
        .and_then(|e| e.source_sha256())
        .is_some_and(|expected| *expected != sha256)
    {
        return Err(
            "The captured editor source changed. Reopen it before sharing the displayed view."
                .into(),
        );
    }
    let identity = focusview_analysis::Identity::capture(&input.path)?;
    let mut raster = focusview_raster::decode_file(&identity, cancel)?;
    focusview_raster::normalize_cmyk(&mut raster, cancel)?;
    if let Some(edits) = &input.edits {
        raster = focusview_raster::apply_edits(raster, edits, cancel)?;
    }
    check(cancel)?;
    if crate::edit_worker::fingerprint(&input.path, &stopped)? != sha256 {
        return Err("The displayed source changed during preparation.".into());
    }
    if !root.is_absolute() {
        return Err("Displayed-view copies require an absolute private output folder.".into());
    }
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let metadata = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || focusview_file_identity::is_reparse_or_link(root, &metadata) {
        return Err("The private output folder is not an ordinary directory.".into());
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = root.join(format!(
        "focusview-{}-{}-{nonce}-{}",
        kind.slug(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let format = if kind.personalization() {
        ExportFormat::Jpeg
    } else {
        ExportFormat::Png
    };
    let path = stage.join(format!("displayed.{}", format.extension()));
    let source = EditSource {
        path: input.path.clone(),
        sha256,
        pixels: raster.pixels,
        orientation: Default::default(),
    };
    let result = crate::edit_worker::save_copy(
        &source,
        &Default::default(),
        &ExportOptions {
            path: path.clone(),
            format,
            quality: 95,
            matte: [255; 3],
            allow_changed_source: false,
        },
        &stopped,
    );
    if let Err(error) = result {
        // The shared encoder owns its unpublished file. Remove only our empty
        // newly created directory; never recursively clean a cache or source.
        let _ = fs::remove_dir(stage);
        return Err(error);
    }
    Ok(Materialized {
        path,
        generated: true,
    })
}

#[cfg(test)]
#[path = "view_handoff_tests.rs"]
mod tests;
