//! FocusView's settings window. Pages reuse the existing service and save owners.
use super::*;
use crate::ui_chrome::font;

const WINDOW_TITLE: &str = "FocusView Settings";
const NAV_WIDTH: f32 = 200.;
const SEMIBOLD: &str = "focusview-settings-semibold";
const SECONDARY: Color32 = crate::ui_chrome::TEXT_SECONDARY;

pub(super) fn install_font(fonts: &mut FontDefinitions) {
    let mut family = fonts.families[&FontFamily::Proportional].clone();
    if cfg!(windows)
        && let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf")
    {
        fonts
            .font_data
            .insert(SEMIBOLD.into(), FontData::from_owned(bytes).into());
        family.insert(0, SEMIBOLD.into());
    }
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), family);
}

fn heading(text: &str, size: f32, spacing: f32, color: Color32) -> RichText {
    RichText::new(text)
        .font(FontId::new(size, FontFamily::Name(SEMIBOLD.into())))
        .extra_letter_spacing(spacing)
        .color(color)
}

fn settings_subtitle(ui: &mut Ui, page: Page) {
    let subtitle = page.subtitle();
    let width = ui.available_width().min(720.);
    let format = egui::TextFormat {
        font_id: FontId::proportional(11.),
        color: SECONDARY,
        extra_letter_spacing: if page == Page::Shortcuts { -0.02 } else { 0. },
        line_height: Some(18.),
        ..Default::default()
    };
    let mut text = subtitle.to_owned();
    if page == Page::Shortcuts
        && let Some(word) = subtitle.find("read-only")
    {
        // WinUI wraps at the hyphen when the full word does not fit.
        // egui gives the preceding word boundary higher priority.
        let split = word + "read-".len();
        let through_word = word + "read-only".len();
        let fits = ui.fonts_mut(|fonts| {
            let mut measure = |end| {
                let mut job = egui::text::LayoutJob::default();
                job.append(&subtitle[..end], 0., format.clone());
                fonts.layout_job(job).size().x
            };
            measure(split) <= width && measure(through_word) > width
        });
        if fits {
            text.insert(split, '\n');
        }
    }
    let mut job = egui::text::LayoutJob::default();
    job.append(&text, 0., format);
    ui.scope(|ui| {
        ui.set_max_width(width);
        let response = ui.add(egui::Label::new(job).wrap());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), subtitle)
        });
    });
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    General,
    Providers,
    Components,
    External,
    Shortcuts,
    About,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Providers => "AI Providers",
            Self::Components => "Components",
            Self::External => "External Apps",
            Self::Shortcuts => "Shortcuts",
            Self::About => "About",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::General => {
                "Configure zoom motion, comparison framing, playback shortcuts, and Windows startup."
            }
            Self::Providers => {
                "Connect your ChatGPT (Codex CLI) or Google (Antigravity CLI) subscription, sign in with OpenRouter, run local models, or add API keys."
            }
            Self::Components => {
                "Enable or disable optional features. Heavy capabilities load only when you use them so photo startup stays instant."
            }
            Self::External => {
                "Choose the apps shown in Open With. FocusView sends the original file to the app you select."
            }
            Self::Shortcuts => {
                "Search the same canonical shortcut catalog FocusView uses at runtime. Shortcuts are read-only in this first version."
            }
            Self::About => {
                "FocusView is a native Windows image viewer built around speed, fidelity, and an image-first interface."
            }
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::General => "\u{e713}",
            Self::Providers => "\u{e950}",
            Self::Components => "\u{e74c}",
            Self::External => "\u{e8b7}",
            Self::Shortcuts => "\u{e765}",
            Self::About => "\u{e946}",
        }
    }
}

const GITHUB_OWNER_REPO: &str = "cosmic-raz/FocusView";
const GITHUB_RELEASES_URL: &str = "https://github.com/cosmic-raz/FocusView/releases";

#[derive(Clone, Debug, Default)]
enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate {
        current: String,
        latest: String,
    },
    NoReleasesYet {
        current: String,
    },
    UpdateAvailable {
        latest: String,
        url: String,
    },
    Failed(String),
}

#[derive(Default)]
pub(super) struct State {
    pub(super) visible: bool,
    pub(super) page: Page,
    pub(super) position: Option<Pos2>,
    shortcut_query: String,
    update_status: UpdateStatus,
    update_rx: Option<std::sync::mpsc::Receiver<UpdateStatus>>,
}

pub(super) fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("focusview-settings-window")
}

pub(super) fn centered_settings_position(
    outer_rect: Option<Rect>,
    work_rect: Option<Rect>,
    requested_inner: egui::Vec2,
) -> Option<Pos2> {
    if !requested_inner.is_finite() || requested_inner.x <= 0. || requested_inner.y <= 0. {
        return None;
    }
    let outer_size = requested_inner + vec2(16., 38.);
    let anchor = outer_rect
        .filter(|r| r.is_finite() && r.is_positive())
        .or_else(|| work_rect.filter(|r| r.is_finite() && r.is_positive()))?;
    let mut pos = anchor.center() - outer_size * 0.5;
    if let Some(work) = work_rect.filter(|r| r.is_finite() && r.is_positive()) {
        let max_x = (work.right() - outer_size.x).max(work.left());
        let max_y = (work.bottom() - outer_size.y).max(work.top());
        pos.x = pos.x.clamp(work.left(), max_x);
        // Never allow the title bar to slip above the monitor work area.
        pos.y = pos.y.clamp(work.top(), max_y);
    } else if anchor.top() >= 0. {
        pos.x = pos.x.max(0.);
        pos.y = pos.y.max(0.);
    }
    (pos.x.is_finite() && pos.y.is_finite()).then_some(pos)
}

impl Viewer {
    fn compute_settings_position(
        &self,
        ctx: &egui::Context,
        requested: egui::Vec2,
    ) -> Option<Pos2> {
        let ppp = ctx.pixels_per_point().max(0.25);
        let mut outer_rect = ctx.input_for(egui::ViewportId::ROOT, |i| {
            i.viewport().outer_rect.or(i.viewport().inner_rect)
        });
        #[allow(unused_mut)]
        let mut work_rect = ctx.input_for(egui::ViewportId::ROOT, |i| {
            i.viewport()
                .monitor_size
                .map(|size| Rect::from_min_size(Pos2::ZERO, size))
        });
        #[cfg(windows)]
        {
            use windows::Win32::{
                Foundation::{HWND, POINT, RECT},
                Graphics::Gdi::{
                    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
                    MonitorFromWindow,
                },
                UI::WindowsAndMessaging::GetWindowRect,
            };
            if outer_rect.is_none()
                && let Some(hwnd) = self.main_hwnd
            {
                let mut r = RECT::default();
                // SAFETY: Read-only Win32 window bounds query for our own top-level HWND.
                if unsafe { GetWindowRect(HWND(hwnd as *mut _), &mut r) }.is_ok()
                    && r.right > r.left
                    && r.bottom > r.top
                {
                    outer_rect = Some(Rect::from_min_max(
                        pos2(r.left as f32 / ppp, r.top as f32 / ppp),
                        pos2(r.right as f32 / ppp, r.bottom as f32 / ppp),
                    ));
                }
            }
            // SAFETY: Read-only Win32 monitor work-area query; falls back to primary monitor.
            let hmon = unsafe {
                if let Some(hwnd) = self.main_hwnd {
                    MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTOPRIMARY)
                } else {
                    MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
                }
            };
            if !hmon.0.is_null() {
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                // SAFETY: `cbSize` is initialized for `MONITORINFO`.
                if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
                    let w = info.rcWork;
                    if w.right > w.left && w.bottom > w.top {
                        work_rect = Some(Rect::from_min_max(
                            pos2(w.left as f32 / ppp, w.top as f32 / ppp),
                            pos2(w.right as f32 / ppp, w.bottom as f32 / ppp),
                        ));
                    }
                }
            }
        }
        centered_settings_position(outer_rect, work_rect, requested)
    }

    pub(super) fn open_settings_window(&mut self, ctx: &egui::Context, page: Page) {
        if self.settings_window.visible {
            self.settings_window.page = page;
            ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
        } else if !self.external.visible() {
            let scale = ctx.native_pixels_per_point().unwrap_or(1.);
            let requested = vec2(904., 672.) / scale;
            self.settings_window.page = page;
            self.settings_window.position = self.compute_settings_position(ctx, requested);
            self.settings_window.visible = true;
        }
        ctx.request_repaint();
    }

    pub(super) fn show_settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_window.visible {
            return;
        }
        let scale = ctx.native_pixels_per_point().unwrap_or(1.);
        // The legacy AppWindow's 920×680 allocation includes its invisible
        // system frame. Match the visible client extent for this borderless window.
        let requested = vec2(904., 672.) / scale;
        if self.settings_window.position.is_none() {
            self.settings_window.position = self.compute_settings_position(ctx, requested);
        }
        let mut builder = egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_decorations(true)
            .with_resizable(true)
            .with_taskbar(false)
            .with_inner_size(requested)
            .with_min_inner_size(vec2(510., 335.).min(requested));
        if let Some(pos) = self.settings_window.position {
            builder = builder.with_position(pos);
        }
        let writable = self.settings_writable();
        let (close, external_action) =
            ctx.show_viewport_immediate(viewport_id(), builder, |ui, class| {
                self.settings_frame(ui, class, writable)
            });
        if let Some(action) = external_action {
            self.apply_external_settings_action(ctx, action);
        }
        if close {
            self.settings_window.visible = false;
            self.settings_window.position = None;
            let root = egui::ViewportId::ROOT;
            if !ctx.embed_viewports()
                && ctx.input_for(viewport_id(), |input| {
                    input.viewport().focused == Some(true)
                })
            {
                ctx.send_viewport_cmd_to(root, egui::ViewportCommand::Focus);
            }
            ctx.request_repaint_of(root);
        }
    }

    fn settings_frame(
        &mut self,
        ui: &mut Ui,
        class: egui::ViewportClass,
        writable: bool,
    ) -> (bool, Option<crate::external_ui::Action>) {
        let ctx = ui.ctx().clone();
        let embedded = class == egui::ViewportClass::EmbeddedWindow;
        let pending = self.external.pending();
        let native_close = !embedded && ctx.input(|i| i.viewport().close_requested());
        if pending && native_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let escape = !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(&ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let navigation_width = NAV_WIDTH.min(ui.available_width() * 0.4);
        let old_page = self.settings_window.page;
        ui.painter().rect_filled(ui.max_rect(), 0., BG);
        // The native settings viewport uses the system caption and eight resize borders.
        let caption_close = embedded
            && egui::Panel::top("settings-caption")
                .exact_size(40.)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.fill(BG))
                .show(ui, |ui| {
                    embedded_settings_caption(ui, navigation_width + 1., pending)
                })
                .inner;

        if !pending && (native_close || caption_close || escape) {
            self.leave_settings_page(&ctx, old_page);
            return (true, None);
        }
        egui::Panel::left("settings-navigation")
            .exact_size(navigation_width + 1.)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 20,
                bottom: 16,
            }))
            .show(ui, |ui| {
                let border = ui.max_rect().right() + 11.5;
                ui.painter().vline(
                    border,
                    ui.max_rect().top() - 20. ..=ui.max_rect().bottom() + 16.,
                    Stroke::new(1., DIVIDER),
                );
                ui.add_enabled_ui(!pending, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin {
                            left: 12,
                            ..egui::Margin::ZERO
                        })
                        .show(ui, |ui| {
                            ui.label(heading("CONFIGURATION", 9., 1.62, ACCENT));
                        });
                    ui.add_space(8.);
                    let navigation_height = (ui.available_height() - 54.).max(0.);
                    egui::ScrollArea::vertical()
                        .id_salt("settings-page-navigation")
                        .max_height(navigation_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for page in [
                                Page::General,
                                Page::Providers,
                                Page::Components,
                                Page::External,
                                Page::Shortcuts,
                            ] {
                                settings_nav_button(ui, &mut self.settings_window.page, page);
                            }
                        });
                    ui.add_space((ui.available_height() - 54.).max(0.));
                    let (divider, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
                    ui.painter().hline(
                        divider.left() + 4. ..=divider.right() - 4.,
                        divider.center().y,
                        Stroke::new(1., DIVIDER),
                    );
                    ui.add_space(6.);
                    settings_nav_button(ui, &mut self.settings_window.page, Page::About);
                });
            });

        let page = self.settings_window.page;
        if page != old_page {
            self.leave_settings_page(&ctx, old_page);
        }
        let external_action = egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 28,
                right: 28,
                top: 22,
                bottom: 20,
            })
            .show(ui, |ui| {
                crate::ui_chrome::compact_controls(ui);
                ui.set_max_width(ui.available_width().min(960.));
                ui.label(heading(page.label(), 17., 0.3, CREAM));
                ui.add_space(if page == Page::Shortcuts { 1. } else { 3. });
                settings_subtitle(ui, page);
                ui.add_space(12.);
                if page == Page::External {
                    let action = self.external.settings_body(ui, writable);
                    if !self.external.visible() {
                        self.settings_window.page = Page::General;
                        ctx.request_repaint();
                    }
                    return action;
                }
                egui::ScrollArea::vertical()
                    .id_salt(("settings-page", page.label()))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.;
                        match page {
                            Page::General => {
                                let prev_startup = self.preferences.start_with_windows;
                                let multi_window_lock = self.is_multi_window_settings_lock();
                                general_settings(
                                    ui,
                                    &mut self.preferences.smooth_zoom,
                                    &mut self.preferences.compare_active_frame,
                                    &mut self.preferences.media_auto_next_video,
                                    &mut self.preferences.start_with_windows,
                                    &mut self.preferences.high_performance_gpu,
                                    writable,
                                    multi_window_lock,
                                );
                                if self.preferences.start_with_windows != prev_startup
                                    && let Err(err) = crate::quicklook::sync_run_at_startup(
                                        self.preferences.start_with_windows,
                                    )
                                {
                                    self.preferences.start_with_windows = prev_startup;
                                    self.global_message = err;
                                }
                            }
                            Page::Components => {
                                let prev_media = self.preferences.media_playback_enabled;
                                let prev_ql = self.preferences.quicklook_enabled;
                                let prev_hold = self.preferences.quickview_hold_space;
                                self.components.settings_body(
                                    ui,
                                    &mut self.preferences.media_playback_enabled,
                                    &mut self.preferences.quicklook_enabled,
                                    &mut self.preferences.quickview_hold_space,
                                    writable,
                                );
                                if self.preferences.media_playback_enabled != prev_media {
                                    self.handle_media_playback_toggled(ui.ctx());
                                }
                                if self.preferences.quicklook_enabled != prev_ql
                                    || self.preferences.quickview_hold_space != prev_hold
                                {
                                    self.sync_quickview_service(ui.ctx());
                                }
                            }
                            Page::Providers => self.agent.provider_settings_body(ui),
                            Page::Shortcuts => {
                                shortcut_settings(ui, &mut self.settings_window.shortcut_query)
                            }
                            Page::About => {
                                self.poll_update_check();
                                let start_check =
                                    about_settings(ui, &self.settings_window.update_status);
                                if start_check {
                                    self.start_update_check(ui.ctx());
                                }
                            }
                            Page::External => unreachable!("External Apps owns its scroll area"),
                        }
                    });
                None
            })
            .inner;

        if page == Page::Providers && self.agent.has_model_review() {
            self.leave_settings_page(&ctx, page);
            return (true, None);
        }
        (false, external_action)
    }

    fn leave_settings_page(&mut self, ctx: &egui::Context, page: Page) {
        match page {
            Page::External => self.external.close_settings(ctx),
            Page::Providers => self.agent.clear_provider_input(),
            _ => {}
        }
    }

    fn poll_update_check(&mut self) {
        if let Some(rx) = &self.settings_window.update_rx {
            match rx.try_recv() {
                Ok(status) => {
                    self.settings_window.update_status = status;
                    self.settings_window.update_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if matches!(self.settings_window.update_status, UpdateStatus::Checking) {
                        self.settings_window.update_status =
                            UpdateStatus::Failed("Update check stopped unexpectedly.".into());
                    }
                    self.settings_window.update_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn start_update_check(&mut self, ctx: &egui::Context) {
        if self.settings_window.update_rx.is_some() {
            return;
        }
        let current = env!("CARGO_PKG_VERSION").to_owned();
        if std::env::var_os("FOCUSVIEW_OFFLINE").is_some() {
            self.settings_window.update_status =
                UpdateStatus::Failed("Network is disabled for this session.".into());
            return;
        }
        self.settings_window.update_status = UpdateStatus::Checking;
        let (tx, rx) = std::sync::mpsc::channel();
        self.settings_window.update_rx = Some(rx);
        let wake_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("focusview-update-check".into())
            .spawn(move || {
                let outcome = check_github_latest_release(&current);
                let _ = tx.send(outcome);
                wake_ctx.request_repaint();
            })
            .ok();
        ctx.request_repaint();
    }
}

fn check_github_latest_release(current: &str) -> UpdateStatus {
    #[cfg(windows)]
    {
        let cancel = focusview_cloud::Cancellation::default();
        match focusview_cloud_windows::fetch_github_latest_release(GITHUB_OWNER_REPO, &cancel) {
            Ok(None) => UpdateStatus::NoReleasesYet {
                current: current.to_owned(),
            },
            Ok(Some(bytes)) => {
                let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                    return UpdateStatus::Failed(
                        "Received an unreadable response from GitHub Releases.".into(),
                    );
                };
                let Some(tag) = val.get("tag_name").and_then(|v| v.as_str()) else {
                    return UpdateStatus::Failed("GitHub release metadata had no tag name.".into());
                };
                let tag_clean: String = tag
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(64)
                    .collect();
                if tag_clean.is_empty() {
                    return UpdateStatus::Failed(
                        "GitHub release metadata had an invalid tag.".into(),
                    );
                }
                let allowed_prefix = format!("{GITHUB_RELEASES_URL}/");
                let html_url = val
                    .get("html_url")
                    .and_then(|v| v.as_str())
                    .filter(|u| {
                        (*u == GITHUB_RELEASES_URL || u.starts_with(&allowed_prefix))
                            && u.len() <= 512
                            && !u.chars().any(char::is_control)
                    })
                    .unwrap_or(GITHUB_RELEASES_URL)
                    .to_owned();
                if is_newer_semver(current, &tag_clean) {
                    UpdateStatus::UpdateAvailable {
                        latest: tag_clean,
                        url: html_url,
                    }
                } else {
                    UpdateStatus::UpToDate {
                        current: current.to_owned(),
                        latest: tag_clean,
                    }
                }
            }
            Err(focusview_cloud::Error::Timeout) => {
                UpdateStatus::Failed("GitHub Releases timed out. Try again in a moment.".into())
            }
            Err(focusview_cloud::Error::Provider(code)) => {
                UpdateStatus::Failed(format!("GitHub Releases returned HTTP {code}."))
            }
            Err(_) => UpdateStatus::Failed(
                "Could not reach GitHub Releases. Check your internet connection.".into(),
            ),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = current;
        UpdateStatus::Failed("Update check is only available on Windows.".into())
    }
}

fn parse_semver_triple(version: &str) -> Option<(u64, u64, u64)> {
    let trimmed = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

fn is_newer_semver(current: &str, latest: &str) -> bool {
    match (parse_semver_triple(current), parse_semver_triple(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

fn embedded_settings_caption(ui: &mut Ui, nav_width: f32, pending: bool) -> bool {
    let rect = ui.max_rect();
    for (text, offset, color) in [
        ("FOCUSVIEW", 16., CREAM.gamma_multiply(0.72)),
        ("SETTINGS", nav_width + 23., SECONDARY),
    ] {
        let mut job = egui::text::LayoutJob::simple(
            text.into(),
            FontId::new(10., FontFamily::Name(SEMIBOLD.into())),
            color,
            f32::INFINITY,
        );
        job.sections[0].format.extra_letter_spacing = 1.8;
        let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let pos = Align2::LEFT_CENTER
            .anchor_size(rect.left_center() + vec2(offset, 0.), text.size())
            .min;
        ui.painter().galley(pos, text, color);
    }
    let controls_width = 46.;
    let controls_start = rect.right_top() - vec2(controls_width, 0.);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(
                controls_start,
                vec2(controls_width, 32.),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            ui.spacing_mut().button_padding = egui::Vec2::ZERO;
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            widgets.inactive.bg_stroke = Stroke::NONE;
            ui.add_enabled_ui(!pending, |ui| {
                caption_button(ui, "\u{e8bb}", "Close settings")
            })
            .inner
            .clicked()
        },
    )
    .inner
}

fn caption_button(ui: &mut Ui, glyph: &str, label: &str) -> egui::Response {
    let response = ui.add_sized(vec2(46., 32.), egui::Button::new("").corner_radius(0));
    if let Some(icon) = crate::ui_chrome::Icon::from_glyph(glyph) {
        crate::ui_chrome::icons::paint(ui.painter(), response.rect, 10., icon, CREAM);
    } else {
        ui.painter().text(
            response.rect.center() - vec2(0., 5.),
            Align2::CENTER_CENTER,
            glyph,
            font(10.),
            CREAM,
        );
    }
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
    response
}

fn settings_nav_button(ui: &mut Ui, current: &mut Page, page: Page) {
    let selected = *current == page;
    let color = if selected { CREAM } else { SECONDARY };
    let response = ui.add_sized(
        vec2(ui.available_width(), 34.),
        egui::Button::new("").frame(false),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            response.enabled(),
            selected,
            page.label(),
        )
    });
    let painter = ui.painter();
    let fill = if response.is_pointer_button_down_on() {
        crate::ui_chrome::SURFACE_ACTIVE
    } else if selected {
        crate::ui_chrome::ACCENT_SURFACE
    } else if response.hovered() {
        crate::ui_chrome::SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(response.rect, 4., fill);
    if selected {
        crate::ui_chrome::paint_selection_indicator(painter, response.rect);
    }
    if response.gained_focus() {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    if response.has_focus() {
        painter.rect_stroke(
            response.rect,
            4.,
            Stroke::new(1., crate::ui_chrome::ACCENT_HAIRLINE),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect =
        Rect::from_center_size(response.rect.left_center() + vec2(18., 0.), vec2(15., 15.));
    if let Some(icon) = crate::ui_chrome::Icon::from_glyph(page.glyph()) {
        crate::ui_chrome::icons::paint(
            painter,
            icon_rect,
            13.5,
            icon,
            if selected { ACCENT } else { color },
        );
    }
    painter.text(
        response.rect.left_center() + vec2(36., 0.),
        Align2::LEFT_CENTER,
        page.label(),
        FontId::proportional(11.5),
        color,
    );
    if response.clicked() {
        *current = page;
    }
}

fn general_settings(
    ui: &mut Ui,
    smooth: &mut bool,
    compare_active_frame: &mut bool,
    media_auto_next_video: &mut bool,
    start_with_windows: &mut bool,
    high_performance_gpu: &mut bool,
    writable: bool,
    multi_window_lock: bool,
) {
    crate::ui_chrome::settings_card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        crate::ui_chrome::section_heading(ui, "ZOOM MOTION");
        ui.add_space(4.);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(writable, |ui| {
                ui.radio_value(smooth, true, "Smooth");
                ui.radio_value(smooth, false, "Instant");
            });
        });
        ui.add_space(2.);
        ui.label(
            RichText::new("Smooth glides to the new zoom level. Instant jumps there in one step.")
                .size(11.)
                .color(SECONDARY),
        );
        if *smooth {
            ui.label(
                RichText::new("When Windows animations are off, zoom changes instantly.")
                    .size(10.)
                    .color(SECONDARY),
            );
        }
        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);
        crate::ui_chrome::section_heading(ui, "COMPARISON");
        ui.add_space(4.);
        ui.add_enabled_ui(writable, |ui| {
            ui.checkbox(compare_active_frame, "Highlight active Compare pane");
        });
        ui.label(
            RichText::new(
                "Draws a 1 px accent hairline around the active pane in side-by-side Compare, or around both panes when pan and zoom are linked.",
            )
            .size(10.5)
            .color(SECONDARY),
        );
        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);
        crate::ui_chrome::section_heading(ui, "VIDEO & AUDIO");
        ui.add_space(4.);
        ui.add_enabled_ui(writable, |ui| {
            ui.checkbox(media_auto_next_video, "Auto-play next video in folder");
        });
        ui.label(
            RichText::new(
                "Automatically advances to the next video in the current folder when playback reaches the end. Left and Right always move between files; use Shift+Left/Right (±5s), Ctrl+Left/Right (±30s), or , / . (frame step) to scrub playback.",
            )
            .size(10.5)
            .color(SECONDARY),
        );
        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);
        crate::ui_chrome::section_heading(ui, "STARTUP");
        ui.add_space(4.);
        ui.add_enabled_ui(writable, |ui| {
            ui.checkbox(start_with_windows, "Start FocusView with Windows");
        });
        ui.label(
            RichText::new(
                "Launches FocusView silently in the Windows system tray at sign-in so QuickView (Space) is ready right away.",
            )
            .size(10.5)
            .color(SECONDARY),
        );
        ui.add_space(8.);
        ui.separator();
        ui.add_space(6.);
        crate::ui_chrome::section_heading(ui, "GRAPHICS");
        ui.add_space(4.);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(writable, |ui| {
                ui.radio_value(high_performance_gpu, false, "Power Saver (Integrated GPU)");
                ui.radio_value(high_performance_gpu, true, "High Performance (Dedicated GPU)");
            });
        });
        ui.add_space(2.);
        ui.label(
            RichText::new(
                "Power Saver keeps laptops cool and lets dedicated GPUs sleep. High Performance uses your discrete GPU for maximum speed on large folders. Takes effect after restarting FocusView.",
            )
            .size(10.5)
            .color(SECONDARY),
        );
        if !writable {
            let note = if multi_window_lock {
                "Settings are read-only while another FocusView window is open."
            } else {
                "Settings are still loading or read-only."
            };
            ui.label(RichText::new(note).size(10.).color(SECONDARY));
        }
    });
}

fn about_settings(ui: &mut Ui, update_status: &UpdateStatus) -> bool {
    let mut start_check = false;
    let content_width = (ui.available_width().min(480.) - 38.).max(0.);
    crate::ui_chrome::settings_card_frame()
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_width(content_width);
            ui.spacing_mut().interact_size.y = 12.;
            ui.spacing_mut().item_spacing.y = 10.;
            ui.label(heading("FOCUSVIEW", 16., 1.2, CREAM));
            ui.label(
                RichText::new("Native Windows image, video & audio viewer")
                    .size(11.)
                    .color(QUIET),
            );
            ui.separator();
            for (label, value) in [
                (
                    "VERSION",
                    option_env!("FOCUSVIEW_BUILD_IDENTITY").unwrap_or(env!("CARGO_PKG_VERSION")),
                ),
                ("PLATFORM", "Windows · Rust · wgpu"),
                (
                    "OPEN SOURCE",
                    "GPL-3.0-only · Optional Media Playback powered by libmpv",
                ),
                ("PHILOSOPHY", "THE IMAGE IS THE INTERFACE"),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.;
                    let label_width = 108_f32.min(content_width * 0.45);
                    ui.allocate_ui_with_layout(
                        vec2(label_width, 12.),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(label_width);
                            ui.label(
                                RichText::new(label)
                                    .size(8.)
                                    .extra_letter_spacing(1.5)
                                    .color(crate::ui_chrome::ACCENT),
                            );
                        },
                    );
                    ui.add(egui::Label::new(RichText::new(value).size(10.)).wrap());
                });
            }
            ui.add_space(4.);
            ui.separator();
            ui.add_space(2.);
            crate::ui_chrome::section_heading(ui, "UPDATES");
            ui.label(
                RichText::new(
                    "FocusView never checks for updates in the background. Check GitHub Releases manually whenever you want.",
                )
                .size(10.5)
                .color(SECONDARY),
            );
            let checking = matches!(update_status, UpdateStatus::Checking);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8., 6.);
                let check_btn = ui.add_enabled(
                    !checking,
                    egui::Button::new(
                        RichText::new(if checking {
                            "Checking…"
                        } else {
                            "Check for updates"
                        })
                        .size(10.5)
                        .color(CREAM),
                    )
                    .fill(crate::ui_chrome::SURFACE)
                    .stroke(Stroke::new(1., crate::ui_chrome::BORDER))
                    .corner_radius(5)
                    .min_size(vec2(0., 26.)),
                );
                if check_btn.clicked() {
                    start_check = true;
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("GitHub Releases")
                                .size(10.5)
                                .color(SECONDARY),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(1., crate::ui_chrome::BORDER))
                        .corner_radius(5)
                        .min_size(vec2(0., 26.)),
                    )
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(GITHUB_RELEASES_URL));
                }
                if checking {
                    ui.add(egui::Spinner::new().size(13.).color(ACCENT));
                }
            });
            match update_status {
                UpdateStatus::Idle | UpdateStatus::Checking => {}
                UpdateStatus::UpToDate { current, latest } => {
                    ui.label(
                        RichText::new(format!(
                            "You're up to date (v{current}, latest release {latest})."
                        ))
                        .size(10.5)
                        .color(SECONDARY),
                    );
                }
                UpdateStatus::NoReleasesYet { current } => {
                    ui.label(
                        RichText::new(format!(
                            "No public GitHub releases published yet — running v{current}."
                        ))
                        .size(10.5)
                        .color(SECONDARY),
                    );
                }
                UpdateStatus::UpdateAvailable { latest, url } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Update available: {latest}"))
                                .size(10.5)
                                .color(ACCENT),
                        );
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Open download page")
                                        .size(10.5)
                                        .color(CREAM),
                                )
                                .fill(crate::ui_chrome::ACCENT_SURFACE)
                                .stroke(Stroke::new(1., ACCENT))
                                .corner_radius(5)
                                .min_size(vec2(0., 24.)),
                            )
                            .clicked()
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        }
                    });
                }
                UpdateStatus::Failed(msg) => {
                    ui.label(RichText::new(msg).size(10.5).color(SECONDARY));
                }
            }
        });
    start_check
}

fn matching_shortcuts(
    query: &str,
) -> impl Iterator<Item = &'static super::shortcut_reference::Shortcut> {
    let filter = query.trim().to_lowercase();
    super::shortcut_reference::settings_rows().filter(move |row| {
        row.label.to_lowercase().contains(&filter) || row.gesture.to_lowercase().contains(&filter)
    })
}

fn shortcut_settings(ui: &mut Ui, query: &mut String) {
    let search_id = ui.make_persistent_id("settings-shortcut-search");
    crate::browser_ui::accept_accessible_value(ui.ctx(), search_id, query, 128);
    let preferred_width = ui.fonts_mut(|fonts| {
        let row_width = matching_shortcuts(query)
            .map(|row| {
                fonts
                    .layout_no_wrap(row.label.into(), FontId::proportional(10.), CREAM)
                    .size()
                    .x
            })
            .reduce(f32::max);
        // Match the pinned search field's layout when there are no rows to size it.
        row_width.map_or_else(
            || {
                let query_width = fonts
                    .layout_no_wrap(query.clone(), FontId::proportional(11.), CREAM)
                    .size()
                    .x;
                (query_width + 46.).max(174.)
            },
            // Insets and border surround the 180-point key column and 20-point gap.
            |label_width| 230. + label_width,
        )
    });
    let width = ui.available_width().min(preferred_width);
    let search_focused = ui.memory(|memory| memory.has_focus(search_id));
    let focus_fill = Color32::from_gray(23);
    let search_margin = egui::Margin {
        left: 10,
        right: if query.is_empty() { 10 } else { 3 },
        top: 0,
        bottom: 0,
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 8.;
        egui::Frame::NONE
            .fill(if search_focused { focus_fill } else { PANEL })
            .stroke(Stroke::new(
                1.,
                if search_focused { focus_fill } else { DIVIDER },
            ))
            .corner_radius(4)
            .inner_margin(search_margin)
            .show(ui, |ui| {
                ui.set_width((width - search_margin.sum().x - 2.).max(0.));
                ui.spacing_mut().interact_size.y = 34.;
                ui.spacing_mut().item_spacing.x = 0.;
                ui.horizontal(|ui| {
                    let has_query = !query.is_empty();
                    let clear = if has_query { 24. } else { 0. };
                    let text_width = (ui.available_width() - clear).max(0.);
                    let response = ui.add_sized(
                        vec2(text_width, 34.),
                        egui::TextEdit::singleline(query)
                            .id(search_id)
                            .desired_width(text_width)
                            .font(FontId::proportional(11.))
                            .text_color(if search_focused {
                                Color32::WHITE
                            } else {
                                CREAM
                            })
                            .vertical_align(egui::Align::Center)
                            .frame(egui::Frame::NONE)
                            .hint_text("Search shortcuts")
                            .char_limit(128),
                    );
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label("Search keyboard shortcuts");
                        node.add_action(egui::accesskit::Action::SetValue);
                    });
                    if has_query {
                        ui.spacing_mut().interact_size.y = 24.;
                        ui.spacing_mut().button_padding = vec2(4., 0.);
                        if clear_shortcut_search(ui).clicked() {
                            query.clear();
                            response.request_focus();
                        }
                    }
                });
            });
        let mut rows = matching_shortcuts(query).peekable();
        if rows.peek().is_none() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                ui.spacing_mut().interact_size.y = 18.;
                ui.add_space(2.);
                ui.label(
                    RichText::new("No matching shortcuts.")
                        .size(10.)
                        .color(SECONDARY),
                );
            });
            return;
        }
        ui.add_space(2.);
        crate::ui_chrome::settings_card_frame()
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width((width - 26.).max(0.));
                ui.spacing_mut().item_spacing.y = 0.;
                let mut first = true;
                for row in rows {
                    if !first {
                        let (rule, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
                        ui.painter().hline(
                            rule.x_range(),
                            rule.center().y,
                            Stroke::new(1., DIVIDER),
                        );
                    }
                    first = false;
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), 26.),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let chord_width = ui.available_width().min(96.);
                            let label_width = (ui.available_width() - chord_width - 8.).max(0.);
                            ui.allocate_ui_with_layout(
                                vec2(label_width, 22.),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_width(label_width);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(row.label).size(10.5).color(CREAM),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(row.gesture)
                                            .font(super::shortcut_reference::monospace(10.))
                                            .color(ACCENT),
                                    );
                                },
                            );
                        },
                    );
                }
            });
    });
}

fn clear_shortcut_search(ui: &mut Ui) -> egui::Response {
    let response = ui
        .add_sized(
            vec2(24., 24.),
            egui::Button::new("").frame_when_inactive(false),
        )
        .on_hover_text("Clear search");
    crate::ui_chrome::icons::paint(
        ui.painter(),
        response.rect,
        9.5,
        crate::ui_chrome::Icon::Close,
        if response.hovered() { CREAM } else { SECONDARY },
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Clear search"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_settings_footer_remains_inside_the_resized_client() {
        use focusview_external_apps::{App, Config};
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        viewer.external = crate::external_ui::Panel::new(
            Config {
                apps: (1..=3)
                    .map(|n| App {
                        display_name: format!("Editor {n}"),
                        executable: format!(r"C:\fixture\editor{n}.exe").into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            None,
        );
        viewer.settings_window.page = Page::External;
        for size in [vec2(723., 538.), vec2(510., 335.), vec2(1100., 750.)] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let mut draw = || {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(rect),
                        ..Default::default()
                    },
                    |ui| {
                        viewer.settings_frame(ui, egui::ViewportClass::Immediate, true);
                    },
                );
                out.textures_delta.clear();
                out
            };
            draw();
            let out = draw();
            if size.x >= 700. {
                for label in ["Move up: Editor 1", "Move down: Editor 1"] {
                    let b = out
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .unwrap()
                        .nodes
                        .iter()
                        .find_map(|(_, node)| {
                            (node.label() == Some(label))
                                .then(|| node.bounds())
                                .flatten()
                        })
                        .unwrap_or_else(|| panic!("missing {label} at {size:?}"));
                    let btn_rect = Rect::from_min_max(
                        pos2(b.x0 as f32, b.y0 as f32),
                        pos2(b.x1 as f32, b.y1 as f32),
                    );
                    assert!(
                        out.shapes.iter().any(|clipped| match &clipped.shape {
                            egui::Shape::LineSegment { points, .. } => {
                                btn_rect.contains(points[0])
                                    && clipped.clip_rect.contains(points[0])
                            }
                            _ => false,
                        }),
                        "missing vector reorder arrow for {label} at {size:?}"
                    );
                }
            }
            for label in ["Save applications", "Cancel"] {
                let bounds = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find_map(|(_, node)| {
                        (node.label() == Some(label))
                            .then(|| node.bounds())
                            .flatten()
                    })
                    .unwrap_or_else(|| panic!("{label} missing at {size:?}"));
                assert!(
                    bounds.y1 <= f64::from(size.y)
                        && bounds.x1 <= f64::from(size.x)
                        && bounds.y0 >= 0.,
                    "{label} clipped at {size:?}: {bounds:?}"
                );
            }
        }
    }
    #[test]
    fn first_component_cards_fit_the_settings_view_and_about_values_align() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let frame = |viewer: &mut Viewer| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(723., 538.))),
                    ..Default::default()
                },
                |ui| {
                    viewer.settings_frame(ui, egui::ViewportClass::EmbeddedWindow, true);
                },
            );
            output.textures_delta.clear();
            output
        };
        viewer.settings_window.page = Page::Components;
        frame(&mut viewer);
        let components = frame(&mut viewer);
        let painted = |out: &egui::FullOutput, label: &str| {
            out.shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == label
                            && shape.clip_rect.contains_rect(text.visual_bounding_rect()) =>
                    {
                        Some(text.pos)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{label} is not fully visible"))
        };
        let explorer = painted(&components, "EXPLORER");
        let filmstrip = painted(&components, "FILMSTRIP");
        let editor = painted(&components, "EDITOR");
        assert!(explorer.y < filmstrip.y && filmstrip.y < editor.y);
        assert!(
            !components.shapes.iter().any(|s| matches!(
                &s.shape,
                egui::Shape::Text(t)
                    if t.galley.text() == "Unload"
                        || t.galley.text() == "Registered actions"
                        || t.galley.text() == "LOCAL INTELLIGENCE"
            )),
            "Components settings must not expose Filmstrip Unload, Registered actions, or unshipped Local Intelligence"
        );
        viewer.settings_window.page = Page::About;
        let about = frame(&mut viewer);
        let platform = painted(&about, "Windows · Rust · wgpu");
        let philosophy = painted(&about, "THE IMAGE IS THE INTERFACE");
        assert!((platform.x - philosophy.x).abs() <= 0.5);
    }

    #[test]
    fn general_exposes_both_modes_and_embedded_external_cancel_leaves_the_draft() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let frame = |viewer: &mut Viewer, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(723., 538.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    viewer.settings_frame(ui, egui::ViewportClass::EmbeddedWindow, true);
                },
            );
            out.textures_delta.clear();
            out
        };
        assert!(viewer.settings_window.page == Page::General);
        assert!(viewer.preferences.smooth_zoom);
        let opened = frame(&mut viewer, vec![]);
        let nodes = &opened.platform_output.accesskit_update.unwrap().nodes;
        for label in ["General", "Smooth", "Instant"] {
            assert!(nodes.iter().any(|(_, node)| node.label() == Some(label)));
        }
        viewer.settings_window.page = Page::External;
        let opened = frame(&mut viewer, vec![]);
        let nodes = &opened.platform_output.accesskit_update.unwrap().nodes;
        let (cancel, _) = nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Cancel"))
            .unwrap();
        let cancel = *cancel;
        frame(&mut viewer, vec![]);
        frame(
            &mut viewer,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_node: cancel,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    data: None,
                },
            )],
        );
        assert!(viewer.settings_window.page == Page::General);
        assert!(!viewer.external.visible());
    }

    #[test]
    fn settings_escape_closes_only_the_embedded_settings_view() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(true);
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let frame = |viewer: &mut Viewer, key, modifiers| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 700.))),
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ui| {
                    viewer.begin_components(ui.ctx());
                    viewer.show_management_windows(ui.ctx());
                },
            );
            output.textures_delta.clear();
            output
        };
        let opened = frame(&mut viewer, Key::Comma, Modifiers::CTRL);
        assert!(viewer.settings_window.visible);
        let nodes = &opened.platform_output.accesskit_update.unwrap().nodes;
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Shortcuts"))
        );
        let closed = frame(&mut viewer, Key::Escape, Modifiers::NONE);
        assert!(!viewer.settings_window.visible);
        assert!(closed.viewport_output.values().all(|viewport| {
            !viewport
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Close))
        }));
    }

    #[test]
    fn centered_settings_position_centers_over_owner_and_clamps_titlebar_inside_work_area() {
        let default_size = vec2(904., 672.);
        let outer_size = default_size + vec2(16., 38.);
        let work = Rect::from_min_size(pos2(0., 0.), vec2(1920., 1040.));
        let owner = Rect::from_min_size(pos2(300., 140.), vec2(1200., 800.));
        let pos = centered_settings_position(Some(owner), Some(work), default_size).unwrap();
        assert_eq!(
            pos,
            pos2(
                owner.center().x - outer_size.x * 0.5,
                owner.center().y - outer_size.y * 0.5
            )
        );
        assert_ne!(pos, Pos2::ZERO);

        // Fallback when owner rect is unavailable centers on monitor work area, never (0, 0).
        let fallback = centered_settings_position(None, Some(work), default_size).unwrap();
        assert_eq!(
            fallback,
            pos2(
                (work.width() - outer_size.x) * 0.5,
                (work.height() - outer_size.y) * 0.5
            )
        );
        assert_ne!(fallback, Pos2::ZERO);

        // Clamps when owner is dragged partially off the top-left of the monitor so titlebar stays reachable.
        let high_owner = Rect::from_min_size(pos2(-500., -300.), vec2(600., 400.));
        let clamped =
            centered_settings_position(Some(high_owner), Some(work), default_size).unwrap();
        assert!(clamped.x >= work.left() && clamped.y >= work.top());
    }
}
