//! Non-blocking media tools: async background file dialogs (`H2`) for external
//! subtitle selection and `libmpv` `screenshot-to-file` frame PNG export.
//!
//! Never calls `rfd::FileDialog` on the UI thread, so video playback and PiP never stall.
use super::*;
use std::{
    sync::mpsc::{self, Receiver},
    thread::JoinHandle,
};

pub(super) const SUBTITLE_EXTENSIONS: &[&str] =
    &["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "mks"];

pub(crate) fn is_dropped_subtitle_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ["srt", "ass", "ssa", "vtt", "sub", "idx"]
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

enum PickerResult {
    Subtitle {
        pane: Pane,
        generation: u64,
        source: PathBuf,
        picked: Option<PathBuf>,
    },
    ExportFrame {
        pane: Pane,
        generation: u64,
        source: PathBuf,
        picked: Option<PathBuf>,
    },
}

#[derive(Default)]
pub(in crate::viewer) struct MediaTools {
    picker: Option<JoinHandle<PickerResult>>,
    export_rx: Option<Receiver<Result<PathBuf, String>>>,
    agent_frame_rx: Option<(Receiver<Result<PathBuf, String>>, Option<String>)>,
    temp_agent_frames: Vec<PathBuf>,
    pub(super) artwork_worker: super::AudioArtworkWorker,
}

impl Drop for MediaTools {
    fn drop(&mut self) {
        for path in self.temp_agent_frames.drain(..) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn agent_frame_cache_dir() -> PathBuf {
    std::env::var_os("FOCUSVIEW_AGENT_CACHE")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("FOCUSVIEW_PROFILE_DIR")
                .map(|p| PathBuf::from(p).join("agent-previews"))
        })
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA").map(|p| {
                PathBuf::from(p)
                    .join("FocusViewRust")
                    .join("agent-previews")
            })
        })
        .unwrap_or_else(std::env::temp_dir)
}

fn sweep_stale_video_frames(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("video-frame-") || !name.ends_with(".png") {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && meta.is_file()
            && !focusview_file_identity::is_reparse_or_link(&path, &meta)
            && meta
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|age| age >= std::time::Duration::from_secs(3600))
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

impl MediaTools {
    pub(super) fn busy(&self) -> bool {
        self.picker.is_some() || self.export_rx.is_some() || self.agent_frame_rx.is_some()
    }

    pub(super) fn exporting(&self) -> bool {
        self.export_rx.is_some()
    }

    pub(super) fn open_subtitle_picker(
        &mut self,
        pane: Pane,
        generation: u64,
        source: PathBuf,
        ctx: &egui::Context,
    ) {
        if self.picker.is_some() {
            return;
        }
        let wake = ctx.clone();
        let owner = crate::viewer::current_owner_hwnd();
        let initial_dir = source.parent().map(Path::to_path_buf);
        if let Ok(handle) = std::thread::Builder::new()
            .name("focusview-subtitle-picker".into())
            .spawn(move || {
                let mut dialog = crate::viewer::native_file_dialog_for(owner)
                    .set_title("Open external subtitles")
                    .add_filter(
                        "Subtitles (SRT, ASS, SSA, VTT, PGS, VobSub)",
                        SUBTITLE_EXTENSIONS,
                    );
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let picked = dialog.pick_file();
                wake.request_repaint();
                PickerResult::Subtitle {
                    pane,
                    generation,
                    source,
                    picked,
                }
            })
        {
            self.picker = Some(handle);
        }
    }

    pub(super) fn open_frame_export_picker(
        &mut self,
        pane: Pane,
        generation: u64,
        source: PathBuf,
        ctx: &egui::Context,
    ) {
        if self.picker.is_some() || self.export_rx.is_some() {
            return;
        }
        let wake = ctx.clone();
        let owner = crate::viewer::current_owner_hwnd();
        let initial_dir = source.parent().map(Path::to_path_buf);
        let default_name = format!(
            "{}_frame.png",
            source.file_stem().unwrap_or_default().to_string_lossy()
        );
        if let Ok(handle) = std::thread::Builder::new()
            .name("focusview-frame-export-picker".into())
            .spawn(move || {
                let mut dialog = crate::viewer::native_file_dialog_for(owner)
                    .set_title("Export video frame as PNG")
                    .add_filter("PNG image", &["png"])
                    .set_file_name(default_name);
                if let Some(dir) = initial_dir {
                    dialog = dialog.set_directory(dir);
                }
                let picked = dialog.save_file();
                wake.request_repaint();
                PickerResult::ExportFrame {
                    pane,
                    generation,
                    source,
                    picked,
                }
            })
        {
            self.picker = Some(handle);
        }
    }
}

impl Viewer {
    pub(in crate::viewer) fn poll_media_tools(&mut self, ctx: &egui::Context) {
        if self
            .media_tools
            .picker
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(handle) = self.media_tools.picker.take()
            && let Ok(outcome) = handle.join()
        {
            match outcome {
                PickerResult::Subtitle {
                    pane,
                    generation,
                    source,
                    picked: Some(sub_path),
                } => {
                    if let Some(session) = self.videos[pane.index()].as_ref()
                        && session.generation == generation
                        && crate::live_folder::same_path(&session.path, &source)
                        && let Some(engine) = &session.engine
                    {
                        let fname = sub_path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        engine.add_external_subtitle(sub_path);
                        self.show_media_osd(format!("Subtitle loaded: {fname}"), ctx);
                    }
                }
                PickerResult::ExportFrame {
                    pane,
                    generation,
                    source,
                    picked: Some(target_path),
                } => {
                    if let Some(session) = self.videos[pane.index()].as_ref()
                        && session.generation == generation
                        && crate::live_folder::same_path(&session.path, &source)
                        && let Some(engine) = &session.engine
                    {
                        let (tx, rx) = mpsc::sync_channel(1);
                        self.media_tools.export_rx = Some(rx);
                        engine.screenshot_to_file(source, target_path, tx);
                        ctx.request_repaint();
                    }
                }
                _ => {}
            }
        }

        if let Some(rx) = &self.media_tools.export_rx {
            match rx.try_recv() {
                Ok(Ok(saved_path)) => {
                    self.media_tools.export_rx = None;
                    self.global_message = format!("Saved video frame: {}", saved_path.display());
                    self.show_media_osd("Snapshot saved", ctx);
                }
                Ok(Err(error)) => {
                    self.media_tools.export_rx = None;
                    self.global_message = format!("Frame export failed: {error}");
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.media_tools.export_rx = None;
                    self.global_message = "Frame export cancelled.".into();
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some((rx, _)) = &self.media_tools.agent_frame_rx {
            match rx.try_recv() {
                Ok(Ok(saved_path)) => {
                    let (_, auto_prompt) = self.media_tools.agent_frame_rx.take().unwrap();
                    while self.media_tools.temp_agent_frames.len() >= 4 {
                        let old = self.media_tools.temp_agent_frames.remove(0);
                        let _ = std::fs::remove_file(old);
                    }
                    self.media_tools.temp_agent_frames.push(saved_path.clone());
                    self.agent.attach_captured_frame(saved_path, auto_prompt);
                    self.show_media_osd("Frame attached to AI", ctx);
                    ctx.request_repaint();
                }
                Ok(Err(error)) => {
                    self.media_tools.agent_frame_rx = None;
                    self.agent.status = format!("Could not capture video frame: {error}");
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.media_tools.agent_frame_rx = None;
                    self.agent.status = "Video frame capture cancelled.".into();
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
            }
        }
    }

    pub(in crate::viewer) fn capture_video_frame_for_agent(
        &mut self,
        ctx: &egui::Context,
        auto_prompt: Option<String>,
    ) {
        if self.media_tools.agent_frame_rx.is_some() {
            return;
        }
        let pane = self.nav.active.index();
        let Some(session) = self.videos[pane].as_ref().filter(|v| !v.audio) else {
            self.agent.status = "Open a video first to capture a frame.".into();
            return;
        };
        let Some(engine) = &session.engine else {
            self.agent.status = "Video engine is not active.".into();
            return;
        };
        let cache_dir = agent_frame_cache_dir();
        let _ = std::fs::create_dir_all(&cache_dir);
        sweep_stale_video_frames(&cache_dir);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let target_path = cache_dir.join(format!("video-frame-{}-{stamp}.png", std::process::id()));
        let (tx, rx) = mpsc::sync_channel(1);
        self.media_tools.agent_frame_rx = Some((rx, auto_prompt));
        self.agent.status = "Capturing current video frame…".into();
        engine.screenshot_to_file(session.path.clone(), target_path, tx);
        ctx.request_repaint();
    }

    /// Routes dropped `.srt`, `.ass`, `.ssa`, `.vtt`, `.sub`, and `.idx` subtitle files
    /// directly into the active video session instead of opening them as images.
    pub(in crate::viewer) fn try_route_dropped_subtitles(
        &mut self,
        ctx: &egui::Context,
        dropped: &[PathBuf],
    ) -> bool {
        if dropped.is_empty() || !dropped.iter().all(|p| is_dropped_subtitle_file(p)) {
            return false;
        }
        let pane = self.nav.active.index();
        let Some(session) = self.videos[pane].as_ref().filter(|v| !v.audio) else {
            return false;
        };
        let last_name = dropped
            .last()
            .and_then(|p| p.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if let Some(engine) = &session.engine {
            for sub in dropped {
                engine.add_external_subtitle(sub.clone());
            }
        }
        self.show_media_osd(format!("Subtitle loaded: {last_name}"), ctx);
        true
    }
}
