//! Paint a catalog result from its existing snapshot. Selection stays in the
//! result surface and no additional file metadata is loaded here.
use eframe::egui::{self, Color32, Pos2, Response, RichText, Ui};
use focusview_library::{Entry, MediaKind};

const CREAM: Color32 = Color32::from_rgb(245, 245, 220);
const DIM: Color32 = Color32::from_rgb(164, 161, 148);

pub(super) fn show(
    ui: &mut Ui,
    entry: &Entry,
    label: &str,
    duplicate: Option<&str>,
    included: bool,
    height: f32,
) -> Response {
    let width = ui.available_width().max(1.);
    let button = egui::Button::new("")
        .frame_when_inactive(false)
        .corner_radius(3);
    let hit = ui.add_sized([width, height], button);
    hit.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), included, label)
    });
    if !ui.is_rect_visible(hit.rect) {
        return hit;
    }
    let text_width = (width - 16.).max(1.);
    let show_facts = text_width >= 290.;
    let title_width = if show_facts {
        (text_width - 213.).max(1.)
    } else {
        text_width
    };
    let painter = ui
        .painter()
        .with_clip_rect(hit.rect.intersect(ui.clip_rect()));
    let left = hit.rect.left() + 5.;
    let top = hit.rect.top();
    let name = entry.name();
    let folder = entry
        .path
        .parent()
        .map(crate::browser::display_path)
        .unwrap_or_else(|| crate::browser::display_path(&entry.root));
    crate::ui_fonts::request(ui.ctx(), &folder);
    for (text, color, size, origin, available, align) in [
        (
            name.as_ref(),
            CREAM,
            11.,
            Pos2::new(left, top + 7.),
            title_width,
            egui::Align::Min,
        ),
        (
            folder.as_str(),
            DIM,
            10.,
            Pos2::new(left, top + 21.),
            title_width,
            egui::Align::Min,
        ),
    ] {
        paint_text(
            ui,
            &painter,
            RichText::new(text).size(size).color(color),
            origin,
            available,
            align,
        );
    }
    if show_facts {
        let date = chrono::DateTime::from_timestamp_millis(entry.effective_date_ms())
            .map(|value| {
                value
                    .with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            })
            .unwrap_or_default();
        let kind = match entry.kind {
            MediaKind::Photo => "Photo",
            MediaKind::Motion => "Motion",
            MediaKind::Video => "Video",
            MediaKind::Audio => "Audio",
        };
        let mut facts = format!("{kind} · {}", size_label(entry.bytes));
        if entry.rating > 0 {
            facts.push_str(&format!(" · {}★", entry.rating));
        }
        if let Some(duplicate) = duplicate {
            facts.push_str(" · ");
            facts.push_str(duplicate);
        }
        for (text, x, available, align) in [
            (
                date.as_str(),
                hit.rect.right() - 211.,
                110.,
                egui::Align::Min,
            ),
            (
                facts.as_str(),
                hit.rect.right() - 88.,
                76.,
                egui::Align::Max,
            ),
        ] {
            paint_text(
                ui,
                &painter,
                RichText::new(text).size(10.).color(DIM),
                Pos2::new(x, top + 14.),
                available,
                align,
            );
        }
    }
    hit
}

fn size_label(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.)
    } else if bytes >= 1_024 {
        format!("{:.0} KB", bytes as f64 / 1_024.)
    } else {
        format!("{bytes} B")
    }
}

fn paint_text(
    ui: &Ui,
    painter: &egui::Painter,
    text: RichText,
    origin: Pos2,
    width: f32,
    align: egui::Align,
) {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width,
        egui::TextStyle::Small,
    );
    let offset = align.to_factor() * (width - galley.size().x).max(0.);
    painter.galley(origin + egui::vec2(offset, 0.), galley, CREAM);
}
