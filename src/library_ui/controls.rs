//! Library controls only; commands remain owned by the existing catalog service.
use super::*;

const SEARCH_ID: &str = "library-search";

impl LibraryPanel {
    pub fn sync_favorites(&mut self, favorites: &crate::favorite_paths::Paths) {
        if !self.visible || !self.enabled || self.query.view_mode != ViewMode::Favorites {
            self.favorite_snapshot = None;
            self.query.favorite_keys = None;
            return;
        }
        if self
            .favorite_snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.matches(favorites))
        {
            return;
        }
        self.query.favorite_keys = Some(std::sync::Arc::new(
            favorites.iter().map(|path| path_key(path)).collect(),
        ));
        self.favorite_snapshot = Some(favorites.snapshot());
        self.queue_filter();
    }
    pub fn focus_search(&self, ctx: &egui::Context) {
        if self.enabled && !self.stopping {
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(SEARCH_ID)));
        }
    }
    pub(super) fn search_control(&mut self, ui: &mut Ui) {
        let id = egui::Id::new(SEARCH_ID);
        let before = self.query.text.clone();
        if ui.is_enabled() {
            crate::browser_ui::accept_accessible_value(ui.ctx(), id, &mut self.query.text, 256);
        }
        let response = ui.add_sized(
            [ui.available_width(), 34.],
            egui::TextEdit::singleline(&mut self.query.text)
                .font(egui::FontId::proportional(13.))
                .margin(egui::vec2(10., 4.))
                .char_limit(256)
                .id(id)
                .hint_text("Search filename, folder, format, or metadata")
                .background_color(egui::Color32::from_gray(32))
                .desired_width(f32::INFINITY),
        );
        if response.enabled() {
            let color = if response.has_focus() {
                crate::ui_chrome::ACCENT
            } else {
                egui::Color32::from_gray(99)
            };
            let rect = response.rect.shrink2(egui::vec2(0., 1.));
            ui.painter()
                .hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1., color));
        }
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_label("Search");
            node.set_description("Search filename, folder, format, or metadata");
            node.set_value(self.query.text.clone());
            if ui.is_enabled() {
                node.add_action(egui::accesskit::Action::SetValue);
            }
        });
        if before != self.query.text {
            self.queue_filter();
        }
    }

    pub(super) fn queue_filter(&mut self) {
        self.slide_selection.clear();
        self.query.offset = 0;
        self.query_at = Some(Instant::now() + Duration::from_millis(250));
    }

    pub(super) fn item_controls(&mut self, ui: &mut Ui, path: PathBuf) {
        ui.separator();
        ui.label(path.to_string_lossy());
        let audio = crate::m5_formats::audio(&path);
        if !audio {
            self.place_detail(ui, &path);
        }
        if ui
            .add_enabled(!audio, egui::Button::new("READ SELECTED PHOTO METADATA"))
            .clicked()
        {
            self.send(Command::EnrichMetadata(vec![path.clone()]));
        }
        if !audio
            && let Some(entry) = self.view.as_ref().and_then(|v| {
                v.entries
                    .iter()
                    .find(|e| path_key(&e.path) == path_key(&path))
            })
        {
            let m = &entry.metadata;
            ui.label(format!("Photo metadata: {:?}", m.state));
            if let (Some(w), Some(h)) = (m.width, m.height) {
                ui.label(format!(
                    "Dimensions: {w} × {h} · EXIF orientation: {}",
                    m.orientation.map_or("unknown".into(), |v| v.to_string())
                ));
            }
            if !m.make.is_empty() || !m.model.is_empty() {
                ui.label(format!("Camera: {} {}", m.make, m.model));
            }
            if !m.lens.is_empty() {
                ui.label(format!("Lens: {}", m.lens));
            }
            if !m.description.is_empty() {
                ui.label(&m.description);
            }
            if let Some(date) = &m.captured {
                ui.label(format!(
                    "Taken: {} · {}",
                    date.local,
                    date.offset_minutes
                        .map_or("timezone unknown".into(), |v| format!(
                            "UTC{}{:02}:{:02}",
                            if v < 0 { "-" } else { "+" },
                            v.abs() / 60,
                            v.abs() % 60
                        ))
                ));
            }
            ui.small(&m.note);
        }
        if audio {
            ui.small("Audio track metadata and artwork are shown when you open the file.");
        }
        control_group(ui, |ui| {
            ui.label("Rating");
            for rating in 0..=5 {
                if ui.button(format!("{rating}★")).clicked() {
                    self.send(Command::SetRating(path.clone(), rating));
                }
            }
        });
        control_group(ui, |ui| {
            let label = ui.label("Tags");
            ui.add(
                egui::TextEdit::singleline(&mut self.tags)
                    .char_limit(2048)
                    .id(egui::Id::new("library-tags"))
                    .hint_text("Comma-separated tags")
                    .desired_width(ui.available_width().clamp(80., 280.)),
            )
            .labelled_by(label.id);
            if ui.button("SAVE TAGS").clicked() {
                self.send(Command::SetTags(
                    path.clone(),
                    self.tags.split(',').map(str::to_owned).collect(),
                ));
            }
        });
        control_group(ui, |ui| {
            egui::ComboBox::from_id_salt("library-target-album")
                .width(ui.available_width().min(180.))
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(
                    self.view
                        .as_ref()
                        .and_then(|v| v.albums.iter().find(|a| Some(a.0) == self.target_album))
                        .map_or("Choose album", |a| a.1.as_str()),
                )
                .show_ui(ui, |ui| {
                    if let Some(view) = &self.view {
                        for (id, name, _) in &view.albums {
                            ui.selectable_value(&mut self.target_album, Some(*id), name);
                        }
                    }
                });
            if let Some(id) = self.target_album {
                if ui.button("ADD TO ALBUM").clicked() {
                    self.send(Command::AddToAlbum(id, path.clone()));
                }
                if ui.button("REMOVE FROM ALBUM").clicked() {
                    self.send(Command::RemoveFromAlbum(id, path));
                }
            }
        });
    }
    pub(super) fn catalog_controls(&mut self, ui: &mut Ui) -> Option<Intent> {
        let mut changed = false;
        let mut intent = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            ui.spacing_mut().interact_size.y = 32.;
            changed |= self.view_mode_control(ui);
            let media = match self.query.media {
                MediaFilter::All => "All media",
                MediaFilter::Photos => "Photos",
                MediaFilter::Videos => "Videos",
                MediaFilter::Audio => "Audio",
            };
            let kind = egui::ComboBox::from_id_salt("library-kind")
                .width(120.)
                .selected_text(media)
                .icon(catalog_chevron)
                .show_ui(ui, |ui| {
                    for (value, label) in [
                        (MediaFilter::All, "All media"),
                        (MediaFilter::Photos, "Photos"),
                        (MediaFilter::Videos, "Videos"),
                        (MediaFilter::Audio, "Audio"),
                    ] {
                        changed |= ui
                            .selectable_value(&mut self.query.media, value, label)
                            .changed();
                    }
                });
            kind.response
                .ctx
                .accesskit_node_builder(kind.response.id, |node| node.set_label("Media type"));
            crate::ui_accessibility::focus_visible(kind.response);
            let direction = if self.query.descending { "↓" } else { "↑" };
            let sort = ui.menu_button(
                format!("{} {direction}", sort_label(self.query.sort)),
                |ui| {
                    ui.menu_button("Sort by", |ui| {
                        for (field, label) in [
                            (SortField::Captured, "Date taken"),
                            (SortField::Created, "Date created"),
                            (SortField::Modified, "Date modified"),
                            (SortField::Name, "Name"),
                            (SortField::Size, "File size"),
                        ] {
                            if ui
                                .selectable_value(&mut self.query.sort, field, label)
                                .changed()
                            {
                                changed = true;
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    for (descending, label) in [(false, "Ascending"), (true, "Descending")] {
                        if ui
                            .selectable_value(&mut self.query.descending, descending, label)
                            .changed()
                        {
                            changed = true;
                            ui.close();
                        }
                    }
                },
            );
            crate::ui_accessibility::focus_visible(sort.response);
            let filters = ui.menu_button("Filters…", |ui| {
                let width = (ui.ctx().content_rect().width() - 32.).clamp(140., 380.);
                ui.set_width(width);
                egui::ScrollArea::vertical()
                    .id_salt("library-filter-options")
                    .max_height((ui.ctx().content_rect().height() - 64.).max(72.))
                    .show(ui, |ui| {
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.query.minimum_rating)
                                    .range(0..=5)
                                    .prefix("Min ★ "),
                            )
                            .changed();
                        changed |= self.organize_controls(ui);
                    });
            });
            crate::ui_accessibility::focus_visible(filters.response);
            if self.query.view_mode == ViewMode::Albums {
                changed |= self.album_filter(ui);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.;
            let width = (ui.available_width() - 196.).max(110.);
            changed |= self.root_filter_with_width(ui, width);
            let add = ui.menu_button("Add", |ui| {
                if crate::ui_accessibility::focus_visible(ui.button("Choose folder…")).clicked() {
                    ui.close();
                    if let Some(path) = crate::viewer::native_file_dialog()
                        .set_title("Add a local-library folder")
                        .pick_folder()
                    {
                        self.folder = path.to_string_lossy().into_owned();
                        self.send(Command::RebuildRoot(path));
                    }
                }
                if crate::ui_accessibility::focus_visible(ui.button("Synced photo folders…"))
                    .clicked()
                {
                    intent = Some(Intent::DiscoverSynced);
                    ui.close();
                }
            });
            crate::ui_accessibility::focus_visible(add.response);
            let root = self.selected_root().cloned();
            if crate::ui_accessibility::focus_visible(
                ui.add_enabled(root.is_some(), egui::Button::new("Rebuild")),
            )
            .clicked()
                && let Some(root) = root.as_ref()
            {
                self.send(Command::RebuildRoot(root.clone()));
            }
            if crate::ui_accessibility::focus_visible(
                ui.add_enabled(root.is_some(), egui::Button::new("Remove")),
            )
            .on_hover_text("Remove catalog references only. Source files stay in place.")
            .clicked()
                && let Some(root) = root
            {
                self.query.root = None;
                self.send(Command::RemoveRoot(root));
                changed = true;
            }
        });
        if changed && self.places_prompt.is_none() {
            self.queue_filter();
        }
        intent
    }

    fn view_mode_control(&mut self, ui: &mut Ui) -> bool {
        let before = self.query.view_mode;
        let combo = egui::ComboBox::from_id_salt("library-view-mode")
            .width(115.)
            .height(215.)
            .selected_text(view_label(before))
            .icon(catalog_chevron)
            .show_ui(ui, |ui| {
                ui.spacing_mut().interact_size.y = 24.;
                ui.spacing_mut().item_spacing.y = 3.;
                for mode in [
                    ViewMode::Timeline,
                    ViewMode::Folders,
                    ViewMode::Favorites,
                    ViewMode::Albums,
                    ViewMode::Duplicates,
                    ViewMode::Places,
                ] {
                    ui.selectable_value(&mut self.query.view_mode, mode, view_label(mode));
                }
            });
        ui.ctx().accesskit_node_builder(combo.response.id, |node| {
            node.set_label("Library view");
        });
        crate::ui_accessibility::focus_visible(combo.response);
        if before == self.query.view_mode {
            return false;
        }
        self.query.duplicates_only = false;
        self.query.places_only = false;
        if self.query.view_mode == ViewMode::Places
            && self.view.as_ref().is_none_or(|view| view.places.is_none())
        {
            self.places_prompt = Some(true);
            self.query_at = None;
            self.query.offset = 0;
            self.slide_selection.clear();
        }
        if self.query.view_mode != ViewMode::Albums {
            self.query.album = None;
        } else if self.query.album.is_none() {
            self.query.album = self
                .view
                .as_ref()
                .and_then(|view| view.albums.first().map(|album| album.0));
        }
        true
    }

    fn album_filter(&mut self, ui: &mut Ui) -> bool {
        let before = self.query.album;
        let selected = self
            .view
            .as_ref()
            .and_then(|view| view.albums.iter().find(|a| Some(a.0) == before))
            .map_or("Choose album", |a| a.1.as_str());
        let width = ui.available_size_before_wrap().x.max(86.);
        ui.allocate_ui(egui::vec2(width, 28.), |ui| {
            ui.set_width(width);
            let response = egui::ComboBox::from_id_salt("library-album-filter")
                .width(width)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    if let Some(view) = &self.view {
                        for (id, name, count) in &view.albums {
                            ui.selectable_value(
                                &mut self.query.album,
                                Some(*id),
                                format!("{name} ({count})"),
                            );
                        }
                    }
                })
                .response;
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_label("Album filter");
                node.set_value(selected);
            });
            crate::ui_accessibility::focus_visible(response).on_hover_text(selected);
        });
        self.query.album != before
    }

    pub(super) fn advanced_controls(&mut self, ui: &mut Ui) {
        control_group(ui, |ui| {
            let folder_id = egui::Id::new("library-folder");
            if ui.is_enabled() {
                crate::browser_ui::accept_accessible_value(
                    ui.ctx(),
                    folder_id,
                    &mut self.folder,
                    32767,
                );
            }
            let folder_label = ui.label("Folder");
            ui.add(
                egui::TextEdit::singleline(&mut self.folder)
                    .char_limit(32767)
                    .id(folder_id)
                    .hint_text("Absolute folder path")
                    .desired_width(ui.available_width().clamp(80., 280.)),
            )
            .labelled_by(folder_label.id);
            ui.ctx().accesskit_node_builder(folder_id, |node| {
                node.set_value(self.folder.clone());
                node.add_action(egui::accesskit::Action::SetValue);
            });
            if ui.button("CHOOSE FOLDER").clicked()
                && let Some(path) = crate::viewer::native_file_dialog()
                    .set_title("Add a local-library folder")
                    .pick_folder()
            {
                self.folder = path.to_string_lossy().into_owned();
            }
            if ui.button("ADD / REFRESH FOLDER").clicked() {
                self.send(Command::RebuildRoot(PathBuf::from(self.folder.trim())));
            }
        });
        let mut changed = false;
        control_group(ui, |ui| {
            if let Some(id) = self.query.album
                && ui.button("REMOVE ALBUM").clicked()
            {
                self.query.album = None;
                self.send(Command::RemoveAlbum(id));
                changed = true;
            }
            let album_label = ui.label("New album");
            ui.add(
                egui::TextEdit::singleline(&mut self.album_name)
                    .char_limit(128)
                    .id(egui::Id::new("library-album-name"))
                    .hint_text("New album name")
                    .desired_width(ui.available_width().clamp(80., 150.)),
            )
            .labelled_by(album_label.id);
            if ui.button("CREATE ALBUM").clicked() {
                self.send(Command::CreateAlbum(self.album_name.clone()));
            }
        });
        if changed {
            self.queue_filter();
        }
        let paths: Vec<_> = self
            .view
            .as_ref()
            .map(|v| v.entries.iter().take(128).map(|e| e.path.clone()).collect())
            .unwrap_or_default();
        if ui
            .add_enabled(
                !paths.is_empty(),
                egui::Button::new(format!("READ PHOTO METADATA ({} SHOWN)", paths.len())),
            )
            .clicked()
        {
            self.send(Command::EnrichMetadata(paths));
        }
        ui.small("Windows title/keywords and photo details; up to 128 shown items per batch. Files unchanged. GPS is read separately in Places.");
        self.places_controls(ui);
    }

    #[cfg(test)]
    pub(super) fn root_filter(&mut self, ui: &mut Ui) -> bool {
        self.root_filter_with_width(ui, ui.available_width().min(280.))
    }

    fn root_filter_with_width(&mut self, ui: &mut Ui, width: f32) -> bool {
        let mut changed = false;
        let selected = self.selected_root().map_or("All folders".into(), |path| {
            crate::browser::display_path(path)
        });
        let response = ui
            .allocate_ui(egui::vec2(width, 28.), |ui| {
                ui.set_width(width);
                egui::ComboBox::from_id_salt("library-root-filter")
                    .selected_text(&selected)
                    .width(width)
                    .icon(catalog_chevron)
                    .wrap_mode(egui::TextWrapMode::Truncate)
                    .show_ui(ui, |ui| {
                        // ComboBox deliberately defaults its choices to Extend, even
                        // when its selected value is truncated. Keep the entire path
                        // readable inside this popup instead of growing beyond its owner.
                        ui.set_max_width(ui.available_width());
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        changed |= ui
                            .selectable_value(&mut self.query.root, None, "All folders")
                            .changed();
                        if let Some(view) = &self.view {
                            for root in &view.roots {
                                let label = crate::browser::display_path(root);
                                changed |=
                                    crate::ui_accessibility::focus_visible(ui.selectable_value(
                                        &mut self.query.root,
                                        Some(root.clone()),
                                        &label,
                                    ))
                                    .on_hover_text(label)
                                    .changed();
                            }
                        }
                    })
                    .response
            })
            .inner;
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_label("Library folder filter");
            node.set_value(selected.as_str());
        });
        crate::ui_accessibility::focus_visible(response).on_hover_text(selected);
        changed
    }

    fn selected_root(&self) -> Option<&PathBuf> {
        self.query.root.as_ref().or_else(|| {
            let [root] = self.view.as_ref()?.roots.as_slice() else {
                return None;
            };
            Some(root)
        })
    }
}

fn catalog_chevron(ui: &Ui, rect: egui::Rect, visuals: &egui::style::WidgetVisuals, _: bool) {
    let center = rect.center();
    ui.painter().add(egui::Shape::line(
        vec![
            center + egui::vec2(-3., -1.),
            center + egui::vec2(0., 2.),
            center + egui::vec2(3., -1.),
        ],
        egui::Stroke::new(1., visuals.fg_stroke.color),
    ));
}

fn sort_label(field: SortField) -> &'static str {
    match field {
        SortField::Name => "Name",
        SortField::Modified => "Modified",
        SortField::Created => "Created",
        SortField::Captured => "Date",
        SortField::Size => "Size",
    }
}

fn view_label(view: ViewMode) -> &'static str {
    match view {
        ViewMode::Timeline => "Timeline",
        ViewMode::Folders => "Folders",
        ViewMode::Favorites => "Favorites",
        ViewMode::Albums => "Albums",
        ViewMode::Duplicates => "Exact duplicates",
        ViewMode::Places => "Places",
    }
}
