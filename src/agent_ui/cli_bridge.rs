//! Local Official CLI Bridge for ChatGPT (`codex` CLI) and Gemini (`gemini` CLI).
//! Uses the user's own already-installed, already-authenticated official vendor CLI
//! binaries with zero credential scraping, zero startup cost, and clean process cancellation.
use focusview_agent::task::Progress;
use focusview_cloud::{Cancellation, Error, Provider, Result, chat};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static TEMP_NONCE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliStatus {
    pub installed: bool,
    pub signed_in: Option<bool>,
    pub binary: Option<PathBuf>,
    pub default_model: Option<String>,
    pub models: Vec<String>,
    pub detail: String,
}

impl CliStatus {
    pub fn ready(&self) -> bool {
        self.installed && self.signed_in != Some(false)
    }
}

pub fn probe(provider: Provider) -> CliStatus {
    match provider {
        Provider::CodexCli => probe_codex(),
        Provider::AntigravityCli => probe_agy(),
        _ => CliStatus::default(),
    }
}

fn find_on_path(candidates: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in candidates {
            let full = dir.join(name);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn find_codex_binary() -> Option<PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let desktop_cli = PathBuf::from(&local)
            .join("Programs")
            .join("OpenAI")
            .join("Codex")
            .join("bin")
            .join("codex.exe");
        if desktop_cli.is_file() {
            return Some(desktop_cli);
        }
    }
    if let Some(found) = find_on_path(&["codex.exe", "codex.cmd", "codex"]) {
        return Some(found);
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let npm = PathBuf::from(appdata).join("npm").join("codex.cmd");
        if npm.is_file() {
            return Some(npm);
        }
    }
    None
}

fn find_agy_binary() -> Option<PathBuf> {
    if let Some(found) = find_on_path(&["agy.exe", "agy.cmd", "agy"]) {
        return Some(found);
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let local_bin = PathBuf::from(&home).join(".local").join("bin").join("agy.exe");
        if local_bin.is_file() {
            return Some(local_bin);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let prog = PathBuf::from(local)
            .join("Programs")
            .join("Antigravity")
            .join("bin")
            .join("agy.exe");
        if prog.is_file() {
            return Some(prog);
        }
    }
    None
}

fn command_for_binary(bin: &Path) -> Command {
    let is_script = bin
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    let mut cmd = if cfg!(windows) && is_script {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(bin);
        c
    } else {
        Command::new(bin)
    };
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn codex_home_dir() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("CODEX_HOME") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return Some(p);
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join(".codex"))
}

fn read_codex_configured_model() -> Option<String> {
    let contents = fs::read_to_string(codex_home_dir()?.join("config.toml")).ok()?;
    for line in contents.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("model") {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                let val = val.trim().trim_matches('"').trim_matches('\'').trim();
                if !val.is_empty() && val.len() <= 80 {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

pub(super) fn parse_codex_models_cache(bytes: &[u8], default_model: Option<&str>) -> Vec<String> {
    let Ok(root) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let Some(items) = root["models"].as_array() else {
        return Vec::new();
    };
    let mut slugs = Vec::new();
    for item in items {
        let visibility = item["visibility"].as_str().unwrap_or("list");
        if visibility.eq_ignore_ascii_case("hide") {
            continue;
        }
        if let Some(slug) = item["slug"].as_str() {
            let slug = slug.trim();
            if !slug.is_empty()
                && slug.len() <= 128
                && !slug.chars().any(char::is_control)
                && !slugs.iter().any(|existing| existing == slug)
            {
                slugs.push(slug.to_owned());
            }
        }
    }
    if let Some(def) = default_model.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(pos) = slugs.iter().position(|s| s == def) {
            if pos > 0 {
                let item = slugs.remove(pos);
                slugs.insert(0, item);
            }
        } else {
            slugs.insert(0, def.to_owned());
        }
    }
    slugs
}

pub fn list_codex_models() -> Vec<String> {
    let default_model = read_codex_configured_model();
    let Some(dir) = codex_home_dir() else {
        return default_model.into_iter().collect();
    };
    let cache_path = dir.join("models_cache.json");
    let models = fs::metadata(&cache_path)
        .ok()
        .filter(|m| m.is_file() && m.len() <= 4 * 1024 * 1024)
        .and_then(|_| fs::read(&cache_path).ok())
        .map(|bytes| parse_codex_models_cache(&bytes, default_model.as_deref()))
        .unwrap_or_default();
    if models.is_empty() {
        default_model.into_iter().collect()
    } else {
        models
    }
}

fn probe_codex() -> CliStatus {
    let Some(bin) = find_codex_binary() else {
        return CliStatus {
            installed: false,
            signed_in: None,
            binary: None,
            default_model: None,
            models: Vec::new(),
            detail: "Codex CLI not found. Install Codex to use your ChatGPT subscription.".into(),
        };
    };
    let default_model = read_codex_configured_model();
    let models = list_codex_models();
    let mut cmd = command_for_binary(&bin);
    cmd.args(["login", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match cmd.output() {
        Ok(out) => {
            let combined = format!(
                "{} {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let trimmed = combined.trim();
            let logged_in = out.status.success()
                || trimmed.to_ascii_lowercase().contains("logged in");
            if logged_in {
                let status_line = if trimmed.is_empty() {
                    "Signed in with ChatGPT".to_owned()
                } else {
                    trimmed
                        .lines()
                        .next()
                        .unwrap_or("Signed in with ChatGPT")
                        .trim()
                        .to_owned()
                };
                let detail = match &default_model {
                    Some(m) => format!("{status_line} · {m}"),
                    None => status_line,
                };
                CliStatus {
                    installed: true,
                    signed_in: Some(true),
                    binary: Some(bin),
                    default_model,
                    models,
                    detail,
                }
            } else {
                CliStatus {
                    installed: true,
                    signed_in: Some(false),
                    binary: Some(bin),
                    default_model,
                    models,
                    detail: "Codex CLI installed — click Sign in to connect ChatGPT.".into(),
                }
            }
        }
        Err(_) => CliStatus {
            installed: true,
            signed_in: None,
            binary: Some(bin),
            default_model,
            models,
            detail: "Codex CLI installed.".into(),
        },
    }
}

pub(super) fn parse_agy_models_output(raw: &str) -> Vec<String> {
    let mut slugs = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Fetching ")
            || trimmed.starts_with("Usage")
            || trimmed.starts_with("Error")
        {
            continue;
        }
        let slug = trimmed.split('\t').next().unwrap_or("").trim();
        if !slug.is_empty()
            && slug.len() <= 128
            && slug
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            && !slugs.iter().any(|existing| existing == slug)
        {
            slugs.push(slug.to_owned());
        }
    }
    slugs
}

pub fn list_agy_models() -> Vec<String> {
    let Some(bin) = find_agy_binary() else {
        return Vec::new();
    };
    let mut cmd = command_for_binary(&bin);
    cmd.arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_agy_models_output(&stdout)
}

fn probe_agy() -> CliStatus {
    let Some(bin) = find_agy_binary() else {
        return CliStatus {
            installed: false,
            signed_in: None,
            binary: None,
            default_model: None,
            models: Vec::new(),
            detail: "Antigravity CLI (agy) not found. Install it to use your Google subscription."
                .into(),
        };
    };
    let models = list_agy_models();
    if !models.is_empty() {
        let default_model = models
            .iter()
            .find(|m| m.contains("carbon-high") || m.contains("neon-high"))
            .or_else(|| models.first())
            .cloned();
        let detail = format!("Signed in · {} models available", models.len());
        CliStatus {
            installed: true,
            signed_in: Some(true),
            binary: Some(bin),
            default_model,
            models,
            detail,
        }
    } else {
        CliStatus {
            installed: true,
            signed_in: Some(false),
            binary: Some(bin),
            default_model: None,
            models: Vec::new(),
            detail: "Antigravity CLI installed — click Sign in to connect your Google account."
                .into(),
        }
    }
}

pub fn open_login_terminal(provider: Provider) -> std::result::Result<(), String> {
    let Some(bin) = (match provider {
        Provider::CodexCli => find_codex_binary(),
        Provider::AntigravityCli => find_agy_binary(),
        _ => None,
    }) else {
        return Err("CLI binary is not installed on this PC.".into());
    };
    let bin_str = bin.to_string_lossy();
    let launch_cmd = match provider {
        Provider::CodexCli => format!("\"{bin_str}\" login"),
        Provider::AntigravityCli => format!("\"{bin_str}\""),
        _ => return Err("Unsupported CLI provider.".into()),
    };
    Command::new("cmd.exe")
        .args(["/C", "start", "FocusView CLI Sign-In", "cmd.exe", "/K", &launch_cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open sign-in terminal: {e}"))
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn materialize_images(
    cache_root: &Path,
    request: &chat::Request,
) -> Result<(Option<TempDirGuard>, Vec<PathBuf>)> {
    let images = request.all_images();
    if images.is_empty() {
        return Ok((None, Vec::new()));
    }
    fs::create_dir_all(cache_root).map_err(|_| Error::InvalidRequest)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::InvalidRequest)?
        .as_nanos();
    let dir = cache_root.join(format!(
        "cli-{}-{stamp}-{}",
        std::process::id(),
        TEMP_NONCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).map_err(|_| Error::InvalidRequest)?;
    let guard = TempDirGuard(dir.clone());
    let mut paths = Vec::with_capacity(images.len());
    for (idx, img) in images.into_iter().enumerate() {
        let ext = match img.mime() {
            "image/png" => "png",
            "image/webp" => "webp",
            _ => "jpg",
        };
        let path = dir.join(format!("image-{}.{}", idx + 1, ext));
        let bytes = img.encoded()?;
        fs::write(&path, bytes).map_err(|_| Error::InvalidRequest)?;
        paths.push(path);
    }
    Ok((Some(guard), paths))
}

fn compose_prompt(
    request: &chat::Request,
    attached_paths: &[PathBuf],
    attachment_names: &[String],
    resuming: bool,
) -> String {
    let mut out = String::new();
    if !resuming {
        if !request.instructions.trim().is_empty() {
            out.push_str(request.instructions.trim());
            out.push_str("\n\n");
        }
        out.push_str(
            "IMPORTANT RESPONSE FORMAT RULES:\n\
             - You are chatting inside FocusView (a photo/media viewer, NOT a code editor).\n\
             - Keep replies natural and conversational: answer casual questions in 1–3 flowing sentences of plain prose instead of rigid bullet lists or 'Key visual details:' headers. Only use bullets or sections when asked for a detailed critique or structured output.\n\
             - Refer to photos by their real filename (from viewport context or attachment names), NEVER by temporary preview paths like `image-1.jpg` or `file:///` Markdown links.\n\
             - Never mention internal tools like `read_file`.\n\n",
        );
        if request.messages.len() > 1 {
            out.push_str("Previous conversation:\n");
            for msg in &request.messages[..request.messages.len() - 1] {
                let role = if msg.role == chat::Role::User {
                    "User"
                } else {
                    "Assistant"
                };
                out.push_str(role);
                out.push_str(": ");
                out.push_str(msg.content.trim());
                out.push('\n');
            }
            out.push('\n');
        }
    } else if !request.instructions.trim().is_empty() {
        // On resumed turns, still send current viewport context if it changed.
        if let Some(idx) = request.instructions.find("Current FocusView viewport") {
            out.push_str(request.instructions[idx..].trim());
            out.push_str("\n\n");
        }
    }
    if !attached_paths.is_empty() {
        out.push_str("Inspect the attached photo(s) using read_file before answering (refer to them only by their real filename, never the temp path):\n");
        for (idx, path) in attached_paths.iter().enumerate() {
            let real_name = attachment_names
                .get(idx)
                .map(String::as_str)
                .unwrap_or("attached photo");
            out.push_str(&format!("- {real_name} -> {}\n", path.to_string_lossy()));
        }
        out.push('\n');
    } else if !attachment_names.is_empty() {
        out.push_str(&format!(
            "Attached photo(s): {}\n\n",
            attachment_names.join(", ")
        ));
    }
    if let Some(last) = request.messages.last() {
        out.push_str(last.content.trim());
    }
    out
}

fn rescue_generated_images(
    temp_dir: Option<&Path>,
    input_paths: &[PathBuf],
    cache_root: &Path,
    reply_text: &mut String,
) {
    let Some(dir) = temp_dir else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let gen_dir = cache_root.join("generated");
    let mut rescued_any = Vec::new();
    for entry in entries.flatten() {
        let src = entry.path();
        if !src.is_file()
            || !crate::m5_formats::image(&src)
            || input_paths
                .iter()
                .any(|inp| crate::live_folder::same_path(inp, &src))
        {
            continue;
        }
        if fs::create_dir_all(&gen_dir).is_err() {
            continue;
        }
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "generated".into());
        let ext = src
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "png".into());
        let mut dst = gen_dir.join(format!("{stem}.{ext}"));
        if dst.exists() {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            dst = gen_dir.join(format!(
                "{stem}_{stamp}_{}.{ext}",
                TEMP_NONCE.fetch_add(1, Ordering::Relaxed)
            ));
        }
        let moved = fs::rename(&src, &dst).is_ok()
            || (fs::copy(&src, &dst).is_ok() && fs::remove_file(&src).is_ok());
        if !moved {
            continue;
        }
        let src_raw = src.to_string_lossy().into_owned();
        let dst_raw = dst.to_string_lossy().into_owned();
        let src_fwd = src_raw.replace('\\', "/");
        let dst_fwd = dst_raw.replace('\\', "/");
        let src_json = src_raw.replace('\\', "\\\\");
        let dst_json = dst_raw.replace('\\', "\\\\");
        let mut replaced = false;
        for (from, to) in [
            (&src_json, &dst_json),
            (&src_raw, &dst_raw),
            (&src_fwd, &dst_fwd),
        ] {
            if reply_text.contains(from.as_str()) {
                *reply_text = reply_text.replace(from.as_str(), to.as_str());
                replaced = true;
            }
        }
        rescued_any.push((dst_raw, replaced));
    }
    for (dst_raw, replaced) in rescued_any {
        if !replaced && !reply_text.contains(&dst_raw) {
            let escaped = serde_json::to_string(&dst_raw).unwrap_or_else(|_| format!("\"{dst_raw}\""));
            reply_text.push_str(&format!("\n\n```focusview-image\n{{\"path\":{escaped}}}\n```"));
        }
    }
}

pub fn run_chat(
    request: &chat::Request,
    cache_root: &Path,
    resume_session_id: Option<&str>,
    attachment_names: &[String],
    cancel: &Cancellation,
    progress: &Progress,
) -> Result<chat::Reply> {
    focusview_cloud::check(cancel)?;
    let (guard, image_paths) = materialize_images(cache_root, request)?;
    let primary_real_name = attachment_names.first().map(String::as_str);
    let mut reply = match request.provider {
        Provider::CodexCli => run_codex(
            request,
            &image_paths,
            attachment_names,
            resume_session_id,
            cancel,
            progress,
        )?,
        Provider::AntigravityCli => run_agy(
            request,
            &image_paths,
            attachment_names,
            resume_session_id,
            cache_root,
            cancel,
            progress,
        )?,
        _ => return Err(Error::Unsupported),
    };
    rescue_generated_images(
        guard.as_ref().map(|g| g.0.as_path()),
        &image_paths,
        cache_root,
        &mut reply.text,
    );
    reply.text = super::cards::sanitize_leaked_temp_links(&reply.text, primary_real_name);
    Ok(reply)
}

fn run_codex(
    request: &chat::Request,
    image_paths: &[PathBuf],
    attachment_names: &[String],
    resume_session_id: Option<&str>,
    cancel: &Cancellation,
    progress: &Progress,
) -> Result<chat::Reply> {
    let bin = find_codex_binary().ok_or(Error::Credential)?;
    let mut cmd = command_for_binary(&bin);
    let resuming = resume_session_id.is_some_and(|id| !id.trim().is_empty());
    if let Some(session_id) = resume_session_id.filter(|id| !id.trim().is_empty()) {
        cmd.args([
            "exec",
            "resume",
            "--skip-git-repo-check",
            "--ignore-user-config",
            "--ignore-rules",
            "--json",
        ]);
        let model = request.model.trim();
        if !model.is_empty() && !model.eq_ignore_ascii_case("default") {
            cmd.arg("-m").arg(model);
        }
        for path in image_paths {
            cmd.arg("-i").arg(path);
        }
        cmd.arg(session_id).arg("-");
    } else {
        cmd.args([
            "exec",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--ignore-user-config",
            "--ignore-rules",
            "--color",
            "never",
            "--json",
        ]);
        let model = request.model.trim();
        if !model.is_empty() && !model.eq_ignore_ascii_case("default") {
            cmd.arg("-m").arg(model);
        }
        for path in image_paths {
            cmd.arg("-i").arg(path);
        }
        cmd.arg("-");
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let prompt = compose_prompt(request, &[], attachment_names, resuming);
    let mut child = cmd.spawn().map_err(|_| Error::Transport)?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let stdout = child.stdout.take().ok_or(Error::Transport)?;
    let stderr = child.stderr.take().ok_or(Error::Transport)?;

    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_slot = stderr_buf.clone();
    let stderr_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut reader = stderr;
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if buf.len() < 16384 {
                let take = (16384 - buf.len()).min(n);
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        if let Ok(mut guard) = stderr_slot.lock() {
            *guard = String::from_utf8_lossy(&buf).into_owned();
        }
    });

    let (line_tx, line_rx) = mpsc::channel::<String>();
    let stdout_thread = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(std::result::Result::ok) {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut latest_text = String::new();
    let mut streamed_len = 0usize;
    let mut cli_error: Option<String> = None;
    let mut thread_id: Option<String> = resume_session_id.map(str::to_owned);
    let deadline = std::time::Instant::now() + Duration::from_secs(180);

    loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Timeout);
        }
        match line_rx.recv_timeout(Duration::from_millis(40)) {
            Ok(line) => {
                if let Some(tid) = parse_codex_thread_id(&line) {
                    thread_id = Some(tid);
                }
                if let Some((text, err)) = parse_codex_jsonl_line(&line) {
                    if let Some(err) = err {
                        cli_error = Some(err);
                    }
                    if let Some(text) = text {
                        if text.starts_with(&latest_text) && text.len() > streamed_len {
                            progress.append(&text[streamed_len..]);
                            streamed_len = text.len();
                            latest_text = text;
                        } else if !text.is_empty() && text != latest_text {
                            if !latest_text.is_empty() {
                                progress.append("\n\n");
                                latest_text.push_str("\n\n");
                            }
                            progress.append(&text);
                            latest_text.push_str(&text);
                            streamed_len = latest_text.len();
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let status = child.wait().map_err(|_| Error::Transport)?;
    let _ = stdout_thread.join();
    let _ = stderr_thread.join();

    let text = latest_text.trim().to_owned();
    if !text.is_empty() {
        return Ok(chat::Reply {
            text,
            response_id: thread_id,
            calls: vec![],
            continuation: vec![],
        });
    }
    if let Some(err) = cli_error {
        return Err(Error::ProviderMessage(0, truncate_error(&err)));
    }
    let stderr_text = stderr_buf.lock().map(|g| g.clone()).unwrap_or_default();
    if !status.success() {
        let hint = extract_cli_error(&stderr_text)
            .unwrap_or_else(|| "Codex CLI returned no output. Check `codex login status`.".into());
        return Err(Error::ProviderMessage(0, hint));
    }
    Err(Error::InvalidResponse)
}

fn run_agy(
    request: &chat::Request,
    image_paths: &[PathBuf],
    attachment_names: &[String],
    resume_session_id: Option<&str>,
    cache_root: &Path,
    cancel: &Cancellation,
    progress: &Progress,
) -> Result<chat::Reply> {
    let bin = find_agy_binary().ok_or(Error::Credential)?;
    let mut cmd = command_for_binary(&bin);
    cmd.args(["--output-format", "stream-json", "--disable-slash-commands"]);
    let resuming = resume_session_id.is_some_and(|id| !id.trim().is_empty());
    if let Some(conv_id) = resume_session_id.filter(|id| !id.trim().is_empty()) {
        cmd.arg("--conversation").arg(conv_id);
    }
    let model = request.model.trim();
    if !model.is_empty() && !model.eq_ignore_ascii_case("default") {
        cmd.arg("--model").arg(model);
    }
    if let Some(dir) = image_paths.first().and_then(|p| p.parent()) {
        cmd.arg("--add-dir").arg(dir);
        cmd.current_dir(dir);
    } else if cache_root.is_dir() {
        cmd.current_dir(cache_root);
    }
    let prompt = compose_prompt(request, image_paths, attachment_names, resuming);
    cmd.arg("-p").arg(&prompt);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|_| Error::Transport)?;
    let stdout = child.stdout.take().ok_or(Error::Transport)?;
    let stderr = child.stderr.take().ok_or(Error::Transport)?;

    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_slot = stderr_buf.clone();
    let stderr_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut reader = stderr;
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if buf.len() < 16384 {
                let take = (16384 - buf.len()).min(n);
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        if let Ok(mut guard) = stderr_slot.lock() {
            *guard = String::from_utf8_lossy(&buf).into_owned();
        }
    });

    let (line_tx, line_rx) = mpsc::channel::<String>();
    let stdout_thread = thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(std::result::Result::ok) {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut accumulated = String::new();
    let mut final_result: Option<String> = None;
    let mut conversation_id: Option<String> = resume_session_id.map(str::to_owned);
    let mut cli_error: Option<String> = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(180);

    loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Timeout);
        }
        match line_rx.recv_timeout(Duration::from_millis(40)) {
            Ok(line) => {
                if let Some(ev) = parse_agy_stream_line(&line) {
                    if let Some(cid) = ev.conversation_id {
                        conversation_id = Some(cid);
                    }
                    if let Some(delta) = ev.delta {
                        progress.append(&delta);
                        accumulated.push_str(&delta);
                    }
                    if let Some(res) = ev.final_response {
                        final_result = Some(res);
                    }
                    if let Some(err) = ev.error {
                        cli_error = Some(err);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let status = child.wait().map_err(|_| Error::Transport)?;
    let _ = stdout_thread.join();
    let _ = stderr_thread.join();

    let text = if !accumulated.trim().is_empty() {
        accumulated.trim().to_owned()
    } else if let Some(res) = final_result.filter(|s| !s.trim().is_empty()) {
        res.trim().to_owned()
    } else {
        String::new()
    };
    if !text.is_empty() {
        return Ok(chat::Reply {
            text,
            response_id: conversation_id,
            calls: vec![],
            continuation: vec![],
        });
    }
    if let Some(err) = cli_error {
        return Err(Error::ProviderMessage(0, truncate_error(&err)));
    }
    let stderr_text = stderr_buf.lock().map(|g| g.clone()).unwrap_or_default();
    if !status.success() {
        let hint = extract_cli_error(&stderr_text).unwrap_or_else(|| {
            "Antigravity CLI returned no output. Sign in via Settings → AI Providers.".into()
        });
        return Err(Error::ProviderMessage(0, hint));
    }
    Err(Error::InvalidResponse)
}

fn parse_codex_thread_id(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let root: Value = serde_json::from_str(trimmed).ok()?;
    if root["type"].as_str() == Some("thread.started") {
        root["thread_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .map(str::to_owned)
    } else {
        None
    }
}

pub(super) fn parse_codex_jsonl_line(line: &str) -> Option<(Option<String>, Option<String>)> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let root: Value = serde_json::from_str(trimmed).ok()?;
    let event_type = root["type"].as_str()?;
    match event_type {
        "item.completed" | "item.updated" => {
            let item = &root["item"];
            if item["type"].as_str() == Some("agent_message") {
                if let Some(text) = item["text"].as_str() {
                    return Some((Some(text.to_owned()), None));
                }
            }
            None
        }
        "error" | "turn.failed" => {
            let msg = root["message"]
                .as_str()
                .or_else(|| root["error"]["message"].as_str())
                .unwrap_or("Codex CLI reported an error")
                .to_owned();
            Some((None, Some(msg)))
        }
        _ => None,
    }
}

pub(super) struct AgyStreamEvent {
    pub conversation_id: Option<String>,
    pub delta: Option<String>,
    pub final_response: Option<String>,
    pub error: Option<String>,
}

pub(super) fn parse_agy_stream_line(line: &str) -> Option<AgyStreamEvent> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let root: Value = serde_json::from_str(trimmed).ok()?;
    match root["event"].as_str() {
        Some("init") => {
            let cid = root["conversation_id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .map(str::to_owned)?;
            Some(AgyStreamEvent {
                conversation_id: Some(cid),
                delta: None,
                final_response: None,
                error: None,
            })
        }
        Some("step_update") => {
            let step = &root["step_update"];
            if step["step_type"].as_str() == Some("agent_response")
                && let Some(delta) = step["text_delta"].as_str()
                && !delta.is_empty()
            {
                return Some(AgyStreamEvent {
                    conversation_id: None,
                    delta: Some(delta.to_owned()),
                    final_response: None,
                    error: None,
                });
            }
            None
        }
        Some("result") => {
            let res = &root["result"];
            let cid = res["conversation_id"]
                .as_str()
                .or_else(|| root["conversation_id"].as_str())
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .map(str::to_owned);
            let status = res["status"].as_str().unwrap_or("");
            if status.eq_ignore_ascii_case("SUCCESS") {
                return Some(AgyStreamEvent {
                    conversation_id: cid,
                    delta: None,
                    final_response: res["response"].as_str().map(str::to_owned),
                    error: None,
                });
            }
            let err = res["error"]
                .as_str()
                .or_else(|| res["message"].as_str())
                .unwrap_or("Antigravity CLI request failed")
                .to_owned();
            Some(AgyStreamEvent {
                conversation_id: cid,
                delta: None,
                final_response: None,
                error: Some(err),
            })
        }
        Some("error") => {
            let err = root["error"]
                .as_str()
                .or_else(|| root["message"].as_str())
                .unwrap_or("Antigravity CLI error")
                .to_owned();
            Some(AgyStreamEvent {
                conversation_id: None,
                delta: None,
                final_response: None,
                error: Some(err),
            })
        }
        _ => None,
    }
}

fn extract_cli_error(stderr: &str) -> Option<String> {
    for line in stderr.lines() {
        let t = line.trim();
        if t.contains("Error authenticating:")
            || t.contains("IneligibleTierError")
            || t.contains("not logged in")
            || t.contains("Authentication")
            || t.contains("401")
            || t.contains("403")
        {
            return Some(truncate_error(t));
        }
    }
    stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("at ") && !l.starts_with("202"))
        .map(truncate_error)
}

fn truncate_error(msg: &str) -> String {
    let clean: String = msg
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(220)
        .collect();
    clean.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codex_agent_message_jsonl() {
        let line = r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"Sharp focus and warm light."}}"#;
        let parsed = parse_codex_jsonl_line(line).unwrap();
        assert_eq!(parsed.0.as_deref(), Some("Sharp focus and warm light."));
        assert!(parsed.1.is_none());
    }

    #[test]
    fn parses_agy_stream_json_agent_delta_and_result() {
        let delta_line = r#"{"event":"step_update","step_update":{"step_type":"agent_response","state":"ACTIVE","text_delta":"Solid royal "}}"#;
        let ev = parse_agy_stream_line(delta_line).unwrap();
        assert_eq!(ev.delta.as_deref(), Some("Solid royal "));
        assert!(ev.error.is_none());

        let result_line = r#"{"event":"result","result":{"status":"SUCCESS","response":"Solid royal blue\n"}}"#;
        let res = parse_agy_stream_line(result_line).unwrap();
        assert_eq!(res.final_response.as_deref(), Some("Solid royal blue\n"));
        assert!(res.error.is_none());
    }

    #[test]
    fn parses_agy_models_output_filtering_status_lines() {
        let raw = "Fetching available models...\ngemini-4-neon-high\tGemini Neon (High)\nclaude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)\n";
        assert_eq!(
            parse_agy_models_output(raw),
            vec!["gemini-4-neon-high", "claude-sonnet-5-5-high"]
        );
    }

    #[test]
    fn parses_codex_models_cache_filtering_hidden_models() {
        let raw = br#"{"models":[
            {"slug":"gpt-6.2-sol","visibility":"list"},
            {"slug":"gpt-reserve","visibility":"hide"},
            {"slug":"gpt-6.3-astra","visibility":"list"}
        ]}"#;
        let models = parse_codex_models_cache(raw, Some("gpt-6.3-astra"));
        assert_eq!(models, vec!["gpt-6.3-astra", "gpt-6.2-sol"]);
    }
}
