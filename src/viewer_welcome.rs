//! Minimalistic empty-stage card with centered vector drop icon and Browse action.
use super::*;

impl Viewer {
    pub(super) fn welcome(&mut self, ui: &mut Ui, stage: Rect) {
        let card_size = vec2(204., 164.).min((stage.size() - vec2(16., 16.)).max(vec2(132., 120.)));
        let card_rect = Rect::from_center_size(stage.center(), card_size);
        let painter = ui.painter();
        painter.rect(
            card_rect,
            6.,
            PANEL,
            Stroke::new(1., DIVIDER),
            egui::StrokeKind::Inside,
        );

        let icon_h = 28.;
        let gap_1 = 12.;
        let label_h = 16.;
        let gap_2 = 14.;
        let btn_size = vec2(88., 28.);
        let content_h = icon_h + gap_1 + label_h + gap_2 + btn_size.y;
        let cx = card_rect.center().x;
        let top_y = card_rect.center().y - content_h * 0.5;

        let icon_rect =
            Rect::from_center_size(pos2(cx, top_y + icon_h * 0.5), vec2(icon_h, icon_h));
        crate::ui_chrome::icons::paint(
            painter,
            icon_rect,
            24.,
            crate::ui_chrome::Icon::DropImport,
            QUIET,
        );

        let label_rect = Rect::from_center_size(
            pos2(cx, top_y + icon_h + gap_1 + label_h * 0.5),
            vec2((card_rect.width() - 24.).max(40.), label_h),
        );
        painter.text(
            label_rect.center(),
            Align2::CENTER_CENTER,
            "Drag and Drop",
            FontId::proportional(12.),
            QUIET,
        );

        let btn_rect = Rect::from_center_size(
            pos2(
                cx,
                top_y + icon_h + gap_1 + label_h + gap_2 + btn_size.y * 0.5,
            ),
            btn_size,
        );
        let browse = ui.put(
            btn_rect,
            egui::Button::new(
                RichText::new("Browse")
                    .size(11.5)
                    .color(crate::ui_chrome::TEXT_PRIMARY),
            )
            .fill(crate::ui_chrome::SURFACE)
            .stroke(Stroke::new(1., DIVIDER))
            .corner_radius(4),
        );
        if crate::ui_accessibility::focus_visible(browse).clicked() {
            self.pick_file();
        }
    }
}
