//! Bounded keyboard-accessible meaning results; returns intents, never opens files.
use eframe::egui::{self, Ui};
use focusview_semantic::index::Hit;
use std::{ops::Range, path::PathBuf};
pub(super) type Drawn = (
    Option<PathBuf>,
    egui::scroll_area::ScrollAreaOutput<Range<usize>>,
);
#[derive(Default)]
pub(super) struct State {
    selected: Option<usize>,
    focus: Option<egui::Id>,
    scroll_to: Option<usize>,
    request_focus: bool,
    #[cfg(test)]
    pub rows: std::collections::HashMap<usize, egui::Rect>,
}
impl State {
    pub fn show(&mut self, ui: &mut Ui, hits: &[Hit]) -> Drawn {
        let mut intent = None;
        if self
            .focus
            .is_some_and(|id| ui.memory(|m| m.focused()) == Some(id))
            && let Some(index) = self.selected.filter(|i| *i < hits.len())
        {
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                intent = Some(PathBuf::from(&hits[index].path));
            }
            let next = ui.input(|i| {
                use egui::Key;
                if i.key_pressed(Key::ArrowDown) {
                    Some(index.saturating_add(1))
                } else if i.key_pressed(Key::ArrowUp) {
                    Some(index.saturating_sub(1))
                } else if i.key_pressed(Key::Home) {
                    Some(0)
                } else if i.key_pressed(Key::End) {
                    Some(hits.len() - 1)
                } else if i.key_pressed(Key::PageDown) {
                    Some(index.saturating_add(10))
                } else if i.key_pressed(Key::PageUp) {
                    Some(index.saturating_sub(10))
                } else {
                    None
                }
            });
            if let Some(next) = next {
                ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                let next = next.min(hits.len() - 1);
                self.selected = Some(next);
                self.scroll_to = Some(next);
                self.request_focus = true;
            }
        }
        let height = ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2. * ui.spacing().button_padding.y,
        );
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("meaning-result-rows")
            .max_height(260.);
        if let Some(index) = self.scroll_to.take() {
            scroll = scroll
                .vertical_scroll_offset(index as f32 * (height + ui.spacing().item_spacing.y));
        }
        let moving = self.request_focus;
        #[cfg(test)]
        self.rows.clear();
        let shown = scroll.show_rows(ui, height, hits.len(), |ui, range| {
            for index in range.clone() {
                let hit = &hits[index];
                let selected = self.selected == Some(index);
                ui.push_id(&hit.path, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("OPEN").clicked() {
                            intent = Some(PathBuf::from(&hit.path));
                        }
                        let label = format!(
                            "{:.3} · {}",
                            hit.score,
                            PathBuf::from(&hit.path)
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                        );
                        let row = ui
                            .add_sized(
                                [ui.available_width(), height],
                                egui::Button::selectable(selected, label).truncate(),
                            )
                            .on_hover_text(&hit.path);
                        #[cfg(test)]
                        self.rows.insert(index, row.rect);
                        if row.clicked() {
                            row.request_focus();
                        }
                        if self.request_focus && selected {
                            row.request_focus();
                            self.focus = Some(row.id);
                            self.request_focus = false;
                        }
                        if row.clicked() || row.has_focus() {
                            self.focus = Some(row.id);
                            ui.memory_mut(|m| {
                                m.set_focus_lock_filter(
                                    row.id,
                                    egui::EventFilter {
                                        vertical_arrows: true,
                                        ..Default::default()
                                    },
                                )
                            });
                            if !selected && (!moving || row.clicked()) {
                                self.selected = Some(index);
                            }
                        }
                        if row.double_clicked() {
                            intent = Some(PathBuf::from(&hit.path));
                        }
                    });
                });
            }
            range
        });
        (intent, shown)
    }
}
