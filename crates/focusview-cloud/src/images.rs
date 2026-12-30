use crate::{chat::ImagePayload, *};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
pub const IMAGE_LIMIT: usize = 32 * 1024 * 1024;
pub const IMAGE_RESPONSE_LIMIT: usize = 48 * 1024 * 1024;
#[derive(Clone)]
pub struct Request {
    pub provider: Provider,
    pub model: String,
    pub prompt: String,
    pub source: Option<ImagePayload>,
}
pub struct Output {
    pub mime: &'static str,
    bytes: Vec<u8>,
}
impl Output {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        crate::secret::clear(&mut self.bytes);
    }
}

pub fn build(request: &Request) -> Result<WireRequest> {
    let profile = request.provider.profile();
    if (request.source.is_none() && !profile.generation)
        || (request.source.is_some() && !profile.editing)
    {
        return Err(Error::Unsupported);
    }
    if request.model.trim().is_empty()
        || request.model.len() > 256
        || request.model.chars().any(char::is_control)
        || request.prompt.trim().is_empty()
        || request.prompt.chars().count() > 32000
        || request.prompt.contains('\0')
    {
        return Err(Error::InvalidRequest);
    }
    let model = request.model.trim();
    let prompt = request.prompt.trim();
    let mut content_type = "application/json".to_owned();
    let (url,body)=match request.provider{
        Provider::OpenAI=>if let Some(source)=&request.source{
            let mut digest=Sha256::new();for part in [model,prompt,source.base64()]{digest.update((part.len()as u64).to_le_bytes());digest.update(part.as_bytes());}
            let boundary=format!("----FocusViewRust{:x}",digest.finalize());content_type=format!("multipart/form-data; boundary={boundary}");
            let mut body=Vec::new();
            for (name,value)in[("model",model),("prompt",prompt),("n","1"),("quality","medium"),("output_format","png"),("size","auto")]{
                body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
            }
            body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"image[]\"; filename=\"focusview-source.jpg\"\r\nContent-Type: {}\r\n\r\n",source.mime()).as_bytes());
            body.extend_from_slice(&source.encoded()?);body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            ("https://api.openai.com/v1/images/edits",body)
        }else{("https://api.openai.com/v1/images/generations",json!({"model":model,"prompt":prompt,"n":1,"quality":"medium","output_format":"png","size":"auto"}).to_string().into_bytes())},
        Provider::Gemini=>{
            let mut input=vec![json!({"type":"text","text":prompt})];if let Some(source)=&request.source{input.push(json!({"type":"image","mime_type":source.mime(),"data":source.base64()}));}
            ("https://generativelanguage.googleapis.com/v1beta/interactions",json!({"model":model,"input":input,"response_format":{"type":"image","mime_type":"image/png"}}).to_string().into_bytes())
        },
        Provider::OpenRouter=>{
            let mut body=json!({"model":model,"prompt":prompt,"n":1,"quality":"medium","output_format":"png"});
            if let Some(source)=&request.source{body["input_references"]=json!([{"type":"image_url","image_url":{"url":source.data_url()}}]);}
            ("https://openrouter.ai/api/v1/images",body.to_string().into_bytes())
        },
        Provider::MiniMax=>("https://api.minimax.io/v1/image_generation",json!({"model":model,"prompt":prompt,"response_format":"base64","n":1,"aspect_ratio":"1:1"}).to_string().into_bytes()),
        Provider::Claude | Provider::CodexCli | Provider::AntigravityCli | Provider::Ollama => {
            return Err(Error::Unsupported);
        }
    };
    if body.len() > 16 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    Ok(WireRequest {
        operation: Operation::Images,
        provider: request.provider,
        method: "POST",
        url: url.into(),
        body,
        streaming: false,
        response_limit: IMAGE_RESPONSE_LIMIT,
        attachment_bytes: request.source.as_ref().map_or(0, ImagePayload::bytes),
        content_type,
        timeout_seconds: 300,
    })
}
pub fn parse(provider: Provider, bytes: &[u8]) -> Result<Output> {
    if bytes.len() > IMAGE_RESPONSE_LIMIT {
        return Err(Error::Limit);
    }
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse)?;
    if root.get("error").is_some() {
        return Err(Error::InvalidResponse);
    }
    let (encoded, mime) = match provider {
        Provider::OpenAI | Provider::OpenRouter => {
            let value = crate::chat::array(&root["data"])
                .iter()
                .find(|v| v["b64_json"].is_string())
                .ok_or(Error::InvalidResponse)?;
            (
                value["b64_json"].as_str().ok_or(Error::InvalidResponse)?,
                value["media_type"].as_str().unwrap_or("image/png"),
            )
        }
        Provider::Gemini => gemini(&root).ok_or(Error::InvalidResponse)?,
        Provider::MiniMax => {
            if root["base_resp"]["status_code"]
                .as_i64()
                .is_some_and(|v| v != 0)
            {
                return Err(Error::InvalidResponse);
            }
            let data = &root["data"]["image_base64"];
            (
                data.as_str()
                    .or_else(|| crate::chat::array(data).iter().find_map(Value::as_str))
                    .ok_or(Error::InvalidResponse)?,
                "image/png",
            )
        }
        Provider::Claude | Provider::CodexCli | Provider::AntigravityCli | Provider::Ollama => {
            return Err(Error::Unsupported);
        }
    };
    if encoded.len() > IMAGE_LIMIT.div_ceil(3) * 4 + 4 {
        return Err(Error::Limit);
    }
    let mime = match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/webp" => "image/webp",
        _ => return Err(Error::InvalidResponse),
    };
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| Error::InvalidResponse)?;
    if bytes.is_empty() || bytes.len() > IMAGE_LIMIT {
        return Err(Error::Limit);
    }
    Ok(Output { mime, bytes })
}
fn image_object(value: &Value) -> Option<(&str, &str)> {
    Some((
        value["data"].as_str()?,
        value["mime_type"].as_str().unwrap_or("image/png"),
    ))
}
fn find_image(value: &Value, depth: usize) -> Option<(&str, &str)> {
    if depth > 16 {
        return None;
    }
    if value["type"] == "image"
        && let Some(image) = image_object(value)
    {
        return Some(image);
    }
    if let Some(object) = value.as_object() {
        return object.values().find_map(|v| find_image(v, depth + 1));
    }
    crate::chat::array(value)
        .iter()
        .find_map(|v| find_image(v, depth + 1))
}
fn gemini(root: &Value) -> Option<(&str, &str)> {
    if let Some(v) = root.get("output_image")
        && let Some(image) = image_object(v)
    {
        return Some(image);
    }
    for step in crate::chat::array(&root["steps"]) {
        if step["type"] == "model_output"
            && let Some(image) = find_image(step, 0)
        {
            return Some(image);
        }
    }
    ["output", "outputs"]
        .iter()
        .find_map(|key| root.get(key).and_then(|v| find_image(v, 0)))
}
pub fn send(
    request: &Request,
    grant: Grant,
    credential: &Secret,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
) -> Result<Output> {
    let wire = build(request)?;
    grant.consume(&wire)?;
    check(cancel)?;
    let mut body = Vec::new();
    let status = transport.send(&wire, credential, cancel, &mut |chunk| {
        check(cancel)?;
        if body.len().saturating_add(chunk.len()) > IMAGE_RESPONSE_LIMIT {
            return Err(Error::Limit);
        }
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    if !(200..300).contains(&status) {
        return Err(transport.provider_error(status));
    }
    check(cancel)?;
    let output = parse(request.provider, &body)?;
    if credential.appears_in(output.bytes()) {
        return Err(Error::InvalidResponse);
    }
    Ok(output)
}
