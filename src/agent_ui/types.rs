use super::{
    backend::Backend,
    cli_bridge::CliStatus,
    history::{ChatEntry, SessionSummary},
    presets::CustomSkillFile,
    settings,
};
use eframe::egui::TextureHandle;
use focusview_agent::{
    media,
    task::Task,
    turn::{Conversation, Turn},
};
use focusview_cloud::{Provider, Review, chat, images, matrix};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, mpsc},
    thread::JoinHandle,
};

pub(super) struct ThumbJob {
    pub path: PathBuf,
    pub max_edge: u32,
    pub inline: bool,
}

pub(super) struct ThumbDecoded {
    pub path: PathBuf,
    pub inline: bool,
    pub image: Option<eframe::egui::ColorImage>,
}

pub(super) struct ThumbWorker {
    pub tx: Option<mpsc::Sender<ThumbJob>>,
    pub rx: mpsc::Receiver<ThumbDecoded>,
    pub join: Option<JoinHandle<()>>,
}

impl ThumbWorker {
    pub fn shutdown(&mut self) {
        self.tx = None;
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for ThumbWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Clone, Debug, Default)]
pub struct ViewportContext {
    pub current_file: Option<String>,
    pub index_in_folder: Option<(usize, usize)>,
    pub folder_name: Option<String>,
    pub folder_path: Option<String>,
    pub dimensions: Option<[u32; 2]>,
    pub file_bytes: Option<u64>,
    pub is_favorite: bool,
    pub in_editor: bool,
    pub compare_file: Option<String>,
    pub sibling_files: Vec<String>,
    pub stage_mode: String,
    pub selected_files: Vec<String>,
}

impl ViewportContext {
    #[cfg(test)]
    pub fn format_for_prompt(&self) -> String {
        self.format_for_prompt_with_privacy(true, true)
    }

    pub fn format_for_prompt_with_privacy(
        &self,
        include_session_context: bool,
        include_active_file: bool,
    ) -> String {
        let mut lines = Vec::new();
        if (include_session_context || include_active_file)
            && let Some(file) = &self.current_file
        {
            let mut desc = format!("Active viewport file: {file}");
            if include_session_context && let Some((idx, total)) = self.index_in_folder {
                desc.push_str(&format!(" ({idx} of {total} in folder)"));
            }
            if let Some([w, h]) = self.dimensions {
                desc.push_str(&format!(", {w}x{h} px"));
            }
            if include_session_context && let Some(bytes) = self.file_bytes.filter(|&b| b > 0) {
                if bytes >= 1024 * 1024 {
                    desc.push_str(&format!(", {:.1} MB", bytes as f64 / (1024.0 * 1024.0)));
                } else {
                    desc.push_str(&format!(", {} KB", bytes.div_ceil(1024)));
                }
            }
            if include_session_context && self.is_favorite {
                desc.push_str(", marked Favorite");
            }
            if include_session_context && self.in_editor {
                desc.push_str(", open in non-destructive Editor");
            }
            lines.push(desc);
        }
        if !include_session_context {
            return lines.join("\n");
        }
        if let Some(folder) = &self.folder_name {
            if let Some(path) = &self.folder_path {
                lines.push(format!("Current folder: {folder} ({path})"));
            } else {
                lines.push(format!("Current folder: {folder}"));
            }
        }
        if let Some(cmp) = &self.compare_file {
            lines.push(format!("Compare pane file: {cmp}"));
        }
        if !self.sibling_files.is_empty() {
            let sample: Vec<&str> = self
                .sibling_files
                .iter()
                .take(200)
                .map(String::as_str)
                .collect();
            lines.push(format!(
                "Files in this folder ({} shown): {}",
                sample.len(),
                sample.join(", ")
            ));
        }
        if !self.stage_mode.is_empty() {
            lines.push(format!(
                "Active FocusView workspace view: {}",
                self.stage_mode
            ));
        }
        if !self.selected_files.is_empty() {
            let selected: Vec<&str> = self
                .selected_files
                .iter()
                .take(50)
                .map(String::as_str)
                .collect();
            lines.push(format!(
                "Currently selected by user ({} total): {}",
                self.selected_files.len(),
                selected.join(", ")
            ));
        }
        lines.join("\n")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Chat,
    Generate,
    Edit,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Generate => "Generate image",
            Self::Edit => "Edit current image",
        }
    }
}
#[derive(Clone)]
pub struct Intent {
    pub send_text: bool,
    pub settings: settings::Settings,
    pub mode: Mode,
    pub prompt: String,
    pub input: Option<media::Input>,
    pub extra_inputs: Vec<media::Input>,
    pub annotations: Vec<media::Annotation>,
    pub context: String,
}
pub enum Output {
    Prepared(
        String,
        Option<Arc<media::Prepared>>,
        Vec<Arc<media::Prepared>>,
    ),
    Chat(chat::Reply),
    Image(Arc<media::Generated>),
    Models(Vec<String>),
    Saved(PathBuf),
    SaveFailed,
    Key(bool),
    OAuthConnected(Provider),
    Matrix(matrix::Download),
}
pub enum CatalogOutput {
    Providers {
        configured: BTreeSet<Provider>,
        cli_status: BTreeMap<Provider, CliStatus>,
        local_models: Vec<String>,
        local_base_url: Option<String>,
    },
    RefreshedModels(BTreeMap<Provider, Vec<String>>),
}
pub enum DraftKind {
    Chat(Box<Turn>),
    Image(images::Request),
    Models(Provider),
    Matrix(matrix::Request),
    Download(matrix::Download),
}
pub struct Draft {
    pub kind: DraftKind,
    pub review: Review,
    pub source: Option<Arc<media::Prepared>>,
    pub extra_sources: Vec<Arc<media::Prepared>>,
    pub attachment_names: Vec<String>,
    pub attachment_paths: Vec<PathBuf>,
    pub attachment_texture: Option<TextureHandle>,
    pub inline_card: bool,
    pub context: String,
    pub input: Option<media::Input>,
    pub model: String,
    pub prompt: String,
}
pub enum Action {
    FocusViewer,
    Viewer(chat::ToolCall),
    Open(PathBuf),
    SaveGeneratedToFolder(PathBuf),
    CaptureVideoFrame {
        auto_prompt: Option<String>,
    },
    ApplyGrade(focusview_edit::edit_model::Adjustments),
    ComparePreview(PathBuf),
    ToggleFavorite,
    OpenSibling(String),
    CompareSibling(String),
    WriteMetadata {
        title: Option<String>,
        keywords: Option<String>,
    },
    ApplyBatchRename {
        card_index: usize,
        proposal: super::cards::RenameProposal,
    },
    UndoLastRename,
}
pub struct PendingTool {
    pub reply: chat::Reply,
    pub call: chat::ToolCall,
    pub aspect: Option<String>,
}
pub struct State {
    pub visible: bool,
    pub(super) drop_surface: Option<(eframe::egui::LayerId, eframe::egui::Rect)>,
    pub settings_visible: bool,
    pub settings: settings::Settings,
    pub mode: Mode,
    pub prompt: String,
    pub attach: bool,
    pub context: String,
    pub viewport: ViewportContext,
    pub status: String,
    pub transcript: Vec<ChatEntry>,
    pub streaming: String,
    pub output_path: String,
    pub last_copy: Option<PathBuf>,
    pub backend: Option<Backend>,
    pub conversation: Conversation,
    pub session_id: String,
    pub cli_session_id: Option<(Provider, String)>,
    pub history_open: bool,
    pub history_items: Vec<SessionSummary>,
    pub custom_skills: Vec<CustomSkillFile>,
    pub selected_custom_skill: Option<PathBuf>,
    pub applied_rename_cards: std::collections::BTreeSet<usize>,
    pub has_rename_undo: bool,
    pub task: Option<Task<Output>>,
    pub preparing: Option<Intent>,
    pub image_permission: Option<Intent>,
    pub draft: Option<Draft>,
    pub active_turn: Option<Turn>,
    pub active_model_label: Option<String>,
    pub pending_tool: Option<PendingTool>,
    pub source: Option<Arc<media::Prepared>>,
    pub extra_sources: Vec<Arc<media::Prepared>>,
    pub bound_input: Option<media::Input>,
    pub generated: Option<Arc<media::Generated>>,
    pub texture: Option<TextureHandle>,
    pub key_input: String,
    pub key_matrix: bool,
    pub has_key: Option<bool>,
    pub model_list: Vec<String>,
    pub closing: bool,
    pub stopping: bool,
    pub current_input: Option<media::Input>,
    pub chosen_input: Option<media::Input>,
    pub extra_inputs: Vec<media::Input>,
    pub workspace_selection: Vec<media::Input>,
    pub is_video_active: bool,
    pub compare_inputs: Option<(media::Input, media::Input)>,
    pub action: Option<Action>,
    pub(super) catalog_task: Option<Task<CatalogOutput>>,
    pub(super) configured_providers: Option<BTreeSet<Provider>>,
    pub(super) cli_status: BTreeMap<Provider, CliStatus>,
    pub(super) live_models: BTreeMap<Provider, Vec<String>>,
    pub(super) catalog_dirty: bool,
    pub(super) refreshing_models: bool,
    pub(super) copied_index: Option<(usize, std::time::Instant)>,
    pub(super) drag_highlight: (bool, bool),
    pub(super) task_started_at: Option<std::time::Instant>,
    pub(super) attachment_thumbs: BTreeMap<PathBuf, Option<TextureHandle>>,
    pub(super) inline_image_thumbs: BTreeMap<PathBuf, Option<TextureHandle>>,
    pub(super) attachment_thumb_lru: BTreeMap<PathBuf, u64>,
    pub(super) inline_thumb_lru: BTreeMap<PathBuf, u64>,
    pub(super) thumb_touch_clock: u64,
    pub(super) inflight_thumbs: BTreeSet<(PathBuf, bool)>,
    pub(super) thumb_worker: Option<ThumbWorker>,
    pub(super) generated_card_cache: BTreeMap<usize, (usize, String, Vec<PathBuf>)>,
    pub active_annotation_path: Option<PathBuf>,
    pub active_annotations: Vec<media::Annotation>,
    pub(super) focus_prompt_next_frame: bool,
}
impl State {
    pub fn new(settings: &settings::Settings) -> Self {
        Self {
            visible: false,
            drop_surface: None,
            settings_visible: false,
            settings: settings.clone().sanitize(),
            mode: Mode::Chat,
            prompt: String::new(),
            attach: false,
            context: String::new(),
            viewport: ViewportContext::default(),
            status: "Agent is dormant. Review a request to start.".into(),
            transcript: vec![],
            streaming: String::new(),
            output_path: String::new(),
            last_copy: None,
            backend: None,
            conversation: Conversation::default(),
            session_id: super::history::new_session_id(),
            cli_session_id: None,
            history_open: false,
            history_items: vec![],
            custom_skills: vec![],
            selected_custom_skill: None,
            applied_rename_cards: std::collections::BTreeSet::new(),
            has_rename_undo: false,
            task: None,
            preparing: None,
            image_permission: None,
            draft: None,
            active_turn: None,
            active_model_label: None,
            pending_tool: None,
            source: None,
            extra_sources: vec![],
            bound_input: None,
            generated: None,
            texture: None,
            key_input: String::new(),
            key_matrix: false,
            has_key: None,
            model_list: vec![],
            closing: false,
            stopping: false,
            current_input: None,
            chosen_input: None,
            extra_inputs: vec![],
            workspace_selection: vec![],
            is_video_active: false,
            compare_inputs: None,
            action: None,
            catalog_task: None,
            configured_providers: None,
            cli_status: BTreeMap::new(),
            live_models: BTreeMap::new(),
            catalog_dirty: false,
            refreshing_models: false,
            copied_index: None,
            drag_highlight: (false, false),
            task_started_at: None,
            attachment_thumbs: BTreeMap::new(),
            inline_image_thumbs: BTreeMap::new(),
            attachment_thumb_lru: BTreeMap::new(),
            inline_thumb_lru: BTreeMap::new(),
            thumb_touch_clock: 0,
            inflight_thumbs: BTreeSet::new(),
            thumb_worker: None,
            generated_card_cache: BTreeMap::new(),
            active_annotation_path: None,
            active_annotations: Vec::new(),
            focus_prompt_next_frame: false,
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if !self.key_input.is_empty() {
            // SAFETY: Overwriting UTF-8 bytes with 0x00 preserves UTF-8 validity and wipes any typed key.
            unsafe {
                for b in self.key_input.as_bytes_mut() {
                    std::ptr::write_volatile(b, 0);
                }
            }
            std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
            self.key_input.clear();
        }
        if let Some(mut worker) = self.thumb_worker.take() {
            worker.shutdown();
        }
    }
}
