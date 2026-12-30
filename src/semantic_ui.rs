//! Optional meaning-search host. Catalog selection and inference stay on their own workers.
mod backend;
mod results;
use crate::library_ui::LibraryPanel;
use eframe::egui::{self, Ui};
use focusview_semantic::index::{FileIdentity, Hit};
use focusview_semantic_index::{Command, Outcome, Report, Service, UNIX_EPOCH_TICKS};
use std::{path::PathBuf, time::Duration};
enum Selection {
    Index,
    Final,
    Search(String),
}
#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    service: Option<Service>,
    pending: Option<Selection>,
    proposal: Option<Vec<FileIdentity>>,
    query: String,
    hits: Vec<Hit>,
    results: results::State,
    status: String,
    last_index: String,
    report: Option<Report>,
    reconcile: bool,
    confirm_clear: bool,
    confirm_recover: bool,
    stopping: bool,
    closing: bool,
    indexing: bool,
    #[cfg(test)]
    bounds: Option<egui::Rect>,
}
fn index_path() -> Result<PathBuf, String> {
    let path = if let Some(path) = std::env::var_os("FOCUSVIEW_SEMANTIC_INDEX") {
        PathBuf::from(path)
    } else {
        PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .ok_or("Local application-data directory unavailable.")?,
        )
        .join("FocusViewRust")
        .join("semantic-index.bin")
    };
    if !path.is_absolute() || path.extension().is_none_or(|e| e != "bin") {
        return Err("Semantic index must be an absolute private .bin path.".into());
    }
    Ok(path)
}
fn identities(stamps: Vec<focusview_library::PhotoStamp>) -> Result<Vec<FileIdentity>, String> {
    if stamps.len() > focusview_semantic::index::MAX_ENTRIES {
        return Err("Semantic selection exceeds 250,000 photos.".into());
    }
    stamps
        .into_iter()
        .map(|s| {
            if s.modified_subsec_ns >= 1_000_000_000 {
                return Err("Invalid saved timestamp; refresh the library folder.".into());
            }
            let ticks = i64::try_from(s.modified_ms)
                .ok()
                .and_then(|ms| ms.checked_mul(10_000))
                .and_then(|t| t.checked_add(i64::from(s.modified_subsec_ns % 1_000_000) / 100))
                .and_then(|t| t.checked_add(UNIX_EPOCH_TICKS))
                .ok_or("Saved timestamp is out of range.")?;
            FileIdentity::new(
                s.path.to_str().ok_or("Semantic paths must be Unicode.")?,
                i64::try_from(s.bytes).map_err(|_| "Saved file size is out of range.")?,
                ticks,
            )
        })
        .collect()
}
impl Panel {
    pub fn toggle(&mut self, library: &mut LibraryPanel) {
        if self.visible {
            self.hide(library);
        } else {
            self.visible = true;
        }
    }
    pub fn hide(&mut self, library: &mut LibraryPanel) {
        self.visible = false;
        library.cancel_photo_stamps();
        self.pending = None;
        self.proposal = None;
        self.reconcile = false;
        self.confirm_recover = false;
        self.hits.clear();
        self.results = Default::default();
        self.deactivate();
    }
    fn activate(&mut self) {
        if self.service.is_some() || self.stopping || self.closing {
            return;
        }
        self.status = "Opening the local meaning index…".into();
        self.hits.clear();
        self.results = Default::default();
        match index_path().and_then(|index| {
            let root = crate::model_ui::private_root()?;
            Service::start(
                index,
                backend::ClipBackend::new(root.join("clip"), root.join("onnx-1.24.4")),
            )
        }) {
            Ok(service) => self.service = Some(service),
            Err(error) => self.status = error,
        }
    }
    fn deactivate(&mut self) {
        if let Some(service) = &mut self.service {
            service.begin_close();
            self.stopping = true;
        }
    }
    fn send(&mut self, command: Command) {
        let indexing = matches!(&command, Command::Index(_));
        let status = match &command {
            Command::Index(_) => "Indexing saved photos locally…",
            Command::Search { .. } => "Encoding the query and ranking eligible photos…",
            Command::Reconcile(_) => "Refreshing saved index membership…",
            Command::Clear => "Clearing the private meaning index…",
            Command::Recover => "Preserving the previous index for recovery…",
            Command::Unload => "Unloading local models…",
        };
        if let Some(service) = &mut self.service {
            match service.submit(command) {
                Ok(_) => {
                    self.status = status.into();
                    self.indexing = indexing;
                }
                Err(error) => self.status = error,
            }
        }
    }
    fn select(&mut self, selection: Selection, library: &mut LibraryPanel) {
        let filtered = matches!(selection, Selection::Search(_));
        if filtered {
            self.hits.clear();
            self.results = Default::default();
        }
        match library.request_photo_stamps(filtered) {
            Ok(()) => {
                self.pending = Some(selection);
                self.status = "Reading saved library selection…".into();
            }
            Err(error) => {
                self.reconcile = false;
                self.status = error;
            }
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context, library: &mut LibraryPanel) {
        if self.pending.is_some()
            && let Some(result) = library.take_photo_stamps()
        {
            let selection = self.pending.take().expect("checked selection");
            match result.and_then(|(_, stamps)| identities(stamps)) {
                Ok(files) => match selection {
                    Selection::Index => {
                        self.status = format!(
                            "{} saved photos selected. Confirm local indexing below.",
                            files.len()
                        );
                        self.proposal = Some(files);
                    }
                    Selection::Final => self.send(Command::Reconcile(files)),
                    Selection::Search(query) => self.send(Command::Search {
                        query,
                        eligible: files,
                        maximum: 500,
                    }),
                },
                Err(error) => {
                    self.reconcile = false;
                    self.status = error;
                }
            }
        }
        if let Some(service) = &mut self.service
            && let Some(event) = service.poll()
        {
            self.report = event.report;
            self.indexing = false;
            match event.outcome {
                Outcome::Ready => self.status = self
                    .report
                    .as_ref()
                    .and_then(|r| r.last_error.clone())
                    .unwrap_or_else(|| {
                        "Meaning search is ready. Install CLIP and ONNX in MODELS before indexing."
                            .into()
                    }),
                Outcome::Indexed { first_error } => {
                    self.status = format!(
                        "Indexing: {} added · {} cached · {} skipped · {} saved.{}",
                        event.progress.added,
                        event.progress.cached,
                        event.progress.skipped,
                        event.progress.checkpointed,
                        first_error.map_or(String::new(), |e| format!(" {e}"))
                    );
                    self.last_index = self.status.clone();
                    if !self.stopping {
                        self.reconcile = true;
                    }
                }
                Outcome::Reconciled => {
                    self.reconcile = false;
                    self.status = format!(
                        "{} Membership refreshed. {} indexed photos.",
                        self.last_index,
                        self.report.as_ref().map_or(0, |r| r.entries)
                    );
                }
                Outcome::Found(hits) => {
                    if !self.stopping {
                        self.status = format!(
                            "{} meaning results in the current library filters.",
                            hits.len()
                        );
                        self.hits = hits;
                        self.results = Default::default();
                    }
                }
                Outcome::Cleared => {
                    self.hits.clear();
                    self.results = Default::default();
                    self.status =
                        "Local meaning index cleared. Models and originals retained.".into();
                }
                Outcome::Recovered(backup) => {
                    self.confirm_recover = false;
                    self.hits.clear();
                    self.results = Default::default();
                    self.status = format!(
                        "Previous index preserved at {}. Ready to build a fresh local index.",
                        backup.display()
                    );
                }
                Outcome::Unloaded => {
                    self.status =
                        "CLIP sessions unloaded; the saved index remains available.".into()
                }
                Outcome::Cancelled => {
                    self.reconcile = false;
                    self.status = format!(
                        "Cancelled. {} completed entries saved; indexing can resume.",
                        event.progress.checkpointed
                    );
                }
                Outcome::Failed(error) => {
                    self.reconcile = false;
                    self.status = error;
                    if self.report.is_none() {
                        service.begin_close();
                        self.stopping = true;
                    }
                }
            }
        }
        if self.reconcile
            && self.pending.is_none()
            && !self.stopping
            && self.service.as_ref().is_some_and(|s| !s.is_busy())
            && library.can_select_photos()
        {
            self.select(Selection::Final, library);
        }
        if self.stopping && self.service.as_mut().is_some_and(Service::finish_close) {
            self.service = None;
            self.stopping = false;
            self.status = format!("Meaning search is off. {}", self.status);
        }
        if self.pending.is_some()
            || self.reconcile
            || self.stopping
            || self.service.as_ref().is_some_and(Service::is_busy)
        {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
    pub fn guard_close(&mut self, requested: bool, library: &mut LibraryPanel) -> Option<bool> {
        let begin = requested && !self.closing;
        self.closing = requested;
        if begin {
            self.hide(library);
        }
        self.closing.then_some(self.service.is_none())
    }
    pub fn show(&mut self, ctx: &egui::Context, library: &mut LibraryPanel) -> Option<PathBuf> {
        if !self.visible {
            return None;
        }
        let mut open = true;
        let mut intent = None;
        let available = (ctx.content_rect().size() - egui::vec2(24., 24.)).max(egui::vec2(1., 1.));
        let shown = egui::Window::new("MEANING SEARCH")
            .id(egui::Id::new("focusview-meaning-search"))
            .open(&mut open)
            .default_size([650., 560.])
            .max_size(available)
            .vscroll(true)
            .show(ctx, |ui| {
                intent = self.body(ui, library);
            });
        #[cfg(test)]
        {
            self.bounds = shown.map(|r| r.response.rect);
        }
        #[cfg(not(test))]
        let _ = shown;
        if !open {
            self.hide(library);
        }
        intent
    }
    fn body(&mut self, ui: &mut Ui, library: &mut LibraryPanel) -> Option<PathBuf> {
        ui.label("Find photos by what they show. CLIP runs locally; English queries work best.");
        ui.small("Indexing reads your saved library photos and saves a private index. Downloaded models are managed in MODELS.");
        ui.label(&self.status);
        if let Some(report) = &self.report {
            ui.small(format!(
                "{} indexed · generation {} · {} bytes",
                report.entries, report.generation, report.stored_bytes
            ));
        }
        if self.service.is_none() {
            if !self.stopping && ui.button("ENABLE MEANING SEARCH").clicked() {
                self.activate();
            }
            return None;
        }
        if self.stopping {
            ui.spinner();
            return None;
        }
        let busy = self.service.as_ref().is_some_and(Service::is_busy);
        if self.report.as_ref().is_some_and(|r| r.recovery_required) {
            ui.label("The oversized index will be kept in a separate recovery folder. Your photos, catalog and models stay in place.");
            ui.add_enabled(
                !busy,
                egui::Checkbox::new(
                    &mut self.confirm_recover,
                    "Keep a backup and reset this private index",
                ),
            );
            if ui
                .add_enabled(
                    !busy && self.confirm_recover,
                    egui::Button::new("PRESERVE INDEX AND RESET"),
                )
                .clicked()
            {
                self.send(Command::Recover);
            }
            if busy {
                ui.spinner();
            }
            return None;
        }
        if busy {
            if self.indexing {
                let p = self.service.as_ref().expect("active service").progress();
                ui.label(format!(
                    "{} / {} examined · {} added · {} cached · {} skipped · {} saved",
                    p.examined, p.total, p.added, p.cached, p.skipped, p.checkpointed
                ));
            }
            ui.spinner();
            if ui.button("CANCEL").clicked() {
                self.service.as_ref().expect("active service").cancel();
            }
        }
        if self.pending.is_some() && ui.button("CANCEL LIBRARY SELECTION").clicked() {
            library.cancel_photo_stamps();
            self.pending = None;
            self.reconcile = false;
            self.status = "Selection cancelled.".into();
        }
        let ready = !busy && self.pending.is_none() && !self.reconcile;
        if let Some(proposal) = &self.proposal {
            ui.label(format!(
                "Index {} saved photos locally? Completed batches are kept if you cancel.",
                proposal.len()
            ));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(ready, egui::Button::new("INDEX LOCALLY"))
                    .clicked()
                {
                    let files = self.proposal.take().expect("shown proposal");
                    self.hits.clear();
                    self.send(Command::Index(files));
                }
                if ui.button("DISCARD SELECTION").clicked() {
                    self.proposal = None;
                }
            });
        } else {
            ui.add_enabled_ui(ready, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("INDEX SAVED LIBRARY…").clicked() {
                        self.select(Selection::Index, library);
                    }
                    if ui.button("UNLOAD MODELS").clicked() {
                        self.send(Command::Unload);
                    }
                });
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("e.g. a red car beside the sea")
                        .char_limit(focusview_semantic::MAX_QUERY_BYTES)
                        .desired_width(f32::INFINITY),
                );
                let submit = ui
                    .add_enabled(
                        !self.query.trim().is_empty(),
                        egui::Button::new("SEARCH CURRENT FILTERS"),
                    )
                    .clicked()
                    || (edit.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !self.query.trim().is_empty());
                if submit {
                    self.select(Selection::Search(self.query.trim().to_owned()), library);
                }
                ui.checkbox(
                    &mut self.confirm_clear,
                    "Confirm clearing the private meaning index",
                );
                if ui
                    .add_enabled(self.confirm_clear, egui::Button::new("CLEAR INDEX"))
                    .clicked()
                {
                    self.confirm_clear = false;
                    self.send(Command::Clear);
                }
            });
        }
        ui.separator();
        self.result_rows(ui).0
    }
    fn result_rows(&mut self, ui: &mut Ui) -> results::Drawn {
        self.results.show(ui, &self.hits)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn result_keyboard_end_reaches_the_last_virtual_row_and_enter_returns_only_an_intent() {
        let mut panel = Panel {
            hits: (0..500)
                .map(|i| Hit {
                    path: std::env::temp_dir()
                        .join(format!("focusview-meaning-keyboard-{i:04}.png"))
                        .to_string_lossy()
                        .into_owned(),
                    score: 0.5,
                })
                .collect(),
            ..Default::default()
        };
        let expected = PathBuf::from(&panel.hits[499].path);
        let ctx = egui::Context::default();
        let mut observed = None;
        let mut opened = None;
        for frame in 0..10 {
            let events = match frame {
                3 | 4 => {
                    let pos = panel
                        .results
                        .rows
                        .get(&0)
                        .expect("first virtual row")
                        .center();
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: frame == 3,
                            modifiers: Default::default(),
                        },
                    ]
                }
                5 | 6 => vec![egui::Event::Key {
                    key: egui::Key::End,
                    physical_key: None,
                    pressed: frame == 5,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                7 | 8 => vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: frame == 7,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                _ => vec![],
            };
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(820., 480.),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    egui::Window::new("MEANING SEARCH")
                        .id(egui::Id::new("focusview-meaning-search"))
                        .default_size([650., 340.])
                        .vscroll(true)
                        .show(&ctx, |ui| {
                            let (intent, rows) = panel.result_rows(ui);
                            if intent.is_some() {
                                opened = intent;
                            }
                            observed = Some(rows.inner);
                        });
                },
            );
            output.textures_delta.clear();
        }
        let rows = observed.unwrap();
        assert!(rows.start > 480 && rows.contains(&499), "{rows:?}");
        assert_eq!(opened, Some(expected));
    }
    #[test]
    fn nested_result_list_scrolls_beyond_first_page_without_expanding_for_long_names() {
        let mut panel = Panel {
            hits: (0..500)
                .map(|i| Hit {
                    path: std::env::temp_dir()
                        .join(format!("{i:04}-{}.png", "long-photo-name-".repeat(16)))
                        .to_string_lossy()
                        .into_owned(),
                    score: 0.5,
                })
                .collect(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        ctx.style_mut_of(egui::Theme::Dark, |s| {
            s.spacing.interact_size.y = 36.;
            s.spacing.button_padding = egui::vec2(10., 7.);
            s.spacing.item_spacing = egui::vec2(8., 6.);
        });
        let mut observed = None;
        for frame in 0..8 {
            let events = if frame == 3 {
                let center = observed
                    .as_ref()
                    .map(|(_, rect): &(std::ops::Range<usize>, egui::Rect)| rect.center())
                    .unwrap();
                vec![
                    egui::Event::PointerMoved(center),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0., -600.),
                        phase: egui::TouchPhase::Move,
                        modifiers: Default::default(),
                    },
                ]
            } else {
                vec![]
            };
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(820., 480.),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    let shown = egui::Window::new("MEANING SEARCH")
                        .id(egui::Id::new("focusview-meaning-search"))
                        .default_size([650., 340.])
                        .max_width(700.)
                        .vscroll(true)
                        .show(&ctx, |ui| {
                            let (_, rows) = panel.result_rows(ui);
                            observed = Some((rows.inner, rows.inner_rect));
                        })
                        .unwrap();
                    assert!(
                        shown.response.rect.width() <= 700.,
                        "Long names must remain bounded"
                    );
                },
            );
            output.textures_delta.clear();
        }
        assert!(
            observed.unwrap().0.start > 0,
            "Nested result wheel must reach rows beyond the first page"
        );
    }
    #[test]
    fn saved_metadata_conversion_retains_100ns_ticks_and_rejects_invalid_values() {
        let path = std::env::temp_dir().join("focusview-frozen-photo.png");
        let stamp = focusview_library::PhotoStamp {
            path,
            bytes: 42,
            modified_ms: 1123,
            modified_subsec_ns: 123_456_789,
        };
        let file = identities(vec![stamp.clone()]).unwrap().remove(0);
        assert_eq!(file.modified_ticks, UNIX_EPOCH_TICKS + 11_234_567);
        assert_eq!(file.size, 42);
        assert!(
            identities(vec![focusview_library::PhotoStamp {
                modified_subsec_ns: 1_000_000_000,
                ..stamp.clone()
            }])
            .is_err()
        );
        assert!(
            identities(vec![focusview_library::PhotoStamp {
                modified_ms: u64::MAX,
                ..stamp.clone()
            }])
            .is_err()
        );
        assert!(
            identities(vec![focusview_library::PhotoStamp {
                bytes: u64::MAX,
                ..stamp
            }])
            .is_err()
        );
    }
    #[test]
    fn unopened_meaning_panel_is_dormant_and_fits_short_viewport() {
        let mut panel = Panel {
            visible: true,
            ..Default::default()
        };
        let mut library = LibraryPanel::default();
        let ctx = egui::Context::default();
        let size = egui::vec2(820., 380.);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |_| {
                panel.show(&ctx, &mut library);
            },
        );
        output.textures_delta.clear();
        let bounds = panel.bounds.unwrap();
        assert!(
            bounds.max.x <= size.x && bounds.max.y <= size.y,
            "{bounds:?}"
        );
        assert!(panel.service.is_none() && panel.pending.is_none() && panel.report.is_none());
        assert!(library.can_select_photos());
    }
}
