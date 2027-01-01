//! UI adapter for the optional library service. Owns no scans, codecs or catalog I/O.
//! Activation/deactivation is explicit; typed intents carry owned path snapshots.
mod controls;
mod jobs;
#[cfg(test)]
mod jobs_tests;
#[cfg(test)]
mod layout_tests;
mod metadata;
mod organize;
mod places;
mod result_row;
mod results;
mod selection;
mod slides;
mod watch;
use eframe::egui::{self, Ui};
use focusview_library::{
    Command, Event, Limits, MediaFilter, MediaPolicy, Query, Service, SortField, View, ViewMode,
    path_key,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub enum Intent {
    Open(PathBuf),
    Meaning,
    Slideshow(Vec<PathBuf>),
    Files(
        Vec<crate::library_jobs::Captured>,
        crate::library_jobs::Kind,
    ),
    Import,
    DiscoverSynced,
}
enum PhotoJob {
    Queued { limit: usize, owned: bool },
    Waiting { owned: bool },
}
impl PhotoJob {
    fn owned(&self) -> bool {
        match self {
            Self::Queued { owned, .. } | Self::Waiting { owned } => *owned,
        }
    }
}
pub struct LibraryPanel {
    pub visible: bool,
    service: Option<Service>,
    view: Option<View>,
    busy: bool,
    stopping: bool,
    closing: bool,
    metadata_reservation: Option<metadata::Reservation>,
    file_job_active: bool,
    status: String,
    folder: String,
    query: Query,
    query_at: Option<Instant>,
    favorite_snapshot: Option<crate::favorite_paths::Snapshot>,
    selected: Option<PathBuf>,
    slide_selection: slides::Selection,
    tags: String,
    album_name: String,
    album_draft: Option<jobs::AlbumDraft>,
    places_prompt: Option<bool>,
    places_read_pending: bool,
    target_album: Option<u64>,
    pending_selected_album: Option<String>,
    pending_synced_source: Option<PathBuf>,
    enabled: bool,
    watch: Option<focusview_library_watch::Monitor>,
    watch_enabled: bool,
    watch_job: Option<focusview_library_watch::Change>,
    organize: organize::State,
    results: results::State,
    photos: Option<PhotoJob>,
    photo_result: Option<Result<(u64, Vec<PathBuf>), String>>,
    stamps: Option<selection::Job>,
    stamp_result: Option<selection::Selection>,
    #[cfg(test)]
    catalog_override: Option<PathBuf>,
}
impl Default for LibraryPanel {
    fn default() -> Self {
        Self {
            visible: false,
            service: None,
            view: None,
            busy: false,
            stopping: false,
            closing: false,
            metadata_reservation: None,
            file_job_active: false,
            status: "Library is off. Enable it to read your saved local catalog.".into(),
            folder: String::new(),
            query: Query {
                sort: SortField::Captured,
                descending: true,
                ..Query::default()
            },
            query_at: None,
            favorite_snapshot: None,
            selected: None,
            slide_selection: slides::Selection::default(),
            tags: String::new(),
            album_name: String::new(),
            album_draft: None,
            places_prompt: None,
            places_read_pending: false,
            target_album: None,
            pending_selected_album: None,
            pending_synced_source: None,
            enabled: false,
            watch: None,
            watch_enabled: false,
            watch_job: None,
            organize: organize::State::default(),
            results: results::State::default(),
            photos: None,
            photo_result: None,
            stamps: None,
            stamp_result: None,
            #[cfg(test)]
            catalog_override: None,
        }
    }
}
fn catalog_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("FOCUSVIEW_LIBRARY_CATALOG") {
        let path = PathBuf::from(path);
        if !path.is_absolute() || path.extension().is_none_or(|e| e != "ron") {
            return Err("FOCUSVIEW_LIBRARY_CATALOG must be an absolute .ron path.".into());
        }
        return Ok(path);
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("FocusViewRust").join("library").join("catalog.ron"))
        .ok_or("Local application-data directory is unavailable.".into())
}
// Compound controls need a complete row on compact windows. In a wrapped
// horizontal group their nested UI can expand the content before wrapping.
fn control_group<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    if ui.available_width() < 600. {
        ui.vertical(content)
    } else {
        ui.horizontal_wrapped(content)
    }
}

impl LibraryPanel {
    #[cfg(test)]
    pub(crate) fn with_active_service_for_test(path: PathBuf) -> Self {
        let mut panel = Self {
            catalog_override: Some(path),
            ..Default::default()
        };
        panel.activate();
        assert!(panel.service.is_some(), "{}", panel.status);
        panel
    }
    pub fn add_synced_source(&mut self, path: PathBuf) {
        if self.enabled && !self.stopping && !self.closing {
            self.folder = path.to_string_lossy().into_owned();
            self.pending_synced_source = Some(path);
            self.status = "Waiting to add the selected local synced folder…".into();
        }
    }
    fn storage_path(&self) -> Result<PathBuf, String> {
        #[cfg(test)]
        if let Some(path) = &self.catalog_override {
            return Ok(path.clone());
        }
        catalog_path()
    }
    /// Explicit saved-snapshot selection. Loading the catalog never scans roots.
    pub fn request_photo_paths(&mut self, limit: usize) -> Result<(), String> {
        if !(1..=2000).contains(&limit) {
            return Err("Request 1–2000 saved photo paths.".into());
        }
        if self.metadata_reservation.is_some()
            || self.stopping
            || self.photos.is_some()
            || self.photo_result.is_some()
            || self.stamps.is_some()
            || self.stamp_result.is_some()
        {
            return Err("Library selection is busy or stopping.".into());
        }
        let owned = self.service.is_none();
        if owned {
            self.activate();
        }
        if self.service.is_none() || !self.enabled {
            return Err(self.status.clone());
        }
        self.photos = Some(PhotoJob::Queued { limit, owned });
        Ok(())
    }
    pub fn take_photo_paths(&mut self) -> Option<Result<(u64, Vec<PathBuf>), String>> {
        self.photo_result.take()
    }
    pub fn cancel_photo_paths(&mut self) {
        if let Some(job) = self.photos.take() {
            if job.owned() && !self.visible {
                self.deactivate();
            } else if matches!(job, PhotoJob::Waiting { .. })
                && let Some(service) = &self.service
            {
                service.cancel();
            }
        }
        self.photo_result = None;
    }
    fn finish_photos(&mut self, result: Result<(u64, Vec<PathBuf>), String>) {
        if let Some(job) = self.photos.take() {
            self.photo_result = Some(result);
            if job.owned() && !self.visible {
                self.deactivate();
            }
        }
    }
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        if !self.visible {
            self.deactivate();
        }
    }
    pub fn modal_open(&self) -> bool {
        self.album_draft.is_some() || self.places_prompt.is_some()
    }
    pub fn refresh_current_query(&mut self) {
        if self.enabled && !self.stopping {
            self.query_at = Some(Instant::now());
        }
    }
    fn activate(&mut self) {
        if self.metadata_reservation.is_some() || self.service.is_some() {
            return;
        }
        let policy = MediaPolicy {
            extensions: crate::m5_formats::MEDIA_EXTENSIONS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            video: crate::m5_formats::VIDEO
                .iter()
                .map(|s| s.to_string())
                .collect(),
            audio: crate::m5_formats::AUDIO
                .iter()
                .map(|s| s.to_string())
                .collect(),
        };
        match self.storage_path().and_then(|path| {
            Service::start_with_metadata(
                path,
                policy,
                Limits::default(),
                std::sync::Arc::new(focusview_metadata_windows::NativeMetadata),
            )
        }) {
            Ok(service) => {
                self.service = Some(service);
                self.busy = true;
                self.enabled = true;
                self.status = "Loading local catalog…".into();
                // The service loads with its default query; reapply any retained UI filters.
                self.query_at = Some(Instant::now());
            }
            Err(error) => self.status = error,
        }
    }
    fn deactivate(&mut self) {
        self.album_draft = None;
        self.places_prompt = None;
        self.places_read_pending = false;
        self.pending_synced_source = None;
        self.stop_watch();
        if self.service.is_some() || self.watch.is_some() {
            self.stopping = true;
            self.busy = true;
        }
        if let Some(service) = &mut self.service {
            service.begin_shutdown();
            self.stopping = true;
            self.busy = true;
            self.status = "Deactivating local library…".into();
        }
        self.query_at = None;
    }
    fn send(&mut self, command: Command) {
        if self.busy || self.stopping {
            return;
        }
        if let Some(service) = &self.service {
            let album = match &command {
                Command::CreateSelectedAlbum(name, _) => Some(name.trim().to_owned()),
                _ => None,
            };
            match service.submit(command) {
                Ok(()) => {
                    self.pending_selected_album = album;
                    self.busy = true;
                    self.status = "Working…".into();
                }
                Err(error) => self.status = error,
            }
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(service) = &self.service
            && let Some(event) = service.poll()
        {
            self.busy = false;
            match event {
                Event::Ready(view) => {
                    self.query.offset = view.offset;
                    self.query.duplicates_only = view.duplicates_only;
                    if let Some(name) = self.pending_selected_album.take()
                        && let Some((id, _, _)) =
                            view.albums.iter().rev().find(|(_, n, _)| {
                                focusview_ordering::ordinal_compare(n, &name).is_eq()
                            })
                    {
                        self.query.album = Some(*id);
                        self.query.view_mode = ViewMode::Albums;
                        self.query.duplicates_only = false;
                        self.query.places_only = false;
                        self.target_album = Some(*id);
                        self.query.offset = 0;
                        self.query_at = Some(Instant::now());
                    } else if view.duplicates_only {
                        self.query.view_mode = ViewMode::Duplicates;
                        self.query.album = None;
                        self.query.places_only = false;
                    }
                    if view.places.is_none() {
                        self.query.places_only = false;
                    }
                    self.watch_job = None;
                    if self
                        .target_album
                        .is_some_and(|id| !view.albums.iter().any(|a| a.0 == id))
                    {
                        self.target_album = None;
                    }
                    self.status = format!(
                        "{} indexed · {} matches · {} shown · generation {}",
                        view.total,
                        view.matches,
                        view.entries.len(),
                        view.generation
                    );
                    if self.selected.as_ref().is_some_and(|p| {
                        !view
                            .entries
                            .iter()
                            .any(|e| path_key(&e.path) == path_key(p))
                    }) {
                        self.selected = None;
                        self.tags.clear();
                    }
                    if self.slide_selection.observe(view.generation) {
                        self.status
                            .push_str(" · Catalog changed; selection cleared.");
                    }
                    self.view = Some(view);
                }
                Event::Error { message, fatal } => {
                    self.pending_selected_album = None;
                    if std::mem::take(&mut self.places_read_pending) {
                        self.query.view_mode = ViewMode::Timeline;
                        self.queue_filter();
                    }
                    self.fail_stamps(&message, fatal);
                    if matches!(self.photos, Some(PhotoJob::Waiting { .. }))
                        || (fatal && self.photos.is_some())
                    {
                        self.finish_photos(Err(message.clone()));
                    }
                    if let Some(change) = self.watch_job.take()
                        && self.watch_enabled
                        && let Some(watch) = &self.watch
                    {
                        watch.retry(change);
                    }
                    self.status = message;
                    if fatal {
                        self.enabled = false;
                    }
                }
                Event::PhotoPaths { generation, paths } => {
                    if matches!(self.photos, Some(PhotoJob::Waiting { .. })) {
                        self.finish_photos(Ok((generation, paths)));
                    }
                }
                Event::PhotoStamps { generation, stamps } => {
                    if matches!(self.stamps, Some(selection::Job::Waiting { .. })) {
                        self.finish_stamps(Ok((generation, stamps)));
                    }
                }
            }
        }
        if let Some(PhotoJob::Queued { limit, owned }) = self.photos
            && !self.busy
            && !self.stopping
        {
            self.send(Command::PhotoPaths(limit));
            if self.busy {
                self.photos = Some(PhotoJob::Waiting { owned });
            } else {
                self.finish_photos(Err(self.status.clone()));
            }
        }
        self.poll_stamps();
        self.poll_watch(ctx);
        if self.stopping
            && self.service.as_ref().is_none_or(Service::is_finished)
            && self.watch.is_none()
        {
            if let Some(mut service) = self.service.take() {
                service.finish();
            }
            self.view = None;
            self.slide_selection.clear();
            self.results = results::State::default();
            self.selected = None;
            self.tags.clear();
            self.busy = false;
            self.stopping = false;
            self.enabled = false;
            self.status = "Library is off. Saved catalog retained; source files unchanged.".into();
        }
        if !self.busy
            && self.enabled
            && !self.stopping
            && let Some(path) = self.pending_synced_source.take()
        {
            self.query_at = None;
            self.send(Command::RebuildRoot(path));
        }
        if !self.busy
            && self.enabled
            && !self.stopping
            && std::mem::take(&mut self.places_read_pending)
            && self.view.as_ref().is_some_and(|view| view.places.is_some())
        {
            self.send(Command::EnrichAllPlaces);
        }
        if !self.busy && self.enabled && self.query_at.is_some_and(|at| Instant::now() >= at) {
            self.query_at = None;
            self.send(Command::Query(self.query.clone()));
        }
        if self.busy || self.query_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.service.as_ref().is_some_and(Service::is_finished) && self.enabled && !self.stopping
        {
            self.enabled = false;
            self.busy = false;
            self.status =
                "Library worker stopped. Deactivate and enable again to reopen it.".into();
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        let begin = requested && !self.closing;
        self.closing = requested;
        if begin {
            self.deactivate();
        }
        self.closing
            .then_some(self.service.is_none() && self.watch.is_none())
    }
    pub fn show(&mut self, ctx: &egui::Context, stage_bottom: f32) -> Option<Intent> {
        if !self.visible {
            return None;
        }
        let mut open = true;
        let mut intent = None;
        let content = ctx.content_rect();
        let title_height = crate::ui_chrome::title_height(content.width());
        let width = (content.width() - 32.).clamp(160., 540.);
        let height = (stage_bottom - content.top() - title_height - 48.).max(160.);
        egui::Window::new("LOCAL LIBRARY")
            .enabled(!self.file_job_active)
            .id(egui::Id::new("focusview-local-library"))
            .anchor(egui::Align2::RIGHT_TOP, [-16., title_height + 16.])
            .order(egui::Order::Foreground)
            .collapsible(false)
            .title_bar(false)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(egui::Color32::from_gray(18))
                    .stroke(egui::Stroke::new(1., egui::Color32::from_gray(34)))
                    .corner_radius(10)
                    .inner_margin(18.),
            )
            .fixed_size(egui::vec2(width, height))
            .show(ctx, |ui| {
                if self.modal_open() && ui.is_enabled() {
                    // Keep the panel opaque underneath the modal's scrim.
                    let opacity = ui.opacity();
                    ui.disable();
                    ui.set_opacity(opacity);
                }
                ui.spacing_mut().item_spacing.x = 6.;
                ui.spacing_mut().button_padding.x = 8.;
                let widgets = &mut ui.visuals_mut().widgets;
                for (style, fill, border) in [
                    (&mut widgets.inactive, 32, 42),
                    (&mut widgets.hovered, 39, 61),
                    (&mut widgets.active, 45, 67),
                ] {
                    style.weak_bg_fill = egui::Color32::from_gray(fill);
                    style.bg_stroke = egui::Stroke::new(1., egui::Color32::from_gray(border));
                    style.corner_radius = 2.into();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if crate::ui_chrome::action(
                        ui,
                        true,
                        "\u{e711}",
                        "Close local library",
                        "",
                        false,
                    )
                    .clicked()
                    {
                        open = false;
                    }
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.;
                        crate::ui_chrome::section_heading(ui, "LOCAL LIBRARY");
                        ui.label(
                            egui::RichText::new(
                                "Optional watched folders; your files stay where they are.",
                            )
                            .size(11.)
                            .line_height(Some(12.))
                            .color(egui::Color32::from_gray(142)),
                        );
                    });
                });
                ui.add_space(5.);
                ui.add_enabled_ui(self.enabled && !self.stopping, |ui| {
                    self.search_control(ui);
                });
                let available = ui.available_height();
                let footer_height = 2. * jobs::ACTION_ROW_HEIGHT + 2. * ui.spacing().item_spacing.y;
                let fixed_footer = ui.available_width() >= 320.
                    && available >= footer_height + 142.
                    && self.metadata_reservation.is_none();
                let scroll_height = if fixed_footer {
                    available - footer_height
                } else {
                    available
                };
                let result_height = if fixed_footer {
                    (scroll_height - 92.).clamp(48., 180.)
                } else {
                    (available - 174.).clamp(68., 180.)
                };
                ui.spacing_mut().scroll.dormant_handle_opacity = 0.;
                egui::ScrollArea::vertical()
                    .id_salt("local-library-controls")
                    .auto_shrink([false, false])
                    .min_scrolled_height(0.)
                    .max_height(scroll_height)
                    .show(ui, |ui| {
                        intent = self.body(ui, result_height, fixed_footer);
                    });
                if fixed_footer {
                    let active = self.enabled && !self.busy && !self.stopping;
                    let actions = ui.add_enabled_ui(active, |ui| self.file_job_controls(ui, true));
                    intent = actions.inner.or(intent.take());
                }
            });
        if !open
            || matches!(
                &intent,
                Some(Intent::Open(_) | Intent::Meaning | Intent::Slideshow(_))
            )
        {
            self.visible = false;
            self.deactivate();
        }
        self.show_album_draft(ctx);
        self.show_places_prompt(ctx);
        intent
    }
    fn body(&mut self, ui: &mut Ui, result_height: f32, fixed_footer: bool) -> Option<Intent> {
        if self.metadata_reservation.is_some() {
            crate::ui_accessibility::announce(ui.label("Saving image metadata…"));
            return None;
        }
        if !self.enabled && self.service.is_none() && ui.button("ENABLE LOCAL LIBRARY").clicked() {
            self.activate();
        }
        let active = self.enabled && !self.busy && !self.stopping;
        if !active {
            crate::ui_accessibility::announce(ui.label(&self.status));
        }
        let mut intent = None;
        ui.add_enabled_ui(active, |ui| {
            intent = self.catalog_controls(ui);
            ui.add_space(8.);
            intent = self.results(ui, result_height).or(intent.take());
            if !fixed_footer {
                intent = self.file_job_controls(ui, false).or(intent.take());
            }
        });

        ui.separator();
        if self.service.is_some() {
            control_group(ui, |ui| {
                if ui
                    .add_enabled(!self.stopping, egui::Button::new("DEACTIVATE LIBRARY"))
                    .clicked()
                {
                    self.deactivate();
                }
                if self.busy && !self.stopping && ui.button("CANCEL LIBRARY OPERATION").clicked() {
                    if self.watch_job.is_some() {
                        self.stop_watch();
                    }
                    if let Some(service) = &self.service {
                        service.cancel();
                    }
                    self.status = "Cancelling; waiting for acknowledgement…".into();
                }
            });
        }
        if active {
            crate::ui_accessibility::announce(ui.label(&self.status));
        }
        if self
            .view
            .as_ref()
            .is_some_and(|view| view.entries.iter().any(|entry| entry.identity.is_none()))
        {
            ui.label("Rename tracking is not active for some shown files.")
                .on_hover_text("Refresh a saved folder to enable tracking where supported. Tracking preserves ratings, tags and albums within that folder. Unavailable identities and ambiguous hardlinks keep path-based behavior.");
        }
        if ui
            .add_enabled(
                self.enabled && !self.stopping && (self.watch_enabled || self.watch.is_none()),
                egui::Checkbox::new(&mut self.watch_enabled, "WATCH FOLDERS"),
            )
            .changed()
        {
            if self.watch_enabled {
                let wake_ctx = ui.ctx().clone();
                match focusview_library_watch::Monitor::start_with_wake(move || {
                    wake_ctx.request_repaint();
                }) {
                    Ok(watch) => self.watch = Some(watch),
                    Err(error) => {
                        self.watch_enabled = false;
                        self.status = error;
                    }
                }
            } else {
                self.stop_watch();
            }
        }
        if let Some(watch) = &self.watch {
            ui.small(watch.status());
        }
        if self.busy
            && let Some(service) = &self.service
        {
            ui.label(format!("{} entries processed", service.inspected()));
            ui.spinner();
        }
        ui.separator();
        ui.add_enabled_ui(self.enabled && !self.busy && !self.stopping, |ui| {
            self.advanced_controls(ui);
            if ui.button("SEARCH BY MEANING…").clicked() {
                intent = Some(Intent::Meaning);
            }
            ui.separator();
            intent = self.slide_controls(ui).or(intent.take());
            if let Some(path) = self.selected.clone() {
                self.item_controls(ui, path);
            }
        });
        intent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_audio_library_controls_are_named_and_photo_read_is_disabled() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
        let mut panel = LibraryPanel::default();
        panel.query.media = MediaFilter::Audio;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            panel.catalog_controls(ui);
            panel.item_controls(ui, PathBuf::from("owned.mp3"));
        });
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.unwrap();
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Media type"))
        );
        let (_, button) = update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("READ SELECTED PHOTO METADATA"))
            .unwrap();
        assert!(button.is_disabled());
    }

    #[test]
    fn inactive_panel_and_shutdown_do_not_create_optional_service() {
        let mut panel = LibraryPanel::default();
        let ctx = egui::Context::default();
        panel.poll(&ctx);
        panel.guard_close(false);
        assert!(panel.service.is_none());
        assert!(panel.view.is_none());
        assert!(panel.watch.is_none());
        assert!(!panel.watch_enabled);
        assert!(!panel.visible);
        panel.toggle();
        assert!(panel.visible);
        assert!(panel.service.is_none());
        panel.toggle();
        panel.poll(&ctx);
        assert!(panel.service.is_none());
        assert!(panel.watch.is_none());
    }
}

#[cfg(test)]
mod photo_selection_tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    fn fixture() -> (PathBuf, LibraryPanel) {
        let root = std::env::temp_dir().join(format!(
            "focusview-photo-selection-ui-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let panel = LibraryPanel {
            catalog_override: Some(root.join("catalog.ron")),
            ..Default::default()
        };
        (root, panel)
    }
    fn clean(root: PathBuf) {
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn selected_album_creation_switches_to_the_committed_album_and_missing_paths_do_not_switch() {
        let (root, mut panel) = fixture();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([3, 7, 11, 255]))
            .save(root.join("owned.png"))
            .unwrap();
        let ctx = egui::Context::default();
        panel.activate();
        let settle = |panel: &mut LibraryPanel| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                panel.poll(&ctx);
                if !panel.busy && panel.query_at.is_none() {
                    break;
                }
                assert!(Instant::now() < deadline, "{}", panel.status);
                std::thread::yield_now();
            }
        };
        settle(&mut panel);
        panel.send(Command::RebuildRoot(root.clone()));
        settle(&mut panel);
        panel.send(Command::CreateSelectedAlbum(
            " Group বাংলা ".into(),
            vec![root.join("owned.png")],
        ));
        settle(&mut panel);
        let id = panel.query.album.unwrap();
        assert_eq!(panel.target_album, Some(id));
        assert_eq!(panel.view.as_ref().unwrap().entries.len(), 1);
        assert!(
            panel
                .view
                .as_ref()
                .unwrap()
                .albums
                .iter()
                .any(|a| a.0 == id && a.1 == "Group বাংলা" && a.2 == 1)
        );
        panel.send(Command::CreateSelectedAlbum(
            "Invalid".into(),
            vec![root.join("missing.png")],
        ));
        settle(&mut panel);
        assert_eq!(panel.query.album, Some(id));
        assert!(panel.pending_selected_album.is_none());
        panel.guard_close(true);
        let deadline = Instant::now() + Duration::from_secs(10);
        while panel.service.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        clean(root);
    }
    #[test]
    fn hidden_photo_request_preserves_saved_bytes_and_releases_owned_service_on_success_or_error() {
        for corrupt in [false, true] {
            let (root, mut panel) = fixture();
            let path = root.join("catalog.ron");
            if corrupt {
                fs::write(&path, b"corrupt derived test catalog").unwrap();
            }
            let before = fs::read(&path).ok();
            let ctx = egui::Context::default();
            panel.request_photo_paths(1000).unwrap();
            let mut result = None;
            let deadline = Instant::now() + Duration::from_secs(8);
            while panel.service.is_some() || result.is_none() {
                panel.poll(&ctx);
                if let Some(value) = panel.take_photo_paths() {
                    result = Some(value);
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
            if corrupt {
                assert!(result.unwrap().is_err());
            } else {
                assert!(matches!(result.unwrap(),Ok((0,paths)) if paths.is_empty()));
            }
            assert!(panel.photos.is_none());
            assert!(!panel.enabled);
            assert!(panel.watch.is_none());
            assert!(panel.view.is_none());
            assert_eq!(fs::read(&path).ok(), before);
            let lease = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path.with_extension("ron.lock"))
                .unwrap();
            lease.try_lock().unwrap();
            drop(lease);
            clean(root);
        }
    }
    #[test]
    fn abandoning_hidden_photo_request_drains_without_derived_catalog_publication() {
        let (root, mut panel) = fixture();
        let ctx = egui::Context::default();
        panel.request_photo_paths(1000).unwrap();
        panel.cancel_photo_paths();
        let deadline = Instant::now() + Duration::from_secs(8);
        while panel.service.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(panel.take_photo_paths().is_none());
        assert!(panel.photos.is_none());
        assert!(panel.watch.is_none());
        assert!(!root.join("catalog.ron").exists());
        clean(root);
    }
    #[test]
    fn typed_selection_releases_hidden_owner_and_never_delivers_a_cancelled_reply_to_the_next_job()
    {
        let (root, mut panel) = fixture();
        let ctx = egui::Context::default();
        panel.request_photo_stamps(false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut result = None;
        while panel.service.is_some() || result.is_none() {
            panel.poll(&ctx);
            if let Some(value) = panel.take_photo_stamps() {
                result = Some(value);
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(matches!(result.unwrap(),Ok((0,stamps))if stamps.is_empty()));
        assert!(!root.join("catalog.ron").exists());
        fs::write(root.join("fixture.png"), b"disposable catalog-only photo").unwrap();
        panel.visible = true;
        panel.activate();
        while panel.busy {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        panel.send(Command::RebuildRoot(root.clone()));
        while panel.busy {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        panel.query.minimum_rating = 5;
        panel.query_at = None;
        panel.request_photo_stamps(false).unwrap();
        panel.poll(&ctx);
        assert!(matches!(panel.stamps, Some(selection::Job::Waiting { .. })));
        panel.cancel_photo_stamps();
        panel.request_photo_stamps(true).unwrap();
        let result = loop {
            panel.poll(&ctx);
            if let Some(result) = panel.take_photo_stamps() {
                break result;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        };
        assert!(
            result.unwrap().1.is_empty(),
            "A cancelled whole-library reply must not satisfy a later filtered request"
        );
        panel.deactivate();
        while panel.service.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        clean(root);
    }
}
