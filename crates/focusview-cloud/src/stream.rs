//! Incremental bounded UTF-8/SSE decoder. Arbitrary byte boundaries (including
//! split Unicode) are accepted. Tool continuations use complete-message mode.
use crate::{
    chat::{self, Reply},
    *,
};
use serde_json::Value;

pub struct Stream {
    provider: Provider,
    total: usize,
    pending: Vec<u8>,
    event: String,
    data: String,
    text: String,
    response_id: Option<String>,
    terminal: bool,
    first_line: bool,
}
impl Stream {
    pub fn new(provider: Provider) -> Self {
        Self {
            provider,
            total: 0,
            pending: vec![],
            event: String::new(),
            data: String::new(),
            text: String::new(),
            response_id: None,
            terminal: false,
            first_line: true,
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<String>> {
        self.total = self.total.checked_add(bytes.len()).ok_or(Error::Limit)?;
        if self.total > RESPONSE_LIMIT {
            return Err(Error::Limit);
        }
        self.pending.extend_from_slice(bytes);
        let mut deltas = vec![];
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line = self.pending.drain(..=end).collect::<Vec<_>>();
            let line = std::str::from_utf8(&line[..line.len() - 1])
                .map_err(|_| Error::InvalidResponse)?
                .trim_end_matches('\r')
                .to_owned();
            self.line(&line, &mut deltas)?;
        }
        Ok(deltas)
    }
    fn line(&mut self, line: &str, deltas: &mut Vec<String>) -> Result<()> {
        let line = if self.first_line {
            self.first_line = false;
            line.trim_start_matches('\u{feff}')
        } else {
            line
        };
        if line.is_empty() {
            return self.event(deltas);
        }
        if let Some(value) = line.strip_prefix("event:") {
            self.event = value.trim_start_matches(' ').to_owned();
        }
        if let Some(value) = line.strip_prefix("data:") {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
        Ok(())
    }
    fn event(&mut self, deltas: &mut Vec<String>) -> Result<()> {
        let payload = std::mem::take(&mut self.data);
        let event = std::mem::take(&mut self.event);
        if payload.is_empty() {
            return Ok(());
        }
        if payload.trim() == "[DONE]" {
            self.terminal = true;
            return Ok(());
        }
        if self.terminal {
            return Err(Error::InvalidResponse);
        }
        let root: Value = serde_json::from_str(&payload).map_err(|_| Error::InvalidResponse)?;
        if event == "error" || root["type"] == "error" || root.get("error").is_some() {
            return Err(Error::InvalidResponse);
        }
        match self.provider {
            Provider::OpenAI => match root["type"].as_str() {
                Some("response.created") => {
                    self.response_id = root["response"]["id"].as_str().map(str::to_owned)
                }
                Some("response.output_text.delta") => self.append(
                    root["delta"].as_str().ok_or(Error::InvalidResponse)?,
                    deltas,
                )?,
                Some("response.completed") => {
                    let request =
                        chat::Request::text(self.provider, "stream".into(), "stream".into());
                    let reply = chat::parse(
                        &request,
                        &serde_json::to_vec(&root["response"])
                            .map_err(|_| Error::InvalidResponse)?,
                    )?;
                    if !reply.calls.is_empty() {
                        return Err(Error::Unsupported);
                    }
                    self.response_id = reply.response_id;
                    if self.text.is_empty() {
                        self.append(&reply.text, deltas)?;
                    }
                    self.terminal = true;
                }
                Some(
                    "response.failed"
                    | "response.incomplete"
                    | "response.cancelled"
                    | "response.output_item.added",
                ) if root["type"] != "response.output_item.added"
                    || root["item"]["type"] == "function_call" =>
                {
                    return Err(Error::InvalidResponse);
                }
                _ => {}
            },
            Provider::Gemini => {
                if let Some(id) = root["responseId"].as_str() {
                    self.response_id = Some(id.into());
                }
                if let Some(candidate) = root["candidates"].get(0) {
                    for part in chat::array(&candidate["content"]["parts"]) {
                        if part.get("functionCall").is_some() {
                            return Err(Error::Unsupported);
                        }
                        if part["thought"] != true
                            && let Some(text) = part["text"].as_str()
                        {
                            self.append(text, deltas)?;
                        }
                    }
                    if let Some(reason) = candidate["finishReason"].as_str() {
                        if reason != "STOP" {
                            return Err(Error::InvalidResponse);
                        }
                        self.terminal = true;
                    }
                }
            }
            Provider::Claude => match root["type"].as_str() {
                Some("message_start") => {
                    self.response_id = root["message"]["id"].as_str().map(str::to_owned)
                }
                Some("content_block_start") => {
                    if root["content_block"]["type"] == "tool_use" {
                        return Err(Error::Unsupported);
                    }
                    if root["content_block"]["type"] == "text"
                        && let Some(text) = root["content_block"]["text"].as_str()
                    {
                        self.append(text, deltas)?;
                    }
                }
                Some("content_block_delta") => {
                    if root["delta"]["type"] == "text_delta"
                        && let Some(text) = root["delta"]["text"].as_str()
                    {
                        self.append(text, deltas)?;
                    }
                }
                Some("message_stop") => self.terminal = true,
                Some("message_delta") => {
                    if matches!(
                        root["delta"]["stop_reason"].as_str(),
                        Some("max_tokens" | "tool_use")
                    ) {
                        return Err(Error::InvalidResponse);
                    }
                }
                _ => {}
            },
            Provider::OpenRouter | Provider::MiniMax | Provider::Ollama => {
                if self.response_id.is_none() {
                    self.response_id = root["id"].as_str().map(str::to_owned);
                }
                for choice in chat::array(&root["choices"]) {
                    if choice["delta"].get("tool_calls").is_some() {
                        return Err(Error::Unsupported);
                    }
                    if let Some(text) = choice["delta"]["content"].as_str() {
                        let text =
                            if self.provider == Provider::MiniMax && text.starts_with(&self.text) {
                                &text[self.text.len()..]
                            } else {
                                text
                            };
                        self.append(text, deltas)?;
                    }
                    if let Some(reason) = choice["finish_reason"].as_str()
                        && reason != "stop"
                    {
                        return Err(Error::InvalidResponse);
                    }
                }
            }
            Provider::CodexCli | Provider::AntigravityCli => return Err(Error::Unsupported),
        }
        Ok(())
    }
    fn append(&mut self, text: &str, deltas: &mut Vec<String>) -> Result<()> {
        if self.text.len().saturating_add(text.len()) > RESPONSE_LIMIT {
            return Err(Error::Limit);
        }
        if !text.is_empty() {
            self.text.push_str(text);
            deltas.push(text.into());
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<Reply> {
        let mut deltas = vec![];
        if !self.pending.is_empty() {
            let line = std::str::from_utf8(&self.pending)
                .map_err(|_| Error::InvalidResponse)?
                .trim_end_matches('\r')
                .to_owned();
            self.pending.clear();
            self.line(&line, &mut deltas)?;
        }
        self.event(&mut deltas)?;
        if !self.terminal || self.text.trim().is_empty() {
            return Err(Error::InvalidResponse);
        }
        Ok(Reply {
            text: self.text.trim().into(),
            response_id: self.response_id,
            calls: vec![],
            continuation: vec![],
        })
    }
}
