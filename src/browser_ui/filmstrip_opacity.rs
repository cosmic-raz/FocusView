//! Opacity transitions are retained only for tiles appearing in the last viewport.
use eframe::egui::{self, Id, Ui};

const DURATION: f64 = 0.16;

#[derive(Clone, Copy)]
struct Tile {
    id: Id,
    wrapped: bool,
    from: f32,
    change_at: f64,
}

#[derive(Clone, Default)]
struct VisibleTiles {
    previous: Vec<Tile>,
    next: Vec<Tile>,
}

impl Tile {
    fn target(self) -> f32 {
        if self.wrapped { 0.42 } else { 1. }
    }

    fn value(self, now: f64) -> f32 {
        let progress = ((now - self.change_at) / DURATION).clamp(0., 1.) as f32;
        egui::lerp(self.from..=self.target(), progress)
    }
}

pub(super) struct Frame {
    id: Id,
    now: f64,
    motion: bool,
    tiles: VisibleTiles,
    repaint: bool,
}

impl Frame {
    pub(super) fn begin(ui: &Ui) -> Self {
        let id = ui.make_persistent_id("filmstrip-viewport-opacity");
        Self {
            id,
            now: ui.input(|input| input.time),
            motion: ui.style().animation_time > 0.,
            tiles: ui
                .data_mut(|data| data.remove_temp::<VisibleTiles>(id))
                .unwrap_or_default(),
            repaint: false,
        }
    }

    pub(super) fn draw(&mut self, id: Id, wrapped: bool) -> f32 {
        let target = if wrapped { 0.42 } else { 1. };
        let prior = self
            .tiles
            .previous
            .iter()
            .find(|tile| tile.id == id)
            .copied();
        let current = match prior {
            Some(tile) if self.motion && tile.wrapped == wrapped => tile,
            Some(tile) if self.motion => Tile {
                id,
                wrapped,
                from: tile.value(self.now),
                change_at: self.now,
            },
            _ => Tile {
                id,
                wrapped,
                from: target,
                change_at: self.now - DURATION,
            },
        };
        self.repaint |=
            self.motion && current.from != target && self.now - current.change_at < DURATION;
        self.tiles.next.push(current);
        current.value(self.now)
    }

    pub(super) fn finish(mut self, ui: &Ui) {
        std::mem::swap(&mut self.tiles.previous, &mut self.tiles.next);
        self.tiles.next.clear();
        ui.data_mut(|data| data.insert_temp(self.id, self.tiles));
        if self.repaint {
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_opacity_retains_only_the_viewport_and_respects_reduced_motion() {
        let ctx = egui::Context::default();
        let id = Id::new("selected-neighbor");
        let frame_at = |time, motion, tiles: &[(Id, bool)]| {
            let mut result = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    ui.style_mut().animation_time = if motion { 0.14 } else { 0. };
                    let mut frame = Frame::begin(ui);
                    for &(tile, wrapped) in tiles {
                        result.push(frame.draw(tile, wrapped));
                    }
                    let storage = frame.id;
                    frame.finish(ui);
                    let stored = ui
                        .data(|data| data.get_temp::<VisibleTiles>(storage))
                        .unwrap();
                    assert_eq!(stored.previous.len(), tiles.len());
                    assert!(stored.next.is_empty());
                },
            );
            output.textures_delta.clear();
            result
        };
        assert_eq!(frame_at(0., true, &[(id, false)]), [1.]);
        assert_eq!(frame_at(0.02, true, &[(id, true)]), [1.]);
        let mid = frame_at(0.10, true, &[(id, true)])[0];
        assert!((mid - 0.71).abs() < 0.001);
        assert_eq!(frame_at(0.11, false, &[(id, true)]), [0.42]);
        for i in 1..=128 {
            let fresh = Id::new(i);
            assert_eq!(
                frame_at(0.11 + (i as f64) * 0.02, true, &[(fresh, true)]),
                [0.42]
            );
        }
        assert_eq!(frame_at(3., true, &[(id, false)]), [1.]);
        assert_eq!(frame_at(3.01, false, &[(id, true)]), [0.42]);
    }
}
