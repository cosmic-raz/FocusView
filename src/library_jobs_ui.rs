//! Captured library-job review and one lazy joined task. No codec or file I/O
//! in rendering; the backend composes the existing file/raster/export owners.
use crate::{
    library_jobs::{Captured, Kind, Report, Request},
    library_jobs_runtime::Worker,
};
use eframe::egui;
use std::path::PathBuf;
#[path = "synced_sources_ui.rs"]
mod synced;
struct Draft {
    paths: Vec<Captured>,
    kind: Kind,
    import: bool,
    source: String,
    destination: String,
    error: String,
    focus: bool,
}
#[derive(Default)]
pub struct Panel {
    draft: Option<Draft>,
    worker: Option<Worker>,
    outcome: Option<Report>,
    closing: bool,
    progress_focus: bool,
    discovering: bool,
    sources: Option<synced::Review>,
    selected_source: Option<PathBuf>,
}
fn folder(ui: &mut egui::Ui, label: &str, value: &mut String) -> egui::Id {
    let id = egui::Id::new(("library-files", label));
    crate::browser_ui::accept_accessible_value(ui.ctx(), id, value, 32767);
    crate::ui_fonts::request(ui.ctx(), value);
    let caption = ui.label(label);
    let field = crate::ui_accessibility::focus_visible(
        ui.add(
            egui::TextEdit::singleline(value)
                .id(id)
                .char_limit(32767)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(caption.id),
    );
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_label(label);
        node.set_value(value.clone());
        node.add_action(egui::accesskit::Action::SetValue);
    });
    let first = field.id;
    field.on_hover_text(value.as_str());
    if ui.button(format!("CHOOSE {label}…")).clicked()
        && let Some(path) = crate::viewer::native_file_dialog()
            .set_title(label)
            .pick_folder()
    {
        *value = path.to_string_lossy().into_owned();
    }
    first
}
impl Panel {
    pub fn modal(&self) -> bool {
        self.draft.is_some() || self.worker.is_some() || self.sources.is_some()
    }
    pub fn discover(&mut self, ctx: &egui::Context) -> Result<(), String> {
        if self.closing || self.modal() || self.outcome.is_some() || self.selected_source.is_some()
        {
            return Err("Finish the current library action first.".into());
        }
        self.worker = Some(Worker::discover(ctx.clone())?);
        self.discovering = true;
        self.progress_focus = true;
        Ok(())
    }
    pub fn take_source(&mut self) -> Option<PathBuf> {
        self.selected_source.take()
    }
    pub fn open(&mut self, paths: Vec<Captured>, kind: Kind) {
        if self.closing || self.modal() || self.outcome.is_some() {
            return;
        }
        self.draft = Some(Draft {
            paths,
            kind,
            import: false,
            source: String::new(),
            destination: String::new(),
            error: String::new(),
            focus: true,
        });
        self.discovering = false;
    }
    pub fn import(&mut self) {
        if self.closing || self.modal() || self.outcome.is_some() {
            return;
        }
        self.open(Vec::new(), Kind::Copy);
        if let Some(draft) = &mut self.draft {
            draft.import = true;
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if self.worker.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if self.worker.as_ref().is_some_and(Worker::finished) {
            self.outcome = self.worker.as_mut().and_then(Worker::take);
            self.worker = None;
            if let Some(sources) = self.outcome.as_mut().and_then(|r| r.sources.take())
                && !self.closing
            {
                self.sources = Some(synced::Review::new(sources));
            }
        }
    }
    pub fn take(&mut self) -> Option<Report> {
        self.outcome.take()
    }
    pub fn guard_close(&mut self, requested: bool, ctx: &egui::Context) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        self.draft = None;
        self.sources = None;
        self.selected_source = None;
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
        self.poll(ctx);
        Some(self.worker.is_none())
    }
    pub fn show(&mut self, ctx: &egui::Context) {
        if let Some(sources) = &mut self.sources {
            let (finished, selected) = sources.show(ctx);
            if finished {
                self.selected_source = selected;
                self.sources = None;
            }
            return;
        }
        if let Some(worker) = &self.worker {
            let (inspected, total) = worker.counts();
            let mut focus = None;
            let modal = crate::ui_accessibility::modal(
                ctx,
                egui::Id::new("library-file-progress"),
                if self.discovering {
                    "FINDING LOCAL SYNCED FOLDERS"
                } else {
                    "LIBRARY FILE JOB"
                },
                440.,
                |ui| {
                    crate::ui_accessibility::announce(ui.label(if self.discovering {
                        "Checking configured local folder locations…".into()
                    } else {
                        format!("Processing {} of {} items…", inspected, total)
                    }));
                    ui.spinner();
                    let cancel = ui.button("CANCEL JOB");
                    if self.progress_focus {
                        cancel.request_focus();
                        self.progress_focus = false;
                    }
                    if cancel.clicked() {
                        worker.cancel();
                    }
                    focus = Some(cancel.id);
                },
            );
            if modal.should_close() {
                worker.cancel();
            }
            if let Some(id) = focus {
                crate::ui_accessibility::modal_focus_wrap(ctx, id, id, modal.response.layer_id);
            }
            return;
        }
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let mut start = false;
        let mut cancel = false;
        let mut focus = None;
        let mut first = None;
        let title = if draft.import {
            "IMPORT MEDIA COPIES"
        } else {
            draft.kind.label()
        };
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("library-file-review"),
            title,
            580.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                let footer = 36. + 2. * ui.spacing().item_spacing.y;
                egui::ScrollArea::vertical().id_salt("library-file-review-body").animated(false).min_scrolled_height(24.).max_height(crate::ui_accessibility::dialog_body_height(ui,footer)).auto_shrink([false,true]).show(ui,|ui|{
                if draft.import {ui.label("Copy supported media from this folder and its subfolders. The destination subtree is excluded.");first.get_or_insert(folder(ui,"SOURCE FOLDER",&mut draft.source));}
                else {ui.label(format!("{} captured selected items",draft.paths.len()));for path in draft.paths.iter().take(4){ui.label(crate::browser::display_path(&path.path));}}
                if draft.kind!=Kind::Recycle {first.get_or_insert(folder(ui,"DESTINATION FOLDER",&mut draft.destination));}
                ui.label(match draft.kind {Kind::Move=>"Files will leave their current folders. Existing destinations are kept and copies use unique names.",Kind::Recycle=>"Selected files will move to the Windows Recycle Bin. Permanent deletion is never used.",Kind::Rotate|Kind::Resize1920|Kind::Convert(_)=>"Create normalized SDR8 copies. Originals and existing outputs are kept; motion items are skipped.",Kind::Copy=>"Originals and existing destination files are kept. Copies use unique names."});
                if !draft.error.is_empty(){crate::ui_accessibility::announce(ui.label(&draft.error));}
            });
                ui.horizontal(|ui| {
                    let ready = if draft.import {
                        PathBuf::from(&draft.source).is_absolute()
                    } else {
                        !draft.paths.is_empty()
                    } && (draft.kind == Kind::Recycle
                        || PathBuf::from(&draft.destination).is_absolute());
                    let run = ui.add_enabled(ready, egui::Button::new("RUN JOB"));
                    start = run.clicked();
                    let no = ui.button("CANCEL");
                    cancel = no.clicked();
                    if draft.focus {
                        no.request_focus();
                        draft.focus = false;
                    }
                    focus = Some((first.unwrap_or(if ready { run.id } else { no.id }), no.id));
                });
            },
        );
        if let Some((first, last)) = focus {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        if cancel || modal.should_close() {
            self.draft = None;
            return;
        }
        if start {
            let draft = self.draft.take().expect("review draft");
            let request = if draft.import {
                Request::Import {
                    source: PathBuf::from(&draft.source),
                    destination: PathBuf::from(&draft.destination),
                }
            } else {
                Request::Selected {
                    paths: draft.paths.clone(),
                    kind: draft.kind,
                    destination: (draft.kind != Kind::Recycle)
                        .then(|| PathBuf::from(&draft.destination)),
                }
            };
            match Worker::start(ctx.clone(), request) {
                Ok(worker) => {
                    self.worker = Some(worker);
                    self.progress_focus = true;
                }
                Err(error) => self.draft = Some(Draft { error, ..draft }),
            }
        }
    }
}

#[cfg(test)]
#[path = "library_jobs_ui_tests.rs"]
mod tests;
