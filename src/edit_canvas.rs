//! Editor image canvas: alpha checkerboard, pixel geometry, crop handles,
//! live Photoshop-style dual-stroke tool cursors, and non-destructive gestures.
use super::*;
use eframe::egui::epaint::PathShape;
use std::f32::consts::{PI, TAU};

const CURSOR_OUTER_COLOR: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 0xB8); // #000000B8
const CURSOR_INNER_COLOR: Color32 = Color32::from_rgba_premultiplied(0xEC, 0xEC, 0xEC, 0xEC); // #FFFFFFEC

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CanvasCursorState {
    DefaultOs,
    Grab,
    Grabbing,
    Brush { diameter: f32, rgb: [u8; 3] },
    Highlighter { diameter: f32, rgb: [u8; 3] },
    Eraser { diameter: f32 },
    Crosshair { arrow: bool, rgb: [u8; 3] },
}

pub(super) fn scaled_brush_diameter(image_rect: Rect, width_percent: f32) -> f32 {
    let min_side = image_rect.width().min(image_rect.height()).max(1.0);
    (min_side * (width_percent / 100.0)).clamp(6.0, 220.0)
}

fn paint_dual_path(painter: &egui::Painter, pts: Vec<Pos2>, closed: bool) {
    let outer = Stroke::new(2.5, CURSOR_OUTER_COLOR);
    let inner = Stroke::new(1.2, CURSOR_INNER_COLOR);
    if closed {
        painter.add(egui::Shape::Path(PathShape::closed_line(
            pts.clone(),
            outer,
        )));
        painter.add(egui::Shape::Path(PathShape::closed_line(pts, inner)));
    } else {
        painter.add(egui::Shape::Path(PathShape::line(pts.clone(), outer)));
        painter.add(egui::Shape::Path(PathShape::line(pts, inner)));
    }
}

fn paint_custom_canvas_cursor(painter: &egui::Painter, pos: Pos2, state: CanvasCursorState) {
    let outer = Stroke::new(2.5, CURSOR_OUTER_COLOR);
    let inner = Stroke::new(1.2, CURSOR_INNER_COLOR);
    match state {
        CanvasCursorState::DefaultOs | CanvasCursorState::Grab | CanvasCursorState::Grabbing => {}
        CanvasCursorState::Brush { diameter, rgb } => {
            let r = (diameter * 0.5).clamp(3.0, 110.0);
            painter.circle_stroke(pos, r, outer);
            painter.circle_stroke(pos, r, inner);
            if r >= 4.5 {
                painter.circle_stroke(
                    pos,
                    r - 1.25,
                    Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 175),
                    ),
                );
            }
            // Subtle 1.5 px high-contrast center dot.
            painter.circle_filled(pos, 1.45, CURSOR_OUTER_COLOR);
            painter.circle_filled(pos, 0.8, CURSOR_INNER_COLOR);
        }
        CanvasCursorState::Highlighter { diameter, rgb } => {
            let h = diameter.clamp(8.0, 220.0);
            let w = (h * 0.44).clamp(4.5, 96.0);
            let r = w * 0.5;
            let half_straight = ((h - w) * 0.5).max(1.5);
            let angle = -22.0_f32.to_radians();
            let (sin_a, cos_a) = angle.sin_cos();
            let rot = |lx: f32, ly: f32| -> Pos2 {
                pos + vec2(lx * cos_a - ly * sin_a, lx * sin_a + ly * cos_a)
            };
            let arc_steps = 8usize;
            let mut pts = Vec::with_capacity((arc_steps + 1) * 2);
            // Top cap (-PI..=0 around (0, -half_straight))
            for i in 0..=arc_steps {
                let a = -PI + PI * (i as f32 / arc_steps as f32);
                pts.push(rot(r * a.cos(), -half_straight + r * a.sin()));
            }
            // Bottom cap (0..=PI around (0, +half_straight))
            for i in 0..=arc_steps {
                let a = PI * (i as f32 / arc_steps as f32);
                pts.push(rot(r * a.cos(), half_straight + r * a.sin()));
            }
            painter.add(egui::Shape::Path(PathShape::convex_polygon(
                pts.clone(),
                Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 52),
                Stroke::NONE,
            )));
            paint_dual_path(painter, pts, true);
        }
        CanvasCursorState::Eraser { diameter } => {
            let r = (diameter * 0.5).clamp(3.0, 110.0);
            let dashes = if r >= 24.0 { 12usize } else { 8usize };
            let step_angle = TAU / dashes as f32;
            let sweep = step_angle * 0.58;
            for d in 0..dashes {
                let start = d as f32 * step_angle;
                let sub = 4usize;
                let arc: Vec<Pos2> = (0..=sub)
                    .map(|i| {
                        let a = start + sweep * (i as f32 / sub as f32);
                        pos + vec2(r * a.cos(), r * a.sin())
                    })
                    .collect();
                paint_dual_path(painter, arc, false);
            }
            // Tiny center cross (+) so Eraser is unmistakably distinct from Pen.
            let arm = (r * 0.35).clamp(2.2, 3.5);
            paint_dual_path(
                painter,
                vec![pos - vec2(arm, 0.0), pos + vec2(arm, 0.0)],
                false,
            );
            paint_dual_path(
                painter,
                vec![pos - vec2(0.0, arm), pos + vec2(0.0, arm)],
                false,
            );
        }
        CanvasCursorState::Crosshair { arrow, rgb } => {
            // Precision Photoshop crosshair (+) with an open 4 px center gap (±2.0 px).
            let gap = 2.0;
            let outer_arm = 10.5;
            for (a, b) in [
                (pos - vec2(outer_arm, 0.0), pos - vec2(gap, 0.0)),
                (pos + vec2(gap, 0.0), pos + vec2(outer_arm, 0.0)),
                (pos - vec2(0.0, outer_arm), pos - vec2(0.0, gap)),
                (pos + vec2(0.0, gap), pos + vec2(0.0, outer_arm)),
            ] {
                paint_dual_path(painter, vec![a, b], false);
            }
            if arrow {
                // Subtle tiny angled arrow indicator near bottom-right when Arrow is active.
                let tail = pos + vec2(4.5, 9.5);
                let tip = pos + vec2(10.5, 4.5);
                paint_dual_path(painter, vec![tail, tip], false);
                paint_dual_path(
                    painter,
                    vec![pos + vec2(6.8, 4.5), tip, pos + vec2(10.5, 8.2)],
                    false,
                );
                painter.circle_filled(
                    tip,
                    1.1,
                    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 220),
                );
            }
        }
    }
}

impl EditorScreen {
    pub(super) fn resolve_canvas_cursor(
        &self,
        blocked: bool,
        pan: bool,
        dragging: bool,
        in_canvas_bounds: bool,
        in_drawable_rect: bool,
        image_rect: Rect,
    ) -> CanvasCursorState {
        if blocked || self.loading {
            return CanvasCursorState::DefaultOs;
        }
        if pan {
            return if in_canvas_bounds || dragging {
                if dragging {
                    CanvasCursorState::Grabbing
                } else {
                    CanvasCursorState::Grab
                }
            } else {
                CanvasCursorState::DefaultOs
            };
        }
        if self.original_view || !in_drawable_rect {
            return CanvasCursorState::DefaultOs;
        }
        match self.tab {
            Tab::Erase => CanvasCursorState::Eraser {
                diameter: scaled_brush_diameter(image_rect, self.erase_tool.brush_percent()),
            },
            Tab::Markup => {
                if self.eraser {
                    CanvasCursorState::Eraser {
                        diameter: scaled_brush_diameter(image_rect, self.thickness),
                    }
                } else {
                    match self.tool {
                        MarkupTool::Pen | MarkupTool::Pencil => CanvasCursorState::Brush {
                            diameter: scaled_brush_diameter(image_rect, self.thickness),
                            rgb: self.color,
                        },
                        MarkupTool::Highlighter => CanvasCursorState::Highlighter {
                            diameter: scaled_brush_diameter(image_rect, self.thickness),
                            rgb: self.color,
                        },
                        MarkupTool::Line => CanvasCursorState::Crosshair {
                            arrow: false,
                            rgb: self.color,
                        },
                        MarkupTool::Arrow => CanvasCursorState::Crosshair {
                            arrow: true,
                            rgb: self.color,
                        },
                    }
                }
            }
            _ => CanvasCursorState::DefaultOs,
        }
    }
    fn erase_annotations(&mut self, paths: Vec<Vec<[f32; 2]>>) {
        if paths.is_empty() {
            return;
        }
        match self.worker.submit(Job::EraseMarkup {
            recipe: self.effective(),
            paths,
            width_percent: self.thickness,
        }) {
            Ok(id) => {
                self.request = id;
                self.applying_gesture = true;
                self.rendering = false;
                self.render_due = None;
                self.error.clear();
            }
            Err(error) => self.error = error,
        }
    }
}

fn drag_crop_bounds(
    before: [f32; 4],
    origin: [f32; 2],
    p: [f32; 2],
    handle: u8,
    output_size: [u32; 2],
    aspect: Option<f32>,
) -> Option<[f32; 4]> {
    let dx = p[0] - origin[0];
    let dy = p[1] - origin[1];
    let minw = 1.0 / output_size[0].max(1) as f32;
    let minh = 1.0 / output_size[1].max(1) as f32;
    if handle == 16 {
        let dx = dx.clamp(-before[0], 1.0 - before[2]);
        let dy = dy.clamp(-before[1], 1.0 - before[3]);
        let c = [
            before[0] + dx,
            before[1] + dy,
            before[2] + dx,
            before[3] + dy,
        ];
        return (c[2] - c[0] >= minw && c[3] - c[1] >= minh).then_some(c);
    }

    if let Some(aspect) = aspect.filter(|a| a.is_finite() && *a > 0.0) {
        let ratio = aspect * output_size[1].max(1) as f32 / output_size[0].max(1) as f32;
        if !ratio.is_finite() || ratio <= 0.0 {
            return None;
        }
        let min_norm_w = minw.max(minh * ratio);
        let min_norm_h = min_norm_w / ratio;
        let c = if handle == 0 {
            let (ax, ay) = (origin[0], origin[1]);
            let sx = if p[0] >= ax { 1.0 } else { -1.0 };
            let sy = if p[1] >= ay { 1.0 } else { -1.0 };
            let max_w = if sx > 0.0 { 1.0 - ax } else { ax };
            let max_h = if sy > 0.0 { 1.0 - ay } else { ay };
            let cap_w = max_w.min(max_h * ratio);
            if cap_w < min_norm_w {
                return None;
            }
            let want_w = (p[0] - ax).abs().max((p[1] - ay).abs() * ratio);
            let w = want_w.clamp(min_norm_w, cap_w);
            let h = w / ratio;
            let (l, r) = if sx > 0.0 { (ax, ax + w) } else { (ax - w, ax) };
            let (t, b) = if sy > 0.0 { (ay, ay + h) } else { (ay - h, ay) };
            [l, t, r, b]
        } else if (handle & 3) != 0 && (handle & 12) != 0 {
            let (ax, sx, max_w, raw_w) = if handle & 1 != 0 {
                (
                    before[2],
                    -1.0_f32,
                    before[2],
                    (before[2] - (before[0] + dx)).max(0.0),
                )
            } else {
                (
                    before[0],
                    1.0_f32,
                    1.0 - before[0],
                    ((before[2] + dx) - before[0]).max(0.0),
                )
            };
            let (ay, sy, max_h, raw_h) = if handle & 4 != 0 {
                (
                    before[3],
                    -1.0_f32,
                    before[3],
                    (before[3] - (before[1] + dy)).max(0.0),
                )
            } else {
                (
                    before[1],
                    1.0_f32,
                    1.0 - before[1],
                    ((before[3] + dy) - before[1]).max(0.0),
                )
            };
            let cap_w = max_w.min(max_h * ratio);
            if cap_w < min_norm_w {
                return None;
            }
            let want_w = if (dx.abs() / ratio.max(1e-4)) >= dy.abs() {
                raw_w
            } else {
                raw_h * ratio
            };
            let w = want_w.clamp(min_norm_w, cap_w);
            let h = w / ratio;
            let (l, r) = if sx > 0.0 { (ax, ax + w) } else { (ax - w, ax) };
            let (t, b) = if sy > 0.0 { (ay, ay + h) } else { (ay - h, ay) };
            [l, t, r, b]
        } else if (handle & 3) != 0 {
            let cy = (before[1] + before[3]) * 0.5;
            let (ax, left_handle, max_w, raw_w) = if handle & 1 != 0 {
                (
                    before[2],
                    true,
                    before[2],
                    (before[2] - (before[0] + dx)).max(0.0),
                )
            } else {
                (
                    before[0],
                    false,
                    1.0 - before[0],
                    ((before[2] + dx) - before[0]).max(0.0),
                )
            };
            let cap_w = max_w.min(ratio);
            if cap_w < min_norm_w {
                return None;
            }
            let w = raw_w.clamp(min_norm_w, cap_w);
            let h = (w / ratio).min(1.0);
            let t = (cy - h * 0.5).clamp(0.0, (1.0 - h).max(0.0));
            let b = (t + h).min(1.0);
            let (l, r) = if left_handle {
                (ax - w, ax)
            } else {
                (ax, ax + w)
            };
            [l, t, r, b]
        } else {
            let cx = (before[0] + before[2]) * 0.5;
            let (ay, top_handle, max_h, raw_h) = if handle & 4 != 0 {
                (
                    before[3],
                    true,
                    before[3],
                    (before[3] - (before[1] + dy)).max(0.0),
                )
            } else {
                (
                    before[1],
                    false,
                    1.0 - before[1],
                    ((before[3] + dy) - before[1]).max(0.0),
                )
            };
            let cap_h = max_h.min(1.0 / ratio);
            if cap_h < min_norm_h {
                return None;
            }
            let h = raw_h.clamp(min_norm_h, cap_h);
            let w = (h * ratio).min(1.0);
            let l = (cx - w * 0.5).clamp(0.0, (1.0 - w).max(0.0));
            let r = (l + w).min(1.0);
            let (t, b) = if top_handle {
                (ay - h, ay)
            } else {
                (ay, ay + h)
            };
            [l, t, r, b]
        };
        return (c[2] - c[0] >= minw && c[3] - c[1] >= minh).then_some(c);
    }

    let mut c = before;
    if handle == 0 {
        c = [
            origin[0].min(p[0]),
            origin[1].min(p[1]),
            origin[0].max(p[0]),
            origin[1].max(p[1]),
        ];
    } else {
        if handle & 1 != 0 {
            c[0] = (c[0] + dx).clamp(0.0, (c[2] - minw).max(0.0));
        }
        if handle & 2 != 0 {
            c[2] = (c[2] + dx).clamp((c[0] + minw).min(1.0), 1.0);
        }
        if handle & 4 != 0 {
            c[1] = (c[1] + dy).clamp(0.0, (c[3] - minh).max(0.0));
        }
        if handle & 8 != 0 {
            c[3] = (c[3] + dy).clamp((c[1] + minh).min(1.0), 1.0);
        }
    }
    (c[2] - c[0] >= minw && c[3] - c[1] >= minh).then_some(c)
}

impl EditorScreen {
    fn crop_interaction(&mut self, response: &egui::Response, rect: Rect) {
        let normalized = |p: Pos2| {
            [
                ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
                ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0),
            ]
        };
        if response.drag_started()
            && let Some(point) = response.interact_pointer_pos()
        {
            let p = normalized(point);
            let [l, t, r, b] = self.crop;
            let dx = 9.0 / rect.width();
            let dy = 9.0 / rect.height();
            let mut handle = 0;
            if (p[0] - l).abs() < dx {
                handle |= 1;
            }
            if (p[0] - r).abs() < dx {
                handle |= 2;
            }
            if (p[1] - t).abs() < dy {
                handle |= 4;
            }
            if (p[1] - b).abs() < dy {
                handle |= 8;
            }
            if handle == 0 && p[0] > l && p[0] < r && p[1] > t && p[1] < b {
                handle = 16;
            }
            self.crop_drag = Some(CropDrag {
                origin: p,
                before: self.crop,
                handle,
            });
        }
        if response.dragged()
            && let (Some(drag), Some(point)) = (self.crop_drag, response.interact_pointer_pos())
        {
            let p = normalized(point);
            if let Some(c) = drag_crop_bounds(
                drag.before,
                drag.origin,
                p,
                drag.handle,
                self.output_size,
                self.crop_ratio(),
            ) {
                self.crop = c;
                self.crop_enabled = c != [0., 0., 1., 1.];
            }
        }
        if response.drag_stopped() {
            self.crop_drag = None;
        }
    }
    pub(super) fn canvas(
        &mut self,
        ui: &mut Ui,
        blocked: bool,
        entry_preview: Option<EntryPreview>,
    ) {
        let (bounds, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        self.canvas_bounds = Some(bounds);
        let image = if self.original_view {
            self.original.as_ref()
        } else {
            self.texture.as_ref()
        };
        let Some(image) = image else {
            if let Some(preview) = entry_preview {
                let size = preview.orientation.dimensions(preview.source_size);
                let rect = self
                    .view
                    .image_rect(size, bounds, ui.ctx().pixels_per_point());
                ui.painter().with_clip_rect(bounds).add(egui::Shape::mesh(
                    crate::viewer::orientation::image_mesh(
                        preview.texture,
                        rect,
                        preview.orientation,
                    ),
                ));
            }
            if !self.loading {
                ui.painter().text(
                    bounds.center(),
                    Align2::CENTER_CENTER,
                    "Editor source unavailable",
                    FontId::proportional(14.0),
                    CREAM,
                );
            }
            return;
        };
        let texture = image.id();
        let source_size = if self.original_view {
            self.source
                .as_ref()
                .map(|s| s.size())
                .unwrap_or(self.output_size)
        } else {
            self.output_size
        };
        let ctx = ui.ctx();
        let ppp = ctx.pixels_per_point();
        let time = ctx.input(|input| input.time);
        if self.view.tick_zoom(time, self.smooth_zoom) {
            ctx.request_repaint();
        }
        let smooth_at = self.smooth_zoom.then_some(time);
        let response = ui.interact(bounds, egui::Id::new(CANVAS_ID), Sense::click_and_drag());
        ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        if ui.is_enabled()
            && !blocked
            && !self.loading
            && (!ctx.egui_wants_keyboard_input() || response.has_focus())
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|memory| memory.top_modal_layer().is_none())
            && ctx.input(|input| input.viewport().focused != Some(false))
            && let Some(factor) = ctx.input(|i| crate::viewer_shortcuts::zoom_factor(&i.events))
        {
            let factor = self
                .view
                .keyboard_zoom_factor(factor, source_size, bounds, ppp);
            self.view
                .zoom_input(factor, source_size, bounds, ppp, bounds.center(), smooth_at);
            ctx.request_repaint();
        }
        let rect = self.view.image_rect(source_size, bounds, ppp);
        let painter = ui.painter().with_clip_rect(bounds);
        let visible = rect.intersect(bounds);
        let cell = 16.0;
        let rows = (visible.height() / cell).ceil().max(0.0) as usize;
        let cols = (visible.width() / cell).ceil().max(0.0) as usize;
        for y in 0..rows.min(300) {
            for x in 0..cols.min(300) {
                let r = Rect::from_min_size(
                    visible.min + vec2(x as f32 * cell, y as f32 * cell),
                    vec2(cell, cell),
                )
                .intersect(visible);
                painter.rect_filled(
                    r,
                    0.0,
                    if (x + y).is_multiple_of(2) {
                        Color32::from_gray(30)
                    } else {
                        Color32::from_gray(42)
                    },
                );
            }
        }
        painter.image(
            texture,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let mut pan_active = false;
        if !blocked && !self.loading {
            let space = ui.ctx().input(|input| {
                input.key_down(Key::Space)
                    || input.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: Key::Space,
                                ..
                            }
                        )
                    })
            });
            let pan =
                self.pan_gesture || (space && self.drawing.is_empty() && self.crop_drag.is_none());
            pan_active = pan;
            let scroll = if response.hovered() {
                ui.ctx().input(|i| i.smooth_scroll_delta.y)
            } else {
                0.0
            };
            if let Some(factor) = wheel_zoom_factor(scroll) {
                self.view.zoom_input(
                    factor,
                    source_size,
                    bounds,
                    ppp,
                    response.hover_pos().unwrap_or(bounds.center()),
                    smooth_at,
                );
                ctx.request_repaint();
            }
            if pan {
                if response.hovered() || response.is_pointer_button_down_on() {
                    ui.ctx().set_cursor_icon(
                        if response.dragged() || response.is_pointer_button_down_on() {
                            egui::CursorIcon::Grabbing
                        } else {
                            egui::CursorIcon::Grab
                        },
                    );
                }
                if response.drag_started() {
                    self.pan_gesture = true;
                }
                if response.dragged() {
                    self.view
                        .pan_by(response.drag_delta(), source_size, bounds, ppp);
                }
                if response.drag_stopped() {
                    self.pan_gesture = false;
                }
            } else if (self.rendering || self.render_due.is_some()) && self.drawing.is_empty() {
                // View navigation remains available during preview rendering;
                // only recipe-changing gestures wait for a stable pixel base.
            } else if self.tab == Tab::Erase && !self.original_view {
                self.erase_canvas(ui, &response, rect, visible);
            } else if self.crop_overlay_active() && !self.original_view {
                self.crop_interaction(&response, rect);
            } else if self.tab == Tab::Markup && !self.original_view {
                let packets = if self.drawing.is_empty() {
                    ui.ctx()
                        .input(|input| super::stroke_input::completed(&input.events, rect))
                } else {
                    Vec::new()
                };
                let mut completed_packet = false;
                let mut eraser_paths = Vec::new();
                for packet in packets {
                    // An overlay owns its own input even if it lies over image
                    // pixels. Never paint through a toolbar, popup or dialog.
                    if !bounds.contains(packet.start)
                        || ui.ctx().layer_id_at(packet.start) != Some(response.layer_id)
                    {
                        continue;
                    }
                    if self.eraser {
                        eraser_paths.push(packet.points);
                    } else {
                        let mut recipe = self.effective();
                        match recipe.add_stroke(Markup {
                            tool: self.tool,
                            rgb: self.color,
                            width_percent: self.thickness,
                            points: packet.points,
                            clip: None,
                        }) {
                            Ok(()) => self.commit(recipe, "Annotation"),
                            Err(error) => self.error = error,
                        }
                    }
                    completed_packet = true;
                }
                if response.drag_started()
                    && !completed_packet
                    && let Some(p) = ui.ctx().input(|input| input.pointer.press_origin())
                    && rect.contains(p)
                {
                    self.drawing = vec![[
                        ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
                        ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0),
                    ]];
                }
                if (response.dragged() || response.drag_stopped())
                    && !self.drawing.is_empty()
                    && let Some(p) = response.interact_pointer_pos()
                {
                    let point = [
                        ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
                        ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0),
                    ];
                    if self.drawing.len() < 2048
                        && self.drawing.last().is_none_or(|q| {
                            (q[0] - point[0]).abs() + (q[1] - point[1]).abs() > 0.001
                        })
                    {
                        self.drawing.push(point);
                        if !self.eraser {
                            self.schedule_drawing();
                        }
                    }
                }
                if (response.drag_stopped() || response.clicked()) && !self.eraser {
                    if self.drawing.len() >= 2 {
                        let points = std::mem::take(&mut self.drawing);
                        let mut r = self.effective();
                        match r.add_stroke(Markup {
                            tool: self.tool,
                            rgb: self.color,
                            width_percent: self.thickness,
                            points,
                            clip: None,
                        }) {
                            Ok(()) => self.commit(r, "Annotation"),
                            Err(e) => self.error = e,
                        }
                    }
                    self.drawing.clear();
                }
                if self.eraser
                    && !completed_packet
                    && (response.clicked() || response.drag_stopped())
                    && let Some(p) = response.interact_pointer_pos()
                {
                    let point = [
                        ((p.x - rect.left()) / rect.width()).clamp(0., 1.),
                        ((p.y - rect.top()) / rect.height()).clamp(0., 1.),
                    ];
                    if self.drawing.is_empty() && rect.contains(p) {
                        self.drawing.push(point);
                    }
                    if self.drawing.len() == 1 {
                        self.drawing.push(point);
                    }
                    if self.drawing.len() >= 2 {
                        eraser_paths.push(std::mem::take(&mut self.drawing));
                    }
                }
                self.erase_annotations(eraser_paths);
            } else if response.dragged() {
                self.view
                    .pan_by(response.drag_delta(), source_size, bounds, ppp);
            }
        }
        if !ui.ctx().input(|input| input.pointer.primary_down()) {
            self.pan_gesture = false;
        }
        self.paint_erase_mask(ui, rect, visible);
        let pointer_pos = ui
            .ctx()
            .input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));
        let owns_pointer = !egui::Popup::is_any_open(ui.ctx())
            && ui.ctx().memory(|m| m.top_modal_layer().is_none())
            && (response.hovered()
                || response.is_pointer_button_down_on()
                || pointer_pos.is_some_and(|p| ui.ctx().layer_id_at(p) == Some(response.layer_id)));
        let in_bounds = owns_pointer && pointer_pos.is_some_and(|p| bounds.contains(p));
        let in_drawable = owns_pointer && pointer_pos.is_some_and(|p| visible.contains(p));
        let cursor_state = self.resolve_canvas_cursor(
            blocked,
            pan_active,
            response.dragged() || response.is_pointer_button_down_on() || self.pan_gesture,
            in_bounds,
            in_drawable,
            rect,
        );
        match cursor_state {
            CanvasCursorState::DefaultOs => {}
            CanvasCursorState::Grab => ui.ctx().set_cursor_icon(egui::CursorIcon::Grab),
            CanvasCursorState::Grabbing => ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing),
            custom => {
                if let Some(tip) = pointer_pos {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                    paint_custom_canvas_cursor(&painter, tip, custom);
                }
            }
        }
        if self.crop_overlay_active() && !self.original_view {
            let c = Rect::from_min_max(
                pos2(
                    rect.left() + self.crop[0] * rect.width(),
                    rect.top() + self.crop[1] * rect.height(),
                ),
                pos2(
                    rect.left() + self.crop[2] * rect.width(),
                    rect.top() + self.crop[3] * rect.height(),
                ),
            );
            painter.rect_stroke(
                c,
                0.0,
                Stroke::new(1.0, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
            for n in 1..=if !self.docked || response.dragged() {
                2
            } else {
                0
            } {
                let t = n as f32 / 3.0;
                painter.line_segment(
                    [
                        pos2(c.left() + c.width() * t, c.top()),
                        pos2(c.left() + c.width() * t, c.bottom()),
                    ],
                    Stroke::new(1.0, Color32::from_white_alpha(120)),
                );
                painter.line_segment(
                    [
                        pos2(c.left(), c.top() + c.height() * t),
                        pos2(c.right(), c.top() + c.height() * t),
                    ],
                    Stroke::new(1.0, Color32::from_white_alpha(120)),
                );
            }
            for p in [
                c.left_top(),
                c.right_top(),
                c.left_bottom(),
                c.right_bottom(),
            ] {
                painter.circle_filled(p, 4.0, Color32::WHITE);
            }
        }
        // Active markup is part of the worker's pixel preview. A separate
        // screen-space vector guide falsely appeared sharper (and ignored
        // pencil/highlighter opacity and arrow geometry) until mouse release.
        if !self.docked {
            painter.text(
                bounds.left_top() + vec2(12.0, 12.0),
                Align2::LEFT_TOP,
                if self.original_view {
                    "ORIGINAL SNAPSHOT"
                } else {
                    "EDIT PREVIEW · FULL-SIZE EXPORT"
                },
                FontId::monospace(11.0),
                CREAM,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, FullOutput, Modifiers, PointerButton, RawInput};

    fn frame(ctx: &egui::Context, editor: &mut EditorScreen, events: Vec<Event>) -> FullOutput {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| {
                editor.canvas(ui, false, None);
            },
        );
        // Headless egui input acceptance has no GPU texture consumer.
        output.textures_delta.clear();
        output
    }
    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn space(pressed: bool) -> Event {
        Event::Key {
            key: Key::Space,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn pending_editor_paints_the_viewer_texture_without_loading_text_or_crop() {
        let ctx = egui::Context::default();
        let mut editor = EditorScreen::new(
            &ctx,
            PathBuf::from("unused-pending.png"),
            Default::default(),
        );
        editor.docked = true;
        let texture = ctx.load_texture(
            "already-presented-viewer-texture",
            ColorImage::filled([10, 6], ACCENT),
            TextureOptions::LINEAR,
        );
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            editor.canvas(
                ui,
                false,
                Some(EntryPreview {
                    texture: texture.id(),
                    source_size: [10, 6],
                    orientation: Default::default(),
                }),
            );
        });
        out.textures_delta.clear();
        let painted = out.shapes.iter().filter(|shape| {
            matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture.id())
        }).count();
        assert_eq!(painted, 1);
        assert!(
            !out.shapes
                .iter()
                .any(|shape| matches!(shape.shape, egui::Shape::Text(_)))
        );
        assert!(editor.source.is_none() && editor.texture.is_none());
    }

    #[test]
    fn arrow_zoom_works_with_canvas_focus_and_leaves_tool_focus_alone() {
        use crate::geometry::Zoom;
        let ctx = egui::Context::default();
        let mut editor =
            EditorScreen::new(&ctx, PathBuf::from("unused-zoom.png"), Default::default());
        editor.loading = false;
        editor.output_size = [1200, 800];
        editor.view.actual();
        editor.texture = Some(ctx.load_texture(
            "zoom-source",
            ColorImage::filled([12, 8], ACCENT),
            TextureOptions::LINEAR,
        ));
        frame(&ctx, &mut editor, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(CANVAS_ID)));
        let tap = |key| {
            [true, false]
                .map(|pressed| Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                })
                .to_vec()
        };
        let before = editor.effective();
        frame(&ctx, &mut editor, tap(Key::ArrowUp));
        assert_eq!(editor.view.zoom, Zoom::Pixels(1.25));
        frame(&ctx, &mut editor, tap(Key::ArrowDown));
        assert_eq!(editor.view.zoom, Zoom::Pixels(1.0));
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("tool-control")));
        frame(&ctx, &mut editor, tap(Key::ArrowUp));
        assert_eq!(editor.view.zoom, Zoom::Pixels(1.0));
        assert_eq!(editor.effective(), before);
    }

    #[test]
    fn space_pan_reserves_crop_draw_and_eraser_gestures_through_key_release() {
        for (tab, eraser) in [
            (Tab::Geometry, false),
            (Tab::Markup, false),
            (Tab::Markup, true),
        ] {
            let ctx = egui::Context::default();
            let mut editor =
                EditorScreen::new(&ctx, PathBuf::from("unused-pan.png"), Default::default());
            editor.loading = false;
            editor.output_size = [1200, 800];
            editor.view.actual();
            editor.tab = tab;
            editor.eraser = eraser;
            editor.docked = true;
            editor.texture = Some(ctx.load_texture(
                "pan-source",
                ColorImage::filled([12, 8], ACCENT),
                TextureOptions::LINEAR,
            ));
            frame(&ctx, &mut editor, vec![]);
            let recipe = editor.effective();
            let crop = editor.crop;
            let first = pos2(300., 250.);
            let last = pos2(380., 310.);
            frame(
                &ctx,
                &mut editor,
                vec![space(true), Event::PointerMoved(first), button(first, true)],
            );
            frame(&ctx, &mut editor, vec![Event::PointerMoved(last)]);
            assert!(editor.pan_gesture && editor.view.pan.length() > 0.);
            frame(
                &ctx,
                &mut editor,
                vec![space(false), Event::PointerMoved(pos2(400., 320.))],
            );
            assert!(
                editor.pan_gesture,
                "Releasing Space cannot turn the held pan into an edit"
            );
            frame(&ctx, &mut editor, vec![button(pos2(400., 320.), false)]);
            assert!(!editor.pan_gesture && editor.crop_drag.is_none() && editor.drawing.is_empty());
            assert_eq!(editor.effective(), recipe);
            assert_eq!(editor.crop, crop);
            assert!(!editor.dirty());
        }
    }

    #[test]
    fn a_complete_space_pointer_packet_cannot_become_a_short_annotation() {
        let ctx = egui::Context::default();
        let mut editor = EditorScreen::new(
            &ctx,
            PathBuf::from("unused-short-pan.png"),
            Default::default(),
        );
        editor.loading = false;
        editor.output_size = [1200, 800];
        editor.view.actual();
        editor.tab = Tab::Markup;
        editor.texture = Some(ctx.load_texture(
            "short-pan-source",
            ColorImage::filled([12, 8], ACCENT),
            TextureOptions::LINEAR,
        ));
        frame(&ctx, &mut editor, vec![]);
        let first = pos2(300., 250.);
        let last = pos2(380., 310.);
        frame(
            &ctx,
            &mut editor,
            vec![
                space(true),
                Event::PointerMoved(first),
                button(first, true),
                Event::PointerMoved(last),
                button(last, false),
                space(false),
            ],
        );
        assert!(editor.history.current.strokes.is_empty() && !editor.dirty());
    }

    #[test]
    fn short_eraser_crossing_commits_all_hits_as_one_undoable_worker_result() {
        let ctx = egui::Context::default();
        let mut editor =
            EditorScreen::new(&ctx, PathBuf::from("unused-eraser.png"), Default::default());
        editor.loading = false;
        editor.output_size = [240, 150];
        editor.tab = Tab::Markup;
        editor.eraser = true;
        editor.texture = Some(ctx.load_texture(
            "eraser-source",
            ColorImage::filled([24, 15], ACCENT),
            TextureOptions::LINEAR,
        ));
        editor.history.current.strokes = [0.25, 0.5, 0.9]
            .map(|y| Markup {
                tool: MarkupTool::Pen,
                rgb: [255, 59, 48],
                width_percent: 0.6,
                points: vec![[0.1, y], [0.9, y]],
                clip: None,
            })
            .to_vec();
        let before = editor.effective();
        frame(&ctx, &mut editor, vec![]);
        let first = pos2(400., 235.);
        let last = pos2(400., 330.);
        frame(
            &ctx,
            &mut editor,
            vec![
                Event::PointerMoved(first),
                button(first, true),
                Event::PointerMoved(last),
                button(last, false),
            ],
        );
        assert!(editor.applying_gesture && editor.tools_blocked());
        assert_eq!(
            editor.effective(),
            before,
            "The worker cannot mutate the live history"
        );
        let deadline = Instant::now() + Duration::from_secs(4);
        while editor.applying_gesture {
            editor.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            editor.history.current.strokes,
            vec![before.strokes[2].clone()]
        );
        editor.undo();
        assert_eq!(editor.effective(), before);
        editor.redo();
        assert_eq!(
            editor.history.current.strokes,
            vec![before.strokes[2].clone()]
        );
        assert!(editor.drawing.is_empty());
    }

    #[test]
    fn short_drawing_packet_keeps_press_move_and_release_in_one_frame() {
        let ctx = egui::Context::default();
        let mut editor = EditorScreen::new(
            &ctx,
            PathBuf::from("unused-short-stroke.png"),
            Default::default(),
        );
        editor.loading = false;
        editor.output_size = [240, 150];
        editor.tab = Tab::Markup;
        editor.texture = Some(ctx.load_texture(
            "short-source",
            ColorImage::filled([240, 150], Color32::from_rgb(128, 64, 32)),
            TextureOptions::LINEAR,
        ));
        frame(&ctx, &mut editor, vec![]);
        let first = pos2(320., 260.);
        let last = pos2(400., 320.);
        frame(
            &ctx,
            &mut editor,
            vec![
                Event::PointerMoved(first),
                button(first, true),
                Event::PointerMoved(pos2(360., 290.)),
                Event::PointerMoved(last),
                button(last, false),
            ],
        );
        assert_eq!(
            editor.history.current.strokes.len(),
            1,
            "A complete short pointer packet cannot be lost between UI frames"
        );
        let stroke = &editor.history.current.strokes[0];
        assert!(stroke.points.len() >= 2 && stroke.points.first() != stroke.points.last());
        assert!(editor.drawing.is_empty() && editor.dirty());
    }

    #[test]
    fn short_strokes_do_not_paint_through_overlays_or_outside_the_canvas() {
        for overlay in [false, true] {
            let ctx = egui::Context::default();
            let mut editor = EditorScreen::new(
                &ctx,
                PathBuf::from("unused-guarded-stroke.png"),
                Default::default(),
            );
            editor.loading = false;
            editor.output_size = [1200, 800];
            editor.view.actual();
            editor.tab = Tab::Markup;
            editor.texture = Some(ctx.load_texture(
                "guarded-source",
                ColorImage::filled([12, 8], Color32::from_rgb(128, 64, 32)),
                TextureOptions::LINEAR,
            ));
            let (first, last) = if overlay {
                (pos2(120., 230.), pos2(180., 270.))
            } else {
                (pos2(600., 300.), pos2(650., 350.))
            };
            for events in [
                vec![],
                vec![],
                vec![],
                vec![
                    Event::PointerMoved(first),
                    button(first, true),
                    Event::PointerMoved(last),
                    button(last, false),
                ],
            ] {
                if overlay && !events.is_empty() {
                    assert_eq!(
                        ctx.layer_id_at(first).map(|layer| layer.order),
                        Some(egui::Order::Foreground),
                        "The fixture overlay must own the start point before sending input"
                    );
                }
                let mut output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(Rect::from_min_size(Pos2::ZERO, vec2(400., 600.))),
                            |ui| editor.canvas(ui, false, None),
                        );
                        if overlay {
                            egui::Area::new(egui::Id::new("stroke-input-owned-overlay"))
                                .order(egui::Order::Foreground)
                                .fixed_pos(pos2(100., 200.))
                                .show(ui.ctx(), |ui| {
                                    ui.add_sized(
                                        vec2(120., 100.),
                                        egui::Button::new("Owned overlay"),
                                    );
                                });
                        }
                    },
                );
                output.textures_delta.clear();
            }
            assert!(
                editor.history.current.strokes.is_empty() && !editor.dirty(),
                "A control or off-canvas drag must not become an annotation; overlay={overlay}"
            );
        }
    }

    #[test]
    fn drawing_keeps_pointer_samples_during_pixel_render_and_commits_once() {
        let ctx = egui::Context::default();
        let mut editor = EditorScreen::new(
            &ctx,
            PathBuf::from("unused-headless-editor.png"),
            Default::default(),
        );
        editor.loading = false;
        editor.output_size = [240, 150];
        editor.tab = Tab::Markup;
        editor.texture = Some(ctx.load_texture(
            "headless-source",
            ColorImage::filled([240, 150], Color32::from_rgb(128, 64, 32)),
            TextureOptions::LINEAR,
        ));
        frame(&ctx, &mut editor, vec![]);
        let first = pos2(320.0, 260.0);
        frame(
            &ctx,
            &mut editor,
            vec![Event::PointerMoved(first), button(first, true)],
        );
        frame(
            &ctx,
            &mut editor,
            vec![Event::PointerMoved(pos2(360.0, 290.0))],
        );
        assert!(!editor.drawing.is_empty(), "real egui gesture must start");
        // A worker rendering one snapshot must not stop the remaining gesture.
        editor.rendering = true;
        let output = frame(
            &ctx,
            &mut editor,
            vec![Event::PointerMoved(pos2(400.0, 320.0))],
        );
        assert!(editor.drawing.len() >= 2);
        assert!(editor.render_due.is_some());
        assert!(editor.history.current.strokes.is_empty());
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::LineSegment { .. })),
            "live gesture must not add a sharper screen-space vector guide"
        );
        let live = editor.preview_recipe().unwrap();
        frame(&ctx, &mut editor, vec![button(pos2(400.0, 320.0), false)]);
        assert!(editor.drawing.is_empty());
        assert_eq!(editor.history.current.strokes.len(), 1);
        assert_eq!(editor.history.current, live);
        assert!(editor.dirty());
        assert!(editor.history.undo());
        assert!(editor.history.current.strokes.is_empty());
        assert!(editor.history.redo());
        assert_eq!(editor.history.current, live);
        // Live snapshots reuse one edited texture, but must never update the
        // handle also retained by Before-view's immutable original snapshot.
        editor.original = editor.texture.clone();
        let original_id = editor.original.as_ref().unwrap().id();
        editor.install_preview(&ctx, image::RgbaImage::new(240, 150), 1);
        let edited_id = editor.texture.as_ref().unwrap().id();
        assert_ne!(original_id, edited_id);
        editor.install_preview(&ctx, image::RgbaImage::new(200, 100), 2);
        assert_eq!(editor.texture.as_ref().unwrap().id(), edited_id);
        assert_eq!(editor.original.as_ref().unwrap().id(), original_id);
        assert_eq!(editor.original.as_ref().unwrap().size(), [240, 150]);
        assert_eq!(editor.texture_size, [200, 100]);
    }

    #[test]
    fn live_tool_pixels_equal_committed_recipe_without_mutating_history() {
        let ctx = egui::Context::default();
        let mut editor = EditorScreen::new(
            &ctx,
            PathBuf::from("unused-headless-tools.png"),
            Default::default(),
        );
        let source = image::RgbaImage::from_pixel(240, 150, image::Rgba([128, 64, 32, 200]));
        let unchanged = source.clone();
        for tool in MarkupTool::ALL {
            editor.history = History::default();
            editor.tool = tool;
            editor.drawing = vec![[0.1, 0.2], [0.3, 0.7], [0.8, 0.4]];
            let live = editor.preview_recipe().unwrap();
            let live_pixels =
                crate::edit_pixels::render(&source, &live, Some(1600), || false).unwrap();
            assert!(editor.history.current.strokes.is_empty());
            editor.commit(live, "Annotation");
            editor.drawing.clear();
            let committed = crate::edit_pixels::render(
                &source,
                &editor.preview_recipe().unwrap(),
                Some(1600),
                || false,
            )
            .unwrap();
            let exported =
                crate::edit_pixels::render(&source, &editor.history.current, None, || false)
                    .unwrap();
            assert_eq!(live_pixels, committed, "{} live/committed", tool.label());
            assert_eq!(live_pixels, exported, "{} native-size export", tool.label());
            assert_ne!(exported, source);
        }
        assert_eq!(source, unchanged);
    }

    #[test]
    fn live_photoshop_canvas_cursors_track_tools_zoom_and_space_pan() {
        let ctx = egui::Context::default();
        let mut editor = EditorScreen::new(
            &ctx,
            PathBuf::from("unused-cursor-editor.png"),
            Default::default(),
        );
        editor.worker.cancel();
        editor.loading = false;
        editor.output_size = [400, 300];
        editor.view.actual();
        editor.tab = Tab::Markup;
        editor.thickness = 2.0; // 2% of 300px = 6.0px at 1x, 12.0px at 2x
        editor.color = [10, 132, 255];
        editor.texture = Some(ctx.load_texture(
            "cursor-source",
            ColorImage::filled([40, 30], Color32::from_rgb(48, 48, 56)),
            TextureOptions::LINEAR,
        ));

        let center = pos2(400.0, 300.0);
        // Hover inside drawable image rect with Pen: hides OS cursor and paints circle reticle.
        editor.tool = MarkupTool::Pen;
        let out_pen = frame(&ctx, &mut editor, vec![Event::PointerMoved(center)]);
        assert_eq!(out_pen.platform_output.cursor_icon, egui::CursorIcon::None);
        assert!(
            out_pen
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Circle(_))),
            "Pen cursor must paint dual-stroke circle reticle"
        );

        // Highlighter paints angled chisel capsule PathShapes and hides OS cursor.
        editor.tool = MarkupTool::Highlighter;
        let out_hi = frame(&ctx, &mut editor, vec![Event::PointerMoved(center)]);
        assert_eq!(out_hi.platform_output.cursor_icon, egui::CursorIcon::None);
        assert!(
            out_hi
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Path(_))),
            "Highlighter cursor must paint chisel capsule paths"
        );

        // Line and Arrow resolve to precision Crosshair with/without arrow indicator.
        let image_rect = Rect::from_center_size(center, vec2(400.0, 300.0));
        editor.tool = MarkupTool::Line;
        assert_eq!(
            editor.resolve_canvas_cursor(false, false, false, true, true, image_rect),
            CanvasCursorState::Crosshair {
                arrow: false,
                rgb: [10, 132, 255]
            }
        );
        editor.tool = MarkupTool::Arrow;
        assert_eq!(
            editor.resolve_canvas_cursor(false, false, false, true, true, image_rect),
            CanvasCursorState::Crosshair {
                arrow: true,
                rgb: [10, 132, 255]
            }
        );
        let out_arrow = frame(&ctx, &mut editor, vec![Event::PointerMoved(center)]);
        assert_eq!(
            out_arrow.platform_output.cursor_icon,
            egui::CursorIcon::None
        );

        // Markup Eraser and AI Erase tab both resolve to dashed Eraser reticle scaled to zoom.
        editor.eraser = true;
        let zoomed_rect = Rect::from_center_size(center, vec2(1200.0, 900.0));
        assert_eq!(
            editor.resolve_canvas_cursor(false, false, false, true, true, zoomed_rect),
            CanvasCursorState::Eraser { diameter: 18.0 }
        );
        editor.eraser = false;
        editor.tab = Tab::Erase;
        let out_ai_erase = frame(&ctx, &mut editor, vec![Event::PointerMoved(center)]);
        assert_eq!(
            out_ai_erase.platform_output.cursor_icon,
            egui::CursorIcon::None
        );

        // Holding Space over the canvas restores Grab, and dragging with Space sets Grabbing!
        editor.tab = Tab::Markup;
        editor.tool = MarkupTool::Pen;
        let out_grab = frame(
            &ctx,
            &mut editor,
            vec![space(true), Event::PointerMoved(center)],
        );
        assert_eq!(out_grab.platform_output.cursor_icon, egui::CursorIcon::Grab);
        let out_grabbing = frame(
            &ctx,
            &mut editor,
            vec![
                space(true),
                button(center, true),
                Event::PointerMoved(center + vec2(12.0, 8.0)),
            ],
        );
        assert_eq!(
            out_grabbing.platform_output.cursor_icon,
            egui::CursorIcon::Grabbing
        );
        frame(
            &ctx,
            &mut editor,
            vec![
                button(center + vec2(12.0, 8.0), false),
                space(false),
                Event::PointerMoved(pos2(10.0, 10.0)), // Outside 400x300 centered image rect
            ],
        );
        let out_outside = frame(
            &ctx,
            &mut editor,
            vec![Event::PointerMoved(pos2(10.0, 10.0))],
        );
        assert_ne!(
            out_outside.platform_output.cursor_icon,
            egui::CursorIcon::None,
            "Pointer outside drawable image rect must not hide OS cursor"
        );
    }

    #[test]
    fn aspect_locked_crop_handles_anchor_opposite_edges_and_preserve_exact_ratio_at_bounds() {
        let size = [1600, 1200];
        let aspect = 16.0_f32 / 9.0; // pixel ratio 16:9 -> normalized ratio = (16/9)*(1200/1600) = 4/3
        let norm_ratio = aspect * size[1] as f32 / size[0] as f32;
        let before = [0.2, 0.25, 0.6, 0.55]; // width=0.4, height=0.3 -> 0.4/0.3 = 4/3

        let assert_ratio = |c: [f32; 4], label: &str| {
            assert!(
                c[0] >= -1e-6 && c[1] >= -1e-6 && c[2] <= 1.0 + 1e-6 && c[3] <= 1.0 + 1e-6,
                "{label}: out of [0,1] bounds: {c:?}"
            );
            let actual = (c[2] - c[0]) / (c[3] - c[1]);
            assert!(
                (actual - norm_ratio).abs() < 1e-4,
                "{label}: aspect drifted: actual={actual} expected={norm_ratio} bounds={c:?}"
            );
        };

        // 1. Top-left corner (1 | 4 = 5) dragged up-left past 0.0: bottom-right (0.6, 0.55) stays anchored!
        let tl =
            drag_crop_bounds(before, [0.2, 0.25], [0.0, 0.0], 1 | 4, size, Some(aspect)).unwrap();
        assert_ratio(tl, "top-left corner");
        assert!((tl[2] - 0.6).abs() < 1e-5 && (tl[3] - 0.55).abs() < 1e-5);

        // 2. Bottom-right corner (2 | 8 = 10) dragged past bottom-right boundary: top-left (0.2, 0.25) stays anchored!
        let br =
            drag_crop_bounds(before, [0.6, 0.55], [1.0, 1.0], 2 | 8, size, Some(aspect)).unwrap();
        assert_ratio(br, "bottom-right corner");
        assert!((br[0] - 0.2).abs() < 1e-5 && (br[1] - 0.25).abs() < 1e-5);

        // 3. Pure top edge (4) and pure bottom edge (8) resize smoothly while anchoring opposite vertical edge!
        let top =
            drag_crop_bounds(before, [0.4, 0.25], [0.4, 0.15], 4, size, Some(aspect)).unwrap();
        assert_ratio(top, "top edge");
        assert!((top[3] - 0.55).abs() < 1e-5 && top[1] < 0.24);

        let bot =
            drag_crop_bounds(before, [0.4, 0.55], [0.4, 0.70], 8, size, Some(aspect)).unwrap();
        assert_ratio(bot, "bottom edge");
        assert!((bot[1] - 0.25).abs() < 1e-5 && bot[3] > 0.69);

        // 4. Pure left edge (1) and pure right edge (2) anchor opposite horizontal edge!
        let left = drag_crop_bounds(before, [0.2, 0.4], [0.1, 0.4], 1, size, Some(aspect)).unwrap();
        assert_ratio(left, "left edge");
        assert!((left[2] - 0.6).abs() < 1e-5 && left[0] < 0.11);

        let right =
            drag_crop_bounds(before, [0.6, 0.4], [0.8, 0.4], 2, size, Some(aspect)).unwrap();
        assert_ratio(right, "right edge");
        assert!((right[0] - 0.2).abs() < 1e-5 && right[2] > 0.79);

        // 5. New box (handle 0) drawn upward-left from (0.7, 0.7) toward (0.1, 0.1) anchors (0.7, 0.7)!
        let drawn =
            drag_crop_bounds(before, [0.7, 0.7], [0.1, 0.1], 0, size, Some(aspect)).unwrap();
        assert_ratio(drawn, "new drawn box");
        assert!((drawn[2] - 0.7).abs() < 1e-5 && (drawn[3] - 0.7).abs() < 1e-5);
    }
}
