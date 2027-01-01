//! The Explorer address alternates seamlessly between a folder breadcrumb and full-path input
//! inside one locked 28px container — zero vertical shift, dead-center text in both modes,
//! no border flash, no Go button, inline 1-click Copy, and full-path selection on click/double-click.
use super::*;
use std::path::Path;

pub(super) fn show(ui: &mut Ui, browser: &mut Browser, loading: bool) -> Option<BrowserAction> {
    if browser.focus_path {
        browser.address_open = true;
    }
    let bar_w = ui.available_width().max(80.);
    // Allocate one exact 28px slot on the parent Ui, then render all mode-specific
    // contents inside an immutable `new_child` so switching between breadcrumb and edit
    // mode is type-guaranteed to produce 0.0px layout shift below the bar.
    let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, 28.), Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("explorer-address-slot")
            .max_rect(bar_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    show_inner(&mut child, bar_rect, browser, loading)
}

fn show_inner(
    ui: &mut Ui,
    bar_rect: Rect,
    browser: &mut Browser,
    loading: bool,
) -> Option<BrowserAction> {
    let id = address_id();
    let enter_stamp_id = id.with("entered-edit-at");
    let copy_stamp_id = id.with("copied-at");
    let now = ui.input(|i| i.time);

    // Identical calm obsidian container in BOTH breadcrumb and edit modes (no border change).
    ui.painter()
        .rect_filled(bar_rect, 4., crate::ui_chrome::SURFACE);
    ui.painter().rect_stroke(
        bar_rect,
        4.,
        Stroke::new(1., crate::ui_chrome::BORDER),
        egui::StrokeKind::Inside,
    );

    let copy_w = 26.0_f32;
    let left_rect = Rect::from_min_max(
        pos2(bar_rect.left() + 6., bar_rect.top()),
        pos2(
            (bar_rect.right() - copy_w - 2.).max(bar_rect.left() + 24.),
            bar_rect.bottom(),
        ),
    );
    let copy_rect = Rect::from_min_max(
        pos2(bar_rect.right() - copy_w - 2., bar_rect.top() + 1.),
        pos2(bar_rect.right() - 2., bar_rect.bottom() - 1.),
    );

    // Inline Copy button permanently parked at the right edge in BOTH modes.
    let copy_text_value = if browser.address_open {
        let trimmed = browser.path_text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    } else {
        None
    }
    .or_else(|| {
        browser
            .directory
            .as_ref()
            .map(|d| crate::browser::display_path(d))
            .filter(|s| !s.is_empty())
    });
    let recently_copied = ui.ctx().data(|d| {
        d.get_temp::<f64>(copy_stamp_id)
            .is_some_and(|t| now >= t && (now - t) < 1.2)
    });
    if recently_copied {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }
    let copy_resp = ui
        .scope_builder(
            egui::UiBuilder::new()
                .id_salt("explorer-address-copy-slot")
                .max_rect(copy_rect)
                .layout(egui::Layout::centered_and_justified(
                    egui::Direction::LeftToRight,
                )),
            |ui| {
                let enabled = copy_text_value.is_some();
                let btn = focus_visible(
                    ui.add_enabled(
                        enabled,
                        egui::Button::new("")
                            .frame_when_inactive(false)
                            .min_size(vec2(copy_w - 2., 24.)),
                    ),
                )
                .on_hover_text(if recently_copied {
                    "Folder path copied"
                } else {
                    "Copy folder path"
                });
                btn.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "Copy folder path")
                });
                let icon = if recently_copied {
                    crate::ui_chrome::Icon::Check
                } else {
                    crate::ui_chrome::Icon::Copy
                };
                let color = if recently_copied {
                    crate::ui_chrome::ACCENT
                } else if btn.hovered() && enabled {
                    crate::ui_chrome::TEXT_PRIMARY
                } else if enabled {
                    crate::ui_chrome::TEXT_SECONDARY
                } else {
                    crate::ui_chrome::TEXT_MUTED
                };
                crate::ui_chrome::icons::paint(ui.painter(), btn.rect, 12., icon, color);
                btn
            },
        )
        .inner;
    if copy_resp.clicked()
        && let Some(text) = copy_text_value
    {
        ui.ctx().copy_text(text);
        ui.ctx().data_mut(|d| d.insert_temp(copy_stamp_id, now));
    }

    if let Some(directory) = &browser.directory
        && !browser.address_open
    {
        return breadcrumb(
            ui,
            left_rect,
            directory,
            loading,
            &mut browser.focus_path,
            enter_stamp_id,
            copy_stamp_id,
            now,
        );
    }
    edit(
        ui,
        bar_rect,
        left_rect,
        copy_resp.clicked(),
        browser,
        loading,
        enter_stamp_id,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
fn breadcrumb(
    ui: &mut Ui,
    rect: Rect,
    directory: &Path,
    loading: bool,
    focus_path: &mut bool,
    enter_stamp_id: egui::Id,
    copy_stamp_id: egui::Id,
    now: f64,
) -> Option<BrowserAction> {
    let mut action = None;
    let folder = crate::browser::display_path(directory);
    let mid_y = rect.center().y;
    let mut cursor_x = rect.left() + 2.;

    // Build full ancestor chain from root -> current folder, then show as many
    // trailing segments as fit cleanly (up to 3), keeping deeper ancestors under `…`.
    let mut chain: Vec<&Path> = directory.ancestors().collect();
    chain.reverse();
    let seg_label = |p: &Path| -> String {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| crate::browser::display_path(p))
    };
    let measure_seg = |ui: &mut Ui, text: &str| -> f32 {
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(11.5), INK)
            .size()
            .x
    };

    let avail = (rect.width() - 4.).max(24.);
    let current_label = seg_label(directory);
    let current_w = measure_seg(ui, &current_label).min(avail * 0.65);
    let chev_slot = 14.0_f32;
    let ell_slot = 22.0_f32;

    // Pick trailing parent segments (up to 2 parents before current) that fit cleanly.
    let mut visible_start = chain.len().saturating_sub(1);
    let mut used = current_w;
    if chain.len() > 1 {
        let mut candidate = chain.len() - 2;
        let max_parents = 2usize;
        let mut added = 0usize;
        while added < max_parents {
            let lbl = seg_label(chain[candidate]);
            let w = measure_seg(ui, &lbl) + 6.;
            let needs_ell = candidate > 0;
            let reserved = if needs_ell { ell_slot + chev_slot } else { 0. };
            if used + chev_slot + w + reserved <= avail {
                used += chev_slot + w;
                visible_start = candidate;
                added += 1;
                if candidate == 0 {
                    break;
                }
                candidate -= 1;
            } else {
                break;
            }
        }
    }

    if visible_start > 0 {
        let ell_rect = Rect::from_center_size(pos2(cursor_x + 9., mid_y), vec2(18., 22.));
        let ell_resp = ui
            .add_enabled_ui(!loading, |ui| {
                focus_visible(ui.interact(
                    ell_rect,
                    ui.make_persistent_id("explorer-address-parents"),
                    Sense::click(),
                ))
            })
            .inner;
        ui.ctx().accesskit_node_builder(ell_resp.id, |node| {
            node.set_label("Parent folders");
        });
        if ell_resp.hovered() && !loading {
            ui.painter()
                .rect_filled(ell_rect, 3., crate::ui_chrome::SURFACE_HOVER);
        }
        let ell_galley = ui.painter().layout_no_wrap(
            "…".into(),
            FontId::proportional(11.5),
            if ell_resp.hovered() && !loading {
                INK
            } else {
                MUTED
            },
        );
        ui.painter().galley(
            pos2(
                ell_rect.center().x - ell_galley.size().x * 0.5,
                mid_y - ell_galley.size().y * 0.5,
            ),
            ell_galley,
            INK,
        );
        egui::Popup::menu(&ell_resp).show(|ui| {
            crate::ui_chrome::style_menu_popup(ui);
            ui.set_min_width(180.);
            let hidden = &chain[..visible_start];
            egui::ScrollArea::vertical().max_height(244.).show_rows(
                ui,
                28.,
                hidden.len(),
                |ui, rows| {
                    for index in rows {
                        let parent = hidden[index];
                        let path = crate::browser::display_path(parent);
                        let label = seg_label(parent);
                        if focus_visible(ui.add_sized(
                            [ui.available_width(), 28.],
                            egui::Button::new(&label).wrap_mode(egui::TextWrapMode::Truncate),
                        ))
                        .on_hover_text(path)
                        .clicked()
                        {
                            action = Some(BrowserAction::Open(parent.to_path_buf()));
                            ui.close();
                        }
                    }
                },
            );
        });
        cursor_x = ell_rect.right() + 2.;
        let chev_rect = Rect::from_center_size(pos2(cursor_x + 4., mid_y), vec2(8., 14.));
        crate::ui_chrome::icons::paint(
            ui.painter(),
            chev_rect,
            8.5,
            crate::ui_chrome::Icon::ChevronRight,
            MUTED,
        );
        cursor_x = chev_rect.right() + 3.;
    }

    // Clickable intermediate parent segments (1-click jump up 1-2 levels)
    for (offset, &parent) in chain[visible_start..chain.len().saturating_sub(1)]
        .iter()
        .enumerate()
    {
        let label = seg_label(parent);
        let text_w = measure_seg(ui, &label);
        let seg_rect = Rect::from_min_max(
            pos2(cursor_x, rect.top() + 3.),
            pos2(
                (cursor_x + text_w + 6.).min(rect.right()),
                rect.bottom() - 3.,
            ),
        );
        let seg_resp = ui
            .add_enabled_ui(!loading, |ui| {
                focus_visible(ui.interact(
                    seg_rect,
                    ui.make_persistent_id(("explorer-address-seg", offset)),
                    Sense::click(),
                ))
            })
            .inner
            .on_hover_text(crate::browser::display_path(parent));
        if seg_resp.hovered() && !loading {
            ui.painter()
                .rect_filled(seg_rect, 3., crate::ui_chrome::SURFACE_HOVER);
        }
        let seg_color = if seg_resp.hovered() && !loading {
            INK
        } else {
            MUTED
        };
        let galley = ui
            .painter()
            .layout_no_wrap(label, FontId::proportional(11.5), seg_color);
        ui.painter()
            .with_clip_rect(seg_rect.intersect(ui.clip_rect()))
            .galley(
                pos2(seg_rect.left() + 3., mid_y - galley.size().y * 0.5),
                galley,
                seg_color,
            );
        if seg_resp.clicked() && !loading {
            action = Some(BrowserAction::Open(parent.to_path_buf()));
        }
        cursor_x = seg_rect.right() + 2.;
        let chev_rect = Rect::from_center_size(pos2(cursor_x + 4., mid_y), vec2(8., 14.));
        crate::ui_chrome::icons::paint(
            ui.painter(),
            chev_rect,
            8.5,
            crate::ui_chrome::Icon::ChevronRight,
            MUTED,
        );
        cursor_x = chev_rect.right() + 3.;
    }

    // Current folder segment (plus trailing empty bar area) — clicking edits full path
    let caption_rect = Rect::from_min_max(
        pos2(cursor_x, rect.top() + 1.),
        pos2(rect.right().max(cursor_x + 4.), rect.bottom() - 1.),
    );
    let caption = focus_visible(ui.interact(
        caption_rect,
        ui.make_persistent_id("explorer-address-caption"),
        Sense::click(),
    ))
    .on_hover_text(&folder);
    caption.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            caption.enabled(),
            current_label.as_str(),
        )
    });
    let mut job = egui::text::LayoutJob::single_section(
        current_label,
        egui::TextFormat::simple(FontId::proportional(11.5), INK),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: caption_rect.width().max(8.),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter()
        .with_clip_rect(caption_rect.intersect(ui.clip_rect()))
        .galley(
            pos2(caption_rect.left() + 1., mid_y - galley.size().y * 0.5),
            galley,
            INK,
        );
    if caption.clicked() {
        *focus_path = true;
        ui.ctx().data_mut(|d| d.insert_temp(enter_stamp_id, now));
        ui.ctx().request_repaint();
    }
    caption.context_menu(|ui| {
        crate::ui_chrome::style_menu_popup(ui);
        ui.set_min_width(168.);
        if ui.button("Copy address").clicked() {
            ui.ctx().copy_text(folder.clone());
            ui.ctx().data_mut(|d| d.insert_temp(copy_stamp_id, now));
            ui.close();
        }
        if ui.button("Edit address").clicked() {
            *focus_path = true;
            ui.ctx().data_mut(|d| d.insert_temp(enter_stamp_id, now));
            ui.close();
        }
        ui.separator();
        if ui.button("Open in File Explorer").clicked() {
            action = Some(BrowserAction::DirectoryCommand(
                crate::file_actions::FileCommand::Reveal,
            ));
            ui.close();
        }
    });
    action
}

#[allow(clippy::too_many_arguments)]
fn edit(
    ui: &mut Ui,
    bar_rect: Rect,
    left_rect: Rect,
    copy_clicked: bool,
    browser: &mut Browser,
    loading: bool,
    enter_stamp_id: egui::Id,
    now: f64,
) -> Option<BrowserAction> {
    let id = address_id();
    accept_accessible_value(ui.ctx(), id, &mut browser.path_text, 32760);

    // Vertically align the single-line TextEdit right on the exact midline of the 28px bar.
    let edit_h = 20.0_f32;
    let edit_rect = Rect::from_min_size(
        pos2(left_rect.left() + 2., left_rect.center().y - edit_h * 0.5),
        vec2((left_rect.width() - 4.).max(24.), edit_h),
    );
    let double_clicked_here = ui.input(|i| {
        i.pointer
            .button_double_clicked(egui::PointerButton::Primary)
            && i.pointer
                .interact_pos()
                .is_some_and(|p| left_rect.contains(p))
    });
    let second_click_after_open = ui.input(|i| {
        (i.pointer.button_pressed(egui::PointerButton::Primary)
            || i.pointer.button_released(egui::PointerButton::Primary))
            && i.pointer
                .interact_pos()
                .is_some_and(|p| left_rect.contains(p))
    }) && ui.ctx().data(|d| {
        d.get_temp::<f64>(enter_stamp_id)
            .is_some_and(|t| now >= t && (now - t) < 0.45)
    });

    let mut output = ui
        .scope_builder(
            egui::UiBuilder::new()
                .id_salt("explorer-address-edit")
                .max_rect(edit_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                // Make text selection clearly legible against the dark obsidian bar.
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(84, 42, 24);
                ui.visuals_mut().selection.stroke = Stroke::new(1., crate::ui_chrome::TEXT_PRIMARY);
                egui::TextEdit::singleline(&mut browser.path_text)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .font(FontId::proportional(11.5))
                    .vertical_align(egui::Align::Center)
                    .desired_width(edit_rect.width())
                    .char_limit(32760)
                    .hint_text(
                        RichText::new("Enter a folder path")
                            .size(11.5)
                            .color(crate::ui_chrome::TEXT_MUTED),
                    )
                    .show(ui)
            },
        )
        .inner;

    let mut menu_select_all = false;
    let mut new_caret: Option<usize> = None;
    let (current_range, current_caret): (Option<(usize, usize)>, Option<usize>) = {
        let total_chars = browser.path_text.chars().count();
        let range = output.state.cursor.char_range();
        let sel = range
            .filter(|r| r.primary.index != r.secondary.index)
            .map(|r| {
                let a = usize::from(r.primary.index);
                let b = usize::from(r.secondary.index);
                (a.min(b).min(total_chars), a.max(b).min(total_chars))
            });
        let caret = range.map(|r| usize::from(r.primary.index).min(total_chars));
        (sel, caret)
    };
    output.response.context_menu(|ui| {
        crate::ui_chrome::style_menu_popup(ui);
        ui.set_min_width(152.);
        let total_chars = browser.path_text.chars().count();
        let selected_range = current_range;
        let has_text = total_chars > 0;
        let slice_text = |text: &str, (lo, hi): (usize, usize)| -> String {
            text.chars().skip(lo).take(hi - lo).collect()
        };
        if ui
            .add_enabled(has_text, egui::Button::new("Cut    Ctrl+X"))
            .clicked()
        {
            let (lo, hi) = selected_range.unwrap_or((0, total_chars));
            ui.ctx().copy_text(slice_text(&browser.path_text, (lo, hi)));
            let mut next = String::with_capacity(browser.path_text.len());
            for (idx, ch) in browser.path_text.chars().enumerate() {
                if idx < lo || idx >= hi {
                    next.push(ch);
                }
            }
            browser.path_text = next;
            new_caret = Some(lo);
            ui.close();
        }
        if ui
            .add_enabled(has_text, egui::Button::new("Copy    Ctrl+C"))
            .clicked()
        {
            let text = selected_range
                .map(|r| slice_text(&browser.path_text, r))
                .unwrap_or_else(|| browser.path_text.clone());
            ui.ctx().copy_text(text);
            ui.close();
        }
        if ui.button("Paste    Ctrl+V").clicked() {
            #[cfg(windows)]
            let pasted = crate::native_shell::read_text();
            #[cfg(not(windows))]
            let pasted: Option<String> = None;
            if let Some(pasted) = pasted {
                let clean: String = pasted
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(32760)
                    .collect();
                if !clean.is_empty() {
                    let (lo, hi) = selected_range
                        .or_else(|| current_caret.map(|c| (c, c)))
                        .unwrap_or((0, total_chars));
                    let prefix: String = browser.path_text.chars().take(lo).collect();
                    let suffix: String = browser.path_text.chars().skip(hi).collect();
                    let caret = lo + clean.chars().count();
                    browser.path_text = format!("{prefix}{clean}{suffix}");
                    new_caret = Some(caret);
                }
            }
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(has_text, egui::Button::new("Select All    Ctrl+A"))
            .clicked()
        {
            menu_select_all = true;
            ui.close();
        }
    });
    if let Some(caret) = new_caret {
        output
            .state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(caret),
            )));
        output.state.clone().store(ui.ctx(), id);
        ui.ctx().request_repaint();
    }

    let address = &output.response;
    // Text-run children can be clipped. Publish the entire current path.
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_label("Folder path");
        node.set_value(browser.path_text.clone());
        node.add_action(egui::accesskit::Action::SetValue);
    });

    let select_all = std::mem::take(&mut browser.focus_path)
        || menu_select_all
        || address.double_clicked()
        || double_clicked_here
        || second_click_after_open;
    if select_all {
        address.request_focus();
        let len = browser.path_text.chars().count();
        output
            .state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(len),
            )));
        output.state.store(ui.ctx(), id);
        ui.ctx().request_repaint();
    }

    browser.editing |= address.has_focus();
    let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let submitted = (address.lost_focus() || address.has_focus()) && enter_pressed;
    let clicked_outside = !copy_clicked
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !bar_rect.contains(p))
        });
    if !submitted && (escape_pressed || clicked_outside) && browser.directory.is_some() {
        browser.cancel_address_edit();
        ui.ctx().memory_mut(|m| m.surrender_focus(id));
        return None;
    }
    let path = strip_outer_quotes(browser.path_text.trim());
    if submitted && !loading && !path.is_empty() {
        return Some(BrowserAction::Open(PathBuf::from(path)));
    }
    None
}

fn strip_outer_quotes(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(text)
        .trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_bar_has_zero_layout_shift_and_centered_breadcrumb_text() {
        let ctx = egui::Context::default();
        crate::viewer::Viewer::set_theme(&ctx);
        let mut browser = Browser::default();
        browser.directory = Some(PathBuf::from(r"D:\Photos\Processed_Images"));
        browser.path_text = r"D:\Photos\Processed_Images".into();

        let measure = |browser: &mut Browser, time: f64| {
            let mut next_y = 0.0_f32;
            let mut bar_center_y = 0.0_f32;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 400.))),
                    ..Default::default()
                },
                |ui| {
                    let top = ui.cursor().top();
                    bar_center_y = top + 14.0;
                    let _ = show(ui, browser, false);
                    next_y = ui.label("Below").rect.top();
                },
            );
            let text_center_y = output.shapes.iter().find_map(|s| {
                if let egui::Shape::Text(t) = &s.shape
                    && t.galley.text().contains("Processed_Images")
                {
                    return Some(t.visual_bounding_rect().center().y);
                }
                None
            });
            output.textures_delta.clear();
            (next_y, bar_center_y, text_center_y)
        };

        browser.address_open = false;
        let (y_bread, bar_cy, bread_text_cy) = measure(&mut browser, 0.0);
        browser.address_open = true;
        let (y_edit, _, edit_text_cy) = measure(&mut browser, 1.0);

        assert!(
            (y_bread - y_edit).abs() < 0.01,
            "Elements below address bar shifted vertically: breadcrumb={y_bread} vs edit={y_edit}"
        );
        let bread_cy = bread_text_cy.expect("breadcrumb text painted");
        assert!(
            (bread_cy - bar_cy).abs() <= 2.0,
            "Breadcrumb text not vertically centered: text_cy={bread_cy} vs bar_cy={bar_cy}"
        );
        if let Some(edit_cy) = edit_text_cy {
            assert!(
                (edit_cy - bar_cy).abs() <= 2.0,
                "Edit text not vertically centered: text_cy={edit_cy} vs bar_cy={bar_cy}"
            );
        }
    }
}
