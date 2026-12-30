use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Provider {
    CodexCli,
    #[serde(alias = "GeminiCli")]
    AntigravityCli,
    OpenRouter,
    Ollama,
    #[default]
    OpenAI,
    Gemini,
    Claude,
    MiniMax,
}
pub const PROVIDERS: [Provider; 8] = [
    Provider::CodexCli,
    Provider::AntigravityCli,
    Provider::OpenRouter,
    Provider::Ollama,
    Provider::OpenAI,
    Provider::Gemini,
    Provider::Claude,
    Provider::MiniMax,
];
pub struct Profile {
    pub name: &'static str,
    pub model: &'static str,
    pub image_model: Option<&'static str>,
    pub vision: bool,
    pub generation: bool,
    pub editing: bool,
    pub tools: bool,
}
impl Provider {
    pub fn is_cli(self) -> bool {
        matches!(self, Self::CodexCli | Self::AntigravityCli)
    }
    pub fn is_local_http(self) -> bool {
        self == Self::Ollama
    }
    pub fn requires_api_key(self) -> bool {
        !self.is_cli() && !self.is_local_http()
    }
    pub fn api_key_url(self) -> Option<&'static str> {
        match self {
            Self::OpenAI => Some("https://platform.openai.com/api-keys"),
            Self::Gemini => Some("https://aistudio.google.com/apikey"),
            Self::Claude => Some("https://console.anthropic.com/settings/keys"),
            Self::OpenRouter => Some("https://openrouter.ai/keys"),
            Self::MiniMax => Some("https://platform.minimax.io"),
            Self::CodexCli => Some("https://github.com/openai/codex"),
            Self::AntigravityCli => Some("https://antigravity.google"),
            Self::Ollama => Some("https://ollama.com"),
        }
    }
    pub fn profile(self) -> Profile {
        let (name, model, image_model, vision, generation, editing, tools) = match self {
            Self::CodexCli => (
                "ChatGPT (Codex CLI)",
                "default",
                None,
                true,
                false,
                false,
                false,
            ),
            Self::AntigravityCli => (
                "Antigravity CLI (Google)",
                "default",
                None,
                true,
                false,
                false,
                false,
            ),
            Self::Ollama => (
                "Local AI (Ollama)",
                "llava",
                None,
                true,
                false,
                false,
                true,
            ),
            Self::OpenAI => (
                "OpenAI",
                "gpt-5",
                Some("gpt-image-2"),
                true,
                true,
                true,
                true,
            ),
            Self::Gemini => (
                "Gemini",
                "gemini-3.7-flash",
                Some("gemini-3.1-flash-image"),
                true,
                true,
                true,
                true,
            ),
            Self::Claude => (
                "Claude",
                "claude-sonnet-5",
                None,
                true,
                false,
                false,
                true,
            ),
            Self::OpenRouter => (
                "OpenRouter",
                "openai/gpt-5",
                Some("openai/gpt-image-2"),
                true,
                true,
                true,
                true,
            ),
            Self::MiniMax => (
                "MiniMax",
                "MiniMax-M2.5",
                Some("image-01"),
                false,
                true,
                false,
                true,
            ),
        };
        Profile {
            name,
            model,
            image_model,
            vision,
            generation,
            editing,
            tools,
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        PROVIDERS
            .into_iter()
            .find(|v| v.profile().name.eq_ignore_ascii_case(value.trim()))
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessMode {
    #[default]
    AskForApproval,
    FullAccess,
}
impl AccessMode {
    pub fn parse(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("FullAccess") {
            Self::FullAccess
        } else {
            Self::AskForApproval
        }
    }
    pub fn requires_image_approval(self) -> bool {
        self != Self::FullAccess
    }
}
pub fn requests_current_image(prompt: &str) -> bool {
    let prompt = prompt.trim().to_lowercase();
    [
        "this image",
        "this photo",
        "this picture",
        "this shot",
        "this file",
        "current image",
        "current photo",
        "current picture",
        "current shot",
        "current file",
        "currently open",
        "currently opened",
        "open image",
        "opened image",
        "open photo",
        "opened photo",
        "open picture",
        "opened picture",
        "open file",
        "opened file",
        "displayed image",
        "displayed photo",
        "shown image",
        "shown photo",
        "visible image",
        "visible photo",
        "selected image",
        "selected photo",
        "image in the viewport",
        "photo in the viewport",
        "picture in the viewport",
        "in the viewer",
        "image on screen",
        "photo on screen",
    ]
    .iter()
    .any(|v| prompt.contains(v))
}
