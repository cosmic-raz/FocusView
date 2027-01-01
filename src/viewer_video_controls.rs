//! Sleek ~64 px 2-tier industrial media transport bar (`C2`), precision hairline
//! scrubber + volume controls, cohesive Audio Hero card + borderless right-side
//! Up Next drawer, inline `libmpv-2.dll` installer prompt, and video stage gestures.

use super::overlays::{
    EffectsTab, MediaPopoverKind, format_rate_badge, hairline_scrubber, hairline_slider,
    media_icon_button,
};
use super::*;
use crate::{
    audio_sessions::Repeat,
    ui_chrome::{
        ACCENT, ACCENT_HAIRLINE, ACCENT_SURFACE, BORDER, Icon, MENU_BORDER, PANEL, SURFACE,
        TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, action, panel_toggle, separator,
    },
};
use focusview_media::{MAX_VOLUME_PERCENT, MediaEngineStatus, SubtitleChoice};
#[cfg(test)]
use focusview_media::{MediaStatus, SUPPORTED_RATES};

/// Records slider widget IDs in per-frame `egui::Context` temp data so `viewer_input.rs`
/// exempts focused sliders from `ArrowLeft` / `ArrowRight` file navigation (`C3`).
pub(in crate::viewer) fn mark_slider_owns_arrows(response: &egui::Response) {
    if response.is_pointer_button_down_on() {
        response.request_focus();
    }
    if response.has_focus() {
        response.ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
        response.ctx.data_mut(|data| {
            data.insert_temp(egui::Id::new("focusview-focused-slider"), response.id)
        });
    }
}

pub(in crate::viewer) fn focused_slider_owns_arrows(ctx: &egui::Context) -> bool {
    let Some(focused) = ctx.memory(|m| m.focused()) else {
        return false;
    };
    if ctx
        .data(|data| data.get_temp::<egui::Id>(egui::Id::new("focusview-focused-slider")))
        .is_some_and(|slider_id| slider_id == focused)
    {
        return true;
    }
    false
}

pub(super) fn transport_time(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds / 60) % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
fn speed_picker(ui: &mut Ui, rate: f64) -> Option<f64> {
    let label = format_rate_badge(rate);
    let current_idx = SUPPORTED_RATES
        .iter()
        .position(|candidate| (*candidate - rate).abs() < 0.01)
        .unwrap_or(3);
    crate::ui_chrome::choice_picker(
        ui,
        "Playback speed",
        &label,
        74.,
        SUPPORTED_RATES,
        current_idx,
        format_rate_badge,
    )
    .1
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TransportCommand {
    Play,
    Pause,
    Seek(Duration),
    Mute(bool),
    VolumePercent(f64),
    #[allow(dead_code)]
    Rate(f64),
    #[allow(dead_code)]
    FrameStep(bool),
}

/// Shared 2-tier hairline scrubber + left transport cluster (used by unit/AccessKit tests
/// and matching the docked bar's exact Accessible roles and labels).
#[cfg(test)]
fn seek_and_volume_transport(
    ui: &mut Ui,
    status: &MediaStatus,
    is_audio: bool,
    mut emit: impl FnMut(TransportCommand),
) {
    let seek_label = if is_audio { "Seek audio" } else { "Seek" };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(transport_time(status.position.as_secs()))
                .size(11.)
                .monospace()
                .color(CREAM),
        );
        let w = (ui.available_width() - 56.).max(64.);
        if let Some(target) = hairline_scrubber(ui, "test-scrub", seek_label, status, &[], w) {
            emit(TransportCommand::Seek(target));
        }
        let end = status.duration.unwrap_or_default().as_secs();
        ui.label(
            RichText::new(if end > 0 {
                transport_time(end)
            } else {
                "--:--".into()
            })
            .size(11.)
            .monospace()
            .color(QUIET),
        );
    });
    ui.horizontal(|ui| {
        let (play_icon, play_label) = match (is_audio, status.playing) {
            (true, true) => (Icon::Pause, "Pause audio"),
            (true, false) => (Icon::Play, "Play audio"),
            (false, true) => (Icon::Pause, "Pause video"),
            (false, false) => (Icon::Play, "Play video"),
        };
        if media_icon_button(
            ui,
            status.opened,
            play_icon,
            play_label,
            "Space",
            false,
            false,
            32.0,
            15.0,
        )
        .clicked()
        {
            if status.playing {
                emit(TransportCommand::Pause);
            } else {
                emit(TransportCommand::Play);
            }
        }
        let effective_muted = status.muted || status.compare_muted;
        let (mute_icon, mute_label) = match (is_audio, effective_muted) {
            (true, true) => (Icon::Mute, "Unmute audio"),
            (true, false) => (Icon::Volume, "Mute audio"),
            (false, true) => (Icon::Mute, "Unmute video"),
            (false, false) => (Icon::Volume, "Mute video"),
        };
        if media_icon_button(
            ui,
            status.opened,
            mute_icon,
            mute_label,
            "M",
            effective_muted,
            false,
            30.0,
            14.0,
        )
        .clicked()
        {
            emit(TransportCommand::Mute(!status.muted));
        }
        let vol_label = if is_audio {
            "Audio volume"
        } else {
            "Video volume"
        };
        let mut vol = status.volume_percent.round().clamp(0.0, MAX_VOLUME_PERCENT);
        let (_, changed) = hairline_slider(
            ui,
            "test-vol",
            vol_label,
            &mut vol,
            0.0..=MAX_VOLUME_PERCENT,
            Some(100.0),
            88.0,
            5.0,
            false,
            status.opened,
        );
        if changed {
            emit(TransportCommand::VolumePercent(vol));
        }
    });
}

fn format_sample_rate_compact(hz: u32) -> String {
    if hz == 0 {
        String::new()
    } else if hz.is_multiple_of(1000) {
        format!("{} kHz", hz / 1000)
    } else {
        format!("{:.1} kHz", hz as f64 / 1000.0)
    }
}

impl Viewer {
    /// Sleek ~64 px 2-tier windowed bottom transport bar for Video and Audio (`C2`).
    /// Completely omitted in Fullscreen Video Cinema mode so the video fills 100% edge-to-edge.
    pub(in crate::viewer) fn media_transport_panel(&mut self, ui: &mut Ui) {
        if !self.active_media_docked() || self.fullscreen_video_cinema() {
            return;
        }
        let active_pane = self.nav.active;
        let p = active_pane.index();

        egui::Panel::bottom("focusview-media-transport")
            .exact_size(86.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(PANEL))
            .show(ui, |ui| {
                let panel = ui.max_rect();
                ui.painter().line_segment(
                    [
                        pos2(panel.left(), panel.top() + 0.5),
                        pos2(panel.right(), panel.top() + 0.5),
                    ],
                    Stroke::new(1.0, DIVIDER),
                );
                let _ = ui.allocate_exact_size(panel.size(), Sense::hover());

                let mut toggle_play = false;
                let mut seek_to: Option<Duration> = None;
                let mut toggle_mute = false;
                let mut new_volume: Option<f64> = None;
                let mut step_file: Option<isize> = None;
                let mut toggle_pip = false;
                let mut toggle_fullscreen = false;
                let mut toggle_audio_drawer = false;
                let mut queue_act: Option<super::super::audio_queue::Action> = None;
                let mut open_popover: Option<(MediaPopoverKind, Rect)> = None;

                let session_summary = self.videos[p].as_ref().map(|v| {
                    (
                        v.audio,
                        v.missing_engine,
                        v.in_pip(),
                        v.path.clone(),
                        v.last_status.clone(),
                    )
                });

                let pad_x = 16.0;
                let content_left = panel.left() + pad_x;
                let content_right = (panel.right() - pad_x).max(content_left + 120.0);
                // Exact vertical geometry inside the 86 pt bar (zero wrapping, zero top clip,
                // generous 16 pt bottom margin + inner icon padding above the Windows taskbar):
                //   top..+12  : 12 pt clear headroom below the live video child HWND
                //   +12..+34  : 22 pt Tier 1 (scrubber + elapsed/total timestamps)
                //   +34..+40  :  6 pt clean gutter (also hosts hover timestamp pill)
                //   +40..+70  : 30 pt Tier 2 (unified single control row)
                //   +70..+86  : 16 pt bottom breathing room above taskbar
                let tier1 = Rect::from_min_max(
                    pos2(content_left, panel.top() + 12.0),
                    pos2(content_right, panel.top() + 34.0),
                );
                let tier2 = Rect::from_min_max(
                    pos2(content_left, panel.top() + 40.0),
                    pos2(content_right, panel.top() + 70.0),
                );

                // ── TIER 1 (22 px): Tabular Elapsed · Razor-Thin Hairline Scrubber · Total / Remaining ──
                if let Some((is_audio, _, _, ref media_path, Some(ref status))) = session_summary {
                    let bookmarks = self.preferences.bookmarks_for(media_path).to_vec();
                    let show_rem = self.media_show_remaining;
                    let mut flip_rem = false;

                    let left_text = transport_time(status.position.as_secs());
                    let end_secs = status.duration.unwrap_or_default().as_secs();
                    let right_text = if status.duration.is_some() && end_secs > 0 {
                        if show_rem {
                            let rem = end_secs.saturating_sub(status.position.as_secs());
                            format!("−{}", transport_time(rem))
                        } else {
                            transport_time(end_secs)
                        }
                    } else {
                        "--:--".to_owned()
                    };

                    let font = FontId::monospace(11.0);
                    let left_galley =
                        ui.painter()
                            .layout_no_wrap(left_text, font.clone(), TEXT_PRIMARY);
                    let right_galley =
                        ui.painter()
                            .layout_no_wrap(right_text, font, TEXT_SECONDARY);
                    let left_w = left_galley.size().x.max(38.0);
                    let right_w = right_galley.size().x.max(40.0);
                    let gap = 10.0;

                    let left_pos =
                        pos2(tier1.left(), tier1.center().y - left_galley.size().y * 0.5);
                    ui.painter().galley(left_pos, left_galley, TEXT_PRIMARY);

                    let right_rect = Rect::from_min_max(
                        pos2(
                            (tier1.right() - right_w - 4.0).max(tier1.left() + left_w + 48.0),
                            tier1.top(),
                        ),
                        tier1.max,
                    );
                    let right_resp = ui
                        .interact(
                            right_rect,
                            ui.id().with("windowed-media-time-toggle"),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Click to toggle remaining / total time");
                    let right_color = if right_resp.hovered() {
                        TEXT_PRIMARY
                    } else {
                        TEXT_SECONDARY
                    };
                    let right_pos = pos2(
                        right_rect.right() - right_galley.size().x,
                        right_rect.center().y - right_galley.size().y * 0.5,
                    );
                    ui.painter().galley(right_pos, right_galley, right_color);
                    if right_resp.clicked() {
                        flip_rem = true;
                    }

                    let scrub_rect = Rect::from_min_max(
                        pos2(tier1.left() + left_w + gap, tier1.top()),
                        pos2(
                            (right_rect.left() - gap).max(tier1.left() + left_w + gap + 48.0),
                            tier1.bottom(),
                        ),
                    );
                    let seek_label = if is_audio { "Seek audio" } else { "Seek" };
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(scrub_rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |ui| {
                            if let Some(target) = hairline_scrubber(
                                ui,
                                "windowed-media-scrubber",
                                seek_label,
                                status,
                                &bookmarks,
                                scrub_rect.width(),
                            ) {
                                seek_to = Some(target);
                            }
                        },
                    );

                    if flip_rem {
                        self.media_show_remaining = !self.media_show_remaining;
                    }
                } else {
                    // Unopened / missing engine / loading placeholder rail
                    let bar = Rect::from_center_size(
                        tier1.center(),
                        vec2((tier1.width() - 8.0).max(16.0), 2.0),
                    );
                    ui.painter().rect_filled(bar, 1.0, BORDER);
                }

                // ── TIER 2 (30 px): Unified Single Control Row (Left · Center · Right) ──
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(tier2)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let is_audio = session_summary.as_ref().is_some_and(|s| s.0);
                        let missing_engine = session_summary.as_ref().is_some_and(|s| s.1);
                        let in_pip = session_summary.as_ref().is_some_and(|s| s.2);
                        let status_opt = session_summary.as_ref().and_then(|s| s.4.as_ref());
                        let opened = status_opt.is_some_and(|s| s.opened);
                        let playing = status_opt.is_some_and(|s| s.playing);

                        let queue_can_prev = is_audio
                            && self.audio_queue.as_ref().is_some_and(|q| {
                                q.can_step(super::super::audio_queue::Action::Previous)
                            });
                        let queue_can_next = is_audio
                            && self.audio_queue.as_ref().is_some_and(|q| {
                                q.can_step(super::super::audio_queue::Action::Next)
                            });
                        let can_prev = queue_can_prev || self.nav.files.len() > 1;
                        let can_next = queue_can_next || self.nav.files.len() > 1;

                        if media_icon_button(
                            ui,
                            can_prev,
                            Icon::StepBack,
                            if is_audio {
                                "Previous track"
                            } else {
                                "Previous file"
                            },
                            "PageUp",
                            false,
                            false,
                            30.0,
                            13.5,
                        )
                        .clicked()
                        {
                            step_file = Some(-1);
                        }

                        let (play_icon, play_label) = match (is_audio, playing) {
                            (true, true) => (Icon::Pause, "Pause audio"),
                            (true, false) => (Icon::Play, "Play audio"),
                            (false, true) => (Icon::Pause, "Pause video"),
                            (false, false) => (Icon::Play, "Play video"),
                        };
                        if media_icon_button(
                            ui, opened, play_icon, play_label, "Space", false, false, 34.0, 16.0,
                        )
                        .clicked()
                        {
                            toggle_play = true;
                        }

                        if media_icon_button(
                            ui,
                            can_next,
                            Icon::StepForward,
                            if is_audio { "Next track" } else { "Next file" },
                            "PageDown",
                            false,
                            false,
                            30.0,
                            13.5,
                        )
                        .clicked()
                        {
                            step_file = Some(1);
                        }

                        ui.add_space(2.0);

                        let effective_muted =
                            status_opt.map_or(self.media_muted, |s| s.muted || s.compare_muted);
                        let (mute_icon, mute_label) = match (is_audio, effective_muted) {
                            (true, true) => (Icon::Mute, "Unmute audio"),
                            (true, false) => (Icon::Volume, "Mute audio"),
                            (false, true) => (Icon::Mute, "Unmute video"),
                            (false, false) => (Icon::Volume, "Mute video"),
                        };
                        if media_icon_button(
                            ui,
                            opened,
                            mute_icon,
                            mute_label,
                            "M",
                            effective_muted,
                            false,
                            30.0,
                            14.0,
                        )
                        .clicked()
                        {
                            toggle_mute = true;
                        }

                        let mut vol = status_opt
                            .map_or(self.media_volume_percent, |s| s.volume_percent)
                            .round()
                            .clamp(0.0, MAX_VOLUME_PERCENT);
                        let vol_label = if is_audio {
                            "Audio volume"
                        } else {
                            "Video volume"
                        };
                        let (_, vol_changed) = hairline_slider(
                            ui,
                            "windowed-media-volume",
                            vol_label,
                            &mut vol,
                            0.0..=MAX_VOLUME_PERCENT,
                            Some(100.0),
                            88.0,
                            5.0,
                            false,
                            opened,
                        );
                        if vol_changed {
                            new_volume = Some(vol);
                        }
                        ui.label(
                            RichText::new(format!("{vol:.0}%"))
                                .size(11.0)
                                .monospace()
                                .color(if vol > 100.5 { ACCENT } else { TEXT_SECONDARY }),
                        );

                        // Quiet Center Status Micro-Badge (when loop, A-B loop, missing engine, or error active)
                        if missing_engine {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("libmpv-2.dll required")
                                    .size(11.0)
                                    .color(ACCENT),
                            );
                        } else if !self.panes[p].message.is_empty() {
                            ui.add_space(8.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&self.panes[p].message)
                                        .size(10.5)
                                        .color(ACCENT),
                                )
                                .truncate(),
                            );
                        } else if let Some(status) = status_opt {
                            let badge =
                                if let (Some(a), Some(b)) = (status.ab_loop_a, status.ab_loop_b) {
                                    Some(format!(
                                        "A→B {}–{}",
                                        transport_time(a.as_secs()),
                                        transport_time(b.as_secs())
                                    ))
                                } else if let Some(a) = status.ab_loop_a {
                                    Some(format!("Loop A {}…", transport_time(a.as_secs())))
                                } else if status.loop_file {
                                    Some("Loop".to_owned())
                                } else {
                                    None
                                };
                            if let Some(badge_text) = badge
                                && ui.available_width() > 340.0
                            {
                                ui.add_space(8.0);
                                egui::Frame::NONE
                                    .fill(ACCENT_SURFACE)
                                    .stroke(Stroke::new(1.0, ACCENT_HAIRLINE))
                                    .corner_radius(4)
                                    .inner_margin(egui::Margin::symmetric(6, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(badge_text)
                                                .size(10.0)
                                                .monospace()
                                                .color(ACCENT),
                                        );
                                    });
                            }
                        }

                        // Right Cluster (pinned right-to-left so it never wraps onto a 3rd row!)
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;

                            // ── Viewer Panel Toggles (More · Info · Filmstrip · Explorer) ──
                            crate::ui_chrome::menu_toggle(ui, "\u{e712}", "MORE", |ui, more| {
                                let open = self.more_popup_for_media(ui, more);
                                self.media_overlays.in_canvas_more_open = open;
                                open
                            });
                            if panel_toggle(ui, "\u{e946}", "Info", "I / Alt+I", self.info)
                                .clicked()
                            {
                                self.toggle_info();
                            }
                            if panel_toggle(ui, "\u{e8b9}", "Filmstrip", "S", self.filmstrip)
                                .clicked()
                            {
                                self.component_action(
                                    "filmstrip.toggle",
                                    focusview_components::actions::Source::UserInterface,
                                );
                            }
                            if panel_toggle(
                                ui,
                                "\u{e8b7}",
                                "Toggle Explorer",
                                "E / Alt+E",
                                self.explorer,
                            )
                            .clicked()
                                && self.component_access(focusview_components::catalog::EXPLORER)
                            {
                                self.explorer = !self.explorer;
                            }

                            separator(ui);

                            // ── Media-Specific Vector Controls ──
                            let active_pop = self.media_overlays.popover.kind;
                            let rate = status_opt.map_or(self.media_rate, |s| s.rate);

                            if !is_audio {
                                if action(
                                    ui,
                                    true,
                                    "\u{e740}",
                                    "Toggle full screen",
                                    "F / F11",
                                    self.fullscreen,
                                )
                                .clicked()
                                {
                                    toggle_fullscreen = true;
                                }

                                if active_pane == Pane::Primary
                                    && !self.nav.compare
                                    && media_icon_button(
                                        ui,
                                        opened,
                                        Icon::Pip,
                                        "Picture-in-Picture",
                                        "",
                                        in_pip,
                                        false,
                                        30.0,
                                        14.0,
                                    )
                                    .clicked()
                                {
                                    toggle_pip = true;
                                }
                            } else {
                                // Audio mode: Shuffle · Repeat · Up Next Queue drawer toggle
                                let can_shuffle = self
                                    .audio_queue
                                    .as_ref()
                                    .is_some_and(|q| q.can_shuffle_upcoming());
                                if media_icon_button(
                                    ui,
                                    can_shuffle,
                                    Icon::Shuffle,
                                    "Shuffle upcoming tracks",
                                    "",
                                    false,
                                    false,
                                    30.0,
                                    13.5,
                                )
                                .clicked()
                                {
                                    queue_act =
                                        Some(super::super::audio_queue::Action::ShuffleUpcoming);
                                }

                                let rep = self
                                    .audio_queue
                                    .as_ref()
                                    .map_or(Repeat::Off, |q| q.repeat_mode());
                                let rep_icon = if rep == Repeat::One {
                                    Icon::RepeatOne
                                } else {
                                    Icon::Repeat
                                };
                                if media_icon_button(
                                    ui,
                                    self.audio_queue.is_some(),
                                    rep_icon,
                                    rep.label(),
                                    "",
                                    rep != Repeat::Off,
                                    rep != Repeat::Off,
                                    30.0,
                                    13.5,
                                )
                                .clicked()
                                {
                                    queue_act =
                                        Some(super::super::audio_queue::Action::CycleRepeat);
                                }

                                if media_icon_button(
                                    ui,
                                    true,
                                    Icon::QueueList,
                                    "Up Next queue",
                                    "",
                                    self.audio_drawer_open,
                                    self.audio_queue.is_some(),
                                    30.0,
                                    13.5,
                                )
                                .clicked()
                                {
                                    toggle_audio_drawer = true;
                                }
                            }

                            // Effects & Sync Popover trigger (Audio EQ / Night mode / Video Adjust)
                            let fx_active = status_opt.is_some_and(|s| {
                                !s.equalizer.is_flat()
                                    || s.normalize_loudness
                                    || !s.video_adjustments.is_default()
                                    || s.audio_delay_ms != 0
                            });
                            let fx_open =
                                matches!(active_pop, Some(MediaPopoverKind::EffectsAndSync { .. }));
                            let fx_btn = media_icon_button(
                                ui,
                                opened,
                                Icon::Sliders,
                                if is_audio {
                                    "Equalizer & audio effects"
                                } else {
                                    "Equalizer, sync & video adjustments"
                                },
                                "",
                                fx_open,
                                fx_active,
                                30.0,
                                14.0,
                            );
                            if fx_btn.clicked() {
                                open_popover = Some((
                                    MediaPopoverKind::EffectsAndSync {
                                        tab: EffectsTab::Audio,
                                    },
                                    fx_btn.rect,
                                ));
                            }

                            // Subtitles (CC) Popover trigger (video only)
                            if !is_audio {
                                let cc_active = status_opt.is_some_and(|s| {
                                    s.selected_subtitle != SubtitleChoice::Off
                                        || s.sub_delay_ms != 0
                                });
                                let cc_open =
                                    matches!(active_pop, Some(MediaPopoverKind::Subtitles));
                                let cc_btn = media_icon_button(
                                    ui,
                                    opened,
                                    Icon::Subtitles,
                                    "Subtitles & sync",
                                    "",
                                    cc_open,
                                    cc_active,
                                    30.0,
                                    14.5,
                                );
                                if cc_btn.clicked() {
                                    open_popover = Some((MediaPopoverKind::Subtitles, cc_btn.rect));
                                }
                            }

                            // Borderless `1×` Speed & Playback Popover trigger
                            let rate_non_unit = (rate - 1.0).abs() > 0.01;
                            let speed_open =
                                matches!(active_pop, Some(MediaPopoverKind::SpeedAndPlayback));
                            let speed_text = format_rate_badge(rate);
                            let speed_btn = ui.add_sized(
                                vec2(36.0, 28.0),
                                egui::Button::new(
                                    RichText::new(&speed_text).size(11.5).strong().color(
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
                            speed_btn.ctx.accesskit_node_builder(speed_btn.id, |node| {
                                node.set_role(egui::accesskit::Role::Button);
                                node.set_label("Playback speed");
                                node.set_value(speed_text.as_str());
                            });
                            let speed_btn =
                                speed_btn.on_hover_text("Playback speed, loop & chapters ([ / ])");
                            if speed_btn.clicked() {
                                open_popover =
                                    Some((MediaPopoverKind::SpeedAndPlayback, speed_btn.rect));
                            }
                        });
                    },
                );

                // ── Dispatch deferred UI actions cleanly ──
                let ctx = ui.ctx().clone();
                if toggle_play
                    && let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref())
                {
                    engine.toggle_pause();
                }
                if let Some(target) = seek_to
                    && let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref())
                {
                    engine.seek(target);
                }
                if toggle_mute
                    && let Some(v) = &self.videos[p]
                    && let Some(engine) = &v.engine
                {
                    let next_m = !v.last_status.as_ref().map_or(self.media_muted, |s| s.muted);
                    self.media_muted = next_m;
                    engine.set_muted(next_m);
                    self.show_media_osd(
                        if next_m {
                            "Muted".to_owned()
                        } else {
                            format!("Volume {:.0}%", self.media_volume_percent)
                        },
                        &ctx,
                    );
                }
                if let Some(vol) = new_volume {
                    self.media_volume_percent = vol;
                    if let Some(engine) = self.videos[p].as_ref().and_then(|v| v.engine.as_ref()) {
                        engine.set_volume_percent(vol);
                    }
                }
                if let Some(step) = step_file {
                    self.step_media_file(step);
                }
                if toggle_audio_drawer {
                    self.audio_drawer_open = !self.audio_drawer_open;
                }
                if let Some(act) = queue_act {
                    self.audio_queue_action(act);
                }
                if let Some((kind, anchor_rect)) = open_popover {
                    self.media_overlays.toggle_popover(kind, Some(anchor_rect));
                }
                if toggle_fullscreen {
                    self.toggle_fullscreen(&ctx);
                }
                if toggle_pip
                    && let Some(video) = &mut self.videos[p]
                    && let Some(host) = &mut video.video_host
                {
                    if host.is_in_pip() {
                        host.exit_pip();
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
            });
    }

    /// Renders media stage content inside `bounds` (Missing Media Engine install card,
    /// Audio Hero card + Up Next drawer, Picture-in-Picture status card, Error card, or
    /// black video backdrop with right-click owned context menu, double-click fullscreen & wheel volume).
    pub(in crate::viewer) fn paint_media_stage(
        &mut self,
        ui: &mut Ui,
        pane: Pane,
        bounds: Rect,
    ) -> bool {
        let i = pane.index();
        let Some(has_media) = self.videos[i].as_ref().map(|v| {
            (
                v.audio,
                v.missing_engine,
                v.in_pip(),
                v.path.clone(),
                v.has_error(),
            )
        }) else {
            return false;
        };
        let (is_audio, missing_engine, in_pip, media_path, has_error) = has_media;

        ui.painter().with_clip_rect(bounds).rect_filled(
            bounds,
            0.,
            if is_audio { BG } else { Color32::BLACK },
        );

        if missing_engine {
            self.render_missing_media_engine_prompt(ui, bounds, &media_path);
            return true;
        }

        if has_error {
            let err_msg = if !self.panes[i].message.is_empty() {
                self.panes[i].message.clone()
            } else {
                self.videos[i]
                    .as_ref()
                    .and_then(|v| v.error.clone())
                    .unwrap_or_else(|| "Media file could not be played.".into())
            };
            self.render_media_error_card(ui, pane, bounds, is_audio, &err_msg);
            return true;
        }

        if is_audio {
            self.render_audio_stage_card(ui, pane, i, bounds);
            return true;
        }

        // Video stage interaction (receives mouse move/click/double-click/right-click/wheel
        // directly because the docked child HWND has WS_DISABLED + HTTRANSPARENT!).
        let response = ui.interact(bounds, Self::image_pane_id(pane), Sense::click());
        self.accessible_pane(&response, pane);

        if response.secondary_clicked() {
            let pt = response
                .interact_pointer_pos()
                .unwrap_or_else(|| bounds.center());
            self.open_media_context_menu(ui.ctx(), pane, media_path.clone(), pt);
        } else if response.has_focus()
            && ui
                .ctx()
                .input_mut(|inp| inp.consume_key(Modifiers::SHIFT, Key::F10))
        {
            self.open_media_context_menu(ui.ctx(), pane, media_path.clone(), bounds.center());
        }

        if response.clicked() {
            self.nav.activate(pane);
            if self.media_overlays.any_interactive_open() {
                self.media_overlays.close_interactive();
            }
        }
        if response.double_clicked() {
            self.toggle_fullscreen(ui.ctx());
        }

        // Mouse wheel over video adjusts volume in clean ±5% steps (unless wheel_navigates without Ctrl).
        if response.hovered() {
            let ctx = ui.ctx().clone();
            let scroll_y = ctx.input(|inp| {
                if self.preferences.wheel_navigates && !inp.modifiers.ctrl {
                    0.0
                } else {
                    inp.smooth_scroll_delta.y
                }
            });
            if scroll_y.abs() > 0.5
                && let Some(video) = &self.videos[i]
                && let (Some(engine), Some(status)) = (&video.engine, &video.last_status)
            {
                let step = if scroll_y > 0.0 { 5.0 } else { -5.0 };
                let next_vol =
                    (status.volume_percent.round() + step).clamp(0.0, MAX_VOLUME_PERCENT);
                self.media_volume_percent = next_vol;
                engine.set_volume_percent(next_vol);
                self.show_media_osd(format!("Volume {next_vol:.0}%"), &ctx);
            } else if self.preferences.wheel_navigates {
                let (step, _) = self.stage_wheel(&response);
                if step != 0 {
                    self.nav.activate(pane);
                    self.move_active(step);
                }
            }
        }

        if in_pip {
            self.render_pip_placeholder_card(ui, i, bounds);
        } else if self.panes[i].loading {
            ui.painter().with_clip_rect(bounds).text(
                bounds.center(),
                Align2::CENTER_CENTER,
                "OPENING VIDEO…",
                FontId::proportional(13.),
                QUIET,
            );
        }

        if self.nav.compare && self.nav.active == pane {
            ui.painter().with_clip_rect(bounds).rect_stroke(
                bounds,
                0.,
                Stroke::new(1., Color32::from_gray(142)),
                egui::StrokeKind::Inside,
            );
        }
        true
    }

    fn render_missing_media_engine_prompt(&mut self, ui: &mut Ui, bounds: Rect, path: &Path) {
        let status = self.components.media_status();
        let disabled_by_user = status.is_installed() && !self.preferences.media_playback_enabled;
        let picker_open = self.components.media_picker_open();
        let card_w = (bounds.width() - 32.).clamp(200., 500.);
        let mut do_enable = false;
        let mut do_download = false;
        let mut do_locate = false;
        let mut do_open_settings = false;

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(bounds)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                ui.add_space(((bounds.height() - 210.) * 0.5).max(16.));
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1., DIVIDER))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        ui.set_max_width(card_w);
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.;
                            ui.label(
                                RichText::new(if disabled_by_user {
                                    "MEDIA PLAYBACK OFF"
                                } else {
                                    "MEDIA PLAYBACK ADD-ON REQUIRED"
                                })
                                .size(11.)
                                .extra_letter_spacing(1.2)
                                .color(ACCENT)
                                .strong(),
                            );
                            ui.label(
                                RichText::new(if disabled_by_user {
                                    "Media Playback is currently turned off"
                                } else {
                                    "Install Media Playback to open video & audio"
                                })
                                .size(15.)
                                .strong()
                                .color(CREAM),
                            );
                            let fname = path.file_name().unwrap_or_default().to_string_lossy();
                            crate::ui_fonts::request(ui.ctx(), &fname);
                            ui.label(
                                RichText::new(if disabled_by_user {
                                    format!(
                                        "Selected file: {fname}\nTurn Media Playback back on to play videos, audio, and show Video/Audio filters in Explorer."
                                    )
                                } else {
                                    format!(
                                        "Selected file: {fname}\nFocusView stays lightweight by loading the optional Media Playback add-on only when needed."
                                    )
                                })
                                .size(11.5)
                                .color(QUIET),
                            );

                            if !disabled_by_user {
                                match &status {
                                    MediaEngineStatus::Installing { progress, stage } => {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            let msg = match progress {
                                                Some(p) => format!("{stage} ({:.0}%)", p * 100.),
                                                None => stage.clone(),
                                            };
                                            ui.label(msg);
                                        });
                                    }
                                    MediaEngineStatus::Error(err) => {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(err).size(10.5).color(ACCENT),
                                            )
                                            .wrap(),
                                        );
                                    }
                                    _ => {}
                                }
                            }

                            ui.add_space(4.);
                            ui.horizontal_wrapped(|ui| {
                                if disabled_by_user {
                                    if ui.button("Enable Media Playback").clicked() {
                                        do_enable = true;
                                    }
                                } else {
                                    let can_click = !status.is_installing() && !picker_open;
                                    if ui
                                        .add_enabled(
                                            can_click,
                                            egui::Button::new("Install Media Engine"),
                                        )
                                        .clicked()
                                    {
                                        do_download = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            can_click,
                                            egui::Button::new("Locate DLL…"),
                                        )
                                        .clicked()
                                    {
                                        do_locate = true;
                                    }
                                }
                                if ui.button("Settings → Components").clicked() {
                                    do_open_settings = true;
                                }
                            });
                        });
                    });
            },
        );

        if do_enable {
            self.preferences.media_playback_enabled = true;
            self.handle_media_playback_toggled(ui.ctx());
        }
        if do_download {
            self.preferences.media_playback_enabled = true;
            if focusview_media::PUBLISHED_RELEASE.is_some() {
                self.components.start_media_download(ui.ctx());
            } else {
                self.components.open_local_libmpv_picker(ui.ctx());
            }
        }
        if do_locate {
            self.components.open_local_libmpv_picker(ui.ctx());
        }
        if do_open_settings {
            self.open_settings_window(ui.ctx(), settings_window::Page::Components);
        }
    }

    fn render_media_error_card(
        &mut self,
        ui: &mut Ui,
        pane: Pane,
        bounds: Rect,
        is_audio: bool,
        error: &str,
    ) {
        let card_w = (bounds.width() - 32.).clamp(160., 520.);
        let mut retry = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(bounds)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                ui.add_space(((bounds.height() - 160.) * 0.5).max(16.));
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1., DIVIDER))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::same(18))
                    .show(ui, |ui| {
                        ui.set_max_width(card_w);
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.;
                            ui.label(
                                RichText::new(if is_audio {
                                    "AUDIO UNAVAILABLE"
                                } else {
                                    "VIDEO UNAVAILABLE"
                                })
                                .size(12.)
                                .strong()
                                .color(CREAM),
                            );
                            crate::ui_accessibility::announce(
                                ui.add(
                                    egui::Label::new(RichText::new(error).size(11.).color(ACCENT))
                                        .wrap(),
                                ),
                            );
                            if ui.button("Retry (F5)").clicked() {
                                retry = true;
                            }
                        });
                    });
            },
        );
        if retry {
            self.nav.activate(pane);
            self.retry_failed_media();
        }
    }

    fn render_pip_placeholder_card(&mut self, ui: &mut Ui, pane_idx: usize, bounds: Rect) {
        let mut exit_pip = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(bounds)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                ui.add_space(((bounds.height() - 130.) * 0.5).max(16.));
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1., DIVIDER))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::same(18))
                    .show(ui, |ui| {
                        ui.set_max_width((bounds.width() - 32.).clamp(160., 380.));
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.;
                            ui.label(
                                RichText::new("PICTURE-IN-PICTURE ACTIVE")
                                    .size(11.)
                                    .extra_letter_spacing(1.1)
                                    .color(ACCENT)
                                    .strong(),
                            );
                            ui.label(
                                RichText::new(
                                    "Video is playing in the floating Picture-in-Picture window.",
                                )
                                .size(11.5)
                                .color(QUIET),
                            );
                            if ui.button("Return video to viewer").clicked() {
                                exit_pip = true;
                            }
                        });
                    });
            },
        );
        if exit_pip
            && let Some(host) = self.videos[pane_idx]
                .as_mut()
                .and_then(|v| v.video_host.as_mut())
        {
            host.exit_pip();
            ui.ctx().request_repaint();
        }
    }

    /// Centered warm-obsidian Album-Art Hero Card (always keeps album art visible whenever
    /// `bounds.height() >= 360.0`) paired with a sleek borderless right-side Up Next drawer.
    fn render_audio_stage_card(&mut self, ui: &mut Ui, pane: Pane, pane_idx: usize, bounds: Rect) {
        use super::super::audio_queue::Action;
        let session_controls = self.audio_session_controls();
        let mut queue_action: Option<Action> = None;

        let show_drawer = self.audio_drawer_open && bounds.width() >= 540.0;
        let drawer_w = if show_drawer {
            (bounds.width() * 0.30).clamp(256.0, 312.0)
        } else {
            0.0
        };
        let hero_bounds = Rect::from_min_max(
            bounds.min,
            pos2(
                (bounds.right() - drawer_w).max(bounds.left() + 120.0),
                bounds.bottom(),
            ),
        );

        // Background right-click interaction on the audio hero stage
        let stage_resp = ui.interact(hero_bounds, Self::image_pane_id(pane), Sense::click());
        self.accessible_pane(&stage_resp, pane);
        if let Some(path) = self.videos[pane_idx].as_ref().map(|v| v.path.clone())
            && stage_resp.secondary_clicked()
        {
            let pt = stage_resp
                .interact_pointer_pos()
                .unwrap_or_else(|| hero_bounds.center());
            self.open_media_context_menu(ui.ctx(), pane, path, pt);
        }

        // ── 1. Centered Warm-Obsidian Album-Art Hero Card ──
        if let Some(audio) = self.videos[pane_idx].as_ref() {
            let status = audio.last_status.as_ref();
            let fallback = audio
                .path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let tags = status.map(|s| &s.tags);
            let title = tags
                .filter(|t| !t.title.is_empty())
                .map(|t| t.title.clone())
                .or_else(|| {
                    status
                        .filter(|s| !s.media_title.is_empty())
                        .map(|s| s.media_title.clone())
                })
                .unwrap_or(fallback);
            crate::ui_fonts::request(ui.ctx(), &title);

            let artist = tags.map(|t| t.artist.clone()).unwrap_or_default();
            let album = tags.map(|t| t.album.clone()).unwrap_or_default();
            let year = tags.map(|t| t.year.clone()).unwrap_or_default();
            let artwork = audio.artwork.clone();

            let ext = audio
                .path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_uppercase();
            let mut tech = Vec::with_capacity(5);
            if let Some(s) = status {
                if !s.audio_codec.is_empty() {
                    tech.push(s.audio_codec.to_uppercase());
                } else if !ext.is_empty() {
                    tech.push(ext);
                }
                let sr = format_sample_rate_compact(s.audio_sample_rate);
                if !sr.is_empty() {
                    tech.push(sr);
                }
                if s.audio_channels > 0 {
                    tech.push(format!("{} ch", s.audio_channels));
                }
                if let Some(bps) = s.audio_bitrate_bps.filter(|&b| b > 0) {
                    if bps >= 1_000_000 {
                        tech.push(format!("{:.2} Mbps", bps as f64 / 1_000_000.0));
                    } else {
                        tech.push(format!("{} kbps", (bps / 1_000).max(1)));
                    }
                }
            } else if !ext.is_empty() {
                tech.push(ext);
            }

            let show_art = bounds.height() >= 360.0;
            let card_w = (hero_bounds.width() - 40.0).clamp(200.0, 420.0);
            let art_side = (bounds.height() * 0.34)
                .clamp(112.0, 204.0)
                .min(card_w - 40.0);
            let est_h = if show_art { art_side + 158.0 } else { 148.0 };

            let mut toggle_drawer = false;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(hero_bounds)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
                |ui| {
                    let top_pad = ((hero_bounds.height() - est_h) * 0.45).max(14.0);
                    ui.add_space(top_pad);
                    egui::Frame::NONE
                        .fill(PANEL)
                        .stroke(Stroke::new(1.0, MENU_BORDER))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(24, 20))
                        .show(ui, |ui| {
                            ui.set_width(card_w);
                            ui.set_max_width(card_w);
                            ui.vertical_centered(|ui| {
                                ui.spacing_mut().item_spacing.y = 7.0;

                                if show_art {
                                    if let Some(art) = &artwork {
                                        let sz = art.size_vec2();
                                        let fit = sz * (art_side / sz.x.max(sz.y).max(1.0));
                                        let (img_rect, _) =
                                            ui.allocate_exact_size(fit, Sense::hover());
                                        ui.painter().image(
                                            art.id(),
                                            img_rect,
                                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                            Color32::WHITE,
                                        );
                                        ui.painter().rect_stroke(
                                            img_rect,
                                            6.0,
                                            Stroke::new(1.0, BORDER),
                                            egui::StrokeKind::Inside,
                                        );
                                    } else {
                                        let (disc, _) = ui.allocate_exact_size(
                                            vec2(art_side, art_side),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect(
                                            disc,
                                            8.0,
                                            BG,
                                            Stroke::new(1.0, BORDER),
                                            egui::StrokeKind::Inside,
                                        );
                                        let c = disc.center();
                                        for r_factor in [0.36, 0.25, 0.15] {
                                            ui.painter().circle_stroke(
                                                c,
                                                art_side * r_factor,
                                                Stroke::new(1.0, BORDER),
                                            );
                                        }
                                        ui.painter().circle_filled(c, art_side * 0.055, ACCENT);
                                        ui.painter().circle_filled(c, art_side * 0.02, BG);
                                    }
                                    ui.add_space(4.0);
                                }

                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&title)
                                            .size(18.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&title);

                                let subtitle =
                                    match (artist.is_empty(), album.is_empty(), year.is_empty()) {
                                        (false, false, false) => {
                                            format!("{artist} — {album} ({year})")
                                        }
                                        (false, false, true) => format!("{artist} — {album}"),
                                        (false, true, _) => artist,
                                        (true, false, false) => format!("{album} ({year})"),
                                        (true, false, true) => album,
                                        (true, true, _) => String::new(),
                                    };
                                if !subtitle.is_empty() {
                                    crate::ui_fonts::request(ui.ctx(), &subtitle);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&subtitle)
                                                .size(12.5)
                                                .color(TEXT_SECONDARY),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&subtitle);
                                }

                                if !tech.is_empty() {
                                    egui::Frame::NONE
                                        .fill(SURFACE)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(4)
                                        .inner_margin(egui::Margin::symmetric(8, 3))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(tech.join(" · "))
                                                    .size(10.0)
                                                    .monospace()
                                                    .color(TEXT_SECONDARY),
                                            );
                                        });
                                }

                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if let Some(queue) = &self.audio_queue {
                                        let (pos, total) = queue.position();
                                        let btn_lbl = if self.audio_drawer_open {
                                            format!("Up Next · {pos}/{total}")
                                        } else {
                                            format!("Show Up Next · {pos}/{total}")
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(btn_lbl)
                                                        .size(11.0)
                                                        .color(TEXT_PRIMARY),
                                                )
                                                .fill(ACCENT_SURFACE)
                                                .stroke(Stroke::new(1.0, ACCENT_HAIRLINE))
                                                .corner_radius(4),
                                            )
                                            .clicked()
                                        {
                                            toggle_drawer = true;
                                        }
                                    } else {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Play folder queue")
                                                        .size(11.0)
                                                        .color(TEXT_PRIMARY),
                                                )
                                                .fill(SURFACE)
                                                .stroke(Stroke::new(1.0, BORDER))
                                                .corner_radius(4),
                                            )
                                            .clicked()
                                        {
                                            queue_action = Some(Action::Start);
                                        }
                                        if session_controls.1
                                            && ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Resume saved")
                                                            .size(11.0)
                                                            .color(TEXT_SECONDARY),
                                                    )
                                                    .fill(SURFACE)
                                                    .stroke(Stroke::new(1.0, BORDER))
                                                    .corner_radius(4),
                                                )
                                                .clicked()
                                        {
                                            queue_action = Some(Action::ResumeSession);
                                        }
                                    }
                                });
                            });
                        });
                },
            );
            if toggle_drawer {
                self.audio_drawer_open = !self.audio_drawer_open;
            }
        }

        // ── 2. Sleek Borderless Right-Side Up Next / Folder Queue Drawer ──
        if show_drawer {
            let drawer_rect =
                Rect::from_min_max(pos2(bounds.right() - drawer_w, bounds.top()), bounds.max);
            ui.painter().rect_filled(drawer_rect, 0.0, PANEL);
            ui.painter().vline(
                drawer_rect.left(),
                drawer_rect.y_range(),
                Stroke::new(1.0, BORDER),
            );

            let mut close_drawer = false;
            ui.scope_builder(egui::UiBuilder::new().max_rect(drawer_rect), |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        let (writable, saved) = session_controls;

                        // Drawer Header: UP NEXT + count + Save / Resume / Forget / Close icons
                        ui.horizontal(|ui| {
                            crate::ui_chrome::section_heading(ui, "UP NEXT");
                            if let Some(q) = &self.audio_queue {
                                let (pos, total) = q.position();
                                ui.label(
                                    RichText::new(format!("{pos}/{total}"))
                                        .size(10.5)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    if media_icon_button(
                                        ui,
                                        true,
                                        Icon::Close,
                                        "Close queue drawer",
                                        "",
                                        false,
                                        false,
                                        24.0,
                                        10.5,
                                    )
                                    .clicked()
                                    {
                                        close_drawer = true;
                                    }
                                    if saved
                                        && media_icon_button(
                                            ui,
                                            writable,
                                            Icon::Trash,
                                            "Forget saved session",
                                            "",
                                            false,
                                            false,
                                            24.0,
                                            12.0,
                                        )
                                        .clicked()
                                    {
                                        queue_action = Some(Action::ForgetSession);
                                    }
                                    if saved
                                        && media_icon_button(
                                            ui,
                                            true,
                                            Icon::Refresh,
                                            "Resume saved session",
                                            "",
                                            false,
                                            false,
                                            24.0,
                                            12.0,
                                        )
                                        .clicked()
                                    {
                                        queue_action = Some(Action::ResumeSession);
                                    }
                                    if media_icon_button(
                                        ui,
                                        writable && self.audio_queue.is_some(),
                                        Icon::Save,
                                        "Save queue session",
                                        "",
                                        false,
                                        false,
                                        24.0,
                                        12.0,
                                    )
                                    .clicked()
                                    {
                                        queue_action = Some(Action::SaveSession);
                                    }
                                },
                            );
                        });

                        ui.painter().hline(
                            ui.max_rect().x_range(),
                            ui.cursor().top(),
                            Stroke::new(1.0, BORDER),
                        );

                        if let Some(queue) = &self.audio_queue {
                            if let Some(act) = queue.drawer_body(ui, drawer_rect.height() - 56.0) {
                                queue_action = Some(act);
                            }
                        } else {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("Queue all audio tracks in the current folder.")
                                    .size(11.5)
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_space(6.0);
                            if ui.button("Start folder queue").clicked() {
                                queue_action = Some(Action::Start);
                            }
                            if saved && ui.button("Resume saved session").clicked() {
                                queue_action = Some(Action::ResumeSession);
                            }
                        }
                    });
            });

            if close_drawer {
                self.audio_drawer_open = false;
            }
        }

        if let Some(act) = queue_action {
            self.audio_queue_action(act);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_accesskit_actions_and_150_percent_volume_dispatch_commands() {
        use egui::accesskit::{Action, ActionData, ActionRequest, Role, TreeId};
        let ctx = egui::Context::default();
        Viewer::set_theme(&ctx);
        ctx.enable_accesskit();
        let status = MediaStatus {
            kind: focusview_media::MediaKind::Audio,
            opened: true,
            playing: true,
            seekable: true,
            duration: Some(Duration::from_secs(20)),
            position: Duration::from_secs(1),
            volume_percent: 100.0,
            ..Default::default()
        };
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(600., 200.));
        let draw = |events| {
            let mut commands = Vec::new();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| seek_and_volume_transport(ui, &status, true, |cmd| commands.push(cmd)),
            );
            out.textures_delta.clear();
            (out, commands)
        };
        draw(vec![]);
        let (out, _) = draw(vec![]);
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        let find = |label| {
            nodes
                .iter()
                .find(|(_, n)| n.label() == Some(label))
                .unwrap_or_else(|| panic!("missing node {label}"))
        };
        let (play, button) = find("Pause audio");
        assert_eq!(button.role(), Role::Button);
        let (seek, slider) = find("Seek audio");
        assert_eq!(slider.role(), Role::Slider);
        let (volume, _) = find("Audio volume");
        let (mute, _) = find("Mute audio");
        let request = |target, action, data| {
            egui::Event::AccessKitActionRequest(ActionRequest {
                action,
                target_node: target,
                target_tree: TreeId::ROOT,
                data,
            })
        };
        let (_, commands) = draw(vec![request(*play, Action::Click, None)]);
        assert_eq!(commands, [TransportCommand::Pause]);
        let (_, commands) = draw(vec![request(*mute, Action::Click, None)]);
        assert_eq!(commands, [TransportCommand::Mute(true)]);
        let (_, commands) = draw(vec![request(
            *seek,
            Action::SetValue,
            Some(ActionData::NumericValue(8.)),
        )]);
        assert_eq!(commands, [TransportCommand::Seek(Duration::from_secs(8))]);
        let (_, commands) = draw(vec![request(
            *volume,
            Action::SetValue,
            Some(ActionData::NumericValue(135.)),
        )]);
        assert_eq!(commands, [TransportCommand::VolumePercent(135.0)]);
    }

    #[test]
    fn playback_speed_exposes_collapsed_state_with_accessibility_enabled() {
        let ctx = egui::Context::default();
        Viewer::set_theme(&ctx);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert_eq!(speed_picker(ui, 1.), None);
        });
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.unwrap();
        let (_, trigger) = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Playback speed"))
            .expect("playback speed is named");
        assert_eq!(trigger.role(), egui::accesskit::Role::ComboBox);
        assert_eq!(trigger.value(), Some("1×"));
        assert_eq!(trigger.is_expanded(), Some(false));
    }
}
