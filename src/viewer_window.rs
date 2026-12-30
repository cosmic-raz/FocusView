//! Own-window resize affordances for the minimal client title area.
use super::*;
impl Viewer {
    pub(super) fn begin_window_drag(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    fn begin_window_resize(&self, ctx: &egui::Context, direction: egui::ResizeDirection) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
    }
    pub(super) fn window_resize_edges(&self, ui: &mut Ui) {
        #[cfg(windows)]
        if let Some(window) = &self.native_gestures {
            window.set_edges(vec![]);
        }
        if self.fullscreen || ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        use egui::{CursorIcon, ResizeDirection as D};
        let r = ui.ctx().content_rect();
        let edge = 4.;
        let corner = 8.;
        #[cfg(windows)]
        let mut native_edges = Vec::with_capacity(8);
        for (name, rect, direction, cursor) in [
            (
                "west",
                Rect::from_min_max(
                    r.min + vec2(0., corner),
                    pos2(r.left() + edge, r.bottom() - corner),
                ),
                D::West,
                CursorIcon::ResizeHorizontal,
            ),
            (
                "east",
                Rect::from_min_max(
                    pos2(r.right() - edge, r.top() + corner),
                    r.max - vec2(0., corner),
                ),
                D::East,
                CursorIcon::ResizeHorizontal,
            ),
            (
                "north",
                Rect::from_min_max(
                    r.min + vec2(corner, 0.),
                    pos2(r.right() - corner, r.top() + edge),
                ),
                D::North,
                CursorIcon::ResizeVertical,
            ),
            (
                "south",
                Rect::from_min_max(
                    pos2(r.left() + corner, r.bottom() - edge),
                    r.max - vec2(corner, 0.),
                ),
                D::South,
                CursorIcon::ResizeVertical,
            ),
            (
                "north-west",
                Rect::from_min_size(r.min, vec2(corner, corner)),
                D::NorthWest,
                CursorIcon::ResizeNwSe,
            ),
            (
                "north-east",
                Rect::from_min_size(r.right_top() - vec2(corner, 0.), vec2(corner, corner)),
                D::NorthEast,
                CursorIcon::ResizeNeSw,
            ),
            (
                "south-west",
                Rect::from_min_size(r.left_bottom() - vec2(0., corner), vec2(corner, corner)),
                D::SouthWest,
                CursorIcon::ResizeNeSw,
            ),
            (
                "south-east",
                Rect::from_min_size(r.max - vec2(corner, corner), vec2(corner, corner)),
                D::SouthEast,
                CursorIcon::ResizeNwSe,
            ),
        ] {
            #[cfg(windows)]
            {
                use crate::native_window_gestures::{Bounds, Gesture as G};
                let hit = match direction {
                    D::West => G::West,
                    D::East => G::East,
                    D::North => G::North,
                    D::South => G::South,
                    D::NorthWest => G::NorthWest,
                    D::NorthEast => G::NorthEast,
                    D::SouthWest => G::SouthWest,
                    D::SouthEast => G::SouthEast,
                };
                native_edges.push((
                    Bounds::from_points(
                        [rect.left(), rect.top(), rect.right(), rect.bottom()],
                        ui.ctx().pixels_per_point(),
                    ),
                    hit,
                ));
            }
            let response = ui
                .interact(rect, ui.id().with(("window-resize", name)), Sense::DRAG)
                .on_hover_cursor(cursor);
            if response.drag_started() {
                self.begin_window_resize(ui.ctx(), direction);
            }
        }
        #[cfg(windows)]
        if let Some(window) = &self.native_gestures {
            window.set_edges(native_edges);
        }
    }
}
