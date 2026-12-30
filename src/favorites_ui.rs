//! Virtualized favorites picker. Filtering is incremental bounded CPU work, with no path I/O.
use crate::favorite_availability::Probe;
use crate::favorite_paths::Paths;
use eframe::egui::{self, Key, Modifiers, Ui};
use std::path::{Path, PathBuf};
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Open(PathBuf),
    ToggleFolder(PathBuf),
    Remove { path: PathBuf, folder: bool },
}
#[derive(Default)]
pub struct Menu {
    folders: Paths,
    images: Paths,
    query: String,
    applied_query: String,
    matches: Vec<usize>,
    scanned: usize,
    selected: usize,
    reveal: bool,
    was_open: bool,
    opened_frame: Option<u64>,
    order: crate::favorite_projection_ui::Owner,
    order_revision: u64,
    order_frame: Option<u64>,
    availability: crate::favorite_availability::Owner,
    removal: Option<Probe>,
    removal_frame: Option<u64>,
    removal_focus: bool,
    search_focus: bool,
}
pub fn search_id() -> egui::Id {
    egui::Id::new("focusview-favorite-search")
}
impl Menu {
    fn total(&self) -> usize {
        self.folders.len() + self.images.len()
    }
    fn path(&self, index: usize) -> Option<&Path> {
        self.folders
            .get(index)
            .or_else(|| self.images.get(index.checked_sub(self.folders.len())?))
            .map(PathBuf::as_path)
    }
    fn count(&self) -> usize {
        if self.applied_query.is_empty() {
            self.order.data().map_or(0, |data| data.rows.len())
        } else {
            self.matches.len()
        }
    }
    fn item(&self, row: usize) -> Option<focusview_collation::Item> {
        let position = if self.applied_query.is_empty() {
            row
        } else {
            *self.matches.get(row)?
        };
        self.order.data()?.rows.get(position).copied()
    }
    fn index(&self, row: usize) -> Option<usize> {
        self.item(row).map(|item| item.source)
    }
    fn close(&mut self) {
        self.folders = Paths::default();
        self.images = Paths::default();
        self.matches.clear();
        self.scanned = 0;
        self.selected = 0;
        self.opened_frame = None;
        self.order_frame = None;
        self.was_open = false;
        self.order.hide();
        self.availability.hide();
        self.removal = None;
        self.removal_frame = None;
        self.removal_focus = false;
        self.search_focus = false;
    }
    pub fn maintain(&mut self, ctx: &egui::Context, allowed: bool) {
        if !allowed || (self.was_open && !egui::Popup::is_any_open(ctx)) {
            self.close();
        }
        self.order.poll(ctx);
        self.availability.poll(ctx);
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if requested {
            self.close();
        }
        let order = self.order.guard_close(requested);
        let availability = self.availability.guard_close(requested);
        order
            .or(availability)
            .map(|_| order.unwrap_or(true) && availability.unwrap_or(true))
    }
    fn refresh(&mut self, folders: &Paths, images: &Paths) {
        let query = self.query.trim().to_lowercase();
        if !self.folders.same_snapshot(folders)
            || !self.images.same_snapshot(images)
            || query != self.applied_query
        {
            self.folders = folders.clone();
            self.images = images.clone();
            self.applied_query = query;
            self.matches.clear();
            self.scanned = 0;
            self.selected = 0;
            self.reveal = true;
        }
    }
    fn filter_batch(&mut self) {
        if self.order.data().is_none() {
            return;
        }
        if self.applied_query.is_empty() {
            self.scanned = self.total();
            return;
        }
        let mut characters = 0;
        let end = self.scanned.saturating_add(1024).min(self.total());
        while self.scanned < end && characters < 64 * 1024 {
            let source = self.order.data().unwrap().rows[self.scanned].source;
            let text = crate::browser::display_path(self.path(source).expect("bounded index"));
            characters += text.len();
            if text.to_lowercase().contains(&self.applied_query) {
                self.matches.push(self.scanned);
            }
            self.scanned += 1;
        }
    }
    pub fn button(
        &mut self,
        ui: &mut Ui,
        folders: &Paths,
        images: &Paths,
        directory: Option<&Path>,
    ) -> Option<Action> {
        let pinned = directory.is_some_and(|dir| folders.contains(dir));
        let glyph = if pinned { "\u{e735}" } else { "\u{e734}" };
        let button =
            crate::ui_chrome::action(ui, true, glyph, "Favorites", "", pinned || self.was_open);
        let popup = egui::Popup::menu(&button).show(|ui| {
            crate::ui_chrome::style_menu_popup(ui);
            if let Some(directory) = directory {
                let label = if folders.contains(directory) {
                    "Unpin this folder"
                } else {
                    "Pin this folder"
                };
                if crate::ui_accessibility::focus_visible(ui.button(label)).clicked() {
                    ui.close();
                    return Some(Action::ToggleFolder(directory.to_owned()));
                }
                ui.separator();
            }
            self.content(ui, folders, images)
        });
        let is_open = popup.is_some();
        if self.was_open && !is_open {
            self.close();
        }
        self.was_open = is_open;
        popup.and_then(|response| response.inner)
    }
    fn probe(&self, index: usize) -> Probe {
        Probe {
            path: self.path(index).expect("bounded source").to_owned(),
            folder: index < self.folders.len(),
        }
    }
    fn offer_removal(&mut self, ui: &Ui, probe: Probe) {
        self.removal = Some(probe);
        self.removal_frame = Some(ui.ctx().cumulative_frame_nr());
        self.removal_focus = true;
    }
    fn removal_content(&mut self, ui: &mut Ui) -> Option<Action> {
        let probe = self.removal.as_ref().unwrap().clone();
        ui.label(format!(
            "{} (Unavailable)",
            crate::favorite_labels::display_name(&probe.path)
        ))
        .on_hover_text(probe.path.display().to_string());
        let opening = self.removal_frame == Some(ui.ctx().cumulative_frame_nr());
        let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let remove = crate::ui_accessibility::focus_visible(ui.button("Remove from favorites"));
        if std::mem::take(&mut self.removal_focus) {
            remove.request_focus();
        }
        if !opening && ((enter && remove.has_focus()) || remove.clicked()) {
            ui.close();
            return Some(Action::Remove {
                path: probe.path,
                folder: probe.folder,
            });
        }
        let back = crate::ui_accessibility::focus_visible(ui.button("Back to favorites"));
        if back.clicked() || (enter && back.has_focus() && !opening) {
            self.removal = None;
            self.search_focus = true;
        }
        None
    }
    fn content(&mut self, ui: &mut Ui, folders: &Paths, images: &Paths) -> Option<Action> {
        ui.set_width((ui.ctx().content_rect().width() - 32.).clamp(180., 420.));
        let new_open = !self.was_open;
        if new_open {
            self.query.clear();
            self.opened_frame = Some(ui.ctx().cumulative_frame_nr());
        }
        // Popup sizing can replay this UI within the same frame. The key which
        // opens the menu must never also activate a result in any of its passes.
        let opening_frame = self.opened_frame == Some(ui.ctx().cumulative_frame_nr());
        self.refresh(folders, images);
        self.order.sync(
            ui.ctx(),
            crate::favorite_projection_runtime::Capture {
                folders: self.folders.clone(),
                images: self.images.clone(),
            },
        );
        if self.order_revision != self.order.revision() {
            self.order_revision = self.order.revision();
            self.order_frame = Some(ui.ctx().cumulative_frame_nr());
            self.matches.clear();
            self.scanned = 0;
            self.selected = 0;
            self.reveal = true;
            self.removal = None;
            self.availability.hide();
        }
        self.availability.poll(ui.ctx());
        if self.removal.is_some() {
            return self.removal_content(ui);
        }
        let order_frame = self.order_frame == Some(ui.ctx().cumulative_frame_nr());
        // Consume collection navigation before TextEdit/default focus navigation.
        let search_focused = ui.memory(|m| m.has_focus(search_id()));
        let movement = ui.input_mut(|i| {
            [
                Key::ArrowDown,
                Key::ArrowUp,
                Key::PageDown,
                Key::PageUp,
                Key::Home,
                Key::End,
            ]
            .into_iter()
            .find(|key| {
                !(search_focused && matches!(key, Key::Home | Key::End))
                    && i.consume_key(Modifiers::NONE, *key)
            })
        });
        let movement =
            movement.filter(|_| !opening_frame && !order_frame && self.order.data().is_some());
        let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let activate = enter && !opening_frame && !order_frame && self.order.data().is_some();
        let label = ui.label("FIND FAVORITES");
        crate::browser_ui::accept_accessible_value(ui.ctx(), search_id(), &mut self.query, 4096);
        crate::ui_fonts::request(ui.ctx(), &self.query);
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(search_id())
                    .char_limit(4096)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
        if new_open || std::mem::take(&mut self.search_focus) {
            search.request_focus();
        }
        ui.ctx().accesskit_node_builder(search_id(), |node| {
            node.set_label("Find favorites");
            node.set_value(self.query.clone());
            node.add_action(egui::accesskit::Action::SetValue);
        });
        self.refresh(folders, images);
        if self.order.data().is_none() {
            if let Some(error) = self.order.error() {
                crate::ui_accessibility::announce(
                    ui.label("Favorites could not be ordered. Close and reopen to retry."),
                )
                .on_hover_text(error);
            } else {
                ui.spinner();
                crate::ui_accessibility::announce(ui.label("Sorting favorites…"));
            }
            return None;
        }
        self.filter_batch();
        if self.scanned < self.total() {
            ui.ctx().request_repaint();
        }
        let count = self.count();
        let moving = movement.is_some() && count > 0;
        if let Some(key) = movement
            && count > 0
        {
            self.selected = match key {
                Key::ArrowDown => self.selected.saturating_add(1),
                Key::ArrowUp => self.selected.saturating_sub(1),
                Key::PageDown => self.selected.saturating_add(8),
                Key::PageUp => self.selected.saturating_sub(8),
                Key::Home => 0,
                Key::End => count - 1,
                _ => self.selected,
            }
            .min(count - 1);
            self.reveal = true;
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        if activate && let Some(index) = self.index(self.selected) {
            let probe = self.probe(index);
            match self.availability.available(&probe.path, probe.folder) {
                Some(true) => {
                    ui.close();
                    return Some(Action::Open(probe.path));
                }
                Some(false) => {
                    self.offer_removal(ui, probe);
                    return None;
                }
                None => {}
            }
        }
        if self.scanned < self.total() {
            ui.small(format!(
                "{count} matches · searching {} / {}",
                self.scanned,
                self.total()
            ));
        } else {
            crate::ui_accessibility::announce(ui.small(format!("{count} favorites")));
        }
        if count == 0 {
            ui.label(if self.scanned < self.total() {
                "Searching favorites…"
            } else if self.total() == 0 {
                "No favorites yet"
            } else {
                "No matching favorites"
            });
            return None;
        }
        ui.small("↑/↓ · Page Up/Down · Home/End on results · Enter opens");
        if self.availability.failed() {
            crate::ui_accessibility::announce(
                ui.small("Availability check failed. Close and reopen to retry."),
            );
        }
        // A popup's available height comes from its previous shrink-wrapped
        // size. Using it here traps the result viewport at its initial one-row
        // size. Reserve a bounded fraction of the actual window instead.
        let height = (ui.ctx().content_rect().height() * 0.45)
            .clamp(36., 240.)
            .min(count as f32 * (36. + ui.spacing().item_spacing.y));
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("favorite-rows")
            .min_scrolled_height(height)
            .max_height(height)
            .auto_shrink([false, false])
            .animated(false);
        if self.reveal {
            scroll = scroll.vertical_scroll_offset(crate::browser::centered_offset(
                self.selected,
                height,
                36. + ui.spacing().item_spacing.y,
                count,
            ));
            self.reveal = false;
        }
        let mut chosen = None;
        let mut visible = Vec::new();
        if let Some(index) = self.index(self.selected) {
            visible.push(self.probe(index));
        }
        let mut remove = None;
        scroll.show_rows(ui, 36., count, |ui, rows| {
            for row in rows {
                let index = self.index(row).expect("bounded result");
                let path = self.path(index).expect("bounded source");
                let probe = self.probe(index);
                if !visible.contains(&probe) {
                    visible.push(probe.clone());
                }
                let available = self.availability.available(path, probe.folder);
                let kind = if index < self.folders.len() {
                    "FOLDER"
                } else {
                    "IMAGE"
                };
                let name = crate::favorite_labels::display_name(path);
                let label = if self.item(row).is_some_and(|item| item.duplicate) {
                    let parent = crate::favorite_labels::parent_label(path);
                    format!("{name} — {parent}")
                } else {
                    name.to_owned()
                };
                let state = match available {
                    Some(true) => "",
                    Some(false) => " (Unavailable)",
                    None => " (Checking…)",
                };
                let text = format!("{kind} / {label}{state}");
                crate::ui_fonts::request(ui.ctx(), &text);
                let full_path = crate::browser::display_path(path);
                let response = ui
                    .push_id(("favorite", index), |ui| {
                        ui.add_sized(
                            [ui.available_width(), 36.],
                            egui::Button::new(&text)
                                .selected(self.selected == row)
                                .wrap_mode(egui::TextWrapMode::Truncate),
                        )
                    })
                    .inner;
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_label(format!("{text} · {full_path}"));
                });
                if moving && row == self.selected {
                    response.request_focus();
                }
                if response.clicked() {
                    match available {
                        Some(true) => {
                            chosen = Some(Action::Open(path.to_path_buf()));
                            ui.close();
                        }
                        Some(false) => remove = Some(probe),
                        None => {}
                    }
                } else if response.gained_focus() {
                    self.selected = row;
                    crate::ui_accessibility::focus_visible(response.clone());
                }
                response.on_hover_text(full_path);
            }
        });
        self.availability.sync(ui.ctx(), visible);
        if let Some(probe) = remove {
            self.offer_removal(ui, probe);
        }
        chosen
    }
}
#[cfg(test)]
#[path = "favorites_ui_tests.rs"]
mod tests;
