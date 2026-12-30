use super::*;
use focusview_cloud::Provider;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const fn curated_models(provider: Provider, mode: Mode) -> &'static [&'static str] {
    match (provider, mode) {
        (Provider::CodexCli, Mode::Chat) => &["default"],
        (Provider::AntigravityCli, Mode::Chat) => &["default"],
        (Provider::Ollama, Mode::Chat) => &["llava", "llama3.2-vision", "qwen2.5vl", "gemma3"],
        (Provider::OpenAI, Mode::Chat) => &[
            "gpt-5",
            "gpt-5-mini",
            "gpt-4.1",
            "gpt-4.1-mini",
            "o4-mini",
            "o3",
        ],
        (Provider::Gemini, Mode::Chat) => &[
            "gemini-3.7-flash",
            "gemini-3.1-pro",
            "gemini-2.5-pro",
            "gemini-2.5-flash",
        ],
        (Provider::Claude, Mode::Chat) => &[
            "claude-sonnet-5",
            "claude-opus-4-6",
            "claude-sonnet-4-6",
            "claude-haiku-4-5",
        ],
        (Provider::OpenRouter, Mode::Chat) => &[
            "openai/gpt-5",
            "anthropic/claude-sonnet-4.6",
            "google/gemini-2.5-pro",
            "deepseek/deepseek-r1",
        ],
        (Provider::MiniMax, Mode::Chat) => &["MiniMax-M2.5", "MiniMax-M2", "MiniMax-Text-01"],
        (Provider::OpenAI, Mode::Generate | Mode::Edit) => &["gpt-image-2", "gpt-image-1"],
        (Provider::Gemini, Mode::Generate | Mode::Edit) => {
            &["gemini-3.1-flash-image", "imagen-3.0-generate-002"]
        }
        (
            Provider::Claude | Provider::CodexCli | Provider::AntigravityCli | Provider::Ollama,
            Mode::Generate | Mode::Edit,
        ) => &[],
        (Provider::OpenRouter, Mode::Generate | Mode::Edit) => {
            &["openai/gpt-image-2", "google/gemini-3.1-flash-image"]
        }
        (Provider::MiniMax, Mode::Generate) => &["image-01"],
        (Provider::MiniMax, Mode::Edit) => &[],
    }
}

impl Panel {
    pub(super) fn available_models(&self, provider: Provider) -> Vec<String> {
        let profile = provider.profile();
        if (self.mode == Mode::Generate && !profile.generation)
            || (self.mode == Mode::Edit && !profile.editing)
        {
            return Vec::new();
        }
        let mut out: Vec<String> = if self.mode == Mode::Chat
            && let Some(live) = self.live_models.get(&provider)
            && !live.is_empty()
        {
            live.clone()
        } else {
            curated_models(provider, self.mode)
                .iter()
                .map(|m| (*m).to_owned())
                .collect()
        };
        if let Some(configured) = self.settings.models.get(&provider) {
            let current = if self.mode == Mode::Chat {
                configured.chat.trim()
            } else {
                configured.image.trim()
            };
            if !current.is_empty() && !out.iter().any(|m| m == current) {
                out.insert(0, current.to_owned());
            }
        }
        out
    }

    pub(super) fn configured_provider_list(&self) -> Vec<Provider> {
        match &self.configured_providers {
            Some(set) => focusview_cloud::PROVIDERS
                .into_iter()
                .filter(|p| set.contains(p))
                .collect(),
            None => vec![self.settings.provider],
        }
    }

    pub(super) fn ensure_catalog_probed(&mut self) {
        if (self.configured_providers.is_some() && !self.catalog_dirty)
            || self.catalog_task.is_some()
        {
            return;
        }
        let Ok(backend) = self.ensure_backend() else {
            return;
        };
        self.catalog_dirty = false;
        if backend.fixture() {
            self.configured_providers = Some(BTreeSet::from([self.settings.provider]));
            return;
        }
        if !backend.can_send() {
            self.configured_providers = Some(BTreeSet::new());
            return;
        }
        let preferred_local_base = self.settings.local_base_url.clone();
        if let Ok(task) = Task::spawn(move |cancel, _| {
            let mut configured = BTreeSet::new();
            let mut cli_status = BTreeMap::new();
            for cli_provider in [Provider::CodexCli, Provider::AntigravityCli] {
                focusview_cloud::check(&cancel)?;
                let status = super::cli_bridge::probe(cli_provider);
                if status.ready() {
                    configured.insert(cli_provider);
                }
                cli_status.insert(cli_provider, status);
            }
            for provider in focusview_cloud::PROVIDERS {
                focusview_cloud::check(&cancel)?;
                if provider.requires_api_key()
                    && backend.has_key(provider, false).unwrap_or(false)
                {
                    configured.insert(provider);
                }
            }
            let (local_base_url, local_models) =
                match backend.probe_local_models(&preferred_local_base, &cancel) {
                    Some((base, models)) => {
                        configured.insert(Provider::Ollama);
                        (Some(base), models)
                    }
                    None => (None, Vec::new()),
                };
            Ok(CatalogOutput::Providers {
                configured,
                cli_status,
                local_models,
                local_base_url,
            })
        }) {
            self.catalog_task = Some(task);
        }
    }

    pub(super) fn refresh_live_models(&mut self) {
        if self.catalog_task.is_some() {
            return;
        }
        let Ok(backend) = self.ensure_backend() else {
            return;
        };
        let targets: Vec<Provider> = self.configured_provider_list();
        if targets.is_empty() || !backend.can_send() {
            self.status = "Configure an AI provider in Settings to refresh live models.".into();
            return;
        }
        let local_base = self.settings.local_base_url.clone();
        if let Ok(task) = Task::spawn(move |cancel, _| {
            let mut refreshed = BTreeMap::new();
            for provider in targets {
                focusview_cloud::check(&cancel)?;
                if provider == Provider::CodexCli {
                    let list = super::cli_bridge::list_codex_models();
                    if !list.is_empty() {
                        refreshed.insert(provider, list);
                    }
                    continue;
                }
                if provider == Provider::AntigravityCli {
                    let list = super::cli_bridge::list_agy_models();
                    if !list.is_empty() {
                        refreshed.insert(provider, list);
                    }
                    continue;
                }
                if provider.is_cli() {
                    continue;
                }
                let base = provider.is_local_http().then_some(local_base.as_str());
                let wire = models::build_with_base(provider, base);
                if let Ok(grant) = Review::new(&wire).approve(false)
                    && let Ok(list) = backend.models(provider, base, grant, &cancel)
                    && !list.is_empty()
                {
                    refreshed.insert(provider, list);
                }
            }
            Ok(CatalogOutput::RefreshedModels(refreshed))
        }) {
            self.refreshing_models = true;
            self.catalog_task = Some(task);
        }
    }

    pub(super) fn poll_catalog(&mut self, ctx: &egui::Context) {
        let Some(task) = self.catalog_task.as_mut() else {
            return;
        };
        let Some(result) = task.poll() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        };
        self.catalog_task = None;
        self.refreshing_models = false;
        ctx.request_repaint();
        if self.closing {
            return;
        }
        match result {
            Ok(CatalogOutput::Providers {
                configured,
                cli_status,
                local_models,
                local_base_url,
            }) => {
                if let Some(codex_status) = cli_status.get(&Provider::CodexCli)
                    && !codex_status.models.is_empty()
                {
                    let live = codex_status.models.clone();
                    if let Some(entry) = self.settings.models.get_mut(&Provider::CodexCli)
                        && (entry.chat.eq_ignore_ascii_case("default")
                            || !live.iter().any(|m| m == &entry.chat))
                    {
                        entry.chat = live[0].clone();
                    }
                    self.live_models.insert(Provider::CodexCli, live);
                } else if let Some(codex_model) = self
                    .settings
                    .models
                    .get_mut(&Provider::CodexCli)
                    && matches!(
                        codex_model.chat.as_str(),
                        "gpt-5" | "o3" | "o4-mini" | "gpt-4.1"
                    )
                {
                    codex_model.chat = "default".into();
                }
                if let Some(agy_status) = cli_status.get(&Provider::AntigravityCli)
                    && !agy_status.models.is_empty()
                {
                    let live = agy_status.models.clone();
                    let preferred = agy_status
                        .default_model
                        .clone()
                        .unwrap_or_else(|| live[0].clone());
                    if let Some(entry) = self.settings.models.get_mut(&Provider::AntigravityCli)
                        && (entry.chat.eq_ignore_ascii_case("default")
                            || !live.iter().any(|m| m == &entry.chat))
                    {
                        entry.chat = preferred;
                    }
                    self.live_models.insert(Provider::AntigravityCli, live);
                }
                self.cli_status = cli_status;
                if let Some(base) = local_base_url {
                    self.settings.local_base_url = base;
                }
                if !local_models.is_empty() {
                    if let Some(entry) = self.settings.models.get_mut(&Provider::Ollama)
                        && !local_models.iter().any(|m| m == &entry.chat)
                    {
                        entry.chat = local_models[0].clone();
                    }
                    self.live_models.insert(Provider::Ollama, local_models);
                }
                if !configured.is_empty()
                    && !configured.contains(&self.settings.provider)
                    && self.transcript.is_empty()
                    && !self.busy()
                {
                    // Prefer signed-in ChatGPT (Codex CLI) or Antigravity CLI first if available, then OpenRouter, else first configured.
                    let preferred = [
                        Provider::CodexCli,
                        Provider::AntigravityCli,
                        Provider::OpenRouter,
                        Provider::Ollama,
                    ]
                        .into_iter()
                        .find(|p| configured.contains(p))
                        .or_else(|| configured.iter().next().copied());
                    if let Some(first) = preferred {
                        self.settings.provider = first;
                    }
                }
                self.configured_providers = Some(configured);
            }
            Ok(CatalogOutput::RefreshedModels(map)) => {
                if map.is_empty() {
                    self.status = "Live model catalog unavailable; using curated models.".into();
                } else {
                    let total: usize = map.values().map(Vec::len).sum();
                    for (provider, list) in map {
                        self.live_models.insert(provider, list);
                    }
                    self.status = format!("Refreshed {total} live models.");
                }
            }
            Err(_) => {}
        }
    }

    pub(super) fn start_openrouter_oauth(&mut self) -> Result<()> {
        let backend = self.ensure_backend()?;
        self.start(
            "Opening OpenRouter in your browser to sign in…",
            move |cancel, _| {
                backend.connect_openrouter(&cancel)?;
                Ok(Output::OAuthConnected(Provider::OpenRouter))
            },
        )
    }

    fn key_operation(&mut self, operation: u8) -> Result<()> {
        let backend = self.ensure_backend()?;
        let provider = self.settings.provider;
        let matrix = self.key_matrix;
        let key = if operation == 1 {
            Some(Secret::from_owned(std::mem::take(&mut self.key_input))?)
        } else {
            None
        };
        self.start(
            "Updating the selected Rust credential…",
            move |cancel, _| {
                focusview_cloud::check(&cancel)?;
                match operation {
                    1 => backend.save_key(
                        provider,
                        matrix,
                        key.as_ref().ok_or(Error::Credential)?,
                    )?,
                    2 => backend.remove_key(provider, matrix)?,
                    _ => {}
                }
                backend.has_key(provider, matrix).map(Output::Key)
            },
        )
    }

    fn model_review(&mut self) -> Result<()> {
        let provider = self.settings.provider;
        let base = provider
            .is_local_http()
            .then_some(self.settings.local_base_url.as_str());
        let wire = models::build_with_base(provider, base);
        self.draft = Some(Draft {
            kind: DraftKind::Models(provider),
            review: Review::new(&wire),
            source: None,
            extra_sources: vec![],
            attachment_names: vec![],
            attachment_paths: vec![],
            attachment_texture: None,
            inline_card: false,
            context: String::new(),
            input: None,
            model: "Model catalog".into(),
            prompt: "List the configured provider's chat models. No image or conversation is sent."
                .into(),
        });
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn providers(&mut self, ctx: &egui::Context) {
        if !self.settings_visible {
            return;
        }
        let mut open = self.settings_visible;
        egui::Window::new("Cloud providers")
            .open(&mut open)
            .default_width(560.)
            .max_size(ctx.content_rect().size() - egui::vec2(24., 40.))
            .vscroll(true)
            .show(ctx, |ui| self.provider_settings_body(ui));
        if !open {
            self.clear_provider_input();
        }
        self.settings_visible = open;
    }

    pub fn clear_provider_input(&mut self) {
        let _ = Secret::from_owned(std::mem::take(&mut self.key_input));
    }

    pub fn has_model_review(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| matches!(draft.kind, DraftKind::Models(_)))
    }

    pub fn provider_settings_body(&mut self, ui: &mut egui::Ui) {
        if let Err(error) = self.ensure_backend() {
            self.error(error);
        }
        self.ensure_catalog_probed();
        self.poll_catalog(ui.ctx());
        use crate::ui_chrome::{
            ACCENT, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, menu_selectable,
            menu_selectable_value, section_heading, settings_card_frame, settings_field_label,
            style_menu_popup,
        };
        let busy = self.busy();
        ui.add_enabled_ui(!busy, |ui| {
            crate::ui_chrome::compact_controls(ui);

            // Card 1: Quick Subscription & One-Click Sign-In
            settings_card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_heading(ui, "SUBSCRIPTIONS & ONE-CLICK SIGN-IN");
                ui.label(
                    egui::RichText::new(
                        "Use your existing ChatGPT or Google subscription via their official installed CLIs, or connect OpenRouter in one click.",
                    )
                    .size(10.5)
                    .color(TEXT_SECONDARY),
                );
                ui.add_space(4.);

                for (cli_provider, title, install_url) in [
                    (
                        Provider::CodexCli,
                        "ChatGPT (Codex CLI)",
                        "https://github.com/openai/codex",
                    ),
                    (
                        Provider::AntigravityCli,
                        "Antigravity CLI (Google)",
                        "https://antigravity.google",
                    ),
                ] {
                    let status = self.cli_status.get(&cli_provider).cloned();
                    let ready = status.as_ref().is_some_and(super::cli_bridge::CliStatus::ready);
                    let installed = status.as_ref().is_some_and(|s| s.installed);
                    ui.horizontal_wrapped(|ui| {
                        let dot_color = if ready { ACCENT } else { TEXT_MUTED };
                        ui.label(egui::RichText::new("●").size(10.).color(dot_color));
                        ui.label(egui::RichText::new(title).size(11.5).color(TEXT_PRIMARY));
                        let detail = status
                            .as_ref()
                            .map_or("Checking…", |s| s.detail.as_str());
                        ui.label(egui::RichText::new(format!("· {detail}")).size(10.).color(TEXT_SECONDARY));
                        if installed {
                            if ui.button("Use").clicked() {
                                self.settings.provider = cli_provider;
                                self.conversation.reset();
                                self.cli_session_id = None;
                                self.status = format!("Active provider set to {title}.");
                            }
                            if ui.button("Sign in in terminal…").clicked() {
                                match super::cli_bridge::open_login_terminal(cli_provider) {
                                    Ok(()) => {
                                        self.status = format!(
                                            "Opened terminal for {title}. Click Re-check once signed in."
                                        );
                                    }
                                    Err(err) => self.status = err,
                                }
                            }
                        } else if ui.button("Install guide ↗").clicked() {
                            super::oauth::open_browser_url(install_url);
                        }
                    });
                }

                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    let or_ready = self
                        .configured_providers
                        .as_ref()
                        .is_some_and(|set| set.contains(&Provider::OpenRouter));
                    ui.label(
                        egui::RichText::new("●")
                            .size(10.)
                            .color(if or_ready { ACCENT } else { TEXT_MUTED }),
                    );
                    ui.label(
                        egui::RichText::new("OpenRouter (100+ models)")
                            .size(11.5)
                            .color(TEXT_PRIMARY),
                    );
                    let label = if or_ready {
                        "Reconnect with OpenRouter…"
                    } else {
                        "Connect with OpenRouter…"
                    };
                    if ui.button(label).clicked()
                        && let Err(error) = self.start_openrouter_oauth()
                    {
                        self.error(error);
                    }
                    if ui.button("Re-check all").clicked() {
                        self.catalog_dirty = true;
                        self.ensure_catalog_probed();
                    }
                });
            });

            // Card 2: Default Provider & Model Selection
            settings_card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_heading(ui, "ACTIVE PROVIDER & MODELS");
                let previous = self.settings.provider;
                let response = egui::ComboBox::from_id_salt("cloud-settings-provider")
                    .selected_text(self.settings.provider.profile().name)
                    .width(ui.available_width().min(210.))
                    .show_ui(ui, |ui| {
                        style_menu_popup(ui);
                        for provider in focusview_cloud::PROVIDERS {
                            menu_selectable_value(
                                ui,
                                &mut self.settings.provider,
                                provider,
                                provider.profile().name,
                            );
                        }
                    });
                ui.ctx()
                    .accesskit_node_builder(response.response.id, |node| {
                        node.set_label("Default provider");
                    });
                if previous != self.settings.provider {
                    self.conversation.reset();
                    self.cli_session_id = None;
                    self.has_key = None;
                    self.model_list.clear();
                    self.clear_provider_input();
                }

                let provider = self.settings.provider;
                if provider.is_local_http() {
                    let url_label = settings_field_label(
                        ui,
                        "Local server URL (Ollama :11434 or LM Studio :1234)",
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.local_base_url)
                            .char_limit(128)
                            .desired_width(f32::INFINITY)
                            .hint_text("http://127.0.0.1:11434/v1"),
                    )
                    .labelled_by(url_label.id);
                    ui.horizontal(|ui| {
                        if ui.button("Ollama (:11434)").clicked() {
                            self.settings.local_base_url = "http://127.0.0.1:11434/v1".into();
                            self.catalog_dirty = true;
                        }
                        if ui.button("LM Studio (:1234)").clicked() {
                            self.settings.local_base_url = "http://127.0.0.1:1234/v1".into();
                            self.catalog_dirty = true;
                        }
                        if ui.button("Detect local models").clicked() {
                            self.catalog_dirty = true;
                            self.ensure_catalog_probed();
                        }
                    });
                }

                let models = self
                    .settings
                    .models
                    .get_mut(&provider)
                    .expect("normalized settings");
                let chat_hint = if provider.is_cli() {
                    "Chat model (use \"default\" for your subscription default)"
                } else {
                    "Chat model"
                };
                let chat = settings_field_label(ui, chat_hint);
                ui.add(
                    egui::TextEdit::singleline(&mut models.chat)
                        .char_limit(256)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(chat.id);
                if provider.profile().generation {
                    let image = settings_field_label(ui, "Image model");
                    ui.add(
                        egui::TextEdit::singleline(&mut models.image)
                            .char_limit(256)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(image.id);
                }
                if !self.key_matrix
                    && !provider.is_cli()
                    && ui.button("Review model-list request").clicked()
                    && let Err(error) = self.model_review()
                {
                    self.error(error);
                }
                let available_list: Vec<String> = if !self.model_list.is_empty() {
                    self.model_list.clone()
                } else {
                    self.live_models.get(&provider).cloned().unwrap_or_default()
                };
                if !available_list.is_empty() {
                    egui::ComboBox::from_id_salt("cloud-available-models")
                        .selected_text("Choose a listed chat model")
                        .show_ui(ui, |ui| {
                            style_menu_popup(ui);
                            for model in &available_list {
                                let selected = self
                                    .settings
                                    .models
                                    .get(&provider)
                                    .is_some_and(|m| m.chat == *model);
                                if menu_selectable(ui, selected, model).clicked() {
                                    self.settings
                                        .models
                                        .get_mut(&provider)
                                        .expect("normalized settings")
                                        .chat = model.clone();
                                }
                            }
                        });
                }
            });

            // Card 3: BYOK API Keys (kept mounted for secure credential entry & tests)
            settings_card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_heading(ui, "API KEY CREDENTIALS (BYOK)");
                let provider = self.settings.provider;
                if !provider.requires_api_key() && !self.key_matrix {
                    ui.label(
                        egui::RichText::new(if provider.is_cli() {
                            "No API key is required — this provider uses your signed-in CLI directly."
                        } else {
                            "No API key is required — local Ollama / LM Studio runs directly on this PC."
                        })
                        .size(10.5)
                        .color(TEXT_SECONDARY),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.small("Keys are stored securely in Windows Credential Manager.");
                        if let Some(url) = provider.api_key_url()
                            && ui.button("Get API key ↗").clicked()
                        {
                            super::oauth::open_browser_url(url);
                        }
                    });
                }
                if ui
                    .checkbox(&mut self.key_matrix, "Configure separate Matrix token")
                    .changed()
                {
                    self.has_key = None;
                    self.clear_provider_input();
                }
                let key_label = if self.key_matrix {
                    "Matrix token"
                } else {
                    "Provider API key"
                };
                settings_field_label(ui, key_label);
                let mut key_edit = egui::TextEdit::singleline(&mut self.key_input)
                    .id(egui::Id::new("cloud-credential-input"))
                    .password(true)
                    .char_limit(2560)
                    .desired_width(f32::INFINITY)
                    .hint_text("Paste a new value to save")
                    .show(ui);
                ui.ctx()
                    .accesskit_node_builder(key_edit.response.id, |node| {
                        node.set_label(key_label);
                    });
                // Do not retain a cleared secret in the text field's undo state.
                key_edit.state.clear_undoer();
                key_edit.state.store(ui.ctx(), key_edit.response.id);
                ui.horizontal_wrapped(|ui| {
                    for (label, operation) in
                        [("Check stored key", 0), ("Save key", 1), ("Remove key", 2)]
                    {
                        if ui.button(label).clicked()
                            && let Err(error) = self.key_operation(operation)
                        {
                            self.error(error);
                        }
                    }
                });
                ui.small(match self.has_key {
                    None => "Stored-key status has not been checked.",
                    Some(true) => "A key is stored for this selection.",
                    Some(false) => "No key is stored for this selection.",
                });
            });
        });
        if !self.status.is_empty() {
            crate::ui_accessibility::announce(ui.label(&self.status));
        }
    }
}
