//! Compact non-destructive editor workspace. Browser state stays suspended
//! while an immutable source snapshot is edited. Closing/navigation never
//! discards unsaved edits without Save a Copy / Discard / Cancel.
#[path = "edit_canvas.rs"]
mod canvas;
#[path = "edit_controls.rs"]
mod controls;
#[path = "edit_crop.rs"]
mod crop_ui;
#[path = "edit_dialogs.rs"]
mod dialogs;
#[path = "edit_dock.rs"]
mod dock;
#[path = "edit_erase_overlay.rs"]
mod erase_overlay;
#[path = "edit_generated.rs"]
mod generated;
#[path = "edit_generative_erase.rs"]
mod generative_erase;
#[cfg(test)]
#[path = "edit_layout_tests.rs"]
mod layout_tests;
#[path = "edit_lifecycle.rs"]
mod lifecycle;
#[path = "edit_markup_dock.rs"]
mod markup_dock;
#[path = "edit_resize.rs"]
mod resize_copy;
#[path = "edit_save.rs"]
mod save;
#[path = "edit_stroke_input.rs"]
mod stroke_input;
#[path = "edit_super_resolution.rs"]
mod super_resolution;
#[path = "edit_tonal_dock.rs"]
mod tonal_dock;
#[path = "edit_tool_panel.rs"]
mod tool_panel;
#[path = "edit_toolbar.rs"]
mod toolbar;
#[path = "edit_tools.rs"]
mod tools;
use crate::{
    edit_model::*,
    edit_worker::{
        EditSource, EditWorker, ExportFormat, ExportOptions, FilterThumbKey, Job, Outcome,
    },
    geometry::{ViewTransform, wheel_zoom_factor},
    ui_chrome,
};
use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Key, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
const BG: Color32 = ui_chrome::CANVAS;
const PANEL: Color32 = ui_chrome::PANEL;
const ACCENT: Color32 = ui_chrome::ACCENT;
const CREAM: Color32 = ui_chrome::TEXT_PRIMARY;

struct FilterThumbCache {
    key: FilterThumbKey,
    textures: Box<[TextureHandle; 16]>,
}
pub(crate) const CANVAS_ID: &str = "editor-image-canvas";
#[derive(Clone, Debug)]
pub enum EditorEvent {
    Exit,
    Open(PathBuf),
    Navigate(PathBuf),
    Saved { path: PathBuf, overwrite: bool },
    Quit,
    Upscale,
    UpscaleModels,
    EraseModels,
    Agent,
    ChooseExportFile { resize: Option<[u32; 2]> },
    Handoff(focusview_external_apps::Handoff),
    Workspace(crate::viewer::workspace::Workspace),
}

pub enum EditorFrame {
    Finished(Option<EditorEvent>),
    Canvas { blocked: bool, compact_tools: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Geometry,
    Adjust,
    Filters,
    Markup,
    History,
    Erase,
}
#[derive(Clone, Copy)]
struct CropDrag {
    origin: [f32; 2],
    before: [f32; 4],
    handle: u8,
}
struct SaveDialog {
    focus: bool,
    path: String,
    format: ExportFormat,
    quality: u8,
    matte: [u8; 3],
    allow_changed: bool,
    resize: Option<[u32; 2]>,
}

#[derive(Clone, Copy)]
pub(crate) enum ExportCommand {
    SaveCopy,
    Copy,
    Resize,
}
/// Already uploaded viewer pixels, used only until the editor has its own preview.
#[derive(Clone, Copy)]
pub(crate) struct EntryPreview {
    pub texture: egui::TextureId,
    pub source_size: [u32; 2],
    pub orientation: focusview_edit::Orientation,
}

pub struct EditorScreen {
    worker: EditWorker,
    request: u64,
    pub source_path: PathBuf,
    source: Option<Arc<EditSource>>,
    history: History,
    draft: Adjustments,
    texture: Option<TextureHandle>,
    original: Option<TextureHandle>,
    filter_thumbs: Option<FilterThumbCache>,
    pending_thumb_key: Option<FilterThumbKey>,
    texture_size: [u32; 2],
    output_size: [u32; 2],
    view: ViewTransform,
    render_due: Option<Instant>,
    render_recipe: Recipe,
    loading: bool,
    rendering: bool,
    applying_gesture: bool,
    saving: bool,
    error: String,
    notice: String,
    command_status: Option<(String, bool)>,
    pub external_change: bool,
    tab: Tab,
    compact_tools_open: bool,
    docked: bool,
    canvas_bounds: Option<Rect>,
    original_view: bool,
    crop_enabled: bool,
    crop: [f32; 4],
    crop_drag: Option<CropDrag>,
    crop_aspect: usize,
    crop_orientation_swapped: bool,
    straighten: f32,
    resize: [u32; 2],
    lock_aspect: bool,
    tool: MarkupTool,
    eraser: bool,
    erase_tool: generative_erase::EraseTool,
    super_resolution: super_resolution::SuperResolution,
    color: [u8; 3],
    thickness: f32,
    drawing: Vec<[f32; 2]>,
    pan_gesture: bool,
    pub(crate) smooth_zoom: bool,
    save_dialog: Option<SaveDialog>,
    resize_dialog: Option<resize_copy::ResizeDialog>,
    confirm_overwrite: bool,
    overwrite_focus: bool,
    saved_output_overwrite: Option<bool>,
    export_when_loaded: Option<ExportCommand>,
    pending_ai_grade: Option<Adjustments>,
    viewer_export: bool,
    leave: Option<EditorEvent>,
    confirm_leave: bool,
    leave_focus: bool,
    save_then_leave: bool,
    completed: Option<EditorEvent>,
}
fn display_path(path: &std::path::Path) -> String {
    let value = path.to_string_lossy();
    if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        value.strip_prefix(r"\\?\").unwrap_or(&value).to_string()
    }
}
impl EditorScreen {
    /// Keep external command outcomes visible while the editor owns the stage.
    pub fn show_command_status(&mut self, message: &str, failed: bool) {
        self.command_status = Some((message.into(), failed));
    }
    fn status_controls(&mut self, ui: &mut Ui, blocked: bool, narrow: bool) {
        if self.saving {
            ui.label(if narrow {
                "Exporting…"
            } else {
                "Exporting source-resolution copy…"
            });
            if ui.button("CANCEL EXPORT").clicked() {
                self.worker.cancel();
            }
        } else {
            ui.add_enabled_ui(!blocked, |ui| {
                if ui.button("FIT").clicked() {
                    self.view.fit();
                }
                if ui.button("100%").clicked() {
                    self.view.actual();
                }
                ui.label(self.view.label());
            });
        }
    }
    pub fn new(
        ctx: &egui::Context,
        path: PathBuf,
        orientation: focusview_edit::Orientation,
    ) -> Self {
        let worker = EditWorker::new(ctx.clone());
        let request = worker
            .submit(Job::Load {
                path: path.clone(),
                orientation,
            })
            .expect("new editor accepts its initial source");
        Self {
            worker,
            request,
            source_path: path,
            source: None,
            history: History::default(),
            draft: Adjustments::default(),
            texture: None,
            original: None,
            filter_thumbs: None,
            pending_thumb_key: None,
            texture_size: [1, 1],
            output_size: [1, 1],
            view: ViewTransform::default(),
            render_due: None,
            render_recipe: Recipe::default(),
            loading: true,
            rendering: false,
            applying_gesture: false,
            saving: false,
            error: String::new(),
            notice: "Loading an immutable source-resolution snapshot…".into(),
            command_status: None,
            external_change: false,
            tab: Tab::Geometry,
            compact_tools_open: false,
            docked: false,
            canvas_bounds: None,
            original_view: false,
            crop_enabled: false,
            crop: [0.0, 0.0, 1.0, 1.0],
            crop_drag: None,
            crop_aspect: 1,
            crop_orientation_swapped: false,
            straighten: 0.0,
            resize: [1, 1],
            lock_aspect: true,
            tool: MarkupTool::Pen,
            eraser: false,
            erase_tool: generative_erase::EraseTool::default(),
            super_resolution: super_resolution::SuperResolution::default(),
            color: [255, 59, 48],
            thickness: 0.6,
            drawing: Vec::new(),
            pan_gesture: false,
            smooth_zoom: false,
            save_dialog: None,
            resize_dialog: None,
            confirm_overwrite: false,
            overwrite_focus: false,
            saved_output_overwrite: None,
            export_when_loaded: None,
            pending_ai_grade: None,
            viewer_export: false,
            leave: None,
            confirm_leave: false,
            leave_focus: false,
            save_then_leave: false,
            completed: None,
        }
    }
    pub fn can_orient(&self) -> bool {
        !self.loading && !self.tools_blocked() && self.source.is_some()
    }
    pub fn orient(&mut self, clockwise: bool) {
        if self.can_orient() {
            if clockwise {
                self.geometry(Geometry::Clockwise, "Rotate");
            } else {
                self.geometry(Geometry::FlipHorizontal, "Flip horizontally");
            }
        }
    }
    pub fn canvas_bounds(&self) -> Option<Rect> {
        self.canvas_bounds
    }
    pub fn apply_ai_grade(&mut self, adjustments: Adjustments) {
        let clean = adjustments.sanitized();
        self.tab = Tab::Adjust;
        self.original_view = false;
        if self.source.is_some() && !self.loading {
            self.draft = clean;
            let mut recipe = self.history.current.clone();
            recipe.adjustments = clean;
            self.commit(recipe, "AI color grade");
            self.notice = "AI color grade applied · original unchanged".into();
        } else {
            self.pending_ai_grade = Some(clean);
            self.notice = "Applying AI color grade once photo finishes loading…".into();
        }
    }
    fn crop_overlay_active(&self) -> bool {
        self.crop_enabled || (self.docked && self.tab == Tab::Geometry)
    }
    fn effective(&self) -> Recipe {
        let mut r = self.history.current.clone();
        r.adjustments = self.draft.sanitized();
        r
    }
    fn preview_recipe(&self) -> Result<Recipe, String> {
        let mut recipe = self.effective();
        if !self.eraser && self.drawing.len() >= 2 {
            recipe.add_stroke(Markup {
                tool: self.tool,
                rgb: self.color,
                width_percent: self.thickness,
                points: self.drawing.clone(),
                clip: None,
            })?;
        }
        Ok(recipe)
    }
    fn schedule_drawing(&mut self) {
        // Throttle a growing gesture without resetting its deadline on every
        // pointer event. Use the bounded existing worker, never the UI thread.
        if self.drawing.len() >= 2 && !self.eraser && self.render_due.is_none() {
            self.render_due = Some(Instant::now() + Duration::from_millis(30));
        }
    }
    fn install_preview(&mut self, ctx: &egui::Context, pixels: image::RgbaImage, id: u64) {
        self.texture_size = [pixels.width(), pixels.height()];
        let image = ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            pixels.as_raw(),
        );
        let original_id = self.original.as_ref().map(TextureHandle::id);
        if let Some(texture) = self.texture.as_mut()
            && Some(texture.id()) != original_id
        {
            texture.set(image, TextureOptions::LINEAR);
        } else {
            // Loaded preview initially shares the original snapshot's handle.
            // Split it once, then reuse the edited texture for live snapshots.
            self.texture = Some(ctx.load_texture(
                format!("focusview-edit-{id}"),
                image,
                TextureOptions::LINEAR,
            ));
        }
    }
    fn dirty(&self) -> bool {
        self.history.dirty()
            || self.applying_gesture
            || self.draft != self.history.current.adjustments
            || (self.crop_enabled && self.crop != [0., 0., 1., 1.])
            || !self.drawing.is_empty()
    }
    fn schedule(&mut self) {
        self.command_status = None;
        self.render_due = Some(Instant::now() + Duration::from_millis(90));
        self.notice = "Updating edit preview…".into();
    }
    fn commit_draft(&mut self) {
        let r = self.effective();
        self.history.commit(r, "Adjustments / filter");
    }
    fn commit(&mut self, recipe: Recipe, label: &str) {
        if self.history.commit(recipe, label) {
            self.erase_tool.reset();
            self.draft = self.history.current.adjustments;
            self.schedule();
            self.error.clear();
        }
    }
    fn geometry(&mut self, op: Geometry, label: &str) {
        let Some(source) = &self.source else {
            return;
        };
        let mut r = self.effective();
        match r.apply_geometry(op, source.size()) {
            Ok(()) => {
                self.commit(r, label);
                self.crop_enabled = false;
                self.crop = [0.0, 0.0, 1.0, 1.0];
                self.view.fit();
            }
            Err(e) => self.error = e,
        }
    }
    fn undo(&mut self) {
        self.erase_tool.reset();
        if self.draft != self.history.current.adjustments {
            self.draft = self.history.current.adjustments;
            self.schedule();
        } else if self.history.undo() {
            self.draft = self.history.current.adjustments;
            self.crop_enabled = false;
            self.schedule();
            self.view.fit();
        }
    }
    fn redo(&mut self) {
        self.erase_tool.reset();
        if self.history.redo() {
            self.draft = self.history.current.adjustments;
            self.crop_enabled = false;
            self.schedule();
            self.view.fit();
        }
    }
    pub(super) fn current_thumb_key(&self) -> Option<FilterThumbKey> {
        let source = self.source.as_ref()?;
        Some(FilterThumbKey {
            sha256: source.sha256,
            orientation: source.orientation,
            replacement_id: self.history.current.replacement_identity(),
        })
    }
    pub(super) fn filter_thumbnail(&self, index: usize) -> Option<&TextureHandle> {
        let key = self.current_thumb_key()?;
        let cache = self.filter_thumbs.as_ref()?;
        (cache.key == key)
            .then(|| cache.textures.get(index))
            .flatten()
    }
    pub(super) fn ensure_filter_thumbnails(&mut self) {
        if self.viewer_export || self.loading || self.worker.stopping() {
            return;
        }
        let Some(key) = self.current_thumb_key() else {
            return;
        };
        if self
            .filter_thumbs
            .as_ref()
            .is_some_and(|cache| cache.key == key)
            || self.pending_thumb_key == Some(key)
        {
            return;
        }
        let Some(source) = &self.source else {
            return;
        };
        let base = if self.history.current.replacement.is_some() {
            // Re-render neutral base pixels when an AI upscale/erase replaced the base.
            let mut neutral = Recipe {
                replacement: self.history.current.replacement.clone(),
                ..Recipe::default()
            };
            neutral.adjustments = Adjustments::default();
            crate::edit_pixels::render(&source.pixels, &neutral, Some(320), || false)
                .unwrap_or_else(|_| source.pixels.clone())
        } else {
            source.pixels.clone()
        };
        self.pending_thumb_key = Some(key);
        self.worker.request_filter_thumbnails(key, Arc::new(base));
    }
    fn install_filter_thumbnails(
        &mut self,
        ctx: &egui::Context,
        key: FilterThumbKey,
        images: Box<[image::RgbaImage; 16]>,
    ) {
        if let Some(cache) = self.filter_thumbs.as_mut() {
            for (slot, img) in cache.textures.iter_mut().zip(images.iter()) {
                slot.set(
                    ColorImage::from_rgba_unmultiplied(
                        [img.width() as usize, img.height() as usize],
                        img.as_raw(),
                    ),
                    TextureOptions::LINEAR,
                );
            }
            cache.key = key;
        } else {
            let textures: Vec<TextureHandle> = images
                .iter()
                .enumerate()
                .map(|(idx, img)| {
                    ctx.load_texture(
                        format!("focusview-filter-thumb-{idx}"),
                        ColorImage::from_rgba_unmultiplied(
                            [img.width() as usize, img.height() as usize],
                            img.as_raw(),
                        ),
                        TextureOptions::LINEAR,
                    )
                })
                .collect();
            if let Ok(array) = textures.try_into() {
                self.filter_thumbs = Some(FilterThumbCache {
                    key,
                    textures: Box::new(array),
                });
            }
        }
        if self.pending_thumb_key == Some(key) {
            self.pending_thumb_key = None;
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some((key, images)) = self.worker.take_filter_thumbnails() {
            self.install_filter_thumbnails(ctx, key, images);
        }
        if let Some((id, result)) = self.worker.take() {
            if id != self.request {
                return;
            }
            self.loading = false;
            self.rendering = false;
            self.applying_gesture = false;
            match result {
                Ok(Outcome::Erased { recipe }) => self.commit(recipe, "Erase crossed annotations"),
                Ok(Outcome::Loaded { source, preview }) => {
                    self.output_size = source.size();
                    self.resize = source.size();
                    self.texture_size = [preview.width(), preview.height()];
                    let texture = ctx.load_texture(
                        "focusview-edit-original",
                        ColorImage::from_rgba_unmultiplied(
                            [preview.width() as usize, preview.height() as usize],
                            preview.as_raw(),
                        ),
                        TextureOptions::LINEAR,
                    );
                    let thumb_seed = Arc::new(preview.clone());
                    self.original = Some(texture.clone());
                    self.texture = Some(texture);
                    self.source = Some(source);
                    if !self.viewer_export
                        && let Some(key) = self.current_thumb_key()
                    {
                        self.pending_thumb_key = Some(key);
                        self.worker.request_filter_thumbnails(key, thumb_seed);
                    }
                    self.notice =
                        "Original is read-only · edit preview · full-resolution Save a Copy".into();
                    if let Some(grade) = self.pending_ai_grade.take() {
                        self.apply_ai_grade(grade);
                    }
                }
                Ok(Outcome::Preview { pixels }) => {
                    self.install_preview(ctx, pixels, id);
                    self.output_size = self
                        .source
                        .as_ref()
                        .and_then(|s| self.render_recipe.output_size(s.size()).ok())
                        .unwrap_or([1, 1]);
                    self.resize = self.output_size;
                    self.notice = "Preview ready · original unchanged".into();
                }
                Ok(Outcome::Exported { path, size, recipe }) => {
                    self.saving = false;
                    self.history.mark_saved(&recipe);
                    self.save_dialog = None;
                    self.error.clear();
                    self.notice = format!(
                        "COPY SAVED · {} × {} · {}",
                        size[0],
                        size[1],
                        display_path(&path)
                    );
                    if self.save_then_leave {
                        self.save_then_leave = false;
                        self.completed = self.leave.take();
                        self.confirm_leave = false;
                        self.saved_output_overwrite = None;
                    } else if let Some(overwrite) = self.saved_output_overwrite.take() {
                        self.completed = Some(EditorEvent::Saved { path, overwrite });
                    }
                }
                Err(error) => {
                    self.saving = false;
                    self.save_then_leave = false;
                    self.error = error;
                    self.notice = "Edits retained; no original overwritten".into();
                }
            }
        }
        if !self.worker.stopping()
            && !self.saving
            && !self.loading
            && (!self.rendering || self.drawing.is_empty())
            && self.render_due.is_some_and(|at| Instant::now() >= at)
        {
            self.render_due = None;
            if let Some(source) = &self.source {
                let recipe = match self.preview_recipe() {
                    Ok(recipe) => recipe,
                    Err(error) => {
                        self.error = error;
                        return;
                    }
                };
                match recipe.output_size(source.size()) {
                    Ok(size) => {
                        self.output_size = size;
                        self.render_recipe = recipe.clone();
                        match self.worker.submit(Job::Preview {
                            source: source.clone(),
                            recipe,
                        }) {
                            Ok(id) => {
                                self.request = id;
                                self.rendering = true;
                            }
                            Err(error) => {
                                self.rendering = false;
                                self.error = error;
                            }
                        }
                    }
                    Err(e) => self.error = e,
                }
            }
        }
        if self.loading
            || self.rendering
            || self.applying_gesture
            || self.saving
            || self.render_due.is_some()
            || self.pending_thumb_key.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
    pub fn request_open(&mut self, path: PathBuf) {
        self.request_leave(EditorEvent::Open(path));
    }
    pub fn request_workspace(&mut self, workspace: crate::viewer::workspace::Workspace) {
        self.request_leave(EditorEvent::Workspace(workspace));
    }
    pub fn request_navigation(&mut self, path: PathBuf) {
        self.request_leave(EditorEvent::Navigate(path));
    }
    /// Called only after the old worker has joined and the leave decision was
    /// accepted. A tool selection survives; the old file's recipe never does.
    pub fn reopen_for_navigation(
        &self,
        ctx: &egui::Context,
        path: PathBuf,
        orientation: focusview_edit::Orientation,
    ) -> Self {
        let mut next = Self::new(ctx, path, orientation);
        next.tab = self.tab;
        next
    }
    /// Wait for the immutable source before asking the viewer for a destination.
    pub(crate) fn queue_native_export(&mut self, command: ExportCommand) {
        if !self.tools_blocked() {
            self.export_when_loaded = Some(command);
        }
    }
    pub(crate) fn for_viewer_export(
        ctx: &egui::Context,
        path: PathBuf,
        orientation: focusview_edit::Orientation,
    ) -> Self {
        let mut editor = Self::new(ctx, path, orientation);
        editor.viewer_export = true;
        editor
    }
    pub(crate) fn viewer_export(&self) -> bool {
        self.viewer_export
    }
    pub(crate) fn take_export_error(&mut self) -> String {
        std::mem::take(&mut self.error)
    }
    fn advance_native_export(&mut self) {
        if !self.loading
            && !self.tools_blocked()
            && self.completed.is_none()
            && let Some(command) = self.export_when_loaded.take()
        {
            match command {
                ExportCommand::SaveCopy => self.open_save(),
                ExportCommand::Copy => self.request_native_save_as(),
                ExportCommand::Resize => self.request_resize_copy(),
            }
        }
    }
    /// Drive the same export/retry/close lifecycle above the normal viewer stage.
    pub(crate) fn viewer_export_ui(&mut self, ctx: &egui::Context) -> Option<EditorEvent> {
        if let Some(event) = self.maintain(ctx) {
            return Some(event);
        }
        if self.leaving() {
            return None;
        }
        self.advance_native_export();
        self.resize_copy_ui(ctx);
        self.save_ui(ctx);
        self.leave_ui(ctx);
        if self.completed.is_none() && !self.loading && !self.tools_blocked() {
            self.request_leave(EditorEvent::Exit);
        }
        if self.leaving() {
            self.finish_leave(ctx)
        } else {
            self.completed.take()
        }
    }
    pub fn tools_blocked(&self) -> bool {
        self.confirm_leave
            || self.applying_gesture
            || self.confirm_overwrite
            || self.save_dialog.is_some()
            || self.resize_dialog.is_some()
            || self.saving
            || self.generating_pixels()
            || self.leaving()
    }
    /// A committed, valid recipe including the current adjustment draft, anchored
    /// to the immutable loaded bytes. Incomplete gestures/crops are never inputs.
    pub fn model_input(&self) -> Option<crate::model_input::ModelInput> {
        if self.loading
            || self.tools_blocked()
            || self.external_change
            || self.crop_enabled
            || !self.drawing.is_empty()
        {
            return None;
        }
        let source = self.source.as_ref()?;
        let recipe = self.effective();
        recipe.output_size(source.size()).ok()?;
        Some(crate::model_input::ModelInput {
            path: source.path.clone(),
            edits: Some(focusview_edit::InputEdits::Snapshot {
                orientation: source.orientation,
                recipe,
                source_sha256: source.sha256,
            }),
        })
    }
    fn request_leave(&mut self, event: EditorEvent) {
        if self.confirm_overwrite {
            return;
        }
        self.resize_dialog = None;
        self.erase_tool.reset();
        self.super_resolution.cancel();
        self.export_when_loaded = None;
        if self.leaving() {
            if matches!(event, EditorEvent::Quit) {
                self.completed = Some(event);
            }
            return;
        }
        self.leave_focus |= !self.confirm_leave;
        if self.saving {
            self.leave = Some(event);
            self.confirm_leave = true;
            return;
        }
        if self.dirty() {
            self.leave = Some(event);
            self.confirm_leave = true;
        } else {
            self.worker.cancel();
            self.completed = Some(event);
        }
    }
    fn export_ready(&mut self) -> bool {
        if self.source.is_none() || self.loading || self.saving {
            return false;
        }
        if !self.drawing.is_empty() {
            self.error = "Finish the drawing gesture before saving.".into();
            return false;
        }
        if self.crop_enabled {
            self.error = "Apply or cancel the pending crop before saving.".into();
            return false;
        }
        true
    }
    fn open_save(&mut self) {
        if !self.export_ready() {
            return;
        }
        self.commit_draft();
        self.command_status = None;
        let source = self.source.as_ref().unwrap();
        let stem = source
            .path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let path = source.path.with_file_name(format!("{stem}_edited.png"));
        self.save_dialog = Some(SaveDialog {
            focus: true,
            path: display_path(&path),
            format: ExportFormat::Png,
            quality: 95,
            matte: [255; 3],
            allow_changed: false,
            resize: None,
        });
        self.saved_output_overwrite = Some(false);
    }
    #[cfg(test)]
    pub fn ui(&mut self, ui: &mut Ui, neighbors: [Option<PathBuf>; 2]) -> Option<EditorEvent> {
        let frame = self.begin_ui(ui, neighbors, true);
        self.finish_ui(ui, frame, None)
    }
    /// Lay out contextual controls before the host's Explorer/Info panels.
    /// The editor remains retained so every intervening selection is guarded.
    pub fn begin_ui(
        &mut self,
        ui: &mut Ui,
        neighbors: [Option<PathBuf>; 2],
        keyboard_available: bool,
    ) -> EditorFrame {
        let ctx = ui.ctx().clone();
        if let Some(event) = self.maintain(&ctx) {
            return EditorFrame::Finished(Some(event));
        }
        if self.leaving() {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(BG))
                .show(ui, |ui| {
                    ui.label("Finishing editor work…");
                });
            return EditorFrame::Finished(None);
        }
        self.advance_native_export();
        let modal = !keyboard_available
            || !ui.is_enabled()
            || self.confirm_leave
            || self.applying_gesture
            || self.confirm_overwrite
            || self.save_dialog.is_some()
            || self.resize_dialog.is_some()
            || ctx.memory(|m| m.top_modal_layer().is_some());
        if !modal
            && self.generating_pixels()
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.erase_tool.cancel();
            self.super_resolution.cancel();
        }
        if !modal
            && !self.saving
            && !self.generating_pixels()
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(&ctx)
        {
            let pressed = |key, modifiers| {
                ctx.input(|i| crate::viewer_shortcuts::pressed(&i.events, key, modifiers))
            };
            let ctrl = egui::Modifiers::CTRL;
            let plain = egui::Modifiers::NONE;
            let ctrl_shift = ctrl | egui::Modifiers::SHIFT;
            if pressed(Key::Z, ctrl) || pressed(Key::Z, ctrl_shift) {
                self.undo();
            }
            if pressed(Key::Y, ctrl) {
                self.redo();
            }
            if pressed(Key::S, ctrl) {
                self.open_save();
            } else if pressed(Key::S, ctrl_shift) {
                self.request_native_save_as();
            }
            if pressed(Key::Escape, plain) && self.compact_tools_open {
                self.compact_tools_open = false;
            } else if pressed(Key::Escape, plain) || pressed(Key::E, ctrl) {
                self.request_leave(EditorEvent::Exit);
            }
            let canvas_keys = !ctx.egui_wants_keyboard_input()
                || ctx.memory(|m| m.has_focus(egui::Id::new(CANVAS_ID)));
            if canvas_keys
                && pressed(Key::ArrowLeft, plain)
                && let Some(path) = neighbors[0].clone()
            {
                self.request_navigation(path);
            }
            if canvas_keys
                && pressed(Key::ArrowRight, plain)
                && let Some(path) = neighbors[1].clone()
            {
                self.request_navigation(path);
            }
        }
        if !modal && !self.saving && !self.generating_pixels() {
            let dropped =
                ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
            if let Some(path) = dropped {
                self.request_leave(EditorEvent::Open(path));
            }
        }
        let blocked = self.tools_blocked();
        self.docked = ui.available_width() >= 700.;
        if self.docked {
            self.docked_workspace(ui, blocked);
        } else {
            self.toolbar(ui, blocked);
            // The global accessible button height can exceed the old fixed footer.
            // Reserve the actual control row and each status line before the canvas.
            let small = ui.text_style_height(&egui::TextStyle::Small);
            let gap = ui.spacing().item_spacing.y;
            let controls = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&egui::TextStyle::Body));
            let narrow_status = ui.available_width() - 16. < 420.;
            let control_rows = if narrow_status { 2. } else { 1. };
            let status_height = 16.
                + control_rows * controls
                + (control_rows - 1.) * gap
                + gap
                + small
                + if self.error.is_empty() {
                    0.
                } else {
                    gap + small
                };
            egui::Panel::bottom("editor-status")
                .exact_size(status_height)
                .frame(egui::Frame::NONE.fill(PANEL).inner_margin(8.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "OUTPUT {} × {} PX · SDR / sRGB8",
                            self.output_size[0], self.output_size[1]
                        ));
                        if self.loading || self.rendering || self.saving {
                            ui.spinner();
                        }
                        if !narrow_status {
                            self.status_controls(ui, blocked, false);
                        }
                    });
                    if narrow_status {
                        ui.horizontal(|ui| self.status_controls(ui, blocked, true));
                    }
                    let (message, failed) = self
                        .command_status
                        .as_ref()
                        .map(|(message, failed)| (message.as_str(), *failed))
                        .unwrap_or((&self.notice, false));
                    crate::ui_fonts::request(ui.ctx(), message);
                    let text = RichText::new(message).small();
                    let text = if failed { text.color(ACCENT) } else { text };
                    crate::ui_accessibility::announce(ui.add(egui::Label::new(text).truncate()))
                        .on_hover_text(message);
                    if !self.error.is_empty() {
                        crate::ui_accessibility::announce(
                            ui.add(
                                egui::Label::new(RichText::new(&self.error).color(ACCENT).small())
                                    .truncate(),
                            ),
                        )
                        .on_hover_text(&self.error);
                    }
                });
            let compact_tools = ui.available_width() < 700.;
            if !compact_tools {
                self.tool_panel(ui, blocked);
            }
        }
        EditorFrame::Canvas {
            blocked,
            compact_tools: !self.docked && ui.available_width() < 700.,
        }
    }
    pub(crate) fn finish_ui(
        &mut self,
        ui: &mut Ui,
        frame: EditorFrame,
        entry_preview: Option<EntryPreview>,
    ) -> Option<EditorEvent> {
        let (blocked, compact_tools) = match frame {
            EditorFrame::Finished(event) => return event,
            EditorFrame::Canvas {
                blocked,
                compact_tools,
            } => (blocked, compact_tools),
        };
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| self.canvas(ui, blocked, entry_preview));
        if compact_tools {
            self.tool_window(&ctx, blocked);
        }
        self.resize_copy_ui(&ctx);
        self.save_ui(&ctx);
        self.overwrite_ui(&ctx);
        self.leave_ui(&ctx);
        if self.leaving() {
            self.finish_leave(&ctx)
        } else {
            self.completed.take()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erase_explanation_keeps_the_canvas_and_dock_widths_at_narrow_editor_sizes() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
        let mut editor = editor();
        for width in [748., 1139.] {
            for tab in [Tab::Geometry, Tab::Erase, Tab::Adjust] {
                editor.select_tab(tab);
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 470.))),
                        ..Default::default()
                    },
                    |ui| {
                        editor.ui(ui, [None, None]);
                    },
                );
                output.textures_delta.clear();
                assert_eq!(editor.canvas_bounds().unwrap().right(), width - 320.);
            }
        }
    }

    #[test]
    fn native_copy_review_tab_cycle_never_focuses_background_regions_or_editor_controls() {
        let mut editor = editor();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
        editor.open_save();
        let frame = |editor: &mut EditorScreen, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 580.))),
                    ..Default::default()
                },
                |ui| {
                    editor.ui(ui, [None, None]);
                },
            );
            out.textures_delta.clear();
            out
        };
        frame(&mut editor, vec![]);
        frame(&mut editor, vec![]);
        for modifiers in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
            let mut seen = std::collections::HashSet::new();
            for _ in 0..24 {
                let out = frame(
                    &mut editor,
                    vec![egui::Event::Key {
                        key: Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                );
                let tree = out.platform_output.accesskit_update.as_ref().unwrap();
                let (_, node) = tree
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == tree.focus)
                    .expect("Tab must focus an exposed dialog control");
                let label = node.label().unwrap_or_default();
                assert!(
                    matches!(
                        label,
                        "EXPORT FILENAME"
                            | "CHOOSE FILE…"
                            | "Export the loaded snapshot even if the source changed externally"
                            | "EXPORT COPY"
                            | "CANCEL"
                    ) || node.role() == egui::accesskit::Role::ComboBox,
                    "Tab escaped copy review: role={:?}, label={label:?}",
                    node.role()
                );
                seen.insert(label.to_owned());
                assert!(editor.save_dialog.is_some() && !editor.saving);
                frame(
                    &mut editor,
                    vec![egui::Event::Key {
                        key: Key::Tab,
                        physical_key: None,
                        pressed: false,
                        repeat: false,
                        modifiers,
                    }],
                );
            }
            assert!(
                seen.contains("EXPORT FILENAME")
                    && seen.contains("EXPORT COPY")
                    && seen.contains("CANCEL"),
                "Seen focus labels: {seen:?}"
            );
        }
        frame(
            &mut editor,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(editor.save_dialog.is_none() && !editor.saving && editor.completed.is_none());
    }
    #[test]
    fn unsaved_modal_initial_focus_and_escape_preserve_the_edit_and_cancel_leaving() {
        let mut editor = editor();
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
        ctx.enable_accesskit();
        editor.geometry(Geometry::Clockwise, "Rotate");
        let recipe = editor.effective();
        let frame = |editor: &mut EditorScreen, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    editor.ui(ui, [None, None]);
                },
            );
            out.textures_delta.clear();
            out
        };
        let out = frame(
            &mut editor,
            vec![egui::Event::Key {
                key: Key::E,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
        );
        assert!(editor.confirm_leave && matches!(editor.leave, Some(EditorEvent::Exit)));
        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
        let (_, focused) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        assert_eq!(focused.label(), Some("CANCEL"));
        frame(
            &mut editor,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!editor.confirm_leave && editor.leave.is_none() && editor.completed.is_none());
        assert_eq!(editor.effective(), recipe);
        assert!(editor.dirty());

        let pointer = |pressed| egui::Event::PointerButton {
            pos: pos2(20., 20.),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut editor, vec![pointer(true)]);
        editor.request_leave(EditorEvent::Exit);
        frame(&mut editor, vec![pointer(false)]);
        let out = frame(&mut editor, vec![]);
        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
        let (_, focused) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        assert_eq!(focused.label(), Some("CANCEL"));
    }
    #[test]
    fn fast_ctrl_s_uses_keydown_modifiers_and_opens_the_guarded_copy_dialog() {
        let mut editor = editor();
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
        let key = |pressed| egui::Event::Key {
            key: Key::S,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                    key(true),
                    key(false),
                    egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                ],
                ..Default::default()
            },
            |ui| {
                editor.ui(ui, [None, None]);
            },
        );
        out.textures_delta.clear();
        assert!(editor.save_dialog.is_some());
        assert!(
            !editor.saving,
            "the shortcut must only open review, never publish without a destination confirmation"
        );
    }
    #[test]
    fn a_pending_stroke_cannot_be_silently_omitted_from_a_saved_copy() {
        let mut editor = editor();
        let recipe = editor.effective();
        editor.drawing = vec![[0.1, 0.2], [0.7, 0.8]];
        editor.open_save();
        assert!(editor.save_dialog.is_none() && !editor.saving);
        assert!(editor.error.contains("drawing gesture"));
        assert_eq!(editor.effective(), recipe);
        assert_eq!(editor.drawing.len(), 2);
    }

    fn editor() -> EditorScreen {
        let path = std::env::temp_dir().join("focusview-model-input-test-absent.png");
        let mut editor =
            EditorScreen::new(&egui::Context::default(), path.clone(), Default::default());
        editor.worker.cancel();
        editor.loading = false;
        editor.source = Some(Arc::new(EditSource {
            path,
            sha256: [23; 32],
            pixels: image::RgbaImage::new(6, 4),
            orientation: Default::default(),
        }));
        editor
    }
    #[test]
    fn captured_model_input_is_immutable_includes_draft_and_validates_geometry() {
        let mut editor = editor();
        editor.geometry(Geometry::Clockwise, "Rotate");
        editor.draft.exposure = 0.75;
        let captured = editor.model_input().unwrap();
        let focusview_edit::InputEdits::Snapshot {
            recipe,
            source_sha256,
            orientation,
        } = captured.edits.as_ref().unwrap()
        else {
            panic!("editor inputs must always retain a source-digest snapshot");
        };
        assert_eq!(*source_sha256, [23; 32]);
        assert!(orientation.is_identity());
        assert_eq!(recipe.output_size([6, 4]).unwrap(), [4, 6]);
        assert_eq!(recipe.adjustments.exposure, 0.75);
        editor.undo();
        assert_ne!(editor.model_input().unwrap(), captured);
        assert_eq!(recipe.adjustments.exposure, 0.75);
        editor.history.current.geometry.push(Geometry::Crop {
            x: 90,
            y: 0,
            width: 1,
            height: 1,
        });
        assert!(editor.model_input().is_none());
    }
    #[test]
    fn model_snapshot_retains_viewer_base_separately_from_the_entire_user_recipe() {
        let mut editor = editor();
        let source = Arc::get_mut(editor.source.as_mut().unwrap()).unwrap();
        source.orientation = focusview_edit::Orientation::from_parts(1, true);
        source.pixels = image::RgbaImage::new(4, 6);
        for _ in 0..64 {
            editor.geometry(Geometry::FlipHorizontal, "Flip");
        }
        let captured = editor.model_input().unwrap();
        let focusview_edit::InputEdits::Snapshot {
            recipe,
            source_sha256,
            orientation,
        } = captured.edits.unwrap()
        else {
            panic!("editor recipes always require their original source SHA");
        };
        assert_eq!(source_sha256, [23; 32]);
        assert_eq!(
            orientation,
            focusview_edit::Orientation::from_parts(1, true)
        );
        assert_eq!(recipe.geometry.len(), 64);
        assert_eq!(recipe.output_size([4, 6]).unwrap(), [4, 6]);
        let rendered = focusview_edit::InputEdits::Snapshot {
            recipe,
            source_sha256,
            orientation,
        }
        .render_owned(image::RgbaImage::new(6, 4), || false)
        .unwrap();
        assert_eq!(rendered.dimensions(), (4, 6));
    }
    #[test]
    fn pending_gestures_crop_and_external_changes_are_not_model_inputs() {
        let mut editor = editor();
        assert!(editor.model_input().is_some());
        editor.crop_enabled = true;
        assert!(editor.model_input().is_none());
        editor.crop_enabled = false;
        editor.drawing = vec![[0., 0.]];
        assert!(editor.model_input().is_none());
        editor.drawing.clear();
        editor.external_change = true;
        assert!(editor.model_input().is_none());
    }
    #[test]
    fn generated_copy_open_keeps_dirty_editor_until_the_existing_guard_resolves() {
        let mut editor = editor();
        editor.geometry(Geometry::Clockwise, "Rotate");
        editor.request_open(std::env::temp_dir().join("generated-copy.png"));
        assert!(editor.confirm_leave && editor.completed.is_none());
        assert!(matches!(editor.leave, Some(EditorEvent::Open(_))));
        assert!(editor.model_input().is_none());
        assert_eq!(editor.effective().output_size([6, 4]).unwrap(), [4, 6]);
        let mut clean = self::editor();
        clean.request_open(std::env::temp_dir().join("generated-copy.png"));
        assert!(!clean.confirm_leave);
        assert!(matches!(clean.completed, Some(EditorEvent::Open(_))));
    }
}
