//! Native viewer and M3 browsing/file workflows. Later editor, advanced media,
//! display-HDR and whole-application C# parity remain separate milestones.
#[path = "viewer_accessibility.rs"]
mod accessibility;
#[path = "viewer_agent.rs"]
mod agent_ui;
#[path = "viewer_ai_workspace.rs"]
mod ai_workspace_ui;
#[cfg(windows)]
#[path = "viewer_audio_queue.rs"]
mod audio_queue;
#[path = "viewer_close.rs"]
mod close;
#[path = "viewer_color_picker.rs"]
mod color_picker;
#[path = "viewer_components.rs"]
mod component_ui;
#[path = "viewer_context_menu.rs"]
mod context_menu;
#[path = "viewer_navigation.rs"]
mod edge_navigation;
#[path = "viewer_editor.rs"]
mod editor_ui;
#[path = "viewer_external.rs"]
mod external;
#[path = "viewer_eyedropper.rs"]
mod eyedropper;
#[path = "viewer_files.rs"]
mod file_ui;
#[path = "viewer_handoffs.rs"]
mod handoffs;
#[path = "viewer_header.rs"]
mod header;
#[path = "viewer_info.rs"]
mod info_ui;
#[path = "viewer_input.rs"]
mod input;
#[path = "viewer_library_jobs.rs"]
mod library_files;
#[path = "viewer_magnifier.rs"]
mod magnifier;
#[cfg(windows)]
#[path = "viewer_metadata.rs"]
mod metadata_save_ui;
#[path = "viewer_more.rs"]
mod more;
#[cfg(windows)]
#[path = "viewer_motion.rs"]
mod motion;
#[path = "viewer_orientation.rs"]
pub(crate) mod orientation;
#[path = "viewer_preferences.rs"]
mod settings_ui;
#[path = "viewer_settings_window.rs"]
mod settings_window;
#[path = "viewer_shortcut_reference.rs"]
mod shortcut_reference;
#[path = "viewer_slideshow.rs"]
mod slideshow;
#[path = "viewer_toolbar.rs"]
mod toolbar;
#[path = "viewer_welcome.rs"]
mod welcome;
#[path = "viewer_window.rs"]
mod window;
#[path = "viewer_workspace.rs"]
pub(crate) mod workspace;
use crate::{
    browser::Browser,
    browser_ui::{self, BrowserAction},
    catalog, decoder, folder_index,
    geometry::{FitMode, ViewTransform, wheel_zoom_factor},
    gpu_cache::{GPU_CACHE_BUDGET_BYTES, RecentFrames},
    held_navigation::HeldNavigation,
    model::{Navigation, Pane},
    opening::PreviewFirst,
    preferences::Preferences,
    refinement::{DetailRequest, DetailState, DetailWorker, SETTLE_DELAY},
    thumbnails::Thumbnails,
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, Key,
    Modifiers, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

pub(crate) use file_ui::{current_owner_hwnd, native_file_dialog, native_file_dialog_for};

const BG: Color32 = crate::ui_chrome::CANVAS;
const PANEL: Color32 = crate::ui_chrome::PANEL;
const DIVIDER: Color32 = crate::ui_chrome::BORDER;
const ACCENT: Color32 = crate::ui_chrome::ACCENT;
const CREAM: Color32 = crate::ui_chrome::TEXT_PRIMARY;
const QUIET: Color32 = crate::ui_chrome::TEXT_SECONDARY;

#[cfg(windows)]
pub(crate) fn windows_owned_viewport_ids() -> Vec<egui::ViewportId> {
    let mut ids = vec![settings_window::viewport_id()];
    ids.extend(motion::overlays::owned_viewport_ids());
    ids
}

fn empty_pane_label(loading: bool, failed: bool) -> Option<&'static str> {
    match (loading, failed) {
        (true, _) => None,
        (false, true) => Some("IMAGE UNAVAILABLE"),
        (false, false) => Some("OPEN AN IMAGE"),
    }
}

struct Presented {
    path: PathBuf,
    texture: TextureHandle,
    preview_size: [usize; 2],
    source_size: [u32; 2],
    file_bytes: u64,
    stamp: decoder::SourceStamp,
    backend: decoder::DecodeBackend,
    description: String,
    editor_safe: bool,
    analysis_bitmap: Option<Arc<dyn focusview_analysis::Bitmap>>,
}

impl Presented {
    fn estimated_texture_bytes(&self) -> usize {
        self.preview_size[0]
            .saturating_mul(self.preview_size[1])
            .saturating_mul(4)
    }
}

fn presentation(
    ctx: &egui::Context,
    path: PathBuf,
    generation: u64,
    pane: usize,
    frame: &Arc<decoder::DecodedFrame>,
    retain_analysis: bool,
) -> Presented {
    let size = [frame.width, frame.height];
    let texture = ctx.load_texture(
        format!("focusview-image-{pane}-{generation}"),
        ColorImage::from_rgba_unmultiplied(size, &frame.rgba),
        TextureOptions::LINEAR,
    );
    let analysis_bitmap =
        retain_analysis.then(|| crate::analysis_ui::current::preview(&path, frame));
    Presented {
        path,
        texture,
        preview_size: size,
        source_size: [frame.original_width, frame.original_height],
        file_bytes: frame.file_bytes,
        stamp: frame.stamp,
        backend: frame.backend,
        description: frame.description.clone(),
        editor_safe: frame.editor_safe && retain_analysis,
        analysis_bitmap,
    }
}

#[derive(Default)]
struct PaneSurface {
    presented: Option<Presented>,
    provisional: Option<Provisional>,
    painted_generation: Option<u64>,
    view: ViewTransform,
    loading: bool,
    hdr_refused: bool,
    message: String,
    detail: DetailState,
    detail_ready_at: Option<Instant>,
}

struct Provisional {
    image: Presented,
    painted: bool,
}

struct StageImageDrag {
    paths: Vec<PathBuf>,
    texture: Option<egui::TextureId>,
    aspect: f32,
    start: Pos2,
    moved: bool,
}

pub struct Viewer {
    shortcuts: crate::viewer_shortcuts::State,
    orientation: orientation::State,
    settings: Option<crate::preferences_runtime::Runtime>,
    settings_error: Option<String>,
    window_access: Option<crate::preferences_window::Access>,
    #[cfg(windows)]
    native_gestures: Option<crate::native_window_gestures::Window>,
    #[cfg(windows)]
    tray_handoff: Option<crate::tray_handoff::Receiver>,
    #[cfg(windows)]
    thumbnail_drag: Option<(PathBuf, browser_ui::FileDrag)>,
    stage_drag: Option<StageImageDrag>,
    font_fallbacks: crate::ui_fonts::Fallbacks,
    motion_preference: crate::ui_motion::Motion,
    diagnostics: crate::performance::Trace,
    components: crate::components_ui::Panel,
    settings_window: settings_window::State,
    shortcut_reference: shortcut_reference::Reference,
    associations: crate::association_ui::Panel,
    agent: crate::agent_ui::Panel,
    ai_workspace: crate::ai_workspace::WorkspaceState,
    external: crate::external_ui::Panel,
    editor: Option<crate::edit_ui::EditorScreen>,
    library: crate::library_ui::LibraryPanel,
    library_jobs: crate::library_jobs_ui::Panel,
    handoffs: crate::handoff_ui::Panel,
    analysis: crate::analysis_ui::Panel,
    telemetry: crate::telemetry_ui::Panel,
    color_sample: Option<color_picker::Sample>,
    eyedropper: eyedropper::Eyedropper,
    canvas: crate::viewer_background::Canvas,
    #[cfg(windows)]
    metadata: crate::metadata_ui::Panel,
    #[cfg(windows)]
    metadata_save: crate::metadata_writer::Controller,
    #[cfg(windows)]
    metadata_recovery: crate::metadata_recovery_ui::Panel,
    #[cfg(windows)]
    metadata_edit: Option<crate::metadata_edit_ui::Dialog>,
    background: crate::background_ui::Panel,
    upscale: crate::upscale_ui::Panel,
    erase: crate::erase_ui::Panel,
    semantic: crate::semantic_ui::Panel,
    models: crate::model_ui::Panel,
    nav: Navigation,
    monitor: crate::live_folder::FolderMonitor,
    pending_changes: Option<crate::live_folder::ChangeSet>,
    live_refresh: Option<file_ui::Refresh>,
    refresh_retry_at: Instant,
    refresh_failures: u8,
    live_retries: [u8; 2],
    force_pixels: [bool; 2],
    live_retry_at: [Option<Instant>; 2],
    file_worker: crate::file_actions::FileWorker,
    file_dialog: Option<file_ui::Dialog>,
    close_intent: crate::shutdown::CloseIntent,
    browser: Browser,
    preferences: Preferences,
    thumbnails: Thumbnails,
    restore_selection: Option<PathBuf>,
    last_browse_selection: Option<(Pane, usize)>,
    panes: [PaneSurface; 2],
    load_tx: decoder::Requests,
    load_rx: crate::worker_slots::Slots<decoder::DecodeResult, 2>,
    latest: Arc<[AtomicU64; 2]>,
    prefetch: decoder::PrefetchControl,
    refinement: DetailWorker,
    recent_gpu: RecentFrames<Presented>,
    #[cfg(windows)]
    main_hwnd: Option<usize>,
    #[cfg(windows)]
    display: crate::m5_display::Monitor,
    #[cfg(windows)]
    display_generation: u64,
    #[cfg(windows)]
    system_media: crate::m5_system_media::SystemMediaBridge,
    #[cfg(windows)]
    videos: [Option<motion::VideoSession>; 2],
    #[cfg(windows)]
    media_tools: motion::MediaTools,
    #[cfg(windows)]
    media_overlays: motion::overlays::MediaOverlayState,
    #[cfg(windows)]
    media_show_remaining: bool,
    #[cfg(windows)]
    always_on_top: bool,
    #[cfg(windows)]
    audio_drawer_open: bool,
    #[cfg(windows)]
    audio_queue: Option<audio_queue::Queue>,
    #[cfg(windows)]
    video_fill: [bool; 2],
    #[cfg(windows)]
    media_volume_percent: f64,
    #[cfg(windows)]
    media_muted: bool,
    #[cfg(windows)]
    media_rate: f64,
    #[cfg(windows)]
    media_equalizer: focusview_media::EqualizerConfig,
    #[cfg(windows)]
    media_normalize_loudness: bool,
    #[cfg(windows)]
    media_loop_file: bool,
    #[cfg(windows)]
    media_close_at: Option<Instant>,
    animation_workers: [Option<crate::m5_animation::Worker>; 2],
    animations: [Option<crate::m5_animation::Playback>; 2],
    folder_tx: folder_index::Requests,
    folder_rx: crate::worker_slots::Slots<folder_index::FolderResult, 1>,
    folder_ticket: Arc<AtomicU64>,
    folder_progress: Arc<AtomicUsize>,
    folder_generation: u64,
    folder_loading: bool,
    folder_persist_directory: bool,
    opening: Option<PreviewFirst>,
    open_started: Option<(u64, Instant)>,
    held_navigation: HeldNavigation,
    navigation_direction: [isize; 2],
    wheel_navigation_frame: Option<u64>,
    slideshow: slideshow::State,
    fullscreen: bool,
    explorer: bool,
    filmstrip: bool,
    info: bool,
    last_stage: Option<Rect>,
    initial_fit_size: Option<decoder::PreviewSize>,
    magnifier: Option<(Pane, u64)>,
    stage_pixels_per_point: f32,
    global_message: String,
    quicklook: crate::quicklook::QuickLookService,
    quicklook_preview: bool,
    in_tray: bool,
    explicit_quit: bool,
    saved_chrome_before_quicklook: Option<(bool, bool, bool)>,
    saved_bounds_before_quicklook: Option<(i32, i32, i32, i32, bool)>,
    quickview_anchor_hwnd: isize,
    pending_quickview_show: Option<isize>,
    pending_app_restore: Option<(Option<(i32, i32, i32, i32, bool)>, bool)>,
    last_polled_pass: Option<u64>,
}

impl Viewer {
    #[cfg(test)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        opening: Option<PathBuf>,
        diagnostics: crate::performance::Trace,
    ) -> Self {
        Self::new_with_startup(cc, opening, diagnostics, false)
    }

    pub fn new_with_startup(
        cc: &eframe::CreationContext<'_>,
        opening: Option<PathBuf>,
        diagnostics: crate::performance::Trace,
        start_in_tray: bool,
    ) -> Self {
        Self::set_theme(&cc.egui_ctx);
        #[cfg(windows)]
        if let Some(window) = cc.winit_window() {
            use winit::platform::windows::{Color, WindowExtWindows};
            window.set_undecorated_shadow(true);
            window.set_border_color(Some(Color::from_rgb(34, 34, 34)));
        }
        #[cfg(windows)]
        let main_hwnd = crate::m5_display::window_handle(cc);
        #[cfg(windows)]
        if let Some(hwnd) = main_hwnd {
            crate::native_shell::apply_window_icons(hwnd);
        }
        #[cfg(windows)]
        file_ui::set_main_window_handle(main_hwnd);
        #[cfg(not(windows))]
        file_ui::set_main_window_handle(None);
        #[cfg(windows)]
        let display = crate::m5_display::Monitor::new(main_hwnd, &cc.egui_ctx);
        let (load_tx, load_rx, latest, prefetch) = decoder::start_worker(cc.egui_ctx.clone());
        let (folder_tx, folder_rx, folder_ticket, folder_progress) =
            folder_index::start_worker(cc.egui_ctx.clone());
        let preferences = if diagnostics.active() {
            Preferences::default()
        } else {
            Preferences::load(cc.storage)
        };
        let mut browser = Browser::new(preferences.descending);
        browser.sort_field = preferences.sort_field;
        let (settings, settings_error) = if cc.winit_window().is_some() && !diagnostics.active() {
            match crate::preferences_runtime::Runtime::start(
                cc.egui_ctx.clone(),
                crate::preferences_file::path(),
            ) {
                Ok(runtime) => (Some(runtime), None),
                Err(error) => {
                    tracing::error!(%error,"Cannot start settings worker");
                    (None,Some("Settings worker unavailable; viewing is read-only and existing settings are preserved.".into()))
                }
            }
        } else {
            (None, None)
        };
        let mut viewer = Self {
            shortcuts: crate::viewer_shortcuts::State::default(),
            orientation: orientation::State::new(preferences.viewer_transforms.clone()),
            settings,
            settings_error,
            window_access: if !diagnostics.active() {
                crate::preferences_window::Access::new(cc)
            } else {
                None
            },
            #[cfg(windows)]
            native_gestures: main_hwnd.and_then(crate::native_window_gestures::Window::new),
            #[cfg(windows)]
            tray_handoff: if cc.winit_window().is_some()
                && !diagnostics.active()
                && std::env::var_os("FOCUSVIEW_PROFILE_DIR").is_none()
            {
                crate::tray_handoff::Receiver::start(cc.egui_ctx.clone(), start_in_tray)
            } else {
                None
            },
            #[cfg(windows)]
            thumbnail_drag: None,
            stage_drag: None,
            font_fallbacks: crate::ui_fonts::Fallbacks::default(),
            motion_preference: crate::ui_motion::Motion::new(cc),
            components: crate::components_ui::Panel::new(&preferences.component_enabled),
            settings_window: settings_window::State::default(),
            shortcut_reference: shortcut_reference::Reference::default(),
            associations: crate::association_ui::Panel::default(),
            agent: crate::agent_ui::Panel::new(&preferences.agent),
            ai_workspace: crate::ai_workspace::WorkspaceState::default(),
            external: {
                #[cfg(windows)]
                let owner = main_hwnd;
                #[cfg(not(windows))]
                let owner = None;
                crate::external_ui::Panel::new(preferences.external_apps.clone(), owner)
            },
            diagnostics,
            editor: None,
            library: crate::library_ui::LibraryPanel::default(),
            library_jobs: crate::library_jobs_ui::Panel::default(),
            handoffs: crate::handoff_ui::Panel::new({
                #[cfg(windows)]
                {
                    main_hwnd
                }
                #[cfg(not(windows))]
                {
                    None
                }
            }),
            analysis: crate::analysis_ui::Panel::default(),
            telemetry: crate::telemetry_ui::Panel::default(),
            color_sample: None,
            eyedropper: eyedropper::Eyedropper::default(),
            canvas: crate::viewer_background::Canvas::default(),
            #[cfg(windows)]
            metadata: crate::metadata_ui::Panel::default(),
            #[cfg(windows)]
            metadata_save: crate::metadata_writer::Controller::default(),
            #[cfg(windows)]
            metadata_recovery: crate::metadata_recovery_ui::Panel::default(),
            #[cfg(windows)]
            metadata_edit: None,
            background: crate::background_ui::Panel::default(),
            upscale: crate::upscale_ui::Panel::default(),
            erase: crate::erase_ui::Panel::default(),
            semantic: crate::semantic_ui::Panel::default(),
            models: crate::model_ui::Panel::default(),
            #[cfg(windows)]
            main_hwnd,
            #[cfg(windows)]
            display,
            #[cfg(windows)]
            display_generation: crate::m5_display::generation(),
            #[cfg(windows)]
            system_media: crate::m5_system_media::SystemMediaBridge::new(main_hwnd),
            nav: Navigation::default(),
            monitor: crate::live_folder::FolderMonitor::new(cc.egui_ctx.clone()),
            pending_changes: None,
            live_refresh: None,
            refresh_retry_at: Instant::now(),
            refresh_failures: 0,
            live_retries: [0; 2],
            force_pixels: [false; 2],
            live_retry_at: [None; 2],
            file_worker: crate::file_actions::FileWorker::new(cc.egui_ctx.clone()),
            file_dialog: None,
            close_intent: crate::shutdown::CloseIntent::default(),
            browser,
            explorer: preferences.explorer
                && preferences
                    .component_enabled
                    .get(focusview_components::catalog::EXPLORER)
                    .copied()
                    .unwrap_or(true),
            filmstrip: preferences.filmstrip
                && preferences
                    .component_enabled
                    .get(focusview_components::catalog::FILMSTRIP)
                    .copied()
                    .unwrap_or(true),
            info: preferences.info,
            preferences,
            thumbnails: Thumbnails::for_browser(),
            restore_selection: None,
            last_browse_selection: None,
            panes: std::array::from_fn(|_| PaneSurface::default()),
            load_tx,
            load_rx,
            latest,
            prefetch,
            refinement: DetailWorker::start(cc.egui_ctx.clone()),
            recent_gpu: RecentFrames::new(GPU_CACHE_BUDGET_BYTES),
            #[cfg(windows)]
            videos: std::array::from_fn(|_| None),
            #[cfg(windows)]
            media_tools: motion::MediaTools::default(),
            #[cfg(windows)]
            media_overlays: motion::overlays::MediaOverlayState::default(),
            #[cfg(windows)]
            media_show_remaining: false,
            #[cfg(windows)]
            always_on_top: false,
            #[cfg(windows)]
            audio_drawer_open: false,
            #[cfg(windows)]
            audio_queue: None,
            #[cfg(windows)]
            video_fill: [false; 2],
            #[cfg(windows)]
            media_volume_percent: 100.0,
            #[cfg(windows)]
            media_muted: false,
            #[cfg(windows)]
            media_rate: 1.0,
            #[cfg(windows)]
            media_equalizer: focusview_media::EqualizerConfig::default(),
            #[cfg(windows)]
            media_normalize_loudness: false,
            #[cfg(windows)]
            media_loop_file: false,
            #[cfg(windows)]
            media_close_at: None,
            animation_workers: std::array::from_fn(|_| None),
            animations: std::array::from_fn(|_| None),
            folder_tx,
            folder_rx,
            folder_ticket,
            folder_progress,
            folder_generation: 0,
            folder_loading: false,
            folder_persist_directory: true,
            opening: None,
            open_started: None,
            held_navigation: HeldNavigation::default(),
            navigation_direction: [1; 2],
            wheel_navigation_frame: None,
            slideshow: slideshow::State::default(),
            fullscreen: false,
            last_stage: None,
            initial_fit_size: None,
            magnifier: None,
            stage_pixels_per_point: cc.egui_ctx.pixels_per_point(),
            global_message: String::new(),
            quicklook: crate::quicklook::QuickLookService::default(),
            quicklook_preview: false,
            in_tray: start_in_tray,
            explicit_quit: false,
            saved_chrome_before_quicklook: None,
            saved_bounds_before_quicklook: None,
            quickview_anchor_hwnd: 0,
            pending_quickview_show: None,
            pending_app_restore: None,
            last_polled_pass: None,
        };
        viewer.sync_browser_media_gate();
        if start_in_tray {
            viewer.sync_quickview_service(&cc.egui_ctx);
        }
        if let Some(path) = opening {
            if let Some(window) = cc.winit_window() {
                let size = window.inner_size();
                let edge = size.width.max(size.height);
                if edge > 0 {
                    viewer.update_fit_decode_edge(edge);
                    viewer.initial_fit_size =
                        Some(decoder::PreviewSize::viewport(size.width, size.height));
                }
            }
            viewer.open_target(&path);
        }
        viewer
    }

    fn update_fit_decode_edge(&self, physical_edge: u32) {
        let edge = if self.diagnostics.actual_size() {
            decoder::MAX_PREVIEW_EDGE
        } else {
            physical_edge.clamp(1024, decoder::MAX_PREVIEW_EDGE)
        };
        self.prefetch.set_fit_edge(edge);
    }

    fn fit_decode_size(&self, pane: Pane, path: &Path) -> Option<decoder::PreviewSize> {
        if self.diagnostics.actual_size() {
            return None;
        }
        let bounds = self.last_stage.map(|stage| {
            if self.nav.compare && !self.nav.wipe {
                Self::split_stage_rect(stage, pane)
            } else {
                stage
            }
        });
        let size = bounds
            .filter(|stage| stage.is_positive())
            .map(|stage| {
                let pixels = stage.size() * self.stage_pixels_per_point;
                decoder::PreviewSize::viewport(pixels.x.ceil() as u32, pixels.y.ceil() as u32)
            })
            .or(self.initial_fit_size)?;
        let [width, height] = self
            .orientation
            .confirmed
            .get(path)
            .dimensions([size.0, size.1]);
        Some(decoder::PreviewSize(width, height))
    }

    /// Cancel only this pane. Never let a prior frame survive file navigation.
    fn cancel_animation(&mut self, pane: Pane) {
        #[cfg(windows)]
        {
            self.videos[pane.index()] = None;
        }
        self.animations[pane.index()] = None;
        if let Some(worker) = &self.animation_workers[pane.index()] {
            worker.cancel();
        }
    }

    fn queue_animation(
        &mut self,
        ctx: &egui::Context,
        pane: Pane,
        generation: u64,
        path: PathBuf,
        stamp: decoder::SourceStamp,
    ) {
        if !matches!(
            crate::m5_formats::classify(&path),
            Some(crate::m5_formats::Route::Portable | crate::m5_formats::Route::ManagedWebP)
        ) {
            return;
        }
        if self.animation_workers[pane.index()].is_none() {
            self.animation_workers[pane.index()] =
                Some(crate::m5_animation::Worker::start(ctx.clone()));
        }
        self.animations[pane.index()] = None;
        if let Some(worker) = &self.animation_workers[pane.index()]
            && let Err(error) = worker.request(generation, path, stamp)
        {
            self.panes[pane.index()].detail = DetailState::Limited(error);
        }
    }

    fn present_animation_frame(&mut self, ctx: &egui::Context, pane: Pane) {
        let i = pane.index();
        let Some(player) = self.animations[i].as_ref() else {
            return;
        };
        let Some(frame) = player.sequence.frames.get(player.frame) else {
            return;
        };
        if frame.width.max(frame.height) as usize > ctx.input(|i| i.max_texture_side) {
            self.animations[i] = None;
            self.panes[i].detail = DetailState::Limited(
                "ANIMATION EXCEEDS THE GPU TEXTURE LIMIT / PREVIEW RETAINED".into(),
            );
            return;
        }
        let Some(shown) = self.panes[i].presented.as_mut() else {
            return;
        };
        shown.texture.set(
            ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.rgba,
            ),
            TextureOptions::LINEAR,
        );
        shown.preview_size = [frame.width as usize, frame.height as usize];
        shown.source_size = [player.sequence.width, player.sequence.height];
        shown.description = player.sequence.description.clone();
        if shown
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("webp"))
        {
            shown.backend = decoder::DecodeBackend::ManagedWebP;
        } else {
            shown.backend = decoder::DecodeBackend::ManagedGif;
        }
        self.panes[i].detail = DetailState::Limited(player.sequence.description.clone());
    }

    fn poll_animations(&mut self, ctx: &egui::Context) {
        for pane in [Pane::Primary, Pane::Compare] {
            let i = pane.index();
            let completed = self.animation_workers[i].as_ref().and_then(|w| w.take());
            if let Some(result) = completed {
                let current = self.nav.is_current(pane, result.generation, &result.path)
                    || self.opening.as_ref().is_some_and(|opening| {
                        opening.accepts(
                            self.folder_generation,
                            pane,
                            result.generation,
                            &result.path,
                        )
                    });
                let same_presented = self.panes[i].presented.as_ref().is_some_and(|shown| {
                    crate::live_folder::same_path(&shown.path, &result.path)
                        && shown.stamp == result.stamp
                });
                if current && same_presented {
                    match result.sequence {
                        Ok(Some(sequence)) => {
                            if sequence.width.max(sequence.height) as usize
                                > ctx.input(|i| i.max_texture_side)
                            {
                                self.panes[i].detail = DetailState::Limited("ANIMATION EXCEEDS THE GPU TEXTURE LIMIT / STILL PREVIEW RETAINED".into());
                                continue;
                            }
                            self.animations[i] =
                                Some(crate::m5_animation::Playback::new(sequence, Instant::now()));
                            self.present_animation_frame(ctx, pane);
                            ctx.request_repaint();
                        }
                        Ok(None) => {} // Valid but nonanimated source: retain still viewer.
                        Err(error) => {
                            self.panes[i].detail =
                                DetailState::Limited(format!("ANIMATION UNAVAILABLE / {error}"));
                            tracing::warn!(%error, pane = i, "animation playback unavailable");
                        }
                    }
                }
            }
            let now = Instant::now();
            let changed = self.animations[i]
                .as_mut()
                .is_some_and(|player| player.tick(now));
            if changed {
                self.present_animation_frame(ctx, pane);
            }
            if let Some(player) = self.animations[i].as_ref()
                && player.playing
            {
                ctx.request_repaint_after(player.next_at.saturating_duration_since(now));
            }
        }
    }

    fn can_edit(&self) -> bool {
        if self.canvas.picker_open() || self.library_jobs.modal() || self.handoffs.modal() {
            return false;
        }
        #[cfg(windows)]
        if self.metadata_modal() {
            return false;
        }
        !(self.orientation.pending()
            || !self.settings_ready()
            || self.folder_loading
            || self.file_worker.busy
            || self.file_dialog.is_some()
            || self.panes[self.nav.active.index()].loading
            || !self.panes[self.nav.active.index()]
                .presented
                .as_ref()
                .is_some_and(|p| {
                    p.editor_safe
                        && (p.source_size.contains(&0)
                            || crate::edit_model::check_size(p.source_size).is_ok())
                })
            || !self.nav.selected_path(self.nav.active).is_some_and(|p| {
                matches!(
                    crate::m5_formats::classify(p),
                    Some(crate::m5_formats::Route::Native)
                )
            }))
    }

    fn editor_source_path(&mut self) -> Option<PathBuf> {
        if !self.component_access(focusview_components::catalog::EDITOR) {
            return None;
        }
        #[cfg(windows)]
        if self.media_close_at.is_some() {
            return None;
        }
        if !self.can_edit() {
            return None;
        }
        self.nav.selected_path(self.nav.active).cloned()
    }

    fn start_editor(&mut self, ctx: &egui::Context) {
        if self.editor.is_some() {
            return;
        }
        let Some(path) = self.editor_source_path() else {
            return;
        };
        self.shortcuts = crate::viewer_shortcuts::State::default();
        self.agent.hide();
        self.telemetry.sync(ctx, None);
        if self.semantic.visible {
            self.semantic.hide(&mut self.library);
        }
        if self.library.visible {
            self.library.toggle();
        }
        if self.analysis.visible {
            self.analysis.toggle();
        }
        if self.models.visible {
            self.models.toggle();
        }
        self.background.hide();
        self.upscale.hide();
        self.erase.hide();
        self.prefetch.cancel();
        self.invalidate_refinement();
        #[cfg(windows)]
        self.suspend_media_for_modal_or_editor();
        self.cancel_animation(Pane::Primary);
        self.cancel_animation(Pane::Compare);
        self.held_navigation.reset();
        self.thumbnails.begin_frame(ctx, false);
        self.thumbnails.end_frame(ctx, true);
        self.stop_slideshow();
        let orientation = self.orientation.confirmed.get(&path);
        self.editor = Some(crate::edit_ui::EditorScreen::new(ctx, path, orientation));
    }

    pub(crate) fn set_theme(ctx: &egui::Context) {
        ctx.set_theme(egui::Theme::Dark);
        let mut visuals = egui::Visuals::dark();
        crate::ui_chrome::apply_industrial_visuals(&mut visuals);
        ctx.set_visuals(visuals.clone());
        let mut fonts = FontDefinitions::default();
        for path in [
            r"C:\Windows\Fonts\SegUIVar.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert("focusview-segoe".into(), FontData::from_owned(bytes).into());
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .insert(0, "focusview-segoe".into());
                break;
            }
        }
        for path in [
            r"C:\Windows\Fonts\SegoeIcons.ttf",
            r"C:\Windows\Fonts\segmdl2.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                fonts.font_data.insert(
                    crate::ui_chrome::ICON_FONT.into(),
                    FontData::from_owned(bytes).into(),
                );
                fonts.families.insert(
                    FontFamily::Name(crate::ui_chrome::ICON_FONT.into()),
                    vec![crate::ui_chrome::ICON_FONT.into()],
                );
                break;
            }
        }
        let fallback = fonts.families[&FontFamily::Proportional].clone();
        fonts
            .families
            .entry(FontFamily::Name(crate::ui_chrome::ICON_FONT.into()))
            .or_default()
            .extend(fallback);
        shortcut_reference::install_font(&mut fonts);
        settings_window::install_font(&mut fonts);
        ctx.set_fonts(fonts);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let mut style = (*ctx.style_of(theme)).clone();
            crate::ui_chrome::apply_industrial_visuals(&mut style.visuals);
            for text_style in [egui::TextStyle::Body, egui::TextStyle::Button] {
                style
                    .text_styles
                    .insert(text_style, FontId::proportional(12.));
            }
            style
                .text_styles
                .insert(egui::TextStyle::Small, FontId::proportional(10.));
            style.spacing.interact_size.y = 32.0;
            style.spacing.button_padding = vec2(10.0, 4.0);
            style.spacing.item_spacing = vec2(8.0, 6.0);
            style.spacing.menu_margin = egui::Margin::symmetric(6, 6);
            style.animation_time = 0.0;
            ctx.set_style_of(theme, style);
        }
    }

    fn open_target(&mut self, path: &Path) {
        if let Some(editor) = &mut self.editor {
            editor.request_open(path.to_path_buf());
            return;
        }
        self.stop_slideshow();
        self.open_target_inner(path, true);
    }
    fn open_target_inner(&mut self, path: &Path, persist_directory: bool) {
        if self.close_intent.requested() {
            return;
        }
        #[cfg(windows)]
        {
            self.audio_queue = None;
        }
        self.folder_persist_directory = persist_directory;
        self.monitor.set_directory(None);
        self.pending_changes = None;
        self.live_refresh = None;
        self.refresh_failures = 0;
        self.live_retry_at = [None; 2];
        self.live_retries = [0; 2];
        self.invalidate_refinement();
        self.cancel_animation(Pane::Primary);
        self.cancel_animation(Pane::Compare);
        // A selected image is scheduled for preview immediately, independently
        // of the background folder scan and sort. No UI-thread filesystem I/O.
        self.folder_generation = self.folder_generation.wrapping_add(1);
        if self.folder_generation == 0 {
            self.folder_generation = 1;
        }
        let ticket = self.folder_generation;
        self.thumbnails.reset();
        self.restore_selection = None;
        self.browser.history_intent = None;
        self.browser.editing = false;
        self.open_started = Some((ticket, Instant::now()));
        self.folder_ticket.store(ticket, Ordering::Release);
        self.folder_loading = true;
        self.folder_progress.store(0, Ordering::Release);
        self.held_navigation.reset();
        self.opening = None;
        self.navigation_direction = [1; 2];
        self.prefetch.cancel();
        self.recent_gpu.clear();
        // The new selected image is always shown in the primary viewer,
        // never inside the previous folder's stale compare/wipe layout.
        self.nav.compare = false;
        self.nav.linked = false;
        self.nav.wipe = false;
        self.nav.active = Pane::Primary;
        self.panes[Pane::Compare.index()] = PaneSurface::default();

        for generation in &mut self.nav.generations {
            *generation = generation.wrapping_add(1);
        }
        self.invalidate_both();
        self.panes[Pane::Compare.index()].loading = false;
        self.panes[Pane::Primary.index()].loading = false;
        self.panes[Pane::Primary.index()].provisional = None;
        self.global_message = "INDEXING FOLDER…".into();

        // An extension check is deliberate: a network/slow disk metadata call
        // must not delay the first preview dispatch on the event/UI thread.
        // An actual folder ending in .png can fail this speculative decode
        // harmlessly; the folder indexer remains the source of truth.
        if catalog::is_supported(path) {
            let generation = &mut self.nav.generations[Pane::Primary.index()];
            *generation = generation.wrapping_add(1);
            let preview_gen = *generation;
            self.diagnostics.begin(0, preview_gen, path);
            self.latest[Pane::Primary.index()].store(preview_gen, Ordering::Release);
            self.opening = Some(PreviewFirst::new(ticket, preview_gen, path.to_path_buf()));
            self.panes[Pane::Primary.index()].loading = true;
            self.panes[Pane::Primary.index()].message.clear();
            self.panes[Pane::Primary.index()]
                .view
                .set_fit_mode(FitMode::CapAtActual);
            self.panes[Pane::Primary.index()].view.fit();
            if self.diagnostics.actual_size() {
                self.panes[Pane::Primary.index()].view.actual();
            }

            #[cfg(windows)]
            let is_video = crate::m5_formats::playback(path);
            #[cfg(not(windows))]
            let is_video = false;
            #[cfg(windows)]
            if is_video {
                self.queue_video(Pane::Primary, preview_gen, path.to_path_buf());
            }
            if !is_video
                && self
                    .load_tx
                    .send_with_fit(
                        decoder::DecodeRequest {
                            pane: Pane::Primary,
                            generation: preview_gen,
                            path: path.to_path_buf(),
                        },
                        self.fit_decode_size(Pane::Primary, path),
                    )
                    .is_err()
            {
                self.panes[Pane::Primary.index()].loading = false;
                self.panes[Pane::Primary.index()].message = "IMAGE DECODER UNAVAILABLE".into();
                if let Some(ref mut opening) = self.opening {
                    opening.record_preview(false);
                }
            }
        }

        if self
            .folder_tx
            .send(folder_index::FolderRequest {
                generation: ticket,
                target: path.to_path_buf(),
            })
            .is_err()
        {
            self.folder_loading = false;
            self.fallback_after_scan_error("FOLDER INDEXER UNAVAILABLE");
        }
    }

    /// When the sibling folder scan fails but a selected image was requested,
    /// preserve its preview request and offer single-file navigation rather
    /// than silently navigating stale files from the previous directory.
    fn fallback_after_scan_error(&mut self, error: &str) {
        self.browser.history_intent = None;
        if let Some(opening) = self.opening.as_ref()
            && opening.folder_generation == self.folder_generation
        {
            let path = opening.requested_path.clone();
            let generation = opening.decode_generation;
            self.browser.commit(
                path.parent().unwrap_or(Path::new(".")).to_path_buf(),
                vec![],
                std::slice::from_ref(&path),
            );
            self.nav.replace_folder(vec![path], Some(0));
            self.nav.generations[Pane::Primary.index()] = generation;
            self.invalidate_both();
            self.panes[Pane::Compare.index()] = PaneSurface::default();
            if let Some(ref mut opening) = self.opening {
                opening.record_scan();
            }
            self.finish_open_if_settled();
            self.global_message = format!("{error} · SINGLE IMAGE MODE");
            return;
        }
        // A folder-only open failed: the existing folder and image stay valid.
        self.global_message = format!("COULD NOT INDEX FOLDER: {error}");
    }

    fn finish_open_if_settled(&mut self) {
        // Canonical directory entries on Windows use extended-length paths.
        // Bind a successful speculative preview to that *verified* entry in
        // either result order before retiring the opening transaction.
        if let Some(opening) = &self.opening
            && opening.preview_success
            && opening.scan_finished
            && let Some(path) = self.nav.selected_path(Pane::Primary).cloned()
            && let Some(shown) = self.panes[Pane::Primary.index()].presented.as_mut()
            && shown.path == opening.requested_path
        {
            shown.path = path;
        }
        if self.opening.as_ref().is_some_and(PreviewFirst::complete) {
            self.opening = None;
        }
    }

    fn poll_folder_index(&mut self) {
        while let Ok(completed) = self.folder_rx.try_recv() {
            if completed.generation != self.folder_generation {
                continue;
            }
            if self
                .live_refresh
                .as_ref()
                .is_some_and(|r| r.generation == completed.generation)
            {
                self.accept_live_result(completed);
                continue;
            }
            self.folder_loading = false;
            if let Some((generation, began)) = self.open_started
                && generation == completed.generation
            {
                tracing::info!(
                    folder_generation = generation,
                    elapsed_ms = began.elapsed().as_millis() as u64,
                    "folder index completed"
                );
            }
            match completed.result {
                Ok(mut snapshot) => {
                    if let Some(previous) = self.restore_selection.take() {
                        snapshot.selected = snapshot
                            .files
                            .iter()
                            .position(|path| path == &previous)
                            .or_else(|| (!snapshot.files.is_empty()).then_some(0));
                    }
                    self.monitor.set_directory(Some(snapshot.directory.clone()));
                    if self.folder_persist_directory {
                        self.preferences.last_directory = Some(snapshot.directory.clone());
                    }
                    self.browser
                        .commit(snapshot.directory, snapshot.directories, &snapshot.files);
                    self.browser.set_facts(snapshot.facts);
                    self.browser.drive_space = snapshot.drive_space;
                    let count = snapshot.files.len();
                    let reuse_preview = snapshot.explicit_file
                        && snapshot.selected.is_some()
                        && self.opening.as_ref().is_some_and(|opening| {
                            opening.folder_generation == completed.generation
                        });
                    let deferred_arrow = self
                        .opening
                        .as_mut()
                        .filter(|_| reuse_preview)
                        .and_then(|opening| opening.deferred_arrow.take());
                    self.recent_gpu.clear();
                    self.nav.replace_folder(snapshot.files, snapshot.selected);
                    self.panes[Pane::Compare.index()] = PaneSurface::default();
                    self.held_navigation.reset();
                    self.global_message = if count == 0 {
                        "NO SUPPORTED MEDIA IN THIS FOLDER".into()
                    } else {
                        String::new()
                    };

                    if reuse_preview {
                        // The selected-file decode may still be in progress.
                        // Keep its request ID valid even though the folder
                        // snapshot increments navigation generations.
                        if let Some(ref mut opening) = self.opening {
                            self.nav.generations[Pane::Primary.index()] = opening.decode_generation;
                            opening.record_scan();
                        }
                        self.invalidate_both();
                        self.finish_open_if_settled();
                        if self.panes[Pane::Primary.index()].presented.is_some() {
                            self.schedule_neighbors(Pane::Primary);
                        }
                    } else {
                        self.opening = None;
                        self.invalidate_both();
                        self.panes = std::array::from_fn(|_| PaneSurface::default());
                        if let Some(selected) = snapshot.selected {
                            self.request(Pane::Primary, selected);
                        }
                    }
                    self.diagnostics
                        .folder_committed(completed.generation, count);
                    tracing::info!(count, reuse_preview, "folder index committed");
                    if let Some(direction) = deferred_arrow.filter(|_| count > 1) {
                        let _ =
                            self.held_navigation
                                .advance(Some(direction), Instant::now(), false);
                        self.move_active(direction);
                        self.diagnostics.startup_arrow(direction, true);
                    }
                }
                Err(error) => {
                    self.fallback_after_scan_error(&error);
                    tracing::warn!(%error, "folder index failed");
                }
            }
        }
    }

    fn invalidate_both(&self) {
        for pane in [Pane::Primary, Pane::Compare] {
            self.latest[pane.index()].store(self.nav.generations[pane.index()], Ordering::Release);
        }
    }

    /// Preserve a previously presented GPU texture in a bounded cache.
    fn cache_prior(&mut self, mut prior: Presented) {
        // OCR retains CPU pixels only for the two current surfaces and one
        // explicit worker request, never in the prior-GPU navigation cache.
        prior.analysis_bitmap = None;
        // Source-resolution upgrades are transient active surfaces, not extra
        // navigation cache residents. Preserve the existing preview budget.
        if !crate::m5_formats::native(&prior.path)
            || prior.preview_size[0].max(prior.preview_size[1]) > decoder::MAX_PREVIEW_EDGE as usize
        {
            return;
        }
        let bytes = prior.estimated_texture_bytes();
        let path = prior.path.clone();
        self.recent_gpu.insert(path, bytes, prior);
    }

    /// Speculative decode of neighboring images occurs entirely off the UI
    /// thread; current selection always runs on a separate foreground worker.
    fn schedule_neighbors(&self, pane: Pane) {
        let Some(selected) = self.nav.selected[pane.index()] else {
            return;
        };
        let len = self.nav.files.len();
        if len <= 1 {
            self.prefetch.cancel();
            return;
        }
        let mut paths = Vec::with_capacity(3);
        let direction = self.navigation_direction[pane.index()];
        for delta in [direction, 2 * direction, -direction] {
            let Some(offset) = self.browser.adjacent(Some(selected), delta) else {
                continue;
            };
            if offset != selected {
                let candidate = self.nav.files[offset].clone();
                if !crate::m5_formats::playback(&candidate) && !paths.contains(&candidate) {
                    paths.push(candidate);
                }
            }
        }
        self.prefetch.schedule_fitted(paths.into_iter().map(|path| {
            let target = self.fit_decode_size(pane, &path);
            (path, target)
        }));
    }

    fn request(&mut self, pane: Pane, index: usize) {
        if let Some(editor) = &mut self.editor {
            if let Some(path) = self.nav.files.get(index)
                && !crate::live_folder::same_path(path, &editor.source_path)
            {
                editor.request_navigation(path.clone());
            }
            return;
        }
        if self.close_intent.requested() {
            return;
        }
        if self.folder_loading {
            return;
        }
        if pane == Pane::Primary {
            self.opening = None;
        }
        if self
            .nav
            .files
            .get(index)
            .is_some_and(|p| crate::m5_formats::audio(p))
        {
            if pane == Pane::Compare {
                self.global_message = "Audio is not available in visual comparison.".into();
                return;
            }
            if self.nav.compare {
                self.toggle_compare();
            }
            if self.slideshow.active() {
                self.stop_slideshow();
            }
        }
        // Ordinary viewer navigation ends an explicitly started queue. Queue
        // navigation temporarily takes ownership and rebinds after request.
        #[cfg(windows)]
        if pane == Pane::Primary {
            self.audio_queue = None;
        }
        let Some((generation, path)) = self.nav.begin(pane, index) else {
            return;
        };
        self.diagnostics.begin(pane.index(), generation, &path);
        self.live_retry_at[pane.index()] = None;
        self.live_retries[pane.index()] = 0;
        self.force_pixels[pane.index()] = false;
        let surface = &mut self.panes[pane.index()];
        surface.provisional = surface.provisional.take().filter(|preview| {
            preview.painted
                && preview.image.path != path
                && preview.image.path.parent() == path.parent()
        });
        self.invalidate_refinement();
        self.cancel_animation(pane);
        self.browser.reveal();
        self.panes[pane.index()].detail = DetailState::Preview;
        self.panes[pane.index()].detail_ready_at = None;
        self.latest[pane.index()].store(generation, Ordering::Release);
        #[cfg(windows)]
        if crate::m5_formats::playback(&path) {
            self.prefetch.cancel();
            self.panes[pane.index()].provisional = None;
            self.queue_video(pane, generation, path);
            return;
        }
        // Optimistic immediate GPU presentation. The decode worker validates
        // current file size/mtime and replaces stale images if modified.
        // No filesystem metadata call happens on the UI thread.
        if let Some(recent) = self.recent_gpu.take(&path) {
            self.panes[pane.index()].provisional = None;
            let prior = self.panes[pane.index()].presented.replace(recent);
            if let Some(prior) = prior
                && prior.path != path
                && prior.path.parent() == path.parent()
            {
                self.cache_prior(prior);
            }
        }
        let fit = self.fit_decode_size(pane, &path);
        let linked_view =
            (self.nav.compare && self.nav.linked).then(|| self.panes[pane.other().index()].view);
        let surface = &mut self.panes[pane.index()];
        surface.view.set_fit_mode(FitMode::CapAtActual);
        if let Some(reference) = linked_view {
            surface.view.copy_position_from(reference);
        } else if self.diagnostics.actual_size() {
            surface.view.actual();
        } else {
            surface.view.fit();
        }
        surface.loading = true;
        surface.hdr_refused = false;
        surface.message.clear();
        self.global_message.clear();
        if self
            .load_tx
            .send_with_fit(
                decoder::DecodeRequest {
                    pane,
                    generation,
                    path,
                },
                fit,
            )
            .is_err()
        {
            surface.loading = false;
            surface.message = "IMAGE DECODER UNAVAILABLE".into();
        }
    }

    fn move_active(&mut self, delta: isize) {
        let active = self.nav.active;
        let adjacent = |pane: Pane, step| {
            if self.browser.names.len() == self.nav.files.len() {
                self.browser.adjacent(self.nav.selected[pane.index()], step)
            } else {
                self.nav.adjacent(pane, step)
            }
        };
        let mut next = adjacent(active, delta);
        if active == Pane::Compare && next.is_some() && next == self.nav.selected[0] {
            next = adjacent(Pane::Primary, delta.signum())
                .filter(|index| Some(*index) != self.nav.selected[0]);
        }
        if active == Pane::Compare {
            for offset in 0..self.nav.files.len() {
                let Some(i) = next else {
                    break;
                };
                if Some(i) != self.nav.selected[0] && !crate::m5_formats::audio(&self.nav.files[i])
                {
                    break;
                }
                next = if offset + 1 == self.nav.files.len() {
                    None
                } else {
                    adjacent(active, delta + (offset as isize + 1) * delta.signum())
                };
            }
        }
        if let Some(next) = next.filter(|next| self.nav.selected[active.index()] != Some(*next)) {
            self.navigation_direction[active.index()] = delta.signum();
            self.request(active, next);
        }
    }

    fn held_raster_ready(&self, pane: Pane) -> bool {
        let i = pane.index();
        let surface = &self.panes[i];
        surface.painted_generation == Some(self.nav.generations[i])
            || (!surface.loading && !surface.message.is_empty())
    }

    fn browse_action(&mut self, action: BrowserAction) {
        match action {
            BrowserAction::Select(index) => {
                self.stop_slideshow();
                self.request(self.nav.active, index);
            }
            BrowserAction::Open(path) => self.open_target(&path),
            BrowserAction::CompareWith(path) => self.compare_with_thumbnail(&path),
            BrowserAction::ChooseFolder => self.pick_folder(),
            BrowserAction::Favorite(crate::favorites_ui::Action::Open(path)) => {
                self.open_target(&path)
            }
            BrowserAction::Favorite(crate::favorites_ui::Action::ToggleFolder(path)) => {
                self.file_command(crate::file_actions::FileCommand::Favorite, Some(path))
            }
            BrowserAction::Favorite(crate::favorites_ui::Action::Remove { path, folder }) => {
                let paths = if folder {
                    &mut self.preferences.favorite_folders
                } else {
                    &mut self.preferences.favorite_images
                };
                if paths.remove(&path) {
                    self.global_message = format!(
                        "Removed {} from favorites.",
                        crate::favorite_labels::display_name(&path)
                    );
                }
            }
            BrowserAction::History(index, path) => {
                self.open_target(&path);
                self.browser.history_intent = Some(index);
            }
            BrowserAction::Refresh => {
                if let Some(directory) = self.browser.directory.clone() {
                    self.refresh_failures = 0;
                    self.refresh_retry_at = Instant::now();
                    self.queue_changes(crate::live_folder::ChangeSet::full(directory));
                }
            }
            BrowserAction::File(command, path) => self.file_command(command, Some(path)),
            BrowserAction::DirectoryCommand(command) => {
                let target = if command == crate::file_actions::FileCommand::Reveal {
                    self.browser.directory.clone()
                } else {
                    None
                };
                self.file_command(command, target);
            }
            BrowserAction::StartAiDrag(path, texture, aspect) => {
                if self.agent.visible && !self.agent.is_busy() {
                    self.stage_drag = Some(StageImageDrag {
                        paths: vec![path],
                        texture,
                        aspect,
                        start: self
                            .browser
                            .explorer_bounds
                            .map_or(Pos2::ZERO, |r| r.center()),
                        moved: true,
                    });
                }
            }
            #[cfg(windows)]
            BrowserAction::DragFile(path, drag) => self.thumbnail_drag = Some((path, drag)),
            BrowserAction::Hide => {
                self.explorer = false;
                self.browser.cancel_address_edit();
            }
        }
    }

    fn compare_with_thumbnail(&mut self, path: &Path) {
        if self.folder_loading || self.close_intent.requested() || self.editor.is_some() {
            return;
        }
        let Some(primary) = self.nav.selected[Pane::Primary.index()] else {
            return;
        };
        let Some(index) = self
            .nav
            .files
            .iter()
            .position(|file| crate::live_folder::same_path(file, path))
        else {
            return;
        };
        if crate::m5_formats::audio(path)
            || self
                .nav
                .files
                .get(primary)
                .is_some_and(|p| crate::m5_formats::audio(p))
        {
            self.global_message = "Audio is not available in visual comparison.".into();
            return;
        }
        if primary == index {
            return;
        }
        self.stop_slideshow();
        self.held_navigation.reset();
        let already_selected =
            self.nav.compare && self.nav.selected[Pane::Compare.index()] == Some(index);
        self.nav.open_compare(index);
        self.nav.wipe = false;
        if !already_selected {
            self.request(Pane::Compare, index);
        }
    }

    fn toggle_compare(&mut self) {
        if self.folder_loading {
            return;
        }
        self.stop_slideshow();
        self.held_navigation.reset();
        let opening = !self.nav.compare;
        let next = if opening {
            (1..self.nav.files.len())
                .filter_map(|step| self.browser.adjacent(self.nav.selected[0], step as isize))
                .find(|&i| {
                    Some(i) != self.nav.selected[0] && !crate::m5_formats::audio(&self.nav.files[i])
                })
        } else {
            self.browser.adjacent(self.nav.selected[0], 1)
        };
        if opening
            && self
                .nav
                .selected_path(Pane::Primary)
                .is_some_and(|p| crate::m5_formats::audio(p))
        {
            self.global_message = "Choose visual media before opening comparison.".into();
            return;
        }
        if opening && next.is_none() && self.nav.files.iter().any(|p| crate::m5_formats::audio(p)) {
            self.global_message = "Choose two visual files before opening comparison.".into();
            return;
        }
        if let Some(index) = self.nav.toggle_compare(next) {
            self.request(Pane::Compare, index);
        }
        if !self.nav.compare {
            self.cancel_animation(Pane::Compare);
            self.panes[Pane::Compare.index()].loading = false;
            self.latest[Pane::Compare.index()].store(
                self.nav.generations[Pane::Compare.index()],
                Ordering::Release,
            );
        }
        if opening && self.nav.compare {
            tracing::info!("compare enabled");
        }
    }

    fn toggle_wipe(&mut self) {
        #[cfg(windows)]
        if !self.nav.wipe
            && (self.videos.iter().any(Option::is_some)
                || [Pane::Primary, Pane::Compare].into_iter().any(|pane| {
                    self.nav
                        .selected_path(pane)
                        .is_some_and(|p| crate::m5_formats::playback(p))
                }))
        {
            self.global_message = "Compare wipe is available for still images only.".into();
            return;
        }
        self.nav.toggle_wipe();
        if self.nav.wipe {
            let primary = self.panes[Pane::Primary.index()].view;
            self.panes[Pane::Compare.index()]
                .view
                .copy_position_from(primary);
        }
    }

    fn toggle_link(&mut self) {
        if self.nav.compare {
            self.nav.linked = !self.nav.linked;
            if self.nav.linked {
                self.sync_view();
            }
            if !self.nav.linked && self.nav.wipe {
                self.nav.wipe = false;
            }
        }
    }

    fn sync_view(&mut self) {
        if self.nav.compare && self.nav.linked {
            let active = self.nav.active.index();
            let view = self.panes[active].view;
            self.panes[1 - active].view.copy_position_from(view);
        }
    }

    fn fit_active(&mut self) {
        self.panes[self.nav.active.index()].view.fit();
        self.sync_view();
    }
    fn actual_active(&mut self) {
        self.panes[self.nav.active.index()].view.actual();
        self.sync_view();
    }
    fn smooth_zoom_enabled(&self) -> bool {
        self.preferences.smooth_zoom && self.motion_preference.enabled()
    }

    fn zoom_active(
        &mut self,
        ctx: &egui::Context,
        factor: f32,
        anchor: Option<Pos2>,
        rect: Option<Rect>,
    ) {
        let pane = self.nav.active.index();
        if let (Some(source), Some(rect)) = (
            self.panes[pane]
                .presented
                .as_ref()
                .map(|p| self.displayed_size(p)),
            rect,
        ) {
            let smooth_at = self
                .smooth_zoom_enabled()
                .then(|| ctx.input(|input| input.time));
            self.panes[pane].view.zoom_input(
                factor,
                source,
                rect,
                ctx.pixels_per_point(),
                anchor.unwrap_or_else(|| rect.center()),
                smooth_at,
            );
            self.sync_view();
            ctx.request_repaint();
        }
    }

    fn invalidate_refinement(&mut self) {
        self.refinement.cancel();
        for pane in &mut self.panes {
            if matches!(pane.detail, DetailState::Queued(_)) {
                pane.detail = DetailState::Preview;
                pane.detail_ready_at = Some(Instant::now() + SETTLE_DELAY);
            }
        }
    }
    #[cfg(windows)]
    fn poll_display(&mut self, ctx: &egui::Context) {
        let hdr_active = [Pane::Primary, Pane::Compare].into_iter().any(|pane| {
            let i = pane.index();
            let surface = &self.panes[i];
            if surface
                .presented
                .as_ref()
                .is_some_and(|p| p.backend == decoder::DecodeBackend::ToneMappedHdr)
            {
                return true;
            }
            let png_selected = self
                .nav
                .selected_path(pane)
                .is_some_and(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")));
            png_selected && (surface.loading || surface.hdr_refused)
        });
        self.display.poll(ctx, hdr_active);
        let generation = crate::m5_display::generation();
        if generation == self.display_generation {
            return;
        }
        self.display_generation = generation;
        self.prefetch.invalidate_display();
        self.recent_gpu.clear();
        self.thumbnails.reset();
        self.invalidate_refinement();
        // Reissue PNG selections (including a previously refused HDR source).
        // Source stamps remain file-only: monitor changes never imply an
        // externally modified photo or invalidate a safe file-action consent.
        for pane in [Pane::Primary, Pane::Compare] {
            let i = pane.index();
            let opening_path = if pane == Pane::Primary {
                self.opening.as_ref().map(|o| o.requested_path.clone())
            } else {
                None
            };
            let path = opening_path.or_else(|| self.nav.selected_path(pane).cloned());
            let Some(path) =
                path.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
            else {
                continue;
            };
            if self.panes[i]
                .presented
                .as_ref()
                .is_some_and(|p| p.backend == decoder::DecodeBackend::ToneMappedHdr)
            {
                self.panes[i].presented = None;
            }
            self.nav.generations[i] = self.nav.generations[i].wrapping_add(1);
            let generation = self.nav.generations[i];
            self.latest[i].store(generation, Ordering::Release);
            if pane == Pane::Primary
                && let Some(opening) = &mut self.opening
            {
                opening.decode_generation = generation;
                opening.preview_finished = false;
                opening.preview_success = false;
            }
            self.force_pixels[i] = true;
            self.panes[i].loading = true;
            self.panes[i].hdr_refused = false;
            self.panes[i].provisional = None;
            self.panes[i].message.clear();
            self.panes[i].detail = DetailState::Preview;
            self.panes[i].detail_ready_at = None;
            let _ = self.load_tx.send(decoder::DecodeRequest {
                pane,
                generation,
                path,
            });
        }
        ctx.request_repaint();
    }

    fn refine_current(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.refinement.take() {
            let pane = result.request.pane.index();
            let ticket_matches = self.panes[pane].detail == DetailState::Queued(result.ticket);
            let current = ticket_matches
                && self.nav.is_current(
                    result.request.pane,
                    result.request.generation,
                    &result.request.path,
                )
                && self.panes[pane].presented.as_ref().is_some_and(|shown| {
                    result.request.matches(
                        result.request.pane,
                        self.nav.generations[pane],
                        &shown.path,
                        shown.stamp,
                        shown.source_size,
                    )
                });
            if ticket_matches {
                self.panes[pane].detail = DetailState::Preview;
            }
            if current {
                match result.pixels {
                    Ok(pixels) => {
                        // The backend limit is checked again at presentation,
                        // in case the window migrated to a different renderer.
                        let edge = ctx.input(|i| i.max_texture_side);
                        if pixels.width.max(pixels.height) > edge {
                            self.panes[pane].detail =
                                DetailState::Limited("PREVIEW / GPU TEXTURE LIMIT".into());
                        } else {
                            let texture = ctx.load_texture(
                                format!("focusview-source-{pane}-{}", result.ticket),
                                ColorImage::from_rgba_unmultiplied(
                                    [pixels.width, pixels.height],
                                    &pixels.rgba,
                                ),
                                TextureOptions::LINEAR,
                            );
                            // Replace pixels only: zoom, pan, selected file and
                            // source geometry remain unchanged (no viewport jump).
                            let shown = self.panes[pane]
                                .presented
                                .as_mut()
                                .expect("validated image");
                            shown.texture = texture;
                            shown.preview_size = [pixels.width, pixels.height];
                            shown.analysis_bitmap = Some(crate::analysis_ui::current::refined(
                                &shown.path,
                                shown.stamp,
                                [pixels.width as u32, pixels.height as u32],
                                pixels.rgba,
                            ));
                            self.panes[pane].detail = DetailState::SourceResolution;
                            tracing::info!(
                                pane,
                                width = pixels.width,
                                height = pixels.height,
                                refinement_ms = result.elapsed_ms,
                                "source-resolution surface committed"
                            );
                        }
                    }
                    Err(error) => {
                        self.panes[pane].detail =
                            DetailState::Limited(format!("PREVIEW / {error}"));
                        tracing::warn!(pane, %error, "source refinement retained preview");
                    }
                }
            }
        }
        if self.folder_loading
            || self
                .panes
                .iter()
                .any(|p| p.loading || matches!(p.detail, DetailState::Queued(_)))
        {
            return;
        }
        let lens_pane = self
            .magnifier
            .filter(|(pane, generation)| {
                self.nav.generations[pane.index()] == *generation
                    && ctx.input(|i| i.pointer.button_down(egui::PointerButton::Middle))
            })
            .map(|(pane, _)| pane);
        let primary_candidate = lens_pane.unwrap_or(self.nav.active);
        let candidates: &[Pane] = if lens_pane.is_none() && self.nav.compare {
            if primary_candidate == Pane::Primary {
                &[Pane::Primary, Pane::Compare]
            } else {
                &[Pane::Compare, Pane::Primary]
            }
        } else if primary_candidate == Pane::Primary {
            &[Pane::Primary]
        } else {
            &[Pane::Compare]
        };
        let Some(full_stage) = self.last_stage else {
            return;
        };
        for &active in candidates {
            let pane = active.index();
            if self.panes[pane].detail != DetailState::Preview || self.panes[pane].view.gliding() {
                continue;
            }
            let Some(ready_at) = self.panes[pane].detail_ready_at else {
                continue;
            };
            if Instant::now() < ready_at {
                ctx.request_repaint_after(ready_at.saturating_duration_since(Instant::now()));
                continue;
            }
            let Some(shown) = &self.panes[pane].presented else {
                continue;
            };
            if !self
                .nav
                .is_current(active, self.nav.generations[pane], &shown.path)
            {
                continue;
            }
            if shown.preview_size == [shown.source_size[0] as usize, shown.source_size[1] as usize]
            {
                self.panes[pane].detail = DetailState::SourceResolution;
                continue;
            }
            let stage = if !self.nav.compare || self.nav.wipe {
                full_stage
            } else {
                Self::split_stage_rect(full_stage, active)
            };
            let orientation = self.orientation.confirmed.get(&shown.path);
            let decoded = orientation.dimensions(shown.preview_size.map(|edge| edge as u32));
            if lens_pane.is_none()
                && !self.panes[pane].view.needs_more_pixels(
                    self.displayed_size(shown),
                    decoded,
                    stage,
                    ctx.pixels_per_point(),
                )
            {
                continue;
            }
            if shown.backend == decoder::DecodeBackend::Portable {
                self.panes[pane].detail =
                    DetailState::Limited("PREVIEW / NATIVE REFINEMENT UNAVAILABLE".into());
                continue;
            }
            let gpu_edge = u32::try_from(ctx.input(|i| i.max_texture_side)).unwrap_or(u32::MAX);
            #[cfg(windows)]
            if let Err(reason) = crate::windows_imaging::full_pixel_bytes(
                shown.source_size[0],
                shown.source_size[1],
                gpu_edge,
            ) {
                self.panes[pane].detail = DetailState::Limited(format!("PREVIEW / {reason}"));
                continue;
            }
            let request = DetailRequest {
                pane: active,
                generation: self.nav.generations[pane],
                path: shown.path.clone(),
                stamp: shown.stamp,
                source_size: shown.source_size,
                gpu_edge,
            };
            self.prefetch.cancel();
            self.panes[pane].detail = match self.refinement.schedule(request) {
                Ok(ticket) => DetailState::Queued(ticket),
                Err(error) => DetailState::Limited(format!("PREVIEW / {error}")),
            };
            return;
        }
    }

    fn poll_decoder(&mut self, ctx: &egui::Context) {
        if self.prefetch.failed() {
            for pane in &mut self.panes {
                if pane.loading {
                    pane.loading = false;
                    pane.provisional = None;
                    pane.message = "IMAGE DECODER UNAVAILABLE".into();
                }
            }
        }
        while let Ok(result) = self.load_rx.try_recv() {
            let preview_first = self.opening.as_ref().is_some_and(|opening| {
                opening.accepts(
                    self.folder_generation,
                    result.pane,
                    result.generation,
                    &result.path,
                )
            });
            if !preview_first
                && !self
                    .nav
                    .is_current(result.pane, result.generation, &result.path)
            {
                continue;
            }

            let pane = result.pane.index();
            if result.provisional {
                if let Ok(frame) = result.frame
                    && !self.panes[pane].presented.as_ref().is_some_and(|shown| {
                        shown.path == result.path && shown.stamp == frame.stamp
                    })
                {
                    let started = Instant::now();
                    self.panes[pane].provisional = Some(Provisional {
                        image: presentation(
                            ctx,
                            result.path,
                            result.generation,
                            pane,
                            &frame,
                            false,
                        ),
                        painted: false,
                    });
                    self.diagnostics.texture_ready(
                        pane,
                        result.generation,
                        true,
                        result.worker_ms,
                        started.elapsed().as_millis() as u64,
                    );
                    tracing::info!(
                        pane,
                        worker_ms = result.worker_ms,
                        "image navigation preview accepted"
                    );
                }
                continue;
            }

            if preview_first {
                if result.frame.is_ok()
                    && let Some((ticket, began)) = self.open_started
                    && ticket == self.folder_generation
                {
                    tracing::info!(
                        folder_generation = ticket,
                        first_preview_ms = began.elapsed().as_millis() as u64,
                        folder_still_indexing = self.folder_loading,
                        "selected file preview decoded"
                    );
                }
                if let Some(ref mut opening) = self.opening {
                    opening.record_preview(result.frame.is_ok());
                }
            }

            self.panes[pane].provisional = None;
            self.panes[pane].loading = false;
            match result.frame {
                Ok(frame) => {
                    self.live_retries[pane] = 0;
                    self.live_retry_at[pane] = None;
                    self.thumbnails.validate(&result.path, frame.stamp);
                    // A cached GPU texture is visually available immediately
                    // and can stay installed if async metadata validation shows
                    // that the exact source is unchanged.
                    let gpu_reused = !self.force_pixels[pane]
                        && self.panes[pane].presented.as_ref().is_some_and(|shown| {
                            shown.path == result.path
                                && shown.stamp == frame.stamp
                                && shown.preview_size[0] >= frame.width
                                && shown.preview_size[1] >= frame.height
                        });
                    let mut texture_allocation_ms = 0;
                    if !gpu_reused {
                        let started = Instant::now();
                        let present = presentation(
                            ctx,
                            result.path.clone(),
                            result.generation,
                            pane,
                            &frame,
                            true,
                        );
                        texture_allocation_ms = started.elapsed().as_millis() as u64;
                        let old = self.panes[pane].presented.replace(present);
                        if let Some(old) = old
                            && old.path != result.path
                            && old.path.parent() == result.path.parent()
                        {
                            self.cache_prior(old);
                        }
                    }
                    if gpu_reused
                        && let Some(shown) = &mut self.panes[pane].presented
                        && (shown.analysis_bitmap.is_none()
                            || shown.preview_size == [frame.width, frame.height])
                    {
                        shown.analysis_bitmap =
                            Some(crate::analysis_ui::current::preview(&result.path, &frame));
                    }
                    self.force_pixels[pane] = false;
                    self.panes[pane].hdr_refused = false;
                    self.panes[pane].message.clear();
                    self.panes[pane].detail = DetailState::Preview;
                    self.panes[pane].detail_ready_at = Some(Instant::now() + SETTLE_DELAY);
                    ctx.request_repaint_after(SETTLE_DELAY);
                    self.diagnostics.texture_ready(
                        pane,
                        result.generation,
                        false,
                        result.worker_ms,
                        texture_allocation_ms,
                    );
                    tracing::info!(
                        pane,
                        cache_hit = result.cache_hit,
                        backend = frame.backend.label(),
                        gpu_reused,
                        worker_ms = result.worker_ms,
                        texture_allocation_ms,
                        "image navigation presentation accepted"
                    );
                    if !self.folder_loading {
                        self.schedule_neighbors(result.pane);
                    }
                    self.queue_animation(
                        ctx,
                        result.pane,
                        result.generation,
                        result.path.clone(),
                        frame.stamp,
                    );
                }
                Err(error) => {
                    if preview_first
                        || self.panes[pane]
                            .presented
                            .as_ref()
                            .is_some_and(|p| !crate::live_folder::same_path(&p.path, &result.path))
                    {
                        self.panes[pane].presented = None;
                    }
                    if self.live_retries[pane] > 0 {
                        self.live_retries[pane] -= 1;
                        self.live_retry_at[pane] =
                            Some(Instant::now() + Duration::from_millis(600));
                        self.panes[pane].hdr_refused = false;
                        self.panes[pane].message =
                            "FILE IS BEING UPDATED · RETRYING (LAST GOOD PIXELS MAY BE SHOWN)"
                                .into();
                        ctx.request_repaint_after(Duration::from_millis(600));
                    } else {
                        self.panes[pane].hdr_refused =
                            error.contains("HDR") || error.contains("PQ ");
                        self.panes[pane].message = format!("IMAGE ERROR: {error} · F5 TO RETRY");
                    }
                    tracing::warn!(pane = ?result.pane, %error, "decoder error");
                }
            }
            self.finish_open_if_settled();
        }
    }

    fn pick_file(&mut self) {
        let mut dialog = native_file_dialog()
            .add_filter("Images, video and audio", catalog::SUPPORTED_EXTENSIONS);
        if let Some(directory) = &self.preferences.last_directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_target(&path);
        }
    }
    fn pick_folder(&mut self) {
        let mut dialog = native_file_dialog();
        if let Some(directory) = &self.preferences.last_directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some(path) = dialog.pick_folder() {
            self.open_target(&path);
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        #[cfg(windows)]
        {
            self.media_overlays
                .fullscreen_hud
                .record_activity(Instant::now());
            if !self.fullscreen {
                self.media_overlays
                    .fullscreen_hud
                    .cursor_guard
                    .set_hidden(false);
            }
        }
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::Fullscreen(self.fullscreen),
        );
    }

    fn active_stage_rect(&self, _ctx: &egui::Context) -> Option<Rect> {
        let bounds = self.last_stage?;
        if !self.nav.compare || self.nav.wipe {
            return Some(bounds);
        }
        Some(Self::split_stage_rect(bounds, self.nav.active))
    }

    fn split_stage_rect(bounds: Rect, pane: Pane) -> Rect {
        let midpoint = bounds.center().x;
        match pane {
            Pane::Primary => Rect::from_min_max(bounds.min, pos2(midpoint, bounds.bottom())),
            Pane::Compare => Rect::from_min_max(
                pos2((midpoint + 1.).min(bounds.right()), bounds.top()),
                bounds.max,
            ),
        }
    }

    pub(super) fn media_playback_active(&mut self) -> bool {
        self.preferences.media_playback_enabled && self.components.media_status().is_installed()
    }

    pub(super) fn sync_browser_media_gate(&mut self) {
        let allow = self.media_playback_active();
        if self.browser.allow_media != allow {
            self.browser.allow_media = allow;
            self.browser.rebuild_if_changed();
        }
    }

    pub(super) fn handle_media_playback_toggled(&mut self, ctx: &egui::Context) {
        self.sync_browser_media_gate();
        #[cfg(windows)]
        {
            if !self.preferences.media_playback_enabled {
                self.media_overlays.close_interactive();
                self.audio_queue = None;
                self.system_media.clear();
                self.videos = [None, None];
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
            } else {
                self.activate_waiting_media_sessions();
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn sync_quickview_service(&mut self, ctx: &egui::Context) {
        let allow_media = self.media_playback_active();
        #[cfg(windows)]
        let preview_is_media = self.quicklook_preview
            && (self.videos[Pane::Primary.index()].is_some()
                || self
                    .nav
                    .selected_path(Pane::Primary)
                    .is_some_and(|p| crate::m5_formats::playback(p))
                || self
                    .opening
                    .as_ref()
                    .is_some_and(|o| crate::m5_formats::playback(&o.requested_path)));
        #[cfg(not(windows))]
        let preview_is_media = false;
        #[cfg(windows)]
        let main_hwnd = self.main_hwnd.unwrap_or(0) as isize;
        #[cfg(not(windows))]
        let main_hwnd = 0;
        self.quicklook.sync(
            ctx,
            crate::quicklook::QuickViewSync {
                enabled: self.preferences.quicklook_enabled,
                tray_visible: self.in_tray,
                allow_media,
                hold_space: self.preferences.quickview_hold_space,
                preview_active: self.quicklook_preview,
                preview_is_media,
                main_hwnd,
            },
        );
    }

    pub(super) fn hide_to_tray(&mut self, ctx: &egui::Context) {
        let was_quickview = self.quicklook_preview;
        let was_visible_app = !was_quickview && !self.in_tray;
        #[cfg(windows)]
        if was_visible_app && let Some(hwnd) = self.main_hwnd {
            self.saved_bounds_before_quicklook = crate::quicklook::capture_window_bounds(hwnd);
        }
        let anchor = if was_quickview {
            self.quickview_anchor_hwnd
        } else {
            0
        };
        self.quickview_anchor_hwnd = 0;
        self.pending_quickview_show = None;
        self.pending_app_restore = None;
        self.quicklook_preview = false;
        self.in_tray = true;
        self.quicklook.set_preview_state(false, false);
        #[cfg(windows)]
        if let Some(hwnd) = self.main_hwnd {
            crate::quicklook::hide_window_to_tray(hwnd, anchor);
        }
        #[cfg(not(windows))]
        let _ = anchor;
        if self.fullscreen {
            self.fullscreen = false;
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::Fullscreen(false),
            );
        }
        self.settings_window.visible = false;
        self.shortcut_reference.visible = false;
        self.editor = None;
        #[cfg(windows)]
        {
            self.always_on_top = false;
            self.media_overlays.close_interactive();
            self.media_overlays.osd.clear();
            self.media_overlays
                .fullscreen_hud
                .cursor_guard
                .set_hidden(false);
            self.audio_queue = None;
            self.system_media.clear();
            self.videos = [None, None];
        }
        for pane in [Pane::Primary, Pane::Compare] {
            self.cancel_animation(pane);
            self.panes[pane.index()] = PaneSurface::default();
        }
        // Reset folder session so reopening FocusView from the tray shows the clean
        // welcome / Drag and Drop / Browse screen with zero stale media memory.
        self.nav = Navigation::default();
        self.browser.clear_session();
        self.monitor.set_directory(None);
        self.opening = None;
        self.folder_loading = false;
        self.folder_generation = self.folder_generation.wrapping_add(1).max(1);
        self.folder_ticket
            .store(self.folder_generation, Ordering::Release);
        self.recent_gpu.clear();
        self.thumbnails.reset();
        self.invalidate_refinement();
        self.prefetch.cancel();
        if self
            .settings
            .as_ref()
            .is_some_and(|s| s.loaded && !s.readonly && !s.closing)
        {
            let snapshot = self.settings_snapshot();
            let _ = self.settings.as_mut().unwrap().queue_if_changed(snapshot);
        }
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal),
        );
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::Visible(false),
        );
        self.sync_quickview_service(ctx);
        ctx.request_repaint();
    }

    pub(super) fn promote_quicklook_to_app(&mut self, ctx: &egui::Context) {
        if let Some((explorer, filmstrip, info)) = self.saved_chrome_before_quicklook.take() {
            self.explorer = explorer;
            self.filmstrip = filmstrip;
            self.info = info;
        }
        let was_in_tray = self.in_tray;
        let saved_bounds = self.saved_bounds_before_quicklook.take();
        #[cfg(windows)]
        let target_bounds =
            crate::quicklook::normal_restore_bounds(self.main_hwnd.unwrap_or(0), saved_bounds);
        #[cfg(not(windows))]
        let target_bounds = saved_bounds;
        self.quickview_anchor_hwnd = 0;
        self.pending_quickview_show = None;
        self.quicklook_preview = false;
        self.in_tray = false;
        self.quicklook.set_preview_state(false, false);
        #[cfg(windows)]
        let keep_on_top = self.always_on_top;
        #[cfg(not(windows))]
        let keep_on_top = false;
        let level = if keep_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::WindowLevel(level),
        );
        if let Some((_, _, _, _, true)) = target_bounds {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::Maximized(true),
            );
        } else if let Some((x, y, w, h, false)) = target_bounds {
            let ppp = ctx.pixels_per_point().max(0.25);
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::Maximized(false),
            );
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::InnerSize(vec2(w as f32 / ppp, h as f32 / ppp)),
            );
            ctx.send_viewport_cmd_to(
                egui::ViewportId::ROOT,
                egui::ViewportCommand::OuterPosition(pos2(x as f32 / ppp, y as f32 / ppp)),
            );
        }
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        #[cfg(windows)]
        if was_in_tray {
            // Defer Win32 ShowWindow/SetForegroundWindow until after `eframe` processes
            // `Visible(true)` so `winit`/`egui` cleanly receive `WindowEvent::Focused(true)`.
            self.pending_app_restore = Some((target_bounds, keep_on_top));
        } else if let Some(hwnd) = self.main_hwnd {
            crate::quicklook::restore_window_from_quickview(hwnd, target_bounds, keep_on_top);
        }
        #[cfg(not(windows))]
        let _ = (was_in_tray, target_bounds);
        ctx.request_repaint();
    }

    pub(super) fn poll_quicklook(&mut self, ctx: &egui::Context) {
        if self.close_intent.requested() {
            return;
        }
        #[cfg(windows)]
        if let Some(rx) = &self.tray_handoff {
            rx.set_in_tray(self.in_tray);
            if let Some(req) = rx.take_pending() {
                if req.quit {
                    self.explicit_quit = true;
                    self.in_tray = false;
                    self.request_window_close(ctx);
                    return;
                }
                self.promote_quicklook_to_app(ctx);
                if let Some(path) = req.path {
                    self.open_target(&path);
                }
                return;
            }
        }
        self.sync_quickview_service(ctx);
        for event in self.quicklook.drain() {
            match event {
                crate::quicklook::QuickLookEvent::TogglePreview(path, anchor_hwnd) => {
                    let same_active = !self.in_tray
                        && self.quicklook_preview
                        && self
                            .nav
                            .selected_path(Pane::Primary)
                            .is_some_and(|cur| crate::live_folder::same_path(cur, &path));
                    if same_active {
                        self.hide_to_tray(ctx);
                    } else {
                        let was_in_tray = self.in_tray;
                        if !self.quicklook_preview {
                            self.saved_chrome_before_quicklook =
                                Some((self.explorer, self.filmstrip, self.info));
                            // Only capture normal window bounds when FocusView was actually
                            // visible as a full app window — never overwrite saved normal
                            // bounds while hidden in tray or already in QuickView.
                            #[cfg(windows)]
                            if !was_in_tray && let Some(hwnd) = self.main_hwnd {
                                self.saved_bounds_before_quicklook =
                                    crate::quicklook::capture_window_bounds(hwnd);
                            }
                        }
                        self.settings_window.visible = false;
                        self.shortcut_reference.visible = false;
                        self.explorer = false;
                        self.filmstrip = false;
                        self.info = false;
                        self.nav.compare = false;
                        self.quicklook_preview = true;
                        self.quickview_anchor_hwnd = anchor_hwnd;
                        self.pending_app_restore = None;
                        self.in_tray = false;
                        self.quicklook
                            .set_preview_state(true, crate::m5_formats::playback(&path));
                        self.open_target(&path);
                        #[cfg(windows)]
                        let applied_rect = if was_in_tray {
                            // Compute geometry read-only first and let `winit` apply `Visible(true)`
                            // cleanly before Win32 `SetForegroundWindow` runs on the first visible
                            // UI frame (prevents re-entrant `WM_SETFOCUS` loss during logic-only).
                            self.pending_quickview_show = Some(anchor_hwnd);
                            crate::quicklook::quickview_target_rect(anchor_hwnd)
                        } else {
                            self.pending_quickview_show = None;
                            self.main_hwnd.and_then(|hwnd| {
                                crate::quicklook::position_and_show_quickview(hwnd, anchor_hwnd)
                            })
                        };
                        #[cfg(not(windows))]
                        let applied_rect: Option<(i32, i32, i32, i32)> = {
                            let _ = was_in_tray;
                            None
                        };
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Maximized(false),
                        );
                        if let Some((x, y, w, h)) = applied_rect {
                            let ppp = ctx.pixels_per_point().max(0.25);
                            ctx.send_viewport_cmd_to(
                                egui::ViewportId::ROOT,
                                egui::ViewportCommand::InnerSize(vec2(
                                    w as f32 / ppp,
                                    h as f32 / ppp,
                                )),
                            );
                            ctx.send_viewport_cmd_to(
                                egui::ViewportId::ROOT,
                                egui::ViewportCommand::OuterPosition(pos2(
                                    x as f32 / ppp,
                                    y as f32 / ppp,
                                )),
                            );
                        }
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop),
                        );
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Visible(true),
                        );
                        ctx.send_viewport_cmd_to(
                            egui::ViewportId::ROOT,
                            egui::ViewportCommand::Focus,
                        );
                        ctx.request_repaint();
                    }
                }
                crate::quicklook::QuickLookEvent::DismissPreview => {
                    if self.quicklook_preview {
                        self.hide_to_tray(ctx);
                    }
                }
                crate::quicklook::QuickLookEvent::RestoreApp => {
                    self.promote_quicklook_to_app(ctx);
                }
                crate::quicklook::QuickLookEvent::ToggleQuickLookEnabled => {
                    self.preferences.quicklook_enabled = !self.preferences.quicklook_enabled;
                    if !self.preferences.quicklook_enabled && self.in_tray {
                        self.promote_quicklook_to_app(ctx);
                    }
                }
                crate::quicklook::QuickLookEvent::QuitApp => {
                    self.explicit_quit = true;
                    self.in_tray = false;
                    self.request_window_close(ctx);
                }
            }
        }
        // Fail-safe for "Hold Space for QuickView": dismiss if the hook cleared the hold flag.
        if self.quicklook_preview && self.preferences.quickview_hold_space {
            if !crate::quicklook::is_hold_session_active() {
                self.hide_to_tray(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(35));
            }
        }
    }

    fn explorer_panel(&mut self, ui: &mut Ui) {
        self.sync_browser_media_gate();
        if !self.explorer {
            self.browser.cancel_address_edit();
            return;
        }
        let ai_drop_active = self.agent.visible && !self.agent.is_busy();
        let (actions, bounds) = browser_ui::explorer(
            ui,
            &mut self.browser,
            &self.nav,
            &mut self.thumbnails,
            &mut self.preferences,
            self.folder_loading,
            ai_drop_active,
        );
        let grip_bounds = Rect::from_min_max(
            pos2(bounds.right() - 10., bounds.top()),
            bounds.right_bottom(),
        );
        let grip = ui.interact(
            grip_bounds,
            browser_ui::explorer_resize_id(),
            Sense::click_and_drag(),
        );
        if grip.has_focus() {
            ui.painter().vline(
                bounds.right() - 1.,
                bounds.y_range(),
                Stroke::new(2., CREAM),
            );
        }
        if let Some(width) = self.resized_panel_width(
            grip,
            bounds.width(),
            browser_ui::EXPLORER_MIN_WIDTH..=browser_ui::EXPLORER_MAX_WIDTH,
            1.,
            "Resize Explorer panel",
        ) {
            self.preferences.explorer_width = width;
        }
        for action in actions {
            self.browse_action(action);
        }
    }

    fn filmstrip_panel(&mut self, ui: &mut Ui) {
        self.sync_browser_media_gate();
        if !self.filmstrip {
            return;
        }
        let ai_drop_active = self.agent.visible && !self.agent.is_busy();
        for action in browser_ui::filmstrip(
            ui,
            &mut self.browser,
            &self.nav,
            &mut self.thumbnails,
            &mut self.preferences,
            self.folder_loading,
            ai_drop_active,
        ) {
            self.browse_action(action);
        }
    }

    #[cfg(windows)]
    fn finish_thumbnail_drag(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Some((path, drag)) = self.thumbnail_drag.take() else {
            return;
        };
        ctx.stop_dragging();
        if self.viewer_dialog_blocked(ctx) {
            return;
        }
        match drag {
            browser_ui::FileDrag::Released(point) => {
                self.agent.attach_thumbnail_at(ctx, point, &path);
            }
            browser_ui::FileDrag::Native => {
                self.stage_drag = None;
                self.agent.set_internal_drag_highlight(false, false);
                if let Ok(handle) = frame.window_handle()
                    && let RawWindowHandle::Win32(handle) = handle.as_raw()
                    && let Err(error) =
                        crate::thumbnail_drag::start(handle.hwnd.get() as usize, &path)
                {
                    self.global_message = format!("Could not drag the image: {error}");
                }
            }
        }
        ctx.request_repaint();
    }

    fn paint_image(
        &mut self,
        ui: &Ui,
        pane: Pane,
        bounds: Rect,
        clip: Rect,
        ppp: f32,
    ) -> Option<Rect> {
        let painter = ui.painter().with_clip_rect(clip);
        let stage = self.last_stage.unwrap_or(bounds);
        let surface = &self.panes[pane.index()];
        if self
            .nav
            .selected_path(pane)
            .is_some_and(|p| crate::m5_formats::audio(p))
            || (pane == Pane::Primary
                && self
                    .opening
                    .as_ref()
                    .is_some_and(|o| crate::m5_formats::audio(&o.requested_path)))
        {
            painter.rect_filled(bounds, 0., BG);
            return None;
        }
        let provisional = surface
            .provisional
            .as_ref()
            .filter(|_| surface.loading)
            .map(|preview| &preview.image);
        let visible = provisional.or(surface.presented.as_ref());
        let current = visible.is_some_and(|pic| {
            self.nav.selected_path(pane) == Some(&pic.path)
                || (pane == Pane::Primary
                    && self
                        .opening
                        .as_ref()
                        .is_some_and(|open| open.requested_path == pic.path))
        });
        let video_error = self.primary_video_error().is_some();
        if self.primary_video_visible() && surface.presented.is_some() {
            painter.rect_filled(stage, 0., Color32::BLACK);
        } else {
            // The pinned Wipe stage uses the XAML matte for both stills.
            let still_presented =
                !self.nav.wipe && visible.is_some() && self.animations[pane.index()].is_none();
            self.canvas.paint(&painter, stage, still_presented);
        }
        let image_rect = if let Some(pic) = visible {
            let rect = surface
                .view
                .image_rect(self.displayed_size(pic), bounds, ppp);
            painter.add(egui::Shape::mesh(orientation::image_mesh(
                pic.texture.id(),
                rect,
                self.orientation.confirmed.get(&pic.path),
            )));
            if current && (!surface.loading || provisional.is_some()) && rect.intersects(clip) {
                self.diagnostics.painted(
                    pane.index(),
                    self.nav.generations[pane.index()],
                    &pic.path,
                    pic.preview_size,
                    pic.source_size,
                    provisional.is_some(),
                );
            }
            provisional.is_none().then_some(rect)
        } else {
            if !video_error
                && let Some(label) = empty_pane_label(surface.loading, !surface.message.is_empty())
            {
                painter.text(
                    bounds.center(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(14.0),
                    self.canvas.foreground(),
                );
            }
            None
        };
        let mut dismiss_pane_message = false;
        if !video_error && !surface.message.is_empty() {
            let msg = &surface.message;
            let max_w = (bounds.width() - 24.0).max(80.0);
            let galley = ui.painter().layout(
                msg.clone(),
                FontId::monospace(11.0),
                ACCENT,
                (max_w - 34.0).max(40.0),
            );
            let pill_w = (galley.size().x + 36.0).min(max_w);
            let pill_h = (galley.size().y + 10.0).max(24.0);
            let pill_rect = Rect::from_min_size(
                pos2(bounds.left() + 12.0, bounds.bottom() - pill_h - 8.0),
                vec2(pill_w, pill_h),
            );
            painter.rect_filled(pill_rect, 5.0, PANEL);
            painter.rect_stroke(
                pill_rect,
                5.0,
                Stroke::new(1.0, crate::ui_chrome::ACCENT_HAIRLINE),
                egui::StrokeKind::Inside,
            );
            let text_pos = pos2(
                pill_rect.left() + 8.0,
                pill_rect.center().y - galley.size().y * 0.5,
            );
            painter
                .with_clip_rect(
                    Rect::from_min_max(
                        pill_rect.min,
                        pos2(pill_rect.right() - 24.0, pill_rect.bottom()),
                    )
                    .intersect(bounds),
                )
                .galley(text_pos, galley, ACCENT);
            let close_rect = Rect::from_center_size(
                pos2(pill_rect.right() - 12.0, pill_rect.center().y),
                vec2(20.0, 20.0),
            );
            let close_resp = ui
                .interact(
                    close_rect,
                    ui.make_persistent_id(("pane-error-dismiss", pane.index())),
                    Sense::click(),
                )
                .on_hover_text("Dismiss message");
            if close_resp.hovered() {
                painter.rect_filled(close_rect, 3.0, crate::ui_chrome::SURFACE_HOVER);
            }
            crate::ui_chrome::icons::paint(
                &painter,
                close_rect,
                9.0,
                crate::ui_chrome::Icon::Close,
                if close_resp.hovered() {
                    CREAM
                } else {
                    crate::ui_chrome::TEXT_MUTED
                },
            );
            if close_resp.clicked() {
                dismiss_pane_message = true;
            }
        }
        let displayed_provisional = provisional.is_some();
        let i = pane.index();
        if dismiss_pane_message {
            self.panes[i].message.clear();
            ui.ctx().request_repaint();
        }
        if displayed_provisional && let Some(preview) = &mut self.panes[i].provisional {
            preview.painted = true;
        }
        let generation = self.nav.generations[i];
        if current && self.panes[i].painted_generation != Some(generation) {
            self.panes[i].painted_generation = Some(generation);
            if self.held_navigation.active() {
                ui.ctx().request_repaint();
            }
        }
        image_rect
    }

    fn image_pane_id(pane: Pane) -> egui::Id {
        egui::Id::new(("focusview-image-pane", pane))
    }

    fn image_stage_focus_id(&self) -> egui::Id {
        if self.nav.wipe {
            egui::Id::new("focusview-image-wipe")
        } else {
            Self::image_pane_id(self.nav.active)
        }
    }

    fn stage_interaction(&mut self, ui: &Ui, pane: Pane, viewport: Rect) -> egui::Response {
        let annotating = self.agent.visible
            && self.editor.is_none()
            && !self.quicklook_preview
            && !self.nav.compare
            && pane == Pane::Primary
            && self.ai_workspace.annotate_tool.is_some();
        let response = ui.interact(
            viewport,
            Self::image_pane_id(pane),
            if annotating {
                Sense::hover()
            } else {
                Sense::click_and_drag()
            },
        );
        self.accessible_pane(&response, pane);
        if !annotating {
            self.image_context_menu(&response, pane);
        }
        let source = self.panes[pane.index()]
            .presented
            .as_ref()
            .map(|p| self.displayed_size(p));
        if let Some(source) = source {
            let ppp = ui.ctx().pixels_per_point();
            let display = self.panes[pane.index()]
                .view
                .display_size(source, viewport, ppp);
            let can_pan = display.x > viewport.width() + 1.0 || display.y > viewport.height() + 1.0;
            let force_drag = ui.ctx().input(|i| i.modifiers.alt || i.modifiers.shift);
            let allow_stage_drag = !annotating
                && self.agent.visible
                && !self.agent.is_busy()
                && !self.viewer_dialog_blocked(ui.ctx())
                && !egui::Popup::is_any_open(ui.ctx())
                && (!can_pan || force_drag);
            if allow_stage_drag
                && self.stage_drag.is_none()
                && response.is_pointer_button_down_on()
                && ui.ctx().input(|i| i.pointer.primary_pressed())
                && let Some(start) = ui.ctx().input(|i| i.pointer.interact_pos())
                && let Some(path) = self
                    .nav
                    .selected_path(pane)
                    .filter(|p| crate::m5_formats::image(p))
                    .cloned()
            {
                let (texture, aspect) = self.panes[pane.index()]
                    .presented
                    .as_ref()
                    .map(|p| {
                        let sz = self.displayed_size(p);
                        (
                            Some(p.texture.id()),
                            (sz[0] as f32 / sz[1].max(1) as f32).clamp(0.35, 3.0),
                        )
                    })
                    .unwrap_or((None, 1.0));
                self.stage_drag = Some(StageImageDrag {
                    paths: vec![path],
                    texture,
                    aspect,
                    start,
                    moved: false,
                });
            }
            if !annotating
                && self.stage_drag.is_none()
                && let Some(delta) = self.stage_pan_delta(&response, pane)
            {
                self.panes[pane.index()]
                    .view
                    .pan_by(delta, source, viewport, ppp);
                self.sync_view();
            }
            let (step, zoom) = self.stage_wheel(&response);
            if step != 0 {
                self.nav.activate(pane);
                self.move_active(step);
            } else if let Some(factor) = zoom {
                self.nav.activate(pane);
                let anchor = response.hover_pos().unwrap_or_else(|| viewport.center());
                self.zoom_active(ui.ctx(), factor, Some(anchor), Some(viewport));
            }
        }
        response
    }

    fn stage_wheel(&mut self, response: &egui::Response) -> (isize, Option<f32>) {
        if !response.hovered()
            || response
                .ctx
                .input(|i| i.pointer.button_down(egui::PointerButton::Middle))
        {
            return (0, None);
        }
        let (step, zoom) = response.ctx.input(|input| {
            if input.modifiers.ctrl {
                let factor = input.zoom_delta();
                return (0, (factor != 1.0).then_some(factor));
            }
            if !self.preferences.wheel_navigates {
                return (0, wheel_zoom_factor(input.smooth_scroll_delta.y));
            }
            // Keep every wheel step, with one latest-selection request per frame.
            let steps = input.raw.events.iter().fold(0, |steps, event| match event {
                egui::Event::MouseWheel { delta, .. } if delta.y > 0.01 => steps - 1,
                egui::Event::MouseWheel { delta, .. } if delta.y < -0.01 => steps + 1,
                _ => steps,
            });
            (steps, None)
        });
        if step != 0 {
            let frame = response.ctx.cumulative_frame_nr();
            if self.wheel_navigation_frame == Some(frame) {
                return (0, None);
            }
            self.wheel_navigation_frame = Some(frame);
        }
        (step, zoom)
    }

    fn paint_pane(&mut self, ui: &mut Ui, pane: Pane, bounds: Rect) {
        #[cfg(windows)]
        if self.paint_media_stage(ui, pane, bounds) {
            return;
        }
        let response = self.stage_interaction(ui, pane, bounds);
        let image = self.paint_image(ui, pane, bounds, bounds, ui.ctx().pixels_per_point());
        if pane == Pane::Primary
            && let Some(image) = image
        {
            self.paint_and_interact_ai_annotations(ui, image);
            self.sample_color(&response, image, bounds);
        }
        self.paint_magnifier(&response, pane, image, bounds);
        if self.nav.compare && !self.preferences.compare_active_frame && response.has_focus() {
            ui.painter().with_clip_rect(bounds).rect_stroke(
                bounds,
                0.,
                Stroke::new(1., QUIET),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn paint_wipe(&mut self, ui: &Ui, bounds: Rect) {
        let x = bounds.left() + self.nav.wipe_fraction * bounds.width();
        let response = ui.interact(bounds, self.image_stage_focus_id(), Sense::click_and_drag());
        self.accessible_wipe(&response);
        self.image_context_menu(&response, self.nav.active);
        let handle = Rect::from_min_size(
            pos2((x - 16.).max(bounds.left()), bounds.top()),
            vec2(32., bounds.height()),
        )
        .intersect(bounds);
        let divider = ui
            .interact(
                handle,
                crate::ui_accessibility::wipe_divider_id(),
                Sense::click_and_drag(),
            )
            .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal)
            .on_hover_text("Move compare wipe with Left and Right Arrow");
        self.wipe_divider(&divider, bounds);
        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            self.nav.activate(if pointer.x <= x {
                Pane::Primary
            } else {
                Pane::Compare
            });
        }
        let pane = self.nav.active.index();
        let can_pan = self.panes[pane]
            .presented
            .as_ref()
            .map(|p| {
                let sz = self.displayed_size(p);
                let disp =
                    self.panes[pane]
                        .view
                        .display_size(sz, bounds, ui.ctx().pixels_per_point());
                disp.x > bounds.width() + 1.0 || disp.y > bounds.height() + 1.0
            })
            .unwrap_or(false);
        let force_drag = ui.ctx().input(|i| i.modifiers.alt || i.modifiers.shift);
        if self.agent.visible
            && !self.agent.is_busy()
            && !self.viewer_dialog_blocked(ui.ctx())
            && !egui::Popup::is_any_open(ui.ctx())
            && (!can_pan || force_drag)
            && self.stage_drag.is_none()
            && response.is_pointer_button_down_on()
            && ui.ctx().input(|i| i.pointer.primary_pressed())
            && let Some(start) = ui.ctx().input(|i| i.pointer.interact_pos())
        {
            let target_pane = if start.x <= x {
                Pane::Primary
            } else {
                Pane::Compare
            };
            if let Some(path) = self
                .nav
                .selected_path(target_pane)
                .filter(|p| crate::m5_formats::image(p))
                .cloned()
            {
                let (texture, aspect) = self.panes[target_pane.index()]
                    .presented
                    .as_ref()
                    .map(|p| {
                        let sz = self.displayed_size(p);
                        (
                            Some(p.texture.id()),
                            (sz[0] as f32 / sz[1].max(1) as f32).clamp(0.35, 3.0),
                        )
                    })
                    .unwrap_or((None, 1.0));
                self.stage_drag = Some(StageImageDrag {
                    paths: vec![path],
                    texture,
                    aspect,
                    start,
                    moved: false,
                });
            }
        }
        if self.stage_drag.is_none()
            && response.dragged_by(egui::PointerButton::Primary)
            && let Some(source) = self.panes[pane]
                .presented
                .as_ref()
                .map(|p| self.displayed_size(p))
        {
            self.panes[pane].view.pan_by(
                response.drag_delta(),
                source,
                bounds,
                ui.ctx().pixels_per_point(),
            );
            self.sync_view();
        }
        let (step, zoom) = self.stage_wheel(&response);
        if step != 0 {
            self.move_active(step);
        }
        if let Some(factor) = zoom
            && self.panes[0].presented.is_some()
        {
            self.nav.activate(Pane::Primary);
            self.zoom_active(ui.ctx(), factor, response.hover_pos(), Some(bounds));
        }
        let split = bounds.left() + self.nav.wipe_fraction * bounds.width();
        let primary_image = self.paint_image(
            ui,
            Pane::Primary,
            bounds,
            bounds,
            ui.ctx().pixels_per_point(),
        );
        if let Some(image) = primary_image {
            let primary_clip = Rect::from_min_max(bounds.min, pos2(split - 16., bounds.bottom()));
            self.sample_color(&response, image, primary_clip);
        }
        let right_clip = Rect::from_min_max(pos2(split, bounds.top()), bounds.max);
        let right_image = self.paint_image(
            ui,
            Pane::Compare,
            bounds,
            right_clip,
            ui.ctx().pixels_per_point(),
        );
        let left_clip = Rect::from_min_max(bounds.min, pos2(split, bounds.bottom()));
        self.paint_magnifier(&response, Pane::Primary, primary_image, left_clip);
        self.paint_magnifier(&response, Pane::Compare, right_image, right_clip);
        let painter = ui.painter().with_clip_rect(bounds);
        if self.nav.active == Pane::Primary {
            painter.rect_stroke(
                bounds,
                0.,
                Stroke::new(1., Color32::from_gray(142)),
                egui::StrokeKind::Inside,
            );
        }
        painter.line_segment(
            [pos2(split, bounds.top()), pos2(split, bounds.bottom())],
            Stroke::new(2.0, ACCENT.gamma_multiply(0.9)),
        );
        if divider.has_focus() {
            painter.line_segment(
                [
                    pos2(split, bounds.center().y - 8.),
                    pos2(split, bounds.center().y + 8.),
                ],
                Stroke::new(2., CREAM),
            );
        }
    }

    fn update_stage_drag(&mut self, ctx: &egui::Context) {
        if self.stage_drag.is_none() {
            self.agent.set_internal_drag_highlight(false, false);
            return;
        }
        let (pointer, down, cancelled) = ctx.input(|i| {
            (
                i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
                i.pointer.primary_down(),
                i.key_pressed(Key::Escape),
            )
        });
        if cancelled
            || !self.agent.visible
            || self.agent.is_busy()
            || self.viewer_dialog_blocked(ctx)
        {
            self.stage_drag = None;
            self.agent.set_internal_drag_highlight(false, false);
            return;
        }
        if let Some(pos) = pointer
            && let Some(drag) = self.stage_drag.as_mut()
            && pos.distance_sq(drag.start) > 36.0
        {
            drag.moved = true;
        }
        if !down {
            let finished = self.stage_drag.take().expect("stage drag present");
            self.agent.set_internal_drag_highlight(false, false);
            if finished.moved
                && let Some(pos) = pointer
                && self
                    .agent
                    .attach_dragged_images_at(ctx, pos, &finished.paths)
            {
                #[cfg(windows)]
                {
                    self.thumbnail_drag = None;
                }
            }
            ctx.request_repaint();
            return;
        }
        let (moved, paths, texture, aspect) = {
            let drag = self.stage_drag.as_ref().expect("stage drag present");
            (drag.moved, drag.paths.clone(), drag.texture, drag.aspect)
        };
        if !moved || paths.is_empty() {
            self.agent.set_internal_drag_highlight(false, false);
            return;
        }
        let over_chat = pointer.is_some_and(|p| self.agent.contains_drop_point(ctx, p));
        self.agent.set_internal_drag_highlight(true, over_chat);
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(pos) = pointer {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::new("focusview-stage-drag-ghost"),
            ));
            let count = paths.len();
            let title = if count > 1 {
                format!("{count} images")
            } else {
                paths[0]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            };
            let caption = match (over_chat, count > 1) {
                (true, true) => format!("Drop {count} images to attach"),
                (true, false) => "Drop to attach".into(),
                (false, true) => format!("Drag {count} images to AI chat"),
                (false, false) => "Drag to AI chat".into(),
            };
            let card_size = vec2(204., 48.);
            let content = ctx.content_rect();
            let raw_min = pos + vec2(14., 14.);
            let clamped_x = raw_min.x.clamp(
                content.left() + 8.,
                (content.right() - card_size.x - 8.).max(content.left() + 8.),
            );
            let clamped_y = raw_min.y.clamp(
                content.top() + 8.,
                (content.bottom() - card_size.y - 8.).max(content.top() + 8.),
            );
            let card_rect = Rect::from_min_size(pos2(clamped_x, clamped_y), card_size);
            painter.rect_filled(card_rect, 6., PANEL);
            painter.rect_stroke(
                card_rect,
                6.,
                Stroke::new(
                    1.,
                    if over_chat {
                        ACCENT
                    } else {
                        crate::ui_chrome::BORDER
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let thumb_box = Rect::from_min_size(card_rect.min + vec2(6., 6.), vec2(36., 36.));
            painter.rect_filled(thumb_box, 4., BG);
            if let Some(tex) = texture {
                let (tw, th) = if aspect >= 1.0 {
                    (36., (36. / aspect).max(12.))
                } else {
                    ((36. * aspect).max(12.), 36.)
                };
                let draw_rect = Rect::from_center_size(thumb_box.center(), vec2(tw, th));
                painter.image(
                    tex,
                    draw_rect,
                    Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
            if count > 1 {
                let badge_c = pos2(thumb_box.right() - 4., thumb_box.top() + 4.);
                painter.circle_filled(badge_c, 8., ACCENT);
                painter.text(
                    badge_c,
                    Align2::CENTER_CENTER,
                    count.to_string(),
                    FontId::proportional(9.5),
                    BG,
                );
            }
            let text_left = thumb_box.right() + 8.;
            let max_text = (card_rect.right() - text_left - 8.).max(24.);
            let mut title_job = egui::text::LayoutJob::single_section(
                title,
                egui::TextFormat::simple(FontId::proportional(11.), CREAM),
            );
            title_job.wrap = egui::text::TextWrapping {
                max_width: max_text,
                max_rows: 1,
                break_anywhere: true,
                overflow_character: Some('…'),
            };
            let title_galley = ctx.fonts_mut(|f| f.layout_job(title_job));
            painter.galley(pos2(text_left, card_rect.top() + 8.), title_galley, CREAM);
            painter.text(
                pos2(text_left, card_rect.bottom() - 10.),
                Align2::LEFT_BOTTOM,
                caption,
                FontId::proportional(9.5),
                if over_chat {
                    ACCENT
                } else {
                    crate::ui_chrome::TEXT_SECONDARY
                },
            );
        }
        ctx.request_repaint();
    }

    fn stage(&mut self, ui: &mut Ui) {
        if ui.input(|i| {
            !i.pointer.button_down(egui::PointerButton::Middle)
                || i.pointer.button_pressed(egui::PointerButton::Middle)
                || !i.focused
        }) || self.viewer_keyboard_blocked(ui.ctx())
        {
            self.magnifier = None;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let (stage, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                self.stage_pixels_per_point = ui.ctx().pixels_per_point();
                if self.last_stage.replace(stage) != Some(stage)
                    && self.panes[self.nav.active.index()].detail == DetailState::Preview
                {
                    ui.ctx().request_repaint();
                }
                let stage_mode = self.effective_stage_mode();
                if stage_mode == crate::ai_workspace::StageMode::Folder {
                    self.paint_folder_workspace(ui, stage);
                } else if self.nav.files.is_empty()
                    && !self.folder_loading
                    && !self.panes[0].loading
                    && self.panes[0].message.is_empty()
                {
                    self.welcome(ui, stage);
                } else if self.nav.compare && self.nav.wipe {
                    self.paint_wipe(ui, stage);
                } else if self.nav.compare {
                    let left = Self::split_stage_rect(stage, Pane::Primary);
                    let right = Self::split_stage_rect(stage, Pane::Compare);
                    self.paint_pane(ui, Pane::Primary, left);
                    self.paint_pane(ui, Pane::Compare, right);
                    ui.painter().vline(
                        (left.right() + right.left()) / 2.,
                        stage.y_range(),
                        Stroke::new(1., DIVIDER),
                    );
                    if self.preferences.compare_active_frame {
                        let frame_rect = if self.nav.linked {
                            stage
                        } else if self.nav.active == Pane::Primary {
                            left
                        } else {
                            right
                        };
                        ui.painter().with_clip_rect(stage).rect_stroke(
                            frame_rect,
                            0.,
                            Stroke::new(1., ACCENT),
                            egui::StrokeKind::Inside,
                        );
                    }
                } else {
                    self.paint_pane(ui, Pane::Primary, stage);
                }
                self.paint_ai_stage_switcher(ui, stage);
                if !self.global_message.is_empty() {
                    let status = Rect::from_min_max(
                        stage.left_bottom() + vec2(12.0, -32.0),
                        stage.right_bottom() + vec2(-12.0, -8.0),
                    );
                    ui.painter().rect_filled(status.expand(2.), 4., PANEL);
                    ui.painter().rect_stroke(
                        status.expand(2.),
                        4.,
                        Stroke::new(1., crate::ui_chrome::BORDER),
                        egui::StrokeKind::Inside,
                    );
                    let label_rect = Rect::from_min_max(
                        pos2(status.left() + 6., status.top()),
                        pos2(
                            (status.right() - 26.).max(status.left() + 20.),
                            status.bottom(),
                        ),
                    );
                    crate::ui_accessibility::announce(
                        ui.put(
                            label_rect,
                            egui::Label::new(
                                RichText::new(&self.global_message).size(11.0).color(CREAM),
                            )
                            .truncate(),
                        ),
                    )
                    .on_hover_text(&self.global_message);
                    let close_rect = Rect::from_center_size(
                        pos2(status.right() - 11.0, status.center().y),
                        vec2(20.0, 20.0),
                    );
                    let close_resp = ui
                        .interact(
                            close_rect,
                            ui.make_persistent_id("global-message-dismiss"),
                            Sense::click(),
                        )
                        .on_hover_text("Dismiss message");
                    if close_resp.hovered() {
                        ui.painter()
                            .rect_filled(close_rect, 3., crate::ui_chrome::SURFACE_HOVER);
                    }
                    crate::ui_chrome::icons::paint(
                        ui.painter(),
                        close_rect,
                        9.,
                        crate::ui_chrome::Icon::Close,
                        if close_resp.hovered() {
                            CREAM
                        } else {
                            crate::ui_chrome::TEXT_MUTED
                        },
                    );
                    if close_resp.clicked() {
                        self.global_message.clear();
                        ui.ctx().request_repaint();
                    }
                }
            });
    }
}

impl eframe::App for Viewer {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let pass = ctx.cumulative_pass_nr();
        self.last_polled_pass = Some(pass);
        self.poll_quicklook(ctx);
        self.poll_library_jobs(ctx);
        self.poll_settings(ctx);
        #[cfg(windows)]
        {
            self.poll_media_tools(ctx);
            self.poll_media_component(ctx);
        }
        self.maintain_close(ctx);
        #[cfg(windows)]
        self.poll_metadata_save(ctx);
        if self.close_intent.requested() {
            return;
        }
        self.telemetry.poll(ctx);
        self.poll_external(ctx);
        crate::browser_ui::maintain_external_target(ctx);
        self.browser.favorites.maintain(ctx, self.explorer);
        let slideshow_minimized =
            self.slideshow.active() && ctx.input(|input| input.viewport().visible() == Some(false));
        #[cfg(windows)]
        if !slideshow_minimized
            && !self.in_tray
            && self.editor.is_none()
            && (self.videos.iter().any(Option::is_some) || self.audio_queue.is_some())
        {
            self.poll_videos(ctx, false);
        }
        if slideshow_minimized {
            self.poll_slideshow_preparation(ctx);
            self.poll_folder_index();
            self.poll_decoder(ctx);
            #[cfg(windows)]
            self.poll_videos(ctx, false);
            self.poll_slideshow(ctx, Instant::now());
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        // egui retains cursor images between frames, including after leaving the image.
        ui.ctx().set_cursor_image(None);
        let pass = ui.ctx().cumulative_pass_nr();
        let already_polled = self.last_polled_pass == Some(pass);
        self.last_polled_pass = Some(pass);
        if !already_polled {
            self.poll_quicklook(ui.ctx());
            self.poll_library_jobs(ui.ctx());
            self.poll_settings(ui.ctx());
            #[cfg(windows)]
            self.poll_media_tools(ui.ctx());
            self.maintain_close(ui.ctx());
            #[cfg(windows)]
            self.poll_metadata_save(ui.ctx());
        }
        if self.close_intent.requested() {
            self.closing_ui(ui);
            return;
        }
        if !already_polled {
            self.telemetry.poll(ui.ctx());
            self.poll_external(ui.ctx());
            crate::browser_ui::maintain_external_target(ui.ctx());
            self.browser.favorites.maintain(ui.ctx(), self.explorer);
        }
        #[cfg(windows)]
        if let Some(anchor_hwnd) = self.pending_quickview_show.take()
            && self.quicklook_preview
            && let Some(hwnd) = self.main_hwnd
        {
            crate::quicklook::position_and_show_quickview(hwnd, anchor_hwnd);
        }
        #[cfg(windows)]
        if let Some((target_bounds, keep_on_top)) = self.pending_app_restore.take()
            && !self.in_tray
            && !self.quicklook_preview
            && let Some(hwnd) = self.main_hwnd
        {
            crate::quicklook::restore_window_from_quickview(hwnd, target_bounds, keep_on_top);
        }
        self.font_fallbacks.poll(ui.ctx());
        self.motion_preference.apply(ui.ctx());
        let ctx = ui.ctx().clone();
        let drawable_edge = _frame
            .winit_window()
            .map(|window| {
                let size = window.inner_size();
                size.width.max(size.height)
            })
            .filter(|edge| *edge != 0)
            .unwrap_or_else(|| {
                (ui.max_rect().size().max_elem() * ctx.pixels_per_point()).round() as u32
            });
        self.update_fit_decode_edge(drawable_edge);
        self.begin_components(&ctx);
        self.poll_slideshow_preparation(&ctx);
        self.agent.poll(&ctx);
        self.library
            .sync_favorites(&self.preferences.favorite_images);
        self.library.poll(&ctx);
        self.semantic.poll(&ctx, &mut self.library);
        self.analysis.poll_library(&ctx, &mut self.library);
        self.analysis.poll(&ctx);
        self.models.poll(&ctx);
        self.background.poll(&ctx);
        self.upscale.poll(&ctx);
        self.erase.poll(&ctx);
        self.editor_shortcuts(&ctx);
        if self.shortcut_reference.visible {
            let opacity = ui.opacity();
            ui.disable();
            ui.set_opacity(opacity);
        }
        #[cfg(windows)]
        {
            self.media_overlays.in_canvas_more_open = false;
        }
        if self.fullscreen {
            #[cfg(windows)]
            if let Some(window) = &self.native_gestures {
                window.set_captions(vec![]);
            }
        } else {
            self.top_bar(ui);
        }
        if self.settings_ready()
            && !self.viewer_dialog_blocked(&ctx)
            && !egui::Popup::is_any_open(&ctx)
        {
            self.agent.accept_dropped_image(&ctx);
        }
        if self.show_editor(ui) {
            #[cfg(windows)]
            self.hide_all_docked_video_hosts();
            self.window_resize_edges(ui);
            #[cfg(windows)]
            self.finish_thumbnail_drag(&ctx, _frame);
            return;
        }
        #[cfg(windows)]
        self.poll_display(&ctx);
        self.poll_files_and_watch(&ctx);
        self.poll_folder_index();
        self.poll_decoder(&ctx);
        self.poll_animations(&ctx);
        #[cfg(windows)]
        self.poll_videos(&ctx, true);
        if !self.viewer_keyboard_blocked(&ctx)
            && !self.slideshow.active()
            && !browser_ui::text_has_focus(&ctx)
            && !ctx.text_edit_focused()
        {
            let pane = self.nav.active;
            let now = Instant::now();
            let mut changed = false;
            if let Some(player) = self.animations[pane.index()].as_mut() {
                if ctx.input(|i| {
                    crate::viewer_shortcuts::pressed(&i.events, Key::Space, Modifiers::NONE)
                }) {
                    player.toggle(now);
                }
                if ctx.input(|i| {
                    crate::viewer_shortcuts::pressed(&i.events, Key::Comma, Modifiers::NONE)
                }) {
                    player.step(-1, now);
                    changed = true;
                }
                if ctx.input(|i| {
                    crate::viewer_shortcuts::pressed(&i.events, Key::Period, Modifiers::NONE)
                }) {
                    player.step(1, now);
                    changed = true;
                }
            }
            if changed {
                self.present_animation_frame(&ctx, pane);
            }
        }
        let quickview_consumed = self.handle_quickview_keys(&ctx);
        #[cfg(windows)]
        if !quickview_consumed {
            self.video_keys(&ctx);
        }
        let smooth = self.smooth_zoom_enabled();
        let time = ctx.input(|input| input.time);
        for surface in &mut self.panes {
            if surface.view.tick_zoom(time, smooth) {
                ctx.request_repaint();
            }
        }
        if !quickview_consumed {
            self.input(&ctx);
        }
        self.poll_slideshow(&ctx, Instant::now());
        self.refine_current(&ctx);
        let selection =
            self.nav.selected[self.nav.active.index()].map(|index| (self.nav.active, index));
        if selection != self.last_browse_selection {
            self.browser.reveal();
            self.last_browse_selection = selection;
        }
        self.thumbnails.begin_frame(
            &ctx,
            self.explorer
                || self.filmstrip
                || self.ai_workspace.uses_thumbnails(self.agent.visible),
        );
        if self.viewer_export_pending()
            || self.agent.consent_open()
            || self.settings_window.visible
            || self.file_dialog.is_some()
            || self.canvas.picker_open()
            || self.library_jobs.modal()
            || self.handoffs.modal()
        {
            ui.disable();
        }
        #[cfg(windows)]
        if self.metadata_modal() {
            ui.disable();
        }
        self.filmstrip_panel(ui);
        self.explorer_panel(ui);
        self.info_panel(ui);
        self.show_agent_dock(ui);
        #[cfg(windows)]
        self.media_transport_panel(ui);
        self.stage(ui);
        self.update_stage_drag(&ctx);
        self.window_resize_edges(ui);
        let file_stage_active = self.effective_stage_mode() == crate::ai_workspace::StageMode::File;
        if file_stage_active
            && !self.viewer_export_pending()
            && !self.agent.consent_open()
            && !self.settings_window.visible
            && !self.shortcut_reference.visible
        {
            self.edge_navigation(&ctx);
        }
        if self.slideshow.active() {
            self.slideshow_bar(ui);
        } else {
            #[cfg(windows)]
            let hide_floating_bar =
                !file_stage_active || self.active_media_docked() || self.quicklook_preview;
            #[cfg(not(windows))]
            let hide_floating_bar = !file_stage_active || self.quicklook_preview;
            if !hide_floating_bar {
                self.bottom_bar(ui);
            }
        }
        if self.quicklook_preview {
            let full = ctx.content_rect();
            ui.painter().rect_stroke(
                full,
                0.,
                Stroke::new(1., Color32::from_rgb(46, 46, 52)),
                egui::StrokeKind::Inside,
            );
        }
        if self.show_viewer_export(&ctx) {
            #[cfg(windows)]
            self.hide_all_docked_video_hosts();
            self.thumbnails.end_frame(&ctx, false);
            #[cfg(windows)]
            self.finish_thumbnail_drag(&ctx, _frame);
            return;
        }
        self.show_management_windows(&ctx);
        let agent_input = self
            .nav
            .selected_path(self.nav.active)
            .filter(|p| !crate::m5_formats::playback(p))
            .cloned()
            .map(|path| self.viewer_model_input(path));
        if self.settings_ready() {
            self.show_agent(&ctx, agent_input);
        }
        self.models.show(&ctx);
        self.background.show(
            &ctx,
            self.nav
                .selected_path(self.nav.active)
                .filter(|p| crate::m5_formats::image(p))
                .map(PathBuf::as_path),
        );
        let model_input = self
            .nav
            .selected_path(self.nav.active)
            .filter(|p| crate::m5_formats::image(p))
            .cloned()
            .map(|path| self.viewer_model_input(path));
        if let Some(path) = self.upscale.show(&ctx, model_input.as_ref()) {
            self.open_target(&path);
        }
        let model_input = self
            .nav
            .selected_path(self.nav.active)
            .filter(|p| crate::m5_formats::image(p))
            .cloned()
            .map(|path| self.viewer_model_input(path));
        if let Some(path) = self.erase.show(&ctx, model_input.as_ref()) {
            self.open_target(&path);
        }
        self.library
            .set_file_job_active(self.library_jobs.modal() || self.handoffs.modal());
        let stage_bottom = self
            .last_stage
            .map_or(ctx.content_rect().bottom(), |stage| stage.bottom());
        if let Some(intent) = self.library.show(&ctx, stage_bottom) {
            match intent {
                crate::library_ui::Intent::Open(path) => self.open_target(&path),
                crate::library_ui::Intent::Files(paths, kind) => {
                    self.library_jobs.open(paths, kind)
                }
                crate::library_ui::Intent::Import => self.library_jobs.import(),
                crate::library_ui::Intent::DiscoverSynced => {
                    if let Err(error) = self.library_jobs.discover(&ctx) {
                        self.library.file_job_status(&error);
                    }
                }
                crate::library_ui::Intent::Slideshow(paths) => {
                    self.start_selected_slideshow(paths, &ctx)
                }
                crate::library_ui::Intent::Meaning => {
                    self.background.hide();
                    self.upscale.hide();
                    self.erase.hide();
                    self.semantic.toggle(&mut self.library);
                }
            }
        }
        if let Some(path) = self.semantic.show(&ctx, &mut self.library) {
            self.open_target(&path);
        }
        let current_bitmap = if self.analysis.visible {
            self.panes[self.nav.active.index()]
                .presented
                .as_ref()
                .and_then(|shown| {
                    crate::analysis_ui::current::available(
                        self.panes[self.nav.active.index()].loading,
                        &shown.path,
                        self.nav
                            .selected_path(self.nav.active)
                            .map(PathBuf::as_path),
                        shown.analysis_bitmap.as_ref(),
                    )
                })
                .map(|bitmap| {
                    crate::analysis_ui::current::presented(
                        bitmap.clone(),
                        self.orientation
                            .confirmed
                            .get(self.nav.selected_path(self.nav.active).unwrap()),
                        self.orientation.epoch.clone(),
                    )
                })
        } else {
            None
        };
        if let Some(path) = self.analysis.show(
            &ctx,
            self.nav
                .selected_path(self.nav.active)
                .filter(|p| crate::m5_formats::image(p))
                .map(PathBuf::as_path),
            current_bitmap.as_ref(),
            &self.nav.files,
            &mut self.library,
        ) {
            self.open_target(&path);
        }
        #[cfg(windows)]
        self.show_media_overlays(&ctx);
        #[cfg(windows)]
        self.sync_video_airspace(&ctx);
        let paused = self.folder_loading || self.file_worker.busy || self.held_navigation.active();
        self.thumbnails.end_frame(&ctx, paused);
        self.finish_close(&ctx, false, false);
        #[cfg(windows)]
        self.finish_thumbnail_drag(&ctx, _frame);
        if self.folder_loading || self.panes.iter().any(|p| p.loading) {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
    }
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [9.0 / 255.0, 9.0 / 255.0, 11.0 / 255.0, 1.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_compare_skips_audio_and_audio_selection_closes_compare() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let files = ["01.jpg", "02.mp3", "03.jpg", "04.wav", "05.jpg"].map(PathBuf::from);
        viewer.nav.replace_folder(files.to_vec(), Some(0));
        viewer
            .browser
            .commit(PathBuf::from("."), vec![], &viewer.nav.files);
        viewer.toggle_compare();
        assert!(viewer.nav.compare);
        assert_eq!(viewer.nav.selected[1], Some(2));
        viewer.move_active(1);
        assert_eq!(viewer.nav.selected[1], Some(4));
        viewer.move_active(1);
        assert_eq!(viewer.nav.selected[1], Some(2));
        viewer.compare_with_thumbnail(&files[1]);
        assert_eq!(viewer.nav.selected[1], Some(2));
        viewer.request(Pane::Primary, 1);
        assert!(!viewer.nav.compare);
        assert_eq!(viewer.nav.selected[0], Some(1));
        assert!(!viewer.can_edit());
        viewer.toggle_compare();
        assert!(!viewer.nav.compare);
    }

    #[test]
    fn thumbnail_compare_pins_the_reference_and_resolves_the_chosen_file_after_reordering() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let files = ["first.jpg", "neighbor.jpg", "third.jpg", "last.jpg"].map(PathBuf::from);
        viewer.nav.replace_folder(files.to_vec(), Some(0));
        let action = BrowserAction::CompareWith(files[3].clone());
        viewer.nav.files.swap(2, 3);
        viewer.browse_action(BrowserAction::CompareWith(files[0].clone()));
        viewer.browse_action(BrowserAction::CompareWith(PathBuf::from("removed.jpg")));
        assert!(!viewer.nav.compare);
        let reference_generation = viewer.nav.generations[0];
        viewer.browse_action(action);
        assert!(viewer.nav.compare);
        assert_eq!(viewer.nav.active, Pane::Compare);
        assert_eq!(viewer.nav.selected_path(Pane::Compare), Some(&files[3]));
        viewer.move_active(1);
        assert_eq!(viewer.nav.selected_path(Pane::Compare), Some(&files[2]));
        viewer.move_active(1);
        assert_eq!(viewer.nav.selected_path(Pane::Compare), Some(&files[1]));
        viewer.move_active(-1);
        assert_eq!(viewer.nav.selected_path(Pane::Compare), Some(&files[2]));
        viewer.toggle_wipe();
        viewer.nav.activate(Pane::Primary);
        viewer.browse_action(BrowserAction::CompareWith(files[1].clone()));
        assert!(viewer.nav.linked && !viewer.nav.wipe);
        assert_eq!(viewer.nav.active, Pane::Compare);
        assert_eq!(viewer.nav.selected_path(Pane::Compare), Some(&files[1]));
        assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&files[0]));
        assert_eq!(viewer.nav.generations[0], reference_generation);
        viewer.toggle_compare();
        viewer.toggle_compare();
        assert_eq!(viewer.nav.selected_path(Pane::Compare), Some(&files[1]));
    }

    #[test]
    fn linked_navigation_keeps_the_inspection_point_across_candidate_sizes() {
        use crate::geometry::Zoom;
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let files = ["01-reference.jpg", "02-candidate.jpg", "03-edge.png"].map(PathBuf::from);
        viewer.nav.replace_folder(files.to_vec(), Some(0));
        viewer.toggle_compare();
        viewer.toggle_link();
        viewer.actual_active();
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let large = [6000, 4000];
        let small = [1800, 1400];
        let dpi = 1.25;
        viewer.panes[1]
            .view
            .pan_by(vec2(-720., 400.), large, viewport, dpi);
        viewer.sync_view();
        let before = viewer.panes[1].view.image_rect(large, viewport, dpi);
        let inspection_point = |rect: Rect| (viewport.center() - rect.min) / rect.size();
        viewer.move_active(1);
        assert_eq!(viewer.nav.selected, [Some(0), Some(2)]);
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.));
        let after = viewer.panes[1].view.image_rect(small, viewport, dpi);
        assert!((inspection_point(after) - inspection_point(before)).length() < 1e-5);
        assert_eq!(
            viewer.panes[0].view.image_rect(large, viewport, dpi),
            before
        );
        viewer.move_active(-1);
        assert_eq!(viewer.nav.selected, [Some(0), Some(1)]);
        assert_eq!(
            viewer.panes[1].view.image_rect(large, viewport, dpi),
            before
        );

        viewer.toggle_link();
        viewer.move_active(1);
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Fit);
        assert_eq!(
            viewer.panes[0].view.image_rect(large, viewport, dpi),
            before
        );
        viewer.toggle_compare();
        viewer.move_active(1);
        assert_eq!(viewer.panes[0].view.zoom, Zoom::Fit);
    }

    #[test]
    fn held_navigation_waits_for_the_current_raster_and_keeps_last_drawn_preview() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let stamp_file =
            std::env::temp_dir().join(format!("focusview-held-{}.tmp", std::process::id()));
        std::fs::write(&stamp_file, b"owned test stamp").unwrap();
        let stamp = decoder::SourceStamp::read(&stamp_file).unwrap();
        std::fs::remove_file(stamp_file).unwrap();
        let frame = Arc::new(decoder::DecodedFrame {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
            original_width: 4,
            original_height: 4,
            file_bytes: 0,
            stamp,
            backend: decoder::DecodeBackend::Portable,
            description: String::new(),
            editor_safe: false,
        });
        let files =
            ["01.jpg", "02.jpg", "03.jpg"].map(|name| PathBuf::from("held-fixture").join(name));
        viewer.nav.replace_folder(files.to_vec(), Some(0));
        let pane = Pane::Primary;
        let sharp = presentation(&ctx, files[0].clone(), 0, 0, &frame, true);
        let sharp_texture = sharp.texture.id();
        viewer.panes[0].presented = Some(sharp);

        let now = Instant::now();
        let first = viewer.held_navigation.advance(Some(1), now, false).unwrap();
        viewer.move_active(first);
        let due = now + crate::held_navigation::INITIAL_DELAY;
        assert_eq!(viewer.nav.selected_path(pane), Some(&files[1]));
        assert!(!viewer.held_raster_ready(pane));
        assert!(
            viewer
                .held_navigation
                .advance(Some(1), due, false)
                .is_none()
        );

        let preview = presentation(&ctx, files[1].clone(), 1, 0, &frame, false);
        let preview_texture = preview.texture.id();
        viewer.panes[0].provisional = Some(Provisional {
            image: preview,
            painted: false,
        });
        assert!(
            !viewer.held_raster_ready(pane),
            "decoder readiness alone must not skip a paint"
        );
        let paint = |viewer: &mut Viewer| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let stage = Rect::from_min_size(pos2(0., 0.), vec2(600., 400.));
                viewer.paint_image(ui, pane, stage, stage, 1.);
            });
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    egui::Shape::Mesh(mesh) => Some(mesh.texture_id),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(paint(&mut viewer).contains(&preview_texture));
        let ready = viewer.held_raster_ready(pane);
        let second = viewer.held_navigation.advance(Some(1), due, ready).unwrap();
        viewer.move_active(second);
        assert_eq!(viewer.nav.selected_path(pane), Some(&files[2]));
        let shapes = paint(&mut viewer);
        assert!(shapes.contains(&preview_texture));
        assert!(
            !shapes.contains(&sharp_texture),
            "must not flash the earlier sharp raster"
        );
        assert!(
            !viewer.held_raster_ready(pane),
            "a retained preview is not the new selection"
        );
        assert!(viewer.held_navigation.advance(None, due, false).is_none());
        assert!(!viewer.held_navigation.active());
    }

    #[test]
    fn direct_open_dispatches_a_released_arrow_once_after_folder_commit() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = PathBuf::from("focusview-controlled-pending-arrow");
        let first = root.join("01.png");
        let next = root.join("02.png");
        let files = vec![first.clone(), next.clone(), root.join("03.png")];
        let (entered, scan_started) = std::sync::mpsc::channel();
        let (finish_scan, finish) = std::sync::mpsc::channel();
        let (sender, receiver, ticket, progress) =
            folder_index::controlled(ctx.clone(), move |_, _, _| {
                entered.send(()).unwrap();
                finish.recv_timeout(Duration::from_secs(4)).unwrap();
                Ok(Some(folder_index::FolderSnapshot {
                    directory: root.clone(),
                    directories: Vec::new(),
                    facts: vec![folder_index::FileFacts::default(); files.len()],
                    files: files.clone(),
                    drive_space: None,
                    selected: Some(0),
                    explicit_file: true,
                }))
            });
        viewer.folder_tx = sender;
        viewer.folder_rx = receiver;
        viewer.folder_ticket = ticket;
        viewer.folder_progress = progress;
        viewer.open_target(&first);
        scan_started.recv_timeout(Duration::from_secs(4)).unwrap();
        ctx.run_ui(
            egui::RawInput {
                events: [true, false]
                    .map(|pressed| egui::Event::Key {
                        key: Key::ArrowRight,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    })
                    .to_vec(),
                ..Default::default()
            },
            |ui| viewer.input(ui.ctx()),
        )
        .textures_delta
        .clear();
        let deferred = viewer
            .opening
            .as_ref()
            .and_then(|opening| opening.deferred_arrow);
        finish_scan.send(()).unwrap();
        assert_eq!(deferred, Some(1));
        let deadline = Instant::now() + Duration::from_secs(4);
        while viewer.folder_loading {
            viewer.poll_folder_index();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&next));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            viewer.poll_folder_index();
            viewer.input(ui.ctx());
        })
        .textures_delta
        .clear();
        assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&next));
    }

    #[test]
    fn attachment_scan_retains_unchanged_pixels_but_honors_a_selected_file_hint() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir();
        let source = root.join(format!("focusview-attachment-{}.png", std::process::id()));
        let rgba = [20, 80, 140, 255];
        image::RgbaImage::from_pixel(1, 1, image::Rgba(rgba))
            .save(&source)
            .unwrap();
        let stamp = decoder::SourceStamp::read(&source).unwrap();
        let metadata = std::fs::metadata(&source).unwrap();
        let facts = folder_index::FileFacts {
            bytes: metadata.len(),
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
        };
        let frame = Arc::new(decoder::DecodedFrame {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
            original_width: 1,
            original_height: 1,
            file_bytes: facts.bytes,
            stamp,
            backend: decoder::DecodeBackend::Portable,
            description: String::new(),
            editor_safe: false,
        });
        let shown = presentation(&ctx, source.clone(), 0, 0, &frame, true);
        let texture = shown.texture.id();
        viewer.panes[0].presented = Some(shown);
        viewer.nav.replace_folder(vec![source.clone()], Some(0));
        viewer
            .browser
            .commit(root.clone(), Vec::new(), std::slice::from_ref(&source));
        viewer.browser.set_facts(vec![facts]);
        let mut changes = crate::live_folder::ChangeSet::full(root.clone());
        changes.full = false;
        changes.attachment_scan = true;
        for generation in 2..=3 {
            if generation == 3 {
                changes.changed.insert(source.clone());
            }
            viewer.live_refresh = Some(file_ui::Refresh {
                generation,
                changes: changes.clone(),
            });
            assert!(viewer.accept_live_result(folder_index::FolderResult {
                generation,
                result: Ok(folder_index::FolderSnapshot {
                    directory: root.clone(),
                    directories: Vec::new(),
                    files: vec![source.clone()],
                    facts: vec![facts],
                    drive_space: None,
                    selected: Some(0),
                    explicit_file: false,
                }),
            }));
            assert_eq!(viewer.panes[0].loading, generation == 3);
            assert_eq!(
                viewer.panes[0].presented.as_ref().unwrap().texture.id(),
                texture
            );
        }
        drop(viewer);
        std::fs::remove_file(source).unwrap();
    }

    #[test]
    fn prior_gpu_cache_releases_current_ocr_cpu_pixels() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let path = std::env::temp_dir().join(format!("fv-prior-{}.png", std::process::id()));
        std::fs::write(&path, b"owned fake metadata").unwrap();
        let stamp = decoder::SourceStamp::read(&path).unwrap();
        let bitmap = crate::analysis_ui::current::refined(&path, stamp, [2, 1], vec![255; 8]);
        let weak = Arc::downgrade(&bitmap);
        let prior = Presented {
            path: path.clone(),
            texture: ctx.load_texture(
                "prior",
                ColorImage::from_rgba_unmultiplied([2, 1], &[255; 8]),
                TextureOptions::LINEAR,
            ),
            preview_size: [2, 1],
            source_size: [2, 1],
            file_bytes: 19,
            stamp,
            backend: decoder::DecodeBackend::Portable,
            description: String::new(),
            editor_safe: true,
            analysis_bitmap: Some(bitmap),
        };
        viewer.cache_prior(prior);
        assert!(
            weak.upgrade().is_none(),
            "prior GPU cache must not retain CPU bitmap owners"
        );
        let cached = viewer
            .recent_gpu
            .take(&path)
            .expect("GPU reuse remains available");
        assert!(cached.analysis_bitmap.is_none());
        drop(cached);
        drop(viewer);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn independent_surface_transforms_by_default() {
        let panes = [PaneSurface::default(), PaneSurface::default()];
        assert_eq!(panes[0].view.zoom, crate::geometry::Zoom::Fit);
        assert_eq!(panes[1].view.zoom, crate::geometry::Zoom::Fit);
    }

    #[test]
    fn failed_image_has_a_distinct_empty_stage_label() {
        assert_eq!(empty_pane_label(false, true), Some("IMAGE UNAVAILABLE"));
        assert_eq!(empty_pane_label(true, true), None);
        assert_eq!(empty_pane_label(false, false), Some("OPEN AN IMAGE"));
    }

    #[test]
    fn quickview_keys_handle_tap_dismiss_media_space_and_hold_release() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());

        let key_event = |key: Key, pressed: bool, repeat: bool| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };

        // 1. Tap mode on an image: Space dismisses QuickView to tray.
        viewer.preferences.quickview_hold_space = false;
        viewer.quicklook_preview = true;
        viewer.in_tray = false;
        viewer
            .nav
            .replace_folder(vec![PathBuf::from("photo.jpg")], Some(0));
        let mut consumed = false;
        ctx.run_ui(key_event(Key::Space, true, false), |ui| {
            consumed = viewer.handle_quickview_keys(ui.ctx());
        })
        .textures_delta
        .clear();
        assert!(consumed);
        assert!(!viewer.quicklook_preview);
        assert!(viewer.in_tray);

        // 2. Tap mode on video: Space is left for play/pause, Escape dismisses.
        viewer.quicklook_preview = true;
        viewer.in_tray = false;
        viewer
            .nav
            .replace_folder(vec![PathBuf::from("clip.mp4")], Some(0));
        ctx.run_ui(key_event(Key::Space, true, false), |ui| {
            consumed = viewer.handle_quickview_keys(ui.ctx());
        })
        .textures_delta
        .clear();
        #[cfg(windows)]
        {
            assert!(!consumed);
            assert!(viewer.quicklook_preview);
        }
        ctx.run_ui(key_event(Key::Escape, true, false), |ui| {
            consumed = viewer.handle_quickview_keys(ui.ctx());
        })
        .textures_delta
        .clear();
        assert!(consumed);
        assert!(!viewer.quicklook_preview);
        assert!(viewer.in_tray);

        // 3. Tap mode Enter promotes QuickView to full FocusView app.
        viewer.quicklook_preview = true;
        viewer.in_tray = false;
        viewer
            .nav
            .replace_folder(vec![PathBuf::from("photo.jpg")], Some(0));
        ctx.run_ui(key_event(Key::Enter, true, false), |ui| {
            consumed = viewer.handle_quickview_keys(ui.ctx());
        })
        .textures_delta
        .clear();
        assert!(consumed);
        assert!(!viewer.quicklook_preview);
        assert!(!viewer.in_tray);

        // 4. Hold Space mode on video: Space repeat is stripped (stays open), Space key-up dismisses.
        viewer.preferences.quickview_hold_space = true;
        viewer.quicklook_preview = true;
        viewer.in_tray = false;
        viewer
            .nav
            .replace_folder(vec![PathBuf::from("clip.mp4")], Some(0));
        let mut space_remained = true;
        ctx.run_ui(key_event(Key::Space, true, true), |ui| {
            consumed = viewer.handle_quickview_keys(ui.ctx());
            space_remained = ui.ctx().input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: Key::Space,
                            ..
                        }
                    )
                })
            });
        })
        .textures_delta
        .clear();
        assert!(!consumed);
        assert!(
            !space_remained,
            "Hold Space repeat must be stripped from egui"
        );
        assert!(viewer.quicklook_preview);

        ctx.run_ui(key_event(Key::Space, false, false), |ui| {
            consumed = viewer.handle_quickview_keys(ui.ctx());
        })
        .textures_delta
        .clear();
        assert!(consumed);
        assert!(!viewer.quicklook_preview);
        assert!(viewer.in_tray);
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "manual real HDR workers with synthetic display transitions through viewer cache/selection paths; run alone"]
    fn display_transition_invalidates_viewer_pixels_and_preserves_file_view_identity() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-hdr-20261023/01-pq-ramp.png");
        let other = source.with_file_name("06-srgb-cicp.png");
        let source_stamp = decoder::SourceStamp::read(&source).unwrap();
        viewer
            .nav
            .replace_folder(vec![source.clone(), other], Some(0));
        // A first display binding can arrive before an explicit-file folder
        // scan. Reticket that preview without waiting for or restarting scan.
        viewer.folder_generation = 77;
        viewer.folder_loading = true;
        viewer.opening = Some(PreviewFirst::new(
            77,
            viewer.nav.generations[0],
            source.clone(),
        ));
        let settle = |viewer: &mut Viewer, expected: &str, both: bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                viewer.poll_decoder(&ctx);
                let ready = [Pane::Primary, Pane::Compare]
                    .into_iter()
                    .take(if both { 2 } else { 1 })
                    .all(|pane| {
                        let surface = &viewer.panes[pane.index()];
                        assert!(surface.message.is_empty(), "{}", surface.message);
                        !surface.loading
                            && surface.presented.as_ref().is_some_and(|p| {
                                p.path == source && p.description.contains(expected)
                            })
                    });
                if ready {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "viewer target did not settle: {expected}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        crate::m5_display::acceptance_target(Some(80.0));
        viewer.poll_display(&ctx);
        settle(&mut viewer, "80.0000", false);
        let opening = viewer.opening.as_ref().unwrap();
        assert!(opening.preview_finished && opening.preview_success && !opening.scan_finished);
        assert_eq!(opening.decode_generation, viewer.nav.generations[0]);
        viewer.opening = None;
        viewer.folder_loading = false;
        let old_texture = viewer.panes[0].presented.as_ref().unwrap().texture.id();
        viewer.request(Pane::Primary, 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        while viewer.panes[0].loading {
            viewer.poll_decoder(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        viewer.request(Pane::Primary, 0);
        settle(&mut viewer, "80.0000", false);
        assert_eq!(
            viewer.panes[0].presented.as_ref().unwrap().texture.id(),
            old_texture,
            "warm GPU reuse must work before transition"
        );
        viewer.panes[0].view.zoom = crate::geometry::Zoom::Pixels(2.0);
        viewer.panes[0].view.pan = vec2(10.0, 20.0);
        let old_generation = viewer.nav.generations[0];
        crate::m5_display::acceptance_target(Some(200.0));
        viewer.poll_display(&ctx);
        assert!(
            viewer.panes[0].presented.is_none(),
            "old-display HDR must disappear before replacement"
        );
        assert_ne!(old_generation, viewer.nav.generations[0]);
        assert!(viewer.recent_gpu.take(&source).is_none());
        settle(&mut viewer, "200.0000", false);
        assert_ne!(
            viewer.panes[0].presented.as_ref().unwrap().texture.id(),
            old_texture
        );
        assert_eq!(
            viewer.panes[0].view.zoom,
            crate::geometry::Zoom::Pixels(2.0)
        );
        assert_eq!(viewer.panes[0].view.pan, vec2(10.0, 20.0));
        assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&source));
        assert_eq!(decoder::SourceStamp::read(&source).unwrap(), source_stamp);
        viewer.toggle_compare();
        viewer.request(Pane::Compare, 0);
        settle(&mut viewer, "200.0000", true);
        crate::m5_display::acceptance_target(Some(400.0));
        viewer.poll_display(&ctx);
        assert!(viewer.panes.iter().all(|p| p.presented.is_none()));
        settle(&mut viewer, "400.0000", true);
        crate::m5_display::acceptance_target(None);
        viewer.poll_display(&ctx);
        let deadline = Instant::now() + Duration::from_secs(10);
        while viewer.panes.iter().any(|p| p.loading) {
            viewer.poll_decoder(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            viewer
                .panes
                .iter()
                .all(|p| p.presented.is_none() && p.message.contains("synthetic disconnect"))
        );
        crate::m5_display::acceptance_target(Some(360.6536));
        viewer.poll_display(&ctx);
        settle(&mut viewer, "360.6536", true);
        assert_eq!(decoder::SourceStamp::read(&source).unwrap(), source_stamp);
        viewer.display.stop();
        crate::m5_hdr::begin_shutdown();
        let deadline = Instant::now() + Duration::from_secs(10);
        while crate::m5_hdr::active_threads() != 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-display-hdr-20261024");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("viewer-transition-acceptance.txt"), "Synthetic display targets 80→200→400→unavailable→360.6536: real native HDR workers, warm GPU reuse before transition, old HDR/cache invalidation, independent pane reload, source stamp/selection/zoom/pan preservation, failure recovery and HDR shutdown passed. This is headless viewer integration, not physical monitor movement.\n").unwrap();
        println!(
            "VIEWER_DISPLAY_TRANSITIONS_ACCEPTED=real HDR workers; synthetic targets; physical monitor migration not claimed"
        );
    }
}
