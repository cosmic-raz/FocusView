//! Contextual Explorer and virtualized thumbnail filmstrip. No filesystem I/O
//! occurs here. Actions refer to canonical navigation indices, not row numbers.
#[path = "browser_ui/address.rs"]
mod address;
#[path = "browser_ui/explorer_item.rs"]
mod explorer_item;
#[path = "browser_ui/filmstrip.rs"]
mod filmstrip_ui;
use explorer_item::ViewMode;
pub use filmstrip_ui::show as filmstrip;

use crate::ui_accessibility::focus_visible;
use crate::{
    browser::{Browser, centered_offset},
    model::Navigation,
    preferences::Preferences,
    thumbnails::Thumbnails,
};
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use std::path::PathBuf;

const PANEL: Color32 = crate::ui_chrome::PANEL;
const INK: Color32 = crate::ui_chrome::TEXT_PRIMARY;
const MUTED: Color32 = crate::ui_chrome::TEXT_SECONDARY;
const ACCENT: Color32 = crate::ui_chrome::ACCENT;

pub enum BrowserAction {
    Open(PathBuf),
    ChooseFolder,
    History(usize, PathBuf),
    Select(usize),
    CompareWith(PathBuf),
    Refresh,
    Hide,
    File(crate::file_actions::FileCommand, PathBuf),
    DirectoryCommand(crate::file_actions::FileCommand),
    Favorite(crate::favorites_ui::Action),
    StartAiDrag(PathBuf, Option<egui::TextureId>, f32),
    #[cfg(windows)]
    DragFile(PathBuf, FileDrag),
}

#[cfg(windows)]
pub enum FileDrag {
    Native,
    Released(Pos2),
}

fn media_item_sense(ui: &Ui) -> Sense {
    if cfg!(windows) && !ui.input(|input| input.any_touches()) {
        Sense::click_and_drag()
    } else {
        Sense::click()
    }
}

#[cfg(windows)]
fn file_drag(
    response: &Response,
    excluded: Option<Rect>,
    panel_bounds: Rect,
    ai_drop_active: bool,
) -> Option<FileDrag> {
    let ctx = &response.ctx;
    let threshold = ctx.options(|options| options.input_options.max_click_dist);
    let threshold_squared = threshold * threshold;
    if !response.enabled() || egui::Popup::is_any_open(ctx) {
        return None;
    }
    let dragging = response.dragged_by(egui::PointerButton::Primary);
    let stopped = response.drag_stopped_by(egui::PointerButton::Primary);
    let (native, released) = ctx.input(|input| {
        if input.any_touches()
            || input.key_pressed(egui::Key::Escape)
            || input
                .raw
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Touch { .. }))
        {
            return (false, None);
        }
        let native = dragging
            && input
                .pointer
                .total_drag_delta()
                .is_some_and(|delta| delta.length_sq() > threshold_squared)
            && input.pointer.interact_pos().is_some_and(|point| {
                !input.viewport_rect().contains(point)
                    || ((!ai_drop_active || input.modifiers.alt)
                        && !panel_bounds.expand(8.0).contains(point))
            });
        if stopped {
            return (
                false,
                input.pointer.interact_pos().map(|point| (None, point)),
            );
        }
        // The system drag loop requires a pressed button. A complete gesture
        // in one input frame can still reach an in-viewer drop target.
        let mut press = None;
        let mut released = None;
        for event in &input.raw.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } = *event
            {
                if pressed {
                    press = Some(pos);
                    released = None;
                } else if let Some(start) = press.take()
                    && start.distance_sq(pos) > threshold_squared
                {
                    released = Some((Some(start), pos));
                }
            }
        }
        (native, released)
    });
    if native {
        return Some(FileDrag::Native);
    }
    let (start, end) = released?;
    let Some(start) = start else {
        return Some(FileDrag::Released(end));
    };
    let local = ctx
        .layer_transform_from_global(response.layer_id)
        .map_or(start, |transform| transform * start);
    (ctx.layer_id_at(start) == Some(response.layer_id)
        && response.interact_rect.contains(local)
        && !excluded.is_some_and(|rect| rect.contains(local)))
    .then_some(FileDrag::Released(end))
}

pub fn address_id() -> egui::Id {
    egui::Id::new("focusview-folder-address")
}
pub fn filter_id() -> egui::Id {
    egui::Id::new("focusview-folder-filter")
}
pub fn text_has_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(address_id()) || m.has_focus(filter_id()))
}
pub(crate) fn accept_accessible_value(
    ctx: &egui::Context,
    id: egui::Id,
    text: &mut String,
    limit: usize,
) {
    // egui's platform ValuePattern reports acceptance before the UI frame.
    // Explicitly honor SetValue for the bounded, non-password text field.
    let value = ctx.input(|i| {
        i.raw
            .events
            .iter()
            .filter_map(|event| {
                if let egui::Event::AccessKitActionRequest(request) = event
                    && request.target_node == egui::accesskit::NodeId(id.value())
                    && request.action == egui::accesskit::Action::SetValue
                    && let Some(egui::accesskit::ActionData::Value(value)) = &request.data
                {
                    Some(value.to_string())
                } else {
                    None
                }
            })
            .next_back()
    });
    if let Some(value) = value
        && !value.contains('\0')
        && value.chars().count() <= limit
    {
        *text = value;
    }
}
pub fn item_file_menu(ui: &mut Ui, folder: bool) -> Option<crate::file_actions::FileCommand> {
    use crate::file_actions::FileCommand as C;
    let mut chosen = None;
    for command in [
        C::CopyFile,
        C::CutFile,
        C::CopyPath,
        C::CopyImage,
        C::OpenWith,
        C::Favorite,
        C::Reveal,
        C::Rename,
        C::CopyTo,
        C::MoveTo,
        C::Recycle,
    ] {
        if folder && matches!(command, C::CopyImage | C::OpenWith) {
            continue;
        }
        if ui.button(command.label()).clicked() {
            chosen = Some(command);
            ui.close();
        }
    }
    if folder {
        ui.separator();
        for command in [C::Paste, C::NewFolder] {
            if ui.button(command.label()).clicked() {
                chosen = Some(command);
                ui.close();
            }
        }
    }
    chosen
}
fn explorer_empty_context_menu(response: &Response, actions: &mut Vec<BrowserAction>) {
    response.context_menu(|ui| {
        crate::ui_chrome::style_menu_popup(ui);
        use crate::file_actions::FileCommand as C;
        for (cmd, label) in [
            (C::NewFolder, "New folder"),
            (C::Paste, "Paste"),
            (C::Reveal, "Open in File Explorer"),
        ] {
            if ui.button(label).clicked() {
                actions.push(BrowserAction::DirectoryCommand(cmd));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Refresh").clicked() {
            actions.push(BrowserAction::Refresh);
            ui.close();
        }
    });
}
fn thumbnail_context_menu(
    response: &Response,
    nav: &Navigation,
    index: usize,
    actions: &mut Vec<BrowserAction>,
) {
    let path = &nav.files[index];
    response.context_menu(|ui| {
        crate::ui_chrome::style_menu_popup(ui);
        let captured =
            captured_external_target(ui.ctx(), response.id, path, response.secondary_clicked());
        let can_compare = nav
            .selected_path(crate::model::Pane::Primary)
            .is_some_and(|p| p != &captured);
        if ui
            .add_enabled(can_compare, egui::Button::new("Compare with current image"))
            .clicked()
        {
            actions.push(BrowserAction::CompareWith(captured));
            ui.close();
            return;
        }
        ui.separator();
        if let Some(command) = item_file_menu(ui, false) {
            actions.push(BrowserAction::File(command, captured));
        }
    });
}

#[derive(Clone)]
struct ExternalTarget {
    id: egui::Id,
    path: PathBuf,
}
fn external_target_id() -> egui::Id {
    egui::Id::new("focusview-captured-open-with-target")
}
/// Keep the source which opened a context menu, even if a watcher changes the
/// selected row/pane while that menu remains open. At most one path is retained.
pub fn captured_external_target(
    ctx: &egui::Context,
    id: egui::Id,
    path: &std::path::Path,
    fresh: bool,
) -> PathBuf {
    ctx.data_mut(|data| {
        let key = external_target_id();
        if !fresh
            && let Some(target) = data.get_temp::<ExternalTarget>(key)
            && target.id == id
        {
            return target.path;
        }
        let path = path.to_owned();
        data.insert_temp(
            key,
            ExternalTarget {
                id,
                path: path.clone(),
            },
        );
        path
    })
}
pub fn maintain_external_target(ctx: &egui::Context) {
    if !egui::Popup::is_any_open(ctx) {
        ctx.data_mut(|data| data.remove::<ExternalTarget>(external_target_id()));
    }
}

struct ItemLabel<'a> {
    name: &'a str,
    position: usize,
    total: usize,
    selected: bool,
    favorite: bool,
    wrapped: bool,
}
pub(crate) const EXPLORER_MIN_WIDTH: f32 = 200.;
pub(crate) const EXPLORER_MAX_WIDTH: f32 = 520.;

pub(crate) fn explorer_resize_id() -> egui::Id {
    egui::Id::new("focusview-explorer-resize")
}

fn explorer_list_back(response: &Response) -> bool {
    response.enabled()
        && response.has_focus()
        && !egui::Popup::is_any_open(&response.ctx)
        && response
            .ctx
            .memory(|memory| memory.top_modal_layer().is_none())
        && response.ctx.input(|input| {
            crate::viewer_shortcuts::pressed(
                &input.events,
                egui::Key::Backspace,
                egui::Modifiers::NONE,
            )
        })
}

pub fn explorer(
    ui: &mut Ui,
    browser: &mut Browser,
    nav: &Navigation,
    thumbs: &mut Thumbnails,
    prefs: &mut Preferences,
    loading: bool,
    ai_drop_active: bool,
) -> (Vec<BrowserAction>, Rect) {
    #[cfg(not(windows))]
    let _ = ai_drop_active;
    let mut actions = vec![];
    let mut list_back = false;
    let active = nav.active;
    let selected = nav.selected[active.index()];
    browser.editing = false;
    let response = egui::Panel::left("focusview-explorer-m3")
        .exact_size(
            prefs
                .explorer_width
                .clamp(EXPLORER_MIN_WIDTH, EXPLORER_MAX_WIDTH),
        )
        .resizable(false)
        .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin {
            left: 20,
            right: 20,
            top: 24,
            bottom: 16,
        }))
        .show(ui, |ui| {
            browser.rebuild_if_changed_with(&nav.files, &prefs.favorite_images);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    crate::ui_chrome::section_heading(ui, "EXPLORER");
                    let item_noun = if browser.allow_media && browser.has_non_image_media() {
                        "items"
                    } else {
                        "images"
                    };
                    let shown_items = browser.explorer_indices().len();
                    let shown_folders = browser.explorer_folder_indices().len();
                    let subtitle = if browser.has_active_filter() {
                        format!(
                            "{shown_folders} folders · {shown_items} of {} {item_noun}",
                            nav.files.len()
                        )
                    } else {
                        format!("{shown_folders} folders · {shown_items} {item_noun}")
                    };
                    ui.label(RichText::new(subtitle).size(9.).color(MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::ui_chrome::action(ui, true, "\u{e711}", "Close Explorer", "E", false)
                        .clicked()
                    {
                        actions.push(BrowserAction::Hide);
                    }
                });
            });
            ui.add_space(5.0);
            // Keep media reachable on short/high-zoom windows. Headers scroll
            // independently while the virtualized media viewport keeps space.
            egui::ScrollArea::vertical()
                .id_salt("explorer-controls-scroll")
                .min_scrolled_height(1.)
                .animated(false)
                .max_height((ui.available_height() - 120.).max(36.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        // Six fixed icon targets fit the normal dock even
                        // when the header reserves a vertical scrollbar.
                        let gap = ((ui.available_width() - 193.) / 5.).clamp(2., 5.);
                        ui.spacing_mut().item_spacing.x = gap;
                        let back = browser.history.back();
                        let forward = browser.history.forward();
                        if crate::ui_chrome::action(
                            ui,
                            !loading && back.is_some(),
                            "\u{e72b}",
                            "Back to previous folder",
                            "Alt+Left",
                            false,
                        )
                        .clicked()
                            && let Some((index, path)) = back
                        {
                            actions.push(BrowserAction::History(index, path));
                        }
                        if crate::ui_chrome::action(
                            ui,
                            !loading && forward.is_some(),
                            "\u{e72a}",
                            "Forward to next folder",
                            "Alt+Right",
                            false,
                        )
                        .clicked()
                            && let Some((index, path)) = forward
                        {
                            actions.push(BrowserAction::History(index, path));
                        }
                        let parent = browser
                            .directory
                            .as_ref()
                            .and_then(|p| p.parent())
                            .map(|p| p.to_path_buf());
                        if crate::ui_chrome::action(
                            ui,
                            !loading && parent.is_some(),
                            "\u{e74a}",
                            "Up one folder",
                            "Alt+Up",
                            false,
                        )
                        .clicked()
                            && let Some(parent) = parent
                        {
                            actions.push(BrowserAction::Open(parent));
                        }
                        if crate::ui_chrome::action(
                            ui,
                            !loading && browser.directory.is_some(),
                            "\u{e72c}",
                            "Refresh folder",
                            "F5",
                            false,
                        )
                        .clicked()
                        {
                            actions.push(BrowserAction::Refresh);
                        }
                        if let Some(action) = browser.favorites.button(
                            ui,
                            &prefs.favorite_folders,
                            &prefs.favorite_images,
                            browser.directory.as_deref(),
                        ) {
                            actions.push(BrowserAction::Favorite(action));
                        }
                        if crate::ui_chrome::action(
                            ui,
                            !loading,
                            "\u{e8b7}",
                            "Choose folder",
                            "",
                            false,
                        )
                        .clicked()
                        {
                            actions.push(BrowserAction::ChooseFolder);
                        }
                    });
                    ui.add_space(6.);
                    if let Some(action) = address::show(ui, browser, loading) {
                        actions.push(action);
                    }
                    ui.add_space(4.);
                    accept_accessible_value(ui.ctx(), filter_id(), &mut browser.query, 4096);
                    let mode = ViewMode::from_preferences(prefs);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        ui.spacing_mut().button_padding = vec2(4., 3.);
                        ui.spacing_mut().interact_size = vec2(0., 24.);
                        let has_filter = !browser.query.is_empty();
                        // Fixed-width obsidian filter box with inline × clear so typing NEVER
                        // shifts the List/Icons/Compact buttons or wraps rows below.
                        let filter_w = (ui.available_width() - 129.).max(64.);
                        let (box_rect, _) =
                            ui.allocate_exact_size(vec2(filter_w, 24.), Sense::hover());
                        ui.painter()
                            .rect_filled(box_rect, 4., crate::ui_chrome::SURFACE);
                        ui.painter().rect_stroke(
                            box_rect,
                            4.,
                            Stroke::new(1., crate::ui_chrome::BORDER),
                            egui::StrokeKind::Inside,
                        );
                        let clear_w = if has_filter { 20. } else { 0. };
                        let input_h = 18.0_f32;
                        let input_rect = Rect::from_min_size(
                            pos2(box_rect.left() + 6., box_rect.center().y - input_h * 0.5),
                            vec2((box_rect.width() - 10. - clear_w).max(20.), input_h),
                        );
                        let mut filter_child = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt("explorer-filter-input")
                                .max_rect(input_rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        let filter = filter_child.add(
                            egui::TextEdit::singleline(&mut browser.query)
                                .id(filter_id())
                                .frame(egui::Frame::NONE)
                                .event_filter(egui::EventFilter {
                                    horizontal_arrows: true,
                                    vertical_arrows: true,
                                    escape: true,
                                    ..Default::default()
                                })
                                .font(FontId::proportional(10.5))
                                .vertical_align(egui::Align::Center)
                                .desired_width(input_rect.width())
                                .char_limit(4096)
                                .hint_text(
                                    egui::RichText::new("Filter this folder")
                                        .size(10.)
                                        .color(crate::ui_chrome::TEXT_MUTED),
                                ),
                        );
                        if filter.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            if !browser.query.is_empty() {
                                browser.query.clear();
                            } else {
                                ui.ctx().memory_mut(|m| m.surrender_focus(filter_id()));
                            }
                        }
                        browser.editing |= filter.has_focus();
                        if has_filter {
                            let clear_rect = Rect::from_min_max(
                                pos2(box_rect.right() - 20., box_rect.top() + 1.),
                                pos2(box_rect.right() - 2., box_rect.bottom() - 1.),
                            );
                            let mut clear_child = ui.new_child(
                                egui::UiBuilder::new()
                                    .id_salt("explorer-filter-clear")
                                    .max_rect(clear_rect)
                                    .layout(egui::Layout::centered_and_justified(
                                        egui::Direction::LeftToRight,
                                    )),
                            );
                            let clear = focus_visible(
                                clear_child
                                    .add(egui::Button::new("").frame_when_inactive(false))
                                    .on_hover_text("Clear filter (Esc)"),
                            );
                            crate::ui_chrome::icons::paint(
                                clear_child.painter(),
                                clear.rect,
                                8.5,
                                crate::ui_chrome::Icon::Close,
                                if clear.hovered() { INK } else { MUTED },
                            );
                            ui.ctx().accesskit_node_builder(clear.id, |node| {
                                node.set_label("Clear folder filter");
                            });
                            if clear.clicked() {
                                browser.query.clear();
                                filter.request_focus();
                            }
                        }
                        ui.add_space(2.);
                        if mode.controls(ui, prefs) {
                            browser.reveal_explorer = true;
                        }
                    });
                    ui.ctx().accesskit_node_builder(filter_id(), |node| {
                        node.set_label("Filter folder contents");
                        node.set_value(browser.query.clone());
                        node.add_action(egui::accesskit::Action::SetValue);
                    });
                    ui.add_space(4.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.;
                        ui.spacing_mut().button_padding = vec2(6., 2.);
                        if browser.allow_media {
                            for option in crate::browser::MediaFilter::ALL {
                                let selected = browser.media_filter == option;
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
                                let resp = focus_visible(
                                    ui.add(
                                        egui::Button::new(
                                            RichText::new(option.label()).size(9.5).color(fg),
                                        )
                                        .min_size(vec2(0., 21.))
                                        .fill(fill)
                                        .stroke(Stroke::new(1., border))
                                        .corner_radius(3),
                                    ),
                                );
                                resp.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::WidgetType::SelectableLabel,
                                        ui.is_enabled(),
                                        selected,
                                        format!("Filter {}", option.label()),
                                    )
                                });
                                if resp.clicked() {
                                    browser.media_filter = option;
                                }
                            }
                        }
                        // Favorites filter chip (always available)
                        let fav_on = browser.favorites_only;
                        let (fav_rect, fav_resp) =
                            ui.allocate_exact_size(vec2(24., 21.), Sense::click());
                        let fav_resp = focus_visible(fav_resp).on_hover_text(if fav_on {
                            "Showing favorited items only (click to show all)"
                        } else {
                            "Filter to favorited items"
                        });
                        ui.painter().rect_filled(
                            fav_rect,
                            3.,
                            if fav_on {
                                crate::ui_chrome::ACCENT_SURFACE
                            } else {
                                crate::ui_chrome::MENU_SURFACE
                            },
                        );
                        ui.painter().rect_stroke(
                            fav_rect,
                            3.,
                            Stroke::new(
                                1.,
                                if fav_on {
                                    crate::ui_chrome::ACCENT_HAIRLINE
                                } else {
                                    crate::ui_chrome::BORDER
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        crate::ui_chrome::icons::paint(
                            ui.painter(),
                            fav_rect,
                            11.,
                            if fav_on {
                                crate::ui_chrome::Icon::StarFilled
                            } else {
                                crate::ui_chrome::Icon::StarOutline
                            },
                            if fav_on { ACCENT } else { MUTED },
                        );
                        if fav_resp.clicked() {
                            browser.favorites_only = !browser.favorites_only;
                        }

                        // Right-aligned compact Sort menu directly inside Explorer
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let sort_tip = format!(
                                "Sort: {} ({})",
                                browser.sort_field.label(),
                                if browser.descending { "Z→A" } else { "A→Z" }
                            );
                            let (sort_rect, sort_resp) =
                                ui.allocate_exact_size(vec2(24., 21.), Sense::click());
                            let sort_resp = focus_visible(sort_resp).on_hover_text(sort_tip);
                            let active_sort = browser.sort_field != crate::browser::SortField::Name
                                || browser.descending;
                            ui.painter().rect_filled(
                                sort_rect,
                                3.,
                                if sort_resp.hovered() {
                                    crate::ui_chrome::SURFACE_HOVER
                                } else {
                                    crate::ui_chrome::MENU_SURFACE
                                },
                            );
                            ui.painter().rect_stroke(
                                sort_rect,
                                3.,
                                Stroke::new(
                                    1.,
                                    if active_sort {
                                        crate::ui_chrome::ACCENT_HAIRLINE
                                    } else {
                                        crate::ui_chrome::BORDER
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            crate::ui_chrome::icons::paint(
                                ui.painter(),
                                sort_rect,
                                11.5,
                                crate::ui_chrome::Icon::Sort,
                                if active_sort {
                                    ACCENT
                                } else if sort_resp.hovered() {
                                    INK
                                } else {
                                    MUTED
                                },
                            );
                            egui::Popup::menu(&sort_resp).show(|ui| {
                                crate::ui_chrome::style_menu_popup(ui);
                                ui.set_min_width(148.);
                                crate::ui_chrome::section_heading(ui, "SORT BY");
                                for field in [
                                    crate::browser::SortField::Name,
                                    crate::browser::SortField::Modified,
                                    crate::browser::SortField::Created,
                                    crate::browser::SortField::Size,
                                ] {
                                    if crate::ui_chrome::menu_selectable_value(
                                        ui,
                                        &mut browser.sort_field,
                                        field,
                                        field.label(),
                                    )
                                    .clicked()
                                    {
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                crate::ui_chrome::section_heading(ui, "ORDER");
                                if crate::ui_chrome::menu_selectable_value(
                                    ui,
                                    &mut browser.descending,
                                    false,
                                    "Ascending",
                                )
                                .clicked()
                                {
                                    ui.close();
                                }
                                if crate::ui_chrome::menu_selectable_value(
                                    ui,
                                    &mut browser.descending,
                                    true,
                                    "Descending",
                                )
                                .clicked()
                                {
                                    ui.close();
                                }
                            });
                        });
                    });
                    browser.rebuild_if_changed_with(&nav.files, &prefs.favorite_images);
                    prefs.descending = browser.descending;
                    prefs.sort_field = browser.sort_field;
                });
            ui.add_space(6.);
            ui.separator();
            ui.add_space(6.);
            let folder_indices = browser.explorer_folder_indices().to_vec();
            let folder_count = folder_indices.len();
            let total = browser.explorer_indices().len();
            let total_entries = folder_count + total;
            if loading {
                ui.label(RichText::new("Updating folder…").color(ACCENT));
            }
            let position = browser.explorer_position(selected);
            if total_entries > 0 && selected.is_some() && position.is_none() {
                ui.label(
                    RichText::new("Current image is outside this filter")
                        .size(11.0)
                        .color(ACCENT),
                );
            }
            let row_viewport_height = (ui.available_height() - 29.).max(1.);
            if total_entries == 0 {
                let (empty_rect, empty_resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), row_viewport_height),
                    Sense::click(),
                );
                let mut empty_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("explorer-empty-state")
                        .max_rect(empty_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                empty_ui.add_space(18.0);
                let empty_msg = if browser.favorites_only {
                    "No favorited items in this folder"
                } else if !browser.query.trim().is_empty() {
                    "No items match this filter"
                } else if browser.allow_media {
                    match browser.media_filter {
                        crate::browser::MediaFilter::All => "No supported media in this folder",
                        crate::browser::MediaFilter::Images => "No images in this folder",
                        crate::browser::MediaFilter::Video => "No videos in this folder",
                        crate::browser::MediaFilter::Audio => "No audio files in this folder",
                    }
                } else {
                    "No supported images in this folder"
                };
                empty_ui.label(RichText::new(empty_msg).color(MUTED));
                if browser.has_active_filter() {
                    empty_ui.add_space(6.);
                    if focus_visible(
                        empty_ui.add(
                            egui::Button::new(RichText::new("Clear filter").size(10.).color(INK))
                                .fill(crate::ui_chrome::SURFACE)
                                .stroke(Stroke::new(1., crate::ui_chrome::BORDER))
                                .corner_radius(4),
                        ),
                    )
                    .clicked()
                    {
                        browser.clear_filters();
                    }
                }
                if browser.directory.is_some() {
                    explorer_empty_context_menu(&empty_resp, &mut actions);
                }
            } else {
                let width = ui.available_width();
                let gap = ui.spacing().item_spacing.x;
                let mode = ViewMode::from_preferences(prefs);
                let (columns, row_height) = mode.layout(width, prefs.thumbnail_width, gap);
                let rows = total_entries.div_ceil(columns);
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("explorer-images-m3")
                    .min_scrolled_height(1.)
                    .max_height(row_viewport_height)
                    .auto_shrink([false, false])
                    .animated(false);
                if browser.reveal_explorer {
                    if let Some(position) = position {
                        scroll = scroll.vertical_scroll_offset(centered_offset(
                            (folder_count + position) / columns,
                            row_viewport_height,
                            row_height + ui.spacing().item_spacing.y,
                            rows,
                        ));
                    }
                    browser.reveal_explorer = false;
                }
                let mut focused_file = None;
                let indices = browser.explorer_indices();
                let scroll_out = ui
                    .add_enabled_ui(!loading, |ui| {
                        scroll.show_rows(ui, row_height, rows, |ui, visible_rows| {
                            let item_width = ((ui.available_width() - gap * (columns - 1) as f32)
                                / columns as f32)
                                .max(1.);
                            for row in visible_rows {
                                ui.horizontal(|ui| {
                                    for column in 0..columns {
                                        let slot = row * columns + column;
                                        if slot >= total_entries {
                                            break;
                                        }
                                        let (rect, _) = ui.allocate_exact_size(
                                            vec2(item_width, row_height),
                                            Sense::hover(),
                                        );
                                        if let Some(&folder_idx) = folder_indices.get(slot) {
                                            let folder = &browser.folders[folder_idx];
                                            let response = explorer_item::show_folder(
                                                ui,
                                                rect,
                                                folder,
                                                slot,
                                                folder_count,
                                                mode,
                                                ui.make_persistent_id(("explorer-folder", folder)),
                                            );
                                            if response.clicked() {
                                                actions.push(BrowserAction::Open(folder.clone()));
                                            }
                                            list_back |= explorer_list_back(&response);
                                            response.context_menu(|ui| {
                                                crate::ui_chrome::style_menu_popup(ui);
                                                if let Some(command) = item_file_menu(ui, true) {
                                                    actions.push(BrowserAction::File(
                                                        command,
                                                        folder.clone(),
                                                    ));
                                                }
                                            });
                                            continue;
                                        }
                                        let visible = slot - folder_count;
                                        let Some(&index) = indices.get(visible) else {
                                            break;
                                        };
                                        let path = &nav.files[index];
                                        let thumb = thumbs.get(path);
                                        let thumb_tex = thumb.texture;
                                        let thumb_aspect = if thumb.size.y > 0. {
                                            (thumb.size.x / thumb.size.y).clamp(0.4, 2.5)
                                        } else {
                                            1.33
                                        };
                                        let (response, toggled_favorite) = explorer_item::show(
                                            ui,
                                            rect,
                                            explorer_item::Item {
                                                label: ItemLabel {
                                                    name: &browser.names[index],
                                                    position: visible,
                                                    total,
                                                    selected: selected == Some(index),
                                                    favorite: prefs.favorite_images.contains(path),
                                                    wrapped: false,
                                                },
                                                path,
                                                thumb,
                                                facts: browser.file_facts(index),
                                            },
                                            mode,
                                            ui.make_persistent_id(("explorer-image", path)),
                                        );
                                        if response.drag_started_by(egui::PointerButton::Primary)
                                            && crate::m5_formats::image(path)
                                        {
                                            actions.push(BrowserAction::StartAiDrag(
                                                path.clone(),
                                                thumb_tex,
                                                thumb_aspect,
                                            ));
                                        }
                                        #[cfg(windows)]
                                        if let Some(drag) = file_drag(
                                            &response,
                                            Some(explorer_item::favorite_bounds(rect, mode)),
                                            ui.max_rect(),
                                            ai_drop_active,
                                        ) {
                                            actions
                                                .push(BrowserAction::DragFile(path.clone(), drag));
                                        }
                                        if toggled_favorite {
                                            actions.push(BrowserAction::File(
                                                crate::file_actions::FileCommand::Favorite,
                                                path.clone(),
                                            ));
                                        } else if response.clicked() {
                                            actions.push(BrowserAction::Select(index));
                                        }
                                        if response.has_focus() {
                                            focused_file =
                                                Some((response.id, nav.files[index].clone()));
                                        }
                                        list_back |= explorer_list_back(&response);
                                        thumbnail_context_menu(&response, nav, index, &mut actions);
                                    }
                                });
                            }
                        })
                    })
                    .inner;
                if browser.directory.is_some() {
                    let unused_top = (scroll_out.inner_rect.top() + scroll_out.content_size.y)
                        .min(scroll_out.inner_rect.bottom());
                    let empty_tail = Rect::from_min_max(
                        pos2(scroll_out.inner_rect.left(), unused_top),
                        scroll_out.inner_rect.max,
                    );
                    if empty_tail.height() > 6. {
                        let bg = ui.interact(
                            empty_tail,
                            ui.make_persistent_id("explorer-list-bg"),
                            Sense::click(),
                        );
                        explorer_empty_context_menu(&bg, &mut actions);
                    }
                }
                if focused_file.is_some() {
                    browser.focused_file = focused_file;
                }
            }
            let footer_noun = if browser.allow_media && browser.has_non_image_media() {
                "ITEMS"
            } else {
                "IMAGES"
            };
            let counts = format!(
                "{} {footer_noun} · {} FOLDERS",
                nav.files.len(),
                browser.folders.len()
            );
            ui.horizontal(|ui| {
                let filtered = browser.has_active_filter();
                let count = if !filtered {
                    counts
                } else {
                    format!("{total} SHOWN · {counts}")
                };
                let caption = |text| {
                    RichText::new(text)
                        .size(8.)
                        .extra_letter_spacing(0.6)
                        .color(MUTED)
                };
                ui.label(caption(count));
                if let Some(space) = browser.drive_space {
                    let mut value = space.available as f64;
                    let mut unit = "B";
                    for next in ["KB", "MB", "GB", "TB"] {
                        if value < 1024. {
                            break;
                        }
                        value /= 1024.;
                        unit = next;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(caption(format!(
                                "{}: {value:.0} {unit} FREE",
                                space.letter
                            )))
                            .truncate(),
                        );
                    });
                }
            });
        });
    browser.explorer_bounds = Some(response.response.rect);
    if list_back
        && !loading
        && let Some((index, path)) = browser.history.back()
    {
        actions.push(BrowserAction::History(index, path));
    }
    (actions, response.response.rect)
}
