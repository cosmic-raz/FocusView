//! Fixed legacy Filmstrip viewport. Ordering and bounded thumbnail work stay with their owners.
use super::*;
#[path = "filmstrip_opacity.rs"]
mod opacity;
#[path = "filmstrip_projection.rs"]
mod projection;
#[path = "filmstrip_item.rs"]
mod tile;
use projection::Projection;

pub fn show(
    ui: &mut Ui,
    browser: &mut Browser,
    nav: &Navigation,
    thumbs: &mut Thumbnails,
    prefs: &mut Preferences,
    loading: bool,
    ai_drop_active: bool,
) -> Vec<BrowserAction> {
    #[cfg(not(windows))]
    let _ = ai_drop_active;
    let mut chosen = vec![];
    let selected = nav.selected[nav.active.index()];
    // Match the reference at ordinary sizes while preserving a usable image
    // and thumbnail target in the application's enlarged, short-window layout.
    let height = 116.0_f32.min((ui.available_height() * 0.5).max(38.));
    let item_height = (height - 2.).max(36.);
    egui::Panel::bottom("focusview-filmstrip-legacy")
        .exact_size(height)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(PANEL))
        .show(ui, |ui| {
            let bounds = ui.max_rect();
            ui.set_min_height(ui.available_height());
            ui.painter().hline(
                bounds.x_range(),
                bounds.top(),
                Stroke::new(1., crate::ui_chrome::BORDER),
            );
            let total = browser.len();
            let ready = browser.prepare_filmstrip(&nav.files, &prefs.favorite_images);
            let count = browser.filmstrip_len();
            let filtered = browser.filmstrip_starred_only;
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_role(egui::accesskit::Role::Group);
                let scope = if filtered {
                    format!("{count} of {total} media files starred")
                } else {
                    format!("{total} media files")
                };
                node.set_label(format!(
                    "Filmstrip, {scope}, {} thumbnails ready",
                    thumbs.ready()
                ));
            });
            if total == 0 && !filtered {
                if loading {
                    loading_progress(ui, bounds, 0, 1);
                }
                return;
            }
            // Equal gutters keep the current thumbnail centered on the image stage.
            let gutter = 40.0_f32.min(bounds.width() * 0.12);
            let tiles = bounds.shrink2(vec2(gutter, 0.));
            let width = tiles.width();
            ui.scope_builder(egui::UiBuilder::new().max_rect(tiles), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(tiles));
                if !ready || count == 0 {
                    ui.centered_and_justified(|ui| {
                        ui.label(if !ready {
                            "Finding starred images..."
                        } else {
                            "No starred images in this folder"
                        })
                    });
                    if !ready {
                        ui.ctx().request_repaint();
                    }
                    return;
                }
                let projection_id = ui.make_persistent_id(("filmstrip-projection", filtered));
                let previous = ui
                    .ctx()
                    .data(|data| data.get_temp::<Projection>(projection_id));
                let plan = Projection::new(
                    count,
                    browser.filmstrip_position(selected),
                    width,
                    120. * width / bounds.width().max(1.),
                    previous,
                );
                ui.ctx()
                    .data_mut(|data| data.insert_temp(projection_id, plan));
                let mut scroll = egui::ScrollArea::horizontal()
                    .id_salt(("filmstrip-images-legacy", filtered))
                    .auto_shrink([false, false])
                    .min_scrolled_height(0.)
                    .max_height(ui.available_height())
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .animated(false);
                if (browser.reveal_filmstrip || previous != Some(plan))
                    && let Some(offset) = plan.selected_offset()
                {
                    scroll = scroll.horizontal_scroll_offset(offset);
                }
                browser.reveal_filmstrip = false;
                let mut visible_thumbnails = 0;
                let mut settled_thumbnails = 0;
                ui.add_enabled_ui(!loading, |ui| {
                    scroll.show_viewport(ui, |ui, viewport| {
                        let origin = ui.min_rect().min;
                        ui.set_min_size(vec2(plan.content_width(), item_height));
                        let mut opacity = opacity::Frame::begin(ui);
                        for sequence in plan.visible_slots(viewport.min.x, viewport.width()) {
                            let visible = plan.position(sequence);
                            let index = browser
                                .filmstrip_index(visible)
                                .expect("visible range bounded");
                            let rect = Rect::from_min_size(
                                origin
                                    + vec2(plan.padding() + sequence as f32 * plan.slot_width, 0.),
                                vec2(plan.slot_width, item_height),
                            );
                            if plan.separator(sequence) {
                                ui.painter().vline(
                                    rect.left(),
                                    rect.top() + 8. ..=rect.bottom() - 24.,
                                    Stroke::new(1., MUTED),
                                );
                            }
                            let thumb = thumbs.get(&nav.files[index]);
                            if rect.intersect(ui.clip_rect()).is_positive() {
                                visible_thumbnails += 1;
                                settled_thumbnails +=
                                    usize::from(thumb.texture.is_some() || thumb.failed);
                            }
                            let Some(response) = tile::show(
                                ui,
                                rect,
                                ItemLabel {
                                    name: &browser.names[index],
                                    position: visible,
                                    total: count,
                                    selected: plan.selected_slot == Some(sequence),
                                    favorite: prefs.favorite_images.contains(&nav.files[index]),
                                    wrapped: plan.wrapped(sequence),
                                },
                                thumb,
                                ui.make_persistent_id((
                                    "filmstrip-image",
                                    &nav.files[index],
                                    sequence / count,
                                )),
                                &mut opacity,
                            ) else {
                                continue;
                            };
                            #[cfg(windows)]
                            if let Some(drag) = file_drag(&response, None, bounds, ai_drop_active) {
                                chosen
                                    .push(BrowserAction::DragFile(nav.files[index].clone(), drag));
                            }
                            if response.clicked() {
                                chosen.push(BrowserAction::Select(index));
                            }
                            if response.has_focus() {
                                browser.focused_file =
                                    Some((response.id, nav.files[index].clone()));
                            }
                            thumbnail_context_menu(&response, nav, index, &mut chosen);
                        }
                        opacity.finish(ui);
                    });
                });
                if loading {
                    loading_progress(ui, bounds, 0, 1);
                } else if settled_thumbnails < visible_thumbnails {
                    loading_progress(ui, bounds, settled_thumbnails, visible_thumbnails);
                }
                if plan.selected_slot.is_some() {
                    let frame_height = (item_height - 30.).clamp(6., 84.);
                    let frame = Rect::from_center_size(
                        bounds.center_top() + vec2(0., 4. + frame_height * 0.5),
                        vec2((plan.slot_width - 4.).max(0.), frame_height),
                    );
                    ui.painter().rect_stroke(
                        frame,
                        4.,
                        Stroke::new(2., ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
            });
            let control = Rect::from_min_max(
                tiles.right_top() + vec2(2., 4.),
                bounds.right_top() + vec2(-4., 36.),
            );
            let toggle = focus_visible(ui.interact(
                control,
                ui.make_persistent_id("starred-only"),
                Sense::click(),
            ))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
            let painter = ui.painter();
            if toggle.hovered() {
                painter.circle_filled(control.center(), 14., Color32::from_white_alpha(14));
            }
            if toggle.has_focus() && !toggle.hovered() {
                painter.rect_stroke(control, 4., Stroke::new(1., INK), egui::StrokeKind::Inside);
            }
            painter.text(
                control.center(),
                Align2::CENTER_CENTER,
                if filtered { "\u{e735}" } else { "\u{e734}" },
                crate::ui_chrome::font(16.),
                if filtered {
                    ACCENT
                } else if toggle.hovered() {
                    INK
                } else {
                    MUTED
                },
            );
            toggle.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    ui.is_enabled(),
                    filtered,
                    "Starred images only",
                )
            });
            if toggle
                .on_hover_ui(|ui| {
                    ui.label(if filtered {
                        "Show all images"
                    } else {
                        "Show starred images only"
                    });
                    if filtered && ready {
                        ui.weak(format!("{count} of {total} starred"));
                    }
                })
                .clicked()
            {
                browser.filmstrip_starred_only = !filtered;
                browser.reveal_filmstrip = true;
                ui.ctx().request_repaint();
            }
        });
    chosen
}

fn loading_progress(ui: &mut Ui, bounds: Rect, settled: usize, visible: usize) {
    let track = Rect::from_min_size(bounds.min, vec2(bounds.width(), 2.));
    let progress = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * (settled as f32 / visible as f32),
            track.height(),
        ),
    );
    let painter = ui.painter();
    painter.rect_filled(track, 0., crate::ui_chrome::BORDER);
    painter.rect_filled(progress, 0., ACCENT);
    let response = ui.interact(
        track,
        ui.make_persistent_id("filmstrip-loading-progress"),
        Sense::hover(),
    );
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::ProgressIndicator);
        node.set_label("Filmstrip loading progress");
        node.set_min_numeric_value(0.);
        node.set_max_numeric_value(visible as f64);
        node.set_numeric_value(settled as f64);
    });
}
