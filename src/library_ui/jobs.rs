//! General actions consume the same immutable query-ordered selection as slides.
use super::*;
use crate::library_jobs::Kind;
use crate::ui_accessibility::{focus_visible, modal_focus_wrap};

pub(super) const ACTION_ROW_HEIGHT: f32 = 28.;

fn footer_button(label: &str, width: f32) -> egui::Button<'_> {
    egui::Button::new(label).min_size(egui::vec2(width, ACTION_ROW_HEIGHT))
}

pub(super) struct AlbumDraft {
    paths: Vec<PathBuf>,
    name: String,
    focus: bool,
}

impl LibraryPanel {
    pub fn set_file_job_active(&mut self, active: bool) {
        self.file_job_active = active;
    }
    pub fn file_job_status(&mut self, message: &str) {
        self.status = message.to_owned();
    }
    pub(super) fn file_job_controls(&mut self, ui: &mut Ui, inline_status: bool) -> Option<Intent> {
        let mut intent = None;
        let selection_ready = self.query_at.is_none() && self.slide_selection.len() > 0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = ACTION_ROW_HEIGHT;
            if focus_visible(ui.button("Import…"))
                .on_hover_text("Import media folder")
                .clicked()
            {
                intent = Some(Intent::Import);
            }
            if focus_visible(ui.button("Find duplicates"))
                .on_hover_text("Compare same-size local files by SHA-256")
                .clicked()
            {
                self.find_duplicates();
            }
            let rate = ui.menu_button("Rate", |ui| {
                for rating in 0..=5 {
                    let label = match rating {
                        0 => "Unrated".into(),
                        1 => "1 star".into(),
                        _ => format!("{rating} stars"),
                    };
                    if focus_visible(ui.button(label)).clicked() {
                        if selection_ready {
                            self.send(Command::SetSelectedRatings(
                                self.slide_selection.snapshot(),
                                rating,
                            ));
                        } else {
                            self.status = "Select media to rate first.".into();
                        }
                        ui.close();
                    }
                }
            });
            focus_visible(rate.response);
            if focus_visible(ui.button("Album…")).clicked() {
                if selection_ready {
                    self.album_draft = Some(AlbumDraft {
                        paths: self.slide_selection.snapshot(),
                        name: String::new(),
                        focus: true,
                    });
                } else {
                    self.status = "Select media for the album first.".into();
                }
            }
        });
        let show_selection = |ui: &mut Ui| {
            ui.spacing_mut().interact_size.y = ACTION_ROW_HEIGHT;
            let selected = self.slide_selection.first();
            if focus_visible(ui.add_enabled(selection_ready, footer_button("Open", 54.))).clicked()
                && let Some(path) = selected
            {
                intent = Some(Intent::Open(path.to_owned()));
            }
            ui.add_enabled_ui(selection_ready, |ui| {
                intent = self.batch_copy_menu(ui).or(intent.take());
                intent = self.selection_menu(ui).or(intent.take());
            });
            if let Some(view) = &self.view
                && view.offset == 0
                && view.entries.len() == view.matches
            {
                let text = if view.matches == 1 {
                    "1 result".to_owned()
                } else {
                    format!("{} results", view.matches)
                };
                ui.add_space(6.);
                ui.label(
                    egui::RichText::new(text)
                        .size(10.)
                        .color(egui::Color32::from_gray(142)),
                );
            }
        };
        if inline_status {
            ui.horizontal(show_selection);
        } else {
            ui.horizontal_wrapped(show_selection);
        }
        intent
    }

    fn batch_copy_menu(&mut self, ui: &mut Ui) -> Option<Intent> {
        let mut intent = None;
        let (trigger, _) =
            egui::containers::menu::MenuButton::from_button(footer_button("Batch copies…", 98.))
                .ui(ui, |ui| {
                    for (kind, label) in [
                        (Kind::Rotate, "Rotate 90° copies"),
                        (Kind::Resize1920, "Resize copies to 1920 px"),
                    ] {
                        if focus_visible(ui.button(label)).clicked() {
                            intent = self.selected_file_intent(kind);
                            ui.close();
                        }
                    }
                    let convert = ui.menu_button("Convert copies", |ui| {
                        for format in crate::edit_worker::ExportFormat::ALL {
                            if focus_visible(ui.button(format.label())).clicked() {
                                intent = self.selected_file_intent(Kind::Convert(format));
                                ui.close();
                            }
                        }
                    });
                    focus_visible(convert.response);
                });
        focus_visible(trigger);
        intent
    }

    fn selection_menu(&mut self, ui: &mut Ui) -> Option<Intent> {
        const MENU_CONTENT_WIDTH: f32 = 164.;
        let mut intent = None;
        let trigger = ui.add(footer_button("Selected…", 77.));
        let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
        let frame = egui::Frame::popup(ui.style())
            .fill(egui::Color32::BLACK)
            .stroke(egui::Stroke::new(1., egui::Color32::from_gray(34)))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(6, 5));
        let menu = egui::Popup::menu(&trigger)
            .info(egui::UiStackInfo::new(egui::UiKind::Menu))
            .align(egui::RectAlign::TOP)
            .gap(-6.)
            .width(MENU_CONTENT_WIDTH)
            .frame(frame)
            .show(|ui| {
                ui.set_min_width(MENU_CONTENT_WIDTH);
                ui.spacing_mut().interact_size.y = 24.;
                ui.spacing_mut().item_spacing.y = 3.;
                egui::ScrollArea::vertical()
                    .id_salt("library-selected-actions-scroll")
                    .auto_shrink([false, true])
                    .max_height((ui.ctx().content_rect().height() - 64.).max(100.))
                    .animated(false)
                    .show(ui, |ui| {
                        for (kind, label) in [
                            (Kind::Copy, "Copy to folder…"),
                            (Kind::Move, "Move to folder…"),
                        ] {
                            if focus_visible(ui.button(label)).clicked() {
                                intent = self.selected_file_intent(kind);
                                ui.close();
                            }
                        }
                        let mut slide_label = egui::text::LayoutJob::default();
                        slide_label.append(
                            "\u{e768}",
                            0.,
                            egui::TextFormat::simple(
                                crate::ui_chrome::font(12.),
                                egui::Color32::PLACEHOLDER,
                            ),
                        );
                        slide_label.append(
                            "Slideshow selected",
                            7.,
                            egui::TextFormat::simple(
                                egui::TextStyle::Button.resolve(ui.style()),
                                egui::Color32::PLACEHOLDER,
                            ),
                        );
                        let slides = focus_visible(ui.add_enabled(
                            self.slide_selection.len() >= 2,
                            egui::Button::new(slide_label),
                        ));
                        ui.ctx().accesskit_node_builder(slides.id, |node| {
                            node.set_label("Slideshow selected");
                        });
                        if slides.clicked() {
                            intent = Some(Intent::Slideshow(self.slide_selection.snapshot()));
                            ui.close();
                        }
                        ui.separator();
                        if focus_visible(ui.button("Move to Recycle Bin…")).clicked() {
                            intent = self.selected_file_intent(Kind::Recycle);
                            ui.close();
                        }
                    });
            });
        if escape && menu.is_some_and(|menu| menu.response.should_close()) {
            trigger.request_focus();
        }
        if trigger.has_focus() {
            ui.painter().rect_stroke(
                trigger.rect.shrink(1.),
                3.,
                egui::Stroke::new(1., egui::Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
        ui.ctx().accesskit_node_builder(trigger.id, |node| {
            node.set_label(format!("SELECTED ACTIONS ({})", self.slide_selection.len()));
        });
        focus_visible(trigger);
        intent
    }

    pub(super) fn show_album_draft(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.album_draft else {
            return;
        };
        let id = egui::Id::new("library-selected-album");
        let name = egui::Id::new("library-selected-album-name");
        let modal = crate::ui_accessibility::dialog_shell(ctx, id).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 72.).clamp(140., 270.));
            ctx.accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(egui::accesskit::Role::Dialog);
                node.set_label("Create album");
                node.set_modal();
            });
            ui.label(
                egui::RichText::new("CREATE ALBUM")
                    .size(11.)
                    .extra_letter_spacing(1.5)
                    .strong(),
            );
            ui.add_space(8.);
            crate::browser_ui::accept_accessible_value(ctx, name, &mut draft.name, 80);
            crate::ui_fonts::request(ctx, &draft.name);
            let entry = focus_visible(
                ui.add_sized(
                    [ui.available_width(), 32.],
                    egui::TextEdit::singleline(&mut draft.name)
                        .id(name)
                        .hint_text("Album name")
                        .background_color(egui::Color32::from_gray(32))
                        .char_limit(80),
                ),
            );
            ctx.accesskit_node_builder(name, |node| {
                node.set_label("Album name");
                node.set_value(draft.name.clone());
                node.add_action(egui::accesskit::Action::SetValue);
            });
            if draft.focus && entry.enabled() {
                entry.request_focus();
                draft.focus = false;
            }
            let gap = (ctx.content_rect().height() / 30.).clamp(4., 18.);
            ui.add_space(gap);
            ui.separator();
            ui.add_space(gap);
            let width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
            ui.horizontal(|ui| {
                let create = focus_visible(
                    ui.add_sized(
                        [width, 32.],
                        egui::Button::new(
                            egui::RichText::new("Create").color(egui::Color32::BLACK),
                        )
                        .fill(crate::ui_chrome::ACCENT),
                    ),
                );
                let cancel = focus_visible(ui.add_sized([width, 32.], egui::Button::new("Cancel")));
                modal_focus_wrap(ctx, entry.id, cancel.id, ui.layer_id());
                let enter = entry.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                (create.clicked() || enter, cancel.clicked())
            })
            .inner
        });
        let (create, cancel) = modal.inner;
        if cancel || modal.should_close() {
            self.album_draft = None;
        } else if create {
            let draft = self.album_draft.take().expect("active album draft");
            if !draft.name.trim().is_empty() {
                self.send(Command::CreateSelectedAlbum(draft.name, draft.paths));
            }
        }
    }

    pub(super) fn selected_file_intent(&mut self, kind: Kind) -> Option<Intent> {
        match self.slide_selection.file_snapshot() {
            Ok(paths) => Some(Intent::Files(paths, kind)),
            Err(error) => {
                self.status = error;
                None
            }
        }
    }
}
