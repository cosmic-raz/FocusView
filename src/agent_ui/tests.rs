use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use focusview_cloud::Provider;
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "focusview-agent-ui-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn panel(&self) -> Panel {
        let mut panel = Panel::new(&Settings::default());
        panel.backend = Some(Backend::fixture_for_test(
            self.0.clone(),
            self.0.join("previews"),
        ));
        panel.prompt = "Synthetic hello".into();
        panel
    }
    fn stream(&self) {
        fs::write(self.0.join("openai-stream.sse"),"data: {\"type\":\"response.output_text.delta\",\"delta\":\"Local fixture reply\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"r1\",\"output_text\":\"Local fixture reply\"}}\n\n").unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let path = self.0.canonicalize().unwrap();
        assert_eq!(
            path.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-agent-ui-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}
fn settle(panel: &mut Panel) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while panel.task.is_some() {
        panel.poll(&ctx);
        assert!(Instant::now() < deadline, "{}", panel.status);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn agent_drop_consumes_only_its_window_and_stages_an_image_without_preparing_a_request() {
    #[derive(Debug)]
    struct DropFile(PathBuf);

    impl egui::DroppedFile for DropFile {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> std::result::Result<Vec<u8>, String> {
            panic!("attachment selection must not read the file")
        }
    }

    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.visible = true;
    let ctx = egui::Context::default();
    crate::viewer::Viewer::set_theme(&ctx);
    let mut width = 260.;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 900.));
    for time in [0., 1.] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                panel.show_dock(ui, &mut width);
            },
        );
        output.textures_delta.clear();
    }
    let (_, bounds) = panel.drop_surface.expect("Agent window rendered");
    let image = fixture.0.join("drop.png");
    for (time, pointer, consumed) in [
        (2., screen.min + egui::vec2(1., 1.), false),
        (3., bounds.center(), true),
    ] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                events: vec![egui::Event::PointerMoved(pointer)],
                dropped_files: vec![
                    Arc::new(DropFile(fixture.0.join("skip.mp4"))),
                    Arc::new(DropFile(image.clone())),
                ],
                ..Default::default()
            },
            |ui| {
                panel.accept_dropped_image(ui.ctx());
                assert_eq!(
                    ui.input(|input| input.raw.dropped_files.is_empty()),
                    consumed
                );
                panel.show_dock(ui, &mut width);
            },
        );
        output.textures_delta.clear();
        assert_eq!(
            panel.chosen_input.as_ref().map(|input| &input.path),
            consumed.then_some(&image)
        );
        assert!(panel.task.is_none() && !panel.consent_open());
    }
}

#[test]
fn viewer_drag_to_chat_attaches_and_appends_multiple_unique_images() {
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.visible = true;
    let ctx = egui::Context::default();
    crate::viewer::Viewer::set_theme(&ctx);
    let mut width = 260.;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 900.));
    for time in [0., 1.] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                panel.show_dock(ui, &mut width);
            },
        );
        output.textures_delta.clear();
    }
    let (_, dock) = panel.drop_surface.expect("dock rendered");
    let first = fixture.0.join("one.png");
    let second = fixture.0.join("two.jpg");
    assert!(!panel.attach_dragged_image_at(&ctx, egui::pos2(10., 10.), &first));
    assert!(panel.chosen_input.is_none());
    assert!(panel.attach_dragged_image_at(&ctx, dock.center(), &first));
    assert_eq!(panel.chosen_input.as_ref().map(|i| &i.path), Some(&first));
    assert!(panel.extra_inputs.is_empty());
    // Dropping the same image again deduplicates cleanly.
    assert!(panel.attach_dragged_image_at(&ctx, dock.center(), &first));
    assert!(panel.extra_inputs.is_empty());
    // Dropping a second image appends it for multi-image comparison.
    assert!(panel.attach_dragged_image_at(&ctx, dock.center(), &second));
    assert_eq!(panel.extra_inputs.len(), 1);
    assert_eq!(panel.extra_inputs[0].path, second);
}

#[test]
fn attached_image_keeps_prompt_input_visible_and_sized() {
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.visible = true;
    panel.prompt.clear();
    panel.stage_attachment(&fixture.0.join("sample.png"));
    let ctx = egui::Context::default();
    crate::viewer::Viewer::set_theme(&ctx);
    ctx.enable_accesskit();
    let mut width = 320.;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 760.));
    let mut nodes = std::collections::HashMap::new();
    for time in [0., 1.] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                panel.show_dock(ui, &mut width);
            },
        );
        output.textures_delta.clear();
        if let Some(tree) = output.platform_output.accesskit_update {
            nodes.extend(tree.nodes);
        }
    }
    let prompt_bounds = nodes
        .values()
        .find(|n| n.label() == Some("AI message"))
        .expect("AI message text box must be present even with image attached")
        .bounds()
        .unwrap();
    let height = prompt_bounds.y1 - prompt_bounds.y0;
    assert!(
        height >= 36.0,
        "Prompt box must remain tall enough to type when an image is attached (got {height})"
    );
}

#[test]
fn dock_actions_remain_above_the_filmstrip_at_narrow_app_zoom() {
    let fixture = Fixture::new();
    for scale in [1., 1.5, 2.] {
        let mut panel = fixture.panel();
        panel.visible = true;
        panel.prompt.clear();
        let ctx = egui::Context::default();
        crate::viewer::Viewer::set_theme(&ctx);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 586.) / scale);
        let mut width = 260.;
        let mut nodes = std::collections::HashMap::new();
        let mut hint = None;
        for time in [0., 1., 2.] {
            let mut input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(screen),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut output = ctx.run_ui(input, |ui| {
                egui::Panel::top("test-title")
                    .exact_size(32.)
                    .show(ui, |_| {});
                egui::Panel::bottom("test-filmstrip")
                    .exact_size(116.)
                    .show(ui, |_| {});
                panel.show_dock(ui, &mut width);
            });
            hint = output.shapes.iter().find_map(|clipped| {
                let egui::Shape::Text(text) = &clipped.shape else {
                    return None;
                };
                (text.galley.text() == "Ask FocusView AI…")
                    .then(|| (text.visual_bounding_rect(), clipped.clip_rect))
            });
            output.textures_delta.clear();
            if let Some(tree) = output.platform_output.accesskit_update {
                nodes.extend(tree.nodes);
            }
        }
        let (_, dock) = panel.drop_surface.expect("Visible dock");
        let (hint, clip) = hint.unwrap_or_else(|| panic!("Missing prompt placeholder at {scale}"));
        assert!(
            clip.expand(0.5).contains_rect(hint) && dock.contains_rect(hint),
            "Prompt placeholder clipped at {scale}: {hint:?} vs {clip:?}"
        );
        for name in [
            "AI message",
            "Choose image…",
            "AI provider and message options",
            "Send message",
        ] {
            let bounds = nodes
                .values()
                .find(|node| node.label() == Some(name))
                .unwrap_or_else(|| panic!("Missing {name} at {scale}"))
                .bounds()
                .unwrap();
            assert!(
                bounds.x0 >= f64::from(dock.left()) - 0.5
                    && bounds.x1 <= f64::from(dock.right()) + 0.5
                    && bounds.y0 >= f64::from(dock.top()) - 0.5
                    && bounds.y1 <= f64::from(dock.bottom()) + 0.5,
                "{name} leaves the dock at {scale}: {bounds:?} vs {dock:?}"
            );
            if name == "Send message" {
                assert!(
                    bounds.y1 > f64::from(dock.bottom() - 34.),
                    "The review action must stay near the dock footer at {scale}: {bounds:?} vs {dock:?}"
                );
            }
        }
    }
}

fn rendered_text(panel: &mut Panel) -> String {
    fn append(shape: &egui::epaint::Shape, text: &mut String) {
        match shape {
            egui::epaint::Shape::Text(shape) => {
                text.push_str(shape.galley.text());
                text.push('\n');
            }
            egui::epaint::Shape::Vec(shapes) => {
                for shape in shapes {
                    append(shape, text);
                }
            }
            _ => {}
        }
    }
    panel.visible = true;
    let context = egui::Context::default();
    crate::viewer::Viewer::set_theme(&context);
    let mut width = 260.;
    let mut text = String::new();
    // Allow the actual window's initial fade-in/layout to finish before
    // inspecting the text submitted to egui's renderer.
    for time in [0., 1.] {
        let mut output = context.run_ui(
            egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 1600.),
                )),
                ..Default::default()
            },
            |ui| {
                panel.show_dock(ui, &mut width);
                panel.show_dialogs(ui.ctx());
            },
        );
        text.clear();
        for shape in &output.shapes {
            append(&shape.shape, &mut text);
        }
        output.textures_delta.clear();
    }
    assert!(text.contains("FOCUSVIEW AI"), "{text}");
    text
}
#[test]
fn ordinary_agent_startup_is_dormant_and_settings_contain_no_key_field() {
    let panel = Panel::new(&Settings::default());
    assert!(panel.backend.is_none());
    assert!(panel.task.is_none());
    assert!(!panel.needs_ui());
    let serialized = serde_json::to_value(&panel.settings).unwrap();
    assert!(serialized.get("api_key").is_none());
    assert!(serialized.get("key_input").is_none());
}

#[test]
fn short_request_review_keeps_both_actions_in_the_visible_footer() {
    fn visible(shape: &egui::epaint::Shape, clip: egui::Rect, label: &str) -> bool {
        match shape {
            egui::epaint::Shape::Text(text) => {
                text.galley.text() == label && clip.contains_rect(text.visual_bounding_rect())
            }
            egui::epaint::Shape::Vec(shapes) => {
                shapes.iter().any(|shape| visible(shape, clip, label))
            }
            _ => false,
        }
    }

    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.prompt = "A line of synthetic request details.\n".repeat(100);
    panel.begin_message(false).unwrap();
    settle(&mut panel);

    let context = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700., 340.));
    let mut output = egui::FullOutput::default();
    for time in [0., 1., 2.] {
        output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                panel.show_dialogs(ui.ctx());
            },
        );
        output.textures_delta.clear();
    }
    for label in ["Run local fixture once", "Decline"] {
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| { visible(&shape.shape, shape.clip_rect.intersect(screen), label) }),
            "Review action {label} is clipped"
        );
    }
}

#[test]
fn actual_password_widget_has_no_undo_or_plaintext_persistence() {
    #[derive(Default)]
    struct Storage(Option<String>);
    impl eframe::Storage for Storage {
        fn get_string(&self, _: &str) -> Option<String> {
            self.0.clone()
        }
        fn set_string(&mut self, _: &str, value: String) {
            self.0 = Some(value);
        }
        fn remove_string(&mut self, _: &str) {
            self.0 = None;
        }
        fn flush(&mut self) {}
    }
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.settings_visible = true;
    let key = "synthetic-private-widget-key";
    let context = egui::Context::default();
    for (time, value) in [(0., key), (2., "synthetic-replacement-key"), (4., "")] {
        panel.key_input = value.into();
        let mut output = context.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| panel.providers(ui.ctx()),
        );
        output.textures_delta.clear();
        let state =
            egui::text_edit::TextEditState::load(&context, egui::Id::new("cloud-credential-input"))
                .unwrap();
        assert!(
            !state
                .undoer()
                .has_undo(&(Default::default(), String::new()))
        );
        let mut storage = Storage::default();
        context.memory(|m| {
            eframe::Storage::set_string(&mut storage, "egui", ron::to_string(m).unwrap())
        });
        let memory = storage.0.unwrap();
        assert!(!memory.contains(key));
        assert!(!memory.contains("synthetic-replacement-key"));
    }
    let mut settings = Settings::default();
    settings.provider = Provider::Gemini;
    settings.skill = settings::Skill::Viewer;
    settings.models.get_mut(&Provider::Gemini).unwrap().chat = "private-choice".into();
    let roundtrip: Settings =
        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!(roundtrip.provider, Provider::Gemini);
    assert_eq!(roundtrip.skill, settings::Skill::Viewer);
    assert_eq!(roundtrip.selected().chat, "private-choice");
    assert!(!roundtrip.session_context);
}
#[test]
fn send_plain_message_uses_fixture_and_session_context_still_requires_review() {
    let fixture = Fixture::new();
    fixture.stream();
    let mut panel = fixture.panel();
    panel.begin_message(true).unwrap();
    settle(&mut panel);
    assert_eq!(panel.conversation.history().len(), 2);
    panel.prompt = "another message".into();
    panel.settings.session_context = true;
    panel.context = "folder information".into();
    panel.begin_message(true).unwrap();
    settle(&mut panel);
    assert!(panel.consent_open());
    assert_eq!(panel.conversation.history().len(), 2);
}
#[test]
fn no_transport_until_exact_review_and_fixture_chat_commits_only_success() {
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    assert!(panel.draft.is_some());
    assert!(panel.conversation.history().is_empty());
    panel
        .start("Local operation", |_, _| Ok(Output::Key(false)))
        .unwrap();
    assert_eq!(panel.approve(), Err(Error::InvalidRequest));
    assert!(panel.draft.is_some());
    settle(&mut panel);
    panel.decline();
    assert!(panel.conversation.history().is_empty());
    fixture.stream();
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    panel.approve().unwrap();
    settle(&mut panel);
    assert_eq!(panel.conversation.history().len(), 2);
    assert_eq!(
        panel.conversation.history()[1].content,
        "Local fixture reply"
    );
}
#[test]
fn changed_source_is_refused_before_transport_after_image_review() {
    let fixture = Fixture::new();
    let source = fixture.0.join("source.png");
    image::RgbaImage::from_pixel(20, 10, image::Rgba([10, 20, 30, 255]))
        .save(&source)
        .unwrap();
    let mut panel = fixture.panel();
    panel.attach = true;
    panel.current_input = Some(media::Input {
        path: source.clone(),
        edits: None,
    });
    panel.begin_message(false).unwrap();
    assert!(panel.image_permission.is_some());
    assert!(panel.task.is_none());
    let intent = panel.image_permission.take().unwrap();
    panel.prepare_intent(intent).unwrap();
    settle(&mut panel);
    assert!(panel.draft.as_ref().unwrap().review.attachment_bytes > 0);
    fs::write(source, b"changed source").unwrap();
    panel.approve().unwrap();
    settle(&mut panel);
    assert!(panel.conversation.history().is_empty());
    assert!(panel.status.contains("invalid or changed"));
}
#[test]
fn active_fixture_request_cancels_and_close_intent_does_not_bypass_editor_guard() {
    let fixture = Fixture::new();
    fixture.stream();
    fs::write(fixture.0.join("delay-ms.txt"), "25").unwrap();
    let mut panel = fixture.panel();
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    panel.approve().unwrap();
    let context = egui::Context::default();
    let close_commands = |panel: &mut Panel, requested| {
        let mut output = context.run_ui(Default::default(), |ui| {
            let ready = panel.guard_close(requested);
            crate::shutdown::finish_close(ui.ctx(), [ready], false, false);
        });
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .unwrap()
            .commands
            .into_iter()
            .filter(|command| {
                matches!(
                    command,
                    egui::ViewportCommand::Close | egui::ViewportCommand::CancelClose
                )
            })
            .collect::<Vec<_>>()
    };
    assert!(close_commands(&mut panel, false).is_empty());
    assert!(!panel.task.as_ref().unwrap().cancelled());
    assert!(matches!(
        close_commands(&mut panel, true).as_slice(),
        [egui::ViewportCommand::CancelClose]
    ));
    assert!(panel.task.as_ref().unwrap().cancelled());
    settle(&mut panel);
    assert!(matches!(
        close_commands(&mut panel, true).as_slice(),
        [egui::ViewportCommand::Close]
    ));
    assert!(panel.conversation.history().is_empty());
}

#[test]
fn cancelled_and_failed_progress_is_discarded_even_if_buffered_before_poll() {
    let fixture = Fixture::new();
    for cancelled in [false, true] {
        let mut panel = fixture.panel();
        let (ready, receive) = std::sync::mpsc::sync_channel(1);
        panel
            .start("Partial response", move |cancel, progress| {
                progress.append("Buffered uncommitted partial response");
                ready.send(()).unwrap();
                if cancelled {
                    while !cancel.is_cancelled() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(Error::Cancelled)
                } else {
                    Err(Error::InvalidResponse)
                }
            })
            .unwrap();
        receive.recv_timeout(Duration::from_secs(2)).unwrap();
        panel.streaming = "Previously displayed partial response".into();
        if cancelled {
            panel.stop();
            assert!(panel.streaming.is_empty());
        }
        settle(&mut panel);
        assert!(panel.streaming.is_empty());
        assert!(panel.conversation.history().is_empty());
        assert!(panel.task.is_none());
        let text = rendered_text(&mut panel);
        assert!(text.contains(&panel.status), "{text}");
        assert!(text.contains(if cancelled {
            "Stopped locally; completed saves are kept."
        } else {
            "The provider result could not be accepted."
        }));
        assert!(!text.contains("ASSISTANT · receiving"), "{text}");
        assert!(!text.contains("partial response"), "{text}");
    }
}

fn png_bytes() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(24, 12, image::Rgba([245, 85, 26, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}
fn tool_reply(name: &str, arguments: serde_json::Value) -> serde_json::Value {
    json!({"id":"tool-response-1","output":[{"type":"function_call","call_id":"call1","name":name,"arguments":arguments.to_string()}]})
}
#[test]
fn image_modes_do_not_depend_on_the_previously_selected_chat_skill() {
    let fixture = Fixture::new();
    let source = fixture.0.join("source.png");
    fs::write(&source, png_bytes()).unwrap();
    assert!(!fixture.0.join("skills").exists());
    for mode in [Mode::Generate, Mode::Edit] {
        let mut panel = fixture.panel();
        panel.settings.skill = settings::Skill::Custom;
        panel.mode = mode;
        panel.current_input = Some(media::Input {
            path: source.clone(),
            edits: None,
        });
        panel.begin_message(false).unwrap();
        if mode == Mode::Edit {
            let intent = panel.image_permission.take().unwrap();
            panel.prepare_intent(intent).unwrap();
        }
        settle(&mut panel);
        assert!(panel.draft.is_some(), "{}", panel.status);
        assert_eq!(
            panel.draft.as_ref().unwrap().source.is_some(),
            mode == Mode::Edit
        );
        let text = rendered_text(&mut panel);
        assert!(text.contains("Review provider request"), "{text}");
        assert!(text.contains(mode.label()), "{text}");
        assert!(text.contains("Local fixture only"), "{text}");
        panel.decline();
    }
}
#[test]
fn generated_preview_is_unsaved_until_explicit_copy_and_never_overwrites() {
    let fixture = Fixture::new();
    let value = json!({"data":[{"b64_json":STANDARD.encode(png_bytes())}]});
    fs::write(fixture.0.join("openai-image.json"), value.to_string()).unwrap();
    let mut panel = fixture.panel();
    panel.mode = Mode::Generate;
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    assert!(panel.generated.is_none());
    panel.approve().unwrap();
    settle(&mut panel);
    assert_eq!(panel.generated.as_ref().unwrap().size(), [24, 12]);
    assert!(panel.last_copy.is_none());
    let destination = fixture.0.join("new-copy.png");
    panel.output_path = destination.to_string_lossy().into_owned();
    assert!(!destination.exists());
    panel.save_preview().unwrap();
    settle(&mut panel);
    assert_eq!(
        panel.last_copy.as_deref(),
        Some(destination.canonicalize().unwrap().as_path())
    );
    let original = fs::read(&destination).unwrap();
    panel.save_preview().unwrap();
    settle(&mut panel);
    assert_eq!(fs::read(&destination).unwrap(), original);
    assert!(panel.status.contains("new, unused PNG path"));
    assert!(panel.generated.is_some());
    panel.hide();
    assert!(panel.generated.is_none());
    assert!(panel.status.contains("discarded"));
    assert_eq!(fs::read_dir(fixture.0.join("previews")).unwrap().count(), 0);
    let text = rendered_text(&mut panel);
    assert!(text.contains("Unsaved preview discarded. Saved copies are kept."));
    assert!(!text.contains("Copy could not be saved."));
    assert_eq!(fs::read(&destination).unwrap(), original);
}
#[test]
fn viewer_tool_uses_the_real_action_registry_and_continuation_needs_review() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("openai-chat.json"),
        tool_reply("viewer_fit", json!({})).to_string(),
    )
    .unwrap();
    let mut panel = fixture.panel();
    panel.settings.skill = settings::Skill::Viewer;
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    panel.approve().unwrap();
    settle(&mut panel);
    let Action::Viewer(call) = panel.action.take().unwrap() else {
        panic!("expected viewer action")
    };
    let mut components = crate::components_ui::Panel::new(&std::collections::BTreeMap::new());
    components.begin_frame(true, true);
    let result = components.invoke_arguments(
        focusview_agent::turn::viewer_action_id(&call.name).unwrap(),
        std::collections::BTreeMap::new(),
        focusview_components::actions::Source::Agent,
    );
    assert_eq!(
        result.outcome,
        focusview_components::actions::Outcome::Succeeded
    );
    assert_eq!(components.drain(), [crate::components_ui::Command::Fit]);
    panel.viewer_result(chat::ToolOutput {
        id: call.id,
        name: call.name,
        output: json!({"outcome":"Succeeded"}),
    });
    assert!(panel.task.is_none());
    assert!(panel.draft.is_some());
    assert!(panel.conversation.history().is_empty());
    fs::write(
        fixture.0.join("openai-chat.json"),
        json!({"id":"r2","output_text":"Fitted current image"}).to_string(),
    )
    .unwrap();
    panel.approve().unwrap();
    settle(&mut panel);
    assert_eq!(panel.conversation.history().len(), 2);
}
#[test]
fn matrix_generation_download_and_continuation_have_separate_reviews() {
    let fixture = Fixture::new();
    let skills = fixture.0.join("skills").join("custom");
    fs::create_dir_all(&skills).unwrap();
    fs::write(
        skills.join("SKILL.md"),
        "# FocusView Workflow\nSynthetic test guidance",
    )
    .unwrap();
    fs::write(
        fixture.0.join("openai-chat.json"),
        tool_reply(
            matrix::TOOL_NAME,
            json!({"prompt":"Synthetic scene","aspect_ratio":"1:1"}),
        )
        .to_string(),
    )
    .unwrap();
    let mut panel = fixture.panel();
    panel.settings.skill = settings::Skill::Custom;
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    panel.approve().unwrap();
    settle(&mut panel);
    assert!(matches!(
        panel.draft.as_ref().unwrap().kind,
        DraftKind::Matrix(_)
    ));
    assert!(panel.task.is_none());
    // Declining the paid step creates only a reviewed cancelled-tool result.
    panel.decline();
    let DraftKind::Chat(turn) = &panel.draft.as_ref().unwrap().kind else {
        panic!("expected continuation review")
    };
    assert_eq!(
        turn.request.outputs[0].output["status"],
        "cancelled_by_user"
    );
    panel.decline();
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    panel.approve().unwrap();
    settle(&mut panel);
    fs::write(
        fixture.0.join("minimax-matrix.json"),
        json!({"success_items":[{"output_url":"https://cdn.example.invalid/synthetic.png"}]})
            .to_string(),
    )
    .unwrap();
    panel.approve().unwrap();
    settle(&mut panel);
    assert!(matches!(
        panel.draft.as_ref().unwrap().kind,
        DraftKind::Download(_)
    ));
    assert!(panel.generated.is_none());
    fs::write(fixture.0.join("minimax-download.bin"), png_bytes()).unwrap();
    panel.approve().unwrap();
    settle(&mut panel);
    assert!(panel.generated.is_some());
    assert!(panel.last_copy.is_none());
    let DraftKind::Chat(turn) = &panel.draft.as_ref().unwrap().kind else {
        panic!("expected final continuation review")
    };
    assert_eq!(turn.request.outputs[0].output["status"], "preview_ready");
    assert_eq!(turn.request.outputs[0].output["saved"], false);
    assert!(panel.task.is_none());
    fs::write(
        fixture.0.join("openai-chat.json"),
        json!({"id":"r2","output_text":"Unsaved preview is ready"}).to_string(),
    )
    .unwrap();
    panel.approve().unwrap();
    settle(&mut panel);
    assert_eq!(panel.conversation.history().len(), 2);
}
#[test]
fn frozen_context_and_image_intent_are_not_replaced_by_later_navigation() {
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.settings.session_context = true;
    panel.context = "Frozen synthetic filename".into();
    panel.begin_message(false).unwrap();
    settle(&mut panel);
    panel.sync_input(None, "Later synthetic filename".into());
    assert_eq!(
        panel.draft.as_ref().unwrap().context,
        "Frozen synthetic filename"
    );
    panel.decline();
    let path = fixture.0.join("source.png");
    fs::write(&path, png_bytes()).unwrap();
    panel.attach = true;
    panel.current_input = Some(media::Input { path, edits: None });
    panel.begin_message(false).unwrap();
    assert!(panel.image_permission.is_some());
    panel.sync_input(None, String::new());
    assert!(panel.image_permission.is_none());
    assert!(panel.task.is_none());
    assert!(panel.draft.is_none());
}

#[test]
fn dock_responsive_footer_places_shield_and_sparkle_side_by_side_when_wide_and_stacks_when_narrow()
{
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.visible = true;
    let ctx = egui::Context::default();
    crate::viewer::Viewer::set_theme(&ctx);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 760.));
    let measure = |panel: &mut Panel, width: &mut f32, time_base: f64| {
        let mut nodes = std::collections::HashMap::new();
        let mut text = String::new();
        for step in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time_base + f64::from(step)),
                    ..Default::default()
                },
                |ui| {
                    panel.show_dock(ui, width);
                },
            );
            text.clear();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    text.push_str(t.galley.text());
                    text.push('\n');
                }
            }
            out.textures_delta.clear();
            if let Some(tree) = out.platform_output.accesskit_update {
                nodes.extend(tree.nodes);
            }
        }
        assert!(
            !text.contains("Agent access"),
            "Redundant Agent access label must not render: {text}"
        );
        let rect_of = |label: &str| {
            let b = nodes
                .values()
                .find(|n| n.label() == Some(label))
                .unwrap_or_else(|| panic!("Missing {label}"))
                .bounds()
                .unwrap();
            egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            )
        };
        (
            rect_of("Agent image permissions"),
            rect_of("AI provider and message options"),
            rect_of("Choose image…"),
            rect_of("Send message"),
        )
    };

    // Expanded/default (>= 290 px): Shield and Sparkle sit side-by-side on the same row.
    let mut wide = 308.;
    let (shield, sparkle, attach, send) = measure(&mut panel, &mut wide, 0.);
    assert!(
        (shield.center().y - sparkle.center().y).abs() < 1.0
            && (attach.center().y - sparkle.center().y).abs() < 1.0
            && (send.center().y - sparkle.center().y).abs() < 1.0,
        "Expected side-by-side footer row at {wide}: shield={shield:?}, sparkle={sparkle:?}"
    );
    assert!(shield.right() <= sparkle.left() + 0.5);

    // Narrow (< 290 px): Shield stacks cleanly onto its own row above Sparkle without overlap.
    let mut narrow = 248.;
    let (shield_n, sparkle_n, _, _) = measure(&mut panel, &mut narrow, 4.);
    assert!(
        shield_n.bottom() <= sparkle_n.top() + 0.5,
        "Expected stacked footer rows at {narrow}: shield={shield_n:?}, sparkle={sparkle_n:?}"
    );

    // Widened back (>= 290 px): snaps back side-by-side.
    let mut widened = 296.;
    let (shield_w, sparkle_w, _, _) = measure(&mut panel, &mut widened, 8.);
    assert!(
        (shield_w.center().y - sparkle_w.center().y).abs() < 1.0,
        "Expected snap back to side-by-side at {widened}: shield={shield_w:?}, sparkle={sparkle_w:?}"
    );
}

#[test]
fn configured_providers_populate_dynamic_models_and_live_refresh_falls_back_gracefully() {
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.configured_providers = Some(std::collections::BTreeSet::from([
        Provider::OpenAI,
        Provider::Claude,
    ]));
    assert_eq!(
        panel.configured_provider_list(),
        vec![Provider::OpenAI, Provider::Claude]
    );
    assert!(
        panel
            .available_models(Provider::OpenAI)
            .contains(&"gpt-5".to_owned())
    );
    assert!(
        panel
            .available_models(Provider::Claude)
            .contains(&"claude-sonnet-5".to_owned())
    );

    // Live refresh falls back gracefully to curated models when endpoint/fixture is absent,
    // without touching panel.task.
    panel.refresh_live_models();
    assert!(panel.task.is_none());
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while panel.catalog_task.is_some() {
        panel.poll(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        panel
            .available_models(Provider::OpenAI)
            .contains(&"gpt-5".to_owned())
    );

    // When live /v1/models JSON is returned, live_models populates non-blockingly.
    fs::write(
        fixture.0.join("openai-models.json"),
        json!({"data":[{"id":"gpt-5-live-pro"},{"id":"o4-mini"}]}).to_string(),
    )
    .unwrap();
    panel.refresh_live_models();
    assert!(panel.task.is_none());
    while panel.catalog_task.is_some() {
        panel.poll(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        panel
            .available_models(Provider::OpenAI)
            .contains(&"gpt-5-live-pro".to_owned())
    );
}

#[test]
fn viewport_context_formats_active_file_folder_and_siblings() {
    let vp = ViewportContext {
        current_file: Some("batch_32_prompt_0003.png".into()),
        index_in_folder: Some((3, 42)),
        folder_name: Some("Pasta_Shoot".into()),
        folder_path: Some("D:\\Photos\\Pasta_Shoot".into()),
        dimensions: Some([4096, 2731]),
        file_bytes: Some(5_242_880),
        is_favorite: true,
        in_editor: false,
        compare_file: Some("batch_32_prompt_0001.png".into()),
        sibling_files: vec![
            "batch_32_prompt_0001.png".into(),
            "batch_32_prompt_0002.png".into(),
            "batch_32_prompt_0003.png".into(),
        ],
        ..Default::default()
    };
    let formatted = vp.format_for_prompt();
    assert!(formatted.contains("batch_32_prompt_0003.png (3 of 42 in folder)"));
    assert!(formatted.contains("4096x2731 px"));
    assert!(formatted.contains("5.0 MB"));
    assert!(formatted.contains("marked Favorite"));
    assert!(formatted.contains("Current folder: Pasta_Shoot"));
    assert!(formatted.contains("Compare pane file: batch_32_prompt_0001.png"));
    assert!(formatted.contains("batch_32_prompt_0002.png"));
}

#[test]
fn slash_commands_match_prefix_and_keywords() {
    let all = presets::matching_slash_commands("/");
    assert_eq!(all.len(), presets::SLASH_COMMANDS.len());
    let stock = presets::matching_slash_commands("/st");
    assert_eq!(stock.len(), 1);
    assert_eq!(stock[0].command, "/stock");
    let kw = presets::matching_slash_commands("/key");
    assert_eq!(kw.len(), 1);
    assert_eq!(kw[0].command, "/keywords");
    assert!(presets::matching_slash_commands("hello /stock").is_empty());
    assert!(presets::matching_slash_commands("/stock with args").is_empty());
}

#[test]
fn rendered_markdown_strips_leaked_temp_links_and_keeps_metadata_card() {
    let fixture = Fixture::new();
    let mut panel = fixture.panel();
    panel.viewport.current_file = Some("batch_32_prompt_0003.png".into());
    panel.transcript.push(history::ChatEntry {
        role: "ASSISTANT".into(),
        content: "Warm light in [image-1.jpg](file:///C:/Users/Example/AppData/Local/FocusViewRust/agent-previews/cli-1/image-1.jpg) with *garganelli* ridges.\n\n```focusview-metadata\n{\"title\":\"Handmade Garganelli Pasta\",\"category\":\"Food\",\"keywords\":[\"garganelli\",\"pasta\",\"flour\"]}\n```".into(),
        model: Some("gemini-4-neon-high".into()),
        attachments: vec![],
        attachment_paths: vec![],
    });
    let text = rendered_text(&mut panel);
    assert!(text.contains("batch_32_prompt_0003.png"), "{text}");
    assert!(!text.contains("agent-previews"), "{text}");
    assert!(text.contains("STOCK METADATA"), "{text}");
    assert!(text.contains("Handmade Garganelli Pasta"), "{text}");
    assert!(text.contains("Copy keywords"), "{text}");
}
