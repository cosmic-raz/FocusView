//! Scoped keyboard help shown in the viewer and searchable Settings.
use super::*;
use crate::ui_accessibility::{dialog_body_height, label_dialog, modal_focus_wrap};

const HELP_FONT: &str = "focusview-shortcut-reference";
const BOLD_FONT: &str = "focusview-consolas-bold";

pub(super) fn monospace(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(HELP_FONT.into()))
}

pub(super) fn bold_monospace(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(BOLD_FONT.into()))
}

pub(super) fn install_font(fonts: &mut egui::FontDefinitions) {
    for (name, path) in [
        (HELP_FONT, r"C:\Windows\Fonts\consola.ttf"),
        (BOLD_FONT, r"C:\Windows\Fonts\consolab.ttf"),
    ] {
        let mut family = fonts.families[&egui::FontFamily::Monospace].clone();
        if cfg!(windows)
            && let Ok(bytes) = std::fs::read(path)
        {
            fonts
                .font_data
                .insert(name.into(), egui::FontData::from_owned(bytes).into());
            family.insert(0, name.into());
        }
        fonts
            .families
            .insert(egui::FontFamily::Name(name.into()), family);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Shortcut {
    pub(super) label: &'static str,
    pub(super) gesture: &'static str,
    scopes: u16,
    legacy: bool,
}

const GLOBAL: u16 = 1 << 0;
const VIEWER: u16 = 1 << 1;
const COMPARE: u16 = 1 << 2;
const EXPLORER: u16 = 1 << 3;
const MOTION: u16 = 1 << 4;
const LIBRARY: u16 = 1 << 5;
const INTELLIGENCE: u16 = 1 << 6;
const AGENT: u16 = 1 << 7;
const EDITOR: u16 = 1 << 8;
const PHOTO: u16 = VIEWER | COMPARE;
const STAGE: u16 = PHOTO | MOTION;

const fn shortcut(label: &'static str, gesture: &'static str, scopes: u16) -> Shortcut {
    Shortcut {
        label,
        gesture,
        scopes,
        legacy: false,
    }
}

const fn legacy(label: &'static str, gesture: &'static str, scopes: u16) -> Shortcut {
    Shortcut {
        legacy: true,
        ..shortcut(label, gesture, scopes)
    }
}

// Alphabetical by label, then gesture. Keep scope-specific commands separate.
const SHORTCUTS: &[Shortcut] = &[
    shortcut("AI Assistant", "Alt+A", GLOBAL),
    legacy("AI Assistant", "Ctrl+Alt+A", GLOBAL),
    shortcut("Actual Size", "Ctrl+1", PHOTO),
    shortcut("Close Intelligence Tools", "Escape", INTELLIGENCE),
    shortcut("Close Library", "Escape", LIBRARY),
    shortcut("Color Picker", "P", PHOTO),
    shortcut("Compare", "C", PHOTO),
    shortcut("Copy Displayed Image", "Ctrl+C", PHOTO),
    shortcut("Copy File Path", "Ctrl+Shift+C", PHOTO),
    shortcut("Cycle Viewer Background", "B", PHOTO),
    shortcut("Delete Permanently", "Shift+Delete", PHOTO),
    shortcut("Edit", "Ctrl+E", PHOTO),
    shortcut("Explorer", "Alt+E", GLOBAL),
    shortcut("Explorer", "E", STAGE),
    shortcut("Explorer Address", "Ctrl+L", EXPLORER),
    shortcut("Explorer Back", "Alt+Left", EXPLORER),
    shortcut("Explorer Filter", "Ctrl+F", EXPLORER),
    shortcut("Explorer Forward", "Alt+Right", EXPLORER),
    shortcut("Explorer Parent Folder", "Alt+Up", EXPLORER),
    shortcut("Favorite", "Ctrl+D", PHOTO),
    shortcut("Filmstrip", "S", STAGE | EDITOR),
    shortcut("Fit to Window", "Ctrl+0", PHOTO),
    shortcut("Full Screen", "F", STAGE),
    shortcut("Full Screen", "F11", GLOBAL),
    shortcut("Histogram", "H", PHOTO),
    shortcut("Image Info", "Alt+I", GLOBAL),
    shortcut("Image Info", "I", STAGE),
    shortcut("Inspect Image Detail", "Hold middle mouse", PHOTO),
    shortcut("Intelligence Tools", "Alt+T", GLOBAL),
    shortcut("Keyboard Shortcuts", "F1", GLOBAL),
    shortcut("Link Compare Pan / Zoom", "L", COMPARE),
    shortcut("Local Library", "Alt+L", GLOBAL),
    shortcut("New Conversation", "Ctrl+N", AGENT),
    shortcut("New Line", "Shift+Enter", AGENT),
    shortcut("Next Frame", ".", MOTION),
    shortcut("Open File", "Ctrl+O", GLOBAL),
    shortcut("Open Library Selection", "Enter", LIBRARY),
    shortcut("Play / Pause", "Space", MOTION),
    shortcut("Previous Frame", ",", MOTION),
    shortcut("Print", "Ctrl+P", GLOBAL),
    shortcut("Recycle Library Selection", "Delete", LIBRARY),
    shortcut("Refresh Library", "F5", LIBRARY),
    shortcut("Redo", "Ctrl+Y", EDITOR),
    shortcut("Rename", "F2", PHOTO),
    shortcut("Return to Viewer", "Escape", STAGE | EXPLORER),
    shortcut("Return to Viewer", "Escape", AGENT),
    legacy("Rotate Clockwise", "Ctrl+R", PHOTO),
    shortcut("Rotate Clockwise", "R", PHOTO),
    shortcut("Save a Copy", "Ctrl+S", PHOTO | EDITOR),
    shortcut("Save As / Convert", "Ctrl+Shift+S", PHOTO | EDITOR),
    shortcut("Search Library", "Ctrl+F", LIBRARY),
    shortcut("Send Message", "Enter", AGENT),
    shortcut("Select All Library Results", "Ctrl+A", LIBRARY),
    shortcut("Switch Compare Pane", "Ctrl+Tab", COMPARE),
    shortcut("Undo", "Ctrl+Z", EDITOR),
    shortcut("Undo", "Ctrl+Shift+Z", EDITOR),
    shortcut("Wipe Compare", "W", COMPARE),
];

pub(super) fn settings_rows() -> impl Iterator<Item = &'static Shortcut> {
    SHORTCUTS.iter().filter(|row| !row.legacy)
}

const HELP_GROUPS: &[(&str, u16)] = &[
    ("GLOBAL", GLOBAL),
    ("VIEWER", VIEWER),
    ("COMPARE", COMPARE),
    ("EXPLORER", EXPLORER),
    ("AGENT", AGENT),
    ("MOTION", MOTION),
    ("LIBRARY", LIBRARY),
    ("EDITOR", EDITOR),
    ("INTELLIGENCE", INTELLIGENCE),
];

fn help_text() -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for (title, scope) in HELP_GROUPS {
        let _ = writeln!(text, "{title}");
        for row in SHORTCUTS.iter().filter(|row| row.scopes & scope != 0) {
            let suffix = if row.legacy { "  (legacy)" } else { "" };
            let _ = writeln!(text, "{:<18}{}{suffix}", row.gesture, row.label);
        }
        text.push('\n');
    }
    text.trim_end().to_owned()
}

#[derive(Default)]
pub(super) struct Reference {
    pub(super) visible: bool,
    previous_focus: Option<egui::Id>,
    focus_body: bool,
}

impl Reference {
    pub(super) fn open(&mut self, ctx: &egui::Context) {
        self.previous_focus = ctx.memory(|memory| memory.focused());
        self.visible = true;
        self.focus_body = true;
        ctx.request_repaint();
    }

    pub(super) fn show(&mut self, ctx: &egui::Context) {
        if !self.visible {
            return;
        }
        let title = "Keyboard Shortcuts";
        let id = egui::Id::new("viewer-shortcut-reference");
        let modal = crate::ui_accessibility::dialog_shell(ctx, id)
            .area(egui::Modal::default_area(id).fade_in(false))
            .show(ctx, |ui| {
                let width = (ctx.content_rect().width() - 60.).clamp(110., 292.);
                ui.set_width(width);
                label_dialog(ui, title);
                ui.label(
                    RichText::new("KEYBOARD SHORTCUTS")
                        .size(11.)
                        .strong()
                        .extra_letter_spacing(2.)
                        .color(CREAM),
                );
                ui.add_space(8.);
                let body_height = dialog_body_height(ui, 87.).min(560.);
                let scroll = &mut ui.spacing_mut().scroll;
                scroll.dormant_handle_opacity = 0.;
                scroll.active_handle_opacity = 0.;
                let body = egui::ScrollArea::both()
                    .max_height(body_height)
                    .animated(false)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let body = help_text();
                        let mut job = egui::text::LayoutJob::simple(
                            body.clone(),
                            monospace(12.),
                            CREAM,
                            f32::INFINITY,
                        );
                        job.sections[0].format.line_height = Some(14.4);
                        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                        let (rect, text) = ui.allocate_exact_size(
                            galley.size(),
                            Sense::click_and_drag() | Sense::focusable_noninteractive(),
                        );
                        text.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Label,
                                ui.is_enabled(),
                                body.as_str(),
                            )
                        });
                        egui::text_selection::LabelSelectionState::label_text_selection(
                            ui,
                            &text,
                            rect.min,
                            galley,
                            CREAM,
                            Stroke::NONE,
                        );
                        if self.focus_body {
                            text.request_focus();
                            self.focus_body = false;
                        }
                        text.id
                    })
                    .inner;
                ui.add_space(6.);
                let footer = ui.max_rect().x_range().expand(23.);
                ui.painter()
                    .hline(footer, ui.cursor().top(), Stroke::new(1., DIVIDER));
                ui.add_space(12.);
                let close = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_sized(
                            [width.min(96.), 28.],
                            egui::Button::new("Close")
                                .corner_radius(4)
                                .fill(crate::ui_chrome::SURFACE)
                                .stroke(Stroke::new(1., DIVIDER)),
                        )
                    })
                    .inner;
                (body, close)
            });
        let (body, close) = modal.inner;
        modal_focus_wrap(ctx, body, close.id, modal.response.layer_id);
        let escape = modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        if close.clicked() || escape {
            self.visible = false;
            if let Some(previous_focus) = self.previous_focus.take() {
                ctx.memory_mut(|memory| memory.request_focus(previous_focus));
            }
            ctx.request_repaint();
        }
    }
}
