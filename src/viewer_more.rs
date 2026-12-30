//! Secondary viewer command composition; existing action and service owners retain policy.
use super::*;
use crate::ui_accessibility::{clipped_submenu, close_command_menu, icon_button};
use focusview_external_apps::Handoff;

fn menu_command(
    ui: &mut Ui,
    enabled: bool,
    label: &str,
    glyph: &str,
    shortcut: &str,
) -> egui::Response {
    menu_command_with_layout(ui, enabled, label, glyph, shortcut, false)
}

fn menu_command_with_layout(
    ui: &mut Ui,
    enabled: bool,
    label: &str,
    glyph: &str,
    shortcut: &str,
    wide_text_row: bool,
) -> egui::Response {
    let padding = if wide_text_row && glyph.is_empty() {
        28.
    } else {
        10.
    };
    menu_command_row(
        ui,
        enabled,
        label,
        glyph,
        shortcut,
        padding,
        Some(224.),
    )
}

fn menu_command_row(
    ui: &mut Ui,
    enabled: bool,
    label: &str,
    glyph: &str,
    shortcut: &str,
    label_padding: f32,
    accelerator_edge: Option<f32>,
) -> egui::Response {
    let mut text = if glyph.is_empty() {
        let mut text = egui::text::LayoutJob::default();
        text.append(
            label,
            label_padding,
            egui::TextFormat::simple(FontId::proportional(12.), ui.visuals().text_color()),
        );
        text
    } else {
        crate::ui_chrome::menu_row_text(ui, label, glyph)
    };
    if !shortcut.is_empty()
        && let Some(accelerator_edge) = accelerator_edge
    {
        let font = FontId::proportional(11.);
        let (label_width, shortcut_width) = ui.fonts_mut(|fonts| {
            (
                fonts.layout_job(text.clone()).size().x,
                fonts
                    .layout_no_wrap(shortcut.to_owned(), font.clone(), QUIET)
                    .size()
                    .x,
            )
        });
        let gap = ui.available_width().min(accelerator_edge) - label_width - shortcut_width - 16.;
        if gap >= 12. {
            text.append(shortcut, gap, egui::TextFormat::simple(font, QUIET));
        }
    }
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().interact_size.y = 28.;
            ui.spacing_mut().button_padding = vec2(8., 4.);
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
            ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
            let r = ui.add_enabled(enabled, egui::Button::new(text).frame_when_inactive(false));
            crate::ui_chrome::paint_menu_row_icon(ui, &r, glyph);
            r
        })
        .inner;
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
        node.set_label(label);
        if !shortcut.is_empty() {
            node.set_keyboard_shortcut(shortcut);
        }
    });
    response
}

impl Viewer {
    fn wide_viewer_actions(&mut self, ui: &mut Ui, image_ready: bool, legacy_rows: bool) {
        use crate::file_actions::FileCommand;
        let file_ready = self.more_file_ready();
        for (command, label, glyph, shortcut) in [
            (
                FileCommand::CopyImage,
                "Copy displayed image",
                "\u{e8c8}",
                "Ctrl+C",
            ),
            (
                FileCommand::CopyPath,
                "Copy file path",
                "\u{e71b}",
                "Ctrl+Shift+C",
            ),
            (FileCommand::Reveal, "Show in File Explorer", "\u{e8da}", ""),
        ] {
            let copy_edited = command == FileCommand::CopyImage && self.editor.is_some();
            let enabled = if copy_edited {
                self.handoff_ready()
            } else {
                file_ready
            };
            let row = menu_command(ui, enabled, label, glyph, shortcut);
            if row.clicked() {
                close_command_menu(ui);
                if copy_edited {
                    self.request_handoff(ui.ctx(), Handoff::CopyDisplayed);
                } else {
                    self.file_command(command, None);
                }
            }
        }
        let submenu_indent = if legacy_rows { 32. } else { 0. };
        clipped_submenu(ui, "Open externally", "\u{e8a7}", submenu_indent, |ui| {
            self.external_rows(ui);
        });
        ui.add(egui::Separator::default().spacing(2.));
        if menu_command_with_layout(ui, true, "Compare", "\u{e8a9}", "C", legacy_rows).clicked() {
            close_command_menu(ui);
            self.request_workspace(ui.ctx(), workspace::Workspace::Compare);
        }
        if menu_command_with_layout(ui, true, "Histogram", "\u{e9d9}", "H", legacy_rows).clicked() {
            self.preferences.histogram = !self.preferences.histogram;
            close_command_menu(ui);
        }
        if menu_command_with_layout(ui, true, "Color picker", "\u{e7e6}", "P", legacy_rows)
            .clicked()
        {
            self.toggle_color_picker();
            close_command_menu(ui);
        }
        if menu_command(ui, file_ready, "Start slideshow", "\u{e768}", "").clicked() {
            close_command_menu(ui);
            self.request_workspace(ui.ctx(), workspace::Workspace::Slideshow);
        }
        self.canvas.menu(ui, submenu_indent);
        clipped_submenu(ui, "AI & Local tools", "\u{e950}", submenu_indent, |ui| {
            crate::ui_chrome::style_menu_popup(ui);
            self.more_workspace_commands(ui);
        });
        ui.add(egui::Separator::default().spacing(2.));
        if menu_command(ui, self.handoff_ready(), "Print…", "\u{e749}", "").clicked() {
            close_command_menu(ui);
            self.request_handoff(ui.ctx(), Handoff::Print);
        }
        clipped_submenu(ui, "Personalize", "\u{e771}", submenu_indent, |ui| {
            self.personalization_rows(ui);
        });
        self.viewer_preferences_menu(ui, false, image_ready, submenu_indent);
        self.more_settings(ui, legacy_rows);
        self.more_fullscreen_row(ui, legacy_rows);
    }

    fn more_fullscreen_row(&mut self, ui: &mut Ui, wide_viewer: bool) {
        let fullscreen_label = if self.fullscreen {
            "Exit full screen"
        } else {
            "Full screen"
        };
        let fullscreen_glyph = if self.fullscreen {
            "\u{e73f}"
        } else {
            "\u{e740}"
        };
        let fs_row = menu_command_with_layout(
            ui,
            true,
            fullscreen_label,
            fullscreen_glyph,
            "F11",
            wide_viewer,
        );
        fs_row.ctx.accesskit_node_builder(fs_row.id, |node| {
            node.set_role(egui::accesskit::Role::Button);
        });
        if fs_row.clicked() {
            self.toggle_fullscreen(ui.ctx());
            close_command_menu(ui);
        }
    }

    fn more_file_ready(&self) -> bool {
        self.nav.selected_path(self.nav.active).is_some()
            && !self.folder_loading
            && !self.file_worker.busy
    }

    fn external_rows(&mut self, ui: &mut Ui) {
        use crate::file_actions::FileCommand;
        #[cfg(windows)]
        {
            let row = menu_command(ui, true, "Windows file defaults…", "\u{e713}", "");
            if row.clicked() {
                close_command_menu(ui);
                if let Err(error) = focusview_associations::windows::open_default_apps() {
                    self.global_message = format!("Could not open Default Apps: {error}");
                }
            }
            ui.separator();
        }
        let row = menu_command(
            ui,
            self.more_file_ready(),
            "Open with another app…",
            "\u{e8a7}",
            "",
        );
        if row.clicked() {
            close_command_menu(ui);
            self.file_command(FileCommand::OpenWith, None);
        }
    }

    fn personalization_rows(&mut self, ui: &mut Ui) {
        for (kind, caption) in [
            (Handoff::Wallpaper, "Set as desktop background"),
            (Handoff::LockScreen, "Set as lock screen"),
        ] {
            let row = menu_command(ui, self.handoff_ready(), caption, "", "");
            if row.clicked() {
                close_command_menu(ui);
                self.request_handoff(ui.ctx(), kind);
            }
        }
    }

    fn additional_preferences_rows(&mut self, ui: &mut Ui) {
        let mut focus = crate::ui_accessibility::CommandMenuFocus::new(ui);
        self.additional_viewer_preferences(ui, false, &mut focus);
        focus.finish(ui);
    }

    pub(super) fn additional_more_menu(&mut self, ui: &mut Ui) {
        clipped_submenu(ui, "Additional viewer preferences", "\u{e713}", 32., |ui| {
            crate::ui_accessibility::command_menu(
                ui,
                "alternate-preferences",
                "Additional viewer preferences",
                |ui| self.additional_preferences_rows(ui),
            );
        });
        clipped_submenu(ui, "More viewer commands", "\u{e712}", 32., |ui| {
            let pane = &self.panes[self.nav.active.index()];
            let ready = pane.presented.is_some() && !pane.loading;
            crate::ui_accessibility::command_menu(
                ui,
                "alternate-commands",
                "More viewer commands",
                |ui| self.more_compact_commands(ui, ready),
            );
        });
    }

    fn more_settings(&mut self, ui: &mut Ui, legacy_rows: bool) {
        let row =
            menu_command_with_layout(ui, true, "Settings…", "\u{e713}", "Ctrl+,", legacy_rows);
        if row.clicked() {
            self.open_settings_window(ui.ctx(), settings_window::Page::General);
            close_command_menu(ui);
        }
    }

    fn more_fit(&mut self, ui: &mut Ui, ready: bool) {
        if icon_button(ui, ready, "Fit to window", "Fit image to window", "Ctrl+0").clicked() {
            self.component_action(
                "viewer.fit",
                focusview_components::actions::Source::UserInterface,
            );
            close_command_menu(ui);
        }
    }

    fn more_explorer(&mut self, ui: &mut Ui) {
        if crate::ui_chrome::menu_selectable(ui, self.explorer, "Explorer")
            .on_hover_text("E")
            .clicked()
            && self.component_access(focusview_components::catalog::EXPLORER)
        {
            self.explorer = !self.explorer;
            close_command_menu(ui);
        }
    }

    pub(super) fn more_commands(&mut self, ui: &mut Ui, compact: bool, legacy_rows: bool) {
        let wide_viewer = !compact && (legacy_rows || self.editor.is_none());
        let ready = self.more_primary_commands(ui, compact, legacy_rows, wide_viewer);
        if !wide_viewer {
            self.more_compact_commands(ui, ready);
        }
    }

    fn more_primary_commands(
        &mut self,
        ui: &mut Ui,
        compact: bool,
        legacy_rows: bool,
        wide_viewer: bool,
    ) -> bool {
        let can_export = self.editor.as_ref().map_or_else(
            || self.can_edit(),
            crate::edit_ui::EditorScreen::can_request_native_export,
        );
        use crate::edit_ui::ExportCommand;
        for (label, command, glyph, shortcut) in [
            (
                "Save as / convert…",
                ExportCommand::Copy,
                "\u{e74e}",
                "Ctrl+Shift+S",
            ),
            ("Resize a copy…", ExportCommand::Resize, "\u{e70f}", ""),
        ] {
            let row = menu_command(ui, can_export, label, glyph, shortcut);
            if row.clicked() {
                close_command_menu(ui);
                self.request_native_export(ui.ctx(), command);
            }
        }
        let ready = self.panes[self.nav.active.index()].presented.is_some()
            && !self.panes[self.nav.active.index()].loading;
        if wide_viewer {
            self.wide_viewer_actions(ui, ready, legacy_rows);
        } else if !compact {
            self.more_fit(ui, ready);
        }
        ready
    }

    fn more_compact_commands(&mut self, ui: &mut Ui, ready: bool) {
        ui.add(egui::Separator::default().spacing(2.));
        self.more_image_commands(ui, ready);
        if menu_command(ui, true, "Compare", "\u{e8a9}", "C").clicked() {
            self.request_workspace(ui.ctx(), workspace::Workspace::Compare);
            close_command_menu(ui);
        }
        self.more_explorer(ui);
        clipped_submenu(ui, "AI & Local tools", "\u{e950}", 0., |ui| {
            crate::ui_chrome::style_menu_popup(ui);
            self.more_workspace_commands(ui);
        });
        ui.add(egui::Separator::default().spacing(2.));
        self.file_menu(ui);
        self.canvas.menu(ui, 0.);
        self.handoff_menu(ui);
        self.viewer_preferences_menu(ui, true, ready, 0.);
        self.more_settings(ui, false);
        self.more_fullscreen_row(ui, false);
    }

    fn more_image_commands(&mut self, ui: &mut Ui, ready: bool) {
        ui.horizontal(|ui| {
            let zoom_out = icon_button(ui, ready, "−", "Zoom out", "Minus");
            if zoom_out.clicked() {
                self.zoom_active(ui.ctx(), 0.8, None, self.active_stage_rect(ui.ctx()));
            }
            if icon_button(ui, ready, "1:1", "Actual image size", "Ctrl+1").clicked() {
                self.component_action(
                    "viewer.actual-size",
                    focusview_components::actions::Source::UserInterface,
                );
            }
            if icon_button(ui, ready, "+", "Zoom in", "Plus").clicked() {
                self.zoom_active(ui.ctx(), 1.25, None, self.active_stage_rect(ui.ctx()));
            }
        });
        self.animation_commands(ui);
        ui.horizontal(|ui| {
            let ready = self.can_orient();
            if icon_button(ui, ready, "Rotate", "Rotate image clockwise", "R").clicked() {
                self.change_orientation(orientation::Change::Rotate);
            }
            if icon_button(
                ui,
                ready,
                "Flip",
                "Flip image horizontally",
                "Enter or Space",
            )
            .clicked()
            {
                self.change_orientation(orientation::Change::Flip);
            }
            if self.orientation.pending() {
                ui.spinner();
            }
        });
    }

    fn more_workspace_commands(&mut self, ui: &mut Ui) {
        let agent = menu_command(ui, true, "AI Assistant", "\u{e950}", "Ctrl+Alt+A");
        if agent.clicked() && self.component_access(focusview_components::catalog::AGENT) {
            self.toggle_agent();
            close_command_menu(ui);
        }
        if menu_command(ui, true, "Remove background", "\u{e8b3}", "").clicked() {
            self.request_workspace(ui.ctx(), workspace::Workspace::Background);
            close_command_menu(ui);
        }
        if menu_command(ui, true, "Upscale image", "\u{e740}", "").clicked()
            && self.component_access(focusview_components::catalog::INTELLIGENCE)
        {
            self.background.hide();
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
            self.upscale.toggle();
            self.erase.hide();
            close_command_menu(ui);
        }
        if menu_command(ui, true, "Magic erase", "\u{e75c}", "").clicked()
            && self.component_access(focusview_components::catalog::INTELLIGENCE)
        {
            self.background.hide();
            self.upscale.hide();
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
            self.erase.toggle();
            close_command_menu(ui);
        }
        ui.separator();
        for (label, glyph, workspace) in [
            ("Local library…", "\u{e8b9}", workspace::Workspace::Library),
            (
                "Local intelligence…",
                "\u{e721}",
                workspace::Workspace::Analysis,
            ),
            ("Local AI models…", "\u{e74c}", workspace::Workspace::Models),
        ] {
            if menu_command(ui, true, label, glyph, "").clicked() {
                self.request_workspace(ui.ctx(), workspace);
                close_command_menu(ui);
            }
        }
    }

    fn viewer_preferences_menu(
        &mut self,
        ui: &mut Ui,
        compact: bool,
        image_ready: bool,
        indent: f32,
    ) {
        clipped_submenu(ui, "Viewer preferences", "\u{e9e9}", indent, |ui| {
            crate::ui_accessibility::command_menu(
                ui,
                "viewer-view-scroll",
                "View commands",
                |ui| self.preference_rows(ui, compact, image_ready, indent),
            );
        });
    }

    fn preference_rows(&mut self, ui: &mut Ui, compact: bool, image_ready: bool, indent: f32) {
        let mut focus = crate::ui_accessibility::CommandMenuFocus::new(ui);
        for (label, shortcut, action) in [
            ("Fit to window", "Ctrl+0", "viewer.fit"),
            ("Actual size", "Ctrl+1", "viewer.actual-size"),
        ] {
            let row = if indent > 0. {
                menu_command_row(ui, image_ready, label, "", shortcut, 26., Some(219.))
            } else {
                menu_command(ui, image_ready, label, "", shortcut)
            };
            if focus.track(row).clicked() {
                self.component_action(action, focusview_components::actions::Source::UserInterface);
                close_command_menu(ui);
            }
        }
        let caption = "Mouse wheel browses images";
        if indent > 0. {
            let selected = self.preferences.wheel_navigates;
            let mark = if selected { "\u{e73e}" } else { "" };
            let padding = if selected { 12. } else { 26. };
            let row = focus.track(menu_command_row(
                ui,
                true,
                caption,
                mark,
                "",
                padding,
                Some(219.),
            ));
            row.ctx.accesskit_node_builder(row.id, |node| {
                node.set_role(egui::accesskit::Role::MenuItemCheckBox);
                node.set_toggled(selected.into());
            });
            if row.clicked() {
                self.preferences.wheel_navigates = !selected;
                close_command_menu(ui);
            }
        } else {
            focus.track(ui.checkbox(&mut self.preferences.wheel_navigates, caption));
        }
        ui.separator();
        self.additional_viewer_preferences(ui, compact, &mut focus);
        focus.finish(ui);
    }

    fn additional_viewer_preferences(
        &mut self,
        ui: &mut Ui,
        compact: bool,
        focus: &mut crate::ui_accessibility::CommandMenuFocus,
    ) {
        crate::ui_chrome::style_menu_popup(ui);
        if compact && focus.track(ui.button("Start slideshow")).clicked() {
            self.request_workspace(ui.ctx(), workspace::Workspace::Slideshow);
            ui.close();
        }
        if focus.track(ui.button("File types…")).clicked() {
            self.associations.visible = true;
            ui.close();
        }
        #[cfg(windows)]
        if focus.track(ui.button("Metadata recovery…")).clicked() {
            self.metadata_recovery.open(&mut self.library);
            ui.close();
        }
        if compact && menu_command(ui, true, "Color picker", "\u{e7e6}", "P").clicked() {
            self.toggle_color_picker();
            close_command_menu(ui);
        }
        let thumb_slider = ui.add(
            egui::Slider::new(&mut self.preferences.thumbnail_width, 88.0..=176.0)
                .text("Thumbnail size"),
        );
        #[cfg(windows)]
        motion::mark_slider_owns_arrows(&thumb_slider);
        ui.separator();
        crate::ui_chrome::field_caption(ui, "IMAGE ORDER");
        for field in [
            crate::browser::SortField::Name,
            crate::browser::SortField::Modified,
            crate::browser::SortField::Created,
            crate::browser::SortField::Size,
        ] {
            crate::ui_chrome::menu_selectable_value(
                ui,
                &mut self.browser.sort_field,
                field,
                field.label(),
            );
        }
        ui.separator();
        crate::ui_chrome::menu_selectable_value(
            ui,
            &mut self.browser.descending,
            false,
            "Ascending",
        );
        crate::ui_chrome::menu_selectable_value(
            ui,
            &mut self.browser.descending,
            true,
            "Descending",
        );
        if self.browser.rebuild_if_changed() {
            self.preferences.descending = self.browser.descending;
            self.preferences.sort_field = self.browser.sort_field;
            self.held_navigation.reset();
        }
        ui.separator();
        if focus
            .track(ui.button("Refresh current folder · F5"))
            .clicked()
        {
            self.browse_action(BrowserAction::Refresh);
            ui.close();
        }
    }
}
