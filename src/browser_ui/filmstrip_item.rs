//! Legacy Filmstrip tile painting and semantics; no file or thumbnail work.
use super::*;

pub(super) fn show(
    ui: &mut Ui,
    rect: Rect,
    label: ItemLabel<'_>,
    thumb: crate::thumbnails::ThumbView,
    id: egui::Id,
    opacity: &mut super::opacity::Frame,
) -> Option<Response> {
    let hit = rect.intersect(ui.clip_rect());
    // Large wrapped scroll offsets can leave a fractional pixel of the overscan tile.
    if !hit.is_positive() || hit.width() * ui.ctx().pixels_per_point() < 1. {
        return None;
    }
    let response = ui.interact(hit, id, media_item_sense(ui));
    crate::ui_fonts::request(ui.ctx(), label.name);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            label.selected,
            format!(
                "{}, media {} of {}, {}, {}",
                label.name,
                label.position + 1,
                label.total,
                if label.selected {
                    "selected"
                } else {
                    "not selected"
                },
                if label.favorite {
                    "favorite"
                } else {
                    "not a favorite"
                },
            ),
        )
    });
    let mut painter = ui.painter().with_clip_rect(hit);
    if response.hovered() {
        painter.rect_filled(rect, 0., Color32::from_white_alpha(8));
    }
    painter.multiply_opacity(opacity.draw(id, label.wrapped));
    let image_height = (rect.height() - 34.).clamp(2., 80.);
    let image_rect = Rect::from_min_max(
        rect.min + vec2(4., 6.),
        rect.right_top() + vec2(-4., 6. + image_height),
    );
    painter.rect_filled(image_rect, 3., crate::ui_chrome::SURFACE);
    if let Some(texture) = thumb.texture {
        let fit = (image_rect.width() / thumb.size.x.max(1.))
            .min(image_rect.height() / thumb.size.y.max(1.));
        painter.image(
            texture,
            Rect::from_center_size(image_rect.center(), thumb.size * fit),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
            Color32::WHITE,
        );
    }
    if label.favorite {
        let center = rect.right_top() + vec2(-13., 13.);
        painter.circle_filled(center, 8., Color32::from_gray(24));
        painter.text(
            center,
            Align2::CENTER_CENTER,
            "\u{e735}",
            crate::ui_chrome::font(11.),
            ACCENT,
        );
    }
    let text = egui::WidgetText::from(RichText::new(label.name).size(8.).color(INK)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - 10.).max(1.),
        egui::TextStyle::Small,
    );
    painter.galley(
        Pos2::new(
            rect.center().x - text.size().x * 0.5,
            image_rect.bottom() + 3.,
        ),
        text,
        INK,
    );
    if response.has_focus() {
        ui.painter().with_clip_rect(hit).rect_stroke(
            rect.shrink(1.),
            3.,
            Stroke::new(1., INK),
            egui::StrokeKind::Inside,
        );
    }
    Some(response.on_hover_text(label.name))
}
