use super::*;

impl Panel {
    pub fn accept_dropped_image(&mut self, ctx: &egui::Context) {
        let Some((layer, bounds)) = self.drop_surface else {
            return;
        };
        if !self.visible || !ctx.rect_contains_pointer(layer, bounds) {
            return;
        }
        // Consume the drop before the stage or editor can interpret it as an open.
        let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
        if dropped.is_empty() || self.busy() {
            return;
        }
        let images: Vec<PathBuf> = dropped
            .iter()
            .map(|file| file.path().to_path_buf())
            .filter(|path| crate::m5_formats::image(path))
            .collect();
        if images.is_empty() {
            self.status = "Drop a supported still or animated image file.".into();
            return;
        }
        self.append_attachments(&images);
    }

    pub fn set_internal_drag_highlight(&mut self, active: bool, hovering: bool) {
        self.drag_highlight = (active, hovering);
    }

    pub fn contains_drop_point(&self, ctx: &egui::Context, point: egui::Pos2) -> bool {
        let Some((layer, bounds)) = self.drop_surface else {
            return false;
        };
        if !self.visible || self.busy() || self.consent_open() {
            return false;
        }
        let local = ctx
            .layer_transform_from_global(layer)
            .map_or(point, |transform| transform * point);
        bounds.contains(local)
    }

    pub fn attach_dragged_image_at(
        &mut self,
        ctx: &egui::Context,
        point: egui::Pos2,
        path: &std::path::Path,
    ) -> bool {
        self.attach_dragged_images_at(ctx, point, &[path.to_path_buf()])
    }

    pub fn attach_dragged_images_at(
        &mut self,
        ctx: &egui::Context,
        point: egui::Pos2,
        paths: &[PathBuf],
    ) -> bool {
        if !self.contains_drop_point(ctx, point) {
            return false;
        }
        let images: Vec<PathBuf> = paths
            .iter()
            .filter(|p| crate::m5_formats::image(p))
            .cloned()
            .collect();
        if images.is_empty() {
            return false;
        }
        self.append_attachments(&images);
        ctx.request_repaint();
        true
    }

    #[cfg(windows)]
    pub fn attach_thumbnail_at(
        &mut self,
        ctx: &egui::Context,
        point: egui::Pos2,
        path: &std::path::Path,
    ) {
        self.attach_dragged_image_at(ctx, point, path);
    }

    #[cfg(test)]
    pub(super) fn stage_attachment(&mut self, path: &std::path::Path) {
        self.chosen_input = Some(media::Input {
            path: path.to_path_buf(),
            edits: None,
        });
        self.extra_inputs.clear();
        self.attach = true;
        self.focus_prompt_next_frame = true;
        self.status = "Image attached.".into();
    }

    pub fn attach_images(&mut self, paths: &[PathBuf]) {
        if self.busy() {
            return;
        }
        const MAX_ATTACHMENTS: usize = 10;
        let mut unique: Vec<PathBuf> = Vec::new();
        let mut overflow = false;
        for path in paths {
            if crate::m5_formats::image(path)
                && !unique
                    .iter()
                    .any(|u| crate::live_folder::same_path(u, path))
            {
                if unique.len() >= MAX_ATTACHMENTS {
                    overflow = true;
                    break;
                }
                unique.push(path.clone());
            }
        }
        let Some((first, rest)) = unique.split_first() else {
            self.status = "Select at least one image to attach.".into();
            return;
        };
        self.chosen_input = Some(media::Input {
            path: first.clone(),
            edits: None,
        });
        self.extra_inputs = rest
            .iter()
            .map(|p| media::Input {
                path: p.clone(),
                edits: None,
            })
            .collect();
        self.attach = true;
        self.focus_prompt_next_frame = true;
        self.status = if overflow {
            "Attached 10 images (max 10 per message).".into()
        } else if unique.len() == 1 {
            "Image attached.".into()
        } else {
            format!("{} images attached.", unique.len())
        };
    }

    pub(super) fn append_attachments(&mut self, paths: &[PathBuf]) {
        if self.busy() {
            return;
        }
        const MAX_EXTRA: usize = 9; // 1 primary + 9 extra = 10 images max
        let mut added = 0usize;
        let mut already_present = 0usize;
        let mut hit_limit = false;
        for path in paths {
            if !crate::m5_formats::image(path) {
                continue;
            }
            let duplicate = self
                .chosen_input
                .as_ref()
                .is_some_and(|existing| crate::live_folder::same_path(&existing.path, path))
                || self
                    .extra_inputs
                    .iter()
                    .any(|extra| crate::live_folder::same_path(&extra.path, path));
            if duplicate {
                already_present += 1;
                continue;
            }
            if self.chosen_input.is_none() {
                self.chosen_input = Some(media::Input {
                    path: path.clone(),
                    edits: None,
                });
                added += 1;
            } else if self.extra_inputs.len() < MAX_EXTRA {
                self.extra_inputs.push(media::Input {
                    path: path.clone(),
                    edits: None,
                });
                added += 1;
            } else {
                hit_limit = true;
                break;
            }
        }
        let total = usize::from(self.chosen_input.is_some()) + self.extra_inputs.len();
        if added > 0 {
            self.attach = true;
            self.focus_prompt_next_frame = true;
            self.status = if hit_limit {
                format!("{total} images attached (max 10 per message).")
            } else if total == 1 {
                "Image attached.".into()
            } else {
                format!("{total} images attached.")
            };
        } else if hit_limit {
            self.status = "Up to 10 images can be attached per message.".into();
        } else if already_present > 0 {
            self.focus_prompt_next_frame = true;
            self.status = if already_present == 1 {
                "Image is already attached.".into()
            } else {
                "Selected images are already attached.".into()
            };
        }
    }

    pub(super) fn append_or_stage_attachment(&mut self, path: &std::path::Path) {
        self.append_attachments(&[path.to_path_buf()]);
    }

    pub fn show_dialogs(&mut self, ctx: &egui::Context) -> Option<Action> {
        if self.consent_open()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| {
                crate::viewer_shortcuts::pressed(
                    &i.events,
                    egui::Key::Escape,
                    egui::Modifiers::NONE,
                )
            })
        {
            self.image_permission = None;
            self.decline();
            return Some(Action::FocusViewer);
        }
        self.permission_window(ctx);
        self.review_window(ctx);
        self.action.take()
    }

    fn permission_window(&mut self, ctx: &egui::Context) {
        let Some(intent) = &self.image_permission else {
            return;
        };
        let name = intent
            .input
            .as_ref()
            .and_then(|i| i.path.file_name())
            .unwrap_or_default()
            .to_string_lossy();
        let mut prepare = false;
        let mut cancel = false;
        egui::Window::new("Image for this request").frame(crate::ui_accessibility::dialog_surface(ctx)).order(egui::Order::Foreground).collapsible(false).resizable(false).show(ctx,|ui|{
            ui.label(format!("Prepare {name} for this request?"));ui.label("A metadata-free JPEG no larger than 1568 pixels will be created locally. Review the complete request before anything is sent.");
            ui.horizontal(|ui|{prepare=ui.button("Prepare private preview").clicked();cancel=ui.button("Cancel request").clicked();});
        });
        if prepare {
            let intent = self.image_permission.take().expect("present intent");
            if let Err(error) = self.prepare_intent(intent) {
                self.error(error);
            }
        }
        if cancel {
            self.image_permission = None;
            self.bound_input = None;
            self.status = "Image preparation declined. Nothing was sent.".into();
        }
    }
    fn review_window(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.inline_card {
            return;
        }
        let mut approve = false;
        let mut decline = false;
        let fixture = self.backend.as_ref().is_some_and(Backend::fixture);
        let enabled = self.task.is_none() && self.backend.as_ref().is_some_and(Backend::can_send);
        egui::Window::new("Review provider request")
            .frame(crate::ui_accessibility::dialog_surface(ctx))
            .order(egui::Order::Foreground)
            .collapsible(false)
            .default_width(530.)
            .max_size(ctx.content_rect().size() - egui::vec2(24., 40.))
            .show(ctx, |ui| {
                let footer = ui.spacing().interact_size.y + 2. * ui.spacing().item_spacing.y;
                let body_height = crate::ui_accessibility::dialog_body_height(ui, footer);
                egui::ScrollArea::vertical()
                    .id_salt("agent-request-details")
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| Self::review_details(ui, draft, fixture));
                ui.separator();
                ui.horizontal(|ui| {
                    let approve_label = if fixture {
                        "Run local fixture once"
                    } else {
                        "Approve once"
                    };
                    approve = ui
                        .add_enabled(enabled, egui::Button::new(approve_label))
                        .clicked();
                    decline = ui.button("Decline").clicked();
                });
            });
        if approve && let Err(error) = self.approve() {
            self.error(error);
        }
        if decline {
            self.decline();
        }
    }

    fn review_details(ui: &mut egui::Ui, draft: &mut Draft, fixture: bool) {
        ui.strong(if fixture {
            "Local fixture only · nothing leaves this computer"
        } else {
            "Approve one request"
        });
        ui.label(format!(
            "{} · {}",
            draft.review.provider.profile().name,
            draft.model
        ));
        ui.label(&draft.prompt);
        ui.small(format!(
            "Request data: {} bytes",
            draft.review.payload_bytes
        ));
        match &draft.kind {
            DraftKind::Chat(turn) => {
                let request = &turn.request;
                let previous =
                    if request.previous_response.is_some() || !request.continuation.is_empty() {
                        "included"
                    } else {
                        "none"
                    };
                ui.label(format!(
                    "{} conversation messages · {} tool results · previous provider context: {previous}",
                    request.messages.len(), request.outputs.len(),
                ));
                if !request.tools.is_empty() {
                    let tools = request
                        .tools
                        .iter()
                        .map(|tool| tool.name.as_str())
                        .collect::<Vec<_>>();
                    ui.label(format!("Available tools: {}", tools.join(", ")));
                }
                if !request.outputs.is_empty() {
                    ui.collapsing("Included tool results", |ui| {
                        for output in &request.outputs {
                            ui.label(format!("{}: {}", output.name, output.output));
                        }
                    });
                }
                ui.collapsing("Included instructions", |ui| {
                    ui.label(request.instructions.chars().take(12000).collect::<String>());
                    if request.instructions.chars().count() > 12000 {
                        ui.small("Instruction preview shortened. The complete selected local skill is included.");
                    }
                });
            }
            DraftKind::Matrix(request) => {
                ui.label(format!("Exactly one image · 4K · {}", request.aspect));
            }
            DraftKind::Download(_) => {
                ui.label("One generated image download · no authorization header");
            }
            DraftKind::Models(_) => {
                ui.label("Model catalog only · no conversation or image");
            }
            DraftKind::Image(request) => {
                ui.label(if request.source.is_some() {
                    "Image edit with one private reference"
                } else {
                    "Original image generation"
                });
            }
        }
        if !fixture {
            ui.label(format!("Destination: {}", draft.review.destination));
            ui.label("Provider charges and retention policies may apply. Cancellation cannot undo work already submitted.");
        }
        if let Some(source) = &draft.source {
            ui.label(format!(
                "One metadata-free JPEG · {} × {} · {} bytes",
                source.size[0],
                source.size[1],
                source.payload.bytes(),
            ));
            let texture = draft.attachment_texture.get_or_insert_with(|| {
                let pixels = &source.preview;
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [pixels.width() as usize, pixels.height() as usize],
                    pixels.as_raw(),
                );
                ui.ctx().load_texture(
                    "agent-attachment-preview",
                    image,
                    egui::TextureOptions::LINEAR,
                )
            });
            ui.add(egui::Image::new(&*texture).max_size(egui::vec2(ui.available_width(), 180.)));
        } else {
            ui.label("No local image is attached.");
        }
        if !draft.context.is_empty() {
            ui.collapsing("Included session context", |ui| {
                ui.label(&draft.context);
            });
        }
    }
}
