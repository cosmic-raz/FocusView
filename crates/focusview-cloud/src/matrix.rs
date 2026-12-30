//! One serial, separately approved 4K generation. Never reads .mavis auth or
//! uploads a local reference. The host supplies its independent Matrix token.
use crate::*;
use serde_json::{Value, json};
pub const TOOL_NAME: &str = "matrix_generate_image";
pub const ASPECTS: [&str; 9] = [
    "1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3", "4:5", "21:9",
];
#[derive(Clone)]
pub struct Request {
    pub prompt: String,
    pub aspect: String,
    pub id: [u8; 16],
}
impl Request {
    pub fn from_tool(call: &chat::ToolCall, id: [u8; 16]) -> Result<Self> {
        if call.name != TOOL_NAME {
            return Err(Error::Unsupported);
        }
        let args = call.arguments.as_object().ok_or(Error::InvalidRequest)?;
        if args.len() != 2 {
            return Err(Error::InvalidRequest);
        }
        let request = Self {
            prompt: args
                .get("prompt")
                .and_then(Value::as_str)
                .ok_or(Error::InvalidRequest)?
                .trim()
                .into(),
            aspect: args
                .get("aspect_ratio")
                .and_then(Value::as_str)
                .ok_or(Error::InvalidRequest)?
                .trim()
                .into(),
            id,
        };
        request.validate()?;
        Ok(request)
    }
    fn validate(&self) -> Result<()> {
        if !(3..=16000).contains(&self.prompt.trim().chars().count())
            || self.prompt.contains('\0')
            || !ASPECTS.contains(&self.aspect.as_str())
        {
            Err(Error::InvalidRequest)
        } else {
            Ok(())
        }
    }
}
pub fn tool() -> chat::Tool {
    chat::Tool{name:TOOL_NAME.into(),description:"Generate exactly one original image with MiniMax Matrix at 4K. This is a paid tool. Call it once at a time; the preview is not saved.".into(),parameters:json!({"type":"object","properties":{"prompt":{"type":"string","description":"The complete original image-generation prompt."},"aspect_ratio":{"type":"string","enum":ASPECTS}},"required":["prompt","aspect_ratio"],"additionalProperties":false})}
}
pub fn build(request: &Request) -> Result<WireRequest> {
    request.validate()?;
    let id = request
        .id
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let body=json!({"requests":[{"prompt":request.prompt.trim(),"output_file":format!("focusview-matrix-{id}.png"),"aspect_ratio":request.aspect,"resolution":"4K"}]}).to_string().into_bytes();
    Ok(WireRequest {
        operation: Operation::MatrixGenerate,
        provider: Provider::MiniMax,
        method: "POST",
        url: "https://agent.minimax.io/mavis/api/v1/mcp/image_synthesize".into(),
        body,
        streaming: false,
        response_limit: 2 * 1024 * 1024,
        attachment_bytes: 0,
        content_type: "application/json".into(),
        timeout_seconds: 300,
    })
}
/// A provider-produced download needs a separate exact-destination approval.
/// It never carries the Matrix/provider authorization header to a CDN.
pub struct Download {
    url: String,
}
impl Download {
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn wire(&self) -> WireRequest {
        WireRequest {
            operation: Operation::GeneratedDownload,
            provider: Provider::MiniMax,
            method: "GET",
            url: self.url.clone(),
            body: vec![],
            streaming: false,
            response_limit: 64 * 1024 * 1024,
            attachment_bytes: 0,
            content_type: "application/octet-stream".into(),
            timeout_seconds: 300,
        }
    }
}
pub fn parse(bytes: &[u8]) -> Result<Download> {
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse)?;
    let items = root
        .get("success_items")
        .or_else(|| root["data"].get("success_items"))
        .ok_or(Error::InvalidResponse)?;
    for item in chat::array(items) {
        if let Some(url) = item["output_url"].as_str()
            && safe_download(url).is_ok()
        {
            return Ok(Download { url: url.into() });
        }
    }
    Err(Error::InvalidResponse)
}
pub fn safe_download(value: &str) -> Result<url::Url> {
    if value.len() > 16384 || value.chars().any(char::is_control) {
        return Err(Error::InvalidRequest);
    }
    let url = url::Url::parse(value).map_err(|_| Error::InvalidRequest)?;
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::InvalidRequest);
    }
    let Some(url::Host::Domain(domain)) = url.host() else {
        return Err(Error::InvalidRequest);
    };
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host.parse::<std::net::IpAddr>().is_ok()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(Error::InvalidRequest);
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return Err(Error::InvalidRequest);
    }
    // Reject numeric/hex/octal IP tricks (valid DNS TLDs are never all-digits or hex literals).
    let tld = *labels.last().unwrap();
    if tld.bytes().all(|b| b.is_ascii_digit())
        || tld.starts_with("0x")
        || labels
            .iter()
            .all(|l| l.bytes().all(|b| b.is_ascii_hexdigit() || b == b'x'))
    {
        return Err(Error::InvalidRequest);
    }
    Ok(url)
}
pub fn send(
    request: &Request,
    grant: Grant,
    token: &Secret,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
) -> Result<Download> {
    let wire = build(request)?;
    let body = receive(&wire, grant, token, transport, cancel)?;
    let output = parse(&body)?;
    let mut decoded = output.url.as_bytes().to_vec();
    for pass in 0..=16 {
        if token.appears_in(&decoded) {
            return Err(Error::InvalidResponse);
        }
        if pass == 16 {
            return Err(Error::InvalidResponse);
        }
        let mut next = Vec::with_capacity(decoded.len());
        let mut i = 0;
        while i < decoded.len() {
            if decoded[i] == b'%'
                && i + 2 < decoded.len()
                && let (Some(a), Some(b)) = (
                    (decoded[i + 1] as char).to_digit(16),
                    (decoded[i + 2] as char).to_digit(16),
                )
            {
                next.push((a * 16 + b) as u8);
                i += 3;
            } else {
                next.push(decoded[i]);
                i += 1;
            }
        }
        if next == decoded {
            return Ok(output);
        }
        decoded = next;
    }
    Err(Error::InvalidResponse)
}
pub fn download(
    output: &Download,
    grant: Grant,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
) -> Result<Vec<u8>> {
    let wire = output.wire();
    // The transport is contractually credential-free for GeneratedDownload. A
    // nonsecret placeholder keeps its single interface simple and is not sent.
    let bytes = receive(
        &wire,
        grant,
        &Secret::new("unused-no-authorization")?,
        transport,
        cancel,
    )?;
    if bytes.is_empty() {
        return Err(Error::InvalidResponse);
    }
    Ok(bytes)
}
fn receive(
    wire: &WireRequest,
    grant: Grant,
    secret: &Secret,
    transport: &mut dyn Transport,
    cancel: &Cancellation,
) -> Result<Vec<u8>> {
    grant.consume(wire)?;
    check(cancel)?;
    let mut bytes = vec![];
    let status = transport.send(wire, secret, cancel, &mut |chunk| {
        check(cancel)?;
        if bytes.len().saturating_add(chunk.len()) > wire.response_limit {
            return Err(Error::Limit);
        }
        bytes.extend_from_slice(chunk);
        Ok(())
    })?;
    if !(200..300).contains(&status) {
        return Err(transport.provider_error(status));
    }
    check(cancel)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_download_enforces_https_port_443_and_rejects_ssrf_hosts() {
        assert!(safe_download("https://cdn.example.com/images/out.png").is_ok());
        assert!(safe_download("https://cdn.example.com:443/images/out.png").is_ok());

        for rejected in [
            "http://cdn.example.com/out.png",
            "https://cdn.example.com:8443/out.png",
            "https://user:pass@cdn.example.com/out.png",
            "https://cdn.example.com/out.png#frag",
            "https://127.0.0.1/out.png",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/out.png",
            "https://[::1]/out.png",
            "https://[fe80::1]/out.png",
            "https://localhost/out.png",
            "https://localhost./out.png",
            "https://sub.localhost/out.png",
            "https://nas.local/out.png",
            "https://nas.local./out.png",
            "https://metadata.google.internal/out.png",
            "https://intranet/out.png",
            "https://2130706433/out.png",
            "https://0x7f000001/out.png",
            "https://0177.0.0.1/out.png",
            "https://0x7f.0x0.0x0.0x1/out.png",
            "https://127.1/out.png",
        ] {
            assert!(
                safe_download(rejected).is_err(),
                "SSRF target must be rejected: {rejected}"
            );
        }
    }
}
