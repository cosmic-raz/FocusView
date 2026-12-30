//! AI Workspace stage UI:
//! - Floating 2-icon switcher pill (`File | Folder`) at top-right of the stage
//!   (shown strictly while the AI Agent sidepanel is open)
//! - Full-stage Folder contact sheet with multi-select, filters, and multi-image drag-to-chat
use super::*;
use crate::{
    ai_workspace::{AnnotateTool, FolderFilter, StageMode, TileSize},
    ui_accessibility::focus_visible,
    ui_chrome::{
        ACCENT, ACCENT_HAIRLINE, ACCENT_SURFACE, BORDER, CANVAS as BG_CANVAS, Icon, PANEL, SURFACE,
        SURFACE_HOVER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, icons,
    },
};

const HEADER_HEIGHT: f32 = 50.0;
const CONTROL_HEIGHT: f32 = 32.0;
const CONTROL_TOP_INSET: f32 = (HEADER_HEIGHT - CONTROL_HEIGHT) * 0.5; // 9.0 -> exact mid_y = 25.0

impl Viewer {
    pub(super) fn effective_stage_mode(&self) -> StageMode {
        if self.editor.is_some() || self.quicklook_preview {
            return StageMode::File;
        }
        self.ai_workspace.effective_mode(self.agent.visible)
    }

    pub(super) fn paint_ai_stage_switcher(&mut self, ui: &mut Ui, stage: Rect) {
        if !self.agent.visible || self.editor.is_some() || self.quicklook_preview {
            return;
        }
        if stage.width() < 160. || stage.height() < 64. {
            return;
        }
        let btn_w = 30.0_f32;
        let btn_h = 24.0_f32;
        let gap = 3.0_f32;
        let pad = 4.0_f32;
        let pill_w = btn_w * 2.0 + gap + pad * 2.0;
        let pill_pos = pos2(stage.right() - pill_w - 14.0, stage.top() + CONTROL_TOP_INSET);
        let current_mode = self.ai_workspace.mode;
        let mut next_mode = None;

        egui::Area::new(egui::Id::new("focusview-ai-stage-switcher"))
            .fixed_pos(pill_pos)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1., BORDER))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::same(pad as i8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (mode, icon, tip) in [
                                (StageMode::File, Icon::StageFile, "File view"),
                                (
                                    StageMode::Folder,
                                    Icon::StageFolder,
                                    "Folder view — contact sheet & multi-select",
                                ),
                            ] {
                                let active = current_mode == mode;
                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(btn_w, btn_h),
                                    egui::Sense::click(),
                                );
                                let resp = focus_visible(resp).on_hover_text(tip);
                                resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        true,
                                        tip,
                                    )
                                });
                                let hovered = resp.hovered() || resp.has_focus();
                                if active {
                                    ui.painter().rect_filled(rect, 5., ACCENT_SURFACE);
                                    ui.painter().rect_stroke(
                                        rect,
                                        5.,
                                        Stroke::new(1., ACCENT),
                                        egui::StrokeKind::Inside,
                                    );
                                } else if hovered {
                                    ui.painter().rect_filled(rect, 5., SURFACE_HOVER);
                                }
                                let icon_color = if active {
                                    ACCENT
                                } else if hovered {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_SECONDARY
                                };
                                icons::paint(ui.painter(), rect, 14., icon, icon_color);
                                if resp.clicked() {
                                    next_mode = Some(mode);
                                }
                            }
                        });
                    });
            });

        if let Some(mode) = next_mode
            && mode != self.ai_workspace.mode
        {
            self.ai_workspace.mode = mode;
            if mode != StageMode::File {
                self.ai_workspace.annotate_tool = None;
                self.ai_workspace.draft_annotation = None;
            }
            ui.ctx().request_repaint();
        }

        // Vertical AI annotation toolbar directly beneath the File | Folder pill (File view + image only).
        let can_annotate = self.effective_stage_mode() == StageMode::File
            && !self.nav.compare
            && self
                .nav
                .selected_path(Pane::Primary)
                .is_some_and(|p| crate::m5_formats::image(p))
            && stage.height() >= 220.;
        if !can_annotate {
            self.ai_workspace.annotate_tool = None;
            self.ai_workspace.draft_annotation = None;
            return;
        }
        let ann_btn = 28.0_f32;
        let ann_pad = 4.0_f32;
        let ann_pill_w = ann_btn + ann_pad * 2.0;
        let ann_pos = pos2(
            pill_pos.x + pill_w - ann_pill_w,
            pill_pos.y + CONTROL_HEIGHT + 8.0,
        );
        let active_tool = self.ai_workspace.annotate_tool;
        let mark_count = self.ai_workspace.annotations.len();
        let mut toggle_tool: Option<AnnotateTool> = None;
        let mut do_undo = false;
        let mut do_clear = false;

        egui::Area::new(egui::Id::new("focusview-ai-annotate-toolbar"))
            .fixed_pos(ann_pos)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(
                        1.,
                        if active_tool.is_some() || mark_count > 0 {
                            ACCENT_HAIRLINE
                        } else {
                            BORDER
                        },
                    ))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::same(ann_pad as i8))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.;
                            for (tool, icon, tip) in [
                                (
                                    AnnotateTool::Brush,
                                    Icon::AnnotateBrush,
                                    "Freehand mark for AI — drag on image (Esc to exit)",
                                ),
                                (
                                    AnnotateTool::Box,
                                    Icon::AnnotateBox,
                                    "Box region for AI — drag on image (Esc to exit)",
                                ),
                                (
                                    AnnotateTool::Arrow,
                                    Icon::AnnotateArrow,
                                    "Point arrow for AI — drag on image (Esc to exit)",
                                ),
                            ] {
                                let selected = active_tool == Some(tool);
                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(ann_btn, ann_btn),
                                    egui::Sense::click(),
                                );
                                let resp = focus_visible(resp).on_hover_text(tip);
                                let hovered = resp.hovered() || resp.has_focus();
                                if selected {
                                    ui.painter().rect_filled(rect, 5., ACCENT_SURFACE);
                                    ui.painter().rect_stroke(
                                        rect,
                                        5.,
                                        Stroke::new(1., ACCENT),
                                        egui::StrokeKind::Inside,
                                    );
                                } else if hovered {
                                    ui.painter().rect_filled(rect, 5., SURFACE_HOVER);
                                }
                                let color = if selected {
                                    ACCENT
                                } else if hovered {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_SECONDARY
                                };
                                icons::paint(ui.painter(), rect, 14., icon, color);
                                if resp.clicked() {
                                    toggle_tool = Some(tool);
                                }
                            }
                            if mark_count > 0 {
                                let (div_rect, _) =
                                    ui.allocate_exact_size(vec2(ann_btn, 5.), egui::Sense::hover());
                                ui.painter().hline(
                                    (div_rect.left() + 4.)..=(div_rect.right() - 4.),
                                    div_rect.center().y,
                                    Stroke::new(1., BORDER),
                                );
                                let (undo_rect, undo_resp) = ui.allocate_exact_size(
                                    vec2(ann_btn, ann_btn),
                                    egui::Sense::click(),
                                );
                                let undo_resp =
                                    focus_visible(undo_resp).on_hover_text("Undo last AI mark (Ctrl+Z)");
                                if undo_resp.hovered() {
                                    ui.painter().rect_filled(undo_rect, 5., SURFACE_HOVER);
                                }
                                icons::paint(
                                    ui.painter(),
                                    undo_rect,
                                    13.,
                                    Icon::Undo,
                                    if undo_resp.hovered() {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_SECONDARY
                                    },
                                );
                                if undo_resp.clicked() {
                                    do_undo = true;
                                }

                                let (clear_rect, clear_resp) = ui.allocate_exact_size(
                                    vec2(ann_btn, ann_btn),
                                    egui::Sense::click(),
                                );
                                let clear_resp = focus_visible(clear_resp)
                                    .on_hover_text(format!("Clear all {mark_count} AI marks"));
                                if clear_resp.hovered() {
                                    ui.painter().rect_filled(clear_rect, 5., SURFACE_HOVER);
                                }
                                icons::paint(
                                    ui.painter(),
                                    clear_rect,
                                    13.,
                                    Icon::Trash,
                                    if clear_resp.hovered() {
                                        ACCENT
                                    } else {
                                        TEXT_MUTED
                                    },
                                );
                                if clear_resp.clicked() {
                                    do_clear = true;
                                }
                            }
                        });
                    });
            });

        if let Some(tool) = toggle_tool {
            self.ai_workspace.annotate_tool = if self.ai_workspace.annotate_tool == Some(tool) {
                None
            } else {
                Some(tool)
            };
            self.ai_workspace.draft_annotation = None;
            ui.ctx().request_repaint();
        } else if do_undo {
            self.ai_workspace.undo_annotation();
            ui.ctx().request_repaint();
        } else if do_clear {
            self.ai_workspace.clear_annotations();
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn paint_and_interact_ai_annotations(&mut self, ui: &mut Ui, image_rect: Rect) {
        if !self.agent.visible
            || self.editor.is_some()
            || self.quicklook_preview
            || self.nav.compare
            || image_rect.width() < 8.
            || image_rect.height() < 8.
        {
            return;
        }
        let tool = self.ai_workspace.annotate_tool;
        if tool.is_some()
            && !ui.ctx().egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ui.ctx())
            && !self.viewer_dialog_blocked(ui.ctx())
        {
            let (esc, undo) = ui.ctx().input(|i| {
                (
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::Z) && (i.modifiers.ctrl || i.modifiers.command),
                )
            });
            if esc {
                if self.ai_workspace.draft_annotation.is_some() {
                    self.ai_workspace.draft_annotation = None;
                } else {
                    self.ai_workspace.annotate_tool = None;
                }
                ui.ctx().request_repaint();
            } else if undo {
                self.ai_workspace.undo_annotation();
                ui.ctx().request_repaint();
            }
        }

        if let Some(active_tool) = self.ai_workspace.annotate_tool {
            let resp = ui
                .interact(
                    image_rect,
                    ui.make_persistent_id("focusview-ai-annotate-canvas"),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_and_drag_cursor(egui::CursorIcon::Crosshair);
            let to_norm = |p: Pos2| -> [f32; 2] {
                [
                    ((p.x - image_rect.left()) / image_rect.width()).clamp(0., 1.),
                    ((p.y - image_rect.top()) / image_rect.height()).clamp(0., 1.),
                ]
            };
            if resp.drag_started_by(egui::PointerButton::Primary)
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let norm = to_norm(pos);
                self.ai_workspace.draft_annotation = Some(match active_tool {
                    AnnotateTool::Brush => focusview_agent::media::Annotation::Freehand(vec![norm]),
                    AnnotateTool::Box => focusview_agent::media::Annotation::Box(norm, norm),
                    AnnotateTool::Arrow => focusview_agent::media::Annotation::Arrow(norm, norm),
                });
            }
            if resp.dragged_by(egui::PointerButton::Primary)
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let norm = to_norm(pos);
                if let Some(draft) = self.ai_workspace.draft_annotation.as_mut() {
                    match draft {
                        focusview_agent::media::Annotation::Freehand(pts) => {
                            let far_enough = pts.last().is_none_or(|prev| {
                                let dx = (norm[0] - prev[0]) * image_rect.width();
                                let dy = (norm[1] - prev[1]) * image_rect.height();
                                dx * dx + dy * dy >= 9.0
                            });
                            if far_enough && pts.len() < 400 {
                                pts.push(norm);
                            }
                        }
                        focusview_agent::media::Annotation::Box(_, end)
                        | focusview_agent::media::Annotation::Arrow(_, end) => {
                            *end = norm;
                        }
                    }
                    ui.ctx().request_repaint();
                }
            }
            let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
            if (resp.drag_stopped_by(egui::PointerButton::Primary) || !primary_down)
                && let Some(draft) = self.ai_workspace.draft_annotation.take()
            {
                let valid = match &draft {
                    focusview_agent::media::Annotation::Freehand(pts) => pts.len() >= 2,
                    focusview_agent::media::Annotation::Box(a, b)
                    | focusview_agent::media::Annotation::Arrow(a, b) => {
                        let dx = (b[0] - a[0]) * image_rect.width();
                        let dy = (b[1] - a[1]) * image_rect.height();
                        dx * dx + dy * dy >= 36.0
                    }
                };
                if valid {
                    if self.ai_workspace.annotations.len() >= 24 {
                        self.ai_workspace.annotations.remove(0);
                    }
                    self.ai_workspace.annotations.push(draft);
                    ui.ctx().request_repaint();
                }
            }
        }

        if self.ai_workspace.annotations.is_empty() && self.ai_workspace.draft_annotation.is_none() {
            return;
        }
        let painter = ui.painter().with_clip_rect(image_rect);
        for mark in &self.ai_workspace.annotations {
            paint_annotation_mark(&painter, image_rect, mark);
        }
        if let Some(draft) = &self.ai_workspace.draft_annotation {
            paint_annotation_mark(&painter, image_rect, draft);
        }
    }

    pub(super) fn paint_folder_workspace(&mut self, ui: &mut Ui, stage: Rect) {
        #[cfg(windows)]
        self.hide_all_docked_video_hosts();

        ui.painter().rect_filled(stage, 0., BG_CANVAS);
        self.ai_workspace.prune_folder_selection(&self.nav.files);

        #[cfg(windows)]
        let media_enabled = self.media_playback_active();
        #[cfg(not(windows))]
        let media_enabled = false;

        if !media_enabled
            && matches!(
                self.ai_workspace.folder_filter,
                FolderFilter::Video | FolderFilter::Audio
            )
        {
            self.ai_workspace.folder_filter = FolderFilter::All;
        }

        let visible_indices: Vec<usize> = self
            .nav
            .files
            .iter()
            .enumerate()
            .filter(|(_, p)| match self.ai_workspace.folder_filter {
                FolderFilter::All => true,
                FolderFilter::Images => crate::m5_formats::image(p),
                FolderFilter::Video => crate::m5_formats::video(p),
                FolderFilter::Audio => crate::m5_formats::audio(p),
                FolderFilter::Favorites => self.preferences.favorite_images.contains(*p),
            })
            .map(|(i, _)| i)
            .collect();
        let visible_paths: Vec<PathBuf> = visible_indices
            .iter()
            .map(|&i| self.nav.files[i].clone())
            .collect();

        // Keyboard ergonomics inside Folder Grid when no text input, popup, or active AI card owns keyboard focus.
        let text_owns_kb = ui.ctx().egui_wants_keyboard_input()
            || egui::Popup::is_any_open(ui.ctx())
            || self.viewer_dialog_blocked(ui.ctx())
            || self.agent.is_busy()
            || self.agent.consent_open();
        if !text_owns_kb {
            let (select_all, escape, enter) = ui.ctx().input(|i| {
                (
                    i.key_pressed(Key::A) && (i.modifiers.ctrl || i.modifiers.command),
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::Enter),
                )
            });
            if select_all && !visible_paths.is_empty() {
                self.ai_workspace.folder_selected = visible_paths.clone();
                self.ai_workspace.folder_anchor = Some(0);
            } else if escape {
                if !self.ai_workspace.folder_selected.is_empty() {
                    self.ai_workspace.clear_folder_selection();
                } else {
                    self.ai_workspace.mode = StageMode::File;
                }
                ui.ctx().request_repaint();
            } else if enter && !self.ai_workspace.folder_selected.is_empty() {
                if let Some(first) = self.ai_workspace.folder_selected.first()
                    && let Some(idx) = self
                        .nav
                        .files
                        .iter()
                        .position(|p| crate::live_folder::same_path(p, first))
                {
                    self.request(self.nav.active, idx);
                }
                self.ai_workspace.mode = StageMode::File;
                ui.ctx().request_repaint();
            }
        }

        // Top header bar — exact vertical center matches the floating 2-icon switcher pill (mid_y = stage.top() + 25.0).
        let switcher_reserve = 94.0_f32;
        let top_rect = Rect::from_min_max(
            pos2(stage.left() + 16., stage.top() + CONTROL_TOP_INSET),
            pos2(
                (stage.right() - switcher_reserve).max(stage.left() + 180.),
                stage.top() + CONTROL_TOP_INSET + CONTROL_HEIGHT,
            ),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("ai-folder-header")
                .max_rect(top_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let folder_name = self
                    .browser
                    .directory
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Folder".into());
                ui.label(
                    RichText::new(folder_name)
                        .size(12.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!("· {}", visible_indices.len()))
                        .size(10.5)
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.);
                let mut filters = vec![FolderFilter::All, FolderFilter::Images];
                if media_enabled {
                    filters.push(FolderFilter::Video);
                    filters.push(FolderFilter::Audio);
                }
                filters.push(FolderFilter::Favorites);
                for filter in filters {
                    let active = self.ai_workspace.folder_filter == filter;
                    let clicked = if filter == FolderFilter::Favorites {
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(76., 24.), egui::Sense::click());
                        let resp = focus_visible(resp);
                        let hovered = resp.hovered() || resp.has_focus();
                        ui.painter().rect_filled(
                            rect,
                            5.,
                            if active {
                                ACCENT_SURFACE
                            } else if hovered {
                                SURFACE_HOVER
                            } else {
                                SURFACE
                            },
                        );
                        ui.painter().rect_stroke(
                            rect,
                            5.,
                            Stroke::new(1., if active { ACCENT_HAIRLINE } else { BORDER }),
                            egui::StrokeKind::Inside,
                        );
                        let star_rect = Rect::from_center_size(
                            pos2(rect.left() + 12., rect.center().y),
                            vec2(11., 11.),
                        );
                        icons::paint(
                            ui.painter(),
                            star_rect,
                            10.,
                            if active {
                                Icon::StarFilled
                            } else {
                                Icon::StarOutline
                            },
                            if active { ACCENT } else { TEXT_SECONDARY },
                        );
                        ui.painter().text(
                            pos2(star_rect.right() + 4., rect.center().y),
                            Align2::LEFT_CENTER,
                            "Favorites",
                            FontId::proportional(10.),
                            if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
                        );
                        resp.clicked()
                    } else {
                        focus_visible(
                            ui.add(
                                egui::Button::new(
                                    RichText::new(filter.label()).size(10.).color(if active {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_SECONDARY
                                    }),
                                )
                                .fill(if active { ACCENT_SURFACE } else { SURFACE })
                                .stroke(Stroke::new(
                                    1.,
                                    if active { ACCENT_HAIRLINE } else { BORDER },
                                ))
                                .corner_radius(5)
                                .min_size(vec2(0., 24.)),
                            ),
                        )
                        .clicked()
                    };
                    if clicked {
                        self.ai_workspace.folder_filter = filter;
                    }
                }
                // Right-aligned S | M | L segmented pill matching the exact 32px height of the File | Folder pill.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::Frame::NONE
                        .fill(PANEL)
                        .stroke(Stroke::new(1., BORDER))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::same(4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.;
                                for size in [TileSize::Small, TileSize::Medium, TileSize::Large] {
                                    let active = self.ai_workspace.tile_size == size;
                                    let (rect, resp) = ui.allocate_exact_size(
                                        vec2(24., 24.),
                                        egui::Sense::click(),
                                    );
                                    let resp =
                                        focus_visible(resp).on_hover_text("Thumbnail size");
                                    let hovered = resp.hovered() || resp.has_focus();
                                    if active {
                                        ui.painter().rect_filled(rect, 5., ACCENT_SURFACE);
                                        ui.painter().rect_stroke(
                                            rect,
                                            5.,
                                            Stroke::new(1., ACCENT),
                                            egui::StrokeKind::Inside,
                                        );
                                    } else if hovered {
                                        ui.painter().rect_filled(rect, 5., SURFACE_HOVER);
                                    }
                                    ui.painter().text(
                                        rect.center(),
                                        Align2::CENTER_CENTER,
                                        size.label(),
                                        FontId::proportional(10.),
                                        if active {
                                            ACCENT
                                        } else if hovered {
                                            TEXT_PRIMARY
                                        } else {
                                            TEXT_MUTED
                                        },
                                    );
                                    if resp.clicked() {
                                        self.ai_workspace.tile_size = size;
                                    }
                                }
                            });
                        });
                });
            },
        );
        ui.painter().hline(
            stage.x_range(),
            stage.top() + HEADER_HEIGHT,
            Stroke::new(1., BORDER),
        );

        let has_selection = !self.ai_workspace.folder_selected.is_empty();
        let bottom_pad = if has_selection { 60. } else { 12. };
        let grid_rect = Rect::from_min_max(
            pos2(stage.left() + 14., stage.top() + HEADER_HEIGHT + 10.),
            pos2(
                stage.right() - 14.,
                (stage.bottom() - bottom_pad).max(stage.top() + HEADER_HEIGHT + 24.),
            ),
        );

        let mut open_in_file: Option<usize> = None;
        let mut click_select: Option<(usize, usize, bool, bool)> = None;
        let mut toggle_badge: Option<(usize, usize)> = None;
        let mut start_drag: Option<(Vec<PathBuf>, Option<egui::TextureId>, f32)> = None;
        let mut ctx_attach: Option<Vec<PathBuf>> = None;
        let mut ctx_fav: Option<PathBuf> = None;
        let mut ctx_copy_path: Option<PathBuf> = None;
        let mut ctx_reveal: Option<PathBuf> = None;

        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("ai-folder-grid-scope")
                .max_rect(grid_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(grid_rect);
                if visible_indices.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("No matching items in this folder.")
                                .size(12.)
                                .color(TEXT_MUTED),
                        );
                    });
                    return;
                }
                let gap = 10.0_f32;
                let avail_w = (grid_rect.width() - 12.).max(120.);
                let target_w = self.ai_workspace.tile_size.px();
                let cols = ((avail_w + gap) / (target_w + gap)).floor().max(2.0) as usize;
                let tile_w = ((avail_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32)
                    .max(96.0);
                let img_h = (tile_w * 0.74).round();
                let tile_h = img_h + 26.0;
                let row_count = visible_indices.len().div_ceil(cols);
                let active_path = self.nav.selected_path(self.nav.active).cloned();

                egui::ScrollArea::vertical()
                    .id_salt("ai-folder-contact-sheet")
                    .max_height(grid_rect.height())
                    .auto_shrink([false, false])
                    .show_rows(ui, tile_h + gap, row_count, |ui, row_range| {
                        ui.spacing_mut().item_spacing = vec2(gap, gap);
                        for row in row_range {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                let start = row * cols;
                                let end = (start + cols).min(visible_indices.len());
                                for vis_idx in start..end {
                                    let file_idx = visible_indices[vis_idx];
                                    let path = &self.nav.files[file_idx];
                                    let selected = self.ai_workspace.is_folder_selected(path);
                                    let is_active = active_path
                                        .as_ref()
                                        .is_some_and(|a| crate::live_folder::same_path(a, path));
                                    let is_fav = self.preferences.favorite_images.contains(path);

                                    let (rect, resp) = ui.allocate_exact_size(
                                        vec2(tile_w, tile_h),
                                        egui::Sense::click_and_drag(),
                                    );
                                    let hovered = resp.hovered();
                                    let stroke = if selected {
                                        Stroke::new(1.5, ACCENT)
                                    } else if is_active {
                                        Stroke::new(1., ACCENT_HAIRLINE)
                                    } else if hovered {
                                        Stroke::new(1., TEXT_MUTED)
                                    } else {
                                        Stroke::new(1., BORDER)
                                    };
                                    ui.painter().rect_filled(
                                        rect,
                                        6.,
                                        if selected {
                                            ACCENT_SURFACE
                                        } else if hovered {
                                            SURFACE_HOVER
                                        } else {
                                            SURFACE
                                        },
                                    );
                                    let well = Rect::from_min_max(
                                        rect.min + vec2(4., 4.),
                                        pos2(rect.right() - 4., rect.top() + img_h),
                                    );
                                    ui.painter().rect_filled(well, 4., BG_CANVAS);
                                    let thumb = self.thumbnails.get(path);
                                    let mut aspect = 1.33_f32;
                                    if let Some(tex) = thumb.texture
                                        && thumb.size.x > 0.
                                        && thumb.size.y > 0.
                                    {
                                        aspect = thumb.size.x / thumb.size.y;
                                        let fit = fit_rect(well.shrink(2.), thumb.size);
                                        ui.painter().image(
                                            tex,
                                            fit,
                                            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                                            Color32::WHITE,
                                        );
                                    } else if crate::m5_formats::audio(path) {
                                        icons::paint(
                                            ui.painter(),
                                            well,
                                            20.,
                                            Icon::Volume,
                                            TEXT_MUTED,
                                        );
                                    } else if crate::m5_formats::video(path) {
                                        icons::paint(
                                            ui.painter(),
                                            well,
                                            20.,
                                            Icon::Play,
                                            TEXT_MUTED,
                                        );
                                    }
                                    if is_fav {
                                        let star_rect = Rect::from_center_size(
                                            pos2(well.right() - 10., well.top() + 10.),
                                            vec2(12., 12.),
                                        );
                                        ui.painter().circle_filled(
                                            star_rect.center(),
                                            8.,
                                            Color32::from_rgba_unmultiplied(10, 10, 12, 200),
                                        );
                                        icons::paint(
                                            ui.painter(),
                                            star_rect,
                                            10.5,
                                            Icon::StarFilled,
                                            ACCENT,
                                        );
                                    }
                                    // Top-left selection badge (click directly to multi-select without Ctrl)
                                    let badge_rect = Rect::from_center_size(
                                        pos2(well.left() + 12., well.top() + 12.),
                                        vec2(18., 18.),
                                    );
                                    let badge_resp = ui.interact(
                                        badge_rect,
                                        ui.make_persistent_id(("folder-tile-check", file_idx)),
                                        egui::Sense::click(),
                                    );
                                    if selected || hovered || badge_resp.hovered() {
                                        ui.painter().circle_filled(
                                            badge_rect.center(),
                                            8.,
                                            if selected {
                                                ACCENT
                                            } else {
                                                Color32::from_rgba_unmultiplied(12, 12, 14, 210)
                                            },
                                        );
                                        ui.painter().circle_stroke(
                                            badge_rect.center(),
                                            8.,
                                            Stroke::new(
                                                1.,
                                                if selected { ACCENT } else { TEXT_SECONDARY },
                                            ),
                                        );
                                        if selected {
                                            icons::paint(
                                                ui.painter(),
                                                badge_rect,
                                                10.,
                                                Icon::Check,
                                                BG_CANVAS,
                                            );
                                        }
                                    }
                                    let tile_path = path.clone();
                                    let tile_is_image = crate::m5_formats::image(path);
                                    let batch_images: Vec<PathBuf> = if selected {
                                        self.ai_workspace
                                            .folder_selected
                                            .iter()
                                            .filter(|p| crate::m5_formats::image(p))
                                            .cloned()
                                            .collect()
                                    } else if tile_is_image {
                                        vec![tile_path.clone()]
                                    } else {
                                        Vec::new()
                                    };
                                    resp.context_menu(|ui| {
                                        crate::ui_chrome::style_menu_popup(ui);
                                        ui.set_min_width(158.);
                                        if ui.button("Open in Viewer").clicked() {
                                            open_in_file = Some(file_idx);
                                            ui.close();
                                        }
                                        if !batch_images.is_empty() {
                                            let lbl = if batch_images.len() > 1 {
                                                format!(
                                                    "Attach {} to AI",
                                                    batch_images.len().min(10)
                                                )
                                            } else {
                                                "Attach to AI".into()
                                            };
                                            if ui.button(lbl).clicked() {
                                                ctx_attach = Some(batch_images.clone());
                                                ui.close();
                                            }
                                        }
                                        ui.separator();
                                        let fav_label = if is_fav {
                                            "Remove Favorite"
                                        } else {
                                            "Favorite"
                                        };
                                        if ui.button(fav_label).clicked() {
                                            ctx_fav = Some(tile_path.clone());
                                            ui.close();
                                        }
                                        if ui.button("Copy path").clicked() {
                                            ctx_copy_path = Some(tile_path.clone());
                                            ui.close();
                                        }
                                        if ui.button("Show in File Explorer").clicked() {
                                            ctx_reveal = Some(tile_path.clone());
                                            ui.close();
                                        }
                                    });
                                    if badge_resp.clicked() {
                                        toggle_badge = Some((vis_idx, file_idx));
                                    } else if resp.double_clicked() {
                                        open_in_file = Some(file_idx);
                                    } else if resp.clicked() {
                                        let mods = ui.input(|i| i.modifiers);
                                        click_select = Some((
                                            vis_idx,
                                            file_idx,
                                            mods.ctrl || mods.command,
                                            mods.shift,
                                        ));
                                    }
                                    if resp.drag_started() && !batch_images.is_empty() {
                                        let drag_paths: Vec<PathBuf> =
                                            batch_images.into_iter().take(10).collect();
                                        start_drag = Some((drag_paths, thumb.texture, aspect));
                                    }
                                    // Filename caption
                                    let name = path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy();
                                    let cap_rect = Rect::from_min_max(
                                        pos2(rect.left() + 6., well.bottom() + 2.),
                                        pos2(rect.right() - 6., rect.bottom() - 2.),
                                    );
                                    let mut job = egui::text::LayoutJob::single_section(
                                        name.into_owned(),
                                        egui::TextFormat::simple(
                                            egui::FontId::proportional(10.),
                                            if selected || is_active {
                                                TEXT_PRIMARY
                                            } else {
                                                TEXT_SECONDARY
                                            },
                                        ),
                                    );
                                    job.wrap = egui::text::TextWrapping {
                                        max_width: cap_rect.width().max(10.),
                                        max_rows: 1,
                                        break_anywhere: true,
                                        overflow_character: Some('…'),
                                    };
                                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                                    ui.painter()
                                        .with_clip_rect(cap_rect.intersect(ui.clip_rect()))
                                        .galley(
                                            pos2(
                                                cap_rect.left(),
                                                cap_rect.center().y - galley.size().y * 0.5,
                                            ),
                                            galley,
                                            TEXT_PRIMARY,
                                        );
                                    ui.painter().rect_stroke(
                                        rect,
                                        6.,
                                        stroke,
                                        egui::StrokeKind::Inside,
                                    );
                                }
                            });
                        }
                    });
            },
        );

        if let Some(paths) = ctx_attach {
            self.agent.attach_images(&paths);
        }
        if let Some(path) = ctx_fav {
            self.file_command(crate::file_actions::FileCommand::Favorite, Some(path));
        }
        if let Some(path) = ctx_copy_path {
            ui.ctx().copy_text(path.to_string_lossy().into_owned());
        }
        if let Some(path) = ctx_reveal {
            self.file_command(crate::file_actions::FileCommand::Reveal, Some(path));
        }

        if let Some((paths, texture, aspect)) = start_drag {
            self.stage_drag = Some(StageImageDrag {
                paths,
                texture,
                aspect,
                start: ui
                    .ctx()
                    .pointer_latest_pos()
                    .unwrap_or(stage.center()),
                moved: true,
            });
        }
        if let Some(file_idx) = open_in_file {
            self.request(self.nav.active, file_idx);
            self.ai_workspace.mode = StageMode::File;
            ui.ctx().request_repaint();
        } else if let Some((vis_idx, file_idx)) = toggle_badge {
            let path = self.nav.files[file_idx].clone();
            self.ai_workspace.toggle_folder_select(&path, vis_idx);
            self.request(self.nav.active, file_idx);
        } else if let Some((vis_idx, file_idx, ctrl, shift)) = click_select {
            let path = self.nav.files[file_idx].clone();
            if shift {
                self.ai_workspace
                    .select_range_folder(&visible_paths, vis_idx);
            } else if ctrl {
                self.ai_workspace.toggle_folder_select(&path, vis_idx);
            } else {
                self.ai_workspace.select_single_folder(&path, vis_idx);
            }
            self.request(self.nav.active, file_idx);
        }

        // Floating bottom multi-select action bar
        if !self.ai_workspace.folder_selected.is_empty() {
            let selected_count = self.ai_workspace.folder_selected.len();
            let image_paths: Vec<PathBuf> = self
                .ai_workspace
                .folder_selected
                .iter()
                .filter(|p| crate::m5_formats::image(p))
                .cloned()
                .collect();
            let bar_pos = pos2(stage.center().x, stage.bottom() - 28.);
            egui::Area::new(egui::Id::new("ai-folder-selection-bar"))
                .pivot(egui::Align2::CENTER_CENTER)
                .fixed_pos(bar_pos)
                .order(egui::Order::Foreground)
                .show(ui.ctx(), |ui| {
                    egui::Frame::NONE
                        .fill(PANEL)
                        .stroke(Stroke::new(1., ACCENT_HAIRLINE))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.;
                                ui.label(
                                    RichText::new(format!("{selected_count} selected"))
                                        .size(10.5)
                                        .color(TEXT_PRIMARY),
                                );
                                if !image_paths.is_empty() {
                                    let ai_label = if image_paths.len() > 10 {
                                        "Attach 10 to AI"
                                    } else {
                                        "Attach to AI"
                                    };
                                    if focus_visible(
                                        ui.add(
                                            egui::Button::new(
                                                RichText::new(ai_label)
                                                    .size(10.5)
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .fill(ACCENT_SURFACE)
                                            .stroke(Stroke::new(1., ACCENT))
                                            .corner_radius(4),
                                        ),
                                    )
                                    .clicked()
                                    {
                                        self.agent.attach_images(&image_paths);
                                    }
                                }
                                if selected_count == 1
                                    && focus_visible(
                                        ui.add(
                                            egui::Button::new(
                                                RichText::new("Open")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .frame_when_inactive(false),
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.ai_workspace.mode = StageMode::File;
                                    ui.ctx().request_repaint();
                                }
                                if focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new("Clear")
                                                .size(10.)
                                                .color(TEXT_MUTED),
                                        )
                                        .frame_when_inactive(false),
                                    ),
                                )
                                .clicked()
                                {
                                    self.ai_workspace.clear_folder_selection();
                                }
                            });
                        });
                });
        }
    }
}

fn fit_rect(bounds: Rect, size: egui::Vec2) -> Rect {
    if size.x <= 0. || size.y <= 0. {
        return bounds;
    }
    let scale = (bounds.width() / size.x).min(bounds.height() / size.y);
    let fitted = size * scale;
    Rect::from_center_size(bounds.center(), fitted)
}

fn paint_annotation_mark(
    painter: &egui::Painter,
    image_rect: Rect,
    mark: &focusview_agent::media::Annotation,
) {
    let to_screen = |n: [f32; 2]| -> Pos2 {
        pos2(
            image_rect.left() + n[0].clamp(0., 1.) * image_rect.width(),
            image_rect.top() + n[1].clamp(0., 1.) * image_rect.height(),
        )
    };
    let halo = Stroke::new(5.5, Color32::from_rgba_unmultiplied(10, 10, 12, 215));
    let fg = Stroke::new(2.8, ACCENT);
    match mark {
        focusview_agent::media::Annotation::Freehand(pts) => {
            if pts.len() < 2 {
                return;
            }
            let screen_pts: Vec<Pos2> = pts.iter().copied().map(to_screen).collect();
            for stroke in [halo, fg] {
                for seg in screen_pts.windows(2) {
                    painter.line_segment([seg[0], seg[1]], stroke);
                }
            }
        }
        focusview_agent::media::Annotation::Box(a, b) => {
            let rect = Rect::from_two_pos(to_screen(*a), to_screen(*b));
            painter.rect_filled(rect, 2., ACCENT_SURFACE.gamma_multiply(0.18));
            painter.rect_stroke(rect, 2., halo, egui::StrokeKind::Middle);
            painter.rect_stroke(rect, 2., fg, egui::StrokeKind::Middle);
        }
        focusview_agent::media::Annotation::Arrow(a, b) => {
            let pa = to_screen(*a);
            let pb = to_screen(*b);
            let delta = pb - pa;
            let len = delta.length();
            if len < 2. {
                return;
            }
            let dir = delta / len;
            let head = (len * 0.35).clamp(10., 18.);
            let angle = 0.52_f32; // ~30 deg
            let cos_a = angle.cos();
            let sin_a = angle.sin();
            let back = -dir;
            let w1 = pb
                + vec2(
                    back.x * cos_a - back.y * sin_a,
                    back.x * sin_a + back.y * cos_a,
                ) * head;
            let w2 = pb
                + vec2(
                    back.x * cos_a + back.y * sin_a,
                    -back.x * sin_a + back.y * cos_a,
                ) * head;
            for stroke in [halo, fg] {
                painter.line_segment([pa, pb], stroke);
                painter.line_segment([pb, w1], stroke);
                painter.line_segment([pb, w2], stroke);
            }
        }
    }
}
