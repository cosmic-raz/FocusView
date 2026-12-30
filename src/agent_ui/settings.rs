use focusview_cloud::{AccessMode, PROVIDERS, Provider};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skill {
    #[default]
    Chat,
    Viewer,
    Custom,
}
impl Skill {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Viewer => "Viewer actions",
            Self::Custom => "Custom workflow",
        }
    }
    pub fn core(self) -> focusview_agent::skills::Skill {
        match self {
            Self::Chat => focusview_agent::skills::Skill::Chat,
            Self::Viewer => focusview_agent::skills::Skill::Viewer,
            Self::Custom => focusview_agent::skills::Skill::Custom,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Models {
    pub chat: String,
    pub image: String,
}
impl Default for Models {
    fn default() -> Self {
        Self {
            chat: Provider::OpenAI.profile().model.into(),
            image: Provider::OpenAI.profile().image_model.unwrap_or("").into(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "crate::preferences_value::provider")]
    pub provider: Provider,
    #[serde(deserialize_with = "crate::preferences_value::models")]
    pub models: BTreeMap<Provider, Models>,
    #[serde(deserialize_with = "crate::preferences_value::skill")]
    pub skill: Skill,
    #[serde(deserialize_with = "crate::preferences_value::access")]
    pub access: AccessMode,
    pub session_context: bool,
    pub see_current_image: bool,
    pub builtin_skill: super::presets::BuiltinSkill,
    pub local_base_url: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: Provider::OpenAI,
            models: PROVIDERS
                .into_iter()
                .map(|provider| {
                    (
                        provider,
                        Models {
                            chat: provider.profile().model.into(),
                            image: provider.profile().image_model.unwrap_or("").into(),
                        },
                    )
                })
                .collect(),
            skill: Skill::Chat,
            access: AccessMode::AskForApproval,
            session_context: false,
            see_current_image: true,
            builtin_skill: super::presets::BuiltinSkill::General,
            local_base_url: "http://127.0.0.1:11434/v1".into(),
        }
    }
}
impl Settings {
    pub fn sanitize(mut self) -> Self {
        for provider in PROVIDERS {
            let models = self.models.entry(provider).or_insert_with(|| Models {
                chat: provider.profile().model.into(),
                image: provider.profile().image_model.unwrap_or("").into(),
            });
            if models.chat.trim().is_empty()
                || models.chat.chars().count() > 256
                || models.chat.chars().any(char::is_control)
            {
                models.chat = provider.profile().model.into();
            }
            if models.image.trim().is_empty()
                || models.image.chars().count() > 256
                || models.image.chars().any(char::is_control)
            {
                models.image = provider.profile().image_model.unwrap_or("").into();
            }
        }
        if focusview_cloud::chat::local_base_url(Some(&self.local_base_url)).is_err() {
            self.local_base_url = "http://127.0.0.1:11434/v1".into();
        }
        self
    }
    pub fn selected(&self) -> &Models {
        self.models
            .get(&self.provider)
            .expect("normalized provider settings")
    }
}
