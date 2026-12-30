//! Optional model-file UI. All hashing/copy/removal belongs to the independent worker.
use eframe::egui;
use focusview_models::{Action, FilePin, Manifest, Operation, Progress, Report, Status};
use std::{path::PathBuf, time::Duration};
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Group {
    #[default]
    Clip,
    Runtime,
    Subject,
    Upscale,
    Erase,
}
impl Group {
    fn folder(self) -> &'static str {
        match self {
            Self::Clip => "clip",
            Self::Runtime => "onnx-1.24.4",
            Self::Subject => "isnet",
            Self::Upscale => "realesrgan",
            Self::Erase => "lama",
        }
    }
    fn pins(self) -> Result<Vec<FilePin>, String> {
        match self {
            Self::Clip => focusview_models::CLIP
                .into_iter()
                .map(|a| a.pin())
                .collect(),
            Self::Runtime => focusview_models::runtime_pins().map(Vec::from),
            Self::Subject => focusview_models::SUBJECT.pin().map(|p| vec![p]),
            Self::Upscale => focusview_models::UPSCALE.pin().map(|p| vec![p]),
            Self::Erase => focusview_models::ERASE.pin().map(|p| vec![p]),
        }
    }
    fn downloads(self) -> Result<Vec<Manifest>, String> {
        match self {
            Self::Clip => focusview_models::CLIP
                .into_iter()
                .map(|a| a.manifest())
                .collect(),
            Self::Subject => focusview_models::SUBJECT.manifest().map(|m| vec![m]),
            Self::Upscale => focusview_models::UPSCALE.manifest().map(|m| vec![m]),
            Self::Erase => focusview_models::ERASE.manifest().map(|m| vec![m]),
            Self::Runtime => Err("Import the verified runtime files from a local folder.".into()),
        }
    }
}
enum Job {
    Local(Operation),
    Download(focusview_model_http::Download),
}
impl Job {
    fn cancel(&self) {
        match self {
            Self::Local(j) => j.cancel(),
            Self::Download(j) => j.cancel(),
        }
    }
    fn progress(&self) -> Progress {
        match self {
            Self::Local(j) => j.progress(),
            Self::Download(j) => j.progress(),
        }
    }
    fn poll(&mut self) -> Option<Result<Report, String>> {
        match self {
            Self::Local(j) => j.poll(),
            Self::Download(j) => j.poll(),
        }
    }
}
#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    group: Group,
    source: String,
    job: Option<Job>,
    status: String,
    report: Option<Report>,
    confirm_remove: bool,
    closing: bool,
    #[cfg(test)]
    bounds: Option<egui::Rect>,
}
pub(crate) fn private_root() -> Result<PathBuf, String> {
    if let Some(value) = std::env::var_os("FOCUSVIEW_MODELS_ROOT") {
        let path = PathBuf::from(value);
        if !path.is_absolute() {
            return Err("FOCUSVIEW_MODELS_ROOT must be an absolute private directory.".into());
        }
        return Ok(path);
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("FocusViewRust").join("models"))
        .ok_or("Local application-data directory unavailable.".into())
}
impl Panel {
    pub(crate) fn show_erase_model(&mut self) {
        self.show_group(Group::Erase);
    }
    pub(crate) fn show_upscale_model(&mut self) {
        self.show_group(Group::Upscale);
    }
    fn show_group(&mut self, group: Group) {
        if self.job.is_none() {
            self.group = group;
            self.report = None;
            self.confirm_remove = false;
            self.status.clear();
        }
        self.visible = true;
    }
    fn runtime_changes_blocked(&self) -> bool {
        self.group == Group::Runtime && focusview_onnx::Runtime::restart_required_for_changes()
    }
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        if !self.visible {
            self.cancel();
        }
    }
    fn cancel(&self) {
        if let Some(job) = &self.job {
            job.cancel();
        }
    }
    fn start(&mut self, action: Action) {
        if self.job.is_some() || self.closing {
            return;
        }
        self.confirm_remove = false;
        self.report = None;
        if self.runtime_changes_blocked() && !matches!(&action, Action::Verify) {
            self.status = "Restart FocusView before importing or removing AI runtime files.".into();
            return;
        }
        match private_root().and_then(|p| {
            let mut pins = self.group.pins()?;
            if self.group == Group::Runtime && matches!(&action, Action::Remove) {
                pins.push(focusview_models::RUNTIME_PACKAGE.pin()?);
            }
            Operation::start(p.join(self.group.folder()), pins, action)
        }) {
            Ok(job) => {
                self.job = Some(Job::Local(job));
                self.status = "Working with private model files…".into();
            }
            Err(e) => self.status = e,
        }
    }
    fn download(&mut self) {
        if self.job.is_some() || self.closing {
            return;
        }
        self.confirm_remove = false;
        self.report = None;
        if self.runtime_changes_blocked() {
            self.status = "Restart FocusView before downloading AI runtime files.".into();
            return;
        }
        match private_root().and_then(|root| {
            let root = root.join(self.group.folder());
            if self.group == Group::Runtime {
                focusview_model_http::Download::package(root, focusview_model_package::runtime()?)
            } else {
                focusview_model_http::Download::start(root, self.group.downloads()?)
            }
        }) {
            Ok(job) => {
                self.job = Some(Job::Download(job));
                self.status="Downloading pinned public model files. Completed verified files are kept; retry resumes missing files.".into();
            }
            Err(e) => self.status = e,
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(job) = &mut self.job {
            if let Some(result) = job.poll() {
                self.job = None;
                match result {
                    Ok(mut report) => {
                        // The installer cache is managed by removal but is not
                        // a user-facing runtime component.
                        if self.group == Group::Runtime {
                            report
                                .files
                                .retain(|(name, _)| name != focusview_models::RUNTIME_PACKAGE.name);
                        }
                        let verified = report
                            .files
                            .iter()
                            .filter(|(_, s)| *s == Status::Verified)
                            .count();
                        self.status = if report.files.iter().all(|(_, s)| *s == Status::Missing) {
                            "No files from this set are installed.".into()
                        } else {
                            format!(
                                "{verified} / {} files verified locally.",
                                report.files.len()
                            )
                        };
                        self.report = Some(report);
                    }
                    Err(e) => self.status = e,
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        let begin = requested && !self.closing;
        self.closing = requested;
        if begin {
            self.cancel();
        }
        self.closing.then_some(self.job.is_none())
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.visible {
            return;
        }
        let mut open = true;
        let available = ctx.content_rect().size() - egui::vec2(24., 32.);
        let shown = egui::Window::new("LOCAL MODELS")
            .id(egui::Id::new("focusview-model-files"))
            .open(&mut open)
            .default_size([610., 470.])
            .max_size(available)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Optional models stored privately on this laptop.");
                let busy = self.job.is_some();
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let changed = ui
                            .selectable_value(&mut self.group, Group::Clip, "CLIP SEARCH")
                            .changed()
                            | ui.selectable_value(&mut self.group, Group::Runtime, "AI RUNTIME")
                                .changed()
                            | ui.selectable_value(&mut self.group,Group::Subject,"SUBJECT").changed()
                            | ui.selectable_value(&mut self.group,Group::Upscale,"UPSCALE").changed()
                            | ui.selectable_value(&mut self.group,Group::Erase,"ERASE").changed();
                        if changed {
                            self.report = None;
                            self.confirm_remove = false;
                            self.status.clear();
                        }
                    });
                    ui.label(match self.group {
                        Group::Clip => "OpenAI CLIP ViT-B/32 · MIT · 155 MB · 4 files",
                        Group::Subject => "IS-Net general use · Apache-2.0 · unofficial ONNX conversion · 176 MB · 1 file",
                        Group::Upscale => "Real-ESRGAN x2plus · BSD-3-Clause · ONNX conversion · 67 MB · 1 file",
                        Group::Erase => "OpenCV LaMa · Apache-2.0 · ONNX conversion · 93 MB · 1 file",
                        Group::Runtime => {
                            "ONNX Runtime 1.24.4 · MIT + bundled notices · 17 MB · 2 files"
                        }
                    });
                    let restart = self.runtime_changes_blocked();
                    if restart {
                        ui.label("Restart FocusView before downloading, importing or removing AI runtime files. Checking files remains available.");
                    }
                    if self.group != Group::Runtime {
                        ui.label("Download contacts Hugging Face and its model CDN over HTTPS only when requested. Photos, catalog and search text stay on this laptop.");
                        if ui.button("DOWNLOAD MODELS").clicked() {self.download();}
                    } else {
                        ui.label("Download contacts NuGet over HTTPS only when requested: 12.5 MB download, 17.4 MB installed. Photos and library data stay on this laptop.");
                        if ui.add_enabled(!restart, egui::Button::new("DOWNLOAD RUNTIME")).clicked() { self.download(); }
                    }
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("CHECK FILES").clicked() {
                            self.start(Action::Verify);
                        }
                        if ui.add_enabled(!restart, egui::Button::new("REMOVE FILES")).clicked() {
                            self.confirm_remove = true;
                        }
                    });
                    ui.label("Import copies and verifies the files in the selected folder.");
                    ui.label("Import source folder:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.source)
                            .char_limit(32767)
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("BROWSE FOLDER").clicked()
                            && let Some(path) = crate::viewer::native_file_dialog()
                                .set_title("Select a folder with the pinned model files")
                                .pick_folder()
                        {
                            self.source = path.display().to_string();
                        }
                        if ui
                            .add_enabled(
                                !restart && !self.source.trim().is_empty(),
                                egui::Button::new("IMPORT FOLDER"),
                            )
                            .clicked()
                        {
                            let path = PathBuf::from(self.source.trim());
                            if !path.is_absolute() {
                                self.status = "Choose an absolute local model folder.".into();
                            } else {
                                self.start(Action::Import(path));
                            }
                        }
                    });
                });
                if self.confirm_remove {
                    ui.separator();
                    ui.label("Remove this set from FocusViewRust? It can be imported again.");
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(!self.runtime_changes_blocked(), egui::Button::new("REMOVE PRIVATE COPIES")).clicked() {
                            self.start(Action::Remove);
                        }
                        if ui.button("KEEP FILES").clicked() {
                            self.confirm_remove = false;
                        }
                    });
                }
                if let Some(job) = &self.job {
                    let progress = job.progress();
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label(format!(
                            "File {} / {}: {}",
                            progress.index + 1,
                            progress.files,
                            progress.name
                        ));
                        if ui.button("CANCEL OPERATION").clicked() {
                            job.cancel();
                        }
                    });
                    if progress.total > 0 {
                        ui.add(
                            egui::ProgressBar::new(progress.copied as f32 / progress.total as f32)
                                .show_percentage(),
                        );
                    }
                }
                if !self.status.is_empty() {
                    ui.separator();
                    ui.label(&self.status);
                }
                if let Some(report) = &self.report {
                    for (name, status) in &report.files {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(name);
                            match status {
                                Status::Verified => {
                                    ui.label("VERIFIED");
                                }
                                Status::Missing => {
                                    ui.label("NOT INSTALLED");
                                }
                                Status::Invalid(reason) => {
                                    ui.colored_label(egui::Color32::from_rgb(245, 85, 26), reason);
                                }
                            }
                        });
                    }
                }
            });
        #[cfg(test)]
        {
            self.bounds = shown.map(|r| r.response.rect);
        }
        #[cfg(not(test))]
        let _ = shown;
        if !open {
            self.visible = false;
            self.cancel();
            self.confirm_remove = false;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_panel_is_dormant_and_fits_a_short_viewport() {
        let mut panel = Panel {
            visible: true,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let size = egui::vec2(820., 380.);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |_| {
                panel.show(&ctx);
            },
        );
        output.textures_delta.clear();
        assert!(panel.job.is_none());
        let bounds = panel.bounds.unwrap();
        assert!(
            bounds.max.y <= size.y && bounds.max.x <= size.x,
            "{bounds:?}"
        );
    }
}
