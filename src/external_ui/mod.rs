//! External-app GUI ownership. Native discovery/icons/processes remain on the joined worker.
use crate::{
    external_runtime::{Kind, Operation, Output, Runtime},
    preferences_runtime::SaveId,
};
use eframe::egui::{self, TextureHandle};
use focusview_external_apps::{Config, Reclaim};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
mod cards;
mod chooser;
mod draft;
mod manager;
use draft::Draft;
// Reserve one stable header line so completion/error text stays visible without
// changing the control identity or letting long native errors grow the dialog.
fn status(ui: &mut egui::Ui, message: &str) {
    crate::ui_fonts::request(ui.ctx(), message);
    let response = ui.add_sized(
        [ui.available_width(), 18.],
        egui::Label::new(message).truncate(),
    );
    if !message.is_empty() {
        crate::ui_accessibility::announce(response.on_hover_text(message));
    }
}
// Explicit scope identity survives spinner/status/icon insertion and enable changes.
fn stable_control(
    ui: &mut egui::Ui,
    id: egui::Id,
    enabled: bool,
    widget: impl egui::Widget,
) -> egui::Response {
    let mut builder = egui::UiBuilder::new().id(id);
    if !enabled {
        builder = builder.disabled();
    }
    ui.scope_builder(builder, |ui| ui.add(widget)).inner
}
fn should_reveal_focus(response: &egui::Response) -> bool {
    let ctx = &response.ctx;
    let frame = ctx.cumulative_frame_nr();
    let recent = ctx
        .data(|data| data.get_temp::<u64>(egui::Id::new("external-modal-keyboard-focus-frame")))
        .is_some_and(|last| frame.saturating_sub(last) <= 2);
    response.gained_focus() || (recent && response.has_focus())
}
fn focus_visible(response: egui::Response) -> egui::Response {
    let ctx = &response.ctx;
    let frame = ctx.cumulative_frame_nr();
    if ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Tab,
                    ..
                }
            )
        })
    }) {
        ctx.data_mut(|data| {
            data.insert_temp(egui::Id::new("external-modal-keyboard-focus-frame"), frame)
        });
    }
    if should_reveal_focus(&response) {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    response
}
// Keep boundary focus deterministic even when the first/last control is clipped.
fn modal_focus(
    ctx: &egui::Context,
    before: Option<egui::Id>,
    initial: bool,
    first: egui::Id,
    last: egui::Id,
    layer: egui::LayerId,
) {
    let reverse = ctx.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::Key {
                key: egui::Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if modifiers.matches_exact(egui::Modifiers::NONE) => Some(false),
            egui::Event::Key {
                key: egui::Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if modifiers.matches_exact(egui::Modifiers::SHIFT) => Some(true),
            _ => None,
        })
    });
    let boundary = match (before, reverse) {
        (Some(id), Some(false)) if id == last => Some(first),
        (Some(id), Some(true)) if id == first => Some(last),
        _ => None,
    };
    if let Some(target) = initial.then_some(last).or(boundary) {
        ctx.memory_mut(|memory| {
            memory.move_focus(egui::FocusDirection::None);
            memory.request_focus(target);
            memory.interested_in_focus(target, layer);
        });
    } else {
        crate::ui_accessibility::modal_focus_wrap(ctx, first, last, layer);
    }
}
#[derive(Clone)]
enum View {
    Closed,
    Choose(PathBuf),
    Manage,
}
pub(crate) struct RowData {
    pub(crate) available: bool,
    pub(crate) icon: Option<TextureHandle>,
}
impl RowData {
    fn from_inspection(ctx: &egui::Context, item: focusview_external_windows::Inspected) -> Self {
        Self {
            available: item.available,
            icon: item.icon.map(|icon| {
                ctx.load_texture(
                    "external-application-icon",
                    egui::ColorImage::from_rgba_unmultiplied([icon.width, icon.height], &icon.rgba),
                    egui::TextureOptions::LINEAR,
                )
            }),
        }
    }
}
struct Request {
    id: u64,
    kind: Kind,
    revision: u64,
    epoch: u64,
    label: String,
}
struct Save {
    id: SaveId,
    before: Config,
    after: Config,
}
pub enum Action {
    Save(Config),
}
pub struct Panel {
    confirmed: Config,
    view: View,
    owner: Option<usize>,
    runtime: Option<Runtime>,
    request: Option<Request>,
    pending_operation: Option<(Operation, String)>,
    data: Option<Vec<RowData>>,
    details: std::collections::HashMap<PathBuf, RowData>,
    details_probe: Option<(Vec<PathBuf>, Instant)>,
    source_available: bool,
    revision: u64,
    data_frame: Option<u64>,
    epoch: u64,
    draft: Draft,
    draft_epoch: u64,
    return_source: Option<PathBuf>,
    save: Option<Save>,
    fields: Vec<egui::Id>,
    opened_frame: Option<u64>,
    focus_new: bool,
    message: String,
    notice: Option<String>,
    failed: bool,
    closing: bool,
    reclaim: Reclaim,
}
impl Panel {
    pub fn new(config: Config, owner: Option<usize>) -> Self {
        let config = config.normalized();
        let draft = Draft::new(&config);
        Self {
            confirmed: config,
            view: View::Closed,
            owner,
            runtime: None,
            request: None,
            pending_operation: None,
            data: None,
            details: Default::default(),
            details_probe: None,
            source_available: false,
            revision: 0,
            data_frame: None,
            epoch: 0,
            draft,
            draft_epoch: 0,
            return_source: None,
            save: None,
            fields: Vec::new(),
            opened_frame: None,
            focus_new: false,
            message: String::new(),
            notice: None,
            failed: false,
            closing: false,
            reclaim: Reclaim::default(),
        }
    }
    pub fn visible(&self) -> bool {
        !matches!(self.view, View::Closed)
    }
    pub fn pending(&self) -> bool {
        self.save.is_some()
    }
    fn action_busy(&self) -> bool {
        self.pending_operation
            .as_ref()
            .is_some_and(|(op, _)| matches!(op.kind(), Kind::Launch | Kind::Choose))
            || self
                .runtime
                .as_ref()
                .is_some_and(|r| matches!(r.kind(), Some(Kind::Launch | Kind::Choose)))
    }
    fn clear_fields(&mut self, ctx: &egui::Context) {
        for id in self.fields.drain(..) {
            ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(id));
        }
    }
    fn begin_view(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.opened_frame = None;
        self.focus_new = true;
        self.data = None;
        self.source_available = false;
        self.data_frame = None;
        self.message.clear();
        self.failed = false;
    }
    pub fn open_source(&mut self, source: PathBuf) {
        if self.closing || self.visible() || self.action_busy() || self.pending() {
            return;
        }
        debug_assert!(self.fields.is_empty());
        self.return_source = None;
        self.view = View::Choose(source);
        self.begin_view();
    }
    /// Native icon extraction and file checks share the joined worker with Open With.
    /// Reordering or renaming a draft does not change an executable's icon.
    pub(crate) fn request_details(&mut self, ctx: &egui::Context, draft: bool) {
        if self.owner.is_none()
            || self.closing
            || self.pending_operation.is_some()
            || self
                .runtime
                .as_ref()
                .is_some_and(|r| r.busy() || r.stopping())
        {
            return;
        }
        let mut paths: Vec<_> = if draft {
            self.draft
                .rows
                .iter()
                .map(|r| r.app.executable.clone())
                .collect()
        } else {
            self.confirmed
                .apps
                .iter()
                .map(|a| a.executable.clone())
                .collect()
        };
        paths.sort_unstable();
        paths.dedup();
        if paths.is_empty()
            || self.details_probe.as_ref().is_some_and(|(previous, at)| {
                previous == &paths && at.elapsed() < Duration::from_secs(30)
            })
        {
            return;
        }
        self.details
            .retain(|path, _| paths.binary_search(path).is_ok());
        self.details_probe = Some((paths.clone(), Instant::now()));
        self.queue(Operation::AppDetails(paths), String::new());
        ctx.request_repaint();
    }
    pub(crate) fn app_detail(&self, path: &std::path::Path) -> Option<&RowData> {
        self.details.get(path)
    }

    pub fn launch_configured(&mut self, source: PathBuf, app: focusview_external_apps::App) {
        if self.closing || self.visible() || self.action_busy() || self.pending() {
            return;
        }
        let name = source.file_name().unwrap_or_default().to_string_lossy();
        let label = format!("Opened {name} in {}.", app.display_name);
        self.queue(Operation::Launch { app, source }, label);
    }

    pub fn choose_another(&mut self, source: PathBuf) {
        if self.closing || self.visible() || self.action_busy() || self.pending() {
            return;
        }
        if let Some(owner) = self.owner {
            self.queue(Operation::Choose { owner, source }, String::new());
        }
    }

    pub fn open_manager(&mut self, ctx: &egui::Context) {
        if self.action_busy() || self.pending() {
            return;
        }
        self.clear_fields(ctx);
        self.return_source = match &self.view {
            View::Choose(path) => Some(path.clone()),
            _ => None,
        };
        self.draft = Draft::new(&self.confirmed);
        self.draft_epoch = self.draft_epoch.wrapping_add(1);
        self.view = View::Manage;
        self.begin_view();
    }
    fn close_view(&mut self, ctx: &egui::Context) {
        self.clear_fields(ctx);
        self.data = None;
        self.source_available = false;
        self.epoch = self.epoch.wrapping_add(1);
        self.view = View::Closed;
        self.opened_frame = None;
        self.focus_new = false;
        if self
            .pending_operation
            .as_ref()
            .is_some_and(|(op, _)| matches!(op.kind(), Kind::Inspect | Kind::Discover))
        {
            self.pending_operation = None;
        }
        if self
            .runtime
            .as_ref()
            .is_some_and(|r| matches!(r.kind(), Some(Kind::Inspect | Kind::Discover)))
        {
            self.runtime.as_ref().unwrap().cancel();
            self.request = None;
        }
    }
    fn finish_manager(&mut self, ctx: &egui::Context) {
        let source = self.return_source.take();
        self.close_view(ctx);
        self.draft = Draft::new(&self.confirmed);
        if !self.closing
            && let Some(source) = source
        {
            self.view = View::Choose(source);
            self.begin_view();
        }
    }
    pub fn set_confirmed(&mut self, ctx: &egui::Context, config: Config) {
        if config != self.confirmed {
            self.confirmed = config;
            self.revision = self.revision.wrapping_add(1);
            self.data = None;
            self.source_available = false;
            self.failed = false;
            if matches!(self.view, View::Manage) && self.save.is_none() {
                self.clear_fields(ctx);
                self.draft = Draft::new(&self.confirmed);
                self.draft_epoch = self.draft_epoch.wrapping_add(1);
            }
        }
    }
    pub fn begin_save(&mut self, id: SaveId, before: Config, after: Config) {
        self.save = Some(Save { id, before, after });
        self.message = "Saving application settings…".into();
    }
    pub fn save_unavailable(&mut self) {
        self.message = "Application settings could not be saved.".into();
    }
    /// Newer complete snapshots may acknowledge a coalesced SaveId. Only an
    /// exact current configuration may become active; failed publication rolls back.
    pub fn receipt(
        &mut self,
        ctx: &egui::Context,
        id: SaveId,
        result: Result<&Config, &str>,
        current: &mut Config,
    ) -> bool {
        let Some(save) = &self.save else {
            return false;
        };
        if id < save.id {
            return false;
        }
        match result {
            Ok(saved) if saved == current && saved == &save.after => {
                let saved = saved.clone();
                self.save = None;
                self.set_confirmed(ctx, saved);
                self.finish_manager(ctx);
                self.notice = Some("External application settings saved.".into());
                false
            }
            Ok(_) => false,
            Err(error) => {
                let before = self.save.take().unwrap().before;
                *current = before;
                self.message = format!("Application settings were not saved: {error}");
                // Disabled pending controls lose focus. Restore a safe action
                // and suppress keys inherited from the pending save frame.
                self.focus_new = true;
                self.opened_frame = None;
                true
            }
        }
    }
    fn queue(&mut self, operation: Operation, label: String) {
        if self.action_busy() {
            self.message = "Finish the current external application request first.".into();
            return;
        }
        if self
            .request
            .as_ref()
            .is_some_and(|r| r.kind == Kind::AppDetails)
            || self
                .pending_operation
                .as_ref()
                .is_some_and(|(op, _)| op.kind() == Kind::AppDetails)
        {
            self.details_probe = None;
        }
        if let Some(runtime) = &self.runtime {
            runtime.cancel();
        }
        self.request = None;
        self.pending_operation = Some((operation, label));
        self.failed = false;
    }
    fn advance(&mut self, ctx: &egui::Context) {
        if self.closing
            || self.failed
            || self
                .runtime
                .as_ref()
                .is_some_and(|r| r.busy() || r.stopping())
        {
            return;
        }
        let next = if let Some(next) = self.pending_operation.take() {
            Some(next)
        } else if let View::Choose(source) = &self.view
            && self.data.is_none()
        {
            if self.owner.is_none() {
                self.data = Some(
                    self.confirmed
                        .apps
                        .iter()
                        .map(|_| RowData {
                            available: false,
                            icon: None,
                        })
                        .collect(),
                );
                None
            } else {
                Some((
                    Operation::Inspect {
                        config: self.confirmed.clone(),
                        source: source.clone(),
                    },
                    String::new(),
                ))
            }
        } else {
            None
        };
        let Some((operation, label)) = next else {
            return;
        };
        let kind = operation.kind();
        if self.runtime.is_none() {
            match Runtime::start(ctx.clone()) {
                Ok(runtime) => self.runtime = Some(runtime),
                Err(error) => {
                    self.message = error;
                    self.failed = true;
                    return;
                }
            }
        }
        match self.runtime.as_mut().unwrap().request(operation) {
            Ok(id) => {
                self.request = Some(Request {
                    id,
                    kind,
                    revision: self.revision,
                    epoch: self.epoch,
                    label,
                })
            }
            Err(error) => {
                self.message = error;
                self.failed = true;
                self.runtime.as_mut().unwrap().stop();
            }
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<String> {
        let event = self.runtime.as_mut().map(Runtime::poll);
        match event {
            Some(Ok(Some(event))) => {
                if self.request.as_ref().is_some_and(|r| r.id == event.id) && !self.closing {
                    let request = self.request.take().unwrap();
                    match event.result {
                        Ok(Output::Inspected {
                            items,
                            source_available,
                        }) if request.revision == self.revision
                            && request.epoch == self.epoch
                            && matches!(self.view, View::Choose(_)) =>
                        {
                            if items.len() != self.confirmed.apps.len()
                                || items
                                    .iter()
                                    .zip(&self.confirmed.apps)
                                    .any(|(row, app)| row.app != *app)
                            {
                                self.message =
                                    "The application list changed; close and reopen to refresh."
                                        .into();
                                self.failed = true;
                            } else {
                                self.source_available = source_available;
                                if !source_available {
                                    self.message = "The source file is unavailable. Reopen or choose another file.".into();
                                }
                                self.data = Some(
                                    items
                                        .into_iter()
                                        .map(|item| RowData::from_inspection(ctx, item))
                                        .collect(),
                                );
                                self.data_frame = Some(ctx.cumulative_frame_nr());
                            }
                        }
                        Ok(Output::AppDetails(items)) => {
                            self.details = items
                                .into_iter()
                                .map(|item| {
                                    (
                                        item.app.executable.clone(),
                                        RowData::from_inspection(ctx, item),
                                    )
                                })
                                .collect();
                            if let Some((paths, _)) = &self.details_probe {
                                for path in paths {
                                    self.details.entry(path.clone()).or_insert(RowData {
                                        available: false,
                                        icon: None,
                                    });
                                }
                            }
                            ctx.request_repaint();
                        }
                        Ok(Output::Discovered(found))
                            if request.epoch == self.epoch && matches!(self.view, View::Manage) =>
                        {
                            let before = self.draft.rows.len();
                            self.draft.merge_detected(found.apps);
                            let added = self.draft.rows.len() - before;
                            self.message = if found.limited {
                                format!(
                                    "Added {added} applications. More may be installed; add an app manually."
                                )
                            } else {
                                format!("Added {added} applications to this draft.")
                            };
                        }
                        Ok(Output::Launched(pid)) => {
                            tracing::debug!(pid, "External application launched");
                            self.notice = Some(request.label);
                            self.reclaim
                                .start(Instant::now(), self.confirmed.switch_to_external);
                        }
                        Ok(Output::Chosen(opened)) => {
                            self.notice = Some(
                                if opened {
                                    "Windows opened the application picker for the source file."
                                } else {
                                    "Application picker cancelled."
                                }
                                .into(),
                            );
                            if opened {
                                self.reclaim
                                    .start(Instant::now(), self.confirmed.switch_to_external);
                            }
                        }
                        Ok(_) => {}
                        Err(error) => {
                            self.message = error.clone();
                            self.notice = Some(error);
                            self.failed = matches!(request.kind, Kind::Inspect | Kind::Discover);
                        }
                    }
                }
            }
            Some(Err(error)) => {
                self.message = error.clone();
                self.notice = Some(error);
                self.failed = true;
                self.request = None;
                self.pending_operation = None;
                if let Some(runtime) = &mut self.runtime {
                    runtime.stop();
                }
            }
            _ => {}
        }
        if !self.visible()
            && self.pending_operation.is_none()
            && let Some(runtime) = &mut self.runtime
            && !runtime.busy()
        {
            runtime.stop();
        }
        if let Some(runtime) = &mut self.runtime {
            if runtime.stopping() && runtime.stopped() {
                self.runtime = None;
            } else if runtime.stopping() || runtime.busy() {
                ctx.request_repaint_after(Duration::from_millis(20));
            }
        }
        self.advance(ctx);
        let now = Instant::now();
        if self
            .reclaim
            .poll(now, self.confirmed.switch_to_external, self.closing)
            && self.owner.is_some()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(due) = self.reclaim.due() {
            ctx.request_repaint_after(due.saturating_duration_since(now));
        }
        self.notice.take()
    }
    pub fn guard_close(&mut self, ctx: &egui::Context, requested: bool) -> Option<bool> {
        self.closing = requested;
        if !requested {
            return None;
        }
        self.close_view(ctx);
        self.reclaim.cancel();
        self.pending_operation = None;
        self.request = None;
        if let Some(runtime) = &mut self.runtime {
            runtime.stop();
            Some(runtime.stopped())
        } else {
            None
        }
    }
    pub fn picker_needs_close(&self) -> bool {
        self.closing
            && self
                .runtime
                .as_ref()
                .is_some_and(|r| r.kind() == Some(Kind::Choose))
    }
    pub fn settings_body(&mut self, ui: &mut egui::Ui, writable: bool) -> Option<Action> {
        let ctx = ui.ctx().clone();
        if !self.visible() {
            self.open_manager(&ctx);
        }
        if !matches!(self.view, View::Manage) {
            return None;
        }
        self.opened_frame.get_or_insert(ctx.cumulative_frame_nr());
        self.manager_ui(&ctx, writable, Some(ui))
    }
    pub fn close_settings(&mut self, ctx: &egui::Context) {
        if matches!(self.view, View::Manage) && !self.pending() {
            self.finish_manager(ctx);
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, writable: bool) -> Option<Action> {
        if !self.visible() {
            return None;
        }
        self.opened_frame.get_or_insert(ctx.cumulative_frame_nr());
        match self.view.clone() {
            View::Choose(source) => self.choose_ui(ctx, &source),
            View::Manage => self.manager_ui(ctx, writable, None),
            View::Closed => None,
        }
    }
}
#[cfg(test)]
pub(crate) mod tests;
