//! Shared minimalistic industrial shell metrics, palette tokens, and vector icon controls.
use eframe::egui::{self, Color32, FontFamily, FontId, Response, RichText, Stroke, Ui, pos2, vec2};
#[path = "ui_icon_transform.rs"]
mod icon_transform;
#[path = "ui_icons.rs"]
pub mod icons;
pub use icon_transform::GlyphTransform;
pub use icons::{Icon, SPARKLE_GLYPH};

pub const ICON_FONT: &str = "focusview-fluent";

// Warm obsidian industrial palette — pure neutral blacks, warm cream text,
// and signature FocusView vermilion-orange used strictly as hairlines & subtle tints.
pub const CANVAS: Color32 = Color32::from_rgb(7, 7, 7); // #070707
pub const PANEL: Color32 = Color32::from_rgb(18, 18, 18); // #121212
pub const MENU_SURFACE: Color32 = Color32::from_rgb(22, 21, 20); // #161514
pub const MENU_BORDER: Color32 = Color32::from_rgb(42, 40, 38); // #2A2826
pub const SURFACE: Color32 = Color32::from_rgb(26, 25, 24); // #1A1918
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(35, 34, 32); // #232220
pub const SURFACE_ACTIVE: Color32 = Color32::from_rgb(43, 41, 38); // #2B2926
pub const BORDER: Color32 = Color32::from_rgb(34, 34, 34); // #222222
pub const BORDER_HOVER: Color32 = Color32::from_rgb(58, 55, 51); // #3A3733

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(245, 245, 220); // #F5F5DC (warm cream)
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(155, 151, 135); // #9B9787 (warm stone)
pub const TEXT_MUTED: Color32 = Color32::from_rgb(106, 102, 90); // #6A665A (muted stone)

// Signature FocusView vermilion-orange — never used as a full-saturation button/row fill.
pub const ACCENT: Color32 = Color32::from_rgb(245, 85, 26); // #F5551A
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(255, 108, 52); // #FF6C34
pub const ACCENT_SURFACE: Color32 = Color32::from_rgb(31, 23, 19); // #1F1713
#[allow(dead_code)]
pub const ACCENT_TINT: Color32 = Color32::from_rgba_premultiplied(27, 9, 3, 28);
pub const ACCENT_HAIRLINE: Color32 = Color32::from_rgba_premultiplied(168, 58, 18, 175);

pub const DIMMED: Color32 = TEXT_SECONDARY;

// Pinned MainPage.xaml's Wide/Narrow states switch at 1024 logical points.
pub fn title_height(width: f32) -> f32 {
    if width >= 1024. { 40. } else { 32. }
}

pub fn window_label() -> String {
    format!(
        "FocusView · {}",
        option_env!("FOCUSVIEW_BUILD_IDENTITY").unwrap_or("development")
    )
}

#[cfg(test)]
const TOOLBAR_WIDTH: f32 = 408.;
pub const TOOLBAR_HEIGHT: f32 = 42.;
pub const RIGHT_DOCK_DEFAULT_WIDTH: f32 = 260.;
pub const AGENT_DOCK_DEFAULT_WIDTH: f32 = 308.;
pub const RIGHT_DOCK_MIN_WIDTH: f32 = 220.;
pub const RIGHT_DOCK_MAX_WIDTH: f32 = 520.;

pub fn right_dock_width_limit(available: f32) -> f32 {
    const VIEWER_MIN_WIDTH: f32 = 360.;
    // Match the pinned wide dock and keep its controls usable at compact zoom.
    let compact = (available * 0.45).min(RIGHT_DOCK_MIN_WIDTH);
    (available - VIEWER_MIN_WIDTH)
        .max(compact)
        .min(RIGHT_DOCK_MAX_WIDTH)
}

pub fn apply_industrial_visuals(visuals: &mut egui::Visuals) {
    visuals.panel_fill = PANEL;
    visuals.window_fill = MENU_SURFACE;
    visuals.window_stroke = Stroke::new(1., MENU_BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(6);
    visuals.menu_corner_radius = egui::CornerRadius::same(6);
    visuals.extreme_bg_color = CANVAS;
    visuals.faint_bg_color = PANEL;
    visuals.code_bg_color = SURFACE;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = ACCENT_HOVER;

    // Active selections use elevated dark warm surface (#1E1B18) with high-contrast text — never bright orange fill.
    visuals.selection.bg_fill = ACCENT_SURFACE;
    visuals.selection.stroke = Stroke::new(1., TEXT_PRIMARY);

    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1., BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1., TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);

    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1., BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.25, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.weak_bg_fill = SURFACE_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1., BORDER_HOVER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.25, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = SURFACE_ACTIVE;
    visuals.widgets.active.weak_bg_fill = SURFACE_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1., ACCENT_HAIRLINE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.25, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = SURFACE_HOVER;
    visuals.widgets.open.weak_bg_fill = SURFACE_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1., ACCENT_HAIRLINE);
    visuals.widgets.open.fg_stroke = Stroke::new(1.25, TEXT_PRIMARY);
    visuals.widgets.open.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.open.expansion = 0.0;
}

pub fn menu_row_text(ui: &Ui, label: &str, glyph: &str) -> egui::text::LayoutJob {
    let color = ui.visuals().text_color();
    let mut text = egui::text::LayoutJob::default();
    if Icon::from_glyph(glyph).is_some() {
        // Reserve clean 24 px leading slot for the vector painter icon.
        text.append(
            label,
            24.,
            egui::TextFormat::simple(FontId::proportional(12.), color),
        );
        return text;
    }
    let icon = font(14.);
    let width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(glyph.to_owned(), icon.clone(), color)
            .size()
            .x
    });
    text.append(glyph, 0., egui::TextFormat::simple(icon, color));
    text.append(
        label,
        (24. - width).max(0.),
        egui::TextFormat::simple(FontId::proportional(12.), color),
    );
    text
}

pub fn paint_menu_row_icon(ui: &Ui, response: &Response, glyph: &str) {
    if let Some(icon) = Icon::from_glyph(glyph) {
        let color = if !response.enabled() {
            TEXT_MUTED
        } else if response.hovered() || response.has_focus() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let icon_rect = Rect_leading_icon(response.rect, ui.spacing().button_padding.x);
        icons::paint(ui.painter(), icon_rect, 13.5, icon, color);
    }
}

#[allow(non_snake_case)]
fn Rect_leading_icon(row_rect: egui::Rect, pad_x: f32) -> egui::Rect {
    egui::Rect::from_center_size(
        pos2(row_rect.left() + pad_x + 7.5, row_rect.center().y),
        vec2(15., 15.),
    )
}

/// Paints a sleek 2 px left industrial-orange indicator bar on selected menu / list / dropdown rows.
pub fn paint_selection_indicator(painter: &egui::Painter, rect: egui::Rect) {
    let bar = egui::Rect::from_min_max(
        pos2(rect.left() + 1.0, rect.top() + 5.0),
        pos2(rect.left() + 3.0, rect.bottom() - 5.0),
    );
    painter.rect_filled(bar, 1.0, ACCENT);
}

/// Sleek industrial menu / popup selectable row with matte hover and 2 px left orange active bar.
pub fn menu_selectable(ui: &mut Ui, selected: bool, label: &str) -> Response {
    let response = ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(12., 4.);
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
        ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
        ui.visuals_mut().selection.bg_fill = ACCENT_SURFACE;
        ui.visuals_mut().selection.stroke = Stroke::new(1., TEXT_PRIMARY);
        ui.selectable_label(selected, RichText::new(label).size(12.))
    });
    let response = response.inner;
    if selected {
        paint_selection_indicator(ui.painter(), response.rect);
    }
    response
}

pub fn menu_selectable_value<Value: PartialEq>(
    ui: &mut Ui,
    current: &mut Value,
    selected_value: Value,
    label: &str,
) -> Response {
    let is_selected = *current == selected_value;
    let mut response = menu_selectable(ui, is_selected, label);
    if response.clicked() && !is_selected {
        *current = selected_value;
        response.mark_changed();
    }
    response
}

pub fn style_menu_popup(ui: &mut Ui) {
    ui.visuals_mut().window_fill = MENU_SURFACE;
    ui.visuals_mut().window_stroke = Stroke::new(1., MENU_BORDER);
    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
    ui.visuals_mut().widgets.hovered.weak_bg_fill = SURFACE_HOVER;
    ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
    ui.visuals_mut().widgets.active.weak_bg_fill = SURFACE_ACTIVE;
    ui.visuals_mut().widgets.active.bg_stroke = Stroke::new(1., ACCENT_HAIRLINE);
    ui.visuals_mut().selection.bg_fill = ACCENT_SURFACE;
    ui.visuals_mut().selection.stroke = Stroke::new(1., TEXT_PRIMARY);
    let current_height = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = current_height.max(27.);
    ui.spacing_mut().button_padding = vec2(10., 4.);
    ui.spacing_mut().item_spacing.y = 2.;
}

pub fn compact_controls(ui: &mut Ui) {
    let style = ui.style_mut();
    style.spacing.interact_size.y = 27.;
    style.spacing.button_padding = vec2(10., 4.);
    style.spacing.combo_width = 112.;
    style.visuals.widgets.inactive.bg_fill = SURFACE;
    style.visuals.widgets.inactive.weak_bg_fill = SURFACE;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1., BORDER);
    style.visuals.widgets.hovered.bg_fill = SURFACE_HOVER;
    style.visuals.widgets.hovered.weak_bg_fill = SURFACE_HOVER;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1., Color32::from_rgb(56, 56, 64));
    style.visuals.widgets.active.bg_fill = SURFACE_ACTIVE;
    style.visuals.widgets.active.weak_bg_fill = SURFACE_ACTIVE;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1., ACCENT_HAIRLINE);
    style.visuals.widgets.open.bg_fill = SURFACE_HOVER;
    style.visuals.widgets.open.weak_bg_fill = SURFACE_HOVER;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1., ACCENT_HAIRLINE);
    style.visuals.selection.bg_fill = ACCENT_SURFACE;
    style.visuals.selection.stroke = Stroke::new(1., TEXT_PRIMARY);
}

pub fn settings_card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1., BORDER))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(14, 11))
}

pub fn settings_field_label(ui: &mut Ui, name: &str) -> egui::Response {
    ui.label(RichText::new(name).size(10.5).color(TEXT_SECONDARY))
}

pub fn section_heading(ui: &mut Ui, label: &str) {
    ui.label(
        RichText::new(label)
            .size(9.5)
            .extra_letter_spacing(1.6)
            .strong()
            .color(ACCENT),
    );
}

pub fn field_caption(ui: &mut Ui, label: &str) {
    ui.label(
        RichText::new(label)
            .size(9.)
            .line_height(Some(11.))
            .extra_letter_spacing(1.2)
            .color(TEXT_SECONDARY),
    );
}

pub fn toolbar_id() -> egui::Id {
    egui::Id::new("focusview-floating-toolbar")
}
/// Test fixture reveal; real keyboard input uses the retained keyboard state.
#[cfg(test)]
pub fn reveal_toolbar(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(toolbar_id().with("reveal"), true));
}
pub fn toolbar_appearance(
    ctx: &egui::Context,
    stage: egui::Rect,
    width: f32,
    locked: bool,
) -> crate::toolbar_proximity::Appearance {
    let id = toolbar_id();
    let zone = egui::Rect::from_center_size(
        stage.center_bottom() - egui::vec2(0., 48.),
        egui::vec2((width + 48.).min(stage.width()), 96.),
    );
    // Focus traversal reveals the commands. Ctrl+Tab switches comparison panes.
    let keyboard = ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE | egui::Modifiers::SHIFT,
                    ..
                }
            )
        })
    });
    let pointer_event = ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerMoved(_)
                    | egui::Event::PointerButton { .. }
                    | egui::Event::PointerGone
            )
        })
    });
    let keyboard_reveal = ctx.data_mut(|data| {
        let key = id.with("keyboard-reveal");
        let mut revealed = data.get_temp::<bool>(key).unwrap_or(false);
        if keyboard {
            revealed = true;
        } else if pointer_event {
            revealed = false;
        }
        data.insert_temp(key, revealed);
        revealed
    });
    let pointer = ctx
        .input(|i| i.pointer.hover_pos())
        .is_some_and(|p| zone.contains(p));
    let focus = ctx
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .is_some_and(|r| r.layer_id == egui::LayerId::new(egui::Order::Foreground, id));
    let now = ctx.input(|i| i.time);
    let animations = ctx.style_of(ctx.theme()).animation_time > 0.;
    let reveal = ctx
        .data_mut(|d| d.remove_temp::<bool>(id.with("reveal")))
        .unwrap_or(false);
    let popup = egui::Popup::is_any_open(ctx);
    let appearance = ctx.data_mut(|d| {
        let mut state = d
            .get_temp::<crate::toolbar_proximity::State>(id.with("state"))
            .unwrap_or_default();
        let appearance = state.update(
            now,
            pointer || focus || keyboard_reveal || reveal || locked || popup,
            animations,
        );
        d.insert_temp(id.with("state"), state);
        appearance
    });
    if let Some(delay) = appearance.repaint_in {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay));
    }
    appearance
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICON_FONT.into()))
}

pub fn action(
    ui: &mut Ui,
    enabled: bool,
    glyph: &str,
    name: &str,
    shortcut: &str,
    selected: bool,
) -> Response {
    transformed_action(
        ui,
        enabled,
        glyph,
        name,
        shortcut,
        selected,
        GlyphTransform::Identity,
    )
}

/// Draw after the popup is processed so the toggle reflects its actual lifetime.
pub fn menu_toggle(
    ui: &mut Ui,
    glyph: &str,
    name: &str,
    show: impl FnOnce(&mut Ui, &Response) -> bool,
) {
    let (_, rect) = ui.allocate_space(vec2(32., 32.));
    let response = ui.interact(rect, ui.make_persistent_id(name), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
    let open = show(ui, &response);
    let (fill, glyph_color) = if open {
        (ACCENT_SURFACE, ACCENT)
    } else if response.hovered() {
        (SURFACE_HOVER, TEXT_PRIMARY)
    } else {
        (Color32::TRANSPARENT, DIMMED)
    };
    let outline = if open || (response.has_focus() && !response.hovered()) {
        Stroke::new(1., ACCENT_HAIRLINE)
    } else {
        Stroke::NONE
    };
    ui.painter()
        .rect(rect, 4., fill, outline, egui::StrokeKind::Inside);
    if !icons::paint_glyph(
        ui.painter(),
        rect,
        14.5,
        glyph,
        glyph_color,
        GlyphTransform::Identity,
    ) {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            font(14.),
            glyph_color,
        );
    }
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_expanded(open);
        node.set_toggled(open.into());
    });
    crate::ui_accessibility::focus_visible(response).on_hover_text("More image actions");
}

/// Panel visibility belongs in the accessible state. The pinned toolbar keeps
/// its neutral idle glyph when a panel is open.
pub fn panel_toggle(ui: &mut Ui, glyph: &str, name: &str, shortcut: &str, open: bool) -> Response {
    render_action(
        ui,
        true,
        glyph,
        name,
        shortcut,
        ActionState::Neutral(open),
        GlyphTransform::Identity,
    )
}

enum ActionState {
    Neutral(bool),
    Highlighted,
}

pub fn transformed_action(
    ui: &mut Ui,
    enabled: bool,
    glyph: &str,
    name: &str,
    shortcut: &str,
    selected: bool,
    transform: GlyphTransform,
) -> Response {
    let state = if selected {
        ActionState::Highlighted
    } else {
        ActionState::Neutral(false)
    };
    render_action(ui, enabled, glyph, name, shortcut, state, transform)
}

fn render_action(
    ui: &mut Ui,
    enabled: bool,
    glyph: &str,
    name: &str,
    shortcut: &str,
    state: ActionState,
    transform: GlyphTransform,
) -> Response {
    let (toggled, idle_color) = match state {
        ActionState::Neutral(toggled) => (toggled, DIMMED),
        ActionState::Highlighted => (true, ACCENT),
    };
    let vector_icon = Icon::from_glyph(glyph);
    let response = ui
        .push_id(name, |ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            widgets.inactive.bg_stroke = Stroke::NONE;
            widgets.inactive.fg_stroke.color = idle_color;
            widgets.hovered.weak_bg_fill = SURFACE_HOVER;
            widgets.hovered.bg_stroke = Stroke::NONE;
            widgets.hovered.fg_stroke.color = TEXT_PRIMARY;
            widgets.active.weak_bg_fill = SURFACE_ACTIVE;
            widgets.active.bg_stroke = Stroke::NONE;
            widgets.active.fg_stroke.color = ACCENT;
            ui.visuals_mut().override_text_color = None;
            ui.spacing_mut().button_padding = egui::Vec2::ZERO;
            ui.spacing_mut().interact_size = vec2(32., 32.);
            ui.add_enabled_ui(enabled, |ui| {
                let response = ui.add_sized(
                    vec2(32., 32.),
                    egui::Button::new(
                        RichText::new(
                            if vector_icon.is_none() && transform == GlyphTransform::Identity {
                                glyph
                            } else {
                                ""
                            },
                        )
                        .font(font(14.)),
                    )
                    .corner_radius(4),
                );
                let color = if !response.enabled() {
                    TEXT_MUTED
                } else if response.is_pointer_button_down_on() {
                    ACCENT
                } else if response.hovered() {
                    if matches!(state, ActionState::Highlighted) {
                        ACCENT_HOVER
                    } else {
                        TEXT_PRIMARY
                    }
                } else {
                    idle_color
                };
                if response.has_focus() && !response.hovered() {
                    ui.painter().rect_stroke(
                        response.rect.shrink(1.),
                        4.,
                        Stroke::new(1., ACCENT_HAIRLINE),
                        egui::StrokeKind::Inside,
                    );
                }
                if let Some(icon) = vector_icon {
                    icons::paint_transformed(
                        ui.painter(),
                        response.rect,
                        14.5,
                        icon,
                        color,
                        transform,
                    );
                } else if transform != GlyphTransform::Identity {
                    icon_transform::paint(ui, &response, glyph, color, transform);
                }
                response
            })
            .inner
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
    response.ctx.accesskit_node_builder(response.id, |node| {
        if !shortcut.is_empty() {
            node.set_keyboard_shortcut(shortcut);
        }
        node.set_toggled(toggled.into());
    });
    crate::ui_accessibility::focus_visible(response).on_hover_text(name)
}

pub fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9., 18.), egui::Sense::hover());
    ui.painter()
        .vline(rect.center().x, rect.y_range(), Stroke::new(1., BORDER));
}

/// Native-style choice list with matte industrial surface and 2 px left accent indicator.
pub fn choice_picker<T: Copy>(
    ui: &mut Ui,
    name: &str,
    value: &str,
    width: f32,
    choices: &[T],
    selected: usize,
    format_choice: impl Fn(T) -> String,
) -> (egui::Response, Option<T>) {
    const ROW_HEIGHT: f32 = 27.;
    debug_assert!(selected < choices.len());
    let trigger = ui.add(
        egui::Button::new(RichText::new(value).size(12.))
            .right_text("  ")
            .min_size(vec2(width, 28.)),
    );
    let chevron_rect = egui::Rect::from_center_size(
        pos2(trigger.rect.right() - 12., trigger.rect.center().y),
        vec2(10., 10.),
    );
    icons::paint(
        ui.painter(),
        chevron_rect,
        9.5,
        Icon::ChevronDown,
        if trigger.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
    );
    let menu_id = trigger.id.with("choice-picker");
    let screen = ui.ctx().content_rect().shrink(4.);
    let height = (ROW_HEIGHT * choices.len() as f32 + 6.).min(screen.height().max(ROW_HEIGHT));
    let top = (trigger.rect.center().y - ROW_HEIGHT * (selected as f32 + 0.5))
        .clamp(screen.top(), (screen.bottom() - height).max(screen.top()));
    let was_open = egui::Popup::is_id_open(ui.ctx(), menu_id);
    let focus_id = menu_id.with("focused-choice");
    let mut focused = ui
        .data(|data| data.get_temp::<usize>(focus_id))
        .filter(|_| was_open)
        .unwrap_or(selected);
    let arrow = was_open
        .then(|| {
            ui.input_mut(|input| {
                let up = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                let down = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                match (up, down) {
                    (true, false) => Some(focused.saturating_sub(1)),
                    (false, true) => Some((focused + 1).min(choices.len() - 1)),
                    _ => None,
                }
            })
        })
        .flatten();
    if let Some(next) = arrow {
        // egui derives focus direction before widgets consume the arrow.
        ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        focused = next;
    }
    ui.data_mut(|data| data.insert_temp(focus_id, focused));
    let popup = egui::Popup::menu(&trigger)
        .id(menu_id)
        .anchor(egui::pos2(trigger.rect.left(), top))
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[])
        .width(width)
        .frame(
            egui::Frame::NONE
                .fill(MENU_SURFACE)
                .stroke(Stroke::new(1., MENU_BORDER))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(3, 3)),
        )
        .show(|ui| {
            style_menu_popup(ui);
            ui.spacing_mut().interact_size.y = ROW_HEIGHT;
            ui.spacing_mut().item_spacing.y = 0.;
            ui.spacing_mut().button_padding = vec2(11., 0.);
            egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut chosen = None;
                    for (index, &candidate) in choices.iter().enumerate() {
                        let checked = index == selected;
                        let row = ui.add_sized(
                            vec2((width - 6.).max(1.), ROW_HEIGHT),
                            egui::Button::selectable(
                                checked,
                                RichText::new(format_choice(candidate)).size(12.),
                            )
                            .right_text("")
                            .corner_radius(4),
                        );
                        if checked {
                            paint_selection_indicator(ui.painter(), row.rect);
                        }
                        if index == focused && (!was_open || arrow.is_some()) {
                            row.request_focus();
                            row.scroll_to_me(None);
                        }
                        if row.has_focus() && arrow.is_none() {
                            ui.data_mut(|data| data.insert_temp(focus_id, index));
                        }
                        if row.clicked() {
                            chosen = Some(candidate);
                            ui.close();
                        }
                    }
                    chosen
                })
                .inner
        });
    if popup
        .as_ref()
        .is_some_and(|popup| popup.response.should_close())
    {
        trigger.request_focus();
    }
    let expanded = egui::Popup::is_id_open(&trigger.ctx, menu_id);
    trigger.ctx.accesskit_node_builder(trigger.id, |node| {
        node.set_role(egui::accesskit::Role::ComboBox);
        node.set_label(name);
        node.set_value(value);
        node.set_expanded(expanded);
    });
    (trigger, popup.and_then(|popup| popup.inner))
}

#[cfg(test)]
mod keyboard_reveal_tests {
    use super::*;

    #[test]
    fn tab_traversal_reveals_the_toolbar_and_compare_pane_switch_does_not() {
        let stage = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1139., 430.));
        for (modifiers, expected) in [
            (egui::Modifiers::NONE, true),
            (egui::Modifiers::SHIFT, true),
            (egui::Modifiers::CTRL, false),
        ] {
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(stage),
                    events: vec![egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: Some(egui::Key::Tab),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| {
                    assert_eq!(
                        toolbar_appearance(ui.ctx(), stage, TOOLBAR_WIDTH, false).interactive,
                        expected,
                        "{modifiers:?}"
                    );
                },
            );
            output.textures_delta.clear();
        }
    }
}
