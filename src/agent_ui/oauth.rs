//! Official zero-backend OpenRouter OAuth PKCE browser sign-in flow.
//! Uses an ephemeral loopback TCP listener (`127.0.0.1:0`), OS CSPRNG PKCE
//! verifier + CSRF state, SHA-256 S256 challenge, and WinHTTP exchange to `openrouter.ai`.
use focusview_cloud::{Cancellation, Error, Result, Secret};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

#[cfg(windows)]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(
        algorithm: *mut std::ffi::c_void,
        buffer: *mut u8,
        bytes: u32,
        flags: u32,
    ) -> i32;
}

struct ZeroizingString(String);
impl Drop for ZeroizingString {
    fn drop(&mut self) {
        // SAFETY: Overwriting UTF-8 bytes with 0x00 preserves valid UTF-8 and wipes key material.
        unsafe {
            for b in self.0.as_bytes_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

struct ZeroizingBytes(Vec<u8>);
impl Drop for ZeroizingBytes {
    fn drop(&mut self) {
        for b in &mut self.0 {
            // SAFETY: Volatile zeroization prevents dead-store elimination of OAuth response key material.
            unsafe {
                std::ptr::write_volatile(b, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

fn fill_os_random(out: &mut [u8]) -> Result<()> {
    #[cfg(windows)]
    {
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        // SAFETY: `out` is a valid mutable byte slice of length `out.len()`.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                out.as_mut_ptr(),
                out.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status >= 0 {
            Ok(())
        } else {
            Err(Error::Transport)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = out;
        Err(Error::Unsupported)
    }
}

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

pub(super) fn generate_verifier() -> Result<String> {
    let mut raw = [0u8; 48];
    fill_os_random(&mut raw)?;
    let encoded = base64url_nopad(&raw);
    for b in &mut raw {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    Ok(encoded)
}

fn generate_csrf_state() -> Result<String> {
    let mut raw = [0u8; 16];
    fill_os_random(&mut raw)?;
    Ok(base64url_nopad(&raw))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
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

pub(super) fn extract_code_from_request(
    request: &str,
    expected_state: Option<&str>,
) -> Option<String> {
    let first_line = request.lines().next()?;
    let mut parts = first_line.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    let (path, query) = target.split_once('?')?;
    if path != "/callback" {
        return None;
    }
    let mut code = None;
    let mut state = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && !v.is_empty()
            && v.len() <= 512
        {
            if k == "code" {
                code = Some(percent_decode(v));
            } else if k == "state" {
                state = Some(percent_decode(v));
            }
        }
    }
    if let Some(expected) = expected_state {
        let received = state?;
        if !constant_time_eq(received.as_bytes(), expected.as_bytes()) {
            return None;
        }
    }
    code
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
    if !url.starts_with("https://") || url.len() > 2048 || url.chars().any(char::is_control) {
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
    let verifier = ZeroizingString(generate_verifier()?);
    let state = generate_csrf_state()?;
    let challenge = s256_challenge(&verifier.0);
    let callback = format!(
        "http://127.0.0.1:{port}/callback?state={}",
        percent_encode(&state)
    );
    let auth_url = format!(
        "https://openrouter.ai/auth?callback_url={}&code_challenge={}&code_challenge_method=S256",
        percent_encode(&callback),
        percent_encode(&challenge)
    );
    if !open_browser_url(&auth_url) {
        return Err(Error::Transport);
    }

    let deadline = Instant::now() + Duration::from_secs(180);
    let (code, mut callback_stream) = loop {
        focusview_cloud::check(cancel)?;
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if let Some(code) = extract_code_from_request(&req, Some(&state)) {
                    break (ZeroizingString(code), stream);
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
        let exchange_result = (|| -> Result<Secret> {
            let body = ZeroizingBytes(focusview_cloud_windows::exchange_openrouter_pkce(
                &code.0,
                &verifier.0,
                cancel,
            )?);
            let root: serde_json::Value =
                serde_json::from_slice(&body.0).map_err(|_| Error::InvalidResponse)?;
            let key = root["key"].as_str().ok_or(Error::InvalidResponse)?;
            Secret::new(key)
        })();
        match &exchange_result {
            Ok(_) => {
                let html = "<!doctype html><html><body style=\"background:#070707;color:#F5F5DC;font-family:Segoe UI,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;margin:0\"><div style=\"border:1px solid #2A2A2A;background:#121212;padding:28px 36px;border-radius:8px;text-align:center\"><h2 style=\"margin:0 0 8px;color:#F5551A\">FocusView Connected</h2><p style=\"margin:0;color:#9B9787\">OpenRouter authorization succeeded. You can close this tab and return to FocusView.</p></div></body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = callback_stream.write_all(resp.as_bytes());
                let _ = callback_stream.flush();
            }
            Err(_) => {
                let html = "<!doctype html><html><body style=\"background:#070707;color:#F5F5DC;font-family:Segoe UI,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;margin:0\"><div style=\"border:1px solid #2A2A2A;background:#121212;padding:28px 36px;border-radius:8px;text-align:center\"><h2 style=\"margin:0 0 8px;color:#F5551A\">Authorization Failed</h2><p style=\"margin:0;color:#9B9787\">FocusView could not complete the OpenRouter key exchange. Please retry from FocusView Settings.</p></div></body></html>";
                let resp = format!(
                    "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = callback_stream.write_all(resp.as_bytes());
                let _ = callback_stream.flush();
            }
        }
        exchange_result
    }
    #[cfg(not(windows))]
    {
        let _ = (code, verifier, callback_stream);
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
    fn extracts_code_from_callback_http_request_and_enforces_csrf_state() {
        let req =
            "GET /callback?code=abc123_XYZ%2D9&state=token_42 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(
            extract_code_from_request(req, Some("token_42")).as_deref(),
            Some("abc123_XYZ-9")
        );
        assert!(extract_code_from_request(req, Some("wrong_state")).is_none());
        let bad_path = "GET /other?code=abc123&state=token_42 HTTP/1.1\r\n\r\n";
        assert!(extract_code_from_request(bad_path, Some("token_42")).is_none());
    }
}
