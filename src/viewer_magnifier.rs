//! Temporary pixel inspection in display-oriented source coordinates.
use super::*;

impl Viewer {
    pub(super) fn paint_magnifier(
        &mut self,
        response: &egui::Response,
        pane: Pane,
        image: Option<Rect>,
        clip: Rect,
    ) {
        let ctx = &response.ctx;
        let button = egui::PointerButton::Middle;
        let (held, pointer, press) = ctx.input(|i| {
            (
                i.focused && i.pointer.button_down(button),
                i.pointer.hover_pos(),
                i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Middle,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                }),
            )
        });
        let Some(pointer) = pointer.filter(|_| held) else {
            return;
        };
        let Some(image) = image else { return };
        let surface = &self.panes[pane.index()];
        let Some(pic) = &surface.presented else {
            return;
        };
        if !response.enabled()
            || self.viewer_keyboard_blocked(ctx)
            || self.slideshow.active()
            || surface.loading
            || self.animations[pane.index()].is_some()
            || self.nav.selected_path(pane) != Some(&pic.path)
        {
            return;
        }
        #[cfg(windows)]
        if self.videos[pane.index()].is_some() {
            return;
        }
        let visible = clip.intersect(image);
        let owner = (pane, self.nav.generations[pane.index()]);
        if let Some(start) = press
            && visible.contains(start)
            && ctx.layer_id_at(start) == Some(response.layer_id)
            && response.contains_pointer()
        {
            self.magnifier = Some(owner);
            ctx.request_repaint();
        }
        if self.magnifier != Some(owner)
            || !visible.contains(pointer)
            || ctx.layer_id_at(pointer) != Some(response.layer_id)
        {
            return;
        }
        let size = self.displayed_size(pic);
        let ppp = ctx.pixels_per_point();
        let displayed_scale = image.width() * ppp / size[0] as f32;
        let scale = if displayed_scale >= 1. {
            2. * displayed_scale
        } else {
            1.
        };
        let actual_size = vec2(size[0] as f32, size[1] as f32) * (scale / ppp);
        let fraction = (pointer - image.min) / image.size();
        let extent = clip.size().min(vec2(208., 160.));
        if extent.min_elem() < 36. {
            return;
        }
        let corner = (pointer - extent * 0.5).clamp(clip.min, clip.max - extent);
        let lens = Rect::from_min_size(corner, extent);
        let source = Rect::from_min_size(lens.center() - fraction * actual_size, actual_size);
        let painter = ctx.layer_painter(response.layer_id).with_clip_rect(lens);
        self.canvas.paint(&painter, lens, true);
        painter.add(egui::Shape::mesh(orientation::image_mesh(
            pic.texture.id(),
            source,
            self.orientation.confirmed.get(&pic.path),
        )));
        painter.rect_stroke(
            lens,
            0.,
            Stroke::new(2., Color32::from_gray(28)),
            egui::StrokeKind::Inside,
        );
        painter.rect_stroke(
            lens.shrink(1.),
            0.,
            Stroke::new(1., CREAM),
            egui::StrokeKind::Inside,
        );
        let native = pic.preview_size == pic.source_size.map(|n| n as usize);
        let label = if native {
            format!("{:.0}%", scale * 100.)
        } else {
            "Preview".to_owned()
        };
        let text = painter.layout_no_wrap(label, FontId::monospace(11.), CREAM);
        let origin = lens.left_bottom() + vec2(6., -text.size().y - 5.);
        painter.rect_filled(
            Rect::from_min_size(origin, text.size()).expand(3.),
            2.,
            Color32::from_gray(24),
        );
        painter.galley(origin, text, CREAM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Zoom;
    use egui::{Event, PointerButton};

    #[test]
    fn middle_hold_inspects_correct_texture_without_moving_either_view() {
        for (compare, wipe, linked, pane) in [
            (false, false, false, Pane::Primary),
            (true, false, false, Pane::Primary),
            (true, false, true, Pane::Compare),
            (true, true, true, Pane::Compare),
        ] {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
            let paths = ["a.png", "b.png"].map(PathBuf::from);
            viewer.nav.replace_folder(paths.to_vec(), Some(0));
            viewer.nav.compare = compare;
            viewer.nav.wipe = wipe;
            viewer.nav.linked = linked;
            viewer.nav.selected[1] = Some(1);
            let frame = Arc::new(decoder::DecodedFrame {
                width: 2,
                height: 2,
                rgba: vec![255; 16],
                original_width: 1800,
                original_height: 1200,
                file_bytes: 16,
                stamp: decoder::SourceStamp::read(
                    &Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
                )
                .unwrap(),
                backend: decoder::DecodeBackend::Portable,
                description: String::new(),
                editor_safe: false,
            });
            for (i, path) in paths.into_iter().enumerate() {
                viewer.panes[i].presented = Some(presentation(&ctx, path, 0, i, &frame, false));
                viewer.panes[i].view.zoom = Zoom::Pixels(if i == 0 { 0.75 } else { 1.5 });
                viewer.panes[i].view.pan = vec2(43. + i as f32, -25.);
            }
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 500.));
            let draw = |viewer: &mut Viewer, events| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    |ui| viewer.stage(ui),
                );
                out.textures_delta.clear();
                out
            };
            draw(&mut viewer, vec![]);
            let before = draw(&mut viewer, vec![]);
            let at = if pane == Pane::Compare {
                pos2(650., 250.)
            } else {
                pos2(200., 250.)
            };
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Middle,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let meshes = |out: &egui::FullOutput, id| {
                out.shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Mesh(m) if m.texture_id == id => {
                            Some((s.clip_rect, m.calc_bounds()))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            let snapshot = |v: &Viewer| {
                (
                    v.nav.active,
                    v.nav.selected,
                    v.panes.each_ref().map(|p| (p.view.zoom, p.view.pan)),
                )
            };
            let prior = snapshot(&viewer);
            let ids = viewer
                .panes
                .each_ref()
                .map(|p| p.presented.as_ref().unwrap().texture.id());
            for (pos, events) in [
                (at, vec![Event::PointerMoved(at), button(at, true)]),
                (
                    at + vec2(20., 10.),
                    vec![Event::PointerMoved(at + vec2(20., 10.))],
                ),
            ] {
                let out = draw(&mut viewer, events);
                assert_eq!(snapshot(&viewer), prior);
                let id = ids[pane.index()];
                let draws = meshes(&out, id);
                assert_eq!(
                    draws.len(),
                    meshes(&before, id).len() + 1,
                    "lens missing: compare={compare}, wipe={wipe}, pane={pane:?}"
                );
                let (clip, source) = draws.last().unwrap();
                assert!(clip.contains(pos));
                let base = meshes(&before, id)[0].1;
                let expected_uv = (pos - base.min) / base.size();
                let sampled_uv = (clip.center() - source.min) / source.size();
                assert!((sampled_uv - expected_uv).length() < 0.0001);
            }
            let after = draw(&mut viewer, vec![button(at + vec2(20., 10.), false)]);
            assert!(viewer.magnifier.is_none());
            assert_eq!(snapshot(&viewer), prior);
            for id in ids {
                assert_eq!(meshes(&after, id), meshes(&before, id));
            }
        }
    }
}
