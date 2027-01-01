use crate::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    User,
    Assistant,
}
impl Role {
    fn label(self) -> &'static str {
        if self == Self::User {
            "user"
        } else {
            "assistant"
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}
#[derive(Clone)]
pub struct ImagePayload {
    mime: String,
    base64: String,
    bytes: usize,
}
impl ImagePayload {
    pub fn new(mime: &str, encoded: &[u8]) -> Result<Self> {
        if !matches!(mime, "image/png" | "image/jpeg" | "image/webp")
            || encoded.is_empty()
            || encoded.len() > 8 * 1024 * 1024
        {
            return Err(Error::InvalidRequest);
        }
        Ok(Self {
            mime: mime.into(),
            base64: STANDARD.encode(encoded),
            bytes: encoded.len(),
        })
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn mime(&self) -> &str {
        &self.mime
    }
    pub(crate) fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.base64)
    }
    pub(crate) fn base64(&self) -> &str {
        &self.base64
    }
    pub fn encoded(&self) -> Result<Vec<u8>> {
        STANDARD
            .decode(&self.base64)
            .map_err(|_| Error::InvalidRequest)
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ToolOutput {
    pub id: String,
    pub name: String,
    pub output: Value,
}
#[derive(Clone)]
pub struct Request {
    pub provider: Provider,
    pub model: String,
    pub instructions: String,
    pub messages: Vec<Message>,
    pub image: Option<ImagePayload>,
    pub extra_images: Vec<ImagePayload>,
    pub base_url: Option<String>,
    pub tools: Vec<Tool>,
    pub previous_response: Option<String>,
    pub outputs: Vec<ToolOutput>,
    pub continuation: Vec<Value>,
    pub max_tokens: u32,
}
impl Request {
    pub fn text(provider: Provider, model: String, prompt: String) -> Self {
        Self {
            provider,
            model,
            instructions: "You are the FocusView image-viewer assistant.".into(),
            messages: vec![Message {
                role: Role::User,
                content: prompt,
            }],
            image: None,
            extra_images: vec![],
            base_url: None,
            tools: vec![],
            previous_response: None,
            outputs: vec![],
            continuation: vec![],
            max_tokens: 1800,
        }
    }
    pub fn all_images(&self) -> Vec<&ImagePayload> {
        self.image.iter().chain(self.extra_images.iter()).collect()
    }
    pub fn validate(&self, streaming: bool) -> Result<()> {
        if !text(&self.model, 256)
            || !text(&self.instructions, 600000)
            || (self.messages.is_empty() && self.outputs.is_empty())
            || self.messages.len() > 100
            || self.messages.iter().any(|m| !text(&m.content, 32000))
            || !(1..=4096).contains(&self.max_tokens)
            || self.extra_images.len() > 9
            || self.tools.len() > 8
            || self.outputs.len() > 8
            || self.continuation.len() > 128
            || serde_json::to_vec(&self.continuation).map_or(true, |b| b.len() > 1_000_000)
        {
            return Err(Error::InvalidRequest);
        }
        let has_images = self.image.is_some() || !self.extra_images.is_empty();
        if has_images
            && (!self.provider.profile().vision
                || !self.messages.last().is_some_and(|m| m.role == Role::User)
                || !self.outputs.is_empty())
        {
            return Err(Error::Unsupported);
        }
        if streaming && (!self.tools.is_empty() || !self.outputs.is_empty()) {
            return Err(Error::Unsupported);
        }
        if self.provider.is_cli() && (!self.tools.is_empty() || !self.outputs.is_empty()) {
            return Err(Error::Unsupported);
        }
        let mut names = std::collections::BTreeSet::new();
        for tool in &self.tools {
            if !name(&tool.name)
                || !names.insert(&tool.name)
                || !text(&tool.description, 2048)
                || !tool.parameters.is_object()
                || serde_json::to_vec(&tool.parameters).map_or(true, |b| b.len() > 64000)
            {
                return Err(Error::InvalidRequest);
            }
        }
        if !self.outputs.is_empty() {
            if self.provider == Provider::OpenAI {
                if !self
                    .previous_response
                    .as_ref()
                    .is_some_and(|s| text(s, 256))
                {
                    return Err(Error::InvalidRequest);
                }
            } else if self.continuation.is_empty() {
                return Err(Error::InvalidRequest);
            }
            if self.outputs.iter().any(|o| {
                !text(&o.id, 256)
                    || !name(&o.name)
                    || serde_json::to_vec(&o.output).map_or(true, |b| b.len() > 64000)
            }) {
                return Err(Error::InvalidRequest);
            }
        }
        Ok(())
    }
}
fn text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.contains('\0')
}
fn name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
pub fn local_base_url(base_url: Option<&str>) -> Result<String> {
    let raw = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http://127.0.0.1:11434/v1");
    let parsed = url::Url::parse(raw).map_err(|_| Error::InvalidRequest)?;
    if parsed.scheme() != "http"
        || !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
        || parsed.port().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(Error::InvalidRequest);
    }
    Ok(raw.trim_end_matches('/').to_owned())
}

pub fn build(request: &Request, streaming: bool) -> Result<WireRequest> {
    request.validate(streaming)?;
    let model = request.model.trim();
    let instructions = request.instructions.trim();
    let attached = request.all_images();
    let attachment_bytes: usize = attached.iter().map(|img| img.bytes()).sum();
    if request.provider.is_cli() {
        let cli_body = json!({
            "provider": request.provider.profile().name,
            "model": model,
            "instructions": instructions,
            "messages": request.messages,
            "images": attached.iter().map(|img| json!({"mime": img.mime, "bytes": img.bytes})).collect::<Vec<_>>(),
        });
        let body = serde_json::to_vec(&cli_body).map_err(|_| Error::InvalidRequest)?;
        let url = match request.provider {
            Provider::CodexCli => "local-cli://codex".into(),
            Provider::AntigravityCli => "local-cli://agy".into(),
            _ => unreachable!(),
        };
        return Ok(WireRequest {
            operation: Operation::Chat,
            provider: request.provider,
            method: "POST",
            url,
            body,
            streaming,
            response_limit: RESPONSE_LIMIT,
            attachment_bytes,
            content_type: "application/json".into(),
            timeout_seconds: 180,
        });
    }
    let mut messages: Vec<Value> = request
        .messages
        .iter()
        .enumerate()
        .map(|(index, m)| {
            let attach = index + 1 == request.messages.len()
                && m.role == Role::User
                && !attached.is_empty();
            match request.provider {
                Provider::OpenAI => {
                    if attach {
                        let mut items = vec![json!({"type":"input_text","text":m.content})];
                        for image in &attached {
                            items.push(json!({"type":"input_image","image_url":image.data_url(),"detail":"auto"}));
                        }
                        json!({"role":m.role.label(),"content":items})
                    } else {
                        json!({"role":m.role.label(),"content":m.content})
                    }
                }
                Provider::Gemini => {
                    let mut parts = Vec::new();
                    if attach {
                        for image in &attached {
                            parts.push(json!({"inline_data":{"mime_type":image.mime,"data":image.base64}}));
                        }
                    }
                    parts.push(json!({"text":m.content}));
                    json!({"role":if m.role==Role::Assistant{"model"}else{"user"},"parts":parts})
                }
                Provider::Claude => {
                    let mut content = Vec::new();
                    if attach {
                        for image in &attached {
                            content.push(json!({"type":"image","source":{"type":"base64","media_type":image.mime,"data":image.base64}}));
                        }
                    }
                    content.push(json!({"type":"text","text":m.content}));
                    json!({"role":m.role.label(),"content":content})
                }
                _ => {
                    if attach {
                        let mut items = vec![json!({"type":"text","text":m.content})];
                        for image in &attached {
                            items.push(json!({"type":"image_url","image_url":{"url":image.data_url()}}));
                        }
                        json!({"role":m.role.label(),"content":items})
                    } else {
                        json!({"role":m.role.label(),"content":m.content})
                    }
                }
            }
        })
        .collect();
    if request.provider != Provider::OpenAI {
        messages.extend(request.continuation.clone());
        messages.extend(tool_results(request));
    }
    let mut body = match request.provider {
        Provider::OpenAI => {
            let input = if request.outputs.is_empty() {
                messages
            } else {
                request.outputs.iter().map(|o|json!({"type":"function_call_output","call_id":o.id,"output":o.output.to_string()})).collect()
            };
            let mut body = json!({"model":model,"instructions":instructions,"max_output_tokens":request.max_tokens,"input":input});
            if let Some(previous) = &request.previous_response {
                body["previous_response_id"] = json!(previous);
            }
            if streaming {
                body["stream"] = json!(true);
            }
            body
        }
        Provider::Gemini => {
            json!({"system_instruction":{"parts":[{"text":instructions}]},"contents":messages,"generationConfig":{"maxOutputTokens":request.max_tokens}})
        }
        Provider::Claude => {
            let mut body = json!({"model":model,"system":instructions,"max_tokens":request.max_tokens,"messages":messages});
            if streaming {
                body["stream"] = json!(true);
            }
            body
        }
        _ => {
            messages.insert(0, json!({"role":"system","content":instructions}));
            let mut body = json!({"model":model,"messages":messages,"stream":streaming});
            body[if request.provider == Provider::MiniMax {
                "max_completion_tokens"
            } else {
                "max_tokens"
            }] = json!(request.max_tokens);
            body
        }
    };
    if !request.tools.is_empty() {
        let tools:Vec<_>=request.tools.iter().map(|t|match request.provider {
            Provider::OpenAI=>json!({"type":"function","name":t.name,"description":t.description,"parameters":t.parameters,"strict":true}),
            Provider::Gemini=>{let mut schema=t.parameters.clone();schema.as_object_mut().expect("validated schema").remove("additionalProperties");json!({"name":t.name,"description":t.description,"parameters":schema})},
            Provider::Claude=>json!({"name":t.name,"description":t.description,"input_schema":t.parameters}),
            _=>json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.parameters}}),
        }).collect();
        match request.provider {
            Provider::Gemini => {
                body["tools"] = json!([{"functionDeclarations":tools}]);
                body["toolConfig"] = json!({"functionCallingConfig":{"mode":"AUTO"}});
            }
            Provider::Claude => {
                body["tools"] = json!(tools);
                body["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
            }
            _ => {
                body["tools"] = json!(tools);
                body["parallel_tool_calls"] = json!(false);
                if request.provider != Provider::OpenAI {
                    body["tool_choice"] = json!("auto");
                }
            }
        }
    }
    let url = match request.provider {
        Provider::OpenAI => "https://api.openai.com/v1/responses".into(),
        Provider::Gemini => format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:{}",
            escape(model),
            if streaming {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            }
        ),
        Provider::Claude => "https://api.anthropic.com/v1/messages".into(),
        Provider::OpenRouter => "https://openrouter.ai/api/v1/chat/completions".into(),
        Provider::MiniMax => "https://api.minimax.io/v1/chat/completions".into(),
        Provider::Ollama => format!(
            "{}/chat/completions",
            local_base_url(request.base_url.as_deref())?
        ),
        Provider::CodexCli | Provider::AntigravityCli => return Err(Error::Unsupported),
    };
    let body = serde_json::to_vec(&body).map_err(|_| Error::InvalidRequest)?;
    if body.len() > 16 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    Ok(WireRequest {
        operation: Operation::Chat,
        provider: request.provider,
        method: "POST",
        url,
        body,
        streaming,
        response_limit: RESPONSE_LIMIT,
        attachment_bytes,
        content_type: "application/json".into(),
        timeout_seconds: 180,
    })
}
pub(crate) fn escape(value: &str) -> String {
    let mut output = String::new();
    use std::fmt::Write;
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            output.push(byte as char);
        } else {
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}
fn tool_results(request: &Request) -> Vec<Value> {
    if request.outputs.is_empty() {
        return vec![];
    }
    match request.provider{
        Provider::Gemini=>vec![json!({"role":"user","parts":request.outputs.iter().map(|o|json!({"functionResponse":{"id":o.id,"name":o.name,"response":if o.output.is_object(){o.output.clone()}else{json!({"output":o.output})}}})).collect::<Vec<_>>()})],
        Provider::Claude=>vec![json!({"role":"user","content":request.outputs.iter().map(|o|json!({"type":"tool_result","tool_use_id":o.id,"content":o.output.to_string()})).collect::<Vec<_>>()})],
        _=>request.outputs.iter().map(|o|json!({"role":"tool","tool_call_id":o.id,"name":o.name,"content":o.output.to_string()})).collect(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub text: String,
    pub response_id: Option<String>,
    pub calls: Vec<ToolCall>,
    pub continuation: Vec<Value>,
}
pub fn parse(request: &Request, bytes: &[u8]) -> Result<Reply> {
    if bytes.len() > RESPONSE_LIMIT {
        return Err(Error::Limit);
    }
    let root: Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .map_err(|_| Error::InvalidResponse)?;
    if root.get("error").is_some() {
        return Err(Error::InvalidResponse);
    }
    let mut texts = Vec::new();
    let mut calls = Vec::new();
    let mut assistant = None;
    let response_id = root[if request.provider == Provider::Gemini {
        "responseId"
    } else {
        "id"
    }]
    .as_str()
    .map(str::to_owned);
    match request.provider {
        Provider::OpenAI => {
            if matches!(
                root["status"].as_str(),
                Some("incomplete" | "failed" | "cancelled")
            ) {
                return Err(Error::InvalidResponse);
            }
            append_text(&mut texts, &root["output_text"]);
            for item in array(&root["output"]) {
                if item["type"] == "function_call" {
                    calls.push(call(
                        &item["call_id"],
                        &item["name"],
                        &item["arguments"],
                        calls.len(),
                        "tool-call",
                    )?);
                }
                for part in array(&item["content"]) {
                    append_text(&mut texts, &part["text"]);
                }
            }
            let mut seen = std::collections::BTreeSet::new();
            texts.retain(|s| seen.insert(s.clone()));
        }
        Provider::Gemini => {
            // Bind continuation and calls to the same first candidate.
            let content = root["candidates"]
                .get(0)
                .and_then(|v| v.get("content"))
                .ok_or(Error::InvalidResponse)?;
            assistant = Some(content.clone());
            for part in array(&content["parts"]) {
                if part["thought"] != true {
                    append_text(&mut texts, &part["text"]);
                }
                if let Some(function) = part.get("functionCall") {
                    calls.push(call(
                        &function["id"],
                        &function["name"],
                        &function["args"],
                        calls.len(),
                        "gemini-call",
                    )?);
                }
            }
        }
        Provider::Claude => {
            let content = root
                .get("content")
                .filter(|v| v.is_array())
                .ok_or(Error::InvalidResponse)?;
            for item in array(content) {
                if item["type"] == "text" {
                    append_text(&mut texts, &item["text"]);
                } else if item["type"] == "tool_use" {
                    calls.push(call(
                        &item["id"],
                        &item["name"],
                        &item["input"],
                        calls.len(),
                        "tool-call",
                    )?);
                }
            }
            assistant = Some(json!({"role":"assistant","content":content}));
        }
        _ => {
            let message = root["choices"]
                .get(0)
                .and_then(|v| v.get("message"))
                .ok_or(Error::InvalidResponse)?;
            append_text(&mut texts, &message["content"]);
            for item in array(&message["tool_calls"]) {
                calls.push(call(
                    &item["id"],
                    &item["function"]["name"],
                    &item["function"]["arguments"],
                    calls.len(),
                    "tool-call",
                )?);
            }
            assistant = Some(message.clone());
        }
    }
    if calls.len() > 8 {
        return Err(Error::Limit);
    }
    let text = texts.join("\r\n").trim().to_owned();
    if text.is_empty() && calls.is_empty() {
        return Err(Error::InvalidResponse);
    }
    let mut continuation = Vec::new();
    if !calls.is_empty() && request.provider != Provider::OpenAI {
        continuation = request.continuation.clone();
        continuation.extend(tool_results(request));
        continuation.push(assistant.ok_or(Error::InvalidResponse)?);
        if serde_json::to_vec(&continuation).map_or(true, |b| b.len() > 1_000_000) {
            return Err(Error::Limit);
        }
    }
    Ok(Reply {
        text,
        response_id,
        calls,
        continuation,
    })
}
pub(crate) fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
pub(crate) fn append_text(texts: &mut Vec<String>, value: &Value) {
    if let Some(s) = value.as_str().filter(|s| !s.trim().is_empty()) {
        texts.push(s.to_owned());
    }
}
fn call(
    id: &Value,
    name_value: &Value,
    args: &Value,
    index: usize,
    prefix: &str,
) -> Result<ToolCall> {
    let id = id
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{prefix}-{}", index + 1));
    let tool = name_value
        .as_str()
        .ok_or(Error::InvalidResponse)?
        .to_owned();
    let arguments = if let Some(s) = args.as_str() {
        serde_json::from_str(s).map_err(|_| Error::InvalidResponse)?
    } else if args.is_null() {
        json!({})
    } else {
        args.clone()
    };
    if !text(&id, 256)
        || !name(&tool)
        || !arguments.is_object()
        || serde_json::to_vec(&arguments).map_or(true, |b| b.len() > 64000)
    {
        return Err(Error::InvalidResponse);
    }
    Ok(ToolCall {
        id,
        name: tool,
        arguments,
    })
}

pub fn send(
    request: &Request,
    streaming: bool,
    grant: Grant,
    credential: &Secret,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
    progress: &mut dyn FnMut(&str),
) -> Result<Reply> {
    let wire = build(request, streaming)?;
    grant.consume(&wire)?;
    check(cancel)?;
    let mut reply = if streaming {
        let mut stream = crate::stream::Stream::new(request.provider);
        let mut redactor = crate::secret::Redactor::new(credential);
        let status = transport.send(&wire, credential, cancel, &mut |chunk| {
            check(cancel)?;
            for delta in stream.feed(chunk)? {
                let safe = redactor.push(&delta);
                if !safe.is_empty() {
                    progress(&safe);
                }
            }
            Ok(())
        })?;
        if !(200..300).contains(&status) {
            return Err(transport.provider_error(status));
        }
        let reply = stream.finish()?;
        let final_delta = redactor.finish();
        if !final_delta.is_empty() {
            progress(&final_delta);
        }
        reply
    } else {
        let mut bytes = Vec::new();
        let status = transport.send(&wire, credential, cancel, &mut |chunk| {
            check(cancel)?;
            if bytes.len().saturating_add(chunk.len()) > RESPONSE_LIMIT {
                return Err(Error::Limit);
            }
            bytes.extend_from_slice(chunk);
            Ok(())
        })?;
        if !(200..300).contains(&status) {
            return Err(transport.provider_error(status));
        }
        check(cancel)?;
        parse(request, &bytes)?
    };
    reply.text = reply.text.replace(credential.expose(), "[REDACTED]");
    let contains = |value: &str| value.contains(credential.expose());
    if reply.response_id.as_deref().is_some_and(contains)
        || reply.calls.iter().any(|c| {
            contains(&c.id)
                || contains(&c.name)
                || value_contains(&c.arguments, credential.expose())
        })
        || reply
            .continuation
            .iter()
            .any(|v| value_contains(v, credential.expose()))
    {
        return Err(Error::InvalidResponse);
    }
    Ok(reply)
}
fn value_contains(value: &Value, key: &str) -> bool {
    match value {
        Value::String(v) => v.contains(key),
        Value::Array(v) => v.iter().any(|v| value_contains(v, key)),
        Value::Object(v) => v
            .iter()
            .any(|(name, v)| name.contains(key) || value_contains(v, key)),
        _ => false,
    }
}
