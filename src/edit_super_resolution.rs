//! In-editor local super resolution, backed by the existing offline worker.
use super::generated::{ModelCard, ModelPresence, model_note, structural_snapshot};
use super::*;
use crate::ui_accessibility::{announce, focus_visible};
use focusview_upscale::{Command, Output, Plan, Scale, Service};

const MODEL: ModelCard = ModelCard {
    artifact: focusview_models::UPSCALE,
    group: "realesrgan",
    title: "Real-ESRGAN x2plus",
    license: "BSD-3-Clause",
    source: "https://huggingface.co/SceneWorks/real-esrgan-onnx",
    source_label: "View Real-ESRGAN model source",
    action_label: "Install or remove local super resolution model",
    verification: "Its pinned SHA-256 will be verified before every upscale.",
};

pub(super) struct SuperResolution {
    service: Option<Service>,
    sequence: u64,
    previous: Option<Recipe>,
    cancelled: bool,
    expanded: bool,
    scale: Scale,
    status: String,
    presence: ModelPresence,
}

impl Default for SuperResolution {
    fn default() -> Self {
        Self {
            service: None,
            sequence: 0,
            previous: None,
            cancelled: false,
            expanded: false,
            scale: Scale::Two,
            status: String::new(),
            presence: ModelPresence::default(),
        }
    }
}

impl SuperResolution {
    pub(super) fn running(&self) -> bool {
        self.previous.is_some()
    }

    pub(super) fn cancel(&mut self) {
        if self.running()
            && let Some(service) = &self.service
        {
            self.cancelled = true;
            service.cancel();
        }
    }

    pub(super) fn stop(&mut self) -> bool {
        self.cancel();
        let Some(service) = &mut self.service else {
            return true;
        };
        service.request_stop();
        if !service.is_finished() {
            return false;
        }
        let _ = service.finish();
        self.service = None;
        self.previous = None;
        true
    }

    fn submit(
        &mut self,
        input: crate::model_input::ModelInput,
        previous: Recipe,
    ) -> Result<(), String> {
        let (source, edits) = structural_snapshot(input)?;
        if self.service.is_none() {
            let root = crate::model_ui::private_root()?;
            self.service = Some(Service::start(
                root.join("realesrgan"),
                root.join("onnx-1.24.4"),
            )?);
        }
        let id = self
            .sequence
            .checked_add(1)
            .ok_or("Super resolution request sequence exhausted.")?;
        self.service.as_mut().expect("service available").submit(
            id,
            Command::ApplyEdited {
                source,
                edits,
                scale: self.scale,
            },
        )?;
        self.sequence = id;
        self.previous = Some(previous);
        self.cancelled = false;
        self.status.clear();
        Ok(())
    }

    fn poll(&mut self, ctx: &egui::Context) -> Option<(Recipe, Output)> {
        if self.running() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        let event = self.service.as_mut()?.poll()?;
        if event.fatal {
            self.service.take();
        }
        let previous = self.previous.take()?;
        if event.id != self.sequence {
            return None;
        }
        if self.cancelled {
            self.status =
                "Super resolution canceled. Edit history and the source image were not changed."
                    .into();
            return None;
        }
        match event.result {
            Ok(output) => Some((previous, output)),
            Err(error) => {
                self.status = error;
                None
            }
        }
    }
}

impl EditorScreen {
    pub(super) fn poll_super_resolution(&mut self, ctx: &egui::Context) {
        let Some((previous, output)) = self.super_resolution.poll(ctx) else {
            return;
        };
        if self.external_change || self.leaving() || previous != self.effective() {
            return;
        }
        self.super_resolution.status = match output {
            Output::Applied(image) => {
                let [width, height] = image.plan.target;
                let provider = image.provider.name();
                match self.accept_generated_pixels(
                    previous,
                    image.plan.target,
                    image.rgba,
                    "Local super resolution",
                ) {
                    Ok(()) => {
                        self.view.fit();
                        let dimensions = dimensions_label(width, height);
                        format!(
                            "Super resolution applied at {dimensions} using {provider}. Use Undo to restore the prior pixels."
                        )
                    }
                    Err(error) => error,
                }
            }
            _ => "Unexpected local super resolution result.".into(),
        };
    }

    pub(super) fn super_resolution_controls(&mut self, ui: &mut Ui) {
        let running = self.super_resolution.running();
        let width = ui.available_width();
        let header = focus_visible(
            ui.add_sized(
                vec2(width, 30.0),
                egui::Button::new("")
                    .fill(crate::ui_chrome::SURFACE)
                    .stroke(Stroke::new(1.0, crate::ui_chrome::BORDER))
                    .corner_radius(4),
            ),
        );
        if header.clicked() && !running {
            self.super_resolution.expanded = !self.super_resolution.expanded;
        }
        let expanded = self.super_resolution.expanded;
        header.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                header.enabled(),
                "Local super resolution controls",
            )
        });
        header
            .ctx
            .accesskit_node_builder(header.id, |node| node.set_expanded(expanded));
        let sparkle_rect = Rect::from_center_size(
            header.rect.left_center() + vec2(13.0, 0.0),
            vec2(12.0, 12.0),
        );
        crate::ui_chrome::icons::paint(
            ui.painter(),
            sparkle_rect,
            11.5,
            crate::ui_chrome::Icon::Sparkle,
            if expanded {
                crate::ui_chrome::ACCENT
            } else {
                crate::ui_chrome::TEXT_SECONDARY
            },
        );
        ui.painter().text(
            header.rect.left_center() + vec2(26.0, 0.0),
            Align2::LEFT_CENTER,
            "Local super resolution",
            FontId::proportional(11.5),
            if expanded || header.hovered() {
                crate::ui_chrome::TEXT_PRIMARY
            } else {
                crate::ui_chrome::TEXT_SECONDARY
            },
        );
        let chevron_rect = Rect::from_center_size(
            header.rect.right_center() - vec2(13.0, 0.0),
            vec2(10.0, 10.0),
        );
        crate::ui_chrome::icons::paint(
            ui.painter(),
            chevron_rect,
            9.5,
            if expanded {
                crate::ui_chrome::Icon::ChevronDown
            } else {
                crate::ui_chrome::Icon::ChevronRight
            },
            crate::ui_chrome::TEXT_SECONDARY,
        );
        if !expanded {
            return;
        }
        egui::Frame::NONE
            .fill(crate::ui_chrome::SURFACE)
            .stroke(Stroke::new(1.0, crate::ui_chrome::BORDER))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                self.super_resolution_body(ui, running);
            });
    }

    fn super_resolution_body(&mut self, ui: &mut Ui, running: bool) {
        model_note(
            ui,
            "Restore detail locally with an optional Real-ESRGAN model. No photo pixels are uploaded.",
        );
        let present = self.super_resolution.presence.get(&MODEL);
        ui.add_enabled_ui(!running, |ui| {
            if MODEL.show(ui, present) {
                self.completed = Some(EditorEvent::UpscaleModels);
            }
            ui.label("Output scale");
            let scale = egui::ComboBox::from_id_salt("editor-super-resolution-scale")
                .width(ui.available_width())
                .selected_text(scale_label(self.super_resolution.scale))
                .show_ui(ui, |ui| {
                    for scale in [Scale::Enhance, Scale::Two, Scale::Four, Scale::Eight] {
                        ui.selectable_value(
                            &mut self.super_resolution.scale,
                            scale,
                            scale_label(scale),
                        );
                    }
                });
            scale
                .response
                .ctx
                .accesskit_node_builder(scale.response.id, |node| {
                    node.set_label("Super resolution output scale")
                });
        });
        let plan = self.source.as_ref().map(|source| {
            let size = self.effective().output_size(source.size())?;
            let plan = Plan::new(size, self.super_resolution.scale)?;
            check_size(plan.target)?;
            plan.total_tiles(focusview_upscale::TILE_SIZE)?;
            Ok::<_, String>(plan)
        });
        model_note(
            ui,
            match &plan {
                Some(Ok(plan)) => {
                    let [width, height] = plan.target;
                    let megapixels = f64::from(width) * f64::from(height) / 1_000_000.;
                    let passes = if plan.passes == 1 {
                        "1 model pass".to_owned()
                    } else {
                        format!("{} model passes", plan.passes)
                    };
                    let id = ui.make_persistent_id("super-resolution-output-dimensions");
                    let (_, text) = ui.data_mut(|data| {
                        let size = [width, height];
                        if let Some(cached) = data.get_temp::<([u32; 2], String)>(id)
                            && cached.0 == size
                        {
                            return cached;
                        }
                        let entry = (size, dimensions_label(width, height));
                        data.insert_temp(id, entry.clone());
                        entry
                    });
                    format!("Output: {text} · {megapixels:.1} MP · {passes}.")
                }
                Some(Err(error)) => format!("This scale is unavailable: {error}"),
                None => "Open an image to calculate the output dimensions.".into(),
            },
        );
        model_note(
            ui,
            "4× and 8× use repeated model passes and can take substantially longer on CPU.",
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let apply_width = (ui.available_width() - 60.).max(1.);
            let input = if present && matches!(plan, Some(Ok(_))) {
                self.model_input()
            } else {
                None
            };
            let apply = ui
                .add_enabled_ui(!running && input.is_some(), |ui| {
                    named_action(
                        ui,
                        apply_width,
                        "Apply super resolution",
                        "Apply local super resolution",
                    )
                })
                .inner;
            if apply && let Some(input) = input {
                let previous = self.effective();
                if let Err(error) = self.super_resolution.submit(input, previous) {
                    self.super_resolution.status = error;
                }
            }
            let cancel = ui
                .add_enabled_ui(running, |ui| {
                    named_action(ui, 54., "Cancel", "Cancel local super resolution")
                })
                .inner;
            if cancel {
                self.super_resolution.cancel();
            }
        });
        let status = if running {
            let progress = self
                .super_resolution
                .service
                .as_ref()
                .and_then(Service::progress);
            let fraction = progress.map_or(0., |p| p.completed as f32 / p.total.max(1) as f32);
            let bar = ui.add(egui::ProgressBar::new(fraction).desired_height(4.));
            bar.ctx.accesskit_node_builder(bar.id, |node| {
                node.set_label("Local super resolution progress")
            });
            if self.super_resolution.cancelled {
                "Cancel requested. FocusView will discard any late result.".to_owned()
            } else if let Some(progress) = progress {
                format!(
                    "Pass {} of {} · tile {} of {}.",
                    progress.pass, progress.passes, progress.completed, progress.total
                )
            } else {
                "Verifying the model before local inference…".to_owned()
            }
        } else if self.super_resolution.status.is_empty() {
            "Choose a scale, then apply when the optional model is ready.".to_owned()
        } else {
            self.super_resolution.status.clone()
        };
        announce(model_note(ui, status));
    }
}

fn named_action(ui: &mut Ui, width: f32, caption: &str, name: &str) -> bool {
    let response = focus_visible(ui.add_sized(vec2(width, 28.), egui::Button::new(caption)));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
    response.clicked()
}

fn dimensions_label(width: u32, height: u32) -> String {
    #[cfg(windows)]
    if let Ok(width_text) = focusview_metadata_windows::locale::integer_label(width)
        && let Ok(height_text) = focusview_metadata_windows::locale::integer_label(height)
    {
        return format!("{width_text}×{height_text}");
    }
    format!("{width}×{height}")
}
fn scale_label(scale: Scale) -> &'static str {
    match scale {
        Scale::Enhance => "1× Enhance",
        Scale::Two => "2×",
        Scale::Four => "4×",
        Scale::Eight => "8×",
    }
}
