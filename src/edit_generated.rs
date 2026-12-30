//! Shared structural pixel replacement and model controls for the editor.
use super::*;
use crate::ui_accessibility::{announce, focus_visible};
use focusview_edit::InputEdits;

pub(super) fn structural_snapshot(
    input: crate::model_input::ModelInput,
) -> Result<(PathBuf, InputEdits), String> {
    let Some(InputEdits::Snapshot {
        mut recipe,
        source_sha256,
        orientation,
    }) = input.edits
    else {
        return Err("Open an immutable edit source first.".into());
    };
    recipe.adjustments = Adjustments::default();
    recipe.strokes.clear();
    Ok((
        input.path,
        InputEdits::Snapshot {
            recipe,
            source_sha256,
            orientation,
        },
    ))
}

pub(super) fn tool_toggle(ui: &mut Ui, value: &mut bool, name: &str, off: &str, on: &str) {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(40., 20.), Sense::click());
        let response = focus_visible(response);
        if response.clicked()
            || (response.has_focus()
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Space)))
        {
            *value = !*value;
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, response.enabled(), *value, name)
        });
        ui.painter().rect(
            rect,
            10.,
            if *value {
                crate::ui_chrome::ACCENT_SURFACE
            } else {
                crate::ui_chrome::SURFACE
            },
            Stroke::new(
                1.,
                if *value {
                    crate::ui_chrome::ACCENT
                } else {
                    crate::ui_chrome::BORDER
                },
            ),
            egui::StrokeKind::Inside,
        );
        let x = if *value {
            rect.right() - 8.
        } else {
            rect.left() + 8.
        };
        ui.painter().circle_filled(
            pos2(x, rect.center().y),
            6.,
            if *value {
                crate::ui_chrome::ACCENT
            } else {
                crate::ui_chrome::TEXT_SECONDARY
            },
        );
        ui.add_space(8.);
        ui.label(
            RichText::new(if *value { on } else { off })
                .size(12.)
                .color(CREAM),
        );
    });
}

impl EditorScreen {
    pub fn generating_pixels(&self) -> bool {
        self.erase_tool.running() || self.super_resolution.running()
    }

    pub(super) fn accept_generated_pixels(
        &mut self,
        previous: Recipe,
        size: [u32; 2],
        rgba: Vec<u8>,
        label: &str,
    ) -> Result<(), String> {
        let mut recipe = Recipe::from_replacement(size, rgba)?;
        recipe.adjustments = previous.adjustments;
        recipe.strokes = previous.strokes;
        // Treat any outstanding adjustment draft as the preceding edit so a
        // single Undo restores precisely what the user saw before generation.
        self.commit_draft();
        self.commit(recipe, label);
        Ok(())
    }
}

pub(super) struct ModelCard {
    pub artifact: focusview_models::Artifact,
    pub group: &'static str,
    pub title: &'static str,
    pub license: &'static str,
    pub source: &'static str,
    pub source_label: &'static str,
    pub action_label: &'static str,
    pub verification: &'static str,
}

impl ModelCard {
    pub(super) fn present(&self) -> bool {
        crate::model_ui::private_root()
            .ok()
            .and_then(|root| {
                std::fs::symlink_metadata(root.join(self.group).join(self.artifact.name)).ok()
            })
            .is_some_and(|file| file.is_file() && file.len() == self.artifact.bytes)
    }

    pub(super) fn show(&self, ui: &mut Ui, present: bool) -> bool {
        let mib = self.artifact.bytes as f64 / 1_048_576.;
        egui::Frame::NONE
            .fill(crate::ui_chrome::SURFACE)
            .stroke(Stroke::new(1., crate::ui_chrome::BORDER))
            .corner_radius(5)
            .inner_margin(10.)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.;
                ui.strong(self.title);
                model_note(
                    ui,
                    format!(
                        "{mib:.1} MiB · {} · downloaded only with your consent",
                        self.license
                    ),
                );
                let link = ui
                    .scope(|ui| {
                        ui.set_min_height(26.);
                        ui.visuals_mut().hyperlink_color = crate::ui_chrome::ACCENT_HOVER;
                        focus_visible(ui.hyperlink_to(
                            RichText::new("View model source").size(12.5),
                            self.source,
                        ))
                    })
                    .inner;
                link.ctx.accesskit_node_builder(link.id, |node| {
                    node.set_role(egui::accesskit::Role::Link);
                    node.set_label(self.source_label);
                });
                let action = if present {
                    "Remove model…"
                } else {
                    "Install model…"
                };
                let button = focus_visible(
                    ui.add_sized(vec2(ui.available_width(), 28.), egui::Button::new(action)),
                );
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        button.enabled(),
                        self.action_label,
                    )
                });
                let status = if present {
                    format!(
                        "{} is present ({mib:.1} MiB). {}",
                        self.title, self.verification
                    )
                } else {
                    format!(
                        "Model not installed · {mib:.1} MiB · {}. Installation is optional and removable.",
                        self.license
                    )
                };
                announce(model_note(ui, status));
                button.clicked()
            })
            .inner
    }
}

pub(super) fn model_note(ui: &mut Ui, message: impl Into<RichText>) -> egui::Response {
    ui.add(
        egui::Label::new(
            message
                .into()
                .size(10.5)
                .color(crate::ui_chrome::TEXT_SECONDARY),
        )
        .wrap(),
    )
}

#[derive(Default)]
pub(super) struct ModelPresence {
    checked: Option<Instant>,
    present: bool,
}

impl ModelPresence {
    pub(super) fn get(&mut self, card: &ModelCard) -> bool {
        let now = Instant::now();
        if self
            .checked
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            self.present = card.present();
            self.checked = Some(now);
        }
        self.present
    }
}
