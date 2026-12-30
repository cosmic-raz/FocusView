//! Official zero-backend OpenRouter OAuth PKCE browser sign-in flow.
//! Uses an ephemeral loopback TCP listener (`127.0.0.1:0`), SHA-256 S256 PKCE
//! challenge (existing `sha2` crate), and WinHTTP exchange to `openrouter.ai`.
use focusview_cloud::{Cancellation, Error, Result, Secret};
use sha2::{Digest, Sha256};
use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const BASE64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_nopad(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64URL_ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(BASE64URL_ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64URL_ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(BASE64URL_ALPHABET[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

pub(super) fn generate_verifier() -> String {
    let mut hasher = Sha256::new();
    for round in 0..8u32 {
        let mut h = RandomState::new().build_hasher();
        h.write_u32(round);
        hasher.update(h.finish().to_le_bytes());
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let first = hasher.finalize();
    let mut second = Sha256::new();
    second.update(first);
    second.update(b"focusview-openrouter-pkce");
    let mut raw = [0u8; 48];
    raw[..32].copy_from_slice(&first);
    raw[32..].copy_from_slice(&second.finalize()[..16]);
    base64url_nopad(&raw)
}

pub(super) fn s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64url_nopad(&digest)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub(super) fn extract_code_from_request(request: &str) -> Option<String> {
    let first_line = request.lines().next()?;
    let target = first_line.split_whitespace().nth(1)?;
    let (_, query) = target.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "code"
            && !v.is_empty()
            && v.len() <= 512
        {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn open_browser_url(url: &str) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    #[cfg(windows)]
    {
        use windows::{Win32::UI::Shell::ShellExecuteW, core::PCWSTR};
        let wide_url: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
        let wide_open: Vec<u16> = "open\0".encode_utf16().collect();
        // SAFETY: Valid NUL-terminated UTF-16 strings for ShellExecuteW "open" on an HTTPS URL.
        let res = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(wide_open.as_ptr()),
                PCWSTR(wide_url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            )
        };
        (res.0 as isize) > 32
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        false
    }
}

/// Runs the official OpenRouter PKCE OAuth flow and returns the freshly issued user API key.
pub fn connect_openrouter(cancel: &Cancellation) -> Result<Secret> {
    focusview_cloud::check(cancel)?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| Error::Transport)?;
    listener
        .set_nonblocking(true)
        .map_err(|_| Error::Transport)?;
    let port = listener.local_addr().map_err(|_| Error::Transport)?.port();
    let verifier = generate_verifier();
    let challenge = s256_challenge(&verifier);
    let callback = format!("http://127.0.0.1:{port}/callback");
    let auth_url = format!(
        "https://openrouter.ai/auth?callback_url={}&code_challenge={}&code_challenge_method=S256",
        percent_encode(&callback),
        percent_encode(&challenge)
    );
    if !open_browser_url(&auth_url) {
        return Err(Error::Transport);
    }

    let deadline = Instant::now() + Duration::from_secs(180);
    let code = loop {
        focusview_cloud::check(cancel)?;
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if let Some(code) = extract_code_from_request(&req) {
                    let html = "<!doctype html><html><body style=\"background:#070707;color:#F5F5DC;font-family:Segoe UI,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;margin:0\"><div style=\"border:1px solid #2A2A2A;background:#121212;padding:28px 36px;border-radius:8px;text-align:center\"><h2 style=\"margin:0 0 8px;color:#F5551A\">FocusView Connected</h2><p style=\"margin:0;color:#9B9787\">OpenRouter authorization succeeded. You can close this tab and return to FocusView.</p></div></body></html>";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                        html.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                    break code;
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Err(Error::Transport),
        }
    };

    #[cfg(windows)]
    {
        let body = focusview_cloud_windows::exchange_openrouter_pkce(&code, &verifier, cancel)?;
        let root: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| Error::InvalidResponse)?;
        let key = root["key"].as_str().ok_or(Error::InvalidResponse)?;
        Secret::new(key)
    }
    #[cfg(not(windows))]
    {
        let _ = (code, verifier);
        Err(Error::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_s256_matches_rfc7636_test_vector() {
        // RFC 7636 Appendix B test vector
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            s256_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn extracts_code_from_callback_http_request() {
        let req = "GET /callback?code=abc123_XYZ%2D9&state=1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(
            extract_code_from_request(req).as_deref(),
            Some("abc123_XYZ-9")
        );
    }
}
