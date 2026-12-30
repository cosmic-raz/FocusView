//! Explicit local-source review. Selection is returned only by an affirmative
//! Add/Choose action; discovery never starts catalog enumeration itself.
use eframe::egui;
use focusview_external_windows::synced_sources::Discovery;
use std::path::PathBuf;
pub(super) struct Review {
    discovery: Discovery,
    selected: usize,
    focus: bool,
}
impl Review {
    pub(super) fn new(discovery: Discovery) -> Self {
        Self {
            discovery,
            selected: 0,
            focus: true,
        }
    }
    pub(super) fn show(&mut self, ctx: &egui::Context) -> (bool, Option<PathBuf>) {
        let mut done = false;
        let mut selected = None;
        let mut first = None;
        let mut last = None;
        let empty = self.discovery.sources.is_empty();
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("synced-source-review"),
            if empty {
                "NO SYNCED PHOTO FOLDERS FOUND"
            } else {
                "ADD A LOCAL SYNCED PHOTO FOLDER"
            },
            580.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                let rows = if ui.available_width() < 330. { 2. } else { 1. };
                let footer = 36. * rows + (rows + 1.) * ui.spacing().item_spacing.y;
                egui::ScrollArea::vertical().id_salt("synced-source-body").animated(false).min_scrolled_height(24.).auto_shrink([false,true])
                .max_height(crate::ui_accessibility::dialog_body_height(ui,footer)).show(ui,|ui| {
                if empty {ui.label("No configured OneDrive Pictures/Photos or local iCloud Photos folder was found. Choose its local folder manually, or enable photo sync in the provider app.");}
                else {
                    let label=ui.label("Detected synced photo folder");
                    let source=&self.discovery.sources[self.selected];
                    crate::ui_fonts::request(ctx,&format!("{} {}",source.name,source.path.display()));
                    let combo=egui::ComboBox::from_id_salt("detected-synced-source")
                        .selected_text(&source.name).width(ui.available_width().max(60.)).show_ui(ui,|ui| {
                        for (index,source) in self.discovery.sources.iter().enumerate() {
                            crate::ui_fonts::request(ctx,&source.name);
                            crate::ui_accessibility::focus_visible(ui.selectable_value(&mut self.selected,index,format!("{} — {}",source.name,source.path.display())));
                        }
                    });
                    first=Some(combo.response.id);
                    crate::ui_accessibility::focus_visible(combo.response).labelled_by(label.id);
                    let source=&self.discovery.sources[self.selected];
                    ui.label(crate::browser::display_path(&source.path));
                    ui.label("FocusView indexes the provider's local filesystem view. It does not sign in or change sync settings. Opening an online-only file may download it through the provider. Removing this library source never deletes provider files.");
                }
                if self.discovery.limited {ui.label("Discovery reached its configured-location limit. You can also choose a local folder manually.");}
            });
                ui.horizontal_wrapped(|ui| {
                    let add = ui.add_enabled(!empty, egui::Button::new("ADD SELECTED"));
                    if add.clicked() {
                        selected = Some(self.discovery.sources[self.selected].path.clone());
                        done = true;
                    }
                    let choose = ui.button("CHOOSE FOLDER…");
                    if choose.clicked()
                        && let Some(path) = crate::viewer::native_file_dialog()
                            .set_title("Add a local synced photo folder")
                            .pick_folder()
                    {
                        selected = Some(path);
                        done = true;
                    }
                    first.get_or_insert(choose.id);
                    let cancel = ui.button("CANCEL");
                    if self.focus {
                        cancel.request_focus();
                        self.focus = false;
                    }
                    if cancel.clicked() {
                        done = true;
                    }
                    last = Some(cancel.id);
                });
            },
        );
        if modal.should_close() {
            done = true;
            selected = None;
        }
        if let (Some(first), Some(last)) = (first, last) {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        (done, selected)
    }
}
