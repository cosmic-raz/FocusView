//! Bounded transforms of the installed Fluent glyph mesh. The normal text
//! renderer retains font-atlas UV handling and clipping; no bitmap is created.
use eframe::egui::{self, Color32, Response, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GlyphTransform {
    Identity,
    MirrorX,
    QuarterTurn,
}

pub(super) fn paint(
    ui: &Ui,
    response: &Response,
    glyph: &str,
    color: Color32,
    transform: GlyphTransform,
) {
    let galley = ui.fonts_mut(|fonts| fonts.layout_no_wrap(glyph.into(), super::font(14.), color));
    let size = galley.size();
    let mut transformed = (*galley).clone();
    let mut bounds = egui::Rect::NOTHING;
    for placed in &mut transformed.rows {
        let row = std::sync::Arc::make_mut(&mut placed.row);
        for vertex in &mut row.visuals.mesh.vertices {
            let offset = vertex.pos.to_vec2() + placed.pos.to_vec2() - size * 0.5;
            let offset = match transform {
                GlyphTransform::Identity => offset,
                GlyphTransform::MirrorX => egui::vec2(-offset.x, offset.y),
                GlyphTransform::QuarterTurn => egui::vec2(-offset.y, offset.x),
            };
            vertex.pos = (size * 0.5 + offset - placed.pos.to_vec2()).to_pos2();
        }
        row.visuals.mesh_bounds = row.visuals.mesh.calc_bounds();
        bounds = bounds.union(row.visuals.mesh_bounds.translate(placed.pos.to_vec2()));
    }
    transformed.mesh_bounds = bounds;
    ui.painter().galley(
        response.rect.center() - size * 0.5,
        std::sync::Arc::new(transformed),
        color,
    );
}
