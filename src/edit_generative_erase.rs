//! The editor owns the mask and commit; the local service owns inference.
use super::erase_overlay::Overlay;
use super::generated::{ModelCard, ModelPresence, model_note, structural_snapshot, tool_toggle};
use super::*;
use crate::ui_accessibility::{announce, focus_visible};
use focusview_erase::{Command, Output, Service, Stage};
use focusview_matte::{MAX_POINTS, MAX_STROKES, Point, erase::Stroke as MaskStroke};

const MODEL: ModelCard = ModelCard {
    artifact: focusview_models::ERASE,
    group: "lama",
    title: "OpenCV LaMa inpainting",
    license: "Apache-2.0",
    source: "https://huggingface.co/opencv/inpainting_lama",
    source_label: "View OpenCV LaMa model source",
    action_label: "Install or remove local generative erase model",
    verification: "Its pinned SHA-256 will be verified before first use.",
};

pub(super) struct EraseTool {
    service: Option<Service>,
    id: u64,
    request: Option<(u64, Recipe)>,
    cancelled: bool,
    strokes: Vec<MaskStroke>,
    drawing: Option<MaskStroke>,
    overlay: Overlay,
    brush: f32,
    automatic: bool,
    status: String,
    presence: ModelPresence,
}

impl Default for EraseTool {
    fn default() -> Self {
        Self {
            service: None,
            id: 0,
            request: None,
            cancelled: false,
            strokes: Vec::new(),
            drawing: None,
            overlay: Overlay::default(),
            brush: 6.,
            automatic: false,
            status: String::new(),
            presence: ModelPresence::default(),
        }
    }
}

impl EraseTool {
    pub(super) fn running(&self) -> bool {
        self.request.is_some()
    }

    pub(super) fn reset(&mut self) {
        self.cancel();
        self.strokes.clear();
        self.drawing = None;
        self.overlay = Overlay::default();
        self.status.clear();
    }

    pub(super) fn cancel(&mut self) {
        if self.running()
            && let Some(service) = &self.service
        {
            self.cancelled = true;
            service.cancel();
        }
    }

    pub(super) fn stop(&mut self) -> bool {
        self.reset();
        let Some(service) = &mut self.service else {
            return true;
        };
        service.request_stop();
        if !service.is_finished() {
            return false;
        }
        let _ = service.finish();
        self.service = None;
        self.request = None;
        true
    }

    fn submit(
        &mut self,
        input: crate::model_input::ModelInput,
        current: Recipe,
    ) -> Result<(), String> {
        let (source, edits) = structural_snapshot(input)?;
        if self.service.is_none() {
            let root = crate::model_ui::private_root()?;
            self.service = Some(Service::start(root.join("lama"), root.join("onnx-1.24.4"))?);
        }
        let id = self
            .id
            .checked_add(1)
            .ok_or("Erase request sequence exhausted.")?;
        self.service.as_mut().expect("service available").submit(
            id,
            Command::ApplyEdited {
                source,
                edits,
                strokes: self.strokes.clone(),
            },
        )?;
        self.id = id;
        self.cancelled = false;
        self.request = Some((id, current));
        self.status.clear();
        Ok(())
    }

    fn poll(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<(Recipe, Result<focusview_erase::Erased, String>)> {
        if self.running() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        let event = self.service.as_mut()?.poll()?;
        if event.fatal {
            // A fatal event ends the worker. A future request can open a fresh service.
            self.service.take();
        }
        let (id, recipe) = self.request.take()?;
        if event.id != id {
            return None;
        }
        if self.cancelled {
            self.status = "Local erase canceled.".into();
            return None;
        }
        let result = event.result.and_then(|output| match output {
            Output::Applied(image) => Ok(image),
            _ => Err("Unexpected local erase result.".into()),
        });
        Some((recipe, result))
    }

    fn push(&mut self, stroke: MaskStroke) -> bool {
        let points = self
            .strokes
            .iter()
            .map(|stroke| stroke.points.len())
            .sum::<usize>();
        if self.strokes.len() >= MAX_STROKES || points + stroke.points.len() > MAX_POINTS {
            self.status = "Brush limit reached. Apply or reset the selection.".into();
            return false;
        }
        self.strokes.push(stroke);
        self.overlay.invalidate();
        self.status.clear();
        true
    }

    fn draw(&mut self, ui: &Ui, response: &egui::Response, rect: Rect, visible: Rect) -> bool {
        let radius = self.brush / 200.;
        let to_point = |p: Pos2| Point {
            x: ((p.x - rect.left()) / rect.width()).clamp(0., 1.),
            y: ((p.y - rect.top()) / rect.height()).clamp(0., 1.),
        };
        let ctx = ui.ctx();
        let valid_start = |p| visible.contains(p) && ctx.layer_id_at(p) == Some(response.layer_id);
        let mut added = false;
        if self.drawing.is_none() {
            for packet in ui.input(|input| super::stroke_input::packets(&input.events, rect, 1)) {
                if valid_start(packet.start) {
                    added |= self.push(MaskStroke {
                        radius,
                        points: packet
                            .points
                            .into_iter()
                            .map(|[x, y]| Point { x, y })
                            .collect(),
                    });
                }
            }
            if !added
                && (response.drag_started() || response.is_pointer_button_down_on())
                && let Some(start) = ui.input(|input| input.pointer.press_origin())
                && valid_start(start)
            {
                self.drawing = Some(MaskStroke {
                    radius,
                    points: vec![to_point(start)],
                });
                self.overlay.invalidate();
            }
        }
        if let Some(stroke) = &mut self.drawing
            && let Some(p) = response.interact_pointer_pos()
            && (response.dragged() || response.drag_stopped())
        {
            let point = to_point(p);
            if stroke.points.len() < 2048
                && stroke
                    .points
                    .last()
                    .is_none_or(|last| (last.x - point.x).abs() + (last.y - point.y).abs() > 0.001)
            {
                stroke.points.push(point);
                self.overlay.invalidate();
            }
        }
        if !ui.input(|input| input.pointer.primary_down())
            && let Some(stroke) = self.drawing.take()
        {
            self.overlay.invalidate();
            if response.drag_stopped() || response.clicked() {
                added |= self.push(stroke);
            }
        }
        added
    }

    pub(super) fn brush_percent(&self) -> f32 {
        self.brush
    }

    fn paint(&mut self, ui: &Ui, rect: Rect, visible: Rect) {
        self.overlay
            .show(ui, rect, visible, self.strokes.iter().chain(&self.drawing));
    }
}

impl EditorScreen {
    pub(super) fn select_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.erase_tool.reset();
            self.tab = tab;
        }
        self.original_view = false;
    }

    fn apply_local_erase(&mut self) {
        let Some(input) = self.model_input() else {
            self.erase_tool.status = "Wait for the current edit, then apply the selection.".into();
            return;
        };
        let current = self.effective();
        if let Err(error) = self.erase_tool.submit(input, current) {
            self.erase_tool.status = error;
        }
    }

    pub(super) fn poll_local_erase(&mut self, ctx: &egui::Context) {
        let Some((previous, result)) = self.erase_tool.poll(ctx) else {
            return;
        };
        if self.tab != Tab::Erase
            || self.external_change
            || self.leaving()
            || previous != self.effective()
        {
            self.erase_tool.reset();
            return;
        }
        match result.and_then(|image| {
            let mut next_base = previous;
            if !next_base.strokes.is_empty() && !self.erase_tool.strokes.is_empty() {
                next_base.strokes =
                    filter_markup_outside_erase_mask(&next_base.strokes, &self.erase_tool.strokes);
            }
            self.accept_generated_pixels(next_base, image.size, image.rgba, "Generative erase")
        }) {
            Ok(()) => {
                self.erase_tool.status =
                    "Erase applied to the edit session. Use editor Undo to restore it, or save when ready.".into();
            }
            Err(error) => self.erase_tool.status = error,
        }
    }

    pub(super) fn erase_canvas(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        rect: Rect,
        visible: Rect,
    ) {
        if !self.erase_tool.running()
            && self.erase_tool.draw(ui, response, rect, visible)
            && self.erase_tool.automatic
            && self.erase_tool.presence.get(&MODEL)
        {
            self.apply_local_erase();
        }
    }

    pub(super) fn paint_erase_mask(&mut self, ui: &Ui, rect: Rect, visible: Rect) {
        if self.tab == Tab::Erase && !self.original_view {
            self.erase_tool.paint(ui, rect, visible);
        }
    }

    pub(super) fn local_erase_controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 10.;
        super::controls::colored_section(ui, "GENERATIVE ERASE", ACCENT);
        ui.add(
            egui::Label::new(
                RichText::new("Paint over a distraction, then let an optional local model reconstruct the selected area. Your photo stays on this PC.")
                    .size(11.)
                    .color(crate::ui_chrome::TEXT_SECONDARY),
            )
            .wrap(),
        );
        let running = self.erase_tool.running();
        let has_mask = !self.erase_tool.strokes.is_empty();
        let present = self.erase_tool.presence.get(&MODEL);
        ui.add_enabled_ui(!running, |ui| {
            if MODEL.show(ui, present) {
                self.completed = Some(EditorEvent::EraseModels);
            }
            super::controls::hairline_slider(
                ui,
                &mut self.erase_tool.brush,
                0.5..=25.,
                6.0,
                "Brush size",
                "Generative erase brush size",
                0.5,
                super::controls::SliderFormat::DecimalPercent,
            );
            ui.label(
                RichText::new("Apply after each stroke")
                    .size(11.5)
                    .color(crate::ui_chrome::TEXT_SECONDARY),
            );
            tool_toggle(
                ui,
                &mut self.erase_tool.automatic,
                "Apply generative erase after each stroke",
                "Manual",
                "Automatic",
            );
            egui::Frame::NONE
                .fill(crate::ui_chrome::ACCENT_SURFACE)
                .stroke(Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE))
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        let (dot, _) = ui.allocate_exact_size(vec2(12., 12.), Sense::hover());
                        ui.painter().circle(
                            dot.center(),
                            5.0,
                            Color32::from_rgba_unmultiplied(217, 107, 39, 89),
                            Stroke::new(1., ACCENT),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(concat!(
                                    "Warm overlay = pending selection only. ",
                                    "Your image is unchanged until you choose Erase selection."
                                ))
                                .size(10.5)
                                .color(CREAM),
                            )
                            .wrap(),
                        );
                    });
                });
            if full_button(
                ui,
                ui.available_width(),
                "Erase selection",
                has_mask && present,
            ) {
                self.apply_local_erase();
            }
        });
        let width = ((ui.available_width() - 12.) / 3.).max(1.);
        egui::Grid::new("local-erase-actions")
            .min_col_width(width)
            .spacing(vec2(6., 0.))
            .show(ui, |ui| {
                if erase_action(
                    ui,
                    "Undo brush",
                    "Undo latest generative erase brush stroke",
                    has_mask && !running,
                ) {
                    self.erase_tool.strokes.pop();
                    self.erase_tool.overlay.invalidate();
                }
                if erase_action(
                    ui,
                    "Reset mask",
                    "Reset generative erase selection",
                    has_mask && !running,
                ) {
                    self.erase_tool.reset();
                }
                if erase_action(
                    ui,
                    "Cancel",
                    "Cancel local generative erase operation",
                    running,
                ) {
                    self.erase_tool.cancel();
                }
                ui.end_row();
            });
        let stage = self.erase_tool.service.as_ref().and_then(Service::progress);
        let status = if running {
            super::controls::indeterminate_progress(ui, "Local generative erase progress");
            match stage {
                Some(Stage::Inpainting) => {
                    "Reconstructing the selected area locally. The source file remains untouched…"
                }
                Some(Stage::Composing) => "Composing the result…",
                _ => "Verifying the model before local inference…",
            }
        } else if !self.erase_tool.status.is_empty() {
            &self.erase_tool.status
        } else if has_mask {
            announce(model_note(
                ui,
                format!(
                    "{} pending brush stroke(s). The orange mask has not changed your image.",
                    self.erase_tool.strokes.len()
                ),
            ));
            return;
        } else {
            "Paint on the image to make a selection. Nothing is saved automatically."
        };
        announce(model_note(ui, status));
    }
}

fn erase_action(ui: &mut Ui, label: &str, name: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        let response = focus_visible(ui.add_sized(vec2(60., 28.), egui::Button::new(label)));
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
        });
        response.clicked()
    })
    .inner
}
fn full_button(ui: &mut Ui, width: f32, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        focus_visible(ui.add_sized(vec2(width, 28.), egui::Button::new(label))).clicked()
    })
    .inner
}

fn filter_markup_outside_erase_mask(
    strokes: &[Markup],
    mask_strokes: &[MaskStroke],
) -> Vec<Markup> {
    strokes
        .iter()
        .filter(|markup| {
            let markup_half = markup.width_percent / 200.0;
            for mseg in markup.points.windows(2) {
                let mid = [
                    (mseg[0][0] + mseg[1][0]) * 0.5,
                    (mseg[0][1] + mseg[1][1]) * 0.5,
                ];
                if !markup.visible_at(mseg[0])
                    && !markup.visible_at(mseg[1])
                    && !markup.visible_at(mid)
                {
                    continue;
                }
                for erase in mask_strokes {
                    let threshold = erase.radius + markup_half;
                    if erase.points.len() == 1 {
                        let p = [erase.points[0].x, erase.points[0].y];
                        if focusview_edit::edit_pixels::point_segment_distance(p, mseg[0], mseg[1])
                            <= threshold
                        {
                            return false;
                        }
                    } else {
                        for eseg in erase.points.windows(2) {
                            let c = [eseg[0].x, eseg[0].y];
                            let d = [eseg[1].x, eseg[1].y];
                            if segments_within_radius(mseg[0], mseg[1], c, d, threshold) {
                                return false;
                            }
                        }
                    }
                }
            }
            true
        })
        .cloned()
        .collect()
}

fn segments_within_radius(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2], radius: f32) -> bool {
    if (0..2).any(|axis| {
        a[axis].min(b[axis]) > c[axis].max(d[axis]) + radius
            || c[axis].min(d[axis]) > a[axis].max(b[axis]) + radius
    }) {
        return false;
    }
    let cross = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    if cross(a, b, c) * cross(a, b, d) <= 0.0 && cross(c, d, a) * cross(c, d, b) <= 0.0 {
        return true;
    }
    use focusview_edit::edit_pixels::point_segment_distance;
    point_segment_distance(a, c, d)
        .min(point_segment_distance(b, c, d))
        .min(point_segment_distance(c, a, b))
        .min(point_segment_distance(d, a, b))
        <= radius
}
