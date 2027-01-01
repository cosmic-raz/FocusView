//! Info composition. Pixel telemetry and background lifetime stay with their separate owners.
use super::*;
#[cfg(test)]
#[path = "viewer_info_tests.rs"]
mod tests;

pub(super) fn resize_grip_id() -> egui::Id {
    egui::Id::new("focusview-image-info-resize")
}

impl Viewer {
    fn info_capture(&self) -> Option<crate::telemetry_runtime::Capture> {
        if !self.info || !self.preferences.histogram {
            return None;
        }
        let pane = self.nav.active;
        let surface = &self.panes[pane.index()];
        let shown = surface.presented.as_ref()?;
        let bitmap = crate::analysis_ui::current::available(
            surface.loading,
            &shown.path,
            self.nav.selected_path(pane).map(PathBuf::as_path),
            shown.analysis_bitmap.as_ref(),
        )?;
        Some(crate::telemetry_runtime::Capture {
            pane: pane.index(),
            generation: self.nav.generations[pane.index()],
            path: shown.path.clone(),
            bitmap: bitmap.clone(),
            orientation: self.orientation.confirmed.get(&shown.path),
        })
    }
    pub(super) fn info_panel(&mut self, ui: &mut Ui) {
        self.telemetry.sync(ui.ctx(), self.info_capture());
        #[cfg(windows)]
        {
            let pane = self.nav.active;
            let surface = &self.panes[pane.index()];
            let capture =
                self.info
                    .then_some(())
                    .and(surface.presented.as_ref())
                    .filter(|shown| {
                        !surface.loading
                            && self.nav.selected_path(pane).is_some_and(|path| {
                                crate::live_folder::same_path(path, &shown.path)
                            })
                    })
                    .map(|shown| crate::metadata_runtime::Capture {
                        pane: pane.index(),
                        generation: self.nav.generations[pane.index()],
                        path: shown.path.clone(),
                        stamp: shown.stamp,
                    })
                    .or_else(|| self.metadata.pending_agent_capture());
            self.metadata.sync(ui.ctx(), capture);
            if let Some(agent_res) = self.metadata.take_agent_edit() {
                match agent_res {
                    Ok((info, prop, initial)) => {
                        self.metadata_edit =
                            Some(crate::metadata_edit_ui::Dialog::new_with_initial_text(
                                info, prop, initial,
                            ));
                        self.agent.status =
                            "Opened metadata editor pre-filled with AI suggestion.".into();
                        ui.ctx().request_repaint();
                    }
                    Err(err) => {
                        self.agent.status =
                            format!("Metadata write unavailable for this file format: {err}");
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        if !self.info {
            return;
        }
        let active_pane = self.nav.active;
        let selected_media_path = self
            .nav
            .selected_path(active_pane)
            .filter(|p| crate::m5_formats::playback(p))
            .cloned();
        let selected_file_bytes = self.nav.selected[active_pane.index()]
            .map(|idx| self.browser.file_facts(idx).bytes)
            .unwrap_or(0);
        let sampled_color = self.current_sample();
        let surface = &self.panes[active_pane.index()];
        let shown = surface.presented.as_ref().filter(|shown| {
            !surface.loading
                && self
                    .nav
                    .selected_path(active_pane)
                    .is_some_and(|p| crate::live_folder::same_path(p, &shown.path))
        });
        let oriented = shown
            .map(|p| self.orientation.confirmed.get(&p.path))
            .unwrap_or_default();
        // Bound the visible dock without replacing the preferred wide size.
        let maximum = crate::ui_chrome::right_dock_width_limit(ui.available_width());
        let minimum = crate::ui_chrome::RIGHT_DOCK_MIN_WIDTH.min(maximum);
        let width = self.preferences.info_width.clamp(minimum, maximum);
        let response = egui::Panel::right("focusview-image-info")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(PANEL).inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 20,
                bottom: 24,
            }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("focusview-info-body")
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 16.;
                        #[cfg(windows)]
                        if render_media_info(
                            ui,
                            active_pane,
                            self.videos[active_pane.index()].as_ref(),
                            self.audio_queue.as_ref(),
                            selected_media_path.as_deref(),
                            selected_file_bytes,
                        ) {
                            return;
                        }
                        #[cfg(not(windows))]
                        if let Some(path) = &selected_media_path {
                            let heading = if crate::m5_formats::audio(path) {
                                "AUDIO INFO"
                            } else {
                                "VIDEO INFO"
                            };
                            crate::ui_chrome::section_heading(ui, heading);
                            info_field(
                                ui,
                                "FILE",
                                &path.file_name().unwrap_or_default().to_string_lossy(),
                                12.,
                            );
                            info_field_with_selection(
                                ui,
                                "PATH",
                                &crate::browser::display_path(path),
                                10.,
                                true,
                            );
                            return;
                        }
                        if self.preferences.histogram {
                            self.telemetry.show(ui);
                        }
                        if self.preferences.color_picker {
                            color_picker::swatch(ui, sampled_color);
                        }
                        crate::ui_chrome::section_heading(ui, "IMAGE INFO");
                        let (rule, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
                        ui.painter().rect_filled(rule, 0., DIVIDER);
                        if let Some(pic) = shown {
                            let fallback = (pic.source_size, ["—"; 3]);
                            #[cfg(windows)]
                            let (dimensions, technical) =
                                self.metadata.summary().unwrap_or(fallback);
                            #[cfg(not(windows))]
                            let (dimensions, technical) = fallback;
                            info_field(
                                ui,
                                "FILE",
                                &pic.path.file_name().unwrap_or_default().to_string_lossy(),
                                12.,
                            );
                            let path = crate::browser::display_path(&pic.path);
                            info_field_with_selection(ui, "PATH", &path, 10., true);
                            let size = if pic.file_bytes > 1_048_576 {
                                format!("{:.1} MB", pic.file_bytes as f64 / 1_048_576.)
                            } else {
                                format!("{:.0} KB", pic.file_bytes as f64 / 1024.)
                            };
                            info_field(ui, "SIZE", &size, 12.);
                            info_field(
                                ui,
                                "DIMENSIONS",
                                &format!("{} × {} px", dimensions[0], dimensions[1]),
                                12.,
                            );
                            for (label, value) in ["H. RESOLUTION", "V. RESOLUTION", "BIT DEPTH"]
                                .into_iter()
                                .zip(technical)
                            {
                                info_field(ui, label, value, 12.);
                            }
                            #[cfg(windows)]
                            self.metadata.show(ui);
                            egui::CollapsingHeader::new("Display details").show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.;
                                ui.label(format!("{} pane", self.nav.active.name()));
                                #[cfg(windows)]
                                ui.label(
                                    RichText::new(crate::m5_display::description())
                                        .size(10.)
                                        .color(QUIET),
                                );
                                ui.label(RichText::new(&pic.description).size(10.).color(QUIET));
                                let [width, height] = oriented.dimensions([
                                    pic.preview_size[0] as u32,
                                    pic.preview_size[1] as u32,
                                ]);
                                ui.label(format!(
                                    "{} · {} × {} px",
                                    surface.detail.label(),
                                    width,
                                    height
                                ));
                                ui.label(
                                    RichText::new(format!("{} · RGBA8", pic.backend.label()))
                                        .size(10.)
                                        .color(QUIET),
                                );
                            });
                        } else {
                            ui.label(if surface.loading {
                                "Loading image…"
                            } else {
                                "No image presented"
                            });
                        }
                        if ui
                            .checkbox(&mut self.preferences.histogram, "RGB HISTOGRAM")
                            .changed()
                        {
                            ui.ctx().request_repaint();
                        }
                    });
            });
        self.resize_info_dock(ui, response.response.rect, width, minimum, maximum);
        #[cfg(windows)]
        if let Some((info, property)) = self.metadata.take_edit() {
            match crate::metadata_edit_ui::Dialog::new(info, property) {
                Ok(dialog) => self.metadata_edit = Some(dialog),
                Err(error) => self.global_message = error,
            }
        }
    }

    fn resize_info_dock(&mut self, ui: &mut Ui, bounds: Rect, width: f32, min: f32, max: f32) {
        ui.painter()
            .vline(bounds.left(), bounds.y_range(), Stroke::new(1., DIVIDER));
        let grip_bounds = Rect::from_min_size(bounds.min, vec2(10., bounds.height()));
        let grip = ui.interact(grip_bounds, resize_grip_id(), Sense::click_and_drag());
        if let Some(width) = self.resized_panel_width(
            grip,
            width,
            min..=max,
            -1.,
            "Resize image information panel",
        ) {
            self.preferences.info_width = width;
        }
    }
}

#[cfg(windows)]
fn render_media_info(
    ui: &mut Ui,
    pane: Pane,
    session: Option<&motion::VideoSession>,
    audio_queue: Option<&audio_queue::Queue>,
    selected_media_path: Option<&Path>,
    fallback_bytes: u64,
) -> bool {
    let Some(path) = session.map(|s| s.path.as_path()).or(selected_media_path) else {
        return false;
    };
    let is_audio = session.map_or_else(|| crate::m5_formats::audio(path), |s| s.audio);
    crate::ui_chrome::section_heading(ui, if is_audio { "AUDIO INFO" } else { "VIDEO INFO" });
    let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().rect_filled(rule, 0., DIVIDER);

    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    crate::ui_fonts::request(ui.ctx(), &file_name);
    info_field(ui, "FILE", &file_name, 12.);
    let display_path = crate::browser::display_path(path);
    crate::ui_fonts::request(ui.ctx(), &display_path);
    info_field_with_selection(ui, "PATH", &display_path, 10., true);

    let status = session.and_then(|s| {
        s.engine
            .as_ref()
            .map(focusview_media::MediaEngine::status)
            .or_else(|| s.last_status.clone())
    });
    let file_bytes = status
        .as_ref()
        .map(|s| s.file_bytes)
        .filter(|&b| b > 0)
        .or_else(|| {
            session
                .and_then(|s| s.facts.map(|f| f.bytes))
                .filter(|&b| b > 0)
        })
        .unwrap_or(fallback_bytes);
    if file_bytes > 0 {
        info_field(ui, "SIZE", &format_media_bytes(file_bytes), 12.);
    }

    if session.is_some_and(|s| s.missing_engine) {
        ui.label(
            RichText::new("Media Engine (libmpv-2.dll) is not installed.")
                .size(11.)
                .color(QUIET),
        );
        return true;
    }

    if let Some(err) = session
        .and_then(|s| s.error.as_deref())
        .or_else(|| status.as_ref().and_then(|s| s.error.as_deref()))
    {
        info_field(ui, "STATUS", err, 11.);
        return true;
    }

    let Some(status) = status.filter(|s| s.opened) else {
        ui.label(if is_audio {
            "Loading audio metadata…"
        } else {
            "Loading video stream…"
        });
        return true;
    };

    if is_audio {
        info_field(ui, "DURATION", &format_media_duration(status.duration), 12.);
        if !status.audio_codec.is_empty() {
            info_field(ui, "AUDIO CODEC", &status.audio_codec.to_uppercase(), 12.);
        }
        if status.audio_sample_rate > 0 || status.audio_channels > 0 {
            let format_text = match (status.audio_sample_rate, status.audio_channels) {
                (sr, ch) if sr > 0 && ch > 0 => format!("{sr} Hz · {ch} ch"),
                (sr, _) if sr > 0 => format!("{sr} Hz"),
                (_, ch) => format!("{ch} ch"),
            };
            info_field(ui, "FORMAT", &format_text, 12.);
        }
        if let Some(bps) = status.audio_bitrate_bps.filter(|&b| b > 0) {
            info_field(ui, "BITRATE", &format_media_bitrate(bps), 12.);
        }
        render_embedded_tags(ui, &status.tags, true);
        if pane == Pane::Primary
            && let Some(queue) = audio_queue
        {
            let (pos, total) = queue.position();
            info_field(
                ui,
                "QUEUE",
                &format!("Track {pos} / {total} · {}", queue.repeat_mode().label()),
                12.,
            );
        }
    } else {
        if status.video_width > 0 && status.video_height > 0 {
            let resolution = match status.video_aspect.filter(|a| *a > 0.05 && a.is_finite()) {
                Some(aspect) => format!(
                    "{} × {} px ({:.2}:1)",
                    status.video_width, status.video_height, aspect
                ),
                None => format!("{} × {} px", status.video_width, status.video_height),
            };
            info_field(ui, "RESOLUTION", &resolution, 12.);
        }
        if let Some(fps) = status.video_fps.filter(|&f| f > 0.5 && f.is_finite()) {
            let fps_text = if (fps - fps.round()).abs() < 0.015 {
                format!("{:.0} fps", fps)
            } else {
                format!("{fps:.2} fps")
            };
            info_field(ui, "FRAME RATE", &fps_text, 12.);
        }
        info_field(ui, "DURATION", &format_media_duration(status.duration), 12.);
        if !status.video_codec.is_empty() {
            let codec_text = match status.video_bitrate_bps.filter(|&b| b > 0) {
                Some(bps) => format!(
                    "{} · {}",
                    status.video_codec.to_uppercase(),
                    format_media_bitrate(bps)
                ),
                None => status.video_codec.to_uppercase(),
            };
            info_field(ui, "VIDEO CODEC", &codec_text, 12.);
        } else if let Some(bps) = status.video_bitrate_bps.filter(|&b| b > 0) {
            info_field(ui, "VIDEO BITRATE", &format_media_bitrate(bps), 12.);
        }
        let hwdec =
            if status.hwdec_current.is_empty() || status.hwdec_current.eq_ignore_ascii_case("no") {
                "Software"
            } else {
                status.hwdec_current.as_str()
            };
        info_field(ui, "HARDWARE DECODER", hwdec, 12.);

        let mut audio_summary = if !status.audio_codec.is_empty() {
            match (status.audio_sample_rate, status.audio_channels) {
                (sr, ch) if sr > 0 && ch > 0 => {
                    format!("{} · {sr} Hz · {ch} ch", status.audio_codec.to_uppercase())
                }
                (sr, _) if sr > 0 => {
                    format!("{} · {sr} Hz", status.audio_codec.to_uppercase())
                }
                _ => status.audio_codec.to_uppercase(),
            }
        } else if status.audio_tracks.is_empty() {
            "None".into()
        } else {
            format!("{} track(s)", status.audio_tracks.len())
        };
        if let Some(bps) = status.audio_bitrate_bps.filter(|&b| b > 0)
            && audio_summary != "None"
        {
            audio_summary = format!("{audio_summary} · {}", format_media_bitrate(bps));
        }
        info_field(ui, "AUDIO", &audio_summary, 12.);
        info_field(
            ui,
            "TRACKS",
            &format!(
                "{} audio · {} subtitle",
                status.audio_tracks.len(),
                status.subtitle_tracks.len()
            ),
            12.,
        );
        if !status.chapters.is_empty() {
            let chapter_summary = status
                .current_chapter
                .and_then(|idx| status.chapters.get(idx))
                .map(|ch| {
                    format!(
                        "{} ({}/{}: {})",
                        status.chapters.len(),
                        ch.index + 1,
                        status.chapters.len(),
                        ch.title
                    )
                })
                .unwrap_or_else(|| status.chapters.len().to_string());
            crate::ui_fonts::request(ui.ctx(), &chapter_summary);
            info_field(ui, "CHAPTERS", &chapter_summary, 12.);
        }
        render_embedded_tags(ui, &status.tags, false);
    }
    true
}

#[cfg(windows)]
fn render_embedded_tags(ui: &mut Ui, tags: &focusview_media::MediaTags, include_album: bool) {
    for (label, value) in [
        ("TITLE", tags.title.as_str()),
        ("ARTIST", tags.artist.as_str()),
        (
            "ALBUM",
            if include_album {
                tags.album.as_str()
            } else {
                ""
            },
        ),
        (
            "YEAR",
            if include_album {
                tags.year.as_str()
            } else {
                ""
            },
        ),
    ] {
        if !value.is_empty() {
            crate::ui_fonts::request(ui.ctx(), value);
            info_field(ui, label, value, 12.);
        }
    }
}

#[cfg(windows)]
fn format_media_bitrate(bps: u64) -> String {
    if bps >= 1_000_000 {
        format!("{:.2} Mbps", bps as f64 / 1_000_000.0)
    } else {
        format!("{} kbps", (bps / 1_000).max(1))
    }
}

#[cfg(windows)]
fn format_media_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    }
}

#[cfg(windows)]
fn format_media_duration(duration: Option<Duration>) -> String {
    let Some(d) = duration else {
        return "—".into();
    };
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn info_field(ui: &mut Ui, label: &str, value: &str, size: f32) {
    info_field_with_selection(ui, label, value, size, false);
}

fn info_field_with_selection(ui: &mut Ui, label: &str, value: &str, size: f32, selectable: bool) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.;
        crate::ui_chrome::field_caption(ui, label);
        ui.add(
            egui::Label::new(
                RichText::new(value)
                    .size(size)
                    .line_height(Some(size + 2.))
                    .color(CREAM),
            )
            .wrap()
            .selectable(selectable),
        );
    });
}
