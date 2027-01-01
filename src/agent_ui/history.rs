//! Persistent local AI chat history (`%LOCALAPPDATA%\FocusViewRust\agent-history\`).
//! Stores only conversation text, model badges, attachment basenames, and optional CLI
//! resume IDs — never API keys or raw image bytes. Zero I/O at viewer startup.
use focusview_cloud::Provider;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_SESSIONS: usize = 50;
const MAX_SESSION_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatEntry {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub attachment_paths: Vec<PathBuf>,
}

impl ChatEntry {
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            model: None,
            attachments: Vec::new(),
            attachment_paths: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedSession {
    pub id: String,
    pub title: String,
    pub updated_unix: u64,
    #[serde(default)]
    pub folder_name: Option<String>,
    #[serde(default)]
    pub active_file: Option<String>,
    #[serde(default)]
    pub provider: Provider,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub cli_session_id: Option<String>,
    pub entries: Vec<ChatEntry>,
}

#[derive(Clone, Debug)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub updated_unix: u64,
    pub folder_name: Option<String>,
    pub active_file: Option<String>,
    pub message_count: usize,
}

pub fn history_dir(cache_root: &Path) -> PathBuf {
    cache_root
        .parent()
        .unwrap_or(cache_root)
        .join("agent-history")
}

pub fn new_session_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("chat-{}-{nanos}", std::process::id())
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn derive_title(entries: &[ChatEntry]) -> String {
    let first_user = entries
        .iter()
        .find(|e| e.role == "YOU")
        .map(|e| e.content.trim())
        .unwrap_or("Untitled chat");
    let single_line: String = first_user
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = single_line.chars();
    let snippet: String = chars.by_ref().take(54).collect();
    if chars.next().is_some() {
        format!("{snippet}…")
    } else if snippet.is_empty() {
        "Untitled chat".into()
    } else {
        snippet
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn ensure_safe_history_dir(dir: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || focusview_file_identity::is_reparse_or_link(dir, &meta) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "history directory must not be a symlink or reparse point",
        ));
    }
    Ok(())
}

pub fn save(dir: &Path, session: &SavedSession) -> std::io::Result<()> {
    if !valid_id(&session.id) || session.entries.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    ensure_safe_history_dir(dir)?;
    let target = dir.join(format!("{}.json", session.id));
    if let Ok(meta) = fs::symlink_metadata(&target)
        && focusview_file_identity::is_reparse_or_link(&target, &meta)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "history target is a symlink or reparse point",
        ));
    }
    let temp = dir.join(format!("{}.{}.tmp", session.id, std::process::id()));
    if let Ok(meta) = fs::symlink_metadata(&temp) {
        if focusview_file_identity::is_reparse_or_link(&temp, &meta) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "history temp path is a symlink or reparse point",
            ));
        }
        let _ = fs::remove_file(&temp);
    }
    let bytes = serde_json::to_vec_pretty(session).map_err(std::io::Error::other)?;
    if bytes.len() as u64 > MAX_SESSION_BYTES {
        return Ok(());
    }
    {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::rename(&temp, &target)?;
    prune_old_sessions(dir);
    Ok(())
}

pub fn list(dir: &Path) -> Vec<SessionSummary> {
    if ensure_safe_history_dir(dir).is_err() {
        return Vec::new();
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file()
            || focusview_file_identity::is_reparse_or_link(&path, &meta)
            || meta.len() > MAX_SESSION_BYTES
        {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(session) = serde_json::from_slice::<SavedSession>(&bytes) else {
            continue;
        };
        if !valid_id(&session.id) || session.entries.is_empty() {
            continue;
        }
        items.push(SessionSummary {
            id: session.id,
            title: session.title,
            updated_unix: session.updated_unix,
            folder_name: session.folder_name,
            active_file: session.active_file,
            message_count: session.entries.len(),
        });
    }
    items.sort_by(|a, b| b.updated_unix.cmp(&a.updated_unix));
    items.truncate(MAX_SESSIONS);
    items
}

pub fn load(dir: &Path, id: &str) -> Option<SavedSession> {
    if !valid_id(id) || ensure_safe_history_dir(dir).is_err() {
        return None;
    }
    let path = dir.join(format!("{id}.json"));
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file()
        || focusview_file_identity::is_reparse_or_link(&path, &meta)
        || meta.len() > MAX_SESSION_BYTES
    {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn delete(dir: &Path, id: &str) {
    if valid_id(id) && ensure_safe_history_dir(dir).is_ok() {
        let path = dir.join(format!("{id}.json"));
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.is_file()
            && !focusview_file_identity::is_reparse_or_link(&path, &meta)
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn prune_old_sessions(dir: &Path) {
    if ensure_safe_history_dir(dir).is_err() {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut all: Vec<(u64, String)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file()
            || focusview_file_identity::is_reparse_or_link(&path, &meta)
            || meta.len() > MAX_SESSION_BYTES
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !valid_id(stem) {
            continue;
        }
        let stamp = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        all.push((stamp, stem.to_owned()));
    }
    if all.len() <= MAX_SESSIONS {
        return;
    }
    all.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_id) in &all[MAX_SESSIONS..] {
        delete(dir, old_id);
    }
}

pub fn format_relative_age(updated_unix: u64) -> String {
    let now = now_unix();
    let diff = now.saturating_sub(updated_unix);
    if diff < 60 {
        "Just now".into()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_lists_loads_and_deletes_sessions_cleanly() {
        let dir = std::env::temp_dir().join(format!("focusview-history-test-{}", new_session_id()));
        let session = SavedSession {
            id: "chat-test-1".into(),
            title: "Stock QC review".into(),
            updated_unix: now_unix(),
            folder_name: Some("Delivery".into()),
            active_file: Some("batch_32.png".into()),
            provider: Provider::AntigravityCli,
            model: "gemini-4-neon-high".into(),
            cli_session_id: Some("conv-123".into()),
            entries: vec![
                ChatEntry {
                    role: "YOU".into(),
                    content: "Review for Adobe Stock".into(),
                    model: None,
                    attachments: vec!["batch_32.png".into()],
                    attachment_paths: vec![],
                },
                ChatEntry {
                    role: "ASSISTANT".into(),
                    content: "Strong side lighting.".into(),
                    model: Some("gemini-4-neon-high".into()),
                    attachments: vec![],
                    attachment_paths: vec![],
                },
            ],
        };
        save(&dir, &session).unwrap();
        let summaries = list(&dir);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].title, "Stock QC review");
        let loaded = load(&dir, "chat-test-1").unwrap();
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.cli_session_id.as_deref(), Some("conv-123"));
        delete(&dir, "chat-test-1");
        assert!(list(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
