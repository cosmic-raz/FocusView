//! Shared GUI semantics and read-only accessibility preferences.
use crate::model::Navigation;
use eframe::egui::{self, Key, Modifiers, Response, Ui};

#[cfg(windows)]
pub fn high_contrast() -> bool {
    use windows::UI::ViewManagement::AccessibilitySettings;
    AccessibilitySettings::new()
        .and_then(|settings| settings.HighContrast())
        .unwrap_or(true)
}

#[cfg(not(windows))]
pub fn high_contrast() -> bool {
    false
}

/// A named modal with a bounded, scrollable body. The modal layer owns Tab and
/// pointer input; the caller decides whether Escape/backdrop may cancel work.
pub fn modal<R>(
    ctx: &egui::Context,
    id: egui::Id,
    title: &str,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    dialog_frame(ctx, id, title, width, |ui| {
        egui::ScrollArea::vertical()
            .id_salt(id.with("body-scroll"))
            .animated(false)
            .max_height((ctx.content_rect().height() - 96.).max(72.))
            .auto_shrink([false, true])
            .show(ui, content)
            .inner
    })
}

pub fn destructive_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(label).color(crate::ui_chrome::TEXT_PRIMARY))
        .fill(egui::Color32::from_rgb(112, 38, 28))
        .stroke(egui::Stroke::new(1., egui::Color32::from_rgb(164, 62, 48)))
}

pub fn add_accent_button(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_fill = crate::ui_chrome::ACCENT;
        widgets.inactive.weak_bg_fill = crate::ui_chrome::ACCENT;
        widgets.inactive.bg_stroke = egui::Stroke::new(1., crate::ui_chrome::ACCENT);
        widgets.hovered.bg_fill = crate::ui_chrome::ACCENT_HOVER;
        widgets.hovered.weak_bg_fill = crate::ui_chrome::ACCENT_HOVER;
        widgets.hovered.bg_stroke = egui::Stroke::new(1., crate::ui_chrome::ACCENT_HOVER);
        widgets.active.bg_fill = crate::ui_chrome::ACCENT;
        widgets.active.weak_bg_fill = crate::ui_chrome::ACCENT;
        widgets.active.bg_stroke = egui::Stroke::new(1.5, crate::ui_chrome::TEXT_PRIMARY);
        ui.add_enabled(
            enabled,
            egui::Button::new(
                egui::RichText::new(label)
                    .strong()
                    .color(crate::ui_chrome::CANVAS),
            ),
        )
    })
    .inner
}

pub fn dialog_padding(ctx: &egui::Context) -> i8 {
    if ctx.content_rect().height() < 300. || ctx.content_rect().width() < 420. {
        12
    } else {
        20
    }
}

/// Shared floating surface for FocusView dialogs, including specialized forms.
pub fn dialog_surface(ctx: &egui::Context) -> egui::Frame {
    let visuals = &ctx.style_of(ctx.theme()).visuals;
    egui::Frame::new()
        .fill(crate::ui_chrome::MENU_SURFACE)
        .stroke(egui::Stroke::new(1., crate::ui_chrome::MENU_BORDER))
        .corner_radius(6)
        .inner_margin(dialog_padding(ctx))
        .shadow(visuals.window_shadow)
}

pub fn dialog_shell(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    egui::Modal::new(id)
        .frame(dialog_surface(ctx))
        .backdrop_color(egui::Color32::from_black_alpha(100))
}

/// Named modal composition for dialogs which keep their header and actions
/// outside a separately bounded scrolling body.
pub fn dialog_frame<R>(
    ctx: &egui::Context,
    id: egui::Id,
    title: &str,
    width: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    dialog_shell(ctx, id).show(ctx, |ui| {
        let inset = 2. * f32::from(dialog_padding(ctx)) + 12.;
        ui.set_width(width.min((ctx.content_rect().width() - inset).max(1.)));
        label_dialog(ui, title);
        ui.label(egui::RichText::new(title).strong().size(18.));
        ui.add_space(if ctx.content_rect().height() < 300. {
            2.
        } else {
            6.
        });
        content(ui)
    })
}

pub fn label_dialog(ui: &Ui, title: &str) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Dialog);
        node.set_label(title);
        node.set_modal();
    });
}

/// Leave room for the already laid-out header, popup margins and fixed actions.
pub fn dialog_body_height(ui: &Ui, reserved_actions: f32) -> f32 {
    (ui.ctx().content_rect().height() - 40. - ui.min_rect().height() - reserved_actions).max(24.)
}

/// egui leaves no focused widget when Tab passes the final control. Keep the
/// next focus inside a guarded dialog, including fast Shift+Tab release order.
pub fn modal_focus_wrap(
    ctx: &egui::Context,
    first: egui::Id,
    last: egui::Id,
    layer: egui::LayerId,
) {
    let reverse = ctx.input(|i| {
        i.events.iter().rev().find_map(|event| match event {
            egui::Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if modifiers.matches_exact(Modifiers::NONE) => Some(false),
            egui::Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if modifiers.matches_exact(Modifiers::SHIFT) => Some(true),
            _ => None,
        })
    });
    if let Some(reverse) = reverse
        && !egui::Popup::is_any_open(ctx)
        && ctx.memory(|m| m.focused().is_none())
    {
        ctx.memory_mut(|m| {
            let target = if reverse { last } else { first };
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(target);
            // Complete the pending "give to next" transition too. Otherwise
            // egui moves focus again on the subsequent key-release frame.
            m.interested_in_focus(target, layer);
        });
    }
}

pub fn focus_visible(response: Response) -> Response {
    if response.gained_focus() {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    response
}

/// Discrete commands dismiss their enclosing menu for pointer, keyboard and
/// accessibility activation. Shared toolbar controls can also live outside one.
pub fn close_command_menu(ui: &Ui) {
    if ui
        .stack()
        .iter()
        .any(|entry| entry.kind() == Some(egui::UiKind::Menu))
    {
        ui.close_kind(egui::UiKind::Menu);
    }
}

/// egui's nested popup background is focusable. Hand that background's focus
/// to an enabled command endpoint without consuming keys or activating it.
pub struct CommandMenuFocus {
    container: egui::Id,
    first: Option<egui::Id>,
    last: Option<egui::Id>,
    reverse: bool,
}
impl CommandMenuFocus {
    pub fn new(ui: &Ui) -> Self {
        let container = ui.layer_id().id;
        let key = container.with("command-tab-direction");
        let direction = ui.input(|i| {
            i.events.iter().rev().find_map(|event| match event {
                egui::Event::Key {
                    key: Key::Tab,
                    modifiers,
                    ..
                } => Some(modifiers.shift),
                _ => None,
            })
        });
        let reverse = ui.ctx().data_mut(|data| {
            if let Some(reverse) = direction {
                data.insert_temp(key, reverse);
            }
            data.get_temp::<bool>(key).unwrap_or(false)
        });
        Self {
            container,
            first: None,
            last: None,
            reverse,
        }
    }
    pub fn track(&mut self, response: Response) -> Response {
        if response.enabled() && response.sense.is_focusable() {
            self.first.get_or_insert(response.id);
            self.last = Some(response.id);
        }
        response
    }
    pub fn finish(self, ui: &Ui) {
        // Area's background response has its whole public area extent. Its
        // position can precede the popup's final screen-edge constraint.
        // Match the extent without depending on an internal widget-ID salt.
        let background = ui
            .memory(|m| m.focused().zip(m.area_rect(self.container)))
            .and_then(|(id, area)| ui.ctx().read_response(id).map(|r| (r, area)))
            .is_some_and(|(response, area)| {
                response.layer_id == ui.layer_id() && response.rect.size() == area.size()
            });
        if background && let Some(target) = if self.reverse { self.last } else { self.first } {
            ui.memory_mut(|m| {
                m.move_focus(egui::FocusDirection::None);
                m.request_focus(target);
                m.interested_in_focus(target, ui.layer_id());
            });
            ui.ctx().request_repaint();
        }
    }
}

fn keyboard_menu_input(ui: &Ui, response: &Response) -> bool {
    let input = if response.clicked() && !response.clicked_by(egui::PointerButton::Primary) {
        Some(true)
    } else {
        ui.input(|input| {
            input.raw.events.iter().rev().find_map(|event| match event {
                egui::Event::Key {
                    key:
                        Key::Tab
                        | Key::ArrowUp
                        | Key::ArrowDown
                        | Key::ArrowLeft
                        | Key::ArrowRight
                        | Key::Enter
                        | Key::Space,
                    pressed: true,
                    ..
                } => Some(true),
                egui::Event::PointerMoved(_)
                | egui::Event::PointerButton { .. }
                | egui::Event::MouseWheel { .. } => Some(false),
                _ => None,
            })
        })
    };
    let key = ui.layer_id().id.with("keyboard-menu-input");
    ui.ctx().data_mut(|data| {
        if let Some(keyboard) = input {
            data.insert_temp(key, keyboard);
        }
        data.get_temp::<bool>(key).unwrap_or(false)
    })
}

/// Keep a scrolled-out row or a stationary pointer from opening the wrong submenu.
pub fn clipped_submenu(
    ui: &mut Ui,
    label: &str,
    glyph: &str,
    indent: f32,
    content: impl FnOnce(&mut Ui),
) {
    use egui::containers::menu::{MenuState, SubMenu};

    let submenu = SubMenu::id_from_widget_id(ui.next_auto_id());
    let open = MenuState::from_ui(ui, |state, _| state.open_item == Some(submenu));
    let inactive = ui.visuals().widgets.inactive;
    if open {
        ui.visuals_mut().widgets.inactive = ui.visuals().widgets.open;
    }
    let text = crate::ui_chrome::menu_row_text(ui, label, glyph);
    let padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding.x = 8.;
    let response = ui.add(
        egui::Button::new(text)
            .frame_when_inactive(open)
            .right_text("  "),
    );
    crate::ui_chrome::paint_menu_row_icon(ui, &response, glyph);
    let chevron_rect = egui::Rect::from_center_size(
        egui::pos2(response.rect.right() - 12., response.rect.center().y),
        egui::vec2(10., 10.),
    );
    crate::ui_chrome::icons::paint(
        ui.painter(),
        chevron_rect,
        9.5,
        crate::ui_chrome::Icon::ChevronRight,
        if response.hovered() || open {
            crate::ui_chrome::TEXT_PRIMARY
        } else {
            crate::ui_chrome::TEXT_SECONDARY
        },
    );
    ui.spacing_mut().button_padding = padding;
    ui.visuals_mut().widgets.inactive = inactive;

    let keyboard = keyboard_menu_input(ui, &response);
    let hover = ui.ctx().pointer_hover_pos();
    let key = submenu.with("dismissed-by-pointer");
    let toggle_closed = open && response.clicked_by(egui::PointerButton::Primary);
    let dismiss = ui.data_mut(|data| {
        if toggle_closed {
            data.insert_temp(key, true);
        } else if !open && !hover.is_some_and(|pos| response.interact_rect.contains(pos)) {
            data.remove::<bool>(key);
        }
        data.get_temp::<bool>(key).unwrap_or(false)
    });

    let mut anchor = response.clone();
    let mut expanded = false;
    if toggle_closed {
        MenuState::from_ui(ui, |state, _| state.open_item = None);
        ui.request_repaint();
    } else {
        let open_with_arrow = response.has_focus()
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight));
        if open_with_arrow {
            MenuState::mark_shown(ui.ctx(), submenu);
            MenuState::from_ui(ui, |state, _| state.open_item = Some(submenu));
        }
        anchor.rect = if keyboard && (open || open_with_arrow || response.clicked()) {
            ui.clip_rect()
        } else if keyboard || (dismiss && !response.clicked()) {
            egui::Rect::NOTHING
        } else {
            response.interact_rect
        };
        if indent > 0. {
            // Bring the child closer without moving the trigger's hit target.
            anchor.interact_rect = anchor.interact_rect.translate(egui::vec2(-5., 0.));
        }
        let child = SubMenu::new().show(ui, &anchor, content);
        if let Some(child) = child {
            let left_both = !keyboard
                && hover.is_none_or(|pos| {
                    let route = response.interact_rect.union(child.response.rect).expand(3.);
                    !route.contains(pos)
                });
            let back = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft));
            if back || left_both {
                MenuState::from_ui(ui, |state, _| state.open_item = None);
                if back {
                    response.request_focus();
                }
                ui.request_repaint();
            } else {
                expanded = MenuState::from_ui(ui, |state, _| state.open_item == Some(submenu));
            }
        }
        if open != expanded {
            ui.request_repaint();
        }
    }

    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
        node.set_label(label);
        node.set_expanded(expanded);
    });
}

/// Bounded command-menu composition, including focused controls in nested menus.
/// The caller owns menu lifetime, focus scope and command policy.
pub fn command_menu<R>(
    ui: &mut Ui,
    salt: &str,
    name: &str,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let viewport = ui.ctx().content_rect();
    let width = (viewport.width() - 40.).clamp(160., 300.);
    let height = (viewport.height() - 100.).clamp(120., 480.);
    command_menu_sized(ui, salt, name, egui::vec2(width, height), content)
}

pub fn command_menu_sized<R>(
    ui: &mut Ui,
    salt: &str,
    name: &str,
    max_size: egui::Vec2,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Menu);
        node.set_label(name);
    });
    ui.set_min_width(230.0_f32.min(max_size.x));
    ui.set_max_width(max_size.x);
    let geometry = (ui.ctx().content_rect(), ui.ctx().pixels_per_point());
    let geometry_key = ui.id().with(salt).with("owner-geometry");
    let changed = ui.ctx().data_mut(|data| {
        let previous = data.get_temp::<(egui::Rect, f32)>(geometry_key);
        data.insert_temp(geometry_key, geometry);
        previous.is_some_and(|previous| previous != geometry)
    });
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .max_height(max_size.y)
        .animated(false)
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            let value = content(ui);
            if let Some(response) = ui
                .memory(|memory| memory.focused())
                .and_then(|id| ui.ctx().read_response(id))
                .filter(|response| response.layer_id == ui.layer_id())
            {
                if changed {
                    response.scroll_to_me(Some(egui::Align::Center));
                } else if response.gained_focus() {
                    // Keep an already-visible command in place while tabbing.
                    response.scroll_to_me(None);
                }
            }
            value
        })
        .inner
}

/// Preserve the native color-button role/actions while naming its purpose and value.
pub fn color_button(ui: &mut Ui, color: &mut [u8; 3], name: &str) -> Response {
    let response = focus_visible(ui.color_edit_button_srgb(color));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ColorButton, response.enabled(), name)
    });
    let value = format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]);
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_value(value.clone());
        node.set_read_only();
    });
    response.on_hover_text(format!("{name} · {value}"))
}

pub fn icon_button(
    ui: &mut Ui,
    enabled: bool,
    glyph: &str,
    name: &str,
    shortcut: &str,
) -> Response {
    let vector = crate::ui_chrome::Icon::from_glyph(glyph);
    let response = focus_visible(ui.add_enabled(
        enabled,
        egui::Button::new(if vector.is_some() { "" } else { glyph }).min_size(egui::vec2(32., 32.)),
    ));
    if let Some(icon) = vector {
        let color = if !response.enabled() {
            crate::ui_chrome::TEXT_MUTED
        } else if matches!(icon, crate::ui_chrome::Icon::StarFilled) {
            crate::ui_chrome::ACCENT
        } else if response.hovered() || response.has_focus() {
            crate::ui_chrome::TEXT_PRIMARY
        } else {
            crate::ui_chrome::TEXT_SECONDARY
        };
        crate::ui_chrome::icons::paint(ui.painter(), response.rect, 14., icon, color);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_keyboard_shortcut(shortcut);
    });
    response.on_hover_text(format!("{name} · {shortcut}"))
}

/// Only meaningful status text is live; numeric frame/progress counters remain quiet.
pub fn announce(response: Response) -> Response {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_live(egui::accesskit::Live::Polite);
    });
    response
}
fn wipe_focus_key() -> egui::Id {
    egui::Id::new("focusview-wipe-slider-focus")
}
pub(crate) fn wipe_divider_id() -> egui::Id {
    egui::Id::new("focusview-wipe-divider")
}

fn wipe_control_focused(ctx: &egui::Context) -> bool {
    let slider = ctx.data(|data| data.get_temp::<egui::Id>(wipe_focus_key()));
    ctx.memory(|memory| {
        memory.has_focus(wipe_divider_id()) || slider.is_some_and(|id| memory.has_focus(id))
    })
}

pub fn wipe_slider(ui: &mut Ui, nav: &mut Navigation) {
    let mut fraction = nav.wipe_fraction;
    let response = focus_visible(
        ui.push_id("comparison-wipe-position", |ui| {
            ui.add(
                egui::Slider::new(
                    &mut fraction,
                    crate::model::WIPE_MIN..=crate::model::WIPE_MAX,
                )
                .step_by(0.01)
                .show_value(false)
                .text("Wipe"),
            )
        })
        .inner,
    );
    // egui's drag-only slider does not transfer pointer focus by itself.
    // Keep keyboard focus on the control whose thumb the user manipulates.
    if response.is_pointer_button_down_on() {
        response.request_focus();
    }
    response.ctx.accesskit_node_builder(response.id, |node| {
        // Preserve the slider's own interaction bounds and numeric actions;
        // its composite Response also includes the adjacent text label.
        node.set_label("Comparison wipe position");
        node.set_keyboard_shortcut("Left/Right");
        node.set_description("Use the arrow keys to change left image coverage.");
    });
    ui.ctx()
        .data_mut(|d| d.insert_temp(wipe_focus_key(), response.id));
    if response.changed() {
        nav.set_wipe_fraction(fraction);
    }
    response.on_hover_text("Wipe position · Left/Right when focused");
}
/// Let the focused slider handle its own ordinary arrows before held navigation.
pub fn wipe_owns_arrows(ctx: &egui::Context, nav: &Navigation) -> bool {
    nav.compare
        && nav.wipe
        && wipe_control_focused(ctx)
        && ctx.input(|i| {
            !i.modifiers.any()
                && [Key::ArrowLeft, Key::ArrowRight]
                    .iter()
                    .any(|&key| i.key_down(key) || i.key_pressed(key))
        })
}
pub fn wipe_input(ctx: &egui::Context, nav: &mut Navigation) -> bool {
    if !nav.compare || !nav.wipe || ctx.text_edit_focused() {
        return false;
    }
    if !wipe_control_focused(ctx) {
        return false;
    }
    let direction = ctx.input_mut(|input| {
        let mut delta = 0;
        input.events.retain(|event| match event {
            egui::Event::Key {
                key: Key::ArrowLeft,
                pressed: true,
                ..
            } => {
                delta -= 1;
                false
            }
            egui::Event::Key {
                key: Key::ArrowRight,
                pressed: true,
                ..
            } => {
                delta += 1;
                false
            }
            _ => true,
        });
        delta
    });
    if direction == 0 {
        return false;
    }
    ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    let value = nav.wipe_fraction + direction as f32 * 0.02;
    nav.set_wipe_fraction(value);
    true
}
