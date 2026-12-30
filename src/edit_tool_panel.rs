//! Tool-surface composition only. Narrow owners keep the image visible until
//! the user opens the same tools from More; recipe and worker policy are unchanged.
use super::*;

impl EditorScreen {
    pub(super) fn tool_panel(&mut self, ui: &mut Ui, blocked: bool) {
        egui::Panel::right("editor-controls")
            .default_size(300.)
            .min_size(260.)
            .max_size(420.)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(12.))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("edit-tools-scroll")
                    .show(ui, |ui| self.tool_contents(ui, blocked));
            });
    }

    pub(super) fn tool_window(&mut self, ctx: &egui::Context, blocked: bool) {
        if !self.compact_tools_open {
            return;
        }
        let mut open = true;
        let width = (ctx.content_rect().width() - 32.).max(160.);
        let height = (ctx.content_rect().height() - 32.).max(100.);
        egui::Window::new("EDIT TOOLS")
            .id(egui::Id::new("editor-compact-tools"))
            .open(&mut open)
            .enabled(!blocked || self.generating_pixels())
            .default_width(300.0_f32.min(width))
            .max_width(width)
            .default_height(350.0_f32.min(height))
            .max_height(height)
            .vscroll(true)
            .show(ctx, |ui| self.tool_contents(ui, blocked));
        self.compact_tools_open = open;
    }

    fn tool_contents(&mut self, ui: &mut Ui, blocked: bool) {
        let can_cancel = self.generating_pixels();
        ui.add_enabled_ui(
            (!blocked || can_cancel)
                && !self.confirm_leave
                && !self.loading
                && self.source.is_some(),
            |ui| {
                ui.add_enabled_ui(!can_cancel, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (tab, label) in [
                            (Tab::Geometry, "TRANSFORM"),
                            (Tab::Adjust, "ADJUST"),
                            (Tab::Filters, "FILTERS"),
                            (Tab::Markup, "MARKUP"),
                            (Tab::Erase, "ERASE"),
                            (Tab::History, "HISTORY"),
                        ] {
                            if super::tools::choice(ui, self.tab == tab, label).clicked() {
                                self.select_tab(tab);
                            }
                        }
                    })
                });
                ui.separator();
                match self.tab {
                    Tab::Geometry => self.geometry_ui(ui),
                    Tab::Adjust => self.adjust_ui(ui),
                    Tab::Filters => self.filters_ui(ui),
                    Tab::Markup => self.markup_ui(ui),
                    Tab::Erase => self.local_erase_controls(ui),
                    Tab::History => {
                        if self.history.labels().is_empty() {
                            ui.label("Original source");
                        }
                        for (index, label) in self.history.labels().iter().enumerate() {
                            ui.label(format!("{} · {}", index + 1, label));
                        }
                    }
                }
            },
        );
        if self.external_change {
            ui.separator();
            ui.label(RichText::new("SOURCE CHANGED ON DISK\nEdits use the immutable loaded snapshot. Saving requires explicit snapshot consent.").color(ACCENT).small());
        }
    }
}
