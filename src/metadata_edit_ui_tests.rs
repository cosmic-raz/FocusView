use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};
fn frame(
    dialog: &mut Dialog,
    ctx: &egui::Context,
    scale: f32,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Action) {
    ctx.set_pixels_per_point(scale);
    let mut action = Action::Pending;
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1050. / scale, 580. / scale),
            )),
            events,
            ..Default::default()
        },
        |_| action = dialog.show(ctx),
    );
    out.textures_delta.clear();
    (out, action)
}
fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![
        egui::Event::ModifiersChanged(modifiers),
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        },
    ]
}
#[test]
fn captured_metadata_dialog_names_focus_native_value_and_escape_work_at_three_scales() {
    let path = std::env::temp_dir().join(format!(
        "focusview-metadata-dialog-{}-{}.png",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    image::RgbaImage::from_pixel(1, 1, image::Rgba([23, 34, 45, 255]))
        .save(&path)
        .unwrap();
    let info = Arc::new(
        focusview_metadata_windows::info::read(&path, &AtomicBool::new(false), ".").unwrap(),
    );
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut dialog = Dialog::new(info.clone(), Property::Title).unwrap();
        frame(&mut dialog, &ctx, scale, vec![]);
        let (out, _) = frame(&mut dialog, &ctx, scale, vec![]);
        let update = out.platform_output.accesskit_update.unwrap();
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, n)| n.role() == egui::accesskit::Role::Dialog
                    && n.label() == Some("EDIT IMAGE METADATA")
                    && n.is_modal())
        );
        let id = ctx.memory(|m| m.focused()).unwrap();
        assert_eq!(id, egui::Id::new("metadata-edit-value"));
        let value = "Owned বাংলা title";
        let (_, action) = frame(
            &mut dialog,
            &ctx,
            scale,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::SetValue,
                    target_node: egui::accesskit::NodeId(id.value()),
                    target_tree: egui::accesskit::TreeId::ROOT,
                    data: Some(egui::accesskit::ActionData::Value(value.into())),
                },
            )],
        );
        assert!(matches!(action, Action::Pending));
        assert_eq!(dialog.text, value);
        assert_eq!(dialog.captured.source.path(), path);
        dialog.set_error(
            "The date or metadata could not be saved. Correct the retained draft before retrying. "
                .repeat(8),
        );
        frame(&mut dialog, &ctx, scale, vec![]);
        let (out, _) = frame(&mut dialog, &ctx, scale, vec![]);
        for label in ["SAVE METADATA", "CANCEL"] {
            let (clip, bounds) = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                        Some((shape.clip_rect, text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing action {label}"));
            assert!(
                clip.expand(0.5).contains_rect(bounds)
                    && ctx.content_rect().expand(0.5).contains_rect(bounds),
                "Action {label} clipped after validation error at {scale}: {bounds:?} in {clip:?}"
            );
        }
        for modifiers in [egui::Modifiers::NONE, egui::Modifiers::SHIFT] {
            for _ in 0..9 {
                let (out, _) = frame(
                    &mut dialog,
                    &ctx,
                    scale,
                    key(egui::Key::Tab, true, modifiers),
                );
                let focus = ctx.memory(|m| m.focused()).unwrap();
                let node = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|(id, _)| id.0 == focus.value())
                    .unwrap();
                assert!(
                    ["TITLE", "SAVE METADATA", "CANCEL"]
                        .contains(&node.1.label().unwrap_or("MISSING"))
                );
                frame(
                    &mut dialog,
                    &ctx,
                    scale,
                    key(egui::Key::Tab, false, modifiers),
                );
            }
        }
        let (_, action) = frame(
            &mut dialog,
            &ctx,
            scale,
            key(egui::Key::Escape, true, egui::Modifiers::NONE),
        );
        assert!(matches!(action, Action::Cancel));
    }
    assert!(info.source.still_matches(&AtomicBool::new(false)).unwrap());
    let absolute = path.canonicalize().unwrap();
    assert_eq!(
        absolute.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        PathBuf::from(&absolute)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("focusview-metadata-dialog-")
    );
    fs::remove_file(absolute).unwrap();
}
