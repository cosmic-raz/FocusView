//! Zero-black-screen owned OS overlay viewports for Video & Audio playback:
//! - `focusview-media-context-menu`: VLC-style hierarchical right-click menu
//! - `focusview-media-popover`: Live Audio/Video Effects & EQ, Subtitles, Speed/Playback, Jump-to-time
//! - `focusview-media-fullscreen-bar`: Auto-hiding floating fullscreen mini-controller pill + cursor hide
//! - `focusview-media-osd`: Mouse-passthrough top-right transient feedback pill
//!
//! Because all four viewports are registered in `windows_owned_viewport_ids()`, `eframe` creates
//! them as Win32 top-level windows owned by `main_hwnd` that composite cleanly above `libmpv`'s
//! live hardware D3D11 child `HWND` without ever hiding or blanking the video surface.

use super::*;
use crate::{
    file_actions::FileCommand,
    preferences::MediaBookmark,
    ui_chrome::{
        ACCENT, ACCENT_HAIRLINE, ACCENT_HOVER, ACCENT_SURFACE, BORDER, BORDER_HOVER, CANVAS, Icon,
        MENU_BORDER, MENU_SURFACE, PANEL, SURFACE, SURFACE_ACTIVE, SURFACE_HOVER, TEXT_MUTED,
        TEXT_PRIMARY, TEXT_SECONDARY, icons, paint_selection_indicator,
    },
};
use focusview_media::{
    AspectRatioOverride, AudioChannelMode, DeinterlaceMode, EQ_MAX_GAIN_DB, EQ_MIN_GAIN_DB,
    EQ_SHORT_LABELS, EqualizerConfig, EqualizerPreset, MAX_AUDIO_DELAY_MS, MAX_SUB_DELAY_MS,
    MAX_SUB_POS, MAX_SUB_SCALE, MAX_VIDEO_ADJUST, MAX_VIDEO_SHARPEN, MAX_VOLUME_PERCENT,
    MIN_AUDIO_DELAY_MS, MIN_SUB_DELAY_MS, MIN_SUB_POS, MIN_SUB_SCALE, MIN_VIDEO_ADJUST,
    MIN_VIDEO_SHARPEN, MediaStatus, SubtitleChoice, VideoAdjustments, VideoCropPreset,
    clamp_audio_delay_ms, clamp_rate, clamp_sub_delay_ms, clamp_sub_pos, clamp_sub_scale,
    clamp_video_zoom, normalize_video_rotate,
};

pub(crate) const FULLSCREEN_IDLE_TIMEOUT: Duration = Duration::from_millis(2_500);
pub(crate) const OSD_DISPLAY_DURATION: Duration = Duration::from_millis(1_400);

pub(crate) fn context_menu_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("focusview-media-context-menu")
}

pub(crate) fn popover_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("focusview-media-popover")
}

pub(crate) fn fullscreen_bar_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("focusview-media-fullscreen-bar")
}

pub(crate) fn osd_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("focusview-media-osd")
}

pub(crate) fn owned_viewport_ids() -> [egui::ViewportId; 4] {
    [
        context_menu_viewport_id(),
        popover_viewport_id(),
        fullscreen_bar_viewport_id(),
        osd_viewport_id(),
    ]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EffectsTab {
    #[default]
    Audio,
    Video,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaPopoverKind {
    EffectsAndSync { tab: EffectsTab },
    Subtitles,
    SpeedAndPlayback,
    JumpToTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContextSubmenu {
    Playback,
    Audio,
    Video,
    Subtitles,
    View,
    File,
}

#[derive(Default)]
pub(crate) struct ContextMenuState {
    pub(crate) open: bool,
    pub(crate) pane: Pane,
    pub(crate) target_path: PathBuf,
    pub(crate) screen_anchor: Pos2,
    pub(crate) submenu: Option<ContextSubmenu>,
    pub(crate) frames_open: u32,
    pub(crate) had_focus: bool,
}

#[derive(Default)]
pub(crate) struct PopoverState {
    pub(crate) kind: Option<MediaPopoverKind>,
    pub(crate) anchor_client_rect: Option<Rect>,
    pub(crate) jump_input: String,
    pub(crate) jump_error: Option<String>,
    pub(crate) request_jump_focus: bool,
    pub(crate) rate_input: String,
    pub(crate) rate_editing: bool,
    pub(crate) rate_error: Option<String>,
    pub(crate) eq_presets_expanded: bool,
    pub(crate) audio_devices_expanded: bool,
    pub(crate) frames_open: u32,
    pub(crate) had_focus: bool,
}

/// Balanced RAII guard around Win32 `ShowCursor` so the OS cursor can never remain hidden.
#[derive(Default)]
pub(crate) struct CursorHideGuard {
    hidden: bool,
    _not_send_sync: std::marker::PhantomData<*mut ()>,
}

impl CursorHideGuard {
    pub(crate) fn set_hidden(&mut self, hide: bool) {
        if self.hidden == hide {
            return;
        }
        self.hidden = hide;
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowCursor(!hide);
        }
    }
}

impl Drop for CursorHideGuard {
    fn drop(&mut self) {
        self.set_hidden(false);
    }
}

pub(crate) struct FullscreenHudState {
    pub(crate) last_activity: Instant,
    pub(crate) last_root_pointer: Option<Pos2>,
    pub(crate) last_os_cursor: Option<(i32, i32)>,
    pub(crate) pill_hovered: bool,
    pub(crate) cursor_guard: CursorHideGuard,
}

impl Default for FullscreenHudState {
    fn default() -> Self {
        Self {
            last_activity: Instant::now(),
            last_root_pointer: None,
            last_os_cursor: None,
            pill_hovered: false,
            cursor_guard: CursorHideGuard::default(),
        }
    }
}

impl FullscreenHudState {
    pub(crate) fn record_activity(&mut self, now: Instant) {
        self.last_activity = now;
    }

    pub(crate) fn is_visible(&self, now: Instant, paused_or_eof: bool, overlay_open: bool) -> bool {
        paused_or_eof
            || self.pill_hovered
            || overlay_open
            || now.saturating_duration_since(self.last_activity) < FULLSCREEN_IDLE_TIMEOUT
    }

    pub(crate) fn remaining_until_hide(
        &self,
        now: Instant,
        paused_or_eof: bool,
        overlay_open: bool,
    ) -> Option<Duration> {
        if paused_or_eof || self.pill_hovered || overlay_open {
            return None;
        }
        let elapsed = now.saturating_duration_since(self.last_activity);
        (elapsed < FULLSCREEN_IDLE_TIMEOUT).then(|| FULLSCREEN_IDLE_TIMEOUT - elapsed)
    }
}

#[derive(Default)]
pub(crate) struct OsdState {
    message: String,
    expires_at: Option<Instant>,
}

impl OsdState {
    pub(crate) fn show(&mut self, message: impl Into<String>, now: Instant) {
        self.message = message.into();
        self.expires_at = Some(now + OSD_DISPLAY_DURATION);
    }

    pub(crate) fn active(&self, now: Instant) -> Option<(&str, Duration)> {
        let exp = self.expires_at?;
        if now < exp && !self.message.is_empty() {
            Some((self.message.as_str(), exp.saturating_duration_since(now)))
        } else {
            None
        }
    }

    pub(crate) fn clear(&mut self) {
        self.expires_at = None;
        self.message.clear();
    }
}

#[derive(Default)]
pub(crate) struct MediaOverlayState {
    pub(crate) context_menu: ContextMenuState,
    pub(crate) popover: PopoverState,
    pub(crate) fullscreen_hud: FullscreenHudState,
    pub(crate) osd: OsdState,
    pub(crate) in_canvas_more_open: bool,
}

impl MediaOverlayState {
    pub(crate) fn any_interactive_open(&self) -> bool {
        self.context_menu.open || self.popover.kind.is_some()
    }

    pub(crate) fn close_interactive(&mut self) -> bool {
        let had = self.any_interactive_open();
        self.close_context_menu();
        self.close_popover();
        had
    }

    pub(crate) fn close_context_menu(&mut self) {
        self.context_menu.open = false;
        self.context_menu.submenu = None;
        self.context_menu.frames_open = 0;
        self.context_menu.had_focus = false;
    }

    pub(crate) fn close_popover(&mut self) {
        self.popover.kind = None;
        self.popover.anchor_client_rect = None;
        self.popover.jump_error = None;
        self.popover.rate_input.clear();
        self.popover.rate_editing = false;
        self.popover.rate_error = None;
        self.popover.eq_presets_expanded = false;
        self.popover.audio_devices_expanded = false;
        self.popover.frames_open = 0;
        self.popover.had_focus = false;
    }

    pub(crate) fn toggle_popover(
        &mut self,
        kind: MediaPopoverKind,
        anchor_client_rect: Option<Rect>,
    ) {
        self.close_context_menu();
        if self.popover.kind == Some(kind) {
            self.close_popover();
            return;
        }
        self.popover.kind = Some(kind);
        self.popover.anchor_client_rect = anchor_client_rect;
        self.popover.frames_open = 0;
        self.popover.had_focus = false;
        self.popover.eq_presets_expanded = false;
        self.popover.audio_devices_expanded = false;
        self.popover.jump_error = None;
        self.popover.rate_input.clear();
        self.popover.rate_editing = false;
        self.popover.rate_error = None;
        if matches!(kind, MediaPopoverKind::JumpToTime) {
            self.popover.request_jump_focus = true;
        }
    }
}

/// Clamps a top-level overlay window of `size` inside `work_area` so it never clips off-screen.
pub(crate) fn clamp_overlay_to_work_area(desired: Pos2, size: egui::Vec2, work_area: Rect) -> Pos2 {
    if !work_area.is_finite() || !work_area.is_positive() {
        return desired;
    }
    let margin = 6.0;
    let min_x = work_area.left() + margin;
    let min_y = work_area.top() + margin;
    let max_x = (work_area.right() - margin - size.x).max(min_x);
    let max_y = (work_area.bottom() - margin - size.y).max(min_y);
    pos2(desired.x.clamp(min_x, max_x), desired.y.clamp(min_y, max_y))
}

/// Parses `HH:MM:SS`, `MM:SS`, or `SS` (with optional `.ms`) into a `Duration`.
pub(crate) fn parse_jump_timestamp(text: &str) -> Option<Duration> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    let total_secs = match parts.as_slice() {
        [ss] => {
            let s: f64 = ss.trim().parse().ok()?;
            if !s.is_finite() || s < 0.0 {
                return None;
            }
            s
        }
        [mm, ss] => {
            let m: u64 = mm.trim().parse().ok()?;
            let s: f64 = ss.trim().parse().ok()?;
            if !s.is_finite() || !(0.0..60.0).contains(&s) {
                return None;
            }
            (m as f64) * 60.0 + s
        }
        [hh, mm, ss] => {
            let h: u64 = hh.trim().parse().ok()?;
            let m: u64 = mm.trim().parse().ok()?;
            let s: f64 = ss.trim().parse().ok()?;
            if m >= 60 || !s.is_finite() || !(0.0..60.0).contains(&s) {
                return None;
            }
            (h as f64) * 3600.0 + (m as f64) * 60.0 + s
        }
        _ => return None,
    };
    if !total_secs.is_finite() || !(0.0..=604_800.0).contains(&total_secs) {
        return None;
    }
    Some(Duration::from_secs_f64(total_secs))
}

/// Parses a user-typed playback speed (e.g. `"1.35"`, `"1.35x"`, `"2×"`, or `"0,75"`)
/// into a valid rate clamped to `0.25..=4.0` (rounded to 2 decimal places).
pub(crate) fn parse_playback_rate(text: &str) -> Option<f64> {
    let trimmed = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, 'x' | 'X' | '×'))
        .trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.starts_with('+') {
        return None;
    }
    let normalized = trimmed.replace(',', ".");
    let parsed: f64 = normalized.parse().ok()?;
    if !parsed.is_finite() || parsed <= 0.0 {
        return None;
    }
    let clamped = clamp_rate(parsed);
    Some((clamped * 100.0).round() / 100.0)
}

pub(crate) fn format_rate_badge(rate: f64) -> String {
    if (rate - rate.round()).abs() < 0.005 {
        format!("{:.0}×", rate)
    } else if ((rate * 10.0) - (rate * 10.0).round()).abs() < 0.005 {
        format!("{rate:.1}×")
    } else {
        format!("{rate:.2}×")
    }
}

/// Precision razor-thin `3 px` (`5 px` on hover) hairline scrubber with `#F5551A` progress fill,
/// crisp `10 px` warm-cream thumb, A→B loop ticks, bookmark markers, and full AccessKit support.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hairline_scrubber(
    ui: &mut Ui,
    id_salt: &str,
    access_label: &str,
    status: &MediaStatus,
    bookmarks: &[MediaBookmark],
    width: f32,
) -> Option<Duration> {
    let end = status.duration.unwrap_or_default().as_secs_f64();
    let seekable = status.seekable && end > 0.0;
    let max_secs = end.max(0.001);
    let current = status.position.as_secs_f64().clamp(0.0, end.max(0.0));

    let (rect, response) = ui.allocate_exact_size(
        vec2(width.max(48.0), 22.0),
        if seekable {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    super::controls::mark_slider_owns_arrows(&response);

    let mut next_secs: Option<f64> = None;

    // AccessKit SetValue action support
    let ak_value = ui.ctx().input(|i| {
        i.events.iter().find_map(|ev| match ev {
            egui::Event::AccessKitActionRequest(req)
                if req.target_node == egui::accesskit::NodeId(response.id.value())
                    && req.action == egui::accesskit::Action::SetValue =>
            {
                match req.data {
                    Some(egui::accesskit::ActionData::NumericValue(v)) => Some(v),
                    _ => None,
                }
            }
            _ => None,
        })
    });
    if seekable
        && let Some(v) = ak_value
        && v.is_finite()
    {
        next_secs = Some(v.clamp(0.0, end));
    }

    // Pointer click / drag
    if seekable
        && (response.clicked() || response.dragged())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let pad = 5.0;
        let usable = (rect.width() - pad * 2.0).max(1.0);
        let t = ((pointer.x - (rect.left() + pad)) / usable).clamp(0.0, 1.0);
        next_secs = Some(f64::from(t) * end);
    }

    // Keyboard arrow nudge when slider itself has focus
    if seekable && response.has_focus() {
        let step_dir = ui.ctx().input_mut(|inp| {
            let left = inp.consume_key(Modifiers::NONE, Key::ArrowLeft);
            let right = inp.consume_key(Modifiers::NONE, Key::ArrowRight);
            i32::from(right) - i32::from(left)
        });
        if step_dir != 0 {
            next_secs = Some((current + f64::from(step_dir) * 5.0).clamp(0.0, end));
        }
    }

    let shown_secs = next_secs.unwrap_or(current);
    let frac = if end > 0.0 {
        (shown_secs / end).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };

    response.widget_info(|| egui::WidgetInfo::slider(seekable, shown_secs, access_label));
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Slider);
        node.set_label(access_label);
        node.set_numeric_value(shown_secs);
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(max_secs);
        if seekable {
            node.add_action(egui::accesskit::Action::SetValue);
        } else {
            node.set_disabled();
        }
    });

    let active_hover =
        seekable && (response.hovered() || response.dragged() || response.has_focus());
    let rail_h = if active_hover { 5.0 } else { 3.0 };
    let pad = 5.0;
    let rail = Rect::from_min_max(
        pos2(rect.left() + pad, rect.center().y - rail_h * 0.5),
        pos2(
            (rect.right() - pad).max(rect.left() + pad + 2.0),
            rect.center().y + rail_h * 0.5,
        ),
    );
    let painter = ui.painter();
    let radius = rail_h * 0.5;
    painter.rect_filled(rail, radius, SURFACE_ACTIVE);

    // A -> B loop shaded range & tick markers
    if end > 0.0 {
        let x_for = |d: Duration| -> f32 {
            let f = (d.as_secs_f64() / end).clamp(0.0, 1.0) as f32;
            rail.left() + f * rail.width()
        };
        if let (Some(a), Some(b)) = (status.ab_loop_a, status.ab_loop_b) {
            let xa = x_for(a);
            let xb = x_for(b);
            let (lo, hi) = if xa <= xb { (xa, xb) } else { (xb, xa) };
            let band =
                Rect::from_min_max(pos2(lo, rail.top()), pos2(hi.max(lo + 1.5), rail.bottom()));
            painter.rect_filled(
                band,
                radius,
                Color32::from_rgba_unmultiplied(245, 85, 26, 72),
            );
        }
        for pt in [status.ab_loop_a, status.ab_loop_b].into_iter().flatten() {
            let tx = x_for(pt);
            painter.line_segment(
                [
                    pos2(tx, rect.center().y - 5.5),
                    pos2(tx, rect.center().y + 5.5),
                ],
                Stroke::new(1.5, ACCENT_HOVER),
            );
        }
        for bm in bookmarks {
            let bx = x_for(Duration::from_millis(bm.position_ms));
            painter.circle_filled(pos2(bx, rail.center().y), 2.0, TEXT_PRIMARY);
        }
    }

    let thumb_x = rail.left() + frac * rail.width();
    if frac > 0.001 {
        let fill_rect = Rect::from_min_max(
            rail.min,
            pos2(thumb_x.max(rail.left() + 1.0), rail.bottom()),
        );
        painter.rect_filled(fill_rect, radius, ACCENT);
    }

    if seekable {
        let thumb_r = if active_hover { 5.0 } else { 3.5 };
        let center = pos2(thumb_x, rail.center().y);
        painter.circle_filled(center, thumb_r, TEXT_PRIMARY);
        painter.circle_stroke(center, thumb_r, Stroke::new(1.0, CANVAS));
        if response.has_focus() && !response.hovered() {
            painter.circle_stroke(center, thumb_r + 2.5, Stroke::new(1.0, ACCENT_HAIRLINE));
        }
    }

    if seekable
        && response.hovered()
        && let Some(hover_pos) = response.hover_pos()
    {
        let usable = rail.width().max(1.0);
        let ht = ((hover_pos.x - rail.left()) / usable).clamp(0.0, 1.0);
        let hover_secs = (f64::from(ht) * end).round().max(0.0) as u64;
        let tip = super::controls::transport_time(hover_secs);
        let fg = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new((id_salt, "hover-time")),
        ));
        let galley = fg.layout_no_wrap(tip, FontId::monospace(10.5), TEXT_PRIMARY);
        let pill_w = galley.size().x + 12.0;
        let pill_h = galley.size().y + 5.0;
        let half_w = pill_w * 0.5;
        let cx = hover_pos.x.clamp(
            rail.left() + half_w,
            (rail.right() - half_w).max(rail.left() + half_w),
        );
        // Place cleanly below the scrubber rail so it never collides with the live libmpv child HWND above.
        let pill =
            Rect::from_min_size(pos2(cx - half_w, rail.bottom() + 5.0), vec2(pill_w, pill_h));
        fg.rect(
            pill,
            4.0,
            MENU_SURFACE,
            Stroke::new(1.0, MENU_BORDER),
            egui::StrokeKind::Inside,
        );
        fg.galley(
            pos2(
                pill.center().x - galley.size().x * 0.5,
                pill.center().y - galley.size().y * 0.5,
            ),
            galley,
            TEXT_PRIMARY,
        );
    }

    let _ = crate::ui_accessibility::focus_visible(response);
    next_secs.map(|s| Duration::from_secs_f64(s.clamp(0.0, end.max(0.0))))
}

/// Slim `2 px` track + `9 px` circle thumb industrial hairline slider (used for Volume, EQ,
/// Audio/Subtitle Sync, Video Adjustments, Subtitle Scale/Position, and Fine Speed).
#[allow(clippy::too_many_arguments)]
pub(crate) fn hairline_slider(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    access_label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    default_value: Option<f64>,
    width: f32,
    arrow_step: f64,
    bipolar_zero: bool,
    enabled: bool,
) -> (egui::Response, bool) {
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1e-9);
    let _ = id_salt;

    let (rect, response) = ui.allocate_exact_size(
        vec2(width.max(36.0), 20.0),
        if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    super::controls::mark_slider_owns_arrows(&response);

    let mut changed = false;

    let ak_value = ui.ctx().input(|i| {
        i.events.iter().find_map(|ev| match ev {
            egui::Event::AccessKitActionRequest(req)
                if req.target_node == egui::accesskit::NodeId(response.id.value())
                    && req.action == egui::accesskit::Action::SetValue =>
            {
                match req.data {
                    Some(egui::accesskit::ActionData::NumericValue(v)) => Some(v),
                    _ => None,
                }
            }
            _ => None,
        })
    });
    if enabled
        && let Some(v) = ak_value
        && v.is_finite()
    {
        let clamped = v.clamp(min, max);
        if (clamped - *value).abs() > 1e-6 {
            *value = clamped;
            changed = true;
        }
    }

    if enabled
        && response.double_clicked()
        && let Some(def) = default_value
    {
        let clamped = def.clamp(min, max);
        if (clamped - *value).abs() > 1e-6 {
            *value = clamped;
            changed = true;
        }
    } else if enabled
        && (response.clicked() || response.dragged())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let pad = 4.5;
        let usable = (rect.width() - pad * 2.0).max(1.0);
        let t = f64::from(((pointer.x - (rect.left() + pad)) / usable).clamp(0.0, 1.0));
        let raw = min + t * span;
        let snapped = if arrow_step >= 1.0 {
            (raw / arrow_step).round() * arrow_step
        } else {
            raw
        }
        .clamp(min, max);
        if (snapped - *value).abs() > 1e-6 {
            *value = snapped;
            changed = true;
        }
    }

    if enabled && response.has_focus() {
        let step_dir = ui.ctx().input_mut(|inp| {
            let left = inp.consume_key(Modifiers::NONE, Key::ArrowLeft);
            let right = inp.consume_key(Modifiers::NONE, Key::ArrowRight);
            i32::from(right) - i32::from(left)
        });
        if step_dir != 0 {
            let next = (*value + f64::from(step_dir) * arrow_step).clamp(min, max);
            if (next - *value).abs() > 1e-6 {
                *value = next;
                changed = true;
            }
        }
    }

    response.widget_info(|| egui::WidgetInfo::slider(enabled, *value, access_label));
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Slider);
        node.set_label(access_label);
        node.set_numeric_value(*value);
        node.set_min_numeric_value(min);
        node.set_max_numeric_value(max);
        if enabled {
            node.add_action(egui::accesskit::Action::SetValue);
        } else {
            node.set_disabled();
        }
    });

    let pad = 4.5;
    let active_hover =
        enabled && (response.hovered() || response.dragged() || response.has_focus());
    let track_h = if active_hover { 3.0 } else { 2.0 };
    let rail = Rect::from_min_max(
        pos2(rect.left() + pad, rect.center().y - track_h * 0.5),
        pos2(
            (rect.right() - pad).max(rect.left() + pad + 2.0),
            rect.center().y + track_h * 0.5,
        ),
    );
    let painter = ui.painter();
    painter.rect_filled(rail, track_h * 0.5, BORDER_HOVER);

    let frac = ((*value - min) / span).clamp(0.0, 1.0) as f32;
    let thumb_x = rail.left() + frac * rail.width();

    if bipolar_zero && min < 0.0 && max > 0.0 {
        let zero_frac = ((0.0 - min) / span).clamp(0.0, 1.0) as f32;
        let zero_x = rail.left() + zero_frac * rail.width();
        painter.line_segment(
            [
                pos2(zero_x, rect.center().y - 4.0),
                pos2(zero_x, rect.center().y + 4.0),
            ],
            Stroke::new(1.0, TEXT_MUTED),
        );
        let (lo, hi) = if thumb_x < zero_x {
            (thumb_x, zero_x)
        } else {
            (zero_x, thumb_x)
        };
        if (hi - lo) > 0.5 {
            painter.rect_filled(
                Rect::from_min_max(pos2(lo, rail.top()), pos2(hi, rail.bottom())),
                track_h * 0.5,
                if enabled { ACCENT } else { TEXT_MUTED },
            );
        }
    } else if frac > 0.001 {
        painter.rect_filled(
            Rect::from_min_max(
                rail.min,
                pos2(thumb_x.max(rail.left() + 1.0), rail.bottom()),
            ),
            track_h * 0.5,
            if enabled { ACCENT } else { TEXT_MUTED },
        );
    }

    let thumb_r = 4.5;
    let thumb_center = pos2(thumb_x, rail.center().y);
    let thumb_fill = if !enabled {
        TEXT_MUTED
    } else if response.dragged() {
        ACCENT_HOVER
    } else {
        TEXT_PRIMARY
    };
    painter.circle_filled(thumb_center, thumb_r, thumb_fill);
    painter.circle_stroke(thumb_center, thumb_r, Stroke::new(1.0, CANVAS));
    if response.has_focus() && !response.hovered() {
        painter.circle_stroke(
            thumb_center,
            thumb_r + 2.0,
            Stroke::new(1.0, ACCENT_HAIRLINE),
        );
    }

    let response = crate::ui_accessibility::focus_visible(response);
    (response, changed)
}

/// Compact vertical studio EQ band fader (`-12..=+12 dB`), double-click resets to `0 dB`.
fn vertical_eq_band_fader(
    ui: &mut Ui,
    band_idx: usize,
    short_label: &str,
    gain_db: &mut i8,
) -> bool {
    let mut changed = false;
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let readout = if *gain_db > 0 {
            format!("+{gain_db}")
        } else {
            gain_db.to_string()
        };
        ui.label(
            RichText::new(readout)
                .size(9.5)
                .monospace()
                .color(if *gain_db != 0 { ACCENT } else { TEXT_MUTED }),
        );

        let (rect, response) = ui.allocate_exact_size(vec2(26.0, 88.0), Sense::click_and_drag());
        if response.double_clicked() && *gain_db != 0 {
            *gain_db = 0;
            changed = true;
        } else if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let pad = 6.0;
            let usable = (rect.height() - pad * 2.0).max(1.0);
            let t = 1.0 - ((pos.y - (rect.top() + pad)) / usable).clamp(0.0, 1.0);
            let db = (f32::from(EQ_MIN_GAIN_DB) + t * f32::from(EQ_MAX_GAIN_DB - EQ_MIN_GAIN_DB))
                .round() as i8;
            let clamped = db.clamp(EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB);
            if clamped != *gain_db {
                *gain_db = clamped;
                changed = true;
            }
        }

        let access_name = format!("Equalizer {} Hz", focusview_media::EQ_BANDS_HZ[band_idx]);
        response.widget_info(|| egui::WidgetInfo::slider(true, f64::from(*gain_db), &access_name));
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_role(egui::accesskit::Role::Slider);
            node.set_label(access_name);
            node.set_numeric_value(f64::from(*gain_db));
            node.set_min_numeric_value(f64::from(EQ_MIN_GAIN_DB));
            node.set_max_numeric_value(f64::from(EQ_MAX_GAIN_DB));
        });

        let pad = 6.0;
        let top_y = rect.top() + pad;
        let bot_y = rect.bottom() - pad;
        let mid_y = (top_y + bot_y) * 0.5;
        let cx = rect.center().x;
        let painter = ui.painter();

        painter.line_segment(
            [pos2(cx - 4.0, mid_y), pos2(cx + 4.0, mid_y)],
            Stroke::new(1.0, BORDER_HOVER),
        );
        painter.line_segment(
            [pos2(cx, top_y), pos2(cx, bot_y)],
            Stroke::new(2.0, BORDER_HOVER),
        );

        let norm = (f32::from(*gain_db - EQ_MIN_GAIN_DB)
            / f32::from(EQ_MAX_GAIN_DB - EQ_MIN_GAIN_DB))
        .clamp(0.0, 1.0);
        let thumb_y = bot_y - norm * (bot_y - top_y);
        if (thumb_y - mid_y).abs() > 0.5 {
            painter.line_segment(
                [pos2(cx, mid_y), pos2(cx, thumb_y)],
                Stroke::new(2.5, ACCENT),
            );
        }
        let thumb_c = pos2(cx, thumb_y);
        painter.circle_filled(
            thumb_c,
            4.0,
            if response.dragged() {
                ACCENT_HOVER
            } else {
                TEXT_PRIMARY
            },
        );
        painter.circle_stroke(thumb_c, 4.0, Stroke::new(1.0, CANVAS));

        ui.label(RichText::new(short_label).size(9.5).color(TEXT_SECONDARY));
    });
    changed
}

/// Minimalist borderless media icon button with optional `#F5551A` active status dot.
#[allow(clippy::too_many_arguments)]
pub(crate) fn media_icon_button(
    ui: &mut Ui,
    enabled: bool,
    icon: Icon,
    label: &str,
    shortcut: &str,
    highlighted: bool,
    indicator_dot: bool,
    button_size: f32,
    icon_size: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(button_size, button_size),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if response.is_pointer_button_down_on() {
        SURFACE_ACTIVE
    } else if highlighted {
        ACCENT_SURFACE
    } else if response.hovered() {
        SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if highlighted || (response.has_focus() && !response.hovered()) {
        Stroke::new(1.0, ACCENT_HAIRLINE)
    } else {
        Stroke::NONE
    };
    ui.painter()
        .rect(rect, 4.0, fill, stroke, egui::StrokeKind::Inside);

    let fg = if !enabled {
        TEXT_MUTED
    } else if response.is_pointer_button_down_on() {
        ACCENT
    } else if highlighted {
        if response.hovered() {
            ACCENT_HOVER
        } else {
            ACCENT
        }
    } else if response.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    icons::paint(ui.painter(), rect, icon_size, icon, fg);

    if indicator_dot && enabled {
        ui.painter()
            .circle_filled(pos2(rect.right() - 5.5, rect.top() + 5.5), 2.3, ACCENT);
    }

    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Button);
        node.set_label(label);
        if !shortcut.is_empty() {
            node.set_keyboard_shortcut(shortcut);
        }
        node.set_toggled(highlighted.into());
        if !enabled {
            node.set_disabled();
        }
    });
    let hover = if shortcut.is_empty() {
        label.to_owned()
    } else {
        format!("{label} ({shortcut})")
    };
    crate::ui_accessibility::focus_visible(response).on_hover_text(hover)
}

#[derive(Clone, Debug)]
enum OverlayAction {
    TogglePause,
    StopAndRestart,
    Seek(Duration),
    SeekRelative(f64),
    FrameStep(bool),
    SetRate(f64),
    StepRate(f64),
    SetLoopFile(bool),
    SetAbLoopA,
    SetAbLoopB,
    ClearAbLoop,
    SelectChapter(usize),
    AddBookmark,
    ClearBookmarks,
    OpenPopover(MediaPopoverKind),
    SelectAudioTrack(i64),
    SetAudioDevice(String),
    SetAudioChannelMode(AudioChannelMode),
    ToggleMute,
    SetVolumePercent(f64),
    SetNormalizeLoudness(bool),
    SetEqualizer(EqualizerConfig),
    SetAudioDelayMs(i32),
    SetVideoTrack(Option<i64>),
    ToggleFill,
    SetAspectOverride(AspectRatioOverride),
    SetVideoCrop(VideoCropPreset),
    RotateVideo(i32),
    ToggleFlipH,
    ToggleFlipV,
    ResetTransform,
    StepVideoZoom(f64),
    ResetVideoZoom,
    SetDeinterlace(DeinterlaceMode),
    SetHwdec(bool),
    SetVideoAdjustments(VideoAdjustments),
    ResetVideoAdjustments,
    ToggleAlwaysOnTop,
    ToggleFullscreen,
    TogglePip,
    TakeSnapshot,
    SelectSubtitle(SubtitleChoice),
    LoadExternalSubtitle,
    SetSubScale(f64),
    SetSubPos(i32),
    SetSubDelayMs(i32),
    ToggleInfo,
    ToggleExplorer,
    ToggleFilmstrip,
    StepFile(isize),
    FileCmd(FileCommand),
    OpenSettings,
}

impl Viewer {
    pub(crate) fn show_media_osd(&mut self, message: impl Into<String>, ctx: &egui::Context) {
        self.media_overlays.osd.show(message, Instant::now());
        ctx.request_repaint();
    }

    pub(crate) fn client_point_to_screen(&self, ctx: &egui::Context, client_pt: Pos2) -> Pos2 {
        let ppp = ctx.pixels_per_point().max(0.25);
        #[cfg(windows)]
        if let Some(hwnd) = self.main_hwnd {
            use windows::Win32::{
                Foundation::{HWND, POINT},
                Graphics::Gdi::ClientToScreen,
            };
            let mut pt = POINT {
                x: (client_pt.x * ppp).round() as i32,
                y: (client_pt.y * ppp).round() as i32,
            };
            // SAFETY: Read-only Win32 coordinate transform on our main HWND.
            if unsafe { ClientToScreen(HWND(hwnd as *mut _), &mut pt) }.as_bool() {
                return pos2(pt.x as f32 / ppp, pt.y as f32 / ppp);
            }
        }
        let origin = ctx
            .input_for(egui::ViewportId::ROOT, |i| {
                i.viewport().inner_rect.or(i.viewport().outer_rect)
            })
            .map_or(Pos2::ZERO, |r| r.min);
        origin + client_pt.to_vec2()
    }

    /// Returns `(work_area, full_monitor_rect)` in logical points for the monitor containing `screen_pt`.
    pub(crate) fn monitor_rects_for_screen_point(
        &self,
        ctx: &egui::Context,
        screen_pt: Pos2,
    ) -> (Rect, Rect) {
        let ppp = ctx.pixels_per_point().max(0.25);
        #[cfg(windows)]
        {
            use windows::Win32::{
                Foundation::{HWND, POINT},
                Graphics::Gdi::{
                    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
                    MONITORINFO, MonitorFromPoint, MonitorFromWindow,
                },
            };
            let pt = POINT {
                x: (screen_pt.x * ppp).round() as i32,
                y: (screen_pt.y * ppp).round() as i32,
            };
            let hmon = unsafe {
                let by_pt = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                if !by_pt.0.is_null() {
                    by_pt
                } else if let Some(hwnd) = self.main_hwnd {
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
                if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
                    let w = info.rcWork;
                    let m = info.rcMonitor;
                    if w.right > w.left && w.bottom > w.top && m.right > m.left && m.bottom > m.top
                    {
                        let work = Rect::from_min_max(
                            pos2(w.left as f32 / ppp, w.top as f32 / ppp),
                            pos2(w.right as f32 / ppp, w.bottom as f32 / ppp),
                        );
                        let mon = Rect::from_min_max(
                            pos2(m.left as f32 / ppp, m.top as f32 / ppp),
                            pos2(m.right as f32 / ppp, m.bottom as f32 / ppp),
                        );
                        return (work, mon);
                    }
                }
            }
        }
        let fallback = ctx
            .input_for(egui::ViewportId::ROOT, |i| {
                i.viewport()
                    .outer_rect
                    .or(i.viewport().inner_rect)
                    .or_else(|| {
                        i.viewport()
                            .monitor_size
                            .map(|sz| Rect::from_min_size(Pos2::ZERO, sz))
                    })
            })
            .unwrap_or_else(|| ctx.content_rect());
        (fallback, fallback)
    }

    pub(crate) fn open_media_context_menu(
        &mut self,
        ctx: &egui::Context,
        pane: Pane,
        target_path: PathBuf,
        client_pos: Pos2,
    ) {
        self.nav.activate(pane);
        self.media_overlays.close_popover();
        self.media_overlays
            .fullscreen_hud
            .record_activity(Instant::now());
        let screen_anchor = self.client_point_to_screen(ctx, client_pos);
        self.media_overlays.context_menu = ContextMenuState {
            open: true,
            pane,
            target_path,
            screen_anchor,
            submenu: None,
            frames_open: 0,
            had_focus: false,
        };
        ctx.request_repaint();
    }

    pub(crate) fn add_current_media_bookmark(&mut self, ctx: &egui::Context) {
        let pane = self.nav.active.index();
        let Some((path, pos)) = self.videos[pane].as_ref().and_then(|v| {
            let status = v.last_status.as_ref()?;
            status.opened.then_some((v.path.clone(), status.position))
        }) else {
            return;
        };
        let secs = pos.as_secs();
        let stamp = super::controls::transport_time(secs);
        let label = format!("Bookmark at {stamp}");
        if self
            .preferences
            .add_media_bookmark(
                &path,
                MediaBookmark {
                    position_ms: pos.as_millis().min(u128::from(u64::MAX)) as u64,
                    label,
                },
            )
            .is_ok()
        {
            let snapshot = self.settings_snapshot();
            if let Some(settings) = &mut self.settings {
                let _ = settings.queue(snapshot);
            }
            self.show_media_osd(format!("Bookmark added ({stamp})"), ctx);
        }
    }

    pub(crate) fn cycle_ab_loop(&mut self, ctx: &egui::Context) {
        let pane = self.nav.active.index();
        let Some(video) = self.videos[pane].as_ref() else {
            return;
        };
        let (Some(engine), Some(status)) = (&video.engine, &video.last_status) else {
            return;
        };
        if !status.opened {
            return;
        }
        let msg = match (status.ab_loop_a, status.ab_loop_b) {
            (None, _) => {
                engine.set_ab_loop_a();
                format!(
                    "Loop A set ({})",
                    super::controls::transport_time(status.position.as_secs())
                )
            }
            (Some(a), None) => {
                engine.set_ab_loop_b();
                format!(
                    "A → B Loop ({} → {})",
                    super::controls::transport_time(a.as_secs()),
                    super::controls::transport_time(status.position.as_secs())
                )
            }
            (Some(_), Some(_)) => {
                engine.clear_ab_loop();
                "A → B Loop cleared".to_owned()
            }
        };
        self.show_media_osd(msg, ctx);
    }

    pub(crate) fn step_media_file(&mut self, step: isize) {
        if self.audio_queue.is_some()
            && self.videos[self.nav.active.index()]
                .as_ref()
                .is_some_and(|v| v.audio)
        {
            let act = if step < 0 {
                super::super::audio_queue::Action::Previous
            } else {
                super::super::audio_queue::Action::Next
            };
            if self.step_audio_queue(act) {
                return;
            }
        }
        self.move_active(step);
    }

    fn dispatch_overlay_action(&mut self, ctx: &egui::Context, pane: Pane, action: OverlayAction) {
        let p = pane.index();
        match action {
            OverlayAction::TogglePause => {
                if let Some(v) = &self.videos[p]
                    && let Some(engine) = &v.engine
                {
                    let was_playing = v.last_status.as_ref().is_some_and(|s| s.playing);
                    engine.toggle_pause();
                    self.show_media_osd(if was_playing { "Paused" } else { "Playing" }, ctx);
                }
            }
            OverlayAction::StopAndRestart => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.stop_and_restart();
                    self.show_media_osd("Stopped · Rewound to 00:00", ctx);
                }
            }
            OverlayAction::Seek(target) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.seek(target);
                }
            }
            OverlayAction::SeekRelative(delta) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.seek_relative(delta);
                    let sign = if delta >= 0.0 { "+" } else { "−" };
                    self.show_media_osd(format!("Seek {sign}{:.0}s", delta.abs()), ctx);
                }
            }
            OverlayAction::FrameStep(forward) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.frame_step(forward);
                    self.show_media_osd(
                        if forward {
                            "Next frame"
                        } else {
                            "Previous frame"
                        },
                        ctx,
                    );
                }
            }
            OverlayAction::SetRate(rate) => {
                let r = clamp_rate(rate);
                self.media_rate = r;
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_rate(r);
                }
                self.show_media_osd(format!("Speed {}", format_rate_badge(r)), ctx);
            }
            OverlayAction::StepRate(delta) => {
                let cur = self.videos[p]
                    .as_ref()
                    .and_then(|v| v.last_status.as_ref())
                    .map_or(self.media_rate, |s| s.rate);
                let next = clamp_rate(((cur + delta) * 100.0).round() / 100.0);
                self.media_rate = next;
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_rate(next);
                }
                self.show_media_osd(format!("Speed {}", format_rate_badge(next)), ctx);
            }
            OverlayAction::SetLoopFile(loop_file) => {
                self.media_loop_file = loop_file;
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_loop_file(loop_file);
                }
                self.show_media_osd(
                    if loop_file {
                        "Loop file: On"
                    } else {
                        "Loop file: Off"
                    },
                    ctx,
                );
            }
            OverlayAction::SetAbLoopA => {
                if let Some(v) = &self.videos[p]
                    && let (Some(engine), Some(status)) = (&v.engine, &v.last_status)
                {
                    engine.set_ab_loop_a();
                    self.show_media_osd(
                        format!(
                            "Loop A set ({})",
                            super::controls::transport_time(status.position.as_secs())
                        ),
                        ctx,
                    );
                }
            }
            OverlayAction::SetAbLoopB => {
                if let Some(v) = &self.videos[p]
                    && let (Some(engine), Some(status)) = (&v.engine, &v.last_status)
                {
                    engine.set_ab_loop_b();
                    self.show_media_osd(
                        format!(
                            "Loop B set ({})",
                            super::controls::transport_time(status.position.as_secs())
                        ),
                        ctx,
                    );
                }
            }
            OverlayAction::ClearAbLoop => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.clear_ab_loop();
                    self.show_media_osd("A → B Loop cleared", ctx);
                }
            }
            OverlayAction::SelectChapter(idx) => {
                if let Some(v) = &self.videos[p]
                    && let Some(engine) = &v.engine
                {
                    engine.select_chapter(idx);
                    if let Some(ch) = v
                        .last_status
                        .as_ref()
                        .and_then(|s| s.chapters.get(idx))
                        .map(|c| c.title.clone())
                    {
                        self.show_media_osd(format!("Chapter: {ch}"), ctx);
                    }
                }
            }
            OverlayAction::AddBookmark => {
                self.add_current_media_bookmark(ctx);
            }
            OverlayAction::ClearBookmarks => {
                if let Some(path) = self.videos[p].as_ref().map(|v| v.path.clone())
                    && self.preferences.clear_media_bookmarks(&path)
                {
                    let snapshot = self.settings_snapshot();
                    if let Some(settings) = &mut self.settings {
                        let _ = settings.queue(snapshot);
                    }
                    self.show_media_osd("Bookmarks cleared", ctx);
                }
            }
            OverlayAction::OpenPopover(kind) => {
                if matches!(kind, MediaPopoverKind::JumpToTime)
                    && let Some(pos) = self.videos[p]
                        .as_ref()
                        .and_then(|v| v.last_status.as_ref())
                        .map(|s| s.position)
                {
                    self.media_overlays.popover.jump_input =
                        super::controls::transport_time(pos.as_secs());
                }
                self.media_overlays.toggle_popover(kind, None);
            }
            OverlayAction::SelectAudioTrack(id) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.select_audio_track(id);
                    self.show_media_osd(format!("Audio track #{id}"), ctx);
                }
            }
            OverlayAction::SetAudioDevice(dev) => {
                if let Some(v) = &self.videos[p]
                    && let Some(engine) = &v.engine
                {
                    let desc = v
                        .last_status
                        .as_ref()
                        .and_then(|s| s.audio_devices.iter().find(|d| d.name == dev))
                        .map(|d| d.description.clone())
                        .unwrap_or_else(|| dev.clone());
                    engine.set_audio_device(dev);
                    self.show_media_osd(format!("Audio output: {desc}"), ctx);
                }
            }
            OverlayAction::SetAudioChannelMode(mode) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_audio_channel_mode(mode);
                    self.show_media_osd(format!("Stereo mode: {}", mode.label()), ctx);
                }
            }
            OverlayAction::ToggleMute => {
                if let Some(v) = &self.videos[p]
                    && let Some(engine) = &v.engine
                {
                    let next_mute = !v.last_status.as_ref().map_or(self.media_muted, |s| s.muted);
                    self.media_muted = next_mute;
                    engine.set_muted(next_mute);
                    let vol = v
                        .last_status
                        .as_ref()
                        .map_or(self.media_volume_percent, |s| s.volume_percent);
                    self.show_media_osd(
                        if next_mute {
                            "Muted".to_owned()
                        } else {
                            format!("Volume {:.0}%", vol)
                        },
                        ctx,
                    );
                }
            }
            OverlayAction::SetVolumePercent(vol) => {
                let v_clamped = vol.clamp(0.0, MAX_VOLUME_PERCENT);
                self.media_volume_percent = v_clamped;
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_volume_percent(v_clamped);
                }
            }
            OverlayAction::SetNormalizeLoudness(norm) => {
                self.media_normalize_loudness = norm;
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_normalize_loudness(norm);
                }
                self.show_media_osd(
                    if norm {
                        "Night mode: On"
                    } else {
                        "Night mode: Off"
                    },
                    ctx,
                );
            }
            OverlayAction::SetEqualizer(eq) => {
                self.media_equalizer = eq;
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_equalizer(eq);
                }
            }
            OverlayAction::SetAudioDelayMs(ms) => {
                let clamped = clamp_audio_delay_ms(ms);
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_audio_delay_ms(clamped);
                }
                let sign = if clamped > 0 {
                    "+"
                } else if clamped < 0 {
                    "−"
                } else {
                    ""
                };
                self.show_media_osd(format!("Audio sync {sign}{} ms", clamped.abs()), ctx);
            }
            OverlayAction::SetVideoTrack(id) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_video_track(id);
                }
            }
            OverlayAction::ToggleFill => {
                self.video_fill[p] = !self.video_fill[p];
                let fill = self.video_fill[p];
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_panscan_fill(fill);
                }
                self.show_media_osd(
                    if fill {
                        "Video fill: Crop"
                    } else {
                        "Video fit: Window"
                    },
                    ctx,
                );
            }
            OverlayAction::SetAspectOverride(ar) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_aspect_override(ar);
                }
                self.show_media_osd(format!("Aspect ratio: {}", ar.label()), ctx);
            }
            OverlayAction::SetVideoCrop(crop) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_video_crop(crop);
                }
                self.show_media_osd(format!("Crop: {}", crop.label()), ctx);
            }
            OverlayAction::RotateVideo(delta_deg) => {
                if let Some(v) = &self.videos[p]
                    && let (Some(engine), Some(status)) = (&v.engine, &v.last_status)
                {
                    let cur = i32::from(status.video_rotate);
                    let next = normalize_video_rotate(((cur + delta_deg).rem_euclid(360)) as u16);
                    engine.set_video_rotate(next);
                    self.show_media_osd(format!("Rotate {next}°"), ctx);
                }
            }
            OverlayAction::ToggleFlipH => {
                if let Some(v) = &self.videos[p]
                    && let (Some(engine), Some(status)) = (&v.engine, &v.last_status)
                {
                    let next_h = !status.flip_h;
                    engine.set_video_flip(next_h, status.flip_v);
                    self.show_media_osd(
                        if next_h {
                            "Flip horizontal: On"
                        } else {
                            "Flip horizontal: Off"
                        },
                        ctx,
                    );
                }
            }
            OverlayAction::ToggleFlipV => {
                if let Some(v) = &self.videos[p]
                    && let (Some(engine), Some(status)) = (&v.engine, &v.last_status)
                {
                    let next_v = !status.flip_v;
                    engine.set_video_flip(status.flip_h, next_v);
                    self.show_media_osd(
                        if next_v {
                            "Flip vertical: On"
                        } else {
                            "Flip vertical: Off"
                        },
                        ctx,
                    );
                }
            }
            OverlayAction::ResetTransform => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_video_rotate(0);
                    engine.set_video_flip(false, false);
                    engine.set_video_zoom(0.0);
                    engine.set_aspect_override(AspectRatioOverride::Default);
                    engine.set_video_crop(VideoCropPreset::Default);
                    self.video_fill[p] = false;
                    engine.set_panscan_fill(false);
                    self.show_media_osd("Video transform reset", ctx);
                }
            }
            OverlayAction::StepVideoZoom(delta) => {
                if let Some(v) = &self.videos[p]
                    && let (Some(engine), Some(status)) = (&v.engine, &v.last_status)
                {
                    let next =
                        clamp_video_zoom(((status.video_zoom + delta) * 10.0).round() / 10.0);
                    engine.set_video_zoom(next);
                    self.show_media_osd(format!("Video zoom {:+.1}", next), ctx);
                }
            }
            OverlayAction::ResetVideoZoom => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_video_zoom(0.0);
                    self.show_media_osd("Video zoom reset", ctx);
                }
            }
            OverlayAction::SetDeinterlace(mode) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_deinterlace(mode);
                    self.show_media_osd(format!("Deinterlace: {}", mode.label()), ctx);
                }
            }
            OverlayAction::SetHwdec(enabled) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_hwdec(enabled);
                    self.show_media_osd(
                        if enabled {
                            "Hardware decode: Auto"
                        } else {
                            "Hardware decode: Off"
                        },
                        ctx,
                    );
                }
            }
            OverlayAction::SetVideoAdjustments(adj) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_video_adjustments(adj);
                }
            }
            OverlayAction::ResetVideoAdjustments => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.reset_video_adjustments();
                    self.show_media_osd("Video adjustments reset", ctx);
                }
            }
            OverlayAction::ToggleAlwaysOnTop => {
                self.always_on_top = !self.always_on_top;
                let level = if self.always_on_top {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                };
                ctx.send_viewport_cmd_to(
                    egui::ViewportId::ROOT,
                    egui::ViewportCommand::WindowLevel(level),
                );
                self.show_media_osd(
                    if self.always_on_top {
                        "Always on top: On"
                    } else {
                        "Always on top: Off"
                    },
                    ctx,
                );
            }
            OverlayAction::ToggleFullscreen => {
                self.toggle_fullscreen(ctx);
            }
            OverlayAction::TogglePip => {
                if let Some(video) = &mut self.videos[p]
                    && let Some(host) = &mut video.video_host
                {
                    if host.is_in_pip() {
                        host.exit_pip();
                        self.show_media_osd("Exited Picture-in-Picture", ctx);
                    } else {
                        let (vw, vh) = video
                            .last_status
                            .as_ref()
                            .map_or((1920, 1080), |s| (s.video_width, s.video_height));
                        if let Err(err) = host.enter_pip(vw, vh) {
                            self.global_message = err;
                        }
                    }
                    ctx.request_repaint();
                }
            }
            OverlayAction::TakeSnapshot => {
                if let Some(video) = &self.videos[p]
                    && !video.audio
                    && !self.media_tools.busy()
                {
                    self.media_tools.open_frame_export_picker(
                        pane,
                        video.generation,
                        video.path.clone(),
                        ctx,
                    );
                }
            }
            OverlayAction::SelectSubtitle(choice) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.select_subtitle(choice);
                    let msg = match choice {
                        SubtitleChoice::Off => "Subtitles: Off".to_owned(),
                        SubtitleChoice::Track(id) => format!("Subtitles: Track #{id}"),
                    };
                    self.show_media_osd(msg, ctx);
                }
            }
            OverlayAction::LoadExternalSubtitle => {
                if let Some(video) = &self.videos[p]
                    && !video.audio
                {
                    self.media_tools.open_subtitle_picker(
                        pane,
                        video.generation,
                        video.path.clone(),
                        ctx,
                    );
                }
            }
            OverlayAction::SetSubScale(scale) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_sub_scale(clamp_sub_scale(scale));
                }
            }
            OverlayAction::SetSubPos(pos) => {
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_sub_pos(clamp_sub_pos(pos));
                }
            }
            OverlayAction::SetSubDelayMs(ms) => {
                let clamped = clamp_sub_delay_ms(ms);
                if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                    engine.set_sub_delay_ms(clamped);
                }
                let sign = if clamped > 0 {
                    "+"
                } else if clamped < 0 {
                    "−"
                } else {
                    ""
                };
                self.show_media_osd(format!("Subtitle sync {sign}{} ms", clamped.abs()), ctx);
            }
            OverlayAction::ToggleInfo => {
                self.toggle_info();
            }
            OverlayAction::ToggleExplorer => {
                if self.component_access(focusview_components::catalog::EXPLORER) {
                    self.explorer = !self.explorer;
                }
            }
            OverlayAction::ToggleFilmstrip => {
                self.component_action(
                    "filmstrip.toggle",
                    focusview_components::actions::Source::UserInterface,
                );
            }
            OverlayAction::StepFile(step) => {
                self.step_media_file(step);
            }
            OverlayAction::FileCmd(cmd) => {
                let path = self.videos[p].as_ref().map(|v| v.path.clone());
                self.nav.activate(pane);
                self.file_command(cmd, path);
            }
            OverlayAction::OpenSettings => {
                self.open_settings_window(ctx, settings_window::Page::General);
            }
        }
    }

    pub(crate) fn show_media_overlays(&mut self, ctx: &egui::Context) {
        if self.close_intent.requested() || self.editor.is_some() || self.slideshow.active() {
            self.media_overlays.close_interactive();
            self.media_overlays.osd.clear();
            self.media_overlays
                .fullscreen_hud
                .cursor_guard
                .set_hidden(false);
            return;
        }

        let active_pane = self.nav.active;
        let has_active_media = self.videos[active_pane.index()].is_some();
        if !has_active_media {
            self.media_overlays.close_interactive();
            self.media_overlays.osd.clear();
            self.media_overlays
                .fullscreen_hud
                .cursor_guard
                .set_hidden(false);
            return;
        }

        self.maintain_fullscreen_hud(ctx);
        self.render_fullscreen_bar_viewport(ctx);
        self.render_media_popover_viewport(ctx);
        self.render_media_context_menu_viewport(ctx);
        self.render_media_osd_viewport(ctx);
    }

    fn maintain_fullscreen_hud(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let in_cinema = self.fullscreen_video_cinema();
        if !in_cinema {
            self.media_overlays.fullscreen_hud.pill_hovered = false;
            self.media_overlays
                .fullscreen_hud
                .cursor_guard
                .set_hidden(false);
            return;
        }

        let mut moved = ctx.input_for(egui::ViewportId::ROOT, |i| {
            let ptr = i.pointer.latest_pos();
            let changed = match (ptr, self.media_overlays.fullscreen_hud.last_root_pointer) {
                (Some(a), Some(b)) => a.distance_sq(b) > 2.25,
                (Some(_), None) => true,
                _ => false,
            };
            let button_or_wheel = i.pointer.any_pressed()
                || i.pointer.any_released()
                || i.smooth_scroll_delta.length_sq() > 0.25;
            (ptr, changed || button_or_wheel)
        });
        if let Some(p) = moved.0 {
            self.media_overlays.fullscreen_hud.last_root_pointer = Some(p);
        }

        #[cfg(windows)]
        {
            use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let cur = (pt.x, pt.y);
                if let Some(prev) = self.media_overlays.fullscreen_hud.last_os_cursor {
                    let dx = (cur.0 - prev.0).abs();
                    let dy = (cur.1 - prev.1).abs();
                    if dx >= 2 || dy >= 2 {
                        moved.1 = true;
                        self.media_overlays.fullscreen_hud.last_os_cursor = Some(cur);
                    }
                } else {
                    self.media_overlays.fullscreen_hud.last_os_cursor = Some(cur);
                }
            }
        }

        if moved.1 {
            self.media_overlays.fullscreen_hud.record_activity(now);
        }

        let paused_or_eof = self.videos[self.nav.active.index()]
            .as_ref()
            .and_then(|v| v.last_status.as_ref())
            .is_none_or(|s| !s.opened || s.paused || s.eof_reached);
        let overlay_open =
            self.media_overlays.any_interactive_open() || self.settings_window.visible;
        let visible =
            self.media_overlays
                .fullscreen_hud
                .is_visible(now, paused_or_eof, overlay_open);

        if let Some(rem) = self.media_overlays.fullscreen_hud.remaining_until_hide(
            now,
            paused_or_eof,
            overlay_open,
        ) {
            ctx.request_repaint_after(rem + Duration::from_millis(25));
        }

        if visible {
            self.media_overlays
                .fullscreen_hud
                .cursor_guard
                .set_hidden(false);
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::None);
            let root_focused = ctx.input_for(egui::ViewportId::ROOT, |i| {
                i.viewport().focused != Some(false)
            });
            self.media_overlays
                .fullscreen_hud
                .cursor_guard
                .set_hidden(root_focused);
        }
    }

    fn render_fullscreen_bar_viewport(&mut self, ctx: &egui::Context) {
        if !self.fullscreen_video_cinema() {
            self.media_overlays.fullscreen_hud.pill_hovered = false;
            return;
        }
        let now = Instant::now();
        let active_pane = self.nav.active;
        let p = active_pane.index();
        let Some(status) = self.videos[p].as_ref().and_then(|v| v.last_status.clone()) else {
            return;
        };
        let in_pip = self.videos[p].as_ref().is_some_and(VideoSession::in_pip);
        let media_path = self.videos[p]
            .as_ref()
            .map(|v| v.path.clone())
            .unwrap_or_default();

        let paused_or_eof = !status.opened || status.paused || status.eof_reached;
        let overlay_open =
            self.media_overlays.any_interactive_open() || self.settings_window.visible;
        if !self
            .media_overlays
            .fullscreen_hud
            .is_visible(now, paused_or_eof, overlay_open)
        {
            self.media_overlays.fullscreen_hud.pill_hovered = false;
            return;
        }

        let stage = self.last_stage.unwrap_or_else(|| ctx.content_rect());
        let stage_center_screen = self.client_point_to_screen(ctx, stage.center());
        let (_, mon_rect) = self.monitor_rects_for_screen_point(ctx, stage_center_screen);

        let pill_w = (mon_rect.width() - 40.0).clamp(380.0, 668.0);
        let pill_h = 76.0;
        let pill_pos = pos2(
            mon_rect.center().x - pill_w * 0.5,
            (mon_rect.bottom() - 28.0 - pill_h).max(mon_rect.top() + 8.0),
        );

        let builder = egui::ViewportBuilder::default()
            .with_title("FocusView Fullscreen Controller")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(false)
            .with_position(pill_pos)
            .with_inner_size(vec2(pill_w, pill_h));

        let bookmarks = self.preferences.bookmarks_for(&media_path).to_vec();
        let show_remaining = self.media_show_remaining;
        let active_pop = self.media_overlays.popover.kind;

        let mut actions: Vec<OverlayAction> = Vec::new();
        let mut toggle_remaining = false;
        let mut pill_hovered = false;

        ctx.show_viewport_immediate(fullscreen_bar_viewport_id(), builder, |ui, _| {
            pill_hovered = ui.ctx().input(|i| i.pointer.has_pointer());
            let full = ui.max_rect();
            ui.painter().rect(
                full,
                0.0,
                MENU_SURFACE,
                Stroke::new(1.0, MENU_BORDER),
                egui::StrokeKind::Inside,
            );

            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 6))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
                    // Top row: Scrubber + timestamps
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            RichText::new(super::controls::transport_time(
                                status.position.as_secs(),
                            ))
                            .size(10.5)
                            .monospace()
                            .color(TEXT_PRIMARY),
                        );

                        let end = status.duration.unwrap_or_default().as_secs();
                        let right_text = if status.duration.is_some() && end > 0 {
                            if show_remaining {
                                let rem = end.saturating_sub(status.position.as_secs());
                                format!("−{}", super::controls::transport_time(rem))
                            } else {
                                super::controls::transport_time(end)
                            }
                        } else {
                            "--:--".to_owned()
                        };

                        let right_reserve = if end >= 3600 { 68.0 } else { 56.0 };
                        let scrub_w = (ui.available_width() - right_reserve).max(64.0);
                        if let Some(seek_to) = hairline_scrubber(
                            ui,
                            "fs-scrubber",
                            "Seek",
                            &status,
                            &bookmarks,
                            scrub_w,
                        ) {
                            actions.push(OverlayAction::Seek(seek_to));
                        }

                        let time_btn = ui.add(
                            egui::Button::new(
                                RichText::new(right_text)
                                    .size(10.5)
                                    .monospace()
                                    .color(TEXT_SECONDARY),
                            )
                            .frame(false),
                        );
                        if time_btn
                            .on_hover_text("Click to toggle remaining / total time")
                            .clicked()
                        {
                            toggle_remaining = true;
                        }
                    });

                    // Bottom row: Left playback + volume | Right speed, CC, Effects, PiP, Exit Fullscreen
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let can_nav = self.nav.files.len() > 1;
                        if media_icon_button(
                            ui,
                            can_nav,
                            Icon::StepBack,
                            "Previous file",
                            "PageUp",
                            false,
                            false,
                            28.0,
                            13.0,
                        )
                        .clicked()
                        {
                            actions.push(OverlayAction::StepFile(-1));
                        }
                        if media_icon_button(
                            ui,
                            status.opened,
                            if status.playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            },
                            if status.playing {
                                "Pause video"
                            } else {
                                "Play video"
                            },
                            "Space",
                            false,
                            false,
                            30.0,
                            15.0,
                        )
                        .clicked()
                        {
                            actions.push(OverlayAction::TogglePause);
                        }
                        if media_icon_button(
                            ui,
                            can_nav,
                            Icon::StepForward,
                            "Next file",
                            "PageDown",
                            false,
                            false,
                            28.0,
                            13.0,
                        )
                        .clicked()
                        {
                            actions.push(OverlayAction::StepFile(1));
                        }

                        crate::ui_chrome::separator(ui);

                        let muted = status.muted || status.compare_muted;
                        if media_icon_button(
                            ui,
                            status.opened,
                            if muted { Icon::Mute } else { Icon::Volume },
                            if muted { "Unmute" } else { "Mute" },
                            "M",
                            muted,
                            false,
                            28.0,
                            13.5,
                        )
                        .clicked()
                        {
                            actions.push(OverlayAction::ToggleMute);
                        }

                        let mut vol = status.volume_percent.round().clamp(0.0, MAX_VOLUME_PERCENT);
                        let (_, vol_changed) = hairline_slider(
                            ui,
                            "fs-vol",
                            "Video volume",
                            &mut vol,
                            0.0..=MAX_VOLUME_PERCENT,
                            Some(100.0),
                            80.0,
                            5.0,
                            false,
                            status.opened,
                        );
                        if vol_changed {
                            actions.push(OverlayAction::SetVolumePercent(vol));
                        }
                        ui.label(
                            RichText::new(format!("{vol:.0}%"))
                                .size(10.5)
                                .monospace()
                                .color(if vol > 100.5 { ACCENT } else { TEXT_SECONDARY }),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if media_icon_button(
                                ui,
                                true,
                                Icon::ExitFullscreen,
                                "Exit full screen",
                                "F / Esc",
                                false,
                                false,
                                28.0,
                                13.5,
                            )
                            .clicked()
                            {
                                actions.push(OverlayAction::ToggleFullscreen);
                            }
                            if media_icon_button(
                                ui,
                                status.opened,
                                Icon::Pip,
                                "Picture-in-Picture",
                                "",
                                in_pip,
                                false,
                                28.0,
                                13.5,
                            )
                            .clicked()
                            {
                                actions.push(OverlayAction::TogglePip);
                            }
                            let fx_active = !status.equalizer.is_flat()
                                || status.normalize_loudness
                                || !status.video_adjustments.is_default()
                                || status.audio_delay_ms != 0;
                            let fx_open =
                                matches!(active_pop, Some(MediaPopoverKind::EffectsAndSync { .. }));
                            if media_icon_button(
                                ui,
                                status.opened,
                                Icon::Sliders,
                                "Audio & video effects",
                                "",
                                fx_open,
                                fx_active,
                                28.0,
                                13.5,
                            )
                            .clicked()
                            {
                                actions.push(OverlayAction::OpenPopover(
                                    MediaPopoverKind::EffectsAndSync {
                                        tab: EffectsTab::Audio,
                                    },
                                ));
                            }
                            let cc_active = status.selected_subtitle != SubtitleChoice::Off
                                || status.sub_delay_ms != 0;
                            let cc_open = matches!(active_pop, Some(MediaPopoverKind::Subtitles));
                            if media_icon_button(
                                ui,
                                status.opened,
                                Icon::Subtitles,
                                "Subtitles",
                                "",
                                cc_open,
                                cc_active,
                                28.0,
                                14.0,
                            )
                            .clicked()
                            {
                                actions
                                    .push(OverlayAction::OpenPopover(MediaPopoverKind::Subtitles));
                            }

                            let rate_non_unit = (status.rate - 1.0).abs() > 0.01;
                            let speed_open =
                                matches!(active_pop, Some(MediaPopoverKind::SpeedAndPlayback));
                            let speed_badge = format_rate_badge(status.rate);
                            let speed_btn = ui.add_sized(
                                vec2(36.0, 26.0),
                                egui::Button::new(
                                    RichText::new(speed_badge).size(11.0).strong().color(
                                        if rate_non_unit || speed_open {
                                            ACCENT
                                        } else {
                                            TEXT_SECONDARY
                                        },
                                    ),
                                )
                                .fill(if speed_open {
                                    ACCENT_SURFACE
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(if speed_open {
                                    Stroke::new(1.0, ACCENT_HAIRLINE)
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(4),
                            );
                            if speed_btn.on_hover_text("Playback speed & loop").clicked() {
                                actions.push(OverlayAction::OpenPopover(
                                    MediaPopoverKind::SpeedAndPlayback,
                                ));
                            }
                        });
                    });
                });
        });

        self.media_overlays.fullscreen_hud.pill_hovered = pill_hovered;
        if pill_hovered {
            self.media_overlays.fullscreen_hud.record_activity(now);
        }
        if toggle_remaining {
            self.media_show_remaining = !self.media_show_remaining;
        }
        for act in actions {
            self.dispatch_overlay_action(ctx, active_pane, act);
        }
    }

    fn render_media_osd_viewport(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let Some((msg, remaining)) = self.media_overlays.osd.active(now) else {
            return;
        };
        let msg = msg.to_owned();
        ctx.request_repaint_after(remaining + Duration::from_millis(20));

        let stage = self.last_stage.unwrap_or_else(|| ctx.content_rect());
        let top_right_screen =
            self.client_point_to_screen(ctx, pos2(stage.right() - 16.0, stage.top() + 16.0));
        let (work_rect, mon_rect) = self.monitor_rects_for_screen_point(ctx, top_right_screen);
        let clamp_bounds = if self.fullscreen { mon_rect } else { work_rect };

        let text_w = (msg.chars().count() as f32 * 6.8 + 30.0).clamp(124.0, 320.0);
        let size = vec2(text_w, 32.0);
        let desired = pos2(top_right_screen.x - size.x, top_right_screen.y);
        let pos = clamp_overlay_to_work_area(desired, size, clamp_bounds);

        let builder = egui::ViewportBuilder::default()
            .with_title("FocusView Media OSD")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(false)
            .with_mouse_passthrough(true)
            .with_position(pos)
            .with_inner_size(size);

        ctx.show_viewport_immediate(osd_viewport_id(), builder, |ui, _| {
            let r = ui.max_rect();
            ui.painter().rect(
                r,
                0.0,
                MENU_SURFACE,
                Stroke::new(1.0, MENU_BORDER),
                egui::StrokeKind::Inside,
            );
            paint_selection_indicator(ui.painter(), r);
            ui.painter().text(
                pos2(r.left() + 13.0, r.center().y),
                Align2::LEFT_CENTER,
                &msg,
                FontId::proportional(11.5),
                TEXT_PRIMARY,
            );
        });
    }

    fn render_media_popover_viewport(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.media_overlays.popover.kind else {
            return;
        };
        let active_pane = self.nav.active;
        let p = active_pane.index();
        let Some((is_audio, media_path, status)) = self.videos[p].as_ref().and_then(|v| {
            let s = v.last_status.clone()?;
            Some((v.audio, v.path.clone(), s))
        }) else {
            self.media_overlays.close_popover();
            return;
        };

        let size = match kind {
            MediaPopoverKind::EffectsAndSync {
                tab: EffectsTab::Audio,
            } => vec2(356.0, 344.0),
            MediaPopoverKind::EffectsAndSync {
                tab: EffectsTab::Video,
            } => vec2(340.0, 332.0),
            MediaPopoverKind::Subtitles => vec2(320.0, 316.0),
            MediaPopoverKind::SpeedAndPlayback => vec2(
                328.0,
                if self.media_overlays.popover.rate_error.is_some() {
                    348.0
                } else {
                    330.0
                },
            ),
            MediaPopoverKind::JumpToTime => vec2(276.0, 134.0),
        };

        let stage = self.last_stage.unwrap_or_else(|| ctx.content_rect());
        let anchor_screen = if self.fullscreen_video_cinema() {
            let center = self.client_point_to_screen(ctx, stage.center());
            let (_, mon) = self.monitor_rects_for_screen_point(ctx, center);
            pos2(mon.center().x - size.x * 0.5, mon.bottom() - 108.0 - size.y)
        } else if let Some(btn_rect) = self.media_overlays.popover.anchor_client_rect {
            let btn_top_center =
                self.client_point_to_screen(ctx, pos2(btn_rect.center().x, btn_rect.top()));
            pos2(
                btn_top_center.x - size.x * 0.5,
                btn_top_center.y - size.y - 8.0,
            )
        } else {
            let center = self.client_point_to_screen(
                ctx,
                pos2(stage.center().x, (stage.bottom() - 16.0).max(stage.top())),
            );
            pos2(center.x - size.x * 0.5, center.y - size.y)
        };

        let (work_rect, mon_rect) = self.monitor_rects_for_screen_point(ctx, anchor_screen);
        let bounds = if self.fullscreen { mon_rect } else { work_rect };
        let pos = clamp_overlay_to_work_area(anchor_screen, size, bounds);

        // Close if user clicked in main root window outside the trigger frame
        self.media_overlays.popover.frames_open =
            self.media_overlays.popover.frames_open.saturating_add(1);
        let root_clicked = self.media_overlays.popover.frames_open > 1
            && ctx.input_for(egui::ViewportId::ROOT, |i| i.pointer.any_pressed());
        if root_clicked {
            self.media_overlays.close_popover();
            return;
        }

        let builder = egui::ViewportBuilder::default()
            .with_title("FocusView Media Controls")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position(pos)
            .with_inner_size(size);

        let bookmarks = self.preferences.bookmarks_for(&media_path).to_vec();
        let mut actions: Vec<OverlayAction> = Vec::new();
        let mut close_popover = false;
        let mut next_kind = kind;

        ctx.show_viewport_immediate(popover_viewport_id(), builder, |ui, class| {
            let embedded = class == egui::ViewportClass::EmbeddedWindow;
            let focused = ui.ctx().input(|i| i.viewport().focused);
            if focused == Some(true) {
                self.media_overlays.popover.had_focus = true;
            }
            if !embedded
                && self.media_overlays.popover.had_focus
                && self.media_overlays.popover.frames_open > 2
                && focused == Some(false)
            {
                close_popover = true;
            }
            if ui
                .ctx()
                .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            {
                close_popover = true;
            }
            if !ui.ctx().text_edit_focused()
                && ui
                    .ctx()
                    .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space))
            {
                actions.push(OverlayAction::TogglePause);
            }

            let full = ui.max_rect();
            ui.painter().rect(
                full,
                0.0,
                MENU_SURFACE,
                Stroke::new(1.0, MENU_BORDER),
                egui::StrokeKind::Inside,
            );

            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    crate::ui_chrome::compact_controls(ui);
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

                    match kind {
                        MediaPopoverKind::EffectsAndSync { tab } => {
                            let effective_tab = if is_audio { EffectsTab::Audio } else { tab };
                            ui.horizontal(|ui| {
                                for (candidate, label) in
                                    [(EffectsTab::Audio, "Audio"), (EffectsTab::Video, "Video")]
                                {
                                    if is_audio && candidate == EffectsTab::Video {
                                        continue;
                                    }
                                    let active = effective_tab == candidate;
                                    let resp = ui.add(
                                        egui::Button::new(
                                            RichText::new(label).size(12.0).strong().color(
                                                if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
                                            ),
                                        )
                                        .frame(false),
                                    );
                                    if active {
                                        ui.painter().hline(
                                            resp.rect.x_range(),
                                            resp.rect.bottom() + 2.0,
                                            Stroke::new(2.0, ACCENT),
                                        );
                                    }
                                    if resp.clicked() && !active {
                                        next_kind =
                                            MediaPopoverKind::EffectsAndSync { tab: candidate };
                                    }
                                    ui.add_space(8.0);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if media_icon_button(
                                            ui,
                                            true,
                                            Icon::Close,
                                            "Close popover",
                                            "Esc",
                                            false,
                                            false,
                                            22.0,
                                            10.0,
                                        )
                                        .clicked()
                                        {
                                            close_popover = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(2.0);
                            ui.separator();

                            match effective_tab {
                                EffectsTab::Audio => {
                                    render_effects_audio_tab(
                                        ui,
                                        &status,
                                        &mut self.media_overlays.popover,
                                        &mut actions,
                                    );
                                }
                                EffectsTab::Video => {
                                    render_effects_video_tab(ui, &status, &mut actions);
                                }
                            }
                        }
                        MediaPopoverKind::Subtitles => {
                            popover_header(ui, "Subtitles", &mut close_popover);
                            render_subtitles_popover(ui, &status, &mut actions, &mut close_popover);
                        }
                        MediaPopoverKind::SpeedAndPlayback => {
                            popover_header(ui, "Speed & playback", &mut close_popover);
                            render_speed_playback_popover(
                                ui,
                                &status,
                                &bookmarks,
                                &mut self.media_overlays.popover,
                                &mut actions,
                                &mut close_popover,
                            );
                        }
                        MediaPopoverKind::JumpToTime => {
                            popover_header(ui, "Jump to time", &mut close_popover);
                            render_jump_to_time_popover(
                                ui,
                                &status,
                                &mut self.media_overlays.popover,
                                &mut actions,
                                &mut close_popover,
                            );
                        }
                    }
                });
        });

        if next_kind != kind {
            self.media_overlays.popover.kind = Some(next_kind);
        }
        if close_popover {
            self.media_overlays.close_popover();
        }
        for act in actions {
            self.dispatch_overlay_action(ctx, active_pane, act);
        }
    }

    fn render_media_context_menu_viewport(&mut self, ctx: &egui::Context) {
        if !self.media_overlays.context_menu.open {
            return;
        }
        let pane = self.media_overlays.context_menu.pane;
        let p = pane.index();
        let Some((is_audio, media_path, status, in_pip)) = self.videos[p].as_ref().map(|v| {
            (
                v.audio,
                v.path.clone(),
                v.last_status.clone().unwrap_or_default(),
                v.in_pip(),
            )
        }) else {
            self.media_overlays.close_context_menu();
            return;
        };
        if !crate::live_folder::same_path(
            &media_path,
            &self.media_overlays.context_menu.target_path,
        ) {
            self.media_overlays.close_context_menu();
            return;
        }

        self.media_overlays.context_menu.frames_open = self
            .media_overlays
            .context_menu
            .frames_open
            .saturating_add(1);
        let root_primary_clicked = self.media_overlays.context_menu.frames_open > 1
            && ctx.input_for(egui::ViewportId::ROOT, |i| {
                i.pointer.button_pressed(egui::PointerButton::Primary)
                    || i.pointer.button_pressed(egui::PointerButton::Middle)
            });
        if root_primary_clicked {
            self.media_overlays.close_context_menu();
            return;
        }

        let has_sub = self.media_overlays.context_menu.submenu.is_some();
        let root_col_w = 216.0;
        let sub_col_w = 250.0;
        let menu_w = if has_sub {
            root_col_w + 1.0 + sub_col_w
        } else {
            root_col_w
        };
        let menu_h = if is_audio { 276.0 } else { 334.0 };
        let size = vec2(menu_w, menu_h);

        let anchor = self.media_overlays.context_menu.screen_anchor;
        let (work_rect, mon_rect) = self.monitor_rects_for_screen_point(ctx, anchor);
        let bounds = if self.fullscreen { mon_rect } else { work_rect };
        let pos = clamp_overlay_to_work_area(anchor, size, bounds);

        let builder = egui::ViewportBuilder::default()
            .with_title("FocusView Media Context Menu")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position(pos)
            .with_inner_size(size);

        let bookmarks = self.preferences.bookmarks_for(&media_path).to_vec();
        let video_fill = self.video_fill[p];
        let always_on_top = self.always_on_top;
        let fullscreen = self.fullscreen;
        let info_open = self.info;
        let explorer_open = self.explorer;
        let filmstrip_open = self.filmstrip;
        let file_ready =
            !self.folder_loading && !self.file_worker.busy && self.file_dialog.is_none();

        let mut actions: Vec<OverlayAction> = Vec::new();
        let mut should_close = false;
        let mut submenu = self.media_overlays.context_menu.submenu;

        ctx.show_viewport_immediate(context_menu_viewport_id(), builder, |ui, class| {
            let embedded = class == egui::ViewportClass::EmbeddedWindow;
            let focused = ui.ctx().input(|i| i.viewport().focused);
            if focused == Some(true) {
                self.media_overlays.context_menu.had_focus = true;
            }
            if !embedded
                && self.media_overlays.context_menu.had_focus
                && self.media_overlays.context_menu.frames_open > 2
                && focused == Some(false)
            {
                should_close = true;
            }
            if ui
                .ctx()
                .input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            {
                if submenu.is_some() {
                    submenu = None;
                } else {
                    should_close = true;
                }
            }

            let full = ui.max_rect();
            ui.painter().rect(
                full,
                0.0,
                MENU_SURFACE,
                Stroke::new(1.0, MENU_BORDER),
                egui::StrokeKind::Inside,
            );

            let left_rect = Rect::from_min_size(full.min, vec2(root_col_w, full.height()));
            ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(5, 5))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if ctx_row(
                            ui,
                            status.opened,
                            if status.playing { "Pause" } else { "Play" },
                            Some(if status.playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            }),
                            "Space",
                            false,
                        )
                        .clicked()
                        {
                            actions.push(OverlayAction::TogglePause);
                            should_close = true;
                        }
                        if ctx_row(
                            ui,
                            status.opened,
                            "Stop / Restart",
                            Some(Icon::StepBack),
                            "",
                            false,
                        )
                        .clicked()
                        {
                            actions.push(OverlayAction::StopAndRestart);
                            should_close = true;
                        }

                        ctx_divider(ui);

                        for (cat, label, icon) in [
                            (ContextSubmenu::Playback, "Playback", Icon::Play),
                            (ContextSubmenu::Audio, "Audio", Icon::Volume),
                        ] {
                            let r = ctx_parent_row(ui, label, icon, submenu == Some(cat));
                            if r.hovered() || r.clicked() {
                                submenu = Some(cat);
                            }
                        }

                        if !is_audio {
                            for (cat, label, icon) in [
                                (ContextSubmenu::Video, "Video", Icon::Display),
                                (ContextSubmenu::Subtitles, "Subtitles", Icon::Subtitles),
                            ] {
                                let r = ctx_parent_row(ui, label, icon, submenu == Some(cat));
                                if r.hovered() || r.clicked() {
                                    submenu = Some(cat);
                                }
                            }
                        }

                        ctx_divider(ui);

                        let r_view = ctx_parent_row(
                            ui,
                            "View",
                            Icon::Info,
                            submenu == Some(ContextSubmenu::View),
                        );
                        if r_view.hovered() || r_view.clicked() {
                            submenu = Some(ContextSubmenu::View);
                        }

                        ctx_divider(ui);

                        let r_file = ctx_parent_row(
                            ui,
                            "File",
                            Icon::Folder,
                            submenu == Some(ContextSubmenu::File),
                        );
                        if r_file.hovered() || r_file.clicked() {
                            submenu = Some(ContextSubmenu::File);
                        }

                        if ctx_row(ui, true, "Settings…", Some(Icon::Settings), "Ctrl+,", false)
                            .clicked()
                        {
                            actions.push(OverlayAction::OpenSettings);
                            should_close = true;
                        }
                    });
            });

            if let Some(active_sub) = submenu {
                let div_x = left_rect.right() + 0.5;
                ui.painter().vline(
                    div_x,
                    full.top() + 1.0..=full.bottom() - 1.0,
                    Stroke::new(1.0, BORDER),
                );
                let right_rect =
                    Rect::from_min_max(pos2(left_rect.right() + 1.0, full.top()), full.max);
                ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(6, 5))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(("media-ctx-sub", active_sub as u8))
                                .max_height(full.height() - 12.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 1.5;
                                    render_context_submenu_column(
                                        ui,
                                        active_sub,
                                        is_audio,
                                        &status,
                                        &bookmarks,
                                        video_fill,
                                        in_pip,
                                        always_on_top,
                                        fullscreen,
                                        info_open,
                                        explorer_open,
                                        filmstrip_open,
                                        file_ready,
                                        &mut actions,
                                        &mut should_close,
                                    );
                                });
                        });
                });
            }
        });

        self.media_overlays.context_menu.submenu = submenu;
        if should_close {
            self.media_overlays.close_context_menu();
        }
        for act in actions {
            self.dispatch_overlay_action(ctx, pane, act);
        }
    }
}

fn popover_header(ui: &mut Ui, title: &str, close: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(12.5).strong().color(TEXT_PRIMARY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if media_icon_button(
                ui,
                true,
                Icon::Close,
                "Close popover",
                "Esc",
                false,
                false,
                22.0,
                10.0,
            )
            .clicked()
            {
                *close = true;
            }
        });
    });
    ui.separator();
}

fn render_effects_audio_tab(
    ui: &mut Ui,
    status: &MediaStatus,
    popover: &mut PopoverState,
    actions: &mut Vec<OverlayAction>,
) {
    egui::ScrollArea::vertical()
        .id_salt("fx-audio-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            // Preset selector row + Reset
            let active_preset = status.equalizer.matching_preset();
            let preset_name = active_preset.map_or("Custom", EqualizerPreset::label);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Preset").size(11.0).color(TEXT_SECONDARY));
                let btn = ui.add_sized(
                    vec2(170.0, 25.0),
                    egui::Button::new(RichText::new(preset_name).size(11.5).color(TEXT_PRIMARY))
                        .fill(SURFACE)
                        .stroke(Stroke::new(1.0, BORDER)),
                );
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        pos2(btn.rect.right() - 10.0, btn.rect.center().y),
                        vec2(9.0, 9.0),
                    ),
                    8.5,
                    Icon::ChevronDown,
                    TEXT_SECONDARY,
                );
                if btn.clicked() {
                    popover.eq_presets_expanded = !popover.eq_presets_expanded;
                    popover.audio_devices_expanded = false;
                }
                if ui
                    .add_enabled(
                        !status.equalizer.is_flat(),
                        egui::Button::new(RichText::new("Flat").size(11.0)),
                    )
                    .clicked()
                {
                    actions.push(OverlayAction::SetEqualizer(EqualizerConfig::default()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:+} dB", status.equalizer.preamp_db()))
                            .size(10.0)
                            .monospace()
                            .color(TEXT_MUTED),
                    )
                    .on_hover_text("Automatic anti-clipping preamp headroom");
                });
            });

            if popover.eq_presets_expanded {
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(4)
                    .inner_margin(egui::Margin::symmetric(4, 4))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("vlc-eq-preset-list")
                            .max_height(132.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for preset in EqualizerPreset::ALL {
                                    let sel = active_preset == Some(preset);
                                    if crate::ui_chrome::menu_selectable(ui, sel, preset.label())
                                        .clicked()
                                    {
                                        actions.push(OverlayAction::SetEqualizer(
                                            EqualizerConfig::from_preset(preset),
                                        ));
                                        popover.eq_presets_expanded = false;
                                    }
                                }
                            });
                    });
            } else {
                // 10-band studio vertical faders
                let mut eq = status.equalizer;
                let mut eq_changed = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.5;
                    for (idx, (short, gain)) in EQ_SHORT_LABELS
                        .into_iter()
                        .zip(&mut eq.gains_db)
                        .enumerate()
                    {
                        if vertical_eq_band_fader(ui, idx, short, gain) {
                            eq_changed = true;
                        }
                    }
                });
                if eq_changed {
                    actions.push(OverlayAction::SetEqualizer(eq));
                }
            }

            ui.separator();

            // Night mode + Stereo mode
            ui.horizontal(|ui| {
                let mut night = status.normalize_loudness;
                if ui
                    .checkbox(&mut night, "Night mode (normalize)")
                    .on_hover_text("Dynamic loudness normalization (FFmpeg dynaudnorm)")
                    .changed()
                {
                    actions.push(OverlayAction::SetNormalizeLoudness(night));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for mode in AudioChannelMode::ALL.into_iter().rev() {
                        let sel = status.audio_channel_mode == mode;
                        if chip_button(ui, mode.label(), sel).clicked() && !sel {
                            actions.push(OverlayAction::SetAudioChannelMode(mode));
                        }
                    }
                });
            });

            // Output device picker
            if !status.audio_devices.is_empty() {
                let cur_desc = status
                    .audio_devices
                    .iter()
                    .find(|d| d.name == status.audio_device)
                    .map(|d| d.description.as_str())
                    .unwrap_or("System default");
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Output").size(11.0).color(TEXT_SECONDARY));
                    let w = (ui.available_width() - 4.0).max(120.0);
                    let btn = ui.add_sized(
                        vec2(w, 24.0),
                        egui::Button::new(RichText::new(cur_desc).size(11.0).color(TEXT_PRIMARY))
                            .truncate()
                            .fill(SURFACE)
                            .stroke(Stroke::new(1.0, BORDER)),
                    );
                    if btn.clicked() {
                        popover.audio_devices_expanded = !popover.audio_devices_expanded;
                        popover.eq_presets_expanded = false;
                    }
                });
                if popover.audio_devices_expanded {
                    egui::Frame::NONE
                        .fill(PANEL)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(4)
                        .inner_margin(egui::Margin::symmetric(4, 4))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("audio-device-list")
                                .max_height(96.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for dev in &status.audio_devices {
                                        crate::ui_fonts::request(ui.ctx(), &dev.description);
                                        let sel = dev.name == status.audio_device;
                                        if crate::ui_chrome::menu_selectable(
                                            ui,
                                            sel,
                                            &dev.description,
                                        )
                                        .clicked()
                                        {
                                            actions.push(OverlayAction::SetAudioDevice(
                                                dev.name.clone(),
                                            ));
                                            popover.audio_devices_expanded = false;
                                        }
                                    }
                                });
                        });
                }
            }

            // Signed Audio Sync Delay
            ui.horizontal(|ui| {
                ui.label(RichText::new("Sync").size(11.0).color(TEXT_SECONDARY));
                if small_step_btn(ui, "−50").clicked() {
                    actions.push(OverlayAction::SetAudioDelayMs(status.audio_delay_ms - 50));
                }
                let mut ms = f64::from(status.audio_delay_ms);
                let (_, changed) = hairline_slider(
                    ui,
                    "fx-audio-delay",
                    "Audio sync delay",
                    &mut ms,
                    f64::from(MIN_AUDIO_DELAY_MS)..=f64::from(MAX_AUDIO_DELAY_MS),
                    Some(0.0),
                    124.0,
                    25.0,
                    true,
                    status.opened,
                );
                if changed {
                    actions.push(OverlayAction::SetAudioDelayMs(ms.round() as i32));
                }
                if small_step_btn(ui, "+50").clicked() {
                    actions.push(OverlayAction::SetAudioDelayMs(status.audio_delay_ms + 50));
                }
                let readout = format!("{:+} ms", status.audio_delay_ms);
                if ui
                    .add(
                        egui::Button::new(RichText::new(readout).size(10.5).monospace().color(
                            if status.audio_delay_ms != 0 {
                                ACCENT
                            } else {
                                TEXT_SECONDARY
                            },
                        ))
                        .frame(false),
                    )
                    .on_hover_text("Click to reset audio sync to 0 ms (J / K)")
                    .clicked()
                {
                    actions.push(OverlayAction::SetAudioDelayMs(0));
                }
            });
        });
}

fn render_effects_video_tab(ui: &mut Ui, status: &MediaStatus, actions: &mut Vec<OverlayAction>) {
    let mut adj = status.video_adjustments;
    let mut adj_changed = false;

    for (label, field, id_key) in [
        ("Brightness", &mut adj.brightness, "vid-bright"),
        ("Contrast", &mut adj.contrast, "vid-contrast"),
        ("Saturation", &mut adj.saturation, "vid-sat"),
        ("Gamma", &mut adj.gamma, "vid-gamma"),
        ("Hue", &mut adj.hue, "vid-hue"),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized(
                [72.0, 20.0],
                egui::Label::new(RichText::new(label).size(11.0).color(TEXT_SECONDARY)),
            );
            let mut val = f64::from(*field);
            let (_, changed) = hairline_slider(
                ui,
                id_key,
                label,
                &mut val,
                f64::from(MIN_VIDEO_ADJUST)..=f64::from(MAX_VIDEO_ADJUST),
                Some(0.0),
                182.0,
                2.0,
                true,
                status.opened,
            );
            if changed {
                *field = val.round() as i32;
                adj_changed = true;
            }
            ui.label(
                RichText::new(format!("{:+}", *field))
                    .size(10.5)
                    .monospace()
                    .color(if *field != 0 { ACCENT } else { TEXT_MUTED }),
            );
        });
    }

    ui.horizontal(|ui| {
        ui.add_sized(
            [72.0, 20.0],
            egui::Label::new(RichText::new("Sharpen").size(11.0).color(TEXT_SECONDARY)),
        );
        let mut sh = f64::from(adj.sharpen);
        let (_, changed) = hairline_slider(
            ui,
            "vid-sharpen",
            "Sharpen",
            &mut sh,
            f64::from(MIN_VIDEO_SHARPEN)..=f64::from(MAX_VIDEO_SHARPEN),
            Some(0.0),
            182.0,
            0.05,
            false,
            status.opened,
        );
        if changed {
            adj.sharpen = sh as f32;
            adj_changed = true;
        }
        ui.label(
            RichText::new(format!("{:.2}", adj.sharpen))
                .size(10.5)
                .monospace()
                .color(if adj.sharpen > 0.005 {
                    ACCENT
                } else {
                    TEXT_MUTED
                }),
        );
    });

    ui.separator();
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut adj.deband, "Deband")
            .on_hover_text("Reduce color banding gradients in compressed video")
            .changed()
        {
            adj_changed = true;
        }
        let mut hwdec = status.hwdec_enabled;
        if ui
            .checkbox(&mut hwdec, "HW decode")
            .on_hover_text("Toggle D3D11 hardware video decoding")
            .changed()
        {
            actions.push(OverlayAction::SetHwdec(hwdec));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(
                    !status.video_adjustments.is_default(),
                    egui::Button::new(RichText::new("Reset all").size(11.0)),
                )
                .clicked()
            {
                actions.push(OverlayAction::ResetVideoAdjustments);
            }
        });
    });

    if adj_changed {
        actions.push(OverlayAction::SetVideoAdjustments(adj));
    }
}

fn render_subtitles_popover(
    ui: &mut Ui,
    status: &MediaStatus,
    actions: &mut Vec<OverlayAction>,
    close: &mut bool,
) {
    egui::ScrollArea::vertical()
        .id_salt("sub-tracks-scroll")
        .max_height(114.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let off_sel = status.selected_subtitle == SubtitleChoice::Off;
            if crate::ui_chrome::menu_selectable(ui, off_sel, "Off").clicked() {
                actions.push(OverlayAction::SelectSubtitle(SubtitleChoice::Off));
            }
            for track in &status.subtitle_tracks {
                crate::ui_fonts::request(ui.ctx(), &track.label);
                if crate::ui_chrome::menu_selectable(ui, track.selected, &track.label).clicked() {
                    actions.push(OverlayAction::SelectSubtitle(SubtitleChoice::Track(
                        track.id,
                    )));
                }
            }
        });

    if ui.button("Load external subtitle…").clicked() {
        actions.push(OverlayAction::LoadExternalSubtitle);
        *close = true;
    }

    ui.separator();

    ui.horizontal(|ui| {
        ui.add_sized(
            [62.0, 20.0],
            egui::Label::new(RichText::new("Size").size(11.0).color(TEXT_SECONDARY)),
        );
        let mut scale = status.sub_scale;
        let (_, changed) = hairline_slider(
            ui,
            "sub-scale",
            "Subtitle scale",
            &mut scale,
            MIN_SUB_SCALE..=MAX_SUB_SCALE,
            Some(1.0),
            162.0,
            0.05,
            false,
            status.opened,
        );
        if changed {
            actions.push(OverlayAction::SetSubScale(scale));
        }
        ui.label(
            RichText::new(format!("{scale:.2}×"))
                .size(10.5)
                .monospace()
                .color(TEXT_SECONDARY),
        );
    });

    ui.horizontal(|ui| {
        ui.add_sized(
            [62.0, 20.0],
            egui::Label::new(RichText::new("Position").size(11.0).color(TEXT_SECONDARY)),
        );
        let mut pos_val = f64::from(status.sub_pos);
        let (_, changed) = hairline_slider(
            ui,
            "sub-pos",
            "Subtitle vertical position",
            &mut pos_val,
            f64::from(MIN_SUB_POS)..=f64::from(MAX_SUB_POS),
            Some(100.0),
            162.0,
            2.0,
            false,
            status.opened,
        );
        if changed {
            actions.push(OverlayAction::SetSubPos(pos_val.round() as i32));
        }
        ui.label(
            RichText::new(format!("{}%", status.sub_pos))
                .size(10.5)
                .monospace()
                .color(TEXT_SECONDARY),
        );
    });

    ui.horizontal(|ui| {
        ui.label(RichText::new("Delay").size(11.0).color(TEXT_SECONDARY));
        if small_step_btn(ui, "−50").clicked() {
            actions.push(OverlayAction::SetSubDelayMs(status.sub_delay_ms - 50));
        }
        let mut ms = f64::from(status.sub_delay_ms);
        let (_, changed) = hairline_slider(
            ui,
            "sub-delay",
            "Subtitle delay",
            &mut ms,
            f64::from(MIN_SUB_DELAY_MS)..=f64::from(MAX_SUB_DELAY_MS),
            Some(0.0),
            106.0,
            50.0,
            true,
            status.opened,
        );
        if changed {
            actions.push(OverlayAction::SetSubDelayMs(ms.round() as i32));
        }
        if small_step_btn(ui, "+50").clicked() {
            actions.push(OverlayAction::SetSubDelayMs(status.sub_delay_ms + 50));
        }
        if ui
            .add(
                egui::Button::new(
                    RichText::new(format!("{:+} ms", status.sub_delay_ms))
                        .size(10.5)
                        .monospace()
                        .color(if status.sub_delay_ms != 0 {
                            ACCENT
                        } else {
                            TEXT_SECONDARY
                        }),
                )
                .frame(false),
            )
            .on_hover_text("Click to reset subtitle delay to 0 ms (G / H)")
            .clicked()
        {
            actions.push(OverlayAction::SetSubDelayMs(0));
        }
    });
}

fn render_speed_playback_popover(
    ui: &mut Ui,
    status: &MediaStatus,
    bookmarks: &[MediaBookmark],
    popover: &mut PopoverState,
    actions: &mut Vec<OverlayAction>,
    close: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for &preset in &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
            let sel = (status.rate - preset).abs() < 0.015;
            if chip_button(ui, &format_rate_badge(preset), sel).clicked() {
                popover.rate_editing = false;
                popover.rate_error = None;
                popover.rate_input = format_rate_badge(preset);
                actions.push(OverlayAction::SetRate(preset));
            }
        }
    });

    if !popover.rate_editing {
        popover.rate_input = format_rate_badge(status.rate);
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new("Fine").size(11.0).color(TEXT_SECONDARY));
        let mut rate = status.rate;
        let (_, changed) = hairline_slider(
            ui,
            "fine-rate",
            "Playback speed",
            &mut rate,
            0.25..=4.0,
            Some(1.0),
            168.0,
            0.05,
            false,
            status.opened,
        );
        if changed {
            let snapped = (rate * 20.0).round() / 20.0;
            popover.rate_editing = false;
            popover.rate_error = None;
            popover.rate_input = format_rate_badge(snapped);
            actions.push(OverlayAction::SetRate(snapped));
        }

        let rate_color = if !popover.rate_editing && (status.rate - 1.0).abs() > 0.01 {
            ACCENT
        } else {
            TEXT_PRIMARY
        };
        let edit_resp = ui
            .add_sized(
                vec2(64.0, 24.0),
                egui::TextEdit::singleline(&mut popover.rate_input)
                    .font(FontId::monospace(11.5))
                    .text_color(rate_color)
                    .horizontal_align(egui::Align::Center)
                    .hint_text("1.0x"),
            )
            .on_hover_text("Type exact speed (0.25–4.0) and press Enter");

        if edit_resp.gained_focus() {
            popover.rate_editing = true;
            popover.rate_error = None;
            let clean = popover
                .rate_input
                .trim()
                .trim_end_matches(|c: char| matches!(c, 'x' | 'X' | '×'))
                .to_owned();
            let char_count = clean.chars().count();
            popover.rate_input = clean;
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_resp.id) {
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(char_count),
                    )));
                state.store(ui.ctx(), edit_resp.id);
            }
        }

        let enter_pressed = edit_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let esc_pressed = edit_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
        if esc_pressed {
            popover.rate_editing = false;
            popover.rate_error = None;
            popover.rate_input = format_rate_badge(status.rate);
        } else if enter_pressed || (popover.rate_editing && edit_resp.lost_focus()) {
            popover.rate_editing = false;
            match parse_playback_rate(&popover.rate_input) {
                Some(parsed) => {
                    popover.rate_error = None;
                    popover.rate_input = format_rate_badge(parsed);
                    actions.push(OverlayAction::SetRate(parsed));
                }
                None => {
                    popover.rate_error = Some("Enter a speed between 0.25 and 4.0.".into());
                    popover.rate_input = format_rate_badge(status.rate);
                }
            }
        }
    });

    if let Some(err) = &popover.rate_error {
        ui.label(RichText::new(err).size(10.5).color(ACCENT));
    }

    ui.separator();

    ui.horizontal(|ui| {
        let mut loop_f = status.loop_file;
        if ui.checkbox(&mut loop_f, "Loop file").changed() {
            actions.push(OverlayAction::SetLoopFile(loop_f));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if (status.ab_loop_a.is_some() || status.ab_loop_b.is_some())
                && small_step_btn(ui, "Clear A–B").clicked()
            {
                actions.push(OverlayAction::ClearAbLoop);
            }
            let b_lbl = match status.ab_loop_b {
                Some(b) => format!("B {}", super::controls::transport_time(b.as_secs())),
                None => "Set B".into(),
            };
            if chip_button(ui, &b_lbl, status.ab_loop_b.is_some()).clicked() {
                actions.push(OverlayAction::SetAbLoopB);
            }
            let a_lbl = match status.ab_loop_a {
                Some(a) => format!("A {}", super::controls::transport_time(a.as_secs())),
                None => "Set A".into(),
            };
            if chip_button(ui, &a_lbl, status.ab_loop_a.is_some()).clicked() {
                actions.push(OverlayAction::SetAbLoopA);
            }
        });
    });

    ui.separator();

    egui::ScrollArea::vertical()
        .id_salt("speed-chapters-bookmarks")
        .max_height(132.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Bookmarks").size(11.0).color(TEXT_SECONDARY));
                if small_step_btn(ui, "+ Add (Ctrl+B)").clicked() {
                    actions.push(OverlayAction::AddBookmark);
                }
                if !bookmarks.is_empty() && small_step_btn(ui, "Clear").clicked() {
                    actions.push(OverlayAction::ClearBookmarks);
                }
            });
            for bm in bookmarks {
                let stamp = super::controls::transport_time(bm.position_ms / 1000);
                let row_lbl = format!("{stamp} · {}", bm.label);
                if crate::ui_chrome::menu_selectable(ui, false, &row_lbl).clicked() {
                    actions.push(OverlayAction::Seek(Duration::from_millis(bm.position_ms)));
                    *close = true;
                }
            }

            if !status.chapters.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new("Chapters").size(11.0).color(TEXT_SECONDARY));
                for ch in &status.chapters {
                    let line = format!(
                        "{} · {}",
                        super::controls::transport_time(ch.start.as_secs()),
                        ch.title
                    );
                    crate::ui_fonts::request(ui.ctx(), &line);
                    let active = status.current_chapter == Some(ch.index);
                    if crate::ui_chrome::menu_selectable(ui, active, &line).clicked() {
                        actions.push(OverlayAction::SelectChapter(ch.index));
                        *close = true;
                    }
                }
            }
        });
}

fn render_jump_to_time_popover(
    ui: &mut Ui,
    status: &MediaStatus,
    popover: &mut PopoverState,
    actions: &mut Vec<OverlayAction>,
    close: &mut bool,
) {
    let hint = match status.duration {
        Some(d) => format!(
            "MM:SS or HH:MM:SS (duration {})",
            super::controls::transport_time(d.as_secs())
        ),
        None => "MM:SS or HH:MM:SS".to_owned(),
    };
    ui.label(RichText::new(hint).size(10.5).color(TEXT_SECONDARY));

    let mut submit = false;
    ui.horizontal(|ui| {
        let edit = ui.add_sized(
            vec2(174.0, 28.0),
            egui::TextEdit::singleline(&mut popover.jump_input)
                .font(FontId::monospace(12.5))
                .hint_text("01:23"),
        );
        if popover.request_jump_focus {
            edit.request_focus();
            popover.request_jump_focus = false;
        }
        if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            submit = true;
        }
        if ui
            .add_sized(vec2(62.0, 28.0), egui::Button::new("Jump"))
            .clicked()
        {
            submit = true;
        }
    });

    if submit {
        match parse_jump_timestamp(&popover.jump_input) {
            Some(target) => {
                actions.push(OverlayAction::Seek(target));
                *close = true;
            }
            None => {
                popover.jump_error = Some("Enter time as MM:SS, HH:MM:SS, or seconds.".into());
            }
        }
    }

    if let Some(err) = &popover.jump_error {
        ui.label(RichText::new(err).size(10.5).color(ACCENT));
    }
}

fn chip_button(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.0).color(if selected {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        }))
        .fill(if selected { ACCENT_SURFACE } else { SURFACE })
        .stroke(Stroke::new(
            1.0,
            if selected { ACCENT_HAIRLINE } else { BORDER },
        ))
        .corner_radius(4),
    )
}

fn small_step_btn(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(10.5).color(TEXT_PRIMARY))
            .fill(SURFACE)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(4),
    )
}

fn ctx_divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
    ui.painter().hline(
        r.left() + 4.0..=r.right() - 4.0,
        r.center().y,
        Stroke::new(1.0, BORDER),
    );
}

fn ctx_row(
    ui: &mut Ui,
    enabled: bool,
    label: &str,
    icon: Option<Icon>,
    shortcut: &str,
    selected: bool,
) -> egui::Response {
    let w = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(
        vec2(w, 26.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if response.is_pointer_button_down_on() {
        SURFACE_ACTIVE
    } else if response.hovered() {
        SURFACE_HOVER
    } else if selected {
        ACCENT_SURFACE
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    if selected {
        paint_selection_indicator(ui.painter(), rect);
    }

    if let Some(ic) = icon {
        let ic_rect =
            Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0));
        let ic_col = if !enabled {
            TEXT_MUTED
        } else if selected {
            ACCENT
        } else if response.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        icons::paint(ui.painter(), ic_rect, 12.5, ic, ic_col);
    }

    let text_x = if icon.is_some() {
        rect.left() + 28.0
    } else {
        rect.left() + 12.0
    };
    let text_col = if !enabled { TEXT_MUTED } else { TEXT_PRIMARY };
    ui.painter().text(
        pos2(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        text_col,
    );

    if !shortcut.is_empty() {
        ui.painter().text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            shortcut,
            FontId::proportional(10.5),
            TEXT_SECONDARY,
        );
    }

    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
        node.set_label(label);
        if !shortcut.is_empty() {
            node.set_keyboard_shortcut(shortcut);
        }
    });
    response
}

fn ctx_parent_row(ui: &mut Ui, label: &str, icon: Icon, open: bool) -> egui::Response {
    let w = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let fill = if open {
        ACCENT_SURFACE
    } else if response.hovered() {
        SURFACE_HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    if open {
        paint_selection_indicator(ui.painter(), rect);
    }
    let ic_rect =
        Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0));
    icons::paint(
        ui.painter(),
        ic_rect,
        12.5,
        icon,
        if open {
            ACCENT
        } else if response.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
    );
    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.0),
        TEXT_PRIMARY,
    );
    let chev_rect =
        Rect::from_center_size(pos2(rect.right() - 11.0, rect.center().y), vec2(10.0, 10.0));
    icons::paint(
        ui.painter(),
        chev_rect,
        9.0,
        Icon::ChevronRight,
        if open || response.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
    );
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::MenuItem);
        node.set_label(label);
        node.set_expanded(open);
    });
    response
}

fn ctx_group_caption(ui: &mut Ui, label: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(label).size(10.0).color(TEXT_MUTED));
}

#[allow(clippy::too_many_arguments)]
fn render_context_submenu_column(
    ui: &mut Ui,
    sub: ContextSubmenu,
    is_audio: bool,
    status: &MediaStatus,
    bookmarks: &[MediaBookmark],
    video_fill: bool,
    in_pip: bool,
    always_on_top: bool,
    fullscreen: bool,
    info_open: bool,
    explorer_open: bool,
    filmstrip_open: bool,
    file_ready: bool,
    actions: &mut Vec<OverlayAction>,
    close: &mut bool,
) {
    match sub {
        ContextSubmenu::Playback => {
            ctx_group_caption(ui, "Speed");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                for &r in &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 4.0] {
                    let sel = (status.rate - r).abs() < 0.015;
                    if chip_button(ui, &format_rate_badge(r), sel).clicked() {
                        actions.push(OverlayAction::SetRate(r));
                    }
                }
            });
            ui.horizontal(|ui| {
                if small_step_btn(ui, "Slower [").clicked() {
                    actions.push(OverlayAction::StepRate(-0.1));
                }
                if small_step_btn(ui, "Faster ]").clicked() {
                    actions.push(OverlayAction::StepRate(0.1));
                }
                if small_step_btn(ui, "Reset 1×").clicked() {
                    actions.push(OverlayAction::SetRate(1.0));
                }
            });

            ctx_divider(ui);
            ctx_group_caption(ui, "Skip");
            ui.horizontal(|ui| {
                for (lbl, sec) in [("−30s", -30.0), ("−5s", -5.0), ("+5s", 5.0), ("+30s", 30.0)]
                {
                    if small_step_btn(ui, lbl).clicked() {
                        actions.push(OverlayAction::SeekRelative(sec));
                    }
                }
            });

            if !is_audio {
                if ctx_row(ui, status.opened, "Previous frame", None, ",", false).clicked() {
                    actions.push(OverlayAction::FrameStep(false));
                }
                if ctx_row(ui, status.opened, "Next frame", None, ".", false).clicked() {
                    actions.push(OverlayAction::FrameStep(true));
                }
            }

            ctx_divider(ui);
            if ctx_row(
                ui,
                status.opened,
                "Loop file",
                Some(Icon::Repeat),
                "",
                status.loop_file,
            )
            .clicked()
            {
                actions.push(OverlayAction::SetLoopFile(!status.loop_file));
                *close = true;
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("A → B Loop").size(11.0).color(TEXT_SECONDARY));
                if chip_button(ui, "Set A", status.ab_loop_a.is_some()).clicked() {
                    actions.push(OverlayAction::SetAbLoopA);
                }
                if chip_button(ui, "Set B", status.ab_loop_b.is_some()).clicked() {
                    actions.push(OverlayAction::SetAbLoopB);
                }
                if (status.ab_loop_a.is_some() || status.ab_loop_b.is_some())
                    && small_step_btn(ui, "Clear").clicked()
                {
                    actions.push(OverlayAction::ClearAbLoop);
                }
            });

            if ctx_row(ui, status.opened, "Jump to time…", None, "Ctrl+T", false).clicked() {
                actions.push(OverlayAction::OpenPopover(MediaPopoverKind::JumpToTime));
                *close = true;
            }

            ctx_divider(ui);
            ctx_group_caption(ui, "Bookmarks");
            if ctx_row(
                ui,
                status.opened,
                "Add bookmark",
                Some(Icon::Bookmark),
                "Ctrl+B",
                false,
            )
            .clicked()
            {
                actions.push(OverlayAction::AddBookmark);
                *close = true;
            }
            for bm in bookmarks {
                let stamp = super::controls::transport_time(bm.position_ms / 1000);
                let line = format!("{stamp} · {}", bm.label);
                if ctx_row(ui, status.seekable, &line, None, "", false).clicked() {
                    actions.push(OverlayAction::Seek(Duration::from_millis(bm.position_ms)));
                    *close = true;
                }
            }
            if !bookmarks.is_empty()
                && ctx_row(ui, true, "Clear bookmarks", None, "", false).clicked()
            {
                actions.push(OverlayAction::ClearBookmarks);
                *close = true;
            }

            if !status.chapters.is_empty() {
                ctx_divider(ui);
                ctx_group_caption(ui, "Chapters");
                for ch in &status.chapters {
                    let line = format!(
                        "{} · {}",
                        super::controls::transport_time(ch.start.as_secs()),
                        ch.title
                    );
                    crate::ui_fonts::request(ui.ctx(), &line);
                    let sel = status.current_chapter == Some(ch.index);
                    if ctx_row(ui, status.seekable, &line, None, "", sel).clicked() {
                        actions.push(OverlayAction::SelectChapter(ch.index));
                        *close = true;
                    }
                }
            }
        }
        ContextSubmenu::Audio => {
            if ctx_row(
                ui,
                status.opened,
                if status.muted { "Unmute" } else { "Mute" },
                Some(if status.muted {
                    Icon::Mute
                } else {
                    Icon::Volume
                }),
                "M",
                status.muted,
            )
            .clicked()
            {
                actions.push(OverlayAction::ToggleMute);
                *close = true;
            }
            if ctx_row(
                ui,
                status.opened,
                "Night mode / Normalize volume",
                None,
                "",
                status.normalize_loudness,
            )
            .clicked()
            {
                actions.push(OverlayAction::SetNormalizeLoudness(
                    !status.normalize_loudness,
                ));
                *close = true;
            }
            if ctx_row(
                ui,
                status.opened,
                "Equalizer & Effects…",
                Some(Icon::Sliders),
                "",
                !status.equalizer.is_flat(),
            )
            .clicked()
            {
                actions.push(OverlayAction::OpenPopover(
                    MediaPopoverKind::EffectsAndSync {
                        tab: EffectsTab::Audio,
                    },
                ));
                *close = true;
            }
            if ctx_row(
                ui,
                status.opened,
                "Audio sync delay…",
                None,
                "J / K",
                status.audio_delay_ms != 0,
            )
            .clicked()
            {
                actions.push(OverlayAction::OpenPopover(
                    MediaPopoverKind::EffectsAndSync {
                        tab: EffectsTab::Audio,
                    },
                ));
                *close = true;
            }

            ctx_divider(ui);
            ctx_group_caption(ui, "Stereo mode");
            ui.horizontal(|ui| {
                for mode in AudioChannelMode::ALL {
                    let sel = status.audio_channel_mode == mode;
                    if chip_button(ui, mode.label(), sel).clicked() {
                        actions.push(OverlayAction::SetAudioChannelMode(mode));
                        *close = true;
                    }
                }
            });

            if !status.audio_tracks.is_empty() {
                ctx_divider(ui);
                ctx_group_caption(ui, "Audio tracks");
                for track in &status.audio_tracks {
                    crate::ui_fonts::request(ui.ctx(), &track.label);
                    if ctx_row(ui, true, &track.label, None, "", track.selected).clicked() {
                        actions.push(OverlayAction::SelectAudioTrack(track.id));
                        *close = true;
                    }
                }
            }

            if !status.audio_devices.is_empty() {
                ctx_divider(ui);
                ctx_group_caption(ui, "Output device");
                for dev in &status.audio_devices {
                    crate::ui_fonts::request(ui.ctx(), &dev.description);
                    let sel = dev.name == status.audio_device;
                    if ctx_row(ui, true, &dev.description, None, "", sel).clicked() {
                        actions.push(OverlayAction::SetAudioDevice(dev.name.clone()));
                        *close = true;
                    }
                }
            }
        }
        ContextSubmenu::Video => {
            if status.video_tracks.len() > 1 {
                ctx_group_caption(ui, "Video tracks");
                for vt in &status.video_tracks {
                    crate::ui_fonts::request(ui.ctx(), &vt.label);
                    if ctx_row(ui, true, &vt.label, None, "", vt.selected).clicked() {
                        actions.push(OverlayAction::SetVideoTrack(Some(vt.id)));
                        *close = true;
                    }
                }
                ctx_divider(ui);
            }

            if ctx_row(
                ui,
                status.opened,
                if video_fill {
                    "Crop to fill (Active)"
                } else {
                    "Fit / Fill (Crop to fill)"
                },
                None,
                "",
                video_fill,
            )
            .clicked()
            {
                actions.push(OverlayAction::ToggleFill);
                *close = true;
            }

            ctx_group_caption(ui, "Aspect ratio");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                for ar in AspectRatioOverride::ALL {
                    let sel = status.aspect_override == ar;
                    if chip_button(ui, ar.label(), sel).clicked() {
                        actions.push(OverlayAction::SetAspectOverride(ar));
                        *close = true;
                    }
                }
            });

            ctx_group_caption(ui, "Crop");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                for crop in VideoCropPreset::ALL {
                    let sel = status.video_crop == crop;
                    if chip_button(ui, crop.label(), sel).clicked() {
                        actions.push(OverlayAction::SetVideoCrop(crop));
                        *close = true;
                    }
                }
            });

            ctx_divider(ui);
            ctx_group_caption(ui, "Transform & zoom");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                if small_step_btn(ui, "Rotate 90° CW").clicked() {
                    actions.push(OverlayAction::RotateVideo(90));
                }
                if small_step_btn(ui, "Rotate 90° CCW").clicked() {
                    actions.push(OverlayAction::RotateVideo(-90));
                }
                if chip_button(ui, "Flip H", status.flip_h).clicked() {
                    actions.push(OverlayAction::ToggleFlipH);
                }
                if chip_button(ui, "Flip V", status.flip_v).clicked() {
                    actions.push(OverlayAction::ToggleFlipV);
                }
                if small_step_btn(ui, "Reset").clicked() {
                    actions.push(OverlayAction::ResetTransform);
                }
            });
            ui.horizontal(|ui| {
                if small_step_btn(ui, "Zoom in").clicked() {
                    actions.push(OverlayAction::StepVideoZoom(0.1));
                }
                if small_step_btn(ui, "Zoom out").clicked() {
                    actions.push(OverlayAction::StepVideoZoom(-0.1));
                }
                if small_step_btn(ui, "Reset zoom").clicked() {
                    actions.push(OverlayAction::ResetVideoZoom);
                }
            });

            ctx_divider(ui);
            ctx_group_caption(ui, "Deinterlace & decoder");
            ui.horizontal(|ui| {
                for mode in DeinterlaceMode::ALL {
                    let sel = status.deinterlace == mode;
                    if chip_button(ui, mode.label(), sel).clicked() {
                        actions.push(OverlayAction::SetDeinterlace(mode));
                        *close = true;
                    }
                }
                if chip_button(
                    ui,
                    if status.hwdec_enabled {
                        "HW: Auto"
                    } else {
                        "HW: Off"
                    },
                    status.hwdec_enabled,
                )
                .clicked()
                {
                    actions.push(OverlayAction::SetHwdec(!status.hwdec_enabled));
                    *close = true;
                }
            });

            ctx_divider(ui);
            if ctx_row(
                ui,
                status.opened,
                "Video adjustments…",
                Some(Icon::Sliders),
                "",
                !status.video_adjustments.is_default(),
            )
            .clicked()
            {
                actions.push(OverlayAction::OpenPopover(
                    MediaPopoverKind::EffectsAndSync {
                        tab: EffectsTab::Video,
                    },
                ));
                *close = true;
            }
            if ctx_row(ui, true, "Always on top", None, "", always_on_top).clicked() {
                actions.push(OverlayAction::ToggleAlwaysOnTop);
                *close = true;
            }
            if ctx_row(
                ui,
                true,
                "Fullscreen",
                Some(if fullscreen {
                    Icon::ExitFullscreen
                } else {
                    Icon::Fullscreen
                }),
                "F",
                fullscreen,
            )
            .clicked()
            {
                actions.push(OverlayAction::ToggleFullscreen);
                *close = true;
            }
            if ctx_row(
                ui,
                status.opened,
                "Picture-in-Picture",
                Some(Icon::Pip),
                "",
                in_pip,
            )
            .clicked()
            {
                actions.push(OverlayAction::TogglePip);
                *close = true;
            }
            if ctx_row(
                ui,
                status.opened,
                "Take snapshot (PNG)…",
                Some(Icon::Snapshot),
                "Shift+S",
                false,
            )
            .clicked()
            {
                actions.push(OverlayAction::TakeSnapshot);
                *close = true;
            }
        }
        ContextSubmenu::Subtitles => {
            let off_sel = status.selected_subtitle == SubtitleChoice::Off;
            if ctx_row(ui, true, "Off", None, "", off_sel).clicked() {
                actions.push(OverlayAction::SelectSubtitle(SubtitleChoice::Off));
                *close = true;
            }
            for track in &status.subtitle_tracks {
                crate::ui_fonts::request(ui.ctx(), &track.label);
                if ctx_row(ui, true, &track.label, None, "", track.selected).clicked() {
                    actions.push(OverlayAction::SelectSubtitle(SubtitleChoice::Track(
                        track.id,
                    )));
                    *close = true;
                }
            }
            ctx_divider(ui);
            if ctx_row(
                ui,
                true,
                "Load external subtitle…",
                Some(Icon::Folder),
                "",
                false,
            )
            .clicked()
            {
                actions.push(OverlayAction::LoadExternalSubtitle);
                *close = true;
            }
            if ctx_row(
                ui,
                true,
                "Subtitle size & position…",
                Some(Icon::Subtitles),
                "",
                (status.sub_scale - 1.0).abs() > 0.01 || status.sub_pos != 100,
            )
            .clicked()
            {
                actions.push(OverlayAction::OpenPopover(MediaPopoverKind::Subtitles));
                *close = true;
            }
            if ctx_row(
                ui,
                true,
                "Subtitle delay…",
                None,
                "G / H",
                status.sub_delay_ms != 0,
            )
            .clicked()
            {
                actions.push(OverlayAction::OpenPopover(MediaPopoverKind::Subtitles));
                *close = true;
            }
        }
        ContextSubmenu::View => {
            if ctx_row(ui, true, "Media info", Some(Icon::Info), "I", info_open).clicked() {
                actions.push(OverlayAction::ToggleInfo);
                *close = true;
            }
            if ctx_row(ui, true, "Explorer", Some(Icon::Folder), "E", explorer_open).clicked() {
                actions.push(OverlayAction::ToggleExplorer);
                *close = true;
            }
            if ctx_row(
                ui,
                true,
                "Filmstrip",
                Some(Icon::Filmstrip),
                "S",
                filmstrip_open,
            )
            .clicked()
            {
                actions.push(OverlayAction::ToggleFilmstrip);
                *close = true;
            }
        }
        ContextSubmenu::File => {
            if ctx_row(ui, file_ready, "Copy file", Some(Icon::Copy), "", false).clicked() {
                actions.push(OverlayAction::FileCmd(FileCommand::CopyFile));
                *close = true;
            }
            if ctx_row(
                ui,
                file_ready,
                "Copy path",
                Some(Icon::Link),
                "Ctrl+Shift+C",
                false,
            )
            .clicked()
            {
                actions.push(OverlayAction::FileCmd(FileCommand::CopyPath));
                *close = true;
            }
            if ctx_row(
                ui,
                file_ready,
                "Open with…",
                Some(Icon::ExternalOpen),
                "",
                false,
            )
            .clicked()
            {
                actions.push(OverlayAction::FileCmd(FileCommand::OpenWith));
                *close = true;
            }
            if ctx_row(
                ui,
                file_ready,
                "Show in File Explorer",
                Some(Icon::RevealFolder),
                "",
                false,
            )
            .clicked()
            {
                actions.push(OverlayAction::FileCmd(FileCommand::Reveal));
                *close = true;
            }
            ctx_divider(ui);
            if ctx_row(ui, true, "Settings…", Some(Icon::Settings), "Ctrl+,", false).clicked() {
                actions.push(OverlayAction::OpenSettings);
                *close = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_viewport_ids_are_distinct_and_registered() {
        let ids = owned_viewport_ids();
        assert_eq!(ids.len(), 4);
        for i in 0..ids.len() {
            assert_ne!(ids[i], egui::ViewportId::ROOT);
            for j in (i + 1)..ids.len() {
                assert_ne!(ids[i], ids[j]);
            }
        }
    }

    #[test]
    fn fullscreen_hud_idle_timer_hides_at_2_5s_and_stays_visible_when_paused_or_hovered() {
        let t0 = Instant::now();
        let mut hud = FullscreenHudState {
            last_activity: t0,
            ..Default::default()
        };
        assert!(hud.is_visible(t0 + Duration::from_millis(2400), false, false));
        assert!(!hud.is_visible(t0 + Duration::from_millis(2500), false, false));

        // Paused or open overlay keeps HUD visible past 2.5s.
        assert!(hud.is_visible(t0 + Duration::from_secs(10), true, false));
        assert!(hud.is_visible(t0 + Duration::from_secs(10), false, true));

        // Hovering the pill keeps HUD visible past 2.5s.
        hud.pill_hovered = true;
        assert!(hud.is_visible(t0 + Duration::from_secs(10), false, false));
        hud.pill_hovered = false;

        // Fresh mouse activity immediately wakes HUD.
        let t1 = t0 + Duration::from_secs(10);
        hud.record_activity(t1);
        assert!(hud.is_visible(t1 + Duration::from_millis(100), false, false));
    }

    #[test]
    fn osd_pill_expires_cleanly_after_1_4_seconds() {
        let t0 = Instant::now();
        let mut osd = OsdState::default();
        assert!(osd.active(t0).is_none());
        osd.show("Volume 115%", t0);
        assert_eq!(
            osd.active(t0 + Duration::from_millis(500)).unwrap().0,
            "Volume 115%"
        );
        assert!(osd.active(t0 + Duration::from_millis(1450)).is_none());
    }

    #[test]
    fn jump_timestamp_parser_accepts_hms_ms_seconds_and_rejects_malformed() {
        assert_eq!(parse_jump_timestamp("45"), Some(Duration::from_secs(45)));
        assert_eq!(parse_jump_timestamp("01:30"), Some(Duration::from_secs(90)));
        assert_eq!(
            parse_jump_timestamp("1:02:03"),
            Some(Duration::from_secs(3723))
        );
        assert_eq!(
            parse_jump_timestamp("00:12.5"),
            Some(Duration::from_millis(12_500))
        );
        assert_eq!(parse_jump_timestamp(""), None);
        assert_eq!(parse_jump_timestamp("-01:00"), None);
        assert_eq!(parse_jump_timestamp("01:65"), None);
        assert_eq!(parse_jump_timestamp("1:2:3:4"), None);
    }

    #[test]
    fn playback_rate_parser_accepts_decimal_suffix_and_clamps_range() {
        assert_eq!(parse_playback_rate("1.35"), Some(1.35));
        assert_eq!(parse_playback_rate("1.35x"), Some(1.35));
        assert_eq!(parse_playback_rate(" 2× "), Some(2.0));
        assert_eq!(parse_playback_rate("0,75"), Some(0.75));
        assert_eq!(parse_playback_rate("0.1"), Some(0.25));
        assert_eq!(parse_playback_rate("8.5"), Some(4.0));
        assert_eq!(parse_playback_rate("0"), None);
        assert_eq!(parse_playback_rate("-1.5"), None);
        assert_eq!(parse_playback_rate("fast"), None);
        assert_eq!(parse_playback_rate(""), None);
    }

    #[test]
    fn overlay_work_area_clamping_prevents_right_and_bottom_screen_overflow() {
        let work = Rect::from_min_max(pos2(0.0, 0.0), pos2(1920.0, 1040.0));
        let clamped = clamp_overlay_to_work_area(pos2(1850.0, 960.0), vec2(320.0, 280.0), work);
        assert!(clamped.x + 320.0 <= work.right() - 5.5);
        assert!(clamped.y + 280.0 <= work.bottom() - 5.5);

        let neg = clamp_overlay_to_work_area(pos2(-100.0, -50.0), vec2(200.0, 200.0), work);
        assert!(neg.x >= work.left() + 5.5);
        assert!(neg.y >= work.top() + 5.5);
    }
}
