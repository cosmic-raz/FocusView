//! Explorer row geometry and rendering for inline folders and media items.
//! Thumbnails and file facts are supplied by their existing bounded workers.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewMode {
    Details,
    Icons,
    Compact,
}

impl ViewMode {
    pub(super) fn from_preferences(prefs: &Preferences) -> Self {
        if prefs.tiles {
            Self::Icons
        } else if prefs.compact_explorer {
            Self::Compact
        } else {
            Self::Details
        }
    }

    pub(super) fn controls(self, ui: &mut Ui, prefs: &mut Preferences) -> bool {
        let mut mode = self;
        ui.spacing_mut().item_spacing.x = 2.;
        ui.spacing_mut().button_padding = vec2(2., 2.);
        for (option, label, name, width) in [
            (Self::Details, "List", "Details view", 32.),
            (Self::Icons, "Icons", "Icons view", 36.),
            (Self::Compact, "Compact", "Compact view", 50.),
        ] {
            let selected = mode == option;
            let fill = if selected {
                crate::ui_chrome::ACCENT_SURFACE
            } else {
                crate::ui_chrome::MENU_SURFACE
            };
            let border = if selected {
                crate::ui_chrome::ACCENT_HAIRLINE
            } else {
                crate::ui_chrome::BORDER
            };
            let fg = if selected { INK } else { MUTED };
            let response = focus_visible(
                ui.add_sized(
                    [width, 24.],
                    egui::Button::new(RichText::new(label).size(10.).color(fg))
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .fill(fill)
                        .stroke(Stroke::new(1., border))
                        .corner_radius(3),
                ),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    ui.is_enabled(),
                    selected,
                    name,
                )
            });
            if response.clicked() {
                mode = option;
            }
        }
        if mode == self {
            return false;
        }
        prefs.tiles = mode == Self::Icons;
        prefs.compact_explorer = mode == Self::Compact;
        true
    }

    pub(super) fn layout(self, width: f32, thumbnail_width: f32, gap: f32) -> (usize, f32) {
        match self {
            Self::Details => (1, 60.),
            Self::Compact => (1, 44.),
            Self::Icons => {
                let tile_width = thumbnail_width - 16.;
                (
                    ((width + gap) / (tile_width + gap)).floor().max(1.) as usize,
                    tile_width * 0.72 + 26.,
                )
            }
        }
    }
}

pub(super) struct Item<'a> {
    pub(super) label: ItemLabel<'a>,
    pub(super) path: &'a std::path::Path,
    pub(super) thumb: crate::thumbnails::ThumbView,
    pub(super) facts: crate::folder_index::FileFacts,
}

pub(super) fn show_folder(
    ui: &mut Ui,
    rect: Rect,
    folder: &std::path::Path,
    position: usize,
    total_folders: usize,
    mode: ViewMode,
    id: egui::Id,
) -> Response {
    let hit = rect.intersect(ui.clip_rect());
    let response = focus_visible(ui.interact(hit, id, Sense::click()));
    if !hit.is_positive() {
        return response;
    }
    let name = folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy();
    crate::ui_fonts::request(ui.ctx(), &name);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            format!("{name}, folder {} of {total_folders}", position + 1),
        )
    });

    let painter = ui.painter().with_clip_rect(hit);
    if response.hovered() {
        painter.rect_filled(rect, 4., crate::ui_chrome::SURFACE_HOVER);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(0.5),
            4.,
            Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
            egui::StrokeKind::Inside,
        );
    }

    let tile_rect = match mode {
        ViewMode::Details => Rect::from_min_size(rect.min + vec2(5., 3.), vec2(54., 54.)),
        ViewMode::Compact => Rect::from_min_size(rect.min + vec2(4., 2.), vec2(48., 40.)),
        ViewMode::Icons => Rect::from_min_max(rect.min + vec2(4., 3.), rect.max - vec2(4., 24.)),
    };
    painter.rect(
        tile_rect,
        4.,
        crate::ui_chrome::SURFACE,
        Stroke::new(1., crate::ui_chrome::BORDER),
        egui::StrokeKind::Inside,
    );
    let icon_size = match mode {
        ViewMode::Details => 18.,
        ViewMode::Compact => 16.,
        ViewMode::Icons => 20.,
    };
    let icon_color = if response.hovered() || response.has_focus() {
        crate::ui_chrome::ACCENT_HOVER
    } else {
        ACCENT
    };
    crate::ui_chrome::icons::paint_with_stroke(
        &painter,
        tile_rect,
        icon_size,
        1.3,
        crate::ui_chrome::Icon::Folder,
        icon_color,
        crate::ui_chrome::GlyphTransform::Identity,
    );

    match mode {
        ViewMode::Details => {
            let left = tile_rect.right() + 8.;
            let width = (rect.right() - left - 22.).max(1.);
            text(
                ui,
                &painter,
                RichText::new(name.as_ref()).size(10.5).color(INK),
                pos2(left, rect.top() + 14.),
                width,
                false,
            );
            text(
                ui,
                &painter,
                RichText::new("Folder").size(8.5).color(MUTED),
                pos2(left, rect.top() + 31.),
                width,
                false,
            );
            let chev = Rect::from_center_size(rect.right_center() - vec2(14., 0.), vec2(10., 10.));
            crate::ui_chrome::icons::paint(
                &painter,
                chev,
                9.,
                crate::ui_chrome::Icon::ChevronRight,
                if response.hovered() {
                    INK
                } else {
                    crate::ui_chrome::TEXT_MUTED
                },
            );
        }
        ViewMode::Compact => {
            let left = tile_rect.right() + 7.;
            let width = (rect.right() - left - 22.).max(1.);
            let type_width = width.min(36.);
            text(
                ui,
                &painter,
                RichText::new(name.as_ref()).size(9.5).color(INK),
                pos2(left, rect.top() + 15.),
                (width - type_width).max(1.),
                false,
            );
            text(
                ui,
                &painter,
                RichText::new("Folder").size(8.).color(MUTED),
                pos2(left + width - type_width, rect.top() + 15.),
                type_width,
                false,
            );
            let chev = Rect::from_center_size(rect.right_center() - vec2(12., 0.), vec2(9., 9.));
            crate::ui_chrome::icons::paint(
                &painter,
                chev,
                8.5,
                crate::ui_chrome::Icon::ChevronRight,
                if response.hovered() {
                    INK
                } else {
                    crate::ui_chrome::TEXT_MUTED
                },
            );
        }
        ViewMode::Icons => text(
            ui,
            &painter,
            RichText::new(name.as_ref()).size(9.).color(INK),
            pos2(rect.left() + 4., tile_rect.bottom() + 4.),
            (rect.width() - 8.).max(1.),
            true,
        ),
    }

    response.on_hover_text(folder.display().to_string())
}

pub(super) fn show(
    ui: &mut Ui,
    rect: Rect,
    item: Item<'_>,
    mode: ViewMode,
    id: egui::Id,
) -> (Response, bool) {
    let hit = rect.intersect(ui.clip_rect());
    let response = ui.interact(hit, id, media_item_sense(ui));
    if !hit.is_positive() {
        return (response, false);
    }
    let ItemLabel {
        name,
        position,
        total,
        selected,
        favorite,
        ..
    } = item.label;
    crate::ui_fonts::request(ui.ctx(), name);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            format!(
                "{name}, media {} of {total}, {}, {}",
                position + 1,
                if selected { "selected" } else { "not selected" },
                if favorite {
                    "favorite"
                } else {
                    "not a favorite"
                },
            ),
        )
    });
    let painter = ui.painter().with_clip_rect(hit);
    if selected {
        painter.rect_filled(rect, 4., crate::ui_chrome::ACCENT_SURFACE);
        if mode == ViewMode::Icons {
            painter.rect_stroke(
                rect.shrink(0.5),
                4.,
                Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
                egui::StrokeKind::Inside,
            );
        } else {
            crate::ui_chrome::paint_selection_indicator(&painter, rect);
        }
    } else if response.hovered() {
        painter.rect_filled(rect, 4., crate::ui_chrome::SURFACE_HOVER);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(0.5),
            4.,
            Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
            egui::StrokeKind::Inside,
        );
    }

    let image_rect = match mode {
        ViewMode::Details => Rect::from_min_size(rect.min + vec2(6., 3.), vec2(54., 54.)),
        ViewMode::Compact => Rect::from_min_size(rect.min + vec2(6., 2.), vec2(48., 40.)),
        ViewMode::Icons => Rect::from_min_max(rect.min + vec2(4., 3.), rect.max - vec2(4., 24.)),
    };
    thumbnail(&painter, image_rect, item.thumb, item.path);

    let kind_label = match crate::m5_formats::classify(item.path) {
        Some(crate::m5_formats::Route::Video) => "video",
        Some(crate::m5_formats::Route::Audio) => "audio",
        _ => "image",
    };
    let type_name = item
        .path
        .extension()
        .and_then(|ext| ext.to_str())
        .map_or_else(
            || "Media".to_owned(),
            |ext| format!("{} {kind_label}", ext.to_uppercase()),
        );
    match mode {
        ViewMode::Details => {
            let left = image_rect.right() + 8.;
            let width = (rect.right() - left - 29.).max(1.);
            text(
                ui,
                &painter,
                RichText::new(name).size(10.).color(INK),
                pos2(left, rect.top() + 10.),
                width,
                false,
            );
            text(
                ui,
                &painter,
                RichText::new(&type_name).size(8.).color(MUTED),
                pos2(left, rect.top() + 25.),
                width,
                false,
            );
            text(
                ui,
                &painter,
                RichText::new(metadata(item.facts)).size(8.).color(MUTED),
                pos2(left, rect.top() + 38.),
                width,
                false,
            );
        }
        ViewMode::Compact => {
            let left = image_rect.right() + 7.;
            let width = (rect.right() - left - 30.).max(1.);
            let type_width = width.min(47.);
            text(
                ui,
                &painter,
                RichText::new(name).size(9.).color(INK),
                pos2(left, rect.top() + 15.),
                (width - type_width).max(1.),
                false,
            );
            text(
                ui,
                &painter,
                RichText::new(&type_name).size(8.).color(MUTED),
                pos2(left + width - type_width, rect.top() + 15.),
                type_width,
                false,
            );
        }
        ViewMode::Icons => text(
            ui,
            &painter,
            RichText::new(name).size(9.).color(INK),
            pos2(rect.left() + 4., image_rect.bottom() + 4.),
            (rect.width() - 8.).max(1.),
            true,
        ),
    }

    let favorite_hit = favorite_bounds(rect, mode).intersect(hit);
    let toggled = favorite_hit.is_positive()
        && favorite_control(
            ui,
            id.with("favorite"),
            favorite_hit,
            name,
            favorite,
            mode == ViewMode::Icons,
        );
    (
        response.on_hover_text(item.path.display().to_string()),
        toggled,
    )
}

pub(super) fn favorite_bounds(rect: Rect, mode: ViewMode) -> Rect {
    let center = if mode == ViewMode::Icons {
        rect.right_top() + vec2(-17., 16.)
    } else {
        rect.right_center() - vec2(18., 0.)
    };
    Rect::from_center_size(center, vec2(24., 24.))
}

fn thumbnail(
    painter: &egui::Painter,
    rect: Rect,
    thumb: crate::thumbnails::ThumbView,
    path: &std::path::Path,
) {
    painter.rect_filled(rect, 4., crate::ui_chrome::SURFACE);
    let route = crate::m5_formats::classify(path);
    if let Some(texture) = thumb.texture {
        let fit = (rect.width() / thumb.size.x.max(1.)).min(rect.height() / thumb.size.y.max(1.));
        painter.image(
            texture,
            Rect::from_center_size(rect.center(), thumb.size * fit),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
            Color32::WHITE,
        );
    } else if thumb.failed {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "!",
            FontId::proportional(12.),
            ACCENT,
        );
    } else {
        let placeholder = match route {
            Some(crate::m5_formats::Route::Video) => crate::ui_chrome::Icon::Play,
            Some(crate::m5_formats::Route::Audio) => crate::ui_chrome::Icon::Volume,
            _ => crate::ui_chrome::Icon::Filmstrip,
        };
        crate::ui_chrome::icons::paint(
            painter,
            rect,
            16.,
            placeholder,
            crate::ui_chrome::TEXT_MUTED,
        );
    }
    if matches!(
        route,
        Some(crate::m5_formats::Route::Video | crate::m5_formats::Route::Audio)
    ) && rect.width() >= 36.
    {
        let badge = Rect::from_min_size(
            pos2(rect.left() + 4., rect.bottom() - 18.),
            vec2(16., 14.),
        );
        painter.rect_filled(badge, 3., Color32::from_rgba_unmultiplied(10, 10, 12, 205));
        let badge_icon = if route == Some(crate::m5_formats::Route::Video) {
            crate::ui_chrome::Icon::Play
        } else {
            crate::ui_chrome::Icon::Volume
        };
        crate::ui_chrome::icons::paint(painter, badge, 8.5, badge_icon, INK);
    }
}

fn text(ui: &Ui, painter: &egui::Painter, text: RichText, origin: Pos2, width: f32, center: bool) {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width,
        egui::TextStyle::Small,
    );
    let x = if center {
        (width - galley.size().x) * 0.5
    } else {
        0.
    };
    painter.galley(origin + vec2(x, 0.), galley, INK);
}

fn favorite_control(
    ui: &mut Ui,
    id: egui::Id,
    rect: Rect,
    name: &str,
    favorite: bool,
    backed: bool,
) -> bool {
    let response = focus_visible(ui.interact(rect, id, Sense::click()));
    let label = if favorite {
        format!("Remove {name} from favorites")
    } else {
        format!("Add {name} to favorites")
    };
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    let painter = ui.painter().with_clip_rect(rect);
    if backed && (favorite || response.hovered() || response.has_focus()) {
        painter.circle_filled(
            rect.center(),
            10.0,
            Color32::from_rgba_unmultiplied(12, 12, 14, 195),
        );
    }
    let icon = if favorite {
        crate::ui_chrome::Icon::StarFilled
    } else {
        crate::ui_chrome::Icon::StarOutline
    };
    let color = if favorite {
        ACCENT
    } else if response.hovered() || response.has_focus() {
        crate::ui_chrome::ACCENT_HOVER
    } else {
        crate::ui_chrome::TEXT_MUTED
    };
    crate::ui_chrome::icons::paint(&painter, rect, 12.5, icon, color);
    response.on_hover_text(label).clicked()
}

fn metadata(facts: crate::folder_index::FileFacts) -> String {
    let mut size = facts.bytes as f64;
    let mut unit = "B";
    for larger in ["KB", "MB", "GB", "TB"] {
        if size < 1024. {
            break;
        }
        size /= 1024.;
        unit = larger;
    }
    let size = if unit == "B" {
        format!("{} B", facts.bytes)
    } else {
        format!("{size:.1} {unit}")
    };
    if let Some(modified) = facts.modified {
        let modified = chrono::DateTime::<chrono::Local>::from(modified);
        format!("{size}  ·  {}", modified.format("%-m/%-d/%Y %-I:%M %p"))
    } else {
        size
    }
}
