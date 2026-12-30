use crate::*;
use std::collections::BTreeMap;

pub const FILMSTRIP: &str = "focusview.filmstrip";
pub const AGENT: &str = "focusview.agent";
pub const EDITOR: &str = "focusview.editor";
pub const EXPLORER: &str = "focusview.explorer";
pub const LIBRARY: &str = "focusview.library";
pub const INTELLIGENCE: &str = "focusview.intelligence";
pub const LOCAL_INTELLIGENCE: &str = "focusview.local-intelligence";
pub const MEDIA_ENGINE: &str = "focusview.media-engine";

pub fn media_engine() -> Descriptor {
    Descriptor {
        id: Id::new(MEDIA_ENGINE).expect("fixed ID"),
        name: "Media Engine".into(),
        publisher: "focusview".into(),
        version: "1.0.0".into(),
        kind: Kind::Official,
        load_policy: LoadPolicy::LazyInProcess,
        default_enabled: true,
        capabilities: ["media.video", "media.audio"]
            .into_iter()
            .map(|v| Id::new(v).expect("fixed capability"))
            .collect(),
        required: vec![],
        optional: vec![],
    }
}

pub fn official() -> Vec<Descriptor> {
    [
        (
            AGENT,
            "Agent",
            false,
            &["agent.orchestration", "agent.skills"][..],
        ),
        (
            EDITOR,
            "Editor",
            true,
            &["editor.adjustments", "editor.annotations"][..],
        ),
        (
            EXPLORER,
            "Explorer",
            true,
            &["explorer.browse", "explorer.file-actions"][..],
        ),
        (FILMSTRIP, "Filmstrip", true, &["filmstrip.navigation"][..]),
        (
            INTELLIGENCE,
            "Intelligence",
            false,
            &["intelligence.tools"][..],
        ),
        (
            LIBRARY,
            "Library",
            false,
            &["library.indexing", "library.search"][..],
        ),
        (
            LOCAL_INTELLIGENCE,
            "Local Intelligence",
            false,
            &[
                "intelligence.ocr",
                "intelligence.embeddings",
                "intelligence.vision",
            ][..],
        ),
    ]
    .into_iter()
    .map(|(id, name, enabled, capabilities)| Descriptor {
        id: Id::new(id).expect("fixed ID"),
        name: name.into(),
        publisher: "focusview".into(),
        version: "1.0.0".into(),
        kind: Kind::Official,
        load_policy: if id == LOCAL_INTELLIGENCE {
            LoadPolicy::OnDemandOutOfProcess
        } else {
            LoadPolicy::LazyInProcess
        },
        default_enabled: enabled,
        capabilities: capabilities
            .iter()
            .map(|v| Id::new(*v).expect("fixed capability"))
            .collect(),
        required: vec![],
        optional: if matches!(id, INTELLIGENCE | LIBRARY) {
            vec![Id::new(LOCAL_INTELLIGENCE).expect("fixed ID")]
        } else {
            vec![]
        },
    })
    .collect()
}

/// Preferences are desired enablement only. They never imply installation or
/// load a component. This Rust application has no C# settings migration.
pub fn normalize_preferences(source: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
    let mut output: BTreeMap<_, _> = official()
        .into_iter()
        .map(|d| (d.id.to_string(), d.default_enabled))
        .collect();
    for (raw, enabled) in source {
        if let Ok(id) = Id::new(raw.trim()) {
            if output.len() == 512 && !output.contains_key(id.as_str()) {
                break;
            }
            output.insert(id.to_string(), *enabled);
        }
    }
    output
}
