//! The image flyout follows the pinned viewer's menu. Explorer and Filmstrip
//! keep their own file-management commands.
use super::*;
use crate::{file_actions::FileCommand, ui_accessibility::CommandMenuFocus};
use egui::{
    SetOpenCommand,
    containers::menu::{MenuState, SubMenu},
};

const MENU_WIDTH: f32 = 180.;
const ROW_HEIGHT: f32 = 28.;
const GROUP_GAP: f32 = 3.2;
const MENU_OUTLINE: Color32 = crate::ui_chrome::MENU_BORDER;
const MENU_DIVIDER: Color32 = crate::ui_chrome::BORDER;
const MENU_TEXT: Color32 = crate::ui_chrome::TEXT_PRIMARY;

enum Command {
    File(FileCommand),
    ColorPicker,
    Rotate,
    Launch(focusview_external_apps::App),
    ChooseApp,
    ManageApps,
}

fn row_text(label: &str, glyph: &str, color: Color32) -> egui::text::LayoutJob {
    let mut text = egui::text::LayoutJob::default();
    if crate::ui_chrome::Icon::from_glyph(glyph).is_some() {
        text.append(
            label,
            26.,
            egui::TextFormat::simple(FontId::proportional(12.), color),
        );
        return text;
    }
    text.append(
        glyph,
        0.,
        egui::TextFormat::simple(crate::ui_chrome::font(16.), color),
    );
    text.append(
        label,
        if glyph.is_empty() { 26. } else { 13. },
        egui::TextFormat::simple(FontId::proportional(12.), color),
    );
    text
}

fn row(ui: &Ui, label: &str, glyph: &str) -> egui::Button<'static> {
    egui::Button::new(row_text(label, glyph, ui.visuals().text_color())).frame_when_inactive(false)
}

fn menu_item(ui: &mut Ui, enabled: bool, label: &str, glyph: &str) -> egui::Response {
    let button = row(ui, label, glyph);
    let response = ui.add_enabled(enabled, button);
    crate::ui_chrome::paint_menu_row_icon(ui, &response, glyph);
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
        node.set_label(label);
    });
    response
}

fn style_rows(ui: &mut Ui) {
    ui.visuals_mut().override_text_color = Some(MENU_TEXT);
    ui.visuals_mut().window_fill = crate::ui_chrome::MENU_SURFACE;
    ui.visuals_mut().window_stroke = Stroke::new(1., MENU_OUTLINE);
    ui.visuals_mut().window_corner_radius = egui::CornerRadius::same(6);
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
    ui.visuals_mut().widgets.hovered.weak_bg_fill = crate::ui_chrome::SURFACE_HOVER;
    ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
    ui.spacing_mut().menu_margin = egui::Margin::symmetric(4, 4);
    ui.spacing_mut().interact_size.y = ROW_HEIGHT;
    ui.spacing_mut().item_spacing.y = 0.;
    ui.spacing_mut().button_padding = vec2(9., 4.);
}

fn group_divider(ui: &mut Ui) {
    let (bounds, _) = ui.allocate_exact_size(vec2(ui.available_width(), GROUP_GAP), Sense::hover());
    ui.painter().hline(
        bounds.x_range(),
        bounds.center().y,
        Stroke::new(1., MENU_DIVIDER),
    );
}

fn open_with(
    ui: &mut Ui,
    opening: bool,
    escape_repeat: bool,
    content: impl FnOnce(&mut Ui),
) -> egui::Response {
    let child = SubMenu::id_from_widget_id(ui.next_auto_id());
    let open = MenuState::from_ui(ui, |state, _| state.open_item == Some(child));
    let back = open && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    let hover = ui.ctx().pointer_hover_pos();
    let ignore_hover = child.with("dismissed-at");
    let stationary = ui.data_mut(|data| {
        if back {
            if let Some(point) = hover {
                data.insert_temp(ignore_hover, point);
            }
            true
        } else if !opening
            && data
                .get_temp::<Pos2>(ignore_hover)
                .is_some_and(|point| Some(point) == hover)
        {
            true
        } else {
            data.remove::<Pos2>(ignore_hover);
            false
        }
    });
    if back {
        MenuState::from_ui(ui, |state, _| state.open_item = None);
    }

    let inactive = ui.visuals().widgets.inactive;
    if open && !back {
        ui.visuals_mut().widgets.inactive = ui.visuals().widgets.open;
    }
    let button = row(ui, "Open with", "\u{e8a7}").right_text("  ");
    let response = ui.add(button);
    crate::ui_chrome::paint_menu_row_icon(ui, &response, "\u{e8a7}");
    let chev = Rect::from_center_size(
        pos2(response.rect.right() - 12., response.rect.center().y),
        vec2(10., 10.),
    );
    crate::ui_chrome::icons::paint(
        ui.painter(),
        chev,
        9.5,
        crate::ui_chrome::Icon::ChevronRight,
        if response.hovered() || open {
            MENU_TEXT
        } else {
            crate::ui_chrome::TEXT_SECONDARY
        },
    );
    ui.visuals_mut().widgets.inactive = inactive;
    if back || (escape_repeat && ui.memory(|memory| memory.had_focus_last_frame(response.id))) {
        response.request_focus();
        ui.request_repaint();
    }

    let mut anchor = response.clone();
    // Leave click and keyboard activation available. A stationary pointer
    // over the row should not immediately reopen a keyboard-dismissed child.
    if stationary {
        if !back && response.clicked() {
            ui.data_mut(|data| data.remove::<Pos2>(ignore_hover));
        } else {
            anchor.rect = Rect::NOTHING;
        }
    }
    let expanded = SubMenu::new().show(ui, &anchor, content).is_some();
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
        node.set_label("Open with");
        node.set_expanded(expanded);
    });
    response
}

impl Viewer {
    pub(super) fn image_context_menu(&mut self, response: &egui::Response, pane: Pane) {
        let ctx = &response.ctx;
        let id = egui::Popup::default_response_id(response);
        let pointer = response.secondary_clicked();
        let keyboard = response.enabled()
            && response.has_focus()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|input| input.consume_key(Modifiers::SHIFT, Key::F10));
        if !pointer && !keyboard && !egui::Popup::is_id_open(ctx, id) {
            return;
        }
        if !response.enabled() || self.viewer_dialog_blocked(ctx) {
            egui::Popup::close_id(ctx, id);
            return;
        }

        let target_id = id.with("source");
        let surface = &self.panes[pane.index()];
        let Some(target) = self.nav.selected_path(pane).filter(|path| {
            surface
                .provisional
                .as_ref()
                .map(|preview| &preview.image)
                .into_iter()
                .chain(surface.presented.as_ref())
                .any(|image| crate::live_folder::same_path(path, &image.path))
        }) else {
            egui::Popup::close_id(ctx, id);
            return;
        };
        if keyboard || pointer {
            let anchor = if pointer {
                response
                    .interact_pointer_pos()
                    .unwrap_or(response.rect.center())
            } else {
                response.rect.center()
            };
            ctx.data_mut(|data| data.insert_temp(target_id, (target.clone(), anchor)));
        }
        let Some((source, anchor)) = ctx.data(|data| data.get_temp::<(PathBuf, Pos2)>(target_id))
        else {
            egui::Popup::close_id(ctx, id);
            return;
        };
        if target != &source {
            egui::Popup::close_id(ctx, id);
            return;
        }

        if keyboard || pointer {
            self.nav.activate(pane);
        }

        let frame = egui::Frame::popup(&ctx.style_of(ctx.theme()))
            .fill(crate::ui_chrome::MENU_SURFACE)
            .stroke(Stroke::new(1., MENU_OUTLINE))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(4, 4));
        let width = MENU_WIDTH.min((ctx.content_rect().width() - 16.).max(0.));
        let content_width = (width - frame.total_margin().sum().x).max(0.);
        let max_height = (ctx.content_rect().height() - 16.).max(ROW_HEIGHT);
        let selected = egui::Popup::context_menu(response)
            .anchor(anchor)
            .align(egui::RectAlign::BOTTOM_START)
            .width(width)
            .frame(frame)
            .open_memory(if keyboard || pointer {
                Some(SetOpenCommand::Bool(true))
            } else if response.clicked_by(egui::PointerButton::Primary) {
                Some(SetOpenCommand::Bool(false))
            } else {
                None
            })
            .show(|ui| {
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(egui::accesskit::Role::Menu);
                    node.set_label("Image commands");
                });
                ui.set_width(content_width);
                style_rows(ui);
                // A held Escape must not back out through multiple levels.
                let escape_repeat = ui.input_mut(|input| {
                    let mut escape_repeat = false;
                    input.events.retain(|event| {
                        let repeated = matches!(
                            event,
                            egui::Event::Key {
                                key: Key::Escape,
                                pressed: true,
                                repeat: true,
                                modifiers: Modifiers::NONE,
                                ..
                            }
                        );
                        escape_repeat |= repeated;
                        !repeated
                    });
                    escape_repeat
                });
                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        self.image_context_rows(ui, keyboard || pointer, escape_repeat)
                    })
                    .inner
            })
            .and_then(|response| response.inner);

        if !egui::Popup::is_id_open(ctx, id) && ctx.input(|input| input.key_pressed(Key::Escape)) {
            response.request_focus();
        }
        if let Some(command) = selected {
            self.nav.activate(pane);
            egui::Popup::close_id(ctx, id);
            response.request_focus();
            match command {
                Command::File(command) => self.file_command(command, Some(source)),
                Command::ColorPicker => self.toggle_color_picker(),
                Command::Rotate => self.change_orientation(orientation::Change::Rotate),
                Command::Launch(app) => self.external.launch_configured(source, app),
                Command::ChooseApp => self.external.choose_another(source),
                Command::ManageApps => {
                    self.open_settings_window(ctx, settings_window::Page::External)
                }
            }
        }
    }

    fn image_context_rows(
        &mut self,
        ui: &mut Ui,
        focus_first: bool,
        escape_repeat: bool,
    ) -> Option<Command> {
        let mut chosen = None;
        let ready = !self.folder_loading
            && !self.file_worker.busy
            && self.file_dialog.is_none()
            && !self.orientation.pending();
        let mut focus = CommandMenuFocus::new(ui);
        for (command, label, glyph) in [
            (FileCommand::CopyImage, "Copy Image", "\u{e8c8}"),
            (FileCommand::CopyFile, "Copy File", "\u{e8c8}"),
            (FileCommand::CopyPath, "Copy File Path", "\u{e71b}"),
        ] {
            let response = focus.track(menu_item(ui, ready, label, glyph));
            if focus_first && command == FileCommand::CopyImage && ready {
                response.request_focus();
            }
            if response.clicked() {
                chosen = Some(Command::File(command));
            }
        }

        let open_with = open_with(ui, focus_first, escape_repeat, |ui| {
            const CHOOSE: (&str, &str) = ("Choose another app...", "\u{e8e5}");
            const MANAGE: (&str, &str) = ("Manage external apps...", "\u{e713}");
            self.external.request_details(ui.ctx(), false);
            let apps = self
                .preferences
                .external_apps
                .apps
                .iter()
                .filter(|app| app.enabled);
            style_rows(ui);
            let frame = egui::Frame::menu(ui.style());
            let margin = frame.total_margin().sum().x;
            let label_width = ui.fonts_mut(|fonts| {
                apps.clone()
                    .map(|app| {
                        let missing = self
                            .external
                            .app_detail(&app.executable)
                            .is_some_and(|d| !d.available);
                        (
                            if missing {
                                format!("{} (Unavailable)", app.display_name)
                            } else {
                                app.display_name.clone()
                            },
                            CHOOSE.1,
                        )
                    })
                    .chain([CHOOSE, MANAGE].map(|(label, glyph)| (label.to_owned(), glyph)))
                    .map(|(label, glyph)| {
                        fonts
                            .layout_job(row_text(&label, glyph, MENU_TEXT))
                            .size()
                            .x
                    })
                    .fold(0., f32::max)
                    .ceil()
            });
            let content_width =
                (label_width + 2. * ui.spacing().button_padding.x).max(MENU_WIDTH - margin);
            let screen_width = (ui.ctx().content_rect().width() - margin - 16.).max(0.);
            ui.set_width(content_width.min(screen_width));
            let apps_ready = ready && self.settings_ready() && !self.external.pending();
            let mut focus = CommandMenuFocus::new(ui);
            let mut empty = true;
            for app in apps {
                empty = false;
                let detail = self.external.app_detail(&app.executable);
                let unavailable = detail.is_some_and(|d| !d.available);
                let name = if unavailable {
                    format!("{} (Unavailable)", app.display_name)
                } else {
                    app.display_name.clone()
                };
                let texture = detail.and_then(|d| d.icon.as_ref());
                let item = menu_item(
                    ui,
                    apps_ready && detail.is_some() && !unavailable,
                    &name,
                    if texture.is_some() { "" } else { "\u{e8e5}" },
                );
                if let Some(texture) = texture {
                    let center = egui::pos2(
                        item.rect.left() + ui.spacing().button_padding.x + 8.,
                        item.rect.center().y,
                    );
                    ui.painter().image(
                        texture.id(),
                        Rect::from_center_size(center, vec2(16., 16.)),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                }
                if focus
                    .track(item.on_hover_text(app.executable.display().to_string()))
                    .clicked()
                {
                    chosen = Some(Command::Launch(app.clone()));
                }
            }
            if empty {
                menu_item(ui, false, "No configured apps", "");
            }
            group_divider(ui);
            if focus
                .track(menu_item(ui, apps_ready, CHOOSE.0, CHOOSE.1))
                .clicked()
            {
                chosen = Some(Command::ChooseApp);
            }
            if focus
                .track(menu_item(ui, self.settings_ready(), MANAGE.0, MANAGE.1))
                .clicked()
            {
                chosen = Some(Command::ManageApps);
            }
            focus.finish(ui);
        });
        focus.track(open_with);

        group_divider(ui);
        if focus
            .track(menu_item(ui, true, "Toggle Color Picker", "\u{e7e6}"))
            .clicked()
        {
            chosen = Some(Command::ColorPicker);
        }
        if focus
            .track(menu_item(ui, self.can_orient(), "Rotate 90°", "\u{e7ad}"))
            .clicked()
        {
            chosen = Some(Command::Rotate);
        }
        group_divider(ui);
        for (command, label, glyph) in [
            (FileCommand::Rename, "Rename File...", "\u{e8ac}"),
            (FileCommand::Recycle, "Delete File", "\u{e74d}"),
        ] {
            if focus.track(menu_item(ui, ready, label, glyph)).clicked() {
                chosen = Some(Command::File(command));
            }
        }
        group_divider(ui);
        if focus
            .track(menu_item(ui, ready, "Open File Location", "\u{e8da}"))
            .clicked()
        {
            chosen = Some(Command::File(FileCommand::Reveal));
        }
        focus.finish(ui);
        chosen
    }
}
