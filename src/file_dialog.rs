//! File confirmation composition and native OS `rfd::FileDialog` parent binding.
//! Captured targets and worker submission remain in viewer_files; confirmation UI performs no filesystem I/O.
use super::Dialog;
use eframe::egui::{self, Id};
use std::sync::atomic::{AtomicUsize, Ordering};

static MAIN_WINDOW_HWND: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn set_main_window_handle(hwnd: Option<usize>) {
    MAIN_WINDOW_HWND.store(hwnd.unwrap_or(0), Ordering::Release);
}

/// Resolves the calling UI thread's active top-level window (e.g. FocusView or FocusView Settings),
/// falling back to the primary FocusView HWND so native dialogs always center over FocusView.
pub(crate) fn current_owner_hwnd() -> Option<usize> {
    #[cfg(windows)]
    {
        use windows::Win32::{
            System::Threading::GetCurrentProcessId,
            UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
        };
        // SAFETY: Read-only Win32 query matching foreground HWND to our own process ID.
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() {
            let mut pid = 0_u32;
            unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
            if pid == unsafe { GetCurrentProcessId() } {
                return Some(fg.0 as usize);
            }
        }
    }
    let main = MAIN_WINDOW_HWND.load(Ordering::Acquire);
    (main != 0).then_some(main)
}

/// Creates a native `rfd::FileDialog` parented to FocusView's active or main window when available.
pub(crate) fn native_file_dialog_for(owner: Option<usize>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    #[cfg(windows)]
    if let Some(hwnd) = owner.and_then(std::num::NonZeroIsize::new_from_usize_ext) {
        let parent = Win32Parent(hwnd);
        return dialog.set_parent(&parent);
    }
    #[cfg(not(windows))]
    let _ = owner;
    dialog
}

pub(crate) fn native_file_dialog() -> rfd::FileDialog {
    native_file_dialog_for(current_owner_hwnd())
}

#[cfg(windows)]
trait NonZeroIsizeFromUsize {
    fn new_from_usize_ext(v: usize) -> Option<std::num::NonZeroIsize>;
}

#[cfg(windows)]
impl NonZeroIsizeFromUsize for std::num::NonZeroIsize {
    fn new_from_usize_ext(v: usize) -> Option<Self> {
        Self::new(v as isize)
    }
}

#[cfg(windows)]
struct Win32Parent(std::num::NonZeroIsize);

#[cfg(windows)]
impl raw_window_handle::HasWindowHandle for Win32Parent {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::RawWindowHandle::Win32(
            raw_window_handle::Win32WindowHandle::new(self.0),
        );
        // SAFETY: Borrowed HWND handle lives for the duration of `set_parent` which copies the raw value.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(windows)]
impl raw_window_handle::HasDisplayHandle for Win32Parent {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Choice {
    Pending,
    Cancel,
    Confirm,
}
fn name_id() -> Id {
    Id::new("file-new-name")
}
fn cancel_id() -> Id {
    Id::new("file-dialog-cancel")
}
fn confirm_id() -> Id {
    Id::new("file-dialog-confirm")
}

impl Dialog {
    pub(super) fn show(&mut self, ctx: &egui::Context) -> Choice {
        let title = match self {
            Self::Rename { .. } => "RENAME",
            Self::NewFolder { .. } => "NEW FOLDER",
            Self::PermanentDelete { .. } => "PERMANENTLY DELETE FILE?",
            Self::Recycle { .. } => "MOVE TO RECYCLE BIN?",
            Self::Transfer { moving, .. } => {
                if *moving {
                    "MOVE ITEM?"
                } else {
                    "COPY ITEM?"
                }
            }
            Self::Paste(offer) => {
                if offer.cut {
                    "MOVE CLIPBOARD ITEMS?"
                } else {
                    "PASTE COPIES?"
                }
            }
        };
        let mut choice = Choice::Pending;
        let mut cycle = None;
        let modal = crate::ui_accessibility::modal(
            ctx,
            Id::new("focusview-file-confirmation"),
            title,
            430.,
            |ui| {
                crate::ui_chrome::compact_controls(ui);
                let mut valid = true;
                let mut first = cancel_id();
                match self {
                    Self::Rename {
                        source,
                        name,
                        focus,
                        ..
                    }
                    | Self::NewFolder {
                        directory: source,
                        name,
                        focus,
                    } => {
                        ui.label(crate::browser::display_path(source));
                        let label = if title == "RENAME" {
                            "NEW FILENAME"
                        } else {
                            "FOLDER NAME"
                        };
                        crate::browser_ui::accept_accessible_value(ctx, name_id(), name, 255);
                        let caption = ui.label(
                            egui::RichText::new(label)
                                .size(10.)
                                .color(crate::ui_chrome::TEXT_SECONDARY),
                        );
                        let response = ui
                            .add_sized(
                                [ui.available_width(), 28.],
                                egui::TextEdit::singleline(name)
                                    .id(name_id())
                                    .vertical_align(egui::Align::Center)
                                    .char_limit(255)
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(caption.id);
                        ctx.accesskit_node_builder(name_id(), |node| {
                            node.set_label(label);
                            node.set_value(name.clone());
                            node.add_action(egui::accesskit::Action::SetValue);
                        });
                        if *focus {
                            response.request_focus();
                            *focus = false;
                        }
                        first = response.id;
                        if let Err(error) = crate::file_actions::validate_name(name) {
                            ui.colored_label(super::ACCENT, error);
                            valid = false;
                        }
                        if title == "RENAME" {
                            ui.small("Existing files are never overwritten. Include the extension to change it.");
                        }
                    }
                    Self::PermanentDelete { source, .. } => {
                        ui.label(crate::browser::display_path(source));
                        ui.label("This permanently deletes the file and bypasses the Recycle Bin. This cannot be undone.");
                    }
                    Self::Recycle { source, .. } => {
                        ui.label(crate::browser::display_path(source));
                        ui.label("The selected item and any contents will be sent to the Windows Recycle Bin.");
                        ui.small("No permanent-delete fallback. This command is not Shift+Delete.");
                    }
                    Self::Transfer {
                        source,
                        destination,
                        ..
                    } => {
                        ui.label(format!("From: {}", crate::browser::display_path(source)));
                        ui.label(format!("To: {}", crate::browser::display_path(destination)));
                        ui.small("Name collisions create a separate numbered name. Originals are not overwritten.");
                    }
                    Self::Paste(offer) => {
                        ui.label(format!(
                            "{} item(s) → {}",
                            offer.paths.len(),
                            crate::browser::display_path(&offer.destination)
                        ));
                        for path in offer.paths.iter().take(4) {
                            ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                        }
                        ui.small("Targets are captured for this confirmation. Existing files are not overwritten.");
                    }
                }
                ui.separator();
                let last = ui
                    .horizontal(|ui| {
                        let cancel = ui.push_id(cancel_id(), |ui| ui.button("Cancel")).inner;
                        if cancel.clicked() {
                            choice = Choice::Cancel;
                        }
                        let label = if matches!(self, Self::Recycle { .. }) {
                            "Move to Recycle Bin"
                        } else if matches!(self, Self::PermanentDelete { .. }) {
                            "Delete permanently"
                        } else {
                            "Confirm"
                        };
                        let confirm = ui
                            .push_id(confirm_id(), |ui| {
                                if matches!(self, Self::Recycle { .. }) {
                                    crate::ui_accessibility::add_accent_button(ui, valid, label)
                                } else {
                                    let button = if matches!(self, Self::PermanentDelete { .. }) {
                                        crate::ui_accessibility::destructive_button(label)
                                    } else {
                                        egui::Button::new(label)
                                    };
                                    ui.add_enabled(valid, button)
                                }
                            })
                            .inner;
                        if confirm.clicked() {
                            choice = Choice::Confirm;
                        }
                        // Non-editing confirmations start on Cancel. Do not override
                        // Tab's pending transfer or a control already inside the modal.
                        if first == cancel_id() {
                            let focused = ctx.memory(|m| m.focused());
                            if !ctx.input(|i| i.key_pressed(egui::Key::Tab))
                                && focused != Some(cancel.id)
                                && focused != Some(confirm.id)
                            {
                                cancel.request_focus();
                            }
                            first = cancel.id;
                        }
                        if valid { confirm.id } else { cancel.id }
                    })
                    .inner;
                cycle = Some((first, last));
            },
        );
        if let Some((first, last)) = cycle {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        if modal.should_close() {
            choice = Choice::Cancel;
        }
        choice
    }
}
