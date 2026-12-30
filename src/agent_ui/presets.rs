//! Built-in FocusView photography skills, user custom `.md` skills discovery,
//! and `/` slash-command palette definitions.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuiltinSkill {
    #[default]
    General,
    StockQc,
    ColorGrading,
    MetadataKeywords,
    PromptEngineer,
}

impl BuiltinSkill {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::StockQc,
        Self::ColorGrading,
        Self::MetadataKeywords,
        Self::PromptEngineer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General Photo",
            Self::StockQc => "Stock & Commercial QC",
            Self::ColorGrading => "Color Grading",
            Self::MetadataKeywords => "Metadata & Keywords",
            Self::PromptEngineer => "Prompt Engineer",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::StockQc => "Stock QC",
            Self::ColorGrading => "Grading",
            Self::MetadataKeywords => "Keywords",
            Self::PromptEngineer => "Prompts",
        }
    }

    pub fn instructions(self) -> &'static str {
        match self {
            Self::General => "",
            Self::StockQc => {
                "Focus on commercial stock photography readiness (Adobe Stock, Getty, Shutterstock): inspect sharpness and artifacts at 100%, lighting realism, copy space for headlines, distracting props, model/property/trademark release risks, and concrete steps to improve commercial approval and sales."
            }
            Self::ColorGrading => {
                "Act as a senior colorist. Analyze exposure, contrast, white balance, skin/food tones, and mood, then include a fenced ```focusview-grade JSON block using keys from: name, exposure (-2..2), brightness (-100..100), contrast (-100..100), highlights (-100..100), shadows (-100..100), saturation (-100..100), warmth (-100..100), tint (-100..100), clarity (-100..100), fade (0..100), grain (0..100), sharpness (0..100), vignette (0..100), filter (Clean/Warm/Cool/Fade/Punch/Mono/Vivid/Matte/Film/Sepia/Cyan/Rose/Noir/Soft/Dramatic), filter_strength (0..100)."
            }
            Self::MetadataKeywords => {
                "Act as a commercial stock SEO specialist. Return a crisp summary plus a fenced ```focusview-metadata JSON block with keys: title (<= 70 chars, descriptive commercial title, no brand names), description (1-2 sentences), category (e.g. Food, Lifestyle, Architecture, Business, Nature), and keywords (array of 30-40 ranked, lowercase, single- or two-word commercial search terms ordered by relevance)."
            }
            Self::PromptEngineer => {
                "Act as a photography director and prompt engineer. Reverse-engineer the image's subject, lens focal length, lighting direction, color palette, surface textures, and framing into a clean, reusable prompt ready for image generation."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomSkillFile {
    pub name: String,
    pub path: PathBuf,
}

pub fn discover_custom_skills(skills_root: &Path) -> Vec<CustomSkillFile> {
    let mut found = Vec::new();
    let legacy = skills_root.join("custom").join("SKILL.md");
    if legacy.is_file() {
        found.push(CustomSkillFile {
            name: "Custom SKILL.md".into(),
            path: legacy,
        });
    }
    if let Ok(entries) = fs::read_dir(skills_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                if !name.is_empty() {
                    found.push(CustomSkillFile { name, path });
                }
            } else if path.is_dir() {
                let skill_md = path.join("SKILL.md");
                if skill_md.is_file()
                    && !path
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("custom"))
                {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    if !name.is_empty() {
                        found.push(CustomSkillFile {
                            name,
                            path: skill_md,
                        });
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

pub fn load_custom_skill_text(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(32000).collect())
    }
}

pub struct SlashCommand {
    pub command: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub prompt: &'static str,
    pub attach_current: bool,
    pub attach_compare: bool,
}

pub const SLASH_COMMANDS: &[SlashCommand] = &[
    SlashCommand {
        command: "/stock",
        label: "Stock & Commercial QC",
        description: "Review for Adobe Stock / commercial appeal & defects",
        prompt: "Review this photo for commercial stock platforms like Adobe Stock: inspect realism, technical sharpness, lighting, copy space, distracting elements, and give concrete improvements.",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/keywords",
        label: "Title & SEO Keywords",
        description: "Generate commercial title & 35+ Adobe Stock keywords",
        prompt: "Generate commercial stock metadata for this photo. Return a fenced ```focusview-metadata JSON block containing: title (<= 70 chars), description, category, and keywords (array of 35 ranked search terms).",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/grade",
        label: "Suggest Color Grade",
        description: "Propose a non-destructive Editor grade card",
        prompt: "Suggest a tasteful non-destructive color grade for this photo. Briefly explain the look, then include a fenced ```focusview-grade JSON block with keys chosen from: name, exposure (-2..2), brightness (-100..100), contrast (-100..100), highlights (-100..100), shadows (-100..100), saturation (-100..100), warmth (-100..100), tint (-100..100), clarity (-100..100), fade (0..100), grain (0..100), sharpness (0..100), vignette (0..100), filter (Clean/Warm/Cool/Fade/Punch/Mono/Vivid/Matte/Film/Sepia/Cyan/Rose/Noir/Soft/Dramatic), filter_strength (0..100).",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/critique",
        label: "Photography Critique",
        description: "Composition, lighting, color & one concrete fix",
        prompt: "Give a concise photography critique of this photo: composition, lighting, color balance, and the single highest-impact improvement.",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/alt",
        label: "Describe & Alt Text",
        description: "1-sentence alt text plus crisp caption",
        prompt: "Write a crisp 1-sentence accessibility alt text followed by a short caption for this photo.",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/prompt",
        label: "Reverse-Engineer Prompt",
        description: "Extract reusable photography generation prompt",
        prompt: "Reverse-engineer a detailed, reusable image generation prompt capturing the lighting, lens, subject, textures, and composition of this photo.",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/ocr",
        label: "Extract Text",
        description: "Transcribe all visible text in the image",
        prompt: "Transcribe all legible text visible in this image accurately, preserving line breaks.",
        attach_current: true,
        attach_compare: false,
    },
    SlashCommand {
        command: "/compare",
        label: "Compare Panes",
        description: "Compare both side-by-side images",
        prompt: "Compare both attached photos side-by-side: sharpness, exposure, color balance, composition, and which is stronger.",
        attach_current: false,
        attach_compare: true,
    },
];

pub fn matching_slash_commands(input: &str) -> Vec<&'static SlashCommand> {
    let trimmed = input.trim_start();
    if !trimmed.starts_with('/') || trimmed.contains(' ') || trimmed.contains('\n') {
        return Vec::new();
    }
    let query = trimmed.to_ascii_lowercase();
    let needle = &query[1..];
    let mut prefix_hits = Vec::new();
    let mut label_hits = Vec::new();
    for cmd in SLASH_COMMANDS {
        if cmd.command.starts_with(&query) {
            prefix_hits.push(cmd);
        } else if !needle.is_empty()
            && cmd
                .label
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| word.starts_with(needle))
        {
            label_hits.push(cmd);
        }
    }
    prefix_hits.extend(label_hits);
    prefix_hits
}

pub fn open_skills_folder(skills_root: &Path) -> bool {
    let _ = fs::create_dir_all(skills_root);
    #[cfg(windows)]
    {
        use std::process::Command;
        Command::new("explorer.exe").arg(skills_root).spawn().is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = skills_root;
        false
    }
}
