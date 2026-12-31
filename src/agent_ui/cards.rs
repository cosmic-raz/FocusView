//! Parsers for FocusView-native AI action cards:
//! - `focusview-metadata`: Commercial Title / Description / Category / Keywords card
//! - `focusview-action`: Safe 1-click viewer actions (Favorite, Open sibling, Compare sibling)
//! - Sibling filename mentions in replies so users can jump/compare with 1 click.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetadataProposal {
    pub title: String,
    pub description: String,
    pub category: String,
    pub keywords: Vec<String>,
}

impl MetadataProposal {
    pub fn keywords_csv(&self) -> String {
        self.keywords.join(", ")
    }
}

/// Extracts an optional `focusview-metadata` fenced JSON block, returning
/// `(cleaned_text, Option<MetadataProposal>)`.
pub fn extract_metadata(text: &str) -> (String, Option<MetadataProposal>) {
    let mut found: Option<(usize, usize, MetadataProposal)> = None;
    let mut cursor = 0usize;
    while let Some(rel_start) = text[cursor..].find("```") {
        let fence_start = cursor + rel_start;
        let after_ticks = fence_start + 3;
        let Some(nl_rel) = text[after_ticks..].find('\n') else {
            break;
        };
        let lang = text[after_ticks..after_ticks + nl_rel]
            .trim()
            .to_ascii_lowercase();
        let body_start = after_ticks + nl_rel + 1;
        let Some(close_rel) = text[body_start..].find("```") else {
            break;
        };
        let body_end = body_start + close_rel;
        let fence_end = body_end + 3;
        let body = text[body_start..body_end].trim();
        if (lang == "focusview-metadata" || lang == "json" || lang.is_empty())
            && let Some(meta) = parse_metadata_json(body)
        {
            found = Some((fence_start, fence_end, meta));
            break;
        }
        cursor = fence_end;
    }

    let Some((start, end, proposal)) = found else {
        return (text.to_owned(), None);
    };
    let mut cleaned = String::with_capacity(text.len());
    cleaned.push_str(text[..start].trim_end());
    let tail = text[end..].trim_start();
    if !cleaned.is_empty() && !tail.is_empty() {
        cleaned.push_str("\n\n");
    }
    cleaned.push_str(tail);
    (cleaned, Some(proposal))
}

fn parse_metadata_json(raw: &str) -> Option<MetadataProposal> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let obj = value.as_object()?;
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let category = obj
        .get("category")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let mut keywords = Vec::new();
    if let Some(arr) = obj.get("keywords").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                keywords.push(s.to_owned());
            }
        }
    } else if let Some(csv) = obj.get("keywords").and_then(Value::as_str) {
        for part in csv.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                keywords.push(trimmed.to_owned());
            }
        }
    }
    if title.is_empty() && keywords.is_empty() {
        return None;
    }
    // Avoid misclassifying a focusview-grade JSON block as metadata
    if obj.contains_key("exposure") || obj.contains_key("contrast") || obj.contains_key("shadows") {
        return None;
    }
    Some(MetadataProposal {
        title,
        description,
        category,
        keywords,
    })
}

/// Finds up to 3 sibling filenames from the current folder mentioned in an AI reply,
/// excluding the currently displayed file so users can click to open or compare them.
pub fn find_mentioned_siblings(
    text: &str,
    current_file: Option<&str>,
    siblings: &[String],
) -> Vec<String> {
    let mut hits = Vec::new();
    for name in siblings {
        if current_file.is_some_and(|cur| cur.eq_ignore_ascii_case(name)) {
            continue;
        }
        if name.len() >= 5 && text.contains(name.as_str()) && !hits.iter().any(|h| h == name) {
            hits.push(name.clone());
            if hits.len() >= 3 {
                break;
            }
        }
    }
    hits
}

/// Parses `focusview-rename` fenced JSON blocks for safe 1-click folder/selection batch renaming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameScope {
    All,
    Images,
    Selected,
}

impl RenameScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "folder files",
            Self::Images => "folder images",
            Self::Selected => "selected files",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameProposal {
    Pattern {
        scope: RenameScope,
        pattern: String,
        start: usize,
    },
    Explicit(Vec<(String, String)>),
}

impl RenameProposal {
    pub fn preview_pairs(&self, folder_files: &[String], selected_files: &[String]) -> Vec<(String, String)> {
        match self {
            Self::Pattern {
                scope,
                pattern,
                start,
            } => {
                let targets: Vec<&String> = match scope {
                    RenameScope::Selected if !selected_files.is_empty() => {
                        selected_files.iter().collect()
                    }
                    RenameScope::Images => folder_files
                        .iter()
                        .filter(|n| crate::m5_formats::image(std::path::Path::new(n)))
                        .collect(),
                    _ => folder_files.iter().collect(),
                };
                let mut used = std::collections::BTreeSet::new();
                let mut out = Vec::with_capacity(targets.len());
                for (i, orig) in targets.iter().enumerate() {
                    let new_name = format_pattern_name(pattern, orig, start.saturating_add(i));
                    let safe = dedupe_filename(sanitize_filename(&new_name, orig), &mut used);
                    if !safe.is_empty() && !safe.eq_ignore_ascii_case(orig) {
                        out.push(((*orig).clone(), safe));
                    }
                }
                out
            }
            Self::Explicit(pairs) => {
                let mut used = std::collections::BTreeSet::new();
                let mut out = Vec::new();
                for (from, to) in pairs {
                    if let Some(matched) = folder_files
                        .iter()
                        .find(|f| f.eq_ignore_ascii_case(from))
                    {
                        let safe = dedupe_filename(sanitize_filename(to, matched), &mut used);
                        if !safe.is_empty() && !safe.eq_ignore_ascii_case(matched) {
                            out.push((matched.clone(), safe));
                        }
                    }
                }
                out
            }
        }
    }
}

fn format_pattern_name(pattern: &str, original: &str, num: usize) -> String {
    let orig_path = std::path::Path::new(original);
    let stem = orig_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(original);
    let mut rendered = pattern.replace("{name}", stem);
    for (token, width) in [
        ("{0001}", 4),
        ("{####}", 4),
        ("{001}", 3),
        ("{###}", 3),
        ("{01}", 2),
        ("{##}", 2),
        ("{1}", 1),
        ("{#}", 1),
        ("{n}", 1),
    ] {
        if rendered.contains(token) {
            let formatted = format!("{num:0width$}");
            rendered = rendered.replace(token, &formatted);
        }
    }
    if rendered == pattern && !pattern.contains("{name}") {
        rendered = format!("{rendered}_{num:03}");
    }
    rendered
}

fn sanitize_filename(proposed: &str, original: &str) -> String {
    let trimmed = proposed.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let clean: String = trimmed
        .chars()
        .filter(|&c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control())
        .take(180)
        .collect();
    let clean = clean.trim().trim_matches('.').to_owned();
    if clean.is_empty() || clean == "." || clean == ".." {
        return String::new();
    }
    let orig_ext = std::path::Path::new(original)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let has_ext = std::path::Path::new(&clean)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| !e.is_empty() && e.len() <= 6);
    if !orig_ext.is_empty() && !has_ext {
        format!("{clean}.{orig_ext}")
    } else {
        clean
    }
}

fn dedupe_filename(candidate: String, used: &mut std::collections::BTreeSet<String>) -> String {
    if candidate.is_empty() {
        return candidate;
    }
    let key = candidate.to_ascii_lowercase();
    if used.insert(key) {
        return candidate;
    }
    let path = std::path::Path::new(&candidate);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(&candidate);
    let ext = path.extension().and_then(|e| e.to_str());
    for suffix in 2..=9999 {
        let next = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_{suffix}.{e}"),
            _ => format!("{stem}_{suffix}"),
        };
        if used.insert(next.to_ascii_lowercase()) {
            return next;
        }
    }
    String::new()
}

pub fn extract_rename(text: &str) -> (String, Option<RenameProposal>) {
    let mut found: Option<(usize, usize, RenameProposal)> = None;
    let mut cursor = 0usize;
    while let Some(rel_start) = text[cursor..].find("```") {
        let fence_start = cursor + rel_start;
        let after_ticks = fence_start + 3;
        let Some(nl_rel) = text[after_ticks..].find('\n') else {
            break;
        };
        let lang = text[after_ticks..after_ticks + nl_rel]
            .trim()
            .to_ascii_lowercase();
        let body_start = after_ticks + nl_rel + 1;
        let Some(close_rel) = text[body_start..].find("```") else {
            break;
        };
        let body_end = body_start + close_rel;
        let fence_end = body_end + 3;
        let body = text[body_start..body_end].trim();
        if (lang == "focusview-rename" || lang == "json" || lang.is_empty())
            && let Some(prop) = parse_rename_json(body)
        {
            found = Some((fence_start, fence_end, prop));
            break;
        }
        cursor = fence_end;
    }
    let Some((start, end, proposal)) = found else {
        return (text.to_owned(), None);
    };
    let mut cleaned = String::with_capacity(text.len());
    cleaned.push_str(text[..start].trim_end());
    let tail = text[end..].trim_start();
    if !cleaned.is_empty() && !tail.is_empty() {
        cleaned.push_str("\n\n");
    }
    cleaned.push_str(tail);
    (cleaned, Some(proposal))
}

fn parse_rename_json(raw: &str) -> Option<RenameProposal> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let obj = value.as_object()?;
    if let Some(arr) = obj.get("renames").and_then(Value::as_array) {
        let mut pairs = Vec::new();
        for item in arr {
            let from = item.get("from").and_then(Value::as_str).map(str::trim)?;
            let to = item.get("to").and_then(Value::as_str).map(str::trim)?;
            if !from.is_empty() && !to.is_empty() {
                pairs.push((from.to_owned(), to.to_owned()));
            }
        }
        if !pairs.is_empty() {
            return Some(RenameProposal::Explicit(pairs));
        }
    }
    let pattern = obj.get("pattern").and_then(Value::as_str)?.trim();
    if pattern.is_empty() {
        return None;
    }
    let scope = match obj
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or("all")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "selected" => RenameScope::Selected,
        "images" => RenameScope::Images,
        _ => RenameScope::All,
    };
    let start = obj
        .get("start")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(1);
    Some(RenameProposal::Pattern {
        scope,
        pattern: pattern.to_owned(),
        start,
    })
}

/// Extracts generated/local image file paths from an assistant reply so FocusView
/// can render them inline right in the chat with 1-click Open / Save to folder / Compare.
/// Supports explicit ```focusview-image {"path":"..."}``` fences AND raw local image paths
/// (excluding FocusView's own internal `agent-previews` temp files).
pub fn extract_generated_images(text: &str) -> (String, Vec<std::path::PathBuf>) {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    let mut push_if_valid = |raw: &str| {
        let cleaned = raw
            .trim()
            .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '(' | ')' | '<' | '>' | ',' | ';'));
        let cleaned = cleaned
            .strip_prefix("file:///")
            .unwrap_or(cleaned)
            .replace("%20", " ");
        let is_rescued_generated = cleaned.contains("agent-previews\\generated\\")
            || cleaned.contains("agent-previews/generated/");
        if cleaned.is_empty()
            || (!is_rescued_generated
                && (cleaned.contains("agent-previews")
                    || cleaned.contains("\\cli-")
                    || cleaned.contains("/cli-")))
        {
            return;
        }
        let path = std::path::PathBuf::from(&cleaned);
        if path.is_absolute()
            && crate::m5_formats::image(&path)
            && !paths.iter().any(|p| crate::live_folder::same_path(p, &path))
            && std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= 64 * 1024 * 1024)
        {
            paths.push(path);
        }
    };

    // 1. Strip any explicit ```focusview-image ...``` blocks and collect their path(s).
    let mut cleaned = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while let Some(rel_start) = text[cursor..].find("```") {
        let fence_start = cursor + rel_start;
        let after_ticks = fence_start + 3;
        let Some(nl_rel) = text[after_ticks..].find('\n') else {
            break;
        };
        let lang = text[after_ticks..after_ticks + nl_rel]
            .trim()
            .to_ascii_lowercase();
        let body_start = after_ticks + nl_rel + 1;
        let Some(close_rel) = text[body_start..].find("```") else {
            break;
        };
        let body_end = body_start + close_rel;
        let fence_end = body_end + 3;
        if lang == "focusview-image" {
            let body = text[body_start..body_end].trim();
            if let Ok(val) = serde_json::from_str::<Value>(body) {
                if let Some(p) = val.get("path").and_then(Value::as_str) {
                    push_if_valid(p);
                }
                if let Some(arr) = val.get("paths").and_then(Value::as_array) {
                    for item in arr {
                        if let Some(p) = item.as_str() {
                            push_if_valid(p);
                        }
                    }
                }
            } else {
                for line in body.lines() {
                    push_if_valid(line);
                }
            }
            cleaned.push_str(text[cursor..fence_start].trim_end());
            cursor = fence_end;
            if !text[cursor..].trim_start().is_empty() && !cleaned.is_empty() {
                cleaned.push_str("\n\n");
            }
            cursor += text[cursor..].len() - text[cursor..].trim_start().len();
            continue;
        }
        cleaned.push_str(&text[cursor..fence_end]);
        cursor = fence_end;
    }
    cleaned.push_str(&text[cursor..]);

    // 2. Also scan inline/standalone Windows paths like `C:\Users\...\new_idea.jpg` or `D:\...\foo.png`.
    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let start = i;
            let mut end = i + 3;
            while end < bytes.len() {
                let b = bytes[end];
                if matches!(b, b'\r' | b'\n' | b'`' | b'"' | b'\'' | b')' | b'>' | b']') {
                    break;
                }
                end += 1;
            }
            let slice = cleaned[start..end].trim_end_matches(['.', ',', ';', ':']);
            // Check whole slice (supports spaces in path) as well as first whitespace token.
            push_if_valid(slice);
            if let Some(first_tok) = slice.split_whitespace().next() {
                push_if_valid(first_tok.trim_end_matches(['.', ',', ';', ':']));
            }
            i = end;
        } else {
            i += 1;
        }
    }

    paths.truncate(4);
    (cleaned, paths)
}

/// Sanitizes leaked temporary preview links like `[image-1.jpg](file:///.../agent-previews/cli-.../image-1.jpg)`
/// into clean display text (or the active real filename when known).
pub fn sanitize_leaked_temp_links(text: &str, active_filename: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open_bracket) = rest.find('[') {
        out.push_str(&rest[..open_bracket]);
        let after_open = &rest[open_bracket + 1..];
        let Some(close_bracket) = after_open.find("](") else {
            out.push('[');
            rest = after_open;
            continue;
        };
        let label = &after_open[..close_bracket];
        let after_paren = &after_open[close_bracket + 2..];
        let Some(close_paren) = after_paren.find(')') else {
            out.push('[');
            rest = after_open;
            continue;
        };
        let url = &after_paren[..close_paren];
        let is_rescued_generated = url.contains("agent-previews/generated/")
            || url.contains("agent-previews\\generated\\");
        let is_temp_preview =
            !is_rescued_generated && (url.contains("agent-previews") || url.contains("cli-"));
        if is_temp_preview {
            if label.starts_with("image-")
                && let Some(real) = active_filename
            {
                out.push_str(real);
            } else {
                out.push_str(label);
            }
        } else {
            out.push('[');
            out.push_str(label);
            out.push_str("](");
            out.push_str(url);
            out.push(')');
        }
        rest = &after_paren[close_paren + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_focusview_metadata_card() {
        let reply = "Great lighting.\n\n```focusview-metadata\n{\"title\":\"Handmade Italian Garganelli Pasta on Rustic Board\",\"category\":\"Food\",\"keywords\":[\"garganelli\",\"handmade pasta\",\"rustic kitchen\"]}\n```";
        let (prose, meta) = extract_metadata(reply);
        assert_eq!(prose, "Great lighting.");
        let meta = meta.expect("metadata parsed");
        assert_eq!(meta.title, "Handmade Italian Garganelli Pasta on Rustic Board");
        assert_eq!(meta.category, "Food");
        assert_eq!(meta.keywords_csv(), "garganelli, handmade pasta, rustic kitchen");
    }

    #[test]
    fn sanitizes_leaked_temp_preview_links_to_real_filename() {
        let raw = "The lighting in [image-1.jpg](file:///C:/Users/Example/AppData/Local/FocusViewRust/agent-previews/cli-9188-123/image-1.jpg) is warm.";
        assert_eq!(
            sanitize_leaked_temp_links(raw, Some("batch_32_prompt_0003.png")),
            "The lighting in batch_32_prompt_0003.png is warm."
        );
    }

    #[test]
    fn detects_mentioned_sibling_filenames() {
        let siblings = vec![
            "batch_32_prompt_0001.png".into(),
            "batch_32_prompt_0002.png".into(),
            "batch_32_prompt_0003.png".into(),
        ];
        let hits = find_mentioned_siblings(
            "Compare batch_32_prompt_0003.png with batch_32_prompt_0001.png for sharper dough.",
            Some("batch_32_prompt_0003.png"),
            &siblings,
        );
        assert_eq!(hits, vec!["batch_32_prompt_0001.png"]);
    }
}
