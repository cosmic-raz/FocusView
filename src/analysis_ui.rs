//! Optional analysis surface; service owns all I/O/native work. Viewer routes intents.
mod backend;
pub mod current;
mod proposal;
use eframe::egui::{self, NumExt, Ui};
use focusview_analysis::{Command, Event, Hit, Limits, Service};
use proposal::{Action, Proposal};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    service: Option<Service>,
    status: String,
    text: String,
    query: String,
    hits: Vec<Hit>,
    stopping: bool,
    closing: bool,
    confirm_batch: Option<Proposal>,
    text_source: Option<PathBuf>,
    confirm_clear: bool,
    library_pending: Option<Action>,
    result_source: Option<PathBuf>,
    discard_current: bool,
    #[cfg(test)]
    buttons: std::collections::HashMap<&'static str, egui::Rect>,
    #[cfg(test)]
    bounds: Option<egui::Rect>,
}
fn cache_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("FOCUSVIEW_ANALYSIS_CACHE") {
        let path = PathBuf::from(path);
        if !path.is_absolute() || path.extension().is_none_or(|e| e != "ron") {
            return Err("FOCUSVIEW_ANALYSIS_CACHE must be an absolute private .ron path.".into());
        }
        return Ok(path);
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("FocusViewRust").join("analysis").join("cache.ron"))
        .ok_or("Local application-data directory is unavailable.".into())
}
impl Panel {
    pub fn presentation_changed(&mut self) {
        self.text.clear();
        self.text_source = None;
        // Ignore an already completed old-presentation event as well as a
        // cancelled active request. The capture also has an epoch guard.
        self.discard_current = true;
        if let Some(service) = &mut self.service {
            service.cancel();
        }
    }
    pub fn poll_library(
        &mut self,
        ctx: &egui::Context,
        library: &mut crate::library_ui::LibraryPanel,
    ) {
        if self.library_pending.is_some() && (!self.visible || self.stopping || self.closing) {
            library.cancel_photo_paths();
            self.library_pending = None;
        }
        if let Some(result) = library.take_photo_paths()
            && let Some(action) = self.library_pending.take()
        {
            match result {
                Ok((generation, paths)) if !paths.is_empty() => {
                    self.status = format!(
                        "Saved library generation {generation}: {} photos selected for confirmation (up to {}).",
                        paths.len(),
                        action.limit()
                    );
                    self.confirm_batch = Some(Proposal { action, paths });
                    self.confirm_clear = false;
                }
                Ok(_) => {
                    self.status =
                        "Add a folder to the local library before analyzing saved photos.".into()
                }
                Err(error) => self.status = error,
            }
        }
        if self.library_pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
    fn button(&mut self, ui: &mut Ui, label: &'static str, enabled: bool) -> bool {
        let response = ui.add_enabled(enabled, egui::Button::new(label));
        #[cfg(test)]
        self.buttons.insert(label, response.rect);
        response.clicked()
    }
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        if !self.visible {
            self.deactivate();
        }
    }
    pub fn deactivate(&mut self) {
        if let Some(s) = &mut self.service {
            s.request_stop();
            self.stopping = true;
            self.status = "Stopping local analysis…".into();
        }
        self.confirm_batch = None;
        self.confirm_clear = false;
    }
    fn activate(&mut self) {
        if self.service.is_some() {
            return;
        }
        match cache_path()
            .and_then(|p| Service::start(p, Limits::default(), || Ok(backend::Local::default())))
        {
            Ok(s) => {
                self.service = Some(s);
                self.stopping = false;
                self.status = "Loading private analysis cache…".into();
            }
            Err(e) => self.status = e,
        }
    }
    fn send(&mut self, command: Command) {
        if let Some(s) = &mut self.service {
            self.hits.clear();
            self.result_source = match &command {
                Command::Similar { source, .. } => Some(source.clone()),
                _ => None,
            };
            match s.submit(command) {
                Ok(()) => {
                    self.discard_current = false;
                    self.status = "Working locally…".into();
                }
                Err(e) => self.status = e,
            }
        }
    }
    fn propose_folder(&mut self, action: Action, folder: &[PathBuf]) {
        let paths = folder
            .iter()
            .filter(|p| is_photo(p))
            .take(action.limit())
            .cloned()
            .collect();
        self.confirm_batch = Some(Proposal { action, paths });
        self.confirm_clear = false;
    }
    fn select_library(&mut self, action: Action, library: &mut crate::library_ui::LibraryPanel) {
        match library.request_photo_paths(action.limit()) {
            Ok(()) => {
                self.library_pending = Some(action);
                self.confirm_batch = None;
                self.confirm_clear = false;
                self.status = "Reading saved library; no roots rescanned…".into();
            }
            Err(error) => self.status = error,
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(s) = &mut self.service {
            if let Some(event) = s.poll() {
                let discard_current = std::mem::take(&mut self.discard_current);
                match event {
                    Event::Ready {
                        generation,
                        entries,
                        message,
                        text,
                        text_source,
                        hits,
                    } => {
                        self.status =
                            format!("{message} Cache: {entries} images · generation {generation}.");
                        if let Some(text) = text
                            && !discard_current
                        {
                            self.text = text;
                            self.text_source = text_source;
                        }
                        self.hits = hits;
                    }
                    Event::Error { message, fatal } => {
                        self.status = message;
                        if fatal {
                            self.stopping = true;
                            s.request_stop();
                        }
                    }
                }
            }
            if self.stopping && s.is_finished() {
                let _ = s.finish();
                self.service = None;
                self.stopping = false;
                self.status = if self.status == "Stopping local analysis…" {
                    "Local analysis is off.".into()
                } else {
                    format!("Local analysis is off. {}", self.status)
                };
            } else if s.is_finished() && !self.stopping {
                self.status = "Analysis worker stopped. Deactivate and enable again.".into();
                self.stopping = true;
            }
        }
        if self.service.as_ref().is_some_and(|s| s.is_busy()) || self.stopping {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
    /// Return close readiness. The host combines it with every other close barrier.
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        let begin = requested && !self.closing;
        self.closing = requested;
        if begin {
            self.deactivate();
        }
        self.closing.then_some(self.service.is_none())
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current: Option<&Path>,
        bitmap: Option<&std::sync::Arc<dyn focusview_analysis::Bitmap>>,
        folder: &[PathBuf],
        library: &mut crate::library_ui::LibraryPanel,
    ) -> Option<PathBuf> {
        if !self.visible {
            return None;
        }
        let mut open = true;
        let mut target = None;
        let available =
            (ctx.content_rect().size() - egui::vec2(24.0, 32.0)).at_least(egui::vec2(120.0, 120.0));
        let _shown = egui::Window::new("LOCAL ANALYSIS").id(egui::Id::new("focusview-analysis-panel")).open(&mut open).default_size([590.0,580.0]).max_size(available).vscroll(true).show(ctx,|ui| {
            ui.label("Recognize text and find visually similar images on this PC. Scans are explicit; originals stay unchanged.");
            ui.label("Text and visual hashes stay in a removable private cache. Showing this panel starts no scan.");
            ui.horizontal(|ui| {
                if self.service.is_none(){if ui.button("ENABLE LOCAL ANALYSIS").clicked(){self.activate();}}
                else if ui.add_enabled(!self.stopping,egui::Button::new("DEACTIVATE")).clicked(){self.deactivate();}
                if self.service.as_ref().is_some_and(Service::is_busy) && ui.button("CANCEL SCAN").clicked() && let Some(s)=&self.service { s.cancel(); }
            });
            ui.separator();
            if self.library_pending.is_some() && ui.button("CANCEL LIBRARY SELECTION").clicked(){library.cancel_photo_paths();self.library_pending=None;self.status="Saved-library selection cancelled.".into();}
            let ready=self.service.as_ref().is_some_and(|s|!s.is_busy()) && !self.stopping && self.library_pending.is_none();
            ui.add_enabled_ui(ready,|ui| {
                ui.horizontal_wrapped(|ui| {
                    if self.button(ui,"SCAN CURRENT IMAGE",current.is_some_and(is_photo)&&bitmap.is_some()) && let (Some(path),Some(bitmap))=(current,bitmap) {self.text.clear();self.text_source=None;self.send(Command::RecognizeCurrent{source:path.to_path_buf(),bitmap:bitmap.clone()});}
                    if self.button(ui,"SCAN THIS FOLDER…",folder.iter().any(|p|is_photo(p))){self.propose_folder(Action::Ocr,folder);}
                    if ui.button("SCAN SAVED LIBRARY…").clicked(){self.select_library(Action::Ocr,library);}
                });
                ui.horizontal_wrapped(|ui| {
                    if self.button(ui,"FIND SIMILAR HERE…",current.is_some_and(is_photo)) && let Some(path)=current {self.propose_folder(Action::Similar(path.to_path_buf()),folder);}
                    if self.button(ui,"FIND SIMILAR IN LIBRARY…",current.is_some_and(is_photo)) && let Some(path)=current {self.select_library(Action::Similar(path.to_path_buf()),library);}
                    if ui.button("CLEAR DERIVED DATA…").clicked(){self.confirm_clear=true;self.confirm_batch=None;}
                });
                if let Some((prompt,label)) = self.confirm_batch.as_ref().map(|p|(p.action.prompt(p.paths.len()),p.action.label())) {
                    ui.label(prompt);
                    ui.horizontal(|ui| {
                        if self.button(ui,label,true) && let Some(proposal) = self.confirm_batch.take() { self.send(proposal.action.command(proposal.paths)); }
                        if ui.button("CANCEL INDEX").clicked() { self.confirm_batch = None; }
                    });
                }
                if self.confirm_clear {
                    ui.label("Remove all cached OCR text and visual hashes? Original media and the library catalog are preserved.");
                    ui.horizontal(|ui| {
                        if ui.button("CONFIRM CLEAR DERIVED DATA").clicked(){self.confirm_clear=false;self.send(Command::Clear);}
                        else if ui.button("KEEP CACHED DATA").clicked(){self.confirm_clear=false;}
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("Cached text:");
                    let id = ui.make_persistent_id("cached-text-query");
                    if ui.is_enabled() {
                        crate::browser_ui::accept_accessible_value(ui.ctx(), id, &mut self.query, 256);
                    }
                    let query = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .id(id)
                            .char_limit(256)
                            .desired_width(190.),
                    );
                    ui.ctx().accesskit_node_builder(id, |node| {
                        node.set_label("Search cached text");
                        node.set_value(self.query.clone());
                        if ui.is_enabled() {
                            node.add_action(egui::accesskit::Action::SetValue);
                        }
                    });
                    let enter = query.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if ui.button("SEARCH TEXT").clicked() || enter {
                        self.send(Command::Search(self.query.clone()));
                    }
                });
            });
            ui.label(&self.status);
            if let Some(s)=&self.service && s.is_busy(){ui.label(format!("Processed: {}",s.progress()));}
            ui.separator();ui.label("Recognized text");
            if let Some(path)=&self.text_source { ui.label(path.file_name().unwrap_or_default().to_string_lossy()); }
            let mut readonly=self.text.as_str();ui.add(egui::TextEdit::multiline(&mut readonly).desired_width(f32::INFINITY).desired_rows(5));
            if ui.add_enabled(!self.text.is_empty(),egui::Button::new("COPY TEXT")).clicked(){ui.ctx().copy_text(self.text.clone());}
            if let Some(source)=&self.result_source {ui.label(format!("Similar to: {}",source.file_name().unwrap_or_default().to_string_lossy()));}
            egui::ScrollArea::vertical().max_height(180.0).show(ui,|ui| {results(ui,&self.hits,&mut target);});
        });
        #[cfg(test)]
        {
            self.bounds = _shown.map(|shown| shown.response.rect);
        }
        if !open {
            self.visible = false;
            self.deactivate();
        }
        target
    }
}
fn is_photo(path: &Path) -> bool {
    crate::m5_formats::image(path)
}
fn results(ui: &mut Ui, hits: &[Hit], target: &mut Option<PathBuf>) {
    for hit in hits {
        ui.push_id(&hit.path, |ui| {
            if ui
                .button(hit.path.file_name().unwrap_or_default().to_string_lossy())
                .clicked()
            {
                *target = Some(hit.path.clone());
            }
            ui.label(&hit.excerpt);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Instant, SystemTime, UNIX_EPOCH},
    };
    struct Fake(Arc<AtomicUsize>);
    #[test]
    fn populated_analysis_stays_inside_a_short_viewport() {
        let ctx = egui::Context::default();
        let mut panel = Panel {
            visible: true,
            text: "Receipt number 4821".into(),
            status: "Completed local comparison with cached OCR retained".into(),
            result_source: Some(PathBuf::from("reference.png")),
            hits: (0..50)
                .map(|i| Hit {
                    path: PathBuf::from(format!("result-{i}.png")),
                    excerpt: "Distance 16 / 64".into(),
                    distance: Some(16),
                })
                .collect(),
            ..Default::default()
        };
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 380.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |_| {
                panel.show(
                    &ctx,
                    None,
                    None,
                    &[],
                    &mut crate::library_ui::LibraryPanel::default(),
                );
            });
            output.textures_delta.clear();
        }
        let bounds = panel.bounds.unwrap();
        assert!(
            bounds.min.y >= 0.0 && bounds.max.y <= 380.0,
            "analysis window exceeds the visible viewport: {bounds:?}"
        );
    }
    impl focusview_analysis::Backend for Fake {
        fn recognize(
            &mut self,
            _: &focusview_analysis::Identity,
            _: &AtomicBool,
        ) -> Result<String, String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok("headless coordination fixture".into())
        }
        fn hash_revision(&self) -> Option<u32> {
            Some(1)
        }
        fn average_hash(
            &mut self,
            _: &focusview_analysis::Identity,
            _: &AtomicBool,
        ) -> Result<u64, String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(0)
        }
    }
    fn frame(panel: &mut Panel, ctx: &egui::Context, folder: &[PathBuf], events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |_| {
            let mut library = crate::library_ui::LibraryPanel::default();
            panel.show(
                ctx,
                folder.first().map(PathBuf::as_path),
                None,
                folder,
                &mut library,
            );
        });
        output.textures_delta.clear();
    }
    fn click(panel: &mut Panel, ctx: &egui::Context, folder: &[PathBuf], label: &str) {
        let pos = panel.buttons[label].center();
        frame(
            panel,
            ctx,
            folder,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        frame(
            panel,
            ctx,
            folder,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
    }
    #[test]
    fn folder_confirmation_freezes_selection_before_navigation_changes_and_routes_only_confirmed_files()
     {
        let root = std::env::temp_dir().join(format!(
            "focusview-ocr-ui-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let a = root.join("a.png");
        let b = root.join("b.png");
        fs::write(&a, b"fake-backend image").unwrap();
        fs::write(&b, b"fake-backend image").unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let worker = Service::start(root.join("cache.ron"), Limits::default(), move || {
            Ok(Fake(count))
        })
        .unwrap();
        let ctx = egui::Context::default();
        let mut panel = Panel {
            visible: true,
            service: Some(worker),
            confirm_clear: true,
            ..Default::default()
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        while panel.service.as_ref().unwrap().is_busy() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let initial = vec![a.clone()];
        frame(&mut panel, &ctx, &initial, vec![]);
        frame(&mut panel, &ctx, &initial, vec![]);
        click(&mut panel, &ctx, &initial, "SCAN THIS FOLDER…");
        assert!(!panel.confirm_clear);
        assert_eq!(
            calls.load(Ordering::Relaxed),
            0,
            "proposal must not start work"
        );
        let changed = vec![a.clone(), b.clone()];
        frame(&mut panel, &ctx, &changed, vec![]);
        click(&mut panel, &ctx, &changed, "INDEX LOCALLY");
        while panel.service.as_ref().unwrap().is_busy() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            calls.load(Ordering::Relaxed),
            1,
            "files added after the proposal must not be silently included"
        );
        assert_eq!(
            panel
                .text_source
                .as_ref()
                .and_then(|p| p.file_name())
                .unwrap(),
            "a.png"
        );
        panel.deactivate();
        while panel.service.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let (store, snapshot) =
            focusview_analysis::Store::open(root.join("cache.ron"), Limits::default()).unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        drop(store);
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn similarity_confirmation_keeps_original_reference_and_selection_when_viewer_navigates() {
        let root = std::env::temp_dir().join(format!(
            "focusview-similarity-ui-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let paths = (0..4)
            .map(|i| {
                let path = root.join(format!("image-{i}.png"));
                fs::write(&path, b"fake-backend image").unwrap();
                path
            })
            .collect::<Vec<_>>();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let worker = Service::start(root.join("cache.ron"), Limits::default(), move || {
            Ok(Fake(count))
        })
        .unwrap();
        let ctx = egui::Context::default();
        let mut panel = Panel {
            visible: true,
            service: Some(worker),
            confirm_clear: true,
            ..Default::default()
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        while panel.service.as_ref().unwrap().is_busy() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let initial = paths[..2].to_vec();
        frame(&mut panel, &ctx, &initial, vec![]);
        frame(&mut panel, &ctx, &initial, vec![]);
        click(&mut panel, &ctx, &initial, "FIND SIMILAR HERE…");
        assert!(!panel.confirm_clear);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        let changed = vec![
            paths[2].clone(),
            paths[0].clone(),
            paths[1].clone(),
            paths[3].clone(),
        ];
        frame(&mut panel, &ctx, &changed, vec![]);
        click(&mut panel, &ctx, &changed, "COMPARE LOCALLY");
        while panel.service.as_ref().unwrap().is_busy() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert_eq!(panel.result_source.as_ref(), Some(&paths[0]));
        assert_eq!(panel.hits.len(), 1);
        assert_eq!(panel.hits[0].path.file_name().unwrap(), "image-1.png");
        panel.deactivate();
        while panel.service.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let (store, snapshot) =
            focusview_analysis::Store::open(root.join("cache.ron"), Limits::default()).unwrap();
        assert_eq!(snapshot.entries.len(), 2);
        drop(store);
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(root).unwrap();
    }
}
