//! Optional session composition and native controls. Viewer callbacks are
//! bounded typed intents; catalog/action/lifetime rules live in the core crate.
use eframe::egui;
use focusview_components::{actions as a, catalog, host::Host, runtime::*, *};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Fit,
    ActualSize,
    ToggleFilmstrip,
    HideFilmstrip,
    UninstallMediaEngine,
}
/// Read modifiers from key-down: fast chords can release Ctrl in the same frame.
pub fn shortcut(events: &[egui::Event]) -> Option<&'static str> {
    events.iter().find_map(|event| match event {
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            repeat: false,
            ..
        } => {
            if modifiers.matches_exact(egui::Modifiers::CTRL) {
                match key {
                    egui::Key::Num0 => Some("viewer.fit"),
                    egui::Key::Num1 => Some("viewer.actual-size"),
                    _ => None,
                }
            } else if !modifiers.any() && *key == egui::Key::S {
                Some("filmstrip.toggle")
            } else {
                None
            }
        }
        _ => None,
    })
}
#[derive(Default)]
struct Bridge {
    queue: Mutex<VecDeque<Command>>,
    image_available: AtomicBool,
    viewer_available: AtomicBool,
}
fn lock<T>(v: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    v.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
impl Bridge {
    fn send(&self, command: Command) -> Result<()> {
        let mut queue = lock(&self.queue);
        if queue.len() == 32 {
            return Err(Error::Limit);
        }
        queue.push_back(command);
        Ok(())
    }
}
impl FilmstripHost for Bridge {
    fn available(&self) -> bool {
        self.viewer_available.load(Ordering::Acquire)
    }
    fn toggle(&self, cancel: &Cancellation) -> a::ActionResult {
        if cancel.is_cancelled() {
            return a::ActionResult::new(a::Outcome::Cancelled, "action-cancelled");
        }
        if !self.available() {
            return a::ActionResult::new(a::Outcome::Unavailable, "viewer-unavailable");
        }
        match self.send(Command::ToggleFilmstrip) {
            Ok(()) => a::ActionResult::success(),
            Err(_) => a::ActionResult::new(a::Outcome::Unavailable, "command-queue-full"),
        }
    }
    fn release(&self, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        self.send(Command::HideFilmstrip)
    }
}
struct ViewerAction {
    descriptor: a::Descriptor,
    command: Command,
    bridge: Arc<Bridge>,
}
impl a::Action for ViewerAction {
    fn descriptor(&self) -> &a::Descriptor {
        &self.descriptor
    }
    fn available(&self) -> bool {
        self.bridge.image_available.load(Ordering::Acquire)
            && self.bridge.viewer_available.load(Ordering::Acquire)
    }
    fn execute(&self, _: &a::Invocation, cancel: &Cancellation) -> a::ActionResult {
        if cancel.is_cancelled() {
            return a::ActionResult::new(a::Outcome::Cancelled, "action-cancelled");
        }
        if !self.available() {
            return a::ActionResult::new(a::Outcome::Unavailable, "image-not-open");
        }
        match self.bridge.send(self.command) {
            Ok(()) => a::ActionResult::success(),
            Err(_) => a::ActionResult::new(a::Outcome::Unavailable, "command-queue-full"),
        }
    }
}
struct Session {
    runtime: Runtime,
    actions: a::Registry,
    _actions: Vec<a::Registration>,
    _factory: FactoryLease,
}
impl Session {
    fn new(preferences: &BTreeMap<String, bool>, bridge: Arc<Bridge>) -> Result<Self> {
        // The reference's external Local Intelligence worker is not shipped by
        // this Rust application. M6's independent in-process adapters remain
        // separate; do not advertise them as an external component runtime.
        let installed = catalog::official()
            .into_iter()
            .filter(|d| d.id.as_str() != catalog::LOCAL_INTELLIGENCE)
            .map(|d| d.id)
            .collect();
        let host = Arc::new(Host::official(
            preferences,
            &installed,
            [Id::new(catalog::FILMSTRIP)?].into(),
        )?);
        let actions = a::Registry::default();
        let registry = actions.clone();
        let service = bridge.clone();
        let runtime = Runtime::new(host, move |id| {
            Ok(ContextLease::new(
                id.clone(),
                registry.clone(),
                Services {
                    filmstrip: if id.as_str() == catalog::FILMSTRIP {
                        Some(service.clone())
                    } else {
                        None
                    },
                },
            ))
        });
        let factory = runtime.register_factory(
            Id::new(catalog::FILMSTRIP)?,
            Arc::new(|| {
                let executable = std::env::current_exe().map_err(|_| Error::FactoryMissing)?;
                focusview_components_windows::load_filmstrip(
                    executable.parent().ok_or(Error::FactoryMissing)?,
                )
            }),
        )?;
        let mut bindings = Vec::new();
        for (name, label, command) in [
            ("viewer.fit", "Fit to Window", Command::Fit),
            ("viewer.actual-size", "Actual Size", Command::ActualSize),
        ] {
            bindings.push(actions.register(Arc::new(ViewerAction {
                descriptor: a::Descriptor {
                    id: Id::new(name)?,
                    name: label.into(),
                    category: "Viewer".into(),
                    owner: Id::new("focusview.core")?,
                    risk: a::Risk::Safe,
                    parameters: vec![],
                },
                command,
                bridge: bridge.clone(),
            }))?);
        }
        Ok(Self {
            runtime,
            actions,
            _actions: bindings,
            _factory: factory,
        })
    }
}

pub struct Panel {
    pub message: String,
    desired: BTreeMap<String, bool>,
    effective: BTreeMap<String, bool>,
    bridge: Arc<Bridge>,
    session: Option<Session>,
    media_installer: focusview_media::MediaComponentInstaller,
    dll_picker: Option<JoinHandle<Option<PathBuf>>>,
    confirm_media_install: bool,
}
impl Panel {
    pub fn new(preferences: &BTreeMap<String, bool>) -> Self {
        let desired = catalog::normalize_preferences(preferences);
        Self {
            message: String::new(),
            effective: desired.clone(),
            desired,
            bridge: Arc::default(),
            session: None,
            media_installer: focusview_media::MediaComponentInstaller::new(),
            dll_picker: None,
            confirm_media_install: false,
        }
    }

    pub fn media_status(&mut self) -> focusview_media::MediaEngineStatus {
        self.media_installer.status()
    }

    pub fn refresh_media_status(&mut self) -> focusview_media::MediaEngineStatus {
        self.media_installer.refresh_status()
    }

    pub fn media_picker_open(&self) -> bool {
        self.dll_picker.is_some()
    }

    pub fn start_media_download(&mut self, ctx: &egui::Context) {
        let wake_ctx = ctx.clone();
        if let Err(err) = self
            .media_installer
            .start_release_download(move || wake_ctx.request_repaint())
        {
            self.message = err;
        } else {
            self.confirm_media_install = false;
            self.message = "Downloading Media Playback add-on…".into();
        }
        ctx.request_repaint();
    }

    pub fn open_local_libmpv_picker(&mut self, ctx: &egui::Context) {
        if self.dll_picker.is_some() || self.media_installer.status().is_installing() {
            return;
        }
        let wake_ctx = ctx.clone();
        let owner = crate::viewer::current_owner_hwnd();
        if let Ok(handle) = std::thread::Builder::new()
            .name("focusview-libmpv-picker".into())
            .spawn(move || {
                let picked = crate::viewer::native_file_dialog_for(owner)
                    .set_title("Locate libmpv-2.dll (64-bit ABI v2+)")
                    .add_filter("libmpv dynamic library", &["dll"])
                    .pick_file();
                wake_ctx.request_repaint();
                picked
            })
        {
            self.dll_picker = Some(handle);
        }
    }

    pub fn uninstall_media_engine(&mut self) -> std::result::Result<(), String> {
        let res = self.media_installer.uninstall();
        match &res {
            Ok(()) => {
                self.confirm_media_install = false;
                self.message = "Removed optional Media Playback add-on.".into();
            }
            Err(err) => self.message = err.clone(),
        }
        res
    }

    pub fn poll_media(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<std::result::Result<focusview_media::MediaInstallReceipt, String>> {
        if self
            .dll_picker
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(handle) = self.dll_picker.take()
            && let Ok(Some(selected_path)) = handle.join()
        {
            let wake_ctx = ctx.clone();
            if let Err(err) = self
                .media_installer
                .start_local_import(selected_path, move || wake_ctx.request_repaint())
            {
                self.message = err;
                return Some(Err(self.message.clone()));
            }
            ctx.request_repaint();
        }

        let completed = self.media_installer.poll();
        if let Some(ref outcome) = completed {
            match outcome {
                Ok(_receipt) => {
                    self.confirm_media_install = false;
                    self.message = "Media Playback add-on installed and ready.".into();
                }
                Err(err) => {
                    self.message = format!("Media Playback install failed: {err}");
                }
            }
            ctx.request_repaint();
        }
        completed
    }
    fn ensure(&mut self) -> Result<&mut Session> {
        if self.session.is_none() {
            self.session = Some(Session::new(&self.effective, self.bridge.clone())?);
        }
        self.session.as_mut().ok_or(Error::ActivationFailed)
    }
    pub fn enabled(&self, name: &str) -> bool {
        self.effective.get(name).copied().unwrap_or(false)
    }
    pub fn preferences(&self) -> BTreeMap<String, bool> {
        self.desired.clone()
    }
    pub fn begin_frame(&self, has_image: bool, viewer_available: bool) {
        self.bridge
            .image_available
            .store(has_image, Ordering::Release);
        self.bridge
            .viewer_available
            .store(viewer_available, Ordering::Release);
    }
    pub fn drain(&self) -> Vec<Command> {
        lock(&self.bridge.queue).drain(..).collect()
    }
    pub fn invoke(&mut self, name: &str, source: a::Source) -> a::ActionResult {
        self.invoke_arguments(name, BTreeMap::new(), source)
    }
    pub fn invoke_arguments(
        &mut self,
        name: &str,
        arguments: BTreeMap<String, serde_json::Value>,
        source: a::Source,
    ) -> a::ActionResult {
        let result: Result<a::ActionResult> = (|| {
            let session = self.ensure()?;
            if name == "filmstrip.toggle" {
                session
                    .runtime
                    .activate(&Id::new(catalog::FILMSTRIP)?, &Cancellation::default())?;
            }
            Ok(session.actions.execute(
                &a::Invocation {
                    id: Id::new(name)?,
                    source,
                    arguments,
                },
                &a::DefaultPolicy,
                &Cancellation::default(),
            ))
        })();
        match result {
            Ok(result) => {
                if result.outcome != a::Outcome::Succeeded {
                    self.message = format!("Action unavailable: {}", result.code);
                }
                result
            }
            Err(error) => {
                self.message = if error == Error::Disabled {
                    "Filmstrip is disabled. Enable it in Components.".into()
                } else {
                    format!(
                        "Component could not activate: {error}. Check the shipped Filmstrip DLL in the application folder."
                    )
                };
                a::ActionResult::new(a::Outcome::Unavailable, "component-unavailable")
            }
        }
    }
    pub fn sync_filmstrip(&mut self, visible: bool) -> bool {
        if visible {
            let result = self.ensure().and_then(|s| {
                s.runtime
                    .activate(&Id::new(catalog::FILMSTRIP)?, &Cancellation::default())
            });
            if let Err(error) = result {
                self.message = format!("Filmstrip could not activate: {error}");
                return false;
            }
        } else if let Some(session) = self.session.as_mut() {
            let id = Id::new(catalog::FILMSTRIP).expect("fixed ID");
            if session.runtime.is_active(&id)
                && let Err(error) = session.runtime.deactivate(&id, &Cancellation::default())
            {
                self.message = format!("Filmstrip could not unload: {error}");
            }
        }
        visible
    }
    fn set_enabled(&mut self, id: &Id, enabled: bool) -> Result<()> {
        if id.as_str() == catalog::FILMSTRIP {
            let session = self.ensure()?;
            if !enabled {
                session.runtime.deactivate(id, &Cancellation::default())?;
            }
            session.runtime.host().set_enabled(id, enabled)?;
            self.effective.insert(id.to_string(), enabled);
        } else {
            self.message =
                "Preference saved. Restart FocusView to change access to this linked feature."
                    .into();
        }
        self.desired.insert(id.to_string(), enabled);
        Ok(())
    }
    pub fn settings_body(
        &mut self,
        ui: &mut egui::Ui,
        media_playback_enabled: &mut bool,
        quicklook_enabled: &mut bool,
        quickview_hold_space: &mut bool,
        writable: bool,
    ) {
        crate::ui_chrome::compact_controls(ui);
        let snapshots = match self.ensure() {
            Ok(session) => session.runtime.host().snapshots(),
            Err(error) => {
                ui.label(format!("Component catalog unavailable: {error}"));
                return;
            }
        };
        if !self.message.is_empty() {
            crate::ui_accessibility::announce(ui.label(&self.message));
        }

        let by_id = |id: &str| {
            snapshots
                .iter()
                .find(|s| s.descriptor.id.as_str() == id && s.state.installed)
        };

        // 1. Core Viewer Components (Explorer, Filmstrip, Editor)
        collapsible_component_section(ui, "components-section-core", "CORE", true, |ui| {
            for id in [catalog::EXPLORER, catalog::FILMSTRIP, catalog::EDITOR] {
                if let Some(snapshot) = by_id(id) {
                    self.render_catalog_component_card(ui, snapshot);
                }
            }
        });

        ui.add_space(4.);

        // 2. Media & Preview (Media Playback + QuickLook)
        collapsible_component_section(
            ui,
            "components-section-media-preview",
            "MEDIA & PREVIEW",
            true,
            |ui| {
                self.media_playback_settings_card(ui, media_playback_enabled, writable);
                quicklook_settings_card(ui, quicklook_enabled, quickview_hold_space, writable);
            },
        );

        ui.add_space(4.);

        // 3. Library & AI (Library, Intelligence, AI Assistant — hides unshipped stubs)
        collapsible_component_section(
            ui,
            "components-section-library-ai",
            "LIBRARY & AI",
            true,
            |ui| {
                for id in [catalog::LIBRARY, catalog::INTELLIGENCE, catalog::AGENT] {
                    if let Some(snapshot) = by_id(id) {
                        self.render_catalog_component_card(ui, snapshot);
                    }
                }
            },
        );
    }

    fn render_catalog_component_card(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &focusview_components::contracts::Snapshot,
    ) {
        use egui::{Color32, RichText};

        let descriptor = &snapshot.descriptor;
        let installed = snapshot.state.installed;
        let (title, description, placement) = match descriptor.id.as_str() {
            catalog::AGENT => (
                "AI ASSISTANT",
                "Natural-language assistant for FocusView actions, edits, and skills.",
                "BUILT IN",
            ),
            catalog::EDITOR => (
                "EDITOR",
                "Non-destructive adjustments, filters, crop, and drawing tools.",
                "BUILT IN",
            ),
            catalog::EXPLORER => (
                "EXPLORER",
                "Folder browsing, filtering, and file operations inside FocusView.",
                "BUILT IN",
            ),
            catalog::FILMSTRIP => (
                "FILMSTRIP",
                "Fast visual strip along the bottom for stepping through the current folder.",
                "MODULAR",
            ),
            catalog::LIBRARY => (
                "LIBRARY",
                "Collections, indexing, and searchable local media workflows.",
                "BUILT IN",
            ),
            catalog::INTELLIGENCE => (
                "INTELLIGENCE",
                "OCR, visual analysis, and semantic image search tools.",
                "BUILT IN",
            ),
            _ => return,
        };
        ui.push_id(descriptor.id.as_str(), |ui| {
            crate::ui_chrome::settings_card_frame().show(ui, |ui| {
                let width = ui.available_width();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.;
                        let copy_width = (width - 98.).max(55.);
                        ui.set_min_width(copy_width);
                        ui.set_max_width(copy_width);
                        ui.label(
                            RichText::new(title)
                                .size(11.)
                                .extra_letter_spacing(1.)
                                .strong(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(description)
                                    .size(10.5)
                                    .line_height(Some(16.))
                                    .color(Color32::from_gray(158)),
                            )
                            .wrap(),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.add_space(4.);
                        let enabled = self
                            .desired
                            .get(descriptor.id.as_str())
                            .copied()
                            .unwrap_or(false);
                        if component_switch(ui, title, installed, enabled)
                            && let Err(error) = self.set_enabled(&descriptor.id, !enabled)
                        {
                            self.message = format!("Could not change component: {error}");
                        }
                        ui.add_sized(
                            [80., 12.],
                            egui::Label::new(
                                RichText::new(placement)
                                    .size(8.)
                                    .extra_letter_spacing(1.4)
                                    .color(Color32::from_gray(158)),
                            )
                            .halign(egui::Align::Max),
                        );
                    });
                });
            });
        });
    }

    fn media_playback_settings_card(
        &mut self,
        ui: &mut egui::Ui,
        media_playback_enabled: &mut bool,
        writable: bool,
    ) {
        use egui::{Color32, RichText};
        use focusview_media::{MediaEngineSource, MediaEngineStatus};

        let descriptor = catalog::media_engine();
        let status = self.media_installer.status();
        let installed = status.is_installed();
        let installing = status.is_installing();
        let picker_busy = self.dll_picker.is_some();
        let effective_on = installed && *media_playback_enabled;

        ui.push_id(descriptor.id.as_str(), |ui| {
            crate::ui_chrome::settings_card_frame().show(ui, |ui| {
                let width = ui.available_width();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.;
                    ui.set_min_width(width);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 5.;
                            let copy_width = (width - 98.).max(55.);
                            ui.set_min_width(copy_width);
                            ui.set_max_width(copy_width);
                            ui.label(
                                RichText::new("MEDIA PLAYBACK")
                                    .size(11.)
                                    .extra_letter_spacing(1.)
                                    .strong(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Hardware-accelerated video and audio playback with equalizer, subtitles, and Picture-in-Picture. Loaded on demand so photo startup stays instant.",
                                    )
                                    .size(10.5)
                                    .line_height(Some(16.))
                                    .color(Color32::from_gray(158)),
                                )
                                .wrap(),
                            );
                        });
                        ui.vertical(|ui| {
                            ui.add_space(4.);
                            let switch_enabled = writable && !installing && !picker_busy;
                            if component_switch(ui, "Media Playback", switch_enabled, effective_on)
                            {
                                if installed {
                                    *media_playback_enabled = !*media_playback_enabled;
                                    self.confirm_media_install = false;
                                } else {
                                    self.confirm_media_install = !self.confirm_media_install;
                                }
                            }
                            let tag = if installing {
                                "INSTALLING"
                            } else if installed {
                                "ADD-ON"
                            } else {
                                "OPTIONAL"
                            };
                            ui.add_sized(
                                [80., 12.],
                                egui::Label::new(
                                    RichText::new(tag)
                                        .size(8.)
                                        .extra_letter_spacing(1.4)
                                        .color(if effective_on {
                                            crate::ui_chrome::ACCENT
                                        } else {
                                            Color32::from_gray(158)
                                        }),
                                )
                                .halign(egui::Align::Max),
                            );
                        });
                    });

                    match &status {
                        MediaEngineStatus::Installed { source, .. } => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.;
                                let state_text = if *media_playback_enabled {
                                    "Ready · Explorer Video & Audio filters active"
                                } else {
                                    "Installed · Turned off (Explorer shows images only)"
                                };
                                ui.label(
                                    RichText::new(state_text)
                                        .size(9.5)
                                        .color(Color32::from_gray(145)),
                                );
                                if ui
                                    .add_enabled(!picker_busy, egui::Button::new("Replace…"))
                                    .clicked()
                                {
                                    self.open_local_libmpv_picker(ui.ctx());
                                }
                                if *source == MediaEngineSource::UserInstalled
                                    && ui.button("Remove").clicked()
                                {
                                    let _ = self.bridge.send(Command::UninstallMediaEngine);
                                    ui.ctx().request_repaint();
                                }
                            });
                        }
                        MediaEngineStatus::Installing { progress, stage } => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                let text = match progress {
                                    Some(p) => format!("{stage} ({:.0}%)", p * 100.0),
                                    None => stage.clone(),
                                };
                                ui.label(RichText::new(text).size(10.5));
                                if ui.button("Cancel").clicked() {
                                    self.media_installer.cancel();
                                }
                            });
                        }
                        MediaEngineStatus::NotInstalled | MediaEngineStatus::Error(_) => {
                            if let MediaEngineStatus::Error(err) = &status {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err)
                                            .size(10.)
                                            .color(crate::ui_chrome::ACCENT),
                                    )
                                    .wrap(),
                                );
                            }
                            if self.confirm_media_install
                                || matches!(status, MediaEngineStatus::Error(_))
                            {
                                ui.add_space(2.);
                                let has_published_release =
                                    focusview_media::PUBLISHED_RELEASE.is_some();
                                ui.label(
                                    RichText::new(if has_published_release {
                                        "Download the optional Media Playback add-on (~32 MB), or locate a local libmpv-2.dll?"
                                    } else {
                                        "Locate a 64-bit libmpv-2.dll (ABI v2+) on disk to enable Media Playback:"
                                    })
                                    .size(10.5)
                                    .color(crate::ui_chrome::TEXT_PRIMARY),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    if has_published_release
                                        && ui
                                            .add_enabled(
                                                !picker_busy,
                                                egui::Button::new("Download & Enable"),
                                            )
                                            .clicked()
                                    {
                                        *media_playback_enabled = true;
                                        self.start_media_download(ui.ctx());
                                    }
                                    if ui
                                        .add_enabled(!picker_busy, egui::Button::new("Locate DLL…"))
                                        .clicked()
                                    {
                                        *media_playback_enabled = true;
                                        self.open_local_libmpv_picker(ui.ctx());
                                    }
                                    if ui.button("Cancel").clicked() {
                                        self.confirm_media_install = false;
                                    }
                                });
                            }
                        }
                    }
                });
            });
        });
    }
}

fn quicklook_settings_card(
    ui: &mut egui::Ui,
    quicklook_enabled: &mut bool,
    quickview_hold_space: &mut bool,
    writable: bool,
) {
    use egui::{Color32, RichText};

    ui.push_id("focusview.quicklook", |ui| {
        crate::ui_chrome::settings_card_frame().show(ui, |ui| {
            let width = ui.available_width();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                ui.set_min_width(width);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.;
                        let copy_width = (width - 98.).max(55.);
                        ui.set_min_width(copy_width);
                        ui.set_max_width(copy_width);
                        ui.label(
                            RichText::new("QUICKVIEW")
                                .size(11.)
                                .extra_letter_spacing(1.)
                                .strong(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Press Space on any supported file in Windows Explorer or on the Desktop for an instant floating preview. Keeps FocusView dormant in the system tray when closed.",
                                )
                                .size(10.5)
                                .line_height(Some(16.))
                                .color(Color32::from_gray(158)),
                            )
                            .wrap(),
                        );
                    });
                    ui.vertical(|ui| {
                        ui.add_space(4.);
                        if component_switch(ui, "QuickView", writable, *quicklook_enabled) {
                            *quicklook_enabled = !*quicklook_enabled;
                        }
                        ui.add_sized(
                            [80., 12.],
                            egui::Label::new(
                                RichText::new("SYSTEM TRAY")
                                    .size(8.)
                                    .extra_letter_spacing(1.4)
                                    .color(if *quicklook_enabled {
                                        crate::ui_chrome::ACCENT
                                    } else {
                                        Color32::from_gray(158)
                                    }),
                            )
                            .halign(egui::Align::Max),
                        );
                    });
                });
                if *quicklook_enabled {
                    ui.separator();
                    ui.add_enabled_ui(writable, |ui| {
                        ui.checkbox(quickview_hold_space, "Hold Space for QuickView");
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Press and hold Space to preview; release Space to close instantly. Leave off to tap Space to open and tap Space or Esc to close.",
                            )
                            .size(10.)
                            .line_height(Some(15.))
                            .color(Color32::from_gray(145)),
                        )
                        .wrap(),
                    );
                }
            });
        });
    });
}

fn collapsible_component_section(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    use egui::{Color32, FontId, RichText, Stroke, Vec2, pos2, vec2};

    let id = ui.make_persistent_id(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    let open = state.is_open();

    let (header_rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 24.), egui::Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, title));
    if response.clicked() {
        state.toggle(ui);
    }

    let painter = ui.painter();
    let hovered = response.hovered();
    let chevron_center = pos2(header_rect.left() + 6., header_rect.center().y);
    let chevron_color = if hovered || open {
        crate::ui_chrome::ACCENT
    } else {
        crate::ui_chrome::TEXT_SECONDARY
    };
    let s = 3.2;
    let pts = if open {
        [
            pos2(chevron_center.x - s, chevron_center.y - s * 0.55),
            pos2(chevron_center.x, chevron_center.y + s * 0.65),
            pos2(chevron_center.x + s, chevron_center.y - s * 0.55),
        ]
    } else {
        [
            pos2(chevron_center.x - s * 0.55, chevron_center.y - s),
            pos2(chevron_center.x + s * 0.65, chevron_center.y),
            pos2(chevron_center.x - s * 0.55, chevron_center.y + s),
        ]
    };
    painter.line_segment([pts[0], pts[1]], Stroke::new(1.3, chevron_color));
    painter.line_segment([pts[1], pts[2]], Stroke::new(1.3, chevron_color));

    let label_galley = ui.fonts_mut(|fonts| {
        let mut job = egui::text::LayoutJob::simple(
            title.to_owned(),
            FontId::proportional(9.5),
            if hovered {
                crate::ui_chrome::TEXT_PRIMARY
            } else {
                crate::ui_chrome::ACCENT
            },
            f32::INFINITY,
        );
        job.sections[0].format.extra_letter_spacing = 1.6;
        fonts.layout_job(job)
    });
    let label_pos = pos2(
        header_rect.left() + 17.,
        header_rect.center().y - label_galley.size().y * 0.5,
    );
    let rule_left = label_pos.x + label_galley.size().x + 10.;
    painter.galley(label_pos, label_galley, Color32::WHITE);
    if rule_left < header_rect.right() - 2. {
        painter.hline(
            rule_left..=header_rect.right(),
            header_rect.center().y,
            Stroke::new(1., crate::ui_chrome::BORDER),
        );
    }

    if response.has_focus() {
        painter.rect_stroke(
            header_rect,
            3.,
            Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
            egui::StrokeKind::Inside,
        );
    }

    state.show_body_unindented(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(ui.spacing().item_spacing.x, 8.);
        body(ui);
    });
    let _ = RichText::new("");
}

fn component_switch(ui: &mut egui::Ui, name: &str, installed: bool, enabled: bool) -> bool {
    use egui::{Align2, FontId, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};

    let response = ui.add_enabled(
        installed,
        egui::Button::new("").min_size(vec2(80., 24.)).frame(false),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, installed, enabled, name)
    });
    let response = crate::ui_accessibility::focus_visible(response);
    let origin = response.rect.left_center();
    let track = Rect::from_min_size(origin - vec2(0., 9.), Vec2::new(36., 18.));
    let accent = crate::ui_chrome::ACCENT;
    let dim = if installed {
        crate::ui_chrome::TEXT_SECONDARY
    } else {
        crate::ui_chrome::TEXT_MUTED
    };
    let fill = if enabled {
        crate::ui_chrome::ACCENT_SURFACE
    } else {
        crate::ui_chrome::SURFACE
    };
    let stroke_color = if enabled {
        crate::ui_chrome::ACCENT_HAIRLINE
    } else {
        crate::ui_chrome::BORDER
    };
    let painter = ui.painter();
    painter.rect(
        track,
        9.,
        fill,
        Stroke::new(1., stroke_color),
        StrokeKind::Inside,
    );
    let knob_x = if enabled {
        track.right() - 9.
    } else {
        track.left() + 9.
    };
    painter.circle_filled(
        pos2(knob_x, origin.y),
        5.,
        if enabled { accent } else { dim },
    );
    painter.text(
        origin + vec2(44., 0.),
        Align2::LEFT_CENTER,
        if enabled { "On" } else { "Off" },
        FontId::proportional(11.),
        if enabled {
            crate::ui_chrome::TEXT_PRIMARY
        } else {
            dim
        },
    );
    if response.has_focus() {
        painter.rect_stroke(
            response.rect.expand(2.),
            4.,
            Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fast_chords_use_keydown_modifiers_and_ignore_release_repeat_or_extra_modifiers() {
        let event = |key, pressed, modifiers, repeat| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat,
            modifiers,
        };
        let input = egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                event(egui::Key::Num0, true, egui::Modifiers::CTRL, false),
                event(egui::Key::Num0, false, egui::Modifiers::CTRL, false),
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ],
            ..Default::default()
        };
        assert_eq!(shortcut(&input.events), Some("viewer.fit"));
        let context = egui::Context::default();
        let mut output = context.run_ui(input, |ui| {
            ui.ctx().input(|i| {
                assert!(i.key_pressed(egui::Key::Num0));
                assert!(!i.modifiers.ctrl);
                assert_eq!(shortcut(&i.events), Some("viewer.fit"));
            })
        });
        output.textures_delta.clear();
        assert_eq!(
            shortcut(&[event(egui::Key::Num1, true, egui::Modifiers::CTRL, false)]),
            Some("viewer.actual-size")
        );
        assert_eq!(
            shortcut(&[event(egui::Key::S, true, egui::Modifiers::NONE, false)]),
            Some("filmstrip.toggle")
        );
        for e in [
            event(egui::Key::Num0, false, egui::Modifiers::CTRL, false),
            event(egui::Key::Num0, true, egui::Modifiers::CTRL, true),
            event(
                egui::Key::Num0,
                true,
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                false,
            ),
        ] {
            assert_eq!(shortcut(&[e]), None);
        }
    }
    #[test]
    fn ordinary_startup_is_dormant_and_bridge_is_bounded() {
        let panel = Panel::new(&BTreeMap::new());
        assert!(panel.session.is_none());
        assert!(panel.drain().is_empty());
        for _ in 0..32 {
            panel.bridge.send(Command::Fit).unwrap();
        }
        assert_eq!(panel.bridge.send(Command::Fit), Err(Error::Limit));
        assert_eq!(panel.drain().len(), 32);
        assert!(panel.drain().is_empty());
    }
    #[test]
    fn safe_viewer_actions_recheck_availability_and_enqueue_typed_commands() {
        let mut panel = Panel::new(&BTreeMap::new());
        assert_eq!(
            panel.invoke("viewer.fit", a::Source::Agent).outcome,
            a::Outcome::Unavailable
        );
        assert!(panel.drain().is_empty());
        panel.begin_frame(true, true);
        assert_eq!(
            panel.invoke("viewer.fit", a::Source::Keyboard).outcome,
            a::Outcome::Succeeded
        );
        assert_eq!(
            panel
                .invoke("viewer.actual-size", a::Source::UserInterface)
                .outcome,
            a::Outcome::Succeeded
        );
        assert_eq!(panel.drain(), vec![Command::Fit, Command::ActualSize]);
        panel.begin_frame(true, false);
        assert_eq!(
            panel.invoke("viewer.fit", a::Source::Agent).outcome,
            a::Outcome::Unavailable
        );
    }
}
