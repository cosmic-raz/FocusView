//! Virtualized, keyboard-accessible result page; never opens or reads a file.
use super::*;
#[derive(Default)]
pub(super) struct State {
    focus: Option<egui::Id>,
    scroll_to: Option<usize>,
    request_focus: bool,
    #[cfg(test)]
    rows: std::collections::HashMap<PathBuf, egui::Rect>,
}
impl LibraryPanel {
    pub(super) fn results(&mut self, ui: &mut Ui, viewport_height: f32) -> Option<Intent> {
        let mut intent = None;
        let mut selected = None;
        let view = self.view.as_ref()?;
        let can_select = self.query_at.is_none() && !self.busy && !self.stopping;
        let mut recycle = false;
        // A complete press/release chord can arrive in one native frame. Its
        // final modifier state no longer describes the selection gesture.
        let (navigation, click_shift, held_shift) = ui.input(|i| {
            let navigation = i.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if matches!(
                    key,
                    egui::Key::ArrowDown
                        | egui::Key::ArrowUp
                        | egui::Key::Home
                        | egui::Key::End
                        | egui::Key::PageDown
                        | egui::Key::PageUp
                ) =>
                {
                    Some((*key, modifiers.shift))
                }
                _ => None,
            });
            let click_shift = i
                .events
                .iter()
                .rev()
                .find_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers,
                        ..
                    } => Some(modifiers.shift),
                    _ => None,
                })
                .unwrap_or(i.modifiers.shift);
            (navigation, click_shift, i.modifiers.shift)
        });
        if !held_shift && !click_shift && !navigation.is_some_and(|(_, shift)| shift) {
            self.slide_selection.release_range();
        }
        #[cfg(test)]
        self.results.rows.clear();
        if ui.is_enabled()
            && self
                .results
                .focus
                .is_some_and(|id| ui.memory(|m| m.focused()) == Some(id))
            && let Some(index) = self.selected.as_ref().and_then(|p| {
                view.entries
                    .iter()
                    .position(|e| path_key(&e.path) == path_key(p))
            })
        {
            if can_select
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space))
                && let Err(error) = self
                    .slide_selection
                    .toggle_entry(view.offset + index, &view.entries[index])
            {
                self.status = error;
            }
            if can_select
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::A))
                && let Err(error) = self.slide_selection.page(view)
            {
                self.status = error;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                intent = Some(Intent::Open(view.entries[index].path.clone()));
            }
            if can_select && !egui::Popup::is_any_open(ui.ctx()) {
                recycle = ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
            }
            let next = navigation.map(|(key, shift)| {
                let next = match key {
                    egui::Key::ArrowDown => index.saturating_add(1),
                    egui::Key::ArrowUp => index.saturating_sub(1),
                    egui::Key::Home => 0,
                    egui::Key::End => view.entries.len() - 1,
                    egui::Key::PageDown => index.saturating_add(10),
                    egui::Key::PageUp => index.saturating_sub(10),
                    _ => unreachable!("navigation keys filtered above"),
                };
                (next, shift)
            });
            if let Some((next, shift)) = next {
                // We handle this collection's navigation, including the first key
                // after a mouse click, before a focus-lock filter has a prior frame.
                ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                let next = next.min(view.entries.len() - 1);
                let entry = &view.entries[next];
                if can_select && shift {
                    if let Err(error) = self.slide_selection.shift_range(view, index, next) {
                        self.status = error;
                    }
                } else if can_select {
                    self.slide_selection.focus(&entry.path);
                }
                self.selected = Some(entry.path.clone());
                self.tags = entry.tags.join(", ");
                self.results.scroll_to = Some(next);
                self.results.request_focus = true;
            }
        }
        let height = ui.spacing().interact_size.y;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("library-result-rows")
            .auto_shrink([false, false])
            .min_scrolled_height(0.)
            .max_height(viewport_height);
        if let Some(index) = self.results.scroll_to.take() {
            scroll = scroll
                .vertical_scroll_offset(index as f32 * (height + ui.spacing().item_spacing.y));
        }
        let moving_focus = self.results.request_focus;
        scroll.show_rows(ui, height, view.entries.len(), |ui, range| {
            for index in range {
                let entry = &view.entries[index];
                let is_selected = self
                    .selected
                    .as_ref()
                    .is_some_and(|p| path_key(p) == path_key(&entry.path));
                crate::ui_fonts::request(ui.ctx(), &entry.name());
                let duplicate = view.duplicate_labels.get(&path_key(&entry.path));
                let label = format!(
                    "{} · {:?} · {} bytes · {}★{}",
                    entry.name(),
                    entry.kind,
                    entry.bytes,
                    entry.rating,
                    duplicate.map_or(String::new(), |s| format!(" · {s}"))
                );
                let hit = ui
                    .push_id(&entry.path, |ui| {
                        let mut included = self.slide_selection.contains(&entry.path);
                        let background = ui.painter().add(egui::Shape::Noop);
                        let row = ui.horizontal(|ui| {
                            let check = ui
                                .scope(|ui| {
                                    ui.spacing_mut().icon_width = 20.;
                                    let widgets = &mut ui.visuals_mut().widgets;
                                    for style in [
                                        &mut widgets.inactive,
                                        &mut widgets.hovered,
                                        &mut widgets.active,
                                    ] {
                                        style.corner_radius = 4.into();
                                        if included {
                                            style.bg_fill = egui::Color32::from_rgb(96, 205, 255);
                                            style.bg_stroke = egui::Stroke::NONE;
                                            style.fg_stroke.color = egui::Color32::from_gray(18);
                                        } else {
                                            style.bg_fill = egui::Color32::TRANSPARENT;
                                            style.bg_stroke = egui::Stroke::new(
                                                1.,
                                                egui::Color32::from_gray(124),
                                            );
                                        }
                                    }
                                    ui.add_enabled(
                                        can_select,
                                        egui::Checkbox::without_text(&mut included),
                                    )
                                })
                                .inner;
                            check.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::Checkbox,
                                    can_select,
                                    included,
                                    format!("Select {} for library actions", entry.name()),
                                )
                            });
                            if check.changed()
                                && let Err(error) = self
                                    .slide_selection
                                    .toggle_entry(view.offset + index, entry)
                            {
                                self.status = error;
                            }
                            result_row::show(
                                ui,
                                entry,
                                &label,
                                duplicate.map(String::as_str),
                                included,
                                height,
                            )
                        });
                        if included {
                            ui.painter().set(
                                background,
                                egui::epaint::RectShape::filled(
                                    row.response.rect,
                                    3.,
                                    egui::Color32::from_gray(32),
                                ),
                            );
                        }
                        row.inner
                    })
                    .inner
                    .on_hover_text(entry.path.to_string_lossy());
                #[cfg(test)]
                self.results.rows.insert(entry.path.clone(), hit.rect);
                if hit.clicked() {
                    if can_select {
                        let result = if click_shift {
                            let from = self
                                .selected
                                .as_ref()
                                .and_then(|p| {
                                    view.entries.iter().position(|e| {
                                        focusview_slideshow::path_key(&e.path)
                                            == focusview_slideshow::path_key(p)
                                    })
                                })
                                .unwrap_or(index);
                            self.slide_selection.shift_range(view, from, index)
                        } else {
                            self.slide_selection
                                .toggle_entry(view.offset + index, entry)
                        };
                        if let Err(error) = result {
                            self.status = error;
                        }
                    }
                    hit.request_focus();
                }
                if self.results.request_focus && is_selected {
                    hit.request_focus();
                    self.results.focus = Some(hit.id);
                    self.results.request_focus = false;
                }
                if hit.clicked() || hit.has_focus() {
                    self.results.focus = Some(hit.id);
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            hit.id,
                            egui::EventFilter {
                                vertical_arrows: true,
                                ..Default::default()
                            },
                        )
                    });
                    if !is_selected && (!moving_focus || hit.clicked()) {
                        selected = Some((entry.path.clone(), entry.tags.join(", ")));
                    }
                }
                if hit.double_clicked() {
                    intent = Some(Intent::Open(entry.path.clone()));
                }
            }
        });
        if let Some((path, tags)) = selected {
            self.selected = Some(path);
            self.tags = tags;
        }
        self.page_controls(ui);
        if recycle {
            self.selected_file_intent(crate::library_jobs::Kind::Recycle)
        } else {
            intent
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(
        panel: &mut LibraryPanel,
        ctx: &egui::Context,
        mut events: Vec<egui::Event>,
    ) -> Option<Intent> {
        let mut intent = None;
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                egui::Event::Key { modifiers, .. }
                | egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| intent = panel.results(ui, 240.),
        );
        output.textures_delta.clear(); // Headless harness intentionally has no renderer.
        intent
    }
    #[test]
    fn populated_library_keeps_result_rows_and_both_action_rows_painted() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
        let mut panel = synthetic(4);
        panel.visible = true;
        panel.enabled = true;
        let view = panel.view.as_mut().unwrap();
        view.matches = view.entries.len();
        view.total = view.entries.len();
        let long_root = "C:/owned roots/An exceptionally long synthetic watched folder path/With multiple child segments/Another long component/Photos";
        view.roots = vec![PathBuf::from(long_root)];
        let size = egui::vec2(1139., 586.);
        let mut output = egui::FullOutput::default();
        for _ in 0..4 {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |_| {
                    panel.show(&ctx, size.y - 116.);
                },
            );
            frame.textures_delta.clear(); // This headless test does not render textures.
            output = frame;
        }
        let painted = |label: &str| {
            output.shapes.iter().any(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return false;
                };
                text.galley.text() == label
                    && shape
                        .clip_rect
                        .expand(0.5)
                        .contains_rect(text.visual_bounding_rect())
            })
        };
        for label in [
            "photo0000.png",
            "Add",
            "Rebuild",
            "Remove",
            "Import…",
            "Rate",
            "Album…",
            "Open",
            "Batch copies…",
            "Selected…",
            "4 results",
        ] {
            assert!(painted(label), "{label} is not fully painted");
        }
        let center_y = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center().y)
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert!((center_y("Add") - center_y("Rebuild")).abs() <= 1.);
        assert!((center_y("Add") - center_y("Remove")).abs() <= 1.);
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }
    fn synthetic(count: usize) -> LibraryPanel {
        let entries: Vec<_> = (0..count)
            .map(|i| focusview_library::Entry {
                path: PathBuf::from(format!("C:/synthetic/photo{i:04}.png")),
                root: PathBuf::from("C:/synthetic"),
                bytes: 1,
                modified_ms: 1,
                modified_subsec_ns: 0,
                created_ms: 1,
                metadata: Default::default(),
                identity: None,
                rating: 0,
                tags: vec![],
                kind: focusview_library::MediaKind::Photo,
            })
            .collect();
        LibraryPanel {
            view: Some(View {
                generation: 1,
                total: count + 3,
                matches: count + 3,
                roots: vec![],
                albums: vec![],
                entries,
                offset: 0,
                duplicates_only: false,
                duplicates: None,
                duplicate_labels: Default::default(),
                places: None,
            }),
            ..Default::default()
        }
    }
    fn click(
        panel: &mut LibraryPanel,
        ctx: &egui::Context,
        index: usize,
        modifiers: egui::Modifiers,
    ) {
        let path = panel.view.as_ref().unwrap().entries[index].path.clone();
        let pos = panel.results.rows[&path].center();
        for pressed in [true, false] {
            frame(
                panel,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
            );
        }
    }
    fn range_key(key_code: egui::Key) -> egui::Event {
        let mut event = key(key_code);
        if let egui::Event::Key { modifiers, .. } = &mut event {
            *modifiers = egui::Modifiers::SHIFT;
        }
        event
    }
    #[test]
    fn a_shift_navigation_press_keeps_its_modifiers_when_released_before_the_frame() {
        let mut panel = synthetic(4);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        frame(&mut panel, &ctx, vec![]);
        frame(&mut panel, &ctx, vec![]);
        click(&mut panel, &ctx, 0, egui::Modifiers::NONE);
        let mut release = range_key(egui::Key::ArrowDown);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        frame(
            &mut panel,
            &ctx,
            vec![
                range_key(egui::Key::ArrowDown),
                release,
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ],
        );
        let paths: Vec<_> = panel
            .view
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .take(2)
            .map(|entry| entry.path.clone())
            .collect();
        assert_eq!(panel.selected.as_ref(), paths.last());
        assert_eq!(
            panel.slide_selection.snapshot(),
            paths,
            "the key press's Shift modifier must extend the native selection"
        );
    }
    #[test]
    fn a_shift_pointer_release_keeps_its_modifiers_when_released_before_the_frame() {
        let mut panel = synthetic(4);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        frame(&mut panel, &ctx, vec![]);
        frame(&mut panel, &ctx, vec![]);
        click(&mut panel, &ctx, 0, egui::Modifiers::NONE);
        let paths: Vec<_> = panel
            .view
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .take(3)
            .map(|entry| entry.path.clone())
            .collect();
        let pos = panel.results.rows[&paths[2]].center();
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::SHIFT,
        };
        frame(
            &mut panel,
            &ctx,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        frame(
            &mut panel,
            &ctx,
            vec![
                pointer(false),
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ],
        );
        assert_eq!(panel.selected.as_ref(), paths.last());
        assert_eq!(panel.slide_selection.snapshot(), paths);
    }
    #[test]
    fn multiple_selection_plain_click_shift_arrows_range_shrink_and_ctrl_click_keep_captured_order()
    {
        let mut panel = synthetic(12);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        frame(&mut panel, &ctx, vec![]);
        frame(&mut panel, &ctx, vec![]);
        let paths: Vec<_> = panel
            .view
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .map(|e| e.path.clone())
            .collect();
        click(&mut panel, &ctx, 0, egui::Modifiers::NONE);
        assert_eq!(panel.slide_selection.snapshot(), paths[..1]);
        frame(&mut panel, &ctx, vec![range_key(egui::Key::ArrowDown)]);
        assert_eq!(panel.slide_selection.snapshot(), paths[..2]);
        frame(&mut panel, &ctx, vec![range_key(egui::Key::ArrowDown)]);
        assert_eq!(panel.slide_selection.snapshot(), paths[..3]);
        frame(&mut panel, &ctx, vec![range_key(egui::Key::ArrowUp)]);
        assert_eq!(
            panel.slide_selection.snapshot(),
            paths[..2],
            "shrinking keeps the gesture's preexisting selection"
        );
        frame(&mut panel, &ctx, vec![key(egui::Key::ArrowDown)]);
        assert_eq!(panel.selected.as_ref(), Some(&paths[2]));
        assert_eq!(
            panel.slide_selection.snapshot(),
            paths[..2],
            "plain arrows only move focus"
        );
        click(&mut panel, &ctx, 5, egui::Modifiers::SHIFT);
        assert_eq!(panel.slide_selection.snapshot(), paths[..6]);
        click(&mut panel, &ctx, 3, egui::Modifiers::SHIFT);
        assert_eq!(panel.slide_selection.snapshot(), paths[..4]);
        click(&mut panel, &ctx, 9, egui::Modifiers::CTRL);
        let mut expected = paths[..4].to_vec();
        expected.push(paths[9].clone());
        assert_eq!(panel.slide_selection.snapshot(), expected);
        click(&mut panel, &ctx, 3, egui::Modifiers::NONE);
        expected.remove(3);
        assert_eq!(panel.slide_selection.snapshot(), expected);
        assert_eq!(
            panel
                .slide_selection
                .file_snapshot()
                .unwrap()
                .iter()
                .map(|p| p.path.clone())
                .collect::<Vec<_>>(),
            expected
        );
        panel.query_at = Some(Instant::now() + Duration::from_secs(10));
        click(&mut panel, &ctx, 5, egui::Modifiers::SHIFT);
        assert_eq!(
            panel.slide_selection.snapshot(),
            expected,
            "stale pending-query rows cannot change a range"
        );
        assert!(panel.service.is_none() && panel.watch.is_none());
    }
    #[test]
    fn mouse_selection_hands_off_keyboard_focus_across_virtualized_rows_and_enter_opens() {
        let mut panel = synthetic(500);
        let entries = &panel.view.as_ref().unwrap().entries;
        let (first, second, last) = (
            entries[0].path.clone(),
            entries[1].path.clone(),
            entries[499].path.clone(),
        );
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        frame(&mut panel, &ctx, vec![]);
        frame(&mut panel, &ctx, vec![]);
        assert!(
            panel.results.rows.len() < 32,
            "only viewport rows should be rendered"
        );
        let pos = panel.results.rows[&first].center();
        frame(
            &mut panel,
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        frame(
            &mut panel,
            &ctx,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        assert_eq!(panel.selected.as_ref(), Some(&first));
        assert_eq!(
            ctx.memory(|m| m.focused()),
            panel.results.focus,
            "mouse selection must own keyboard focus"
        );
        frame(&mut panel, &ctx, vec![key(egui::Key::ArrowDown)]);
        assert_eq!(panel.selected.as_ref(), Some(&second));
        frame(&mut panel, &ctx, vec![key(egui::Key::End)]);
        assert_eq!(panel.selected.as_ref(), Some(&last));
        assert!(
            panel.results.rows.contains_key(&last),
            "keyboard scroll must materialize the last row"
        );
        frame(&mut panel, &ctx, vec![key(egui::Key::Home)]);
        assert_eq!(panel.selected.as_ref(), Some(&first));
        frame(&mut panel, &ctx, vec![key(egui::Key::Space)]);
        assert!(
            panel.slide_selection.snapshot().is_empty(),
            "Space toggles off the plainly clicked item"
        );
        frame(&mut panel, &ctx, vec![key(egui::Key::Space)]);
        assert_eq!(
            panel.slide_selection.snapshot(),
            std::slice::from_ref(&first)
        );
        let mut select_all = key(egui::Key::A);
        if let egui::Event::Key { modifiers, .. } = &mut select_all {
            *modifiers = egui::Modifiers::CTRL;
        }
        frame(&mut panel, &ctx, vec![select_all]);
        assert_eq!(panel.slide_selection.len(), 500);
        assert_eq!(panel.slide_selection.snapshot().first(), Some(&first));
        assert_eq!(panel.slide_selection.snapshot().last(), Some(&last));
        let mut output = ctx.run_ui(Default::default(), |ui| {
            panel.results(ui, 240.);
        });
        output.textures_delta.clear();
        let node = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.label() == Some("Select photo0000.png for library actions"))
            .expect("checkbox must expose its filename to accessibility");
        assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::True));
        assert!(!node.is_disabled());
        let bounds = node.bounds().unwrap();
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) / 2.) as f32,
            ((bounds.y0 + bounds.y1) / 2.) as f32,
        );
        for pressed in [true, false] {
            frame(
                &mut panel,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert_eq!(panel.slide_selection.len(), 499);
        assert!(!panel.slide_selection.contains(&first));
        // Stale rows remain readable but cannot change the pending query's selection.
        panel.query_at = Some(Instant::now() + Duration::from_secs(10));
        let before = panel.slide_selection.snapshot();
        for pressed in [true, false] {
            frame(
                &mut panel,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert_eq!(panel.slide_selection.snapshot(), before);
        panel.query_at = None;
        ctx.memory_mut(|memory| memory.request_focus(panel.results.focus.unwrap()));
        let intent = frame(&mut panel, &ctx, vec![key(egui::Key::Enter)]);
        assert!(matches!(intent,Some(Intent::Open(p)) if p==first));
        assert!(panel.service.is_none());
        assert!(panel.watch.is_none());
    }
}
