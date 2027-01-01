use crate::*;
use serde_json::Value;
pub fn build(provider: Provider) -> WireRequest {
    build_with_base(provider, None)
}
pub fn build_with_base(provider: Provider, base_url: Option<&str>) -> WireRequest {
    let url = match provider {
        Provider::OpenAI => "https://api.openai.com/v1/models".to_owned(),
        Provider::Gemini => {
            "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000".to_owned()
        }
        Provider::Claude => "https://api.anthropic.com/v1/models?limit=1000".to_owned(),
        Provider::OpenRouter => "https://openrouter.ai/api/v1/models".to_owned(),
        Provider::MiniMax => "https://api.minimax.io/v1/models".to_owned(),
        Provider::Ollama => {
            let base = crate::chat::local_base_url(base_url)
                .unwrap_or_else(|_| "http://127.0.0.1:11434/v1".to_owned());
            format!("{base}/models")
        }
        Provider::CodexCli => "local-cli://codex/models".to_owned(),
        Provider::AntigravityCli => "local-cli://agy/models".to_owned(),
    };
    WireRequest {
        operation: Operation::Models,
        provider,
        method: "GET",
        url,
        body: vec![],
        streaming: false,
        response_limit: 2 * 1024 * 1024,
        attachment_bytes: 0,
        content_type: "application/json".into(),
        timeout_seconds: if provider == Provider::Ollama { 4 } else { 15 },
    }
}
pub fn parse(provider: Provider, bytes: &[u8]) -> Result<Vec<String>> {
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse)?;
    let mut output = std::collections::BTreeMap::new();
    for item in crate::chat::array(
        &root[if provider == Provider::Gemini {
            "models"
        } else {
            "data"
        }],
    ) {
        let id = if provider == Provider::Gemini {
            item["baseModelId"]
                .as_str()
                .or_else(|| item["name"].as_str())
                .map(|s| {
                    if s.get(..7)
                        .is_some_and(|v| v.eq_ignore_ascii_case("models/"))
                    {
                        &s[7..]
                    } else {
                        s
                    }
                })
        } else {
            item["id"].as_str()
        };
        let Some(id) = id.filter(|id| {
            !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
        }) else {
            continue;
        };
        let lower = id.to_ascii_lowercase();
        let supported = match provider {
            Provider::OpenAI => {
                ["gpt-", "o1", "o3", "o4"]
                    .iter()
                    .any(|p| lower.starts_with(p))
                    && !["audio", "image", "realtime", "search", "transcribe", "tts"]
                        .iter()
                        .any(|p| lower.contains(p))
            }
            Provider::Gemini => crate::chat::array(&item["supportedGenerationMethods"])
                .iter()
                .filter_map(Value::as_str)
                .any(|s| s.eq_ignore_ascii_case("generateContent")),
            Provider::Claude => lower.starts_with("claude-"),
            Provider::OpenRouter => item["architecture"]["output_modalities"]
                .as_array()
                .is_none_or(|v| {
                    v.iter()
                        .filter_map(Value::as_str)
                        .any(|s| s.eq_ignore_ascii_case("text"))
                }),
            Provider::MiniMax => {
                lower.starts_with("minimax-m") || lower.starts_with("m2") || lower.contains("text")
            }
            Provider::Ollama => true,
            Provider::CodexCli | Provider::AntigravityCli => false,
        };
        if supported {
            output.entry(lower).or_insert_with(|| id.to_owned());
        }
        if output.len() > 4096 {
            return Err(Error::Limit);
        }
    }
    Ok(output.into_values().collect())
}
pub fn send(
    provider: Provider,
    grant: Grant,
    credential: &Secret,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
) -> Result<Vec<String>> {
    send_with_base(provider, None, grant, credential, transport, cancel)
}
pub fn send_with_base(
    provider: Provider,
    base_url: Option<&str>,
    grant: Grant,
    credential: &Secret,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
) -> Result<Vec<String>> {
    let wire = build_with_base(provider, base_url);
    grant.consume(&wire)?;
    check(cancel)?;
    let mut body = Vec::new();
    let status = transport.send(&wire, credential, cancel, &mut |chunk| {
        check(cancel)?;
        if body.len().saturating_add(chunk.len()) > wire.response_limit {
            return Err(Error::Limit);
        }
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    if !(200..300).contains(&status) {
        return Err(transport.provider_error(status));
    }
    check(cancel)?;
    let models = parse(provider, &body)?;
    if provider.requires_api_key() && models.iter().any(|v| v.contains(credential.expose())) {
        return Err(Error::InvalidResponse);
    }
    Ok(models)
}
