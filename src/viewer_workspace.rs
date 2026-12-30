//! Contextual workspace transitions retain the editor until its leave guard
//! accepts and its owned worker has joined. No service work is owned here.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Workspace {
    Compare,
    Library,
    Analysis,
    Models,
    Background,
    Slideshow,
}

impl Viewer {
    pub(super) fn request_workspace(&mut self, ctx: &egui::Context, workspace: Workspace) {
        if let Some(editor) = &mut self.editor {
            editor.request_workspace(workspace);
            ctx.request_repaint();
            return;
        }
        self.open_workspace(workspace);
    }

    pub(super) fn open_workspace(&mut self, workspace: Workspace) {
        match workspace {
            Workspace::Compare => self.toggle_compare(),
            Workspace::Slideshow => self.start_slideshow(Instant::now()),
            _ => {
                let component = if matches!(workspace, Workspace::Library) {
                    focusview_components::catalog::LIBRARY
                } else {
                    focusview_components::catalog::INTELLIGENCE
                };
                if !self.component_access(component) {
                    return;
                }
                if self.agent.visible {
                    self.agent.hide();
                }
                self.upscale.hide();
                self.erase.hide();
                if self.semantic.visible {
                    self.semantic.hide(&mut self.library);
                }
                if !matches!(workspace, Workspace::Library) && self.library.visible {
                    self.library.toggle();
                }
                if !matches!(workspace, Workspace::Analysis) && self.analysis.visible {
                    self.analysis.toggle();
                }
                if !matches!(workspace, Workspace::Models) && self.models.visible {
                    self.models.toggle();
                }
                if !matches!(workspace, Workspace::Background) {
                    self.background.hide();
                }
                match workspace {
                    Workspace::Library => self.library.toggle(),
                    Workspace::Analysis => self.analysis.toggle(),
                    Workspace::Models => self.models.toggle(),
                    Workspace::Background => self.background.toggle(),
                    _ => unreachable!(),
                }
            }
        }
    }
}

impl Viewer {
    pub(super) fn show_management_windows(&mut self, ctx: &egui::Context) {
        self.file_dialog_ui(ctx);
        self.canvas.show_picker(ctx);
        self.library_jobs.show(ctx);
        self.show_handoffs(ctx);
        #[cfg(windows)]
        self.show_metadata_edit(ctx);
        if !self.settings_window.visible
            || self.settings_window.page != settings_window::Page::External
        {
            self.show_external(ctx);
        }
        if self.settings_ready() {
            self.show_settings_window(ctx);
        } else if self.settings_window.visible || self.agent.needs_ui() {
            egui::Window::new("LOADING SAVED SETTINGS")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.spinner();
                    ui.label("Loading your preferences. Cancel to return to image navigation.");
                    if ui.button("CANCEL").clicked() {
                        self.settings_window.visible = false;
                        self.agent.visible = false;
                        self.agent.settings_visible = false;
                    }
                });
        }
        self.associations.show(ctx);
        self.apply_component_commands();
        self.shortcut_reference.show(ctx);
    }
}
