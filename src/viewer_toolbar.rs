//! Responsive viewer command composition; service and codec ownership stays separate.
use super::*;
use crate::ui_accessibility::{close_command_menu, focus_visible, icon_button};
#[cfg(test)]
#[path = "viewer_toolbar_tests.rs"]
mod tests;
impl Viewer {
    fn more_popup(
        &mut self,
        ui: &mut Ui,
        more: &egui::Response,
        compact: bool,
        wide_viewer: bool,
    ) -> bool {
        let popup = egui::Popup::menu(more)
            .sense(egui::Sense::hover())
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let alternate = wide_viewer
            && (more.secondary_clicked()
                || (more.has_focus()
                    && ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10))));
        let popup = if alternate {
            popup.open_memory(egui::SetOpenCommand::Bool(true))
        } else {
            popup
        };
        let viewport = ui.ctx().content_rect();
        let space_above = more.rect.top() - viewport.top();
        let centered = wide_viewer && space_above >= 570.;
        let legacy_menu = centered || (wide_viewer && viewport.width() >= 1100.);
        let short_centered = legacy_menu && !centered && space_above >= 405.;
        let short_menu_top = (more.rect.center().y - 288.).clamp(
            viewport.top() + 4.,
            (viewport.bottom() - 300.).max(viewport.top() + 4.),
        );
        let menu_height = if centered {
            546.
        } else if short_centered {
            (space_above - 12.).clamp(120., 546.)
        } else {
            (viewport.bottom() - short_menu_top - 8.).clamp(120., 546.)
        };
        let menu_width = if legacy_menu {
            252.
        } else if wide_viewer {
            232.
        } else {
            264.
        };
        let popup = if wide_viewer && !legacy_menu {
            popup.anchor(more.rect.translate(vec2(-32., 0.)))
        } else {
            popup
        };
        let popup = if compact {
            let frame = egui::Frame::popup(ui.style())
                .fill(crate::ui_chrome::MENU_SURFACE)
                .stroke(Stroke::new(1., crate::ui_chrome::MENU_BORDER))
                .corner_radius(6);
            popup.frame(frame)
        } else {
            let frame = egui::Frame::popup(ui.style())
                .fill(crate::ui_chrome::MENU_SURFACE)
                .stroke(Stroke::new(1., crate::ui_chrome::MENU_BORDER))
                .corner_radius(6);
            let frame = if legacy_menu {
                frame.inner_margin(egui::Margin::symmetric(6, 4))
            } else {
                frame
            };
            let popup = popup.width(menu_width).frame(frame);
            if centered {
                popup.align(egui::RectAlign::TOP).gap(4.)
            } else if short_centered {
                // The shorter in-client fallback fills the space above More.
                popup
                    .anchor(more.rect.center_top())
                    .align(egui::RectAlign::TOP)
                    .align_alternatives(&[])
                    .gap(4.)
            } else if legacy_menu {
                let left = (more.rect.left() - menu_width - 16.).max(viewport.left() + 4.);
                popup
                    .anchor(pos2(left, short_menu_top))
                    .align(egui::RectAlign::BOTTOM_START)
                    .align_alternatives(&[])
            } else {
                popup.align(egui::RectAlign::TOP_END)
            }
        };
        let was_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(more));
        let alternate_id = more.id.with("alternate");
        if alternate || !was_open {
            ui.data_mut(|data| data.insert_temp(alternate_id, alternate));
        }
        let additional = ui.data(|data| data.get_temp::<bool>(alternate_id).unwrap_or(false));
        if wide_viewer {
            more.ctx.accesskit_node_builder(more.id, |node| {
                node.set_description(
                    "Right-click or press Shift+F10 for additional viewer commands.",
                );
            });
        }
        popup.show(|ui| {
            ui.memory_mut(|memory| memory.set_modal_layer(ui.layer_id()));
            let commands = |ui: &mut Ui| {
                if !compact {
                    ui.set_max_width(menu_width);
                    ui.spacing_mut().interact_size.y = 28.;
                    ui.spacing_mut().item_spacing.y = 0.;
                }
                if legacy_menu {
                    ui.spacing_mut().menu_margin = egui::Margin::symmetric(6, 4);
                    ui.visuals_mut().window_fill = crate::ui_chrome::MENU_SURFACE;
                    ui.visuals_mut().window_stroke = Stroke::new(1., crate::ui_chrome::MENU_BORDER);
                }
                if compact {
                    self.favorite_command(ui);
                    self.view_commands(ui);
                    ui.separator();
                }
                if self.nav.compare {
                    self.compare_commands(ui);
                    self.compare_view_commands(ui);
                    ui.separator();
                }
                if additional {
                    self.additional_more_menu(ui);
                } else {
                    self.more_commands(ui, compact, legacy_menu);
                }
            };
            if legacy_menu {
                // The popup's default area height also caps the scroll body.
                let scroll = &mut ui.spacing_mut().scroll;
                scroll.dormant_handle_opacity = 0.;
                scroll.active_handle_opacity = 0.;
                ui.set_max_height(menu_height);
                crate::ui_accessibility::command_menu_sized(
                    ui,
                    "viewer-more-scroll",
                    "Viewer commands",
                    vec2(menu_width, menu_height),
                    commands,
                );
            } else {
                crate::ui_accessibility::command_menu(
                    ui,
                    "viewer-more-scroll",
                    "Viewer commands",
                    commands,
                );
            }
        });
        egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(more))
    }

    #[cfg(windows)]
    pub(super) fn more_popup_for_media(&mut self, ui: &mut Ui, more: &egui::Response) -> bool {
        self.more_popup(ui, more, false, !self.nav.compare)
    }

    pub(super) fn bottom_bar(&mut self, ui: &mut Ui) {
        use crate::ui_chrome::{action, panel_toggle, separator};
        let stage = self
            .last_stage
            .unwrap_or_else(|| ui.available_rect_before_wrap());
        let exporting = self.viewer_export_pending();
        let behind_dialog =
            exporting || self.agent.consent_open() || self.shortcut_reference.visible;
        let editing = self.editor.is_some() && !exporting;
        let compact = !editing && stage.width() - 32. < 600.;
        let (buttons, dividers) = if compact {
            (2, 0)
        } else if self.nav.compare {
            (13, 3)
        } else {
            (11, 2)
        };
        // Each icon owns a 32-point target. Only the frame margin sits outside the row.
        let width = (buttons * 32 + dividers * 9 + (buttons + dividers - 1) * 2 + 14) as f32;
        let wide_viewer = !compact && !self.nav.compare && (!editing || stage.width() >= width);
        let appearance = crate::ui_chrome::toolbar_appearance(
            ui.ctx(),
            stage,
            width,
            self.agent.visible || self.shortcut_reference.visible || exporting,
        );
        if !appearance.interactive && appearance.opacity == 0. {
            return;
        }
        let position = pos2(
            stage.center().x - width * 0.5,
            stage.bottom() - 24. - crate::ui_chrome::TOOLBAR_HEIGHT,
        );
        let enabled = ui.is_enabled();
        egui::Area::new(crate::ui_chrome::toolbar_id())
            .order(if behind_dialog || self.library.visible {
                egui::Order::Middle
            } else {
                egui::Order::Foreground
            })
            .fixed_pos(position)
            .movable(false)
            .fade_in(false)
            .interactable(appearance.interactive && !behind_dialog)
            .enabled(enabled && appearance.interactive && !behind_dialog)
            .constrain(!editing)
            .show(ui.ctx(), |ui| {
                if !enabled {
                    ui.disable();
                }
                ui.set_opacity(if exporting { 1. } else { appearance.opacity });
                if editing {
                    ui.set_clip_rect(ui.clip_rect().intersect(stage));
                }
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1., DIVIDER))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        ui.set_width(width - 14.);
                        ui.set_height(32.);
                        ui.spacing_mut().item_spacing = vec2(2., 0.);
                        ui.spacing_mut().interact_size.y = 32.;
                        ui.horizontal(|ui| {
                            let available = !self.nav.files.is_empty() && !self.folder_loading;
                            if !compact {
                                let path = self.nav.selected_path(self.nav.active).cloned();
                                let favorite = path
                                    .as_ref()
                                    .is_some_and(|p| self.preferences.favorite_images.contains(p));
                                if action(
                                    ui,
                                    available && !self.file_worker.busy,
                                    if favorite { "\u{e735}" } else { "\u{e734}" },
                                    if favorite {
                                        "Remove image from favorites"
                                    } else {
                                        "Add image to favorites"
                                    },
                                    "",
                                    favorite,
                                )
                                .clicked()
                                {
                                    self.file_command(
                                        crate::file_actions::FileCommand::Favorite,
                                        path,
                                    );
                                }
                                if action(
                                    ui,
                                    self.can_orient(),
                                    "\u{e7ad}",
                                    "Rotate clockwise",
                                    "R",
                                    false,
                                )
                                .clicked()
                                {
                                    self.change_orientation(orientation::Change::Rotate);
                                }
                                if action(
                                    ui,
                                    self.can_orient(),
                                    "\u{e8ab}",
                                    "Flip horizontally",
                                    "",
                                    false,
                                )
                                .clicked()
                                {
                                    self.change_orientation(orientation::Change::Flip);
                                }
                            }
                            if action(
                                ui,
                                self.can_edit(),
                                "\u{e70f}",
                                "Edit image",
                                "Ctrl+E",
                                false,
                            )
                            .clicked()
                            {
                                self.start_editor(ui.ctx());
                            }
                            if !compact {
                                if action(
                                    ui,
                                    true,
                                    "\u{e740}",
                                    "Toggle full screen",
                                    "F11",
                                    self.fullscreen,
                                )
                                .clicked()
                                {
                                    self.toggle_fullscreen(ui.ctx());
                                }
                                separator(ui);
                            }
                            crate::ui_chrome::menu_toggle(ui, "\u{e712}", "MORE", |ui, more| {
                                self.more_popup(ui, more, compact, wide_viewer)
                            });
                            if !compact {
                                separator(ui);
                                if panel_toggle(
                                    ui,
                                    crate::ui_chrome::SPARKLE_GLYPH,
                                    "Toggle AI assistant",
                                    "Alt+A / Ctrl+Alt+A",
                                    self.agent.visible,
                                )
                                .clicked()
                                    && self.component_access(focusview_components::catalog::AGENT)
                                {
                                    self.toggle_agent();
                                }
                                if panel_toggle(
                                    ui,
                                    "\u{e8b7}",
                                    "Toggle Explorer",
                                    "E / Alt+E",
                                    self.explorer,
                                )
                                .clicked()
                                    && self
                                        .component_access(focusview_components::catalog::EXPLORER)
                                {
                                    self.explorer = !self.explorer;
                                }
                                let sort = action(ui, true, "\u{e8cb}", "Sort images", "", false);
                                egui::Popup::menu(&sort).show(|ui| self.sort_commands(ui));
                                if panel_toggle(ui, "\u{e8b9}", "Filmstrip", "S", self.filmstrip)
                                    .clicked()
                                {
                                    self.component_action(
                                        "filmstrip.toggle",
                                        focusview_components::actions::Source::UserInterface,
                                    );
                                }
                                if panel_toggle(ui, "\u{e946}", "Info", "I / Alt+I", self.info)
                                    .clicked()
                                {
                                    self.toggle_info();
                                }
                                if self.nav.compare {
                                    separator(ui);
                                    if action(
                                        ui,
                                        true,
                                        "\u{e71b}",
                                        "Linked pan and zoom",
                                        "L",
                                        self.nav.linked,
                                    )
                                    .clicked()
                                    {
                                        self.toggle_link();
                                    }
                                    if action(
                                        ui,
                                        true,
                                        "\u{e89a}",
                                        "Wipe comparison",
                                        "W",
                                        self.nav.wipe,
                                    )
                                    .clicked()
                                    {
                                        self.toggle_wipe();
                                    }
                                }
                            }
                        });
                    });
            });
    }
    pub(super) fn sort_commands(&mut self, ui: &mut Ui) {
        crate::ui_chrome::style_menu_popup(ui);
        ui.set_min_width(148.);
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
    }
    fn favorite_command(&mut self, ui: &mut Ui) {
        let available = !self.nav.files.is_empty() && !self.folder_loading;
        let path = self.nav.selected_path(self.nav.active).cloned();
        let favorite = path
            .as_ref()
            .is_some_and(|path| self.preferences.favorite_images.contains(path));
        let response = icon_button(
            ui,
            available && !self.file_worker.busy,
            if favorite { "★" } else { "☆" },
            if favorite {
                "Remove image from favorites"
            } else {
                "Add image to favorites"
            },
            "Enter or Space",
        );
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_toggled(if favorite {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            });
        });
        if response.clicked() {
            self.file_command(crate::file_actions::FileCommand::Favorite, path);
            close_command_menu(ui);
        }
    }
    fn view_commands(&mut self, ui: &mut Ui) {
        let ready = self.panes[self.nav.active.index()].presented.is_some()
            && !self.panes[self.nav.active.index()].loading;
        if icon_button(ui, ready, "Fit", "Fit image to window", "Ctrl+0").clicked() {
            self.component_action(
                "viewer.fit",
                focusview_components::actions::Source::UserInterface,
            );
            close_command_menu(ui);
        }
        if focus_visible(crate::ui_chrome::menu_selectable(
            ui,
            self.filmstrip,
            "Filmstrip",
        ))
        .on_hover_text("S · Toggle filmstrip")
        .clicked()
        {
            self.component_action(
                "filmstrip.toggle",
                focusview_components::actions::Source::UserInterface,
            );
            close_command_menu(ui);
        }
        if focus_visible(crate::ui_chrome::menu_selectable(ui, self.info, "Info"))
            .on_hover_text("I · Image information")
            .clicked()
        {
            self.toggle_info();
            close_command_menu(ui);
        }
    }
    fn compare_commands(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Exit compare")
                .on_hover_text("C · Exit comparison")
                .clicked()
            {
                self.toggle_compare();
                close_command_menu(ui);
            }
            let active_name = if self.nav.active == Pane::Primary {
                "Left active"
            } else {
                "Right active"
            };
            if ui
                .button(active_name)
                .on_hover_text("Ctrl+Tab · Switch compare pane")
                .clicked()
            {
                self.nav.switch_active();
                close_command_menu(ui);
            }
        });
    }
    fn compare_view_commands(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if focus_visible(crate::ui_chrome::menu_selectable(
                ui,
                self.nav.linked,
                "Link",
            ))
            .on_hover_text("L · Linked pan and zoom")
            .clicked()
            {
                self.toggle_link();
                close_command_menu(ui);
            }
            if focus_visible(crate::ui_chrome::menu_selectable(ui, self.nav.wipe, "Wipe"))
                .on_hover_text("W · Wipe comparison")
                .clicked()
            {
                self.toggle_wipe();
                close_command_menu(ui);
            }
        });
        if self.nav.wipe {
            crate::ui_accessibility::wipe_slider(ui, &mut self.nav);
        }
    }
    pub(super) fn animation_commands(&mut self, ui: &mut Ui) {
        if let Some(player) = self.animations[self.nav.active.index()].as_mut() {
            ui.separator();
            let now = Instant::now();
            let mut changed = false;
            if icon_button(ui, true, "\u{e892}", "Previous frame", "Comma").clicked() {
                player.step(-1, now);
                changed = true;
            }
            if ui
                .button(if player.playing { "Pause" } else { "Play" })
                .on_hover_text("Space")
                .clicked()
            {
                player.toggle(now);
            }
            if icon_button(ui, true, "\u{e893}", "Next frame", "Period").clicked() {
                player.step(1, now);
                changed = true;
            }
            if icon_button(
                ui,
                true,
                &format!("{:.2}×", player.rate),
                &format!("Playback rate {} times", player.rate),
                "Enter or Space",
            )
            .clicked()
            {
                let current = crate::m5_animation::RATES
                    .iter()
                    .position(|v| *v == player.rate)
                    .unwrap_or(2);
                player.set_rate(
                    crate::m5_animation::RATES[(current + 1) % crate::m5_animation::RATES.len()],
                    now,
                );
            }
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    player.frame + 1,
                    player.sequence.frames.len()
                ))
                .color(QUIET),
            );
            if changed {
                self.present_animation_frame(ui.ctx(), self.nav.active);
            }
        }
    }
}
