use crate::{skills::Skill, *};
use focusview_cloud::{
    Provider,
    chat::{self, Message, Role, ToolCall, ToolOutput},
    matrix,
};
use focusview_components::actions;
use serde_json::json;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub provider: Provider,
    pub model: String,
    pub skill: Skill,
}
#[derive(Default)]
pub struct Conversation {
    config: Option<Config>,
    history: Vec<Message>,
    previous: Option<String>,
    epoch: u64,
}
pub struct Turn {
    pub request: chat::Request,
    config: Config,
    epoch: u64,
    prompt: String,
    rounds: u8,
    seen: std::collections::BTreeSet<String>,
    pending: Option<ToolCall>,
}
impl Conversation {
    pub fn reset(&mut self) {
        self.history.clear();
        self.previous = None;
        self.config = None;
        self.epoch = self.epoch.wrapping_add(1);
    }
    pub fn history(&self) -> &[Message] {
        &self.history
    }
    pub fn prepare(
        &mut self,
        config: Config,
        prompt: String,
        instructions: String,
        image: Option<chat::ImagePayload>,
    ) -> Result<Turn> {
        if self.config.as_ref().is_some_and(|v| v != &config) {
            self.reset();
        }
        self.config = Some(config.clone());
        if self.history.len() > 98 {
            return Err(Error::Limit);
        }
        let mut messages = if config.provider == Provider::OpenAI && self.previous.is_some() {
            vec![]
        } else {
            self.history.clone()
        };
        messages.push(Message {
            role: Role::User,
            content: prompt.clone(),
        });
        let tools = match config.skill {
            Skill::Chat => vec![],
            Skill::Custom => vec![matrix::tool()],
            Skill::Viewer => viewer_tools(),
        };
        let request = chat::Request {
            provider: config.provider,
            model: config.model.clone(),
            instructions,
            messages,
            image,
            extra_images: vec![],
            base_url: None,
            tools,
            previous_response: self.previous.clone(),
            outputs: vec![],
            continuation: vec![],
            max_tokens: 1800,
        };
        request.validate(config.skill == Skill::Chat)?;
        Ok(Turn {
            request,
            config,
            epoch: self.epoch,
            prompt,
            rounds: 0,
            seen: Default::default(),
            pending: None,
        })
    }
    pub fn complete(&mut self, turn: Turn, reply: &chat::Reply) -> Result<()> {
        if turn.epoch != self.epoch || self.config.as_ref() != Some(&turn.config) {
            return Err(Error::ConsentMismatch);
        }
        if !reply.calls.is_empty() {
            return Err(Error::InvalidResponse);
        }
        if reply.text.chars().count() > 32000 {
            return Err(Error::Limit);
        }
        if !reply.text.is_empty() {
            self.history.push(Message {
                role: Role::User,
                content: turn.prompt,
            });
            self.history.push(Message {
                role: Role::Assistant,
                content: reply.text.clone(),
            });
        }
        self.previous = if turn.config.provider == Provider::OpenAI {
            reply.response_id.clone()
        } else {
            None
        };
        self.epoch = self.epoch.wrapping_add(1);
        Ok(())
    }
}
impl Turn {
    pub fn streaming(&self) -> bool {
        self.config.skill == Skill::Chat
    }
    pub fn tool(&mut self, reply: &chat::Reply) -> Result<ToolCall> {
        if reply.calls.len() != 1 || self.rounds == 3 || self.pending.is_some() {
            return Err(Error::Limit);
        }
        let call = reply.calls[0].clone();
        if self.seen.contains(&call.id) {
            return Err(Error::InvalidResponse);
        }
        if self.request.provider == Provider::OpenAI {
            if reply.response_id.as_ref().is_none_or(|id| id.is_empty()) {
                return Err(Error::InvalidResponse);
            }
        } else if reply.continuation.is_empty() {
            return Err(Error::InvalidResponse);
        }
        let allowed = match self.config.skill {
            Skill::Chat => false,
            Skill::Custom => call.name == matrix::TOOL_NAME,
            Skill::Viewer => viewer_action_id(&call.name).is_some(),
        };
        if !allowed {
            return Err(Error::Unsupported);
        }
        self.rounds += 1;
        self.seen.insert(call.id.clone());
        self.pending = Some(call.clone());
        Ok(call)
    }
    pub fn continue_with(&mut self, reply: &chat::Reply, output: ToolOutput) -> Result<()> {
        if reply.calls.len() != 1
            || self.pending.as_ref() != reply.calls.first()
            || reply.calls[0].id != output.id
            || reply.calls[0].name != output.name
        {
            return Err(Error::InvalidResponse);
        }
        if self.request.provider == Provider::OpenAI {
            if reply.response_id.as_ref().is_none_or(|v| v.is_empty()) {
                return Err(Error::InvalidResponse);
            }
            self.request.messages.clear();
        } else if reply.continuation.is_empty() {
            return Err(Error::InvalidResponse);
        }
        self.request.image = None;
        self.request.extra_images.clear();
        self.request.previous_response = reply.response_id.clone();
        self.request.continuation = reply.continuation.clone();
        self.request.outputs = vec![output];
        self.request.validate(false)?;
        self.pending = None;
        Ok(())
    }
}
pub fn viewer_action_id(name: &str) -> Option<&'static str> {
    match name {
        "viewer_fit" => Some("viewer.fit"),
        "viewer_actual_size" => Some("viewer.actual-size"),
        "filmstrip_toggle" => Some("filmstrip.toggle"),
        _ => None,
    }
}
pub fn viewer_tools() -> Vec<chat::Tool> {
    [("viewer_fit","Fit current image"),("viewer_actual_size","Show current image at actual pixel size"),("filmstrip_toggle","Show or hide Filmstrip")].into_iter().map(|(name,description)|chat::Tool{name:name.into(),description:description.into(),parameters:json!({"type":"object","properties":{},"required":[],"additionalProperties":false})}).collect()
}
pub fn invoke_viewer(
    call: &ToolCall,
    registry: &actions::Registry,
    cancel: &Cancellation,
) -> Result<ToolOutput> {
    let action = viewer_action_id(&call.name).ok_or(Error::Unsupported)?;
    let arguments = call.arguments.as_object().ok_or(Error::InvalidRequest)?;
    let invocation = actions::Invocation {
        id: focusview_components::Id::new(action).map_err(|_| Error::InvalidRequest)?,
        source: actions::Source::Agent,
        arguments: arguments
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    };
    let result = registry.execute(&invocation, &actions::DefaultPolicy, cancel);
    Ok(ToolOutput {
        id: call.id.clone(),
        name: call.name.clone(),
        output: json!({"outcome":format!("{:?}",result.outcome),"code":result.code}),
    })
}
