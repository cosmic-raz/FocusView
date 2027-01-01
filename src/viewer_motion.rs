//! Viewer-side `focusview-media` (`libmpv-2.dll`) session ownership, zero-copy Win32
//! child-HWND / PiP coordination, live-folder preservation (`C1`), inactive-pane Compare
//! muting, async audio cover-art loading, and minimized SMTC / queue dispatch (`C4`).
use super::*;
use focusview_media::{
    DockedRect, InitialMediaSettings, MediaEngine, MediaKind, MediaStatus, PipAction, VideoHost,
    discover_libmpv,
};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

#[path = "viewer_video_controls.rs"]
mod controls;
#[path = "viewer_media_overlays.rs"]
pub(crate) mod overlays;
#[path = "viewer_media_tools.rs"]
mod tools;
pub(super) use controls::{focused_slider_owns_arrows, mark_slider_owns_arrows};
pub(super) use tools::MediaTools;

struct ArtworkPending {
    pane: usize,
    generation: u64,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
}

pub(crate) struct ArtworkCompleted {
    pub(crate) pane: usize,
    pub(crate) generation: u64,
    pub(crate) art: crate::windows_imaging::shell_thumbnail::ShellThumbnail,
}

#[derive(Default)]
struct ArtworkShared {
    pending: [Option<ArtworkPending>; 2],
    active: Option<Arc<AtomicBool>>,
    completed: [Option<ArtworkCompleted>; 2],
    stopping: bool,
}

/// Reusable 1-thread latest-request-wins audio cover-art worker (avoids spawning
/// detached per-track WinRT threads when scrubbing quickly through an audio folder).
pub(crate) struct AudioArtworkWorker {
    shared: Arc<(Mutex<ArtworkShared>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl AudioArtworkWorker {
    pub(crate) fn submit(
        &mut self,
        pane: usize,
        generation: u64,
        path: PathBuf,
        ctx: egui::Context,
    ) {
        if pane >= 2 {
            return;
        }
        if self.handle.is_none() {
            let pair = Arc::clone(&self.shared);
            if let Ok(h) = std::thread::Builder::new()
                .name("focusview-audio-art".into())
                .spawn(move || run_audio_artwork_loop(pair))
            {
                self.handle = Some(h);
            } else {
                return;
            }
        }
        let (lock, cvar) = &*self.shared;
        let mut s = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.stopping {
            return;
        }
        if let Some(old) = s.pending[pane].take() {
            old.cancel.store(true, Ordering::Release);
        }
        if let Some(active) = &s.active {
            active.store(true, Ordering::Release);
        }
        s.completed[pane] = None;
        s.pending[pane] = Some(ArtworkPending {
            pane,
            generation,
            path,
            cancel: Arc::new(AtomicBool::new(false)),
            ctx,
        });
        drop(s);
        cvar.notify_one();
    }

    pub(crate) fn take(
        &self,
        pane: usize,
        generation: u64,
    ) -> Option<crate::windows_imaging::shell_thumbnail::ShellThumbnail> {
        if pane >= 2 {
            return None;
        }
        let (lock, _) = &*self.shared;
        let mut s = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.completed[pane]
            .as_ref()
            .is_some_and(|c| c.pane == pane && c.generation == generation)
        {
            return s.completed[pane].take().map(|c| c.art);
        }
        None
    }

    pub(crate) fn shutdown(&mut self) {
        let (lock, cvar) = &*self.shared;
        {
            let mut s = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.stopping = true;
            for slot in &mut s.pending {
                if let Some(p) = slot.take() {
                    p.cancel.store(true, Ordering::Release);
                }
            }
            if let Some(active) = &s.active {
                active.store(true, Ordering::Release);
            }
        }
        cvar.notify_all();
        if let Some(handle) = self.handle.take() {
            let deadline = Instant::now() + Duration::from_millis(250);
            while !handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
    }
}

impl Default for AudioArtworkWorker {
    fn default() -> Self {
        Self {
            shared: Arc::new((Mutex::new(ArtworkShared::default()), Condvar::new())),
            handle: None,
        }
    }
}

impl Drop for AudioArtworkWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_audio_artwork_loop(pair: Arc<(Mutex<ArtworkShared>, Condvar)>) {
    let _apartment = crate::windows_imaging::Apartment::enter().ok();
    let (lock, cvar) = &*pair;
    loop {
        let job = {
            let mut s = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while !s.stopping && s.pending[0].is_none() && s.pending[1].is_none() {
                s = cvar
                    .wait(s)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            if s.stopping {
                return;
            }
            let next = s.pending[0].take().or_else(|| s.pending[1].take()).unwrap();
            s.active = Some(Arc::clone(&next.cancel));
            next
        };
        let flag = Arc::clone(&job.cancel);
        let decoded = if _apartment.is_some() {
            crate::windows_imaging::shell_thumbnail::decode_audio_art_in_apartment(
                &job.path,
                256,
                move || flag.load(Ordering::Acquire),
            )
        } else {
            crate::windows_imaging::shell_thumbnail::decode_audio_art(&job.path, 256, move || {
                flag.load(Ordering::Acquire)
            })
        };
        let mut s = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.active = None;
        if s.stopping {
            return;
        }
        if !job.cancel.load(Ordering::Acquire)
            && let Ok(Some(art)) = decoded
        {
            s.completed[job.pane] = Some(ArtworkCompleted {
                pane: job.pane,
                generation: job.generation,
                art,
            });
            drop(s);
            job.ctx.request_repaint();
        }
    }
}

pub(super) struct VideoSession {
    pub(super) path: PathBuf,
    pub(super) audio: bool,
    pub(super) generation: u64,
    pub(super) facts: Option<crate::folder_index::FileFacts>,
    pub(super) file_identity: Option<focusview_file_identity::FileIdentity>,
    pub(super) missing_engine: bool,
    pub(super) artwork: Option<TextureHandle>,
    artwork_attempted: bool,
    /// Must shut down BEFORE `video_host` destroys the Win32 child `HWND`.
    pub(super) engine: Option<MediaEngine>,
    pub(super) video_host: Option<VideoHost>,
    pub(super) error: Option<String>,
    pub(super) last_status: Option<MediaStatus>,
    pub(super) vo_ready_at: Option<Instant>,
    pub(super) auto_advanced_eof: bool,
    #[cfg(test)]
    pub(super) synthetic_status_only: bool,
}

impl Drop for VideoSession {
    fn drop(&mut self) {
        if let Some(mut engine) = self.engine.take() {
            engine.shutdown();
        }
        if let Some(mut host) = self.video_host.take() {
            host.exit_pip();
            drop(host);
        }
    }
}

impl VideoSession {
    pub(super) fn has_error(&self) -> bool {
        self.error.is_some() || self.last_status.as_ref().is_some_and(|s| s.error.is_some())
    }

    pub(super) fn in_pip(&self) -> bool {
        self.video_host.as_ref().is_some_and(VideoHost::is_in_pip)
    }

    /// Preserves an active video/audio session (including PiP and audio queue state)
    /// across ALL live folder refreshes (`attachment_scan`, `full`, sibling edits/exports)
    /// whenever the selected file still exists at `path` with unchanged identity & facts (`C1`).
    pub(super) fn retain_across_live_refresh(
        &mut self,
        path: &Path,
        previous_generation: u64,
        new_generation: u64,
        facts: crate::folder_index::FileFacts,
        explicit_file_change_hint: bool,
    ) -> bool {
        if self.generation != previous_generation
            || !crate::live_folder::same_path(&self.path, path)
        {
            return false;
        }

        // Check file facts when previously captured.
        if let Some(before) = self.facts
            && (before.bytes != facts.bytes
                || (before.modified.is_some()
                    && facts.modified.is_some()
                    && before.modified != facts.modified)
                || (before.created.is_some()
                    && facts.created.is_some()
                    && before.created != facts.created))
        {
            return false;
        }

        // If this session had failed earlier, preserve the error on benign scans so it doesn't
        // loop infinitely, but allow an explicit file-change event on that path to retry!
        if self.has_error() {
            if explicit_file_change_hint {
                return false;
            }
            self.generation = new_generation;
            self.path = path.to_path_buf();
            self.facts = Some(facts);
            return true;
        }

        // Verify OS object identity when the file exists on disk.
        let current_identity = std::fs::symlink_metadata(path)
            .ok()
            .and_then(|meta| focusview_file_identity::capture(path, &meta));

        match (self.file_identity, current_identity) {
            (Some(prev_id), Some(now_id)) => {
                if !prev_id.same_file_object(now_id) {
                    return false;
                }
            }
            (Some(_), None) => {
                return false;
            }
            (None, Some(now_id)) => {
                if explicit_file_change_hint {
                    return false;
                }
                self.file_identity = Some(now_id);
            }
            (None, None) => {
                // Synthetic test path (not backed by a real disk file): reload if explicitly flagged.
                if explicit_file_change_hint {
                    return false;
                }
            }
        }

        self.generation = new_generation;
        self.path = path.to_path_buf();
        self.facts = Some(facts);
        true
    }
}

fn capture_disk_identity(path: &Path) -> Option<focusview_file_identity::FileIdentity> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    focusview_file_identity::capture(path, &meta)
}

impl Viewer {
    pub(super) fn default_media_initial_settings(&self) -> InitialMediaSettings {
        InitialMediaSettings {
            volume_percent: self.media_volume_percent,
            muted: self.media_muted,
            compare_muted: false,
            rate: self.media_rate,
            equalizer: self.media_equalizer,
            normalize_loudness: self.media_normalize_loudness,
            loop_file: self.media_loop_file,
            ..InitialMediaSettings::default()
        }
    }

    pub(super) fn remember_media_defaults(&mut self, status: &MediaStatus) {
        self.media_volume_percent = status.volume_percent;
        self.media_muted = status.muted;
        self.media_rate = status.rate;
        self.media_equalizer = status.equalizer;
        self.media_normalize_loudness = status.normalize_loudness;
        self.media_loop_file = status.loop_file;
    }

    /// True when Fullscreen is active for a video session (outside Editor/Slideshow),
    /// removing top titlebar and docked bottom transport for 100% edge-to-edge cinema.
    pub(super) fn fullscreen_video_cinema(&self) -> bool {
        if !self.fullscreen
            || self.editor.is_some()
            || self.slideshow.active()
            || self.effective_stage_mode() != crate::ai_workspace::StageMode::File
        {
            return false;
        }
        let active = self.nav.active.index();
        self.videos[active].as_ref().is_some_and(|v| !v.audio)
            || (self.nav.compare
                && (self.videos[0].as_ref().is_some_and(|v| !v.audio)
                    || self.videos[1].as_ref().is_some_and(|v| !v.audio)))
    }

    /// True when the active workspace is displaying a Video or Audio session and should
    /// dock the dedicated media transport panel instead of the floating image `bottom_bar`.
    pub(super) fn active_media_docked(&self) -> bool {
        if self.editor.is_some()
            || self.slideshow.active()
            || self.effective_stage_mode() != crate::ai_workspace::StageMode::File
        {
            return false;
        }
        let active = self.nav.active.index();
        self.videos[active].is_some()
            || (self.nav.compare && (self.videos[0].is_some() || self.videos[1].is_some()))
    }

    pub(super) fn suspend_media_for_modal_or_editor(&mut self) {
        self.media_overlays.close_interactive();
        self.media_overlays.osd.clear();
        self.media_overlays
            .fullscreen_hud
            .cursor_guard
            .set_hidden(false);
        for video in self.videos.iter_mut().flatten() {
            if let Some(engine) = &video.engine {
                engine.pause();
            }
            if let Some(host) = &mut video.video_host {
                if host.is_in_pip() {
                    host.exit_pip();
                }
                host.hide_docked();
            }
        }
        self.system_media.clear();
    }

    pub(super) fn primary_video_visible(&self) -> bool {
        !self.nav.compare
            && self.videos[Pane::Primary.index()]
                .as_ref()
                .is_some_and(|v| !v.audio)
    }

    pub(super) fn primary_video_error(&self) -> Option<&str> {
        let video = self.videos[Pane::Primary.index()].as_ref()?;
        video
            .error
            .as_deref()
            .or_else(|| video.last_status.as_ref().and_then(|s| s.error.as_deref()))
    }

    pub(super) fn primary_video_ready(&self, expected_path: &Path) -> bool {
        self.videos[Pane::Primary.index()]
            .as_ref()
            .is_some_and(|v| {
                !v.audio
                    && crate::live_folder::same_path(&v.path, expected_path)
                    && v.last_status
                        .as_ref()
                        .is_some_and(|s| s.opened && s.error.is_none())
            })
    }

    pub(super) fn primary_video_playing_in_slideshow(&self) -> bool {
        self.videos[Pane::Primary.index()]
            .as_ref()
            .is_some_and(|v| {
                !v.audio
                    && v.last_status
                        .as_ref()
                        .is_some_and(|s| s.opened && !s.eof_reached && s.error.is_none())
            })
    }

    pub(super) fn primary_video_eof_in_slideshow(&self) -> bool {
        self.videos[Pane::Primary.index()]
            .as_ref()
            .is_some_and(|v| {
                !v.audio
                    && v.last_status
                        .as_ref()
                        .is_some_and(|s| s.opened && s.eof_reached && s.error.is_none())
            })
    }

    pub(super) fn sync_slideshow_video_pause(&self) {
        if let Some(engine) = self.videos[Pane::Primary.index()]
            .as_ref()
            .filter(|v| !v.audio)
            .and_then(|v| v.engine.as_ref())
        {
            if self.slideshow.paused() {
                engine.pause();
            } else {
                engine.play();
            }
        }
    }

    pub(super) fn guard_media_close(
        &mut self,
        ctx: &egui::Context,
        requested: bool,
    ) -> Option<bool> {
        if !requested {
            return None;
        }
        self.media_overlays.close_interactive();
        self.media_overlays.osd.clear();
        self.media_overlays
            .fullscreen_hud
            .cursor_guard
            .set_hidden(false);
        self.audio_queue = None;
        self.system_media.clear();
        self.media_tools.artwork_worker.shutdown();
        self.videos = [None, None];
        let _ = focusview_media::clear_cached_library();
        self.poll_media_tools(ctx);
        let started = *self.media_close_at.get_or_insert_with(Instant::now);
        self.cancel_animation(Pane::Primary);
        self.cancel_animation(Pane::Compare);
        crate::m5_hdr::begin_shutdown();
        self.display.stop();
        let pending = (crate::m5_hdr::active_threads() > 0
            || crate::m5_display::active_threads() > 0)
            && started.elapsed() < Duration::from_secs(2);
        if pending || self.file_worker.busy || self.media_tools.exporting() {
            ctx.request_repaint_after(Duration::from_millis(20));
            Some(false)
        } else {
            Some(true)
        }
    }

    pub(super) fn uninstall_media_engine_cleanly(&mut self) {
        self.audio_queue = None;
        self.system_media.clear();
        self.media_tools.artwork_worker.shutdown();
        self.videos = [None, None];
        match self.components.uninstall_media_engine() {
            Ok(()) => {
                self.global_message = "Removed user-installed Media Engine (libmpv-2.dll).".into();
                // Re-queue current selection if it was a media file so the inline prompt appears.
                for pane in [Pane::Primary, Pane::Compare] {
                    if (pane == Pane::Primary || self.nav.compare)
                        && let Some(idx) = self.nav.selected[pane.index()]
                        && self
                            .nav
                            .files
                            .get(idx)
                            .is_some_and(|p| crate::m5_formats::playback(p))
                    {
                        self.request(pane, idx);
                    }
                }
            }
            Err(error) => {
                self.global_message = error;
            }
        }
    }

    pub(super) fn activate_waiting_media_sessions(&mut self) {
        for pane in [Pane::Primary, Pane::Compare] {
            if let Some(video) = &mut self.videos[pane.index()]
                && video.missing_engine
            {
                video.missing_engine = false;
                video.error = None;
                self.panes[pane.index()].loading = true;
                self.panes[pane.index()].message.clear();
            }
        }
    }

    pub(super) fn retry_failed_media(&mut self) -> bool {
        let pane = self.nav.active;
        let i = pane.index();
        if self.folder_loading
            || self.close_intent.requested()
            || self.editor.is_some()
            || self.panes[i].loading
        {
            return false;
        }
        let Some(index) = self.nav.selected[i] else {
            return false;
        };
        let Some(video) = self.videos[i].as_ref() else {
            return false;
        };
        if video.generation != self.nav.generations[i]
            || !self
                .nav
                .selected_path(pane)
                .is_some_and(|p| crate::live_folder::same_path(p, &video.path))
            || !(video.has_error() || video.missing_engine)
        {
            return false;
        }
        self.components.refresh_media_status();
        self.request(pane, index);
        self.force_pixels[i] = true;
        true
    }

    pub(super) fn queue_video(&mut self, pane: Pane, generation: u64, path: PathBuf) {
        self.nav.wipe = false;
        let i = pane.index();
        let prev_defaults = self.videos[i]
            .as_ref()
            .and_then(|v| v.last_status.as_ref())
            .map(|s| {
                (
                    s.volume_percent,
                    s.muted,
                    s.rate,
                    s.equalizer,
                    s.normalize_loudness,
                    s.loop_file,
                )
            });
        if let Some((vol, muted, rate, eq, norm, loop_f)) = prev_defaults {
            self.media_volume_percent = vol;
            self.media_muted = muted;
            self.media_rate = rate;
            self.media_equalizer = eq;
            self.media_normalize_loudness = norm;
            self.media_loop_file = loop_f;
        }
        let facts = self.nav.selected[i]
            .filter(|&idx| {
                self.nav
                    .files
                    .get(idx)
                    .is_some_and(|p| crate::live_folder::same_path(p, &path))
            })
            .filter(|&idx| idx < self.browser.len() || !self.nav.files.is_empty())
            .map(|idx| self.browser.file_facts(idx));
        let surface = &mut self.panes[i];
        surface.presented = None;
        surface.provisional = None;
        surface.loading = true;
        surface.message.clear();

        self.videos[i] = Some(VideoSession {
            audio: crate::m5_formats::audio(&path),
            file_identity: capture_disk_identity(&path),
            facts,
            missing_engine: false,
            artwork: None,
            artwork_attempted: false,
            path,
            generation,
            engine: None,
            video_host: None,
            error: None,
            last_status: None,
            vo_ready_at: None,
            auto_advanced_eof: false,
            #[cfg(test)]
            synthetic_status_only: false,
        });
    }

    pub(super) fn poll_videos(&mut self, ctx: &egui::Context, _presenting: bool) {
        let two_videos_in_compare = self.nav.compare
            && self.videos[0].as_ref().is_some_and(|v| !v.audio)
            && self.videos[1].as_ref().is_some_and(|v| !v.audio);

        for pane in [Pane::Primary, Pane::Compare] {
            let i = pane.index();
            let Some(video) = &mut self.videos[i] else {
                continue;
            };
            let current = self.nav.generations[i] == video.generation
                && (self
                    .nav
                    .selected_path(pane)
                    .is_some_and(|p| crate::live_folder::same_path(p, &video.path))
                    || self.opening.as_ref().is_some_and(|o| {
                        o.accepts(self.folder_generation, pane, video.generation, &video.path)
                    }));
            if !current {
                self.videos[i] = None;
                continue;
            }

            if video.missing_engine {
                // Auto-recover if user enabled Media Playback and dropped `libmpv-2.dll` next to exe or finished install.
                if !cfg!(test)
                    && self.preferences.media_playback_enabled
                    && discover_libmpv().is_some()
                {
                    video.missing_engine = false;
                    self.panes[i].loading = true;
                } else {
                    if self.panes[i].loading {
                        self.panes[i].loading = false;
                        self.panes[i].painted_generation = Some(video.generation);
                        if let Some(o) = &mut self.opening {
                            o.record_preview(false);
                        }
                        self.finish_open_if_settled();
                    }
                    continue;
                }
            }

            #[cfg(test)]
            let skip_engine_spawn = video.synthetic_status_only;
            #[cfg(not(test))]
            let skip_engine_spawn = false;

            // Start `libmpv` engine lazily on first poll for this media session.
            if !skip_engine_spawn && video.engine.is_none() && video.error.is_none() {
                if !self.preferences.media_playback_enabled || discover_libmpv().is_none() {
                    video.missing_engine = true;
                    self.panes[i].loading = false;
                    self.panes[i].message.clear();
                    self.panes[i].painted_generation = Some(video.generation);
                    if let Some(o) = &mut self.opening {
                        o.record_preview(false);
                    }
                    self.finish_open_if_settled();
                    // If a slideshow hits a video while libmpv is absent, mark an error note
                    // only for slideshow skip or let slideshow advance cleanly.
                    continue;
                }

                let mut init = if video.audio
                    && pane == Pane::Primary
                    && let Some(q_init) = self
                        .audio_queue
                        .as_ref()
                        .and_then(|q| q.settings_for(video.generation, &video.path))
                {
                    q_init
                } else {
                    InitialMediaSettings {
                        volume_percent: self.media_volume_percent,
                        muted: self.media_muted,
                        compare_muted: two_videos_in_compare && pane != self.nav.active,
                        rate: self.media_rate,
                        equalizer: self.media_equalizer,
                        normalize_loudness: self.media_normalize_loudness,
                        loop_file: self.media_loop_file,
                        panscan_fill: self.video_fill[i],
                        ..InitialMediaSettings::default()
                    }
                };
                init.compare_muted = two_videos_in_compare && pane != self.nav.active;

                let wid = if !video.audio
                    && let Some(main_hwnd) = self.main_hwnd
                {
                    let wake_ctx = ctx.clone();
                    match VideoHost::new(
                        main_hwnd,
                        Some(Box::new(move || wake_ctx.request_repaint())),
                    ) {
                        Ok(mut host) => {
                            if let Some(stage) = self.last_stage
                                && stage.is_positive()
                            {
                                let ppp = ctx.pixels_per_point().max(0.25);
                                let rect = if self.nav.compare && !self.nav.wipe {
                                    Self::split_stage_rect(stage, pane)
                                } else {
                                    stage
                                };
                                host.sync_docked(
                                    DockedRect {
                                        x: (rect.min.x * ppp).round() as i32,
                                        y: (rect.min.y * ppp).round() as i32,
                                        width: (rect.width() * ppp).round().max(1.0) as i32,
                                        height: (rect.height() * ppp).round().max(1.0) as i32,
                                    },
                                    false,
                                );
                            }
                            let wid = host.wid();
                            video.video_host = Some(host);
                            Some(wid)
                        }
                        Err(err) => {
                            tracing::warn!(%err, "Video child HWND unavailable; falling back to headless VO");
                            None
                        }
                    }
                } else {
                    None
                };

                let kind = if video.audio {
                    MediaKind::Audio
                } else {
                    MediaKind::Video
                };
                let repaint_ctx = ctx.clone();
                match MediaEngine::start(video.path.clone(), kind, wid, init, move || {
                    repaint_ctx.request_repaint()
                }) {
                    Ok(engine) => {
                        video.engine = Some(engine);
                    }
                    Err(err) => {
                        video.video_host = None;
                        video.error = Some(err);
                    }
                }
            }

            // Queue non-blocking background cover-art extraction once on the shared 1-thread worker.
            if video.audio && !video.artwork_attempted && video.error.is_none() {
                video.artwork_attempted = true;
                self.media_tools.artwork_worker.submit(
                    i,
                    video.generation,
                    video.path.clone(),
                    ctx.clone(),
                );
            }
            if let Some(art) = self.media_tools.artwork_worker.take(i, video.generation) {
                video.artwork = Some(ctx.load_texture(
                    format!("focusview-audio-art-{i}-{}", video.generation),
                    ColorImage::from_rgba_unmultiplied(
                        [art.width as usize, art.height as usize],
                        &art.rgba,
                    ),
                    TextureOptions::LINEAR,
                ));
            }

            // Drain native PiP window actions (Space, M, Escape, Close [X]).
            if let Some(host) = &mut video.video_host {
                for pip_action in host.drain_pip_actions() {
                    match pip_action {
                        PipAction::TogglePause => {
                            if let Some(engine) = &video.engine {
                                engine.toggle_pause();
                            }
                        }
                        PipAction::ToggleMute => {
                            if let Some(engine) = &video.engine {
                                engine.toggle_mute();
                            }
                        }
                        PipAction::ClosedByUser => {
                            ctx.request_repaint();
                        }
                    }
                }
            }

            // Enforce inactive-pane mute when two videos are open in Compare mode.
            if let Some(engine) = &video.engine {
                let want_compare_mute =
                    !video.audio && two_videos_in_compare && pane != self.nav.active;
                if video
                    .last_status
                    .as_ref()
                    .is_none_or(|s| s.compare_muted != want_compare_mute)
                {
                    engine.set_compare_muted(want_compare_mute);
                }
            }

            let status = video.engine.as_ref().map(MediaEngine::status);
            if let Some(ref s) = status {
                video.last_status = Some(s.clone());
            }
            #[cfg(test)]
            let status = if video.synthetic_status_only {
                video.last_status.clone()
            } else {
                status
            };
            let fatal_error = video
                .error
                .clone()
                .or_else(|| status.as_ref().and_then(|s| s.error.clone()));

            if let Some(err) = fatal_error {
                // CRITICAL: Shut down `libmpv` BEFORE dropping `video_host` so `libmpv`
                // never touches a destroyed Win32 `--wid` child HWND during VO teardown!
                if let Some(mut engine) = video.engine.take() {
                    engine.shutdown();
                }
                if let Some(mut host) = video.video_host.take() {
                    host.exit_pip();
                }
                if self.panes[i].loading {
                    ctx.request_repaint();
                }
                self.panes[i].loading = false;
                let label = if video.audio { "AUDIO" } else { "VIDEO" };
                self.panes[i].message = format!("{label} ERROR: {err} · F5 TO RETRY");
                if let Some(o) = &mut self.opening {
                    o.record_preview(false);
                }
                self.finish_open_if_settled();
                continue;
            }

            if let Some(ref s) = status
                && s.opened
            {
                if pane == self.nav.active {
                    self.media_volume_percent = s.volume_percent;
                    self.media_muted = s.muted;
                    self.media_rate = s.rate;
                    self.media_equalizer = s.equalizer;
                    self.media_normalize_loudness = s.normalize_loudness;
                    self.media_loop_file = s.loop_file;
                }
                if !s.eof_reached {
                    video.auto_advanced_eof = false;
                }
                if self.panes[i].loading {
                    self.panes[i].loading = false;
                    self.panes[i].message.clear();
                    self.panes[i].painted_generation = Some(video.generation);
                    self.panes[i].detail = DetailState::Limited(if video.audio {
                        "AUDIO / LIBMPV".into()
                    } else {
                        "VIDEO / LIBMPV D3D11".into()
                    });
                    if let Some(o) = &mut self.opening {
                        o.record_preview(true);
                    }
                    self.finish_open_if_settled();
                    ctx.request_repaint();
                }
            }
        }

        // Sync Windows SMTC for primary media session.
        self.sync_system_media(ctx);

        // Dispatch SMTC Next/Previous track requests immediately (even while minimized! `C4`).
        let mut advanced = false;
        if let Some(next) = self.system_media.take_track_step() {
            advanced |= self.step_audio_queue(if next {
                super::audio_queue::Action::Next
            } else {
                super::audio_queue::Action::Previous
            });
        }
        // Dispatch EOF track auto-advance immediately (even while minimized! `C4`).
        advanced |= self.poll_audio_queue();
        // Auto-play next video in folder when `media_auto_next_video` preference is enabled.
        advanced |= self.poll_auto_next_video();
        if advanced {
            ctx.request_repaint();
        }
    }

    fn poll_auto_next_video(&mut self) -> bool {
        if !self.preferences.media_auto_next_video
            || self.nav.compare
            || self.slideshow.active()
            || self.editor.is_some()
            || self.close_intent.requested()
            || self.folder_loading
            || self.file_worker.busy
            || self.file_dialog.is_some()
        {
            return false;
        }
        let should_advance = self.videos[0].as_mut().is_some_and(|video| {
            if video.audio || video.auto_advanced_eof {
                return false;
            }
            let eof_ready = video
                .last_status
                .as_ref()
                .is_some_and(|s| s.opened && s.eof_reached && !s.loop_file && s.error.is_none());
            if eof_ready {
                video.auto_advanced_eof = true;
            }
            eof_ready
        });
        if !should_advance {
            return false;
        }
        let Some(current_idx) = self.nav.selected[0] else {
            return false;
        };
        let ordered = self.browser.names.len() == self.nav.files.len();
        let total = if ordered {
            self.browser.len()
        } else {
            self.nav.files.len()
        };
        if total < 2 {
            return false;
        }
        let order: Vec<usize> = (0..total)
            .filter_map(|pos| {
                if ordered {
                    self.browser.index(pos)
                } else {
                    Some(pos)
                }
            })
            .collect();
        let Some(cur_pos) = order.iter().position(|&idx| idx == current_idx) else {
            return false;
        };
        if let Some(&next_idx) = order[(cur_pos + 1)..].iter().find(|&&idx| {
            self.nav
                .files
                .get(idx)
                .is_some_and(|p| crate::m5_formats::video(p))
        }) {
            self.request(Pane::Primary, next_idx);
            return true;
        }
        false
    }

    fn sync_system_media(&mut self, ctx: &egui::Context) {
        let Some(video) = self.videos[Pane::Primary.index()].as_ref() else {
            self.system_media.clear();
            return;
        };
        let (Some(engine), Some(status)) = (&video.engine, &video.last_status) else {
            self.system_media.clear();
            return;
        };
        let enabled = !self.nav.compare
            && !self.slideshow.active()
            && self.editor.is_none()
            && !self.close_intent.requested()
            && !self.folder_loading
            && !self.file_worker.busy
            && self.nav.generations[0] == video.generation
            && self
                .nav
                .selected_path(Pane::Primary)
                .is_some_and(|p| crate::live_folder::same_path(p, &video.path))
            && status.error.is_none();
        let queue = self
            .audio_queue
            .as_ref()
            .filter(|q| video.audio && q.settings_for(video.generation, &video.path).is_some());
        let policy = crate::m5_system_media::SystemPolicy {
            enabled,
            previous: queue.is_some_and(|q| q.can_step(super::audio_queue::Action::Previous)),
            next: queue.is_some_and(|q| q.can_step(super::audio_queue::Action::Next)),
        };
        self.system_media.sync(
            ctx,
            policy,
            &video.path,
            status,
            Some(engine.control_handle()),
        );
    }

    /// Synchronizes Win32 child-HWND geometry.
    ///
    /// Owned OS viewports (`focusview-media-context-menu`, `focusview-media-popover`,
    /// `focusview-media-fullscreen-bar`, `focusview-media-osd`, and non-embedded
    /// `FocusView Settings`) composite above `main_hwnd` without hiding the live video child HWND.
    /// Only in-canvas panels/modals/popups (`in_canvas_more_open`, Editor, Library, modal dialogs)
    /// obscure the video stage.
    pub(super) fn sync_video_airspace(&mut self, ctx: &egui::Context) {
        let obscured =
            self.stage_obscured_by_overlay(ctx) || self.media_overlays.in_canvas_more_open;
        let file_stage = self.effective_stage_mode() == crate::ai_workspace::StageMode::File;
        let ppp = ctx.pixels_per_point().max(0.25);

        for pane in [Pane::Primary, Pane::Compare] {
            let i = pane.index();
            let pane_visible_in_layout = match pane {
                Pane::Primary => true,
                Pane::Compare => self.nav.compare && !self.nav.wipe,
            };
            let pane_rect = self.last_stage.map(|stage| {
                let mut rect = if self.nav.compare && !self.nav.wipe {
                    Self::split_stage_rect(stage, pane)
                } else {
                    stage
                };
                if self.slideshow.active() {
                    // Leave clean bottom airspace for the slideshow floating controls.
                    rect.max.y = (rect.max.y - 72.0).max(rect.min.y + 1.0);
                }
                rect
            });

            let Some(video) = &mut self.videos[i] else {
                continue;
            };
            let Some(host) = &mut video.video_host else {
                continue;
            };

            // Close PiP if user left primary single-video viewing (e.g. entered Editor, Compare, Folder stage, or closed).
            if host.is_in_pip()
                && (pane != Pane::Primary
                    || self.nav.compare
                    || self.editor.is_some()
                    || self.slideshow.active()
                    || !file_stage
                    || self.close_intent.requested()
                    || video.error.is_some())
            {
                host.exit_pip();
            }

            if host.is_in_pip() {
                continue;
            }

            let status = video.last_status.as_ref();
            let vo_configured = !video.audio
                && !video.missing_engine
                && video.error.is_none()
                && status.is_some_and(|s| s.opened && s.vo_configured && s.error.is_none());
            let frame_settled = if vo_configured {
                let since = *video.vo_ready_at.get_or_insert_with(Instant::now);
                let advanced = status.is_some_and(|s| s.position >= Duration::from_millis(45));
                if advanced || since.elapsed() >= Duration::from_millis(85) {
                    true
                } else {
                    ctx.request_repaint_after(Duration::from_millis(20));
                    false
                }
            } else {
                video.vo_ready_at = None;
                false
            };

            if let Some(rect) = pane_rect
                && rect.is_positive()
            {
                let docked = DockedRect {
                    x: (rect.min.x * ppp).round() as i32,
                    y: (rect.min.y * ppp).round() as i32,
                    width: (rect.width() * ppp).round().max(1.0) as i32,
                    height: (rect.height() * ppp).round().max(1.0) as i32,
                };
                let show_now = !obscured && pane_visible_in_layout && frame_settled;
                host.sync_docked(docked, show_now);
            } else {
                host.hide_docked();
            }
        }
    }

    pub(super) fn hide_all_docked_video_hosts(&mut self) {
        let exit_pip = self.editor.is_some() || self.viewer_export_pending();
        for video in self.videos.iter_mut().flatten() {
            if let Some(host) = &mut video.video_host {
                if exit_pip && host.is_in_pip() {
                    host.exit_pip();
                }
                host.hide_docked();
            }
        }
    }

    pub(super) fn stage_obscured_by_overlay(&self, ctx: &egui::Context) -> bool {
        self.close_intent.requested()
            || self.editor.is_some()
            || self.viewer_export_pending()
            || self.effective_stage_mode() != crate::ai_workspace::StageMode::File
            || (self.settings_window.visible && ctx.embed_viewports())
            || self.shortcut_reference.visible
            || self.external.visible()
            || self.associations.visible
            || self.agent.settings_visible
            || self.agent.consent_open()
            || self.background.visible
            || self.upscale.visible
            || self.erase.visible
            || self.models.visible
            || self.semantic.visible
            || self.library.visible
            || self.analysis.visible
            || self.file_dialog.is_some()
            || self.canvas.picker_open()
            || self.library.modal_open()
            || self.library_jobs.modal()
            || self.handoffs.modal()
            || self.media_close_at.is_some()
            || self.metadata_modal()
    }

    pub(super) fn audio_queue_status(&self) -> Option<(u64, &Path, MediaStatus)> {
        let video = self.videos[0].as_ref().filter(|v| v.audio)?;
        let status = video
            .engine
            .as_ref()
            .map(MediaEngine::status)
            .or_else(|| video.last_status.clone())?;
        Some((video.generation, &video.path, status))
    }

    pub(super) fn resume_queue_audio(&self) {
        if let Some(engine) = self.videos[0]
            .as_ref()
            .filter(|v| v.audio)
            .and_then(|v| v.engine.as_ref())
        {
            engine.play();
        }
    }

    pub(super) fn pause_queue_audio(&self) {
        if let Some(engine) = self.videos[0]
            .as_ref()
            .filter(|v| v.audio)
            .and_then(|v| v.engine.as_ref())
        {
            engine.pause();
        }
    }

    /// Media keyboard shortcuts (`Space` Play/Pause, `M` Mute, `Up`/`Down` Volume ±5%,
    /// `Shift+Left`/`Shift+Right` Seek ±5s, `Ctrl+Left`/`Ctrl+Right` Seek ±30s,
    /// plain `Left`/`Right` always navigate previous/next file, `[` / `]` / `Backspace` Speed,
    /// `J` / `K` Audio sync ±50 ms, `G` / `H` Subtitle sync ±50 ms, `L` Cycle A→B loop,
    /// `,` / `.` Frame step, `Shift+S` Snapshot PNG, `Ctrl+B` Bookmark, `Ctrl+T` Jump to time,
    /// `Escape` close open media overlay before exiting fullscreen).
    ///
    /// Gates on `!text_edit_focused()` rather than `egui_wants_keyboard_input()` (`C3`) so
    /// clicking Play, Mute, Seek, Volume, or PiP buttons never disables keyboard shortcuts!
    pub(super) fn video_keys(&mut self, ctx: &egui::Context) {
        if !browser_ui::text_has_focus(ctx)
            && !ctx.text_edit_focused()
            && self.media_overlays.any_interactive_open()
            && ctx.input_mut(|i| consume_exact_key(i, Modifiers::NONE, Key::Escape))
        {
            self.media_overlays.close_interactive();
            return;
        }

        if self.viewer_keyboard_blocked(ctx)
            || self.slideshow.active()
            || browser_ui::text_has_focus(ctx)
            || ctx.text_edit_focused()
        {
            return;
        }
        let active_pane = self.nav.active;
        let p = active_pane.index();
        if self.videos[p].is_none() {
            return;
        }
        let is_audio = self.videos[p].as_ref().is_some_and(|v| v.audio);
        let explorer_focus = self.explorer_has_focus(ctx);
        let slider_focus = focused_slider_owns_arrows(ctx);

        // Play / Pause (`Space`)
        if ctx.input_mut(|i| consume_exact_key(i, Modifiers::NONE, Key::Space)) {
            if let Some(v) = &mut self.videos[p] {
                if let Some(engine) = &v.engine {
                    engine.toggle_pause();
                } else if let Some(s) = &mut v.last_status {
                    s.paused = !s.paused;
                    s.playing = s.opened && !s.paused;
                }
            }
            return;
        }

        // Mute (`M`)
        if ctx.input_mut(|i| consume_exact_key(i, Modifiers::NONE, Key::M)) {
            let next_m = !self.videos[p]
                .as_ref()
                .and_then(|v| v.last_status.as_ref())
                .map_or(self.media_muted, |s| s.muted);
            self.media_muted = next_m;
            if let Some(v) = &mut self.videos[p] {
                if let Some(engine) = &v.engine {
                    engine.set_muted(next_m);
                } else if let Some(s) = &mut v.last_status {
                    s.muted = next_m;
                }
            }
            self.show_media_osd(
                if next_m {
                    "Muted".to_owned()
                } else {
                    format!("Volume {:.0}%", self.media_volume_percent)
                },
                ctx,
            );
            return;
        }

        // Volume ±5% (`Up` / `Down` outside Explorer/slider focus)
        if !explorer_focus && !slider_focus {
            let vol_step = ctx.input_mut(|i| {
                if consume_exact_key(i, Modifiers::NONE, Key::ArrowUp) {
                    Some(5.0)
                } else if consume_exact_key(i, Modifiers::NONE, Key::ArrowDown) {
                    Some(-5.0)
                } else {
                    None
                }
            });
            if let Some(delta) = vol_step {
                let cur = self.videos[p]
                    .as_ref()
                    .and_then(|v| v.last_status.as_ref())
                    .map_or(self.media_volume_percent, |s| s.volume_percent);
                let next_vol =
                    (cur.round() + delta).clamp(0.0, focusview_media::MAX_VOLUME_PERCENT);
                self.media_volume_percent = next_vol;
                if let Some(v) = &mut self.videos[p] {
                    if let Some(engine) = &v.engine {
                        engine.set_volume_percent(next_vol);
                    } else if let Some(s) = &mut v.last_status {
                        s.volume_percent = next_vol;
                    }
                }
                self.show_media_osd(format!("Volume {next_vol:.0}%"), ctx);
                return;
            }
        }

        // Media seek (`Shift+Arrows` ±5s, `Ctrl+Arrows` ±30s) while plain Left/Right always navigate files
        if !explorer_focus && !slider_focus {
            let seek_delta = ctx.input_mut(|i| {
                if consume_exact_key(i, Modifiers::SHIFT, Key::ArrowLeft) {
                    Some(-5.0)
                } else if consume_exact_key(i, Modifiers::SHIFT, Key::ArrowRight) {
                    Some(5.0)
                } else if consume_exact_key(i, Modifiers::CTRL, Key::ArrowLeft) {
                    Some(-30.0)
                } else if consume_exact_key(i, Modifiers::CTRL, Key::ArrowRight) {
                    Some(30.0)
                } else {
                    None
                }
            });
            if let Some(sec) = seek_delta {
                if let Some(v) = &mut self.videos[p] {
                    if let Some(engine) = &v.engine {
                        engine.seek_relative(sec);
                    } else if let Some(s) = &mut v.last_status {
                        let next_s = (s.position.as_secs_f64() + sec).max(0.0);
                        let clamped = match s.duration {
                            Some(d) => next_s.min(d.as_secs_f64()),
                            None => next_s,
                        };
                        s.position = Duration::from_secs_f64(clamped);
                    }
                }
                let sign = if sec >= 0.0 { "+" } else { "−" };
                self.show_media_osd(format!("Seek {sign}{:.0}s", sec.abs()), ctx);
                return;
            }

            let file_step = ctx.input_mut(|i| {
                if consume_exact_key(i, Modifiers::NONE, Key::PageUp)
                    || consume_exact_key(i, Modifiers::ALT, Key::ArrowLeft)
                    || consume_exact_key(i, Modifiers::NONE, Key::P)
                {
                    Some(-1)
                } else if consume_exact_key(i, Modifiers::NONE, Key::PageDown)
                    || consume_exact_key(i, Modifiers::ALT, Key::ArrowRight)
                    || consume_exact_key(i, Modifiers::NONE, Key::N)
                {
                    Some(1)
                } else {
                    None
                }
            });
            if let Some(step) = file_step {
                self.held_navigation.reset();
                self.step_media_file(step);
                return;
            }
        }

        // Frame step (`,` / `.`)
        if ctx.input_mut(|i| consume_exact_key(i, Modifiers::NONE, Key::Comma)) {
            if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                engine.frame_step(false);
            }
            if !is_audio {
                self.show_media_osd("Previous frame", ctx);
            }
            return;
        }
        if ctx.input_mut(|i| consume_exact_key(i, Modifiers::NONE, Key::Period)) {
            if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                engine.frame_step(true);
            }
            if !is_audio {
                self.show_media_osd("Next frame", ctx);
            }
            return;
        }

        // Playback speed (`[` / `]` / `Backspace`)
        let speed_change = ctx.input_mut(|i| {
            if consume_exact_key(i, Modifiers::NONE, Key::OpenBracket) {
                Some(Some(-0.1))
            } else if consume_exact_key(i, Modifiers::NONE, Key::CloseBracket) {
                Some(Some(0.1))
            } else if consume_exact_key(i, Modifiers::NONE, Key::Backspace) {
                Some(None)
            } else {
                None
            }
        });
        if let Some(change) = speed_change {
            let cur = self.videos[p]
                .as_ref()
                .and_then(|v| v.last_status.as_ref())
                .map_or(self.media_rate, |s| s.rate);
            let next_rate = match change {
                Some(delta) => focusview_media::clamp_rate(((cur + delta) * 100.0).round() / 100.0),
                None => 1.0,
            };
            self.media_rate = next_rate;
            if let Some(v) = &mut self.videos[p] {
                if let Some(engine) = &v.engine {
                    engine.set_rate(next_rate);
                } else if let Some(s) = &mut v.last_status {
                    s.rate = next_rate;
                }
            }
            self.show_media_osd(
                format!("Speed {}", overlays::format_rate_badge(next_rate)),
                ctx,
            );
            return;
        }

        // Audio sync ±50 ms (`J` / `K`)
        let audio_sync_step = ctx.input_mut(|i| {
            if consume_exact_key(i, Modifiers::NONE, Key::J) {
                Some(-50)
            } else if consume_exact_key(i, Modifiers::NONE, Key::K) {
                Some(50)
            } else {
                None
            }
        });
        if let Some(step_ms) = audio_sync_step {
            let cur = self.videos[p]
                .as_ref()
                .and_then(|v| v.last_status.as_ref())
                .map_or(0, |s| s.audio_delay_ms);
            let next_ms = focusview_media::clamp_audio_delay_ms(cur + step_ms);
            if let Some(v) = &mut self.videos[p] {
                if let Some(engine) = &v.engine {
                    engine.set_audio_delay_ms(next_ms);
                } else if let Some(s) = &mut v.last_status {
                    s.audio_delay_ms = next_ms;
                }
            }
            let sign = if next_ms > 0 {
                "+"
            } else if next_ms < 0 {
                "−"
            } else {
                ""
            }
            .to_owned();
            self.show_media_osd(format!("Audio sync {sign}{} ms", next_ms.abs()), ctx);
            return;
        }

        // Subtitle sync ±50 ms (`G` / `H`)
        let sub_sync_step = ctx.input_mut(|i| {
            if consume_exact_key(i, Modifiers::NONE, Key::G) {
                Some(-50)
            } else if consume_exact_key(i, Modifiers::NONE, Key::H) {
                Some(50)
            } else {
                None
            }
        });
        if let Some(step_ms) = sub_sync_step {
            let cur = self.videos[p]
                .as_ref()
                .and_then(|v| v.last_status.as_ref())
                .map_or(0, |s| s.sub_delay_ms);
            let next_ms = focusview_media::clamp_sub_delay_ms(cur + step_ms);
            if let Some(v) = &mut self.videos[p] {
                if let Some(engine) = &v.engine {
                    engine.set_sub_delay_ms(next_ms);
                } else if let Some(s) = &mut v.last_status {
                    s.sub_delay_ms = next_ms;
                }
            }
            let sign = if next_ms > 0 {
                "+"
            } else if next_ms < 0 {
                "−"
            } else {
                ""
            };
            self.show_media_osd(format!("Subtitle sync {sign}{} ms", next_ms.abs()), ctx);
            return;
        }

        // Cycle A -> B Loop (`L` when not in 2-pane Compare mode)
        if !self.nav.compare && ctx.input_mut(|i| consume_exact_key(i, Modifiers::NONE, Key::L)) {
            if self.videos[p]
                .as_ref()
                .and_then(|v| v.engine.as_ref())
                .is_some()
            {
                self.cycle_ab_loop(ctx);
            } else if let Some(s) = self.videos[p].as_mut().and_then(|v| v.last_status.as_mut()) {
                let msg = match (s.ab_loop_a, s.ab_loop_b) {
                    (None, _) => {
                        s.ab_loop_a = Some(s.position);
                        format!(
                            "Loop A set ({})",
                            controls::transport_time(s.position.as_secs())
                        )
                    }
                    (Some(a), None) => {
                        s.ab_loop_b = Some(s.position);
                        format!(
                            "A → B Loop ({} → {})",
                            controls::transport_time(a.as_secs()),
                            controls::transport_time(s.position.as_secs())
                        )
                    }
                    (Some(_), Some(_)) => {
                        s.ab_loop_a = None;
                        s.ab_loop_b = None;
                        "A → B Loop cleared".to_owned()
                    }
                };
                self.show_media_osd(msg, ctx);
            }
            return;
        }

        // Take snapshot PNG (`Shift+S`)
        if !is_audio && ctx.input_mut(|i| consume_exact_key(i, Modifiers::SHIFT, Key::S)) {
            if let Some(video) = &self.videos[p]
                && !self.media_tools.busy()
            {
                self.media_tools.open_frame_export_picker(
                    active_pane,
                    video.generation,
                    video.path.clone(),
                    ctx,
                );
            }
            return;
        }

        // Add Bookmark (`Ctrl+B`)
        if ctx.input_mut(|i| consume_exact_key(i, Modifiers::CTRL, Key::B)) {
            self.add_current_media_bookmark(ctx);
            return;
        }

        // Jump to Time (`Ctrl+T`)
        if ctx.input_mut(|i| consume_exact_key(i, Modifiers::CTRL, Key::T)) {
            if let Some(pos) = self.videos[p]
                .as_ref()
                .and_then(|v| v.last_status.as_ref())
                .map(|s| s.position)
            {
                self.media_overlays.popover.jump_input = controls::transport_time(pos.as_secs());
            }
            self.media_overlays
                .toggle_popover(overlays::MediaPopoverKind::JumpToTime, None);
        }
    }
}

fn consume_exact_key(input: &mut egui::InputState, expected: Modifiers, wanted: Key) -> bool {
    let mut matched = false;
    input.events.retain(|event| {
        if let egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
            && *key == wanted
            && modifiers.matches_exact(expected)
        {
            matched = true;
            false
        } else {
            true
        }
    });
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_video_survives_benign_attachment_and_f5_retries() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx);
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir();
        let source = root.join("focusview-c1-synthetic-failure.mov");
        let facts = crate::folder_index::FileFacts {
            bytes: 1234,
            modified: Some(std::time::SystemTime::UNIX_EPOCH),
            created: Some(std::time::SystemTime::UNIX_EPOCH),
        };
        viewer.nav.replace_folder(vec![source.clone()], Some(0));
        viewer
            .browser
            .commit(root.clone(), vec![], std::slice::from_ref(&source));
        viewer.browser.set_facts(vec![facts]);
        viewer.request(Pane::Primary, 0);
        viewer.videos[0].as_mut().unwrap().error = Some("Corrupt container".into());
        viewer.panes[0].loading = false;
        viewer.panes[0].message = "VIDEO ERROR: Corrupt container".into();

        let mut changes = crate::live_folder::ChangeSet::full(root.clone());
        changes.full = false;
        changes.attachment_scan = true;
        let snapshot = |generation, facts| crate::folder_index::FolderResult {
            generation,
            result: Ok(crate::folder_index::FolderSnapshot {
                directory: root.clone(),
                directories: vec![],
                files: vec![source.clone()],
                facts: vec![facts],
                drive_space: None,
                selected: Some(0),
                explicit_file: false,
            }),
        };
        viewer.live_refresh = Some(super::super::file_ui::Refresh {
            generation: 2,
            changes: changes.clone(),
        });
        assert!(viewer.accept_live_result(snapshot(2, facts)));
        let session = viewer.videos[0].as_ref().unwrap();
        assert_eq!(session.generation, viewer.nav.generations[0]);
        assert_eq!(session.error.as_deref(), Some("Corrupt container"));
        assert!(!viewer.panes[0].loading);
        assert!(viewer.retry_failed_media());
        assert!(viewer.panes[0].loading);
        assert!(viewer.force_pixels[0]);
        assert!(viewer.videos[0].as_ref().unwrap().error.is_none());

        // Real modification hint on a failed file triggers fresh reload.
        viewer.videos[0].as_mut().unwrap().error = Some("Again".into());
        viewer.panes[0].loading = false;
        viewer.panes[0].message = "VIDEO ERROR: Again".into();
        changes.changed.insert(source.clone());
        viewer.live_refresh = Some(super::super::file_ui::Refresh {
            generation: 3,
            changes,
        });
        assert!(viewer.accept_live_result(snapshot(3, facts)));
        assert!(viewer.panes[0].loading);
        assert!(viewer.videos[0].as_ref().unwrap().error.is_none());
    }

    #[test]
    fn live_folder_full_and_sibling_refreshes_preserve_active_video_and_audio_queue() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx);
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-c1-live-preserve");
        let tracks = vec![root.join("01.ogg"), root.join("02.opus")];
        let facts = crate::folder_index::FileFacts {
            bytes: 1234,
            modified: Some(std::time::SystemTime::UNIX_EPOCH),
            created: Some(std::time::SystemTime::UNIX_EPOCH),
        };
        viewer.nav.replace_folder(tracks.clone(), Some(0));
        viewer.browser.commit(root.clone(), vec![], &tracks);
        viewer.browser.set_facts(vec![facts; 2]);
        viewer.request(Pane::Primary, 0);
        viewer
            .preferences
            .audio_sessions
            .save(crate::audio_sessions::Session {
                version: 1,
                folder: root.clone(),
                tracks: tracks.clone(),
                current: tracks[1].clone(),
                position_ms: 3000,
                volume: 0.4,
                muted: true,
                rate: 1.0,
                repeat: crate::audio_sessions::Repeat::All,
                equalizer: [0; 10],
            })
            .unwrap();
        viewer.audio_queue_action(super::super::audio_queue::Action::ResumeSession);
        let gen1 = viewer.nav.generations[0];

        // 1. FULL folder refresh (e.g. F5 refresh or watcher rescan) where active track facts are unchanged
        // MUST NOT kill the active session or wipe the audio queue (`C1`)!
        let full_changes = crate::live_folder::ChangeSet::full(root.clone());
        let snapshot =
            |generation, files: Vec<PathBuf>, facts_vec| crate::folder_index::FolderResult {
                generation,
                result: Ok(crate::folder_index::FolderSnapshot {
                    directory: root.clone(),
                    directories: vec![],
                    files,
                    facts: facts_vec,
                    drive_space: None,
                    selected: Some(1),
                    explicit_file: false,
                }),
            };
        viewer.live_refresh = Some(super::super::file_ui::Refresh {
            generation: 2,
            changes: full_changes,
        });
        assert!(viewer.accept_live_result(snapshot(2, tracks.clone(), vec![facts; 2])));
        let gen2 = viewer.nav.generations[0];
        assert_ne!(gen1, gen2);
        assert_eq!(viewer.videos[0].as_ref().unwrap().generation, gen2);
        let queue = viewer
            .audio_queue
            .as_ref()
            .expect("queue preserved across full refresh");
        assert_eq!(queue.position(), (2, 2));
        let settings = queue.settings_for(gen2, &tracks[1]).unwrap();
        assert_eq!(settings.resume_position, Duration::from_secs(3));
        assert!(settings.muted);
        assert_eq!(settings.volume_percent, 40.0);

        // 2. Sibling file exported into the same folder (e.g. screenshot PNG) MUST preserve session & queue!
        let mut sibling_changes = crate::live_folder::ChangeSet::full(root.clone());
        sibling_changes.full = false;
        let frame_png = root.join("exported_frame.png");
        sibling_changes.changed.insert(frame_png.clone());
        viewer.live_refresh = Some(super::super::file_ui::Refresh {
            generation: 3,
            changes: sibling_changes,
        });
        let files_with_png = vec![tracks[0].clone(), tracks[1].clone(), frame_png];
        assert!(viewer.accept_live_result(snapshot(3, files_with_png, vec![facts; 3])));
        let gen3 = viewer.nav.generations[0];
        assert_eq!(viewer.videos[0].as_ref().unwrap().generation, gen3);
        assert!(
            viewer.audio_queue.is_some(),
            "queue preserved when sibling file added"
        );

        // 3. Explicit modification of the active synthetic track reloads and stops the queue.
        let mut self_changed = crate::live_folder::ChangeSet::full(root.clone());
        self_changed.full = false;
        self_changed.changed.insert(tracks[1].clone());
        viewer.live_refresh = Some(super::super::file_ui::Refresh {
            generation: 4,
            changes: self_changed,
        });
        assert!(viewer.accept_live_result(snapshot(4, tracks, vec![facts; 2])));
        assert!(viewer.audio_queue.is_none());
    }

    #[test]
    fn focused_slider_owns_arrows_without_file_navigation_and_text_focus_gates_media_keys() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-c3-slider-focus");
        let files = vec![
            root.join("01.png"),
            root.join("02.png"),
            root.join("03.png"),
        ];
        viewer.nav.replace_folder(files.clone(), Some(1));
        viewer.browser.commit(root, vec![], &files);

        // Frame 1: Render a tagged media slider and give it focus.
        let mut slider_val = 50.0_f64;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let s = ui.add(egui::Slider::new(&mut slider_val, 0.0..=150.0));
            s.request_focus();
            mark_slider_owns_arrows(&s);
        });
        out.textures_delta.clear();
        assert!(focused_slider_owns_arrows(&ctx));

        // Frame 2: Press ArrowRight while the slider owns focus.
        // `viewer.input(&ctx)` runs BEFORE widget UI just like `Viewer::ui`, and MUST NOT
        // navigate to file index 2; instead the slider itself must receive ArrowRight!
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::Key {
                        key: Key::ArrowRight,
                        physical_key: Some(Key::ArrowRight),
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    },
                    egui::Event::Key {
                        key: Key::ArrowRight,
                        physical_key: Some(Key::ArrowRight),
                        pressed: false,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                let s = ui.add(egui::Slider::new(&mut slider_val, 0.0..=150.0));
                mark_slider_owns_arrows(&s);
            },
        );
        out.textures_delta.clear();
        assert_eq!(
            viewer.nav.selected[0],
            Some(1),
            "Focused slider must prevent ArrowRight file navigation (C3)"
        );
        assert!(
            slider_val > 50.0,
            "Focused slider must consume ArrowRight to adjust its own value"
        );

        // Frame 3: Focusing a regular button sets `egui_wants_keyboard_input() == true`
        // while `text_edit_focused() == false`, so `video_keys` is NOT blocked by button focus!
        let mut out = ctx.run_ui(Default::default(), |ui| {
            ui.button("Play video").request_focus();
        });
        out.textures_delta.clear();
        assert!(ctx.egui_wants_keyboard_input());
        assert!(!ctx.text_edit_focused());
        assert!(!focused_slider_owns_arrows(&ctx));
    }

    #[test]
    fn minimized_viewer_logic_auto_advances_audio_queue_at_eof() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-c4-minimized-eof");
        let tracks = vec![root.join("01.flac"), root.join("02.flac")];
        viewer.nav.replace_folder(tracks.clone(), Some(0));
        viewer.browser.commit(root, vec![], &tracks);
        viewer.request(Pane::Primary, 0);
        viewer.audio_queue_action(super::super::audio_queue::Action::Start);
        assert_eq!(viewer.audio_queue.as_ref().unwrap().position(), (1, 2));

        // Simulate track 1 reaching EOF while the window is minimized (`visible = Some(false)`),
        // without installing/loading `libmpv-2.dll` (`missing_engine = true` skips lazy load).
        {
            let session = viewer.videos[0].as_mut().unwrap();
            session.missing_engine = true;
            session.last_status = Some(MediaStatus {
                kind: MediaKind::Audio,
                opened: true,
                eof_reached: true,
                duration: Some(Duration::from_secs(180)),
                position: Duration::from_secs(180),
                ..Default::default()
            });
        }
        viewer.panes[0].loading = false;

        let mut frame = eframe::Frame::_new_kittest();
        let viewport = egui::ViewportInfo {
            minimized: Some(true),
            ..Default::default()
        };
        let mut viewports = egui::ViewportIdMap::default();
        viewports.insert(egui::ViewportId::ROOT, viewport);
        let mut out = ctx.run_ui(
            egui::RawInput {
                viewports,
                ..Default::default()
            },
            |ui| {
                eframe::App::logic(&mut viewer, ui.ctx(), &mut frame);
            },
        );
        out.textures_delta.clear();

        assert_eq!(
            viewer.nav.selected[0],
            Some(1),
            "Viewer::logic must advance audio queue at EOF even when minimized (C4)"
        );
        assert_eq!(viewer.audio_queue.as_ref().unwrap().position(), (2, 2));
    }

    #[test]
    fn active_video_docks_transport_outside_stage_and_renders_media_info_without_histogram() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-c2-docked-transport");
        let clip = root.join("sample.mkv");
        viewer.nav.replace_folder(vec![clip.clone()], Some(0));
        viewer
            .browser
            .commit(root, vec![], std::slice::from_ref(&clip));
        viewer.info = true;
        viewer.request(Pane::Primary, 0);

        {
            let session = viewer.videos[0].as_mut().unwrap();
            session.missing_engine = true;
        }
        viewer.panes[0].loading = false;
        assert!(viewer.active_media_docked());

        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 640.0));
        let mut frame = eframe::Frame::_new_kittest();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    crate::ui_chrome::reveal_toolbar(ui.ctx());
                    eframe::App::ui(&mut viewer, ui, &mut frame);
                },
            );
            out.textures_delta.clear();
            for clipped in &out.shapes {
                if let egui::Shape::Text(text) = &clipped.shape {
                    texts.push(text.galley.text().to_owned());
                }
            }
            if let Some(tree) = out.platform_output.accesskit_update {
                for (_, node) in tree.nodes {
                    if let Some(label) = node.label() {
                        texts.push(label.to_owned());
                    }
                    if let Some(val) = node.value() {
                        texts.push(val.to_owned());
                    }
                }
            }
        }

        let stage = viewer.last_stage.expect("stage allocated");
        assert!(
            stage.bottom() < screen.bottom() - 20.0,
            "Docked media transport panel must sit below and outside the video stage rect (C2): stage={stage:?} screen={screen:?}"
        );
        assert!(
            texts.iter().any(|l| l.contains("VIDEO INFO")),
            "Info panel must display VIDEO INFO for video files: {texts:?}"
        );
        assert!(
            texts.iter().any(|l| l.contains("Install Media Engine")),
            "Missing libmpv-2.dll must show inline Install Media Engine action: {texts:?}"
        );
        assert!(
            !texts.iter().any(|l| l.contains("IMAGE INFO"))
                && !texts.iter().any(|l| l.contains("RGB HISTOGRAM")),
            "Info panel must not display IMAGE INFO or RGB HISTOGRAM for video/audio files"
        );
    }

    fn install_synthetic_media_status(viewer: &mut Viewer, pane: Pane, status: MediaStatus) {
        let i = pane.index();
        let session = viewer.videos[i].as_mut().expect("active media session");
        session.missing_engine = false;
        session.synthetic_status_only = true;
        session.artwork_attempted = true;
        session.last_status = Some(status);
        viewer.panes[i].loading = false;
    }

    fn key_event(key: Key, pressed: bool, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        }
    }

    fn run_viewer_keys(viewer: &mut Viewer, ctx: &egui::Context, events: Vec<egui::Event>) {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                viewer.video_keys(ui.ctx());
                viewer.input(ui.ctx());
            },
        );
        out.textures_delta.clear();
    }

    #[test]
    fn arrow_keys_navigate_files_consistently_and_modifier_arrows_seek_media() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());

        let root = std::env::temp_dir().join("focusview-wave3c-smart-arrows");
        let clips = vec![
            root.join("01.mp4"),
            root.join("02.mp4"),
            root.join("03.mp4"),
        ];
        viewer.nav.replace_folder(clips.clone(), Some(1));
        viewer.browser.commit(root, vec![], &clips);
        viewer.request(Pane::Primary, 1);

        let base_status = || MediaStatus {
            kind: MediaKind::Video,
            opened: true,
            playing: true,
            seekable: true,
            duration: Some(Duration::from_secs(300)),
            position: Duration::from_secs(60),
            ..Default::default()
        };
        install_synthetic_media_status(&mut viewer, Pane::Primary, base_status());

        let tap = |k, m| vec![key_event(k, true, m), key_event(k, false, m)];

        // 1. Shift+Arrows seek ±5s and Ctrl+Arrows seek ±30s without changing file:
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowRight, Modifiers::SHIFT));
        assert_eq!(viewer.nav.selected[0], Some(1));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .position,
            Duration::from_secs(65)
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowLeft, Modifiers::SHIFT));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .position,
            Duration::from_secs(60)
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowRight, Modifiers::CTRL));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .position,
            Duration::from_secs(90)
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowLeft, Modifiers::CTRL));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .position,
            Duration::from_secs(60)
        );

        // 2. Plain Left/Right always navigate between files cleanly:
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowRight, Modifiers::NONE));
        assert_eq!(viewer.nav.selected[0], Some(2));
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowLeft, Modifiers::NONE));
        assert_eq!(viewer.nav.selected[0], Some(1));

        // 3. PageDown / PageUp, N / P, Alt+ArrowLeft / Alt+ArrowRight also step files:
        run_viewer_keys(&mut viewer, &ctx, tap(Key::PageDown, Modifiers::NONE));
        assert_eq!(viewer.nav.selected[0], Some(2));
        run_viewer_keys(&mut viewer, &ctx, tap(Key::PageUp, Modifiers::NONE));
        assert_eq!(viewer.nav.selected[0], Some(1));
        run_viewer_keys(&mut viewer, &ctx, tap(Key::N, Modifiers::NONE));
        assert_eq!(viewer.nav.selected[0], Some(2));
        run_viewer_keys(&mut viewer, &ctx, tap(Key::P, Modifiers::NONE));
        assert_eq!(viewer.nav.selected[0], Some(1));
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowLeft, Modifiers::ALT));
        assert_eq!(viewer.nav.selected[0], Some(0));
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowRight, Modifiers::ALT));
        assert_eq!(viewer.nav.selected[0], Some(1));
    }

    #[test]
    fn media_shortcuts_drive_speed_sync_ab_loop_volume_bookmarks_jump_and_escape_priority() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-wave3c-shortcuts");
        let clip = root.join("concert.mkv");
        viewer.nav.replace_folder(vec![clip.clone()], Some(0));
        viewer
            .browser
            .commit(root, vec![], std::slice::from_ref(&clip));
        viewer.request(Pane::Primary, 0);
        install_synthetic_media_status(
            &mut viewer,
            Pane::Primary,
            MediaStatus {
                kind: MediaKind::Video,
                opened: true,
                playing: true,
                seekable: true,
                duration: Some(Duration::from_secs(240)),
                position: Duration::from_secs(42),
                volume_percent: 100.0,
                rate: 1.0,
                ..Default::default()
            },
        );

        let tap = |k, m| vec![key_event(k, true, m), key_event(k, false, m)];

        // Speed: `]` -> 1.1x, `[` -> 1.0x, `]` + `]` -> 1.2x, `Backspace` -> 1.0x
        run_viewer_keys(&mut viewer, &ctx, tap(Key::CloseBracket, Modifiers::NONE));
        assert!((viewer.media_rate - 1.1).abs() < 1e-6);
        run_viewer_keys(&mut viewer, &ctx, tap(Key::CloseBracket, Modifiers::NONE));
        assert!((viewer.media_rate - 1.2).abs() < 1e-6);
        run_viewer_keys(&mut viewer, &ctx, tap(Key::OpenBracket, Modifiers::NONE));
        assert!((viewer.media_rate - 1.1).abs() < 1e-6);
        run_viewer_keys(&mut viewer, &ctx, tap(Key::Backspace, Modifiers::NONE));
        assert!((viewer.media_rate - 1.0).abs() < 1e-6);

        // Audio sync (`K` +50ms, `J` -50ms) and Subtitle sync (`G` -50ms, `H` +50ms)
        run_viewer_keys(&mut viewer, &ctx, tap(Key::K, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .audio_delay_ms,
            50
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::J, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .audio_delay_ms,
            0
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::G, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .sub_delay_ms,
            -50
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::H, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .sub_delay_ms,
            0
        );

        // Volume (`ArrowUp` +5%, `ArrowDown` -5%) and Mute (`M`)
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowUp, Modifiers::NONE));
        assert_eq!(viewer.media_volume_percent, 105.0);
        run_viewer_keys(&mut viewer, &ctx, tap(Key::ArrowDown, Modifiers::NONE));
        assert_eq!(viewer.media_volume_percent, 100.0);
        run_viewer_keys(&mut viewer, &ctx, tap(Key::M, Modifiers::NONE));
        assert!(viewer.media_muted);

        // Cycle A -> B Loop (`L`: Set A -> Set B -> Clear)
        run_viewer_keys(&mut viewer, &ctx, tap(Key::L, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .ab_loop_a,
            Some(Duration::from_secs(42))
        );
        viewer.videos[0]
            .as_mut()
            .unwrap()
            .last_status
            .as_mut()
            .unwrap()
            .position = Duration::from_secs(75);
        run_viewer_keys(&mut viewer, &ctx, tap(Key::L, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .ab_loop_b,
            Some(Duration::from_secs(75))
        );
        run_viewer_keys(&mut viewer, &ctx, tap(Key::L, Modifiers::NONE));
        assert_eq!(
            viewer.videos[0]
                .as_ref()
                .unwrap()
                .last_status
                .as_ref()
                .unwrap()
                .ab_loop_a,
            None
        );

        // Bookmark (`Ctrl+B`) persists in `viewer.preferences`
        run_viewer_keys(&mut viewer, &ctx, tap(Key::B, Modifiers::CTRL));
        let saved_bms = viewer.preferences.bookmarks_for(&clip);
        assert_eq!(saved_bms.len(), 1);
        assert_eq!(saved_bms[0].position_ms, 75_000);

        // Jump to Time (`Ctrl+T`) + `Escape` priority while in Fullscreen
        viewer.fullscreen = true;
        run_viewer_keys(&mut viewer, &ctx, tap(Key::T, Modifiers::CTRL));
        assert_eq!(
            viewer.media_overlays.popover.kind,
            Some(overlays::MediaPopoverKind::JumpToTime)
        );
        assert_eq!(viewer.media_overlays.popover.jump_input, "01:15");

        // First Escape closes the popover WITHOUT exiting fullscreen!
        run_viewer_keys(&mut viewer, &ctx, tap(Key::Escape, Modifiers::NONE));
        assert!(viewer.media_overlays.popover.kind.is_none());
        assert!(
            viewer.fullscreen,
            "First Escape must close open media popover before exiting fullscreen"
        );

        // Second Escape exits fullscreen!
        run_viewer_keys(&mut viewer, &ctx, tap(Key::Escape, Modifiers::NONE));
        assert!(!viewer.fullscreen);
    }

    #[test]
    fn owned_overlays_and_external_settings_preserve_video_airspace_and_fullscreen_cinema_is_edge_to_edge()
     {
        let registered = crate::viewer::windows_owned_viewport_ids();
        for id in overlays::owned_viewport_ids() {
            assert!(
                registered.contains(&id),
                "Media overlay viewport {id:?} must be registered as a Win32 owned viewport"
            );
        }

        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-wave3c-cinema");
        let clip = root.join("cinema.mp4");
        viewer.nav.replace_folder(vec![clip.clone()], Some(0));
        viewer
            .browser
            .commit(root, vec![], std::slice::from_ref(&clip));
        viewer.request(Pane::Primary, 0);
        install_synthetic_media_status(
            &mut viewer,
            Pane::Primary,
            MediaStatus {
                kind: MediaKind::Video,
                opened: true,
                playing: true,
                duration: Some(Duration::from_secs(120)),
                ..Default::default()
            },
        );

        // Opening owned OS overlays and separate OS Settings viewport MUST NOT obscure video airspace!
        viewer.open_media_context_menu(&ctx, Pane::Primary, clip.clone(), pos2(400.0, 300.0));
        assert!(viewer.media_overlays.context_menu.open);
        viewer.media_overlays.toggle_popover(
            overlays::MediaPopoverKind::EffectsAndSync {
                tab: overlays::EffectsTab::Video,
            },
            None,
        );
        viewer.show_media_osd("Volume 110%", &ctx);
        viewer.settings_window.visible = true;
        assert!(
            !viewer.stage_obscured_by_overlay(&ctx) && !viewer.media_overlays.in_canvas_more_open,
            "Owned OS media viewports and non-embedded Settings must never hide/blank the live video HWND"
        );

        // In-canvas modal DOES obscure video airspace so egui dialogs remain readable:
        viewer.shortcut_reference.visible = true;
        assert!(viewer.stage_obscured_by_overlay(&ctx));
        viewer.shortcut_reference.visible = false;
        viewer.settings_window.visible = false;
        viewer.media_overlays.close_interactive();

        // Windowed video allocates compact ~64 px 2-tier bottom transport bar:
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
        let mut frame = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                eframe::App::ui(&mut viewer, ui, &mut frame);
            },
        );
        out.textures_delta.clear();
        let windowed_stage = viewer.last_stage.expect("windowed stage");
        let transport_h = screen.bottom() - windowed_stage.bottom();
        assert!(
            (48.0..=92.0).contains(&transport_h),
            "2-tier windowed transport bar should be sleek (~86 px), got {transport_h} px"
        );

        // Fullscreen video cinema hides BOTH top title bar AND docked bottom transport bar -> 100% edge-to-edge!
        viewer.fullscreen = true;
        assert!(viewer.fullscreen_video_cinema());
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                eframe::App::ui(&mut viewer, ui, &mut frame);
            },
        );
        out.textures_delta.clear();
        assert_eq!(
            viewer.last_stage,
            Some(screen),
            "Fullscreen video cinema must fill 100% edge-to-edge of screen_rect"
        );
    }

    #[test]
    fn dropped_subtitle_files_route_to_active_video_with_osd_and_auto_next_video_advances_at_eof() {
        #[derive(Debug)]
        struct TestDrop(PathBuf);
        impl egui::DroppedFile for TestDrop {
            fn path(&self) -> &Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                Ok(Vec::new())
            }
        }

        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-wave3c-subdrop-autonext");
        let files = vec![
            root.join("01.mp4"),
            root.join("02.png"),
            root.join("03.mkv"),
        ];
        viewer.nav.replace_folder(files.clone(), Some(0));
        viewer.browser.commit(root.clone(), vec![], &files);
        viewer.request(Pane::Primary, 0);
        install_synthetic_media_status(
            &mut viewer,
            Pane::Primary,
            MediaStatus {
                kind: MediaKind::Video,
                opened: true,
                playing: true,
                duration: Some(Duration::from_secs(90)),
                ..Default::default()
            },
        );

        for ext in ["srt", "ass", "ssa", "vtt", "sub", "idx"] {
            assert!(tools::is_dropped_subtitle_file(
                &root.join(format!("track.{ext}"))
            ));
        }
        assert!(!tools::is_dropped_subtitle_file(&root.join("photo.png")));

        // Dropping an `.srt` file while a video is open routes to external subtitle loading + OSD
        // instead of navigating away from `01.mp4`!
        let sub_path = root.join("English.srt");
        let mut out = ctx.run_ui(
            egui::RawInput {
                focused: true,
                dropped_files: vec![std::sync::Arc::new(TestDrop(sub_path))],
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
            },
        );
        out.textures_delta.clear();
        assert_eq!(
            viewer.nav.selected[0],
            Some(0),
            "Dropping a subtitle file onto an active video must not replace the open video"
        );
        assert_eq!(
            viewer
                .media_overlays
                .osd
                .active(Instant::now())
                .map(|(t, _)| t),
            Some("Subtitle loaded: English.srt")
        );

        // `media_auto_next_video == false` (default): EOF does NOT advance to `03.mkv`.
        viewer.videos[0]
            .as_mut()
            .unwrap()
            .last_status
            .as_mut()
            .unwrap()
            .eof_reached = true;
        assert!(!viewer.preferences.media_auto_next_video);
        assert!(!viewer.poll_auto_next_video());
        assert_eq!(viewer.nav.selected[0], Some(0));

        // Enabling `media_auto_next_video` skips `02.png` and advances directly to `03.mkv`!
        viewer.preferences.media_auto_next_video = true;
        assert!(viewer.poll_auto_next_video());
        assert_eq!(viewer.nav.selected[0], Some(2));
    }

    #[test]
    fn audio_hero_stays_visible_with_queue_drawer_and_media_info_displays_fps_and_bitrates() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-wave3c-audio-hero");
        let tracks = vec![root.join("01.flac"), root.join("02.flac")];
        viewer.nav.replace_folder(tracks.clone(), Some(0));
        viewer.browser.commit(root, vec![], &tracks);
        viewer.info = true;
        viewer.request(Pane::Primary, 0);
        viewer.audio_queue_action(super::super::audio_queue::Action::Start);
        assert!(viewer.audio_drawer_open);

        install_synthetic_media_status(
            &mut viewer,
            Pane::Primary,
            MediaStatus {
                kind: MediaKind::Audio,
                opened: true,
                playing: true,
                duration: Some(Duration::from_secs(210)),
                position: Duration::from_secs(34),
                audio_codec: "flac".into(),
                audio_sample_rate: 48_000,
                audio_channels: 2,
                audio_bitrate_bps: Some(940_000),
                tags: focusview_media::MediaTags {
                    title: "Nocturne Op. 9".into(),
                    artist: "Chopin".into(),
                    album: "Complete Nocturnes".into(),
                    year: "2025".into(),
                },
                ..Default::default()
            },
        );

        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 680.0));
        let mut frame = eframe::Frame::_new_kittest();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    eframe::App::ui(&mut viewer, ui, &mut frame);
                },
            );
            out.textures_delta.clear();
            for clipped in &out.shapes {
                if let egui::Shape::Text(t) = &clipped.shape {
                    texts.push(t.galley.text().to_owned());
                }
            }
        }
        assert!(
            texts.iter().any(|t| t.contains("Nocturne Op. 9"))
                && texts.iter().any(|t| t.contains("UP NEXT"))
                && texts.iter().any(|t| t.contains("940 kbps")),
            "Audio Hero card, Up Next drawer, and live audio bitrate must all render cleanly: {texts:?}"
        );
    }
}
