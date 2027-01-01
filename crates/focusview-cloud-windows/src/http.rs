//! Synchronous, worker-owned WinHTTP handles. No request retries, redirects,
//! cookies, default credentials or global settings changes. Normal TLS checks.
use focusview_cloud::{
    Cancellation, Error, Operation, Provider, Result, Secret, Transport, WireRequest, check,
    sanitize_error_snippet,
};
use std::{
    ffi::c_void,
    ptr,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;

const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3_COMPAT: u32 = 0x0000_2000;
const ERROR_SNIPPET_READ_LIMIT: usize = 4096;
const ERROR_SNIPPET_CHAR_LIMIT: usize = 240;

#[derive(Default)]
pub struct Http {
    #[cfg(test)]
    route: Option<url::Url>,
    last_error: Option<String>,
}

struct Handle(*mut c_void);
impl Handle {
    fn new(value: *mut c_void) -> Result<Self> {
        if value.is_null() {
            Err(Error::Transport)
        } else {
            Ok(Self(value))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

struct RequestState {
    ptr: *mut c_void,
    closed: bool,
}
// SAFETY: WinHTTP `HINTERNET` values are internal table handles with generation counters,
// and `WinHttpCloseHandle` is explicitly documented as thread-safe for aborting an in-flight
// synchronous WinHTTP call. The `Mutex` guarantees `WinHttpCloseHandle` runs at most once.
unsafe impl Send for RequestState {}

struct SharedRequest(Mutex<RequestState>);
impl SharedRequest {
    fn new(value: *mut c_void) -> Result<Arc<Self>> {
        if value.is_null() {
            Err(Error::Transport)
        } else {
            Ok(Arc::new(Self(Mutex::new(RequestState {
                ptr: value,
                closed: false,
            }))))
        }
    }

    fn close(&self) {
        let ptr = {
            let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            state.closed = true;
            std::mem::replace(&mut state.ptr, ptr::null_mut())
        };
        if !ptr.is_null() {
            // SAFETY: `ptr` was taken uniquely under the mutex.
            unsafe {
                WinHttpCloseHandle(ptr);
            }
        }
    }

    fn call<T>(
        &self,
        cancel: &Cancellation,
        deadline: Instant,
        f: impl FnOnce(*mut c_void) -> T,
    ) -> Result<T> {
        checkpoint(cancel, deadline)?;
        let raw = {
            let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if state.closed || state.ptr.is_null() {
                checkpoint(cancel, deadline)?;
                return Err(Error::Cancelled);
            }
            state.ptr
        };
        Ok(f(raw))
    }
}
impl Drop for SharedRequest {
    fn drop(&mut self) {
        self.close();
    }
}

struct CancelWatcher {
    stop: Arc<(Mutex<bool>, Condvar)>,
    join: Option<JoinHandle<()>>,
}
impl CancelWatcher {
    fn spawn(request: Arc<SharedRequest>, cancel: Cancellation, deadline: Instant) -> Result<Self> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = stop.clone();
        let join = thread::Builder::new()
            .name("focusview-http-cancel".into())
            .spawn(move || {
                let (lock, cvar) = &*signal;
                let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !*stopped {
                    if cancel.is_cancelled() || Instant::now() >= deadline {
                        drop(stopped);
                        request.close();
                        return;
                    }
                    let remaining = deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(25));
                    let (guard, _) = cvar
                        .wait_timeout(stopped, remaining)
                        .unwrap_or_else(|e| e.into_inner());
                    stopped = guard;
                }
            })
            .map_err(|_| Error::Transport)?;
        Ok(Self {
            stop,
            join: Some(join),
        })
    }
}
impl Drop for CancelWatcher {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.stop;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cvar.notify_all();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn ok(value: i32) -> Result<()> {
    if value == 0 {
        Err(Error::Transport)
    } else {
        Ok(())
    }
}
fn option_raw(handle: *mut c_void, name: u32, value: u32) -> Result<()> {
    let bytes = value.to_ne_bytes();
    ok(unsafe { WinHttpSetOption(handle, name, bytes.as_ptr().cast(), 4) })
}
fn configure_tls(session: &Handle) -> Result<()> {
    if option_raw(
        session.0,
        WINHTTP_OPTION_SECURE_PROTOCOLS,
        WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3_COMPAT,
    )
    .is_err()
    {
        option_raw(
            session.0,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
        )?;
    }
    Ok(())
}
fn remaining_timeout_ms(deadline: Instant) -> Result<i32> {
    let now = Instant::now();
    if now >= deadline {
        return Err(Error::Timeout);
    }
    let ms = deadline.saturating_duration_since(now).as_millis();
    Ok(ms.clamp(1, i32::MAX as u128) as i32)
}
fn update_request_timeouts(
    request: &SharedRequest,
    cancel: &Cancellation,
    deadline: Instant,
) -> Result<()> {
    let remaining = remaining_timeout_ms(deadline)?;
    let resolve = remaining.min(10_000);
    let connect = remaining.min(15_000);
    let send = remaining.min(60_000);
    let ok_val = request.call(cancel, deadline, |raw| unsafe {
        WinHttpSetTimeouts(raw, resolve, connect, send, remaining)
    })?;
    ok(ok_val)
}
fn checkpoint(cancel: &Cancellation, deadline: Instant) -> Result<()> {
    check(cancel)?;
    if Instant::now() >= deadline {
        Err(Error::Timeout)
    } else {
        Ok(())
    }
}
fn completed_io(value: i32, cancel: &Cancellation, deadline: Instant) -> Result<()> {
    let err = if value == 0 {
        std::io::Error::last_os_error().raw_os_error()
    } else {
        None
    };
    checkpoint(cancel, deadline)?;
    if value == 0 && err == Some(12002) {
        Err(Error::Timeout)
    } else {
        ok(value)
    }
}
struct Headers(Vec<u16>);
impl Headers {
    fn new(request: &WireRequest, secret: &Secret) -> Result<Self> {
        if request.operation() == Operation::GeneratedDownload {
            return Ok(Self(wide("Accept-Encoding: identity\r\n")));
        }
        let mut value = Vec::new();
        let mut add = |s: &str| value.extend(s.encode_utf16());
        add("Content-Type: ");
        add(request.content_type());
        add("\r\nAccept-Encoding: identity\r\n");
        if request.provider() == Provider::Ollama {
            value.push(0);
            return Ok(Self(value));
        }
        if !secret.expose().is_ascii() {
            return Err(Error::Credential);
        }
        match request.provider() {
            Provider::Gemini => add("x-goog-api-key: "),
            Provider::Claude => add("x-api-key: "),
            _ => add("Authorization: Bearer "),
        }
        add(secret.expose());
        add("\r\n");
        if request.provider() == Provider::Claude {
            add("anthropic-version: 2023-06-01\r\n");
        }
        if request.provider() == Provider::OpenRouter {
            add("X-Title: FocusView\r\n");
        }
        value.push(0);
        Ok(Self(value))
    }
}
impl Drop for Headers {
    fn drop(&mut self) {
        for value in &mut self.0 {
            unsafe {
                ptr::write_volatile(value, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}
fn header_number(
    request: &SharedRequest,
    cancel: &Cancellation,
    deadline: Instant,
    name: u32,
) -> Result<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let status = request.call(cancel, deadline, |raw| unsafe {
        WinHttpQueryHeaders(
            raw,
            name | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut value as *mut u32).cast(),
            &mut size,
            ptr::null_mut(),
        )
    })?;
    ok(status)?;
    if size != 4 {
        return Err(Error::InvalidResponse);
    }
    Ok(value)
}
fn read_error_snippet(
    request: &SharedRequest,
    secret: &Secret,
    cancel: &Cancellation,
    deadline: Instant,
) -> Option<String> {
    let mut snippet = Vec::new();
    let mut buf = [0u8; 1024];
    while snippet.len() < ERROR_SNIPPET_READ_LIMIT {
        if update_request_timeouts(request, cancel, deadline).is_err() {
            break;
        }
        let want = (ERROR_SNIPPET_READ_LIMIT - snippet.len()).min(buf.len()) as u32;
        let mut count = 0u32;
        let Ok(res) = request.call(cancel, deadline, |raw| unsafe {
            WinHttpReadData(raw, buf.as_mut_ptr().cast(), want, &mut count)
        }) else {
            break;
        };
        if res == 0 || count == 0 || count as usize > buf.len() {
            break;
        }
        snippet.extend_from_slice(&buf[..count as usize]);
    }
    sanitize_error_snippet(&snippet, secret, ERROR_SNIPPET_CHAR_LIMIT)
}
fn endpoint(request: &WireRequest) -> Result<url::Url> {
    if request.operation() == Operation::GeneratedDownload {
        return focusview_cloud::matrix::safe_download(request.url());
    }
    let parsed = url::Url::parse(request.url()).map_err(|_| Error::InvalidRequest)?;
    if request.provider() == Provider::Ollama {
        if parsed.scheme() != "http"
            || !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
            || parsed.port().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
            || !matches!(request.method(), "GET" | "POST")
            || request.body().len() > 16 * 1024 * 1024
        {
            return Err(Error::InvalidRequest);
        }
        return Ok(parsed);
    }
    let host = if request.operation() == Operation::MatrixGenerate {
        "agent.minimax.io"
    } else {
        match request.provider() {
            Provider::OpenAI => "api.openai.com",
            Provider::Gemini => "generativelanguage.googleapis.com",
            Provider::Claude => "api.anthropic.com",
            Provider::OpenRouter => "openrouter.ai",
            Provider::MiniMax => "api.minimax.io",
            Provider::CodexCli | Provider::AntigravityCli | Provider::Ollama => {
                return Err(Error::Unsupported);
            }
        }
    };
    if parsed.scheme() != "https"
        || parsed.host_str() != Some(host)
        || parsed.port_or_known_default() != Some(443)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || !matches!(request.method(), "GET" | "POST")
        || request.body().len() > 16 * 1024 * 1024
    {
        return Err(Error::InvalidRequest);
    }
    Ok(parsed)
}
impl Transport for Http {
    fn error_detail(&mut self) -> Option<String> {
        self.last_error.take()
    }

    fn send(
        &mut self,
        wire: &WireRequest,
        secret: &Secret,
        cancel: &Cancellation,
        receive: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<u16> {
        self.last_error = None;
        let url = endpoint(wire)?;
        #[cfg(test)]
        let url = self.route.clone().unwrap_or(url);
        let deadline = Instant::now() + Duration::from_secs(u64::from(wire.timeout_seconds()));
        checkpoint(cancel, deadline)?;
        let agent = wide("FocusViewRust/0.1 explicit-BYOK");
        let session = Handle::new(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        })?;
        let initial_ms = remaining_timeout_ms(deadline)?;
        ok(unsafe {
            WinHttpSetTimeouts(
                session.0,
                initial_ms.min(10_000),
                initial_ms.min(15_000),
                initial_ms.min(60_000),
                initial_ms,
            )
        })?;
        configure_tls(&session)?;
        option_raw(session.0, WINHTTP_OPTION_CONNECT_RETRIES, 0)?;
        let host = wide(url.host_str().ok_or(Error::InvalidRequest)?);
        let connection = Handle::new(unsafe {
            WinHttpConnect(
                session.0,
                host.as_ptr(),
                url.port_or_known_default().ok_or(Error::InvalidRequest)?,
                0,
            )
        })?;
        let path = wide(&format!(
            "{}{}",
            url.path(),
            url.query().map_or(String::new(), |q| format!("?{q}"))
        ));
        let verb = wide(wire.method());
        let request = SharedRequest::new(unsafe {
            WinHttpOpenRequest(
                connection.0,
                verb.as_ptr(),
                path.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                if url.scheme() == "https" {
                    WINHTTP_FLAG_SECURE
                } else {
                    0
                },
            )
        })?;
        request.call(cancel, deadline, |raw| {
            option_raw(
                raw,
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_AUTHENTICATION
                    | WINHTTP_DISABLE_COOKIES
                    | WINHTTP_DISABLE_REDIRECTS,
            )?;
            option_raw(
                raw,
                WINHTTP_OPTION_AUTOLOGON_POLICY,
                WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
            )?;
            option_raw(raw, WINHTTP_OPTION_MAX_RESPONSE_HEADER_SIZE, 32768)?;
            if url.scheme() == "https" {
                option_raw(
                    raw,
                    WINHTTP_OPTION_ENABLE_FEATURE,
                    WINHTTP_ENABLE_SSL_REVOCATION,
                )?;
            }
            Ok(())
        })??;
        let _watcher = CancelWatcher::spawn(request.clone(), cancel.clone(), deadline)?;
        let headers = Headers::new(wire, secret)?;
        update_request_timeouts(&request, cancel, deadline)?;
        let sent = request.call(cancel, deadline, |raw| unsafe {
            WinHttpSendRequest(
                raw,
                headers.0.as_ptr(),
                (headers.0.len() - 1) as u32,
                if wire.body().is_empty() {
                    ptr::null()
                } else {
                    wire.body().as_ptr().cast()
                },
                wire.body().len() as u32,
                wire.body().len() as u32,
                0,
            )
        })?;
        completed_io(sent, cancel, deadline)?;
        drop(headers);
        update_request_timeouts(&request, cancel, deadline)?;
        let received_resp = request.call(cancel, deadline, |raw| unsafe {
            WinHttpReceiveResponse(raw, ptr::null_mut())
        })?;
        completed_io(received_resp, cancel, deadline)?;
        checkpoint(cancel, deadline)?;
        let status = header_number(&request, cancel, deadline, WINHTTP_QUERY_STATUS_CODE)?;
        if !(100..=599).contains(&status) {
            return Err(Error::InvalidResponse);
        }
        if !(200..300).contains(&status) {
            if !(300..400).contains(&status) {
                self.last_error = read_error_snippet(&request, secret, cancel, deadline);
            }
            return Ok(status as u16);
        }
        let declared = header_number(&request, cancel, deadline, WINHTTP_QUERY_CONTENT_LENGTH)
            .ok()
            .map(|n| n as usize);
        if declared.is_some_and(|n| n > wire.response_limit()) {
            return Err(Error::Limit);
        }
        let mut total = 0usize;
        let mut buffer = [0u8; 16384];
        loop {
            update_request_timeouts(&request, cancel, deadline)?;
            let mut count = 0u32;
            let read_ok = request.call(cancel, deadline, |raw| unsafe {
                WinHttpReadData(
                    raw,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut count,
                )
            })?;
            completed_io(read_ok, cancel, deadline)?;
            checkpoint(cancel, deadline)?;
            if count as usize > buffer.len() {
                return Err(Error::InvalidResponse);
            }
            if count == 0 {
                break;
            }
            total = total.checked_add(count as usize).ok_or(Error::Limit)?;
            if total > wire.response_limit() {
                return Err(Error::Limit);
            }
            receive(&buffer[..count as usize])?;
        }
        if declared.is_some_and(|n| n != total) {
            return Err(Error::InvalidResponse);
        }
        Ok(status as u16)
    }
}

/// Official OpenRouter PKCE OAuth key exchange (`POST https://openrouter.ai/api/v1/auth/keys`).
/// Uses isolated WinHTTP with TLS 1.2/1.3, no redirects, no cookies, and no existing credential.
pub fn exchange_openrouter_pkce(
    code: &str,
    code_verifier: &str,
    cancel: &Cancellation,
) -> Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(20);
    checkpoint(cancel, deadline)?;
    let mut body = format!(
        "{{\"code\":{},\"code_verifier\":{},\"code_challenge_method\":\"S256\"}}",
        serde_json_string(code),
        serde_json_string(code_verifier)
    )
    .into_bytes();
    struct ZeroizeGuard<'a>(&'a mut [u8]);
    impl Drop for ZeroizeGuard<'_> {
        fn drop(&mut self) {
            for b in self.0.iter_mut() {
                unsafe {
                    ptr::write_volatile(b, 0);
                }
            }
            std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        }
    }
    let body_len = body.len();
    let body_ptr = body.as_ptr();
    let _zeroize_req = ZeroizeGuard(&mut body);
    let agent = wide("FocusView/1.0 OpenRouter-PKCE");
    let session = Handle::new(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    })?;
    let initial_ms = remaining_timeout_ms(deadline)?;
    ok(unsafe {
        WinHttpSetTimeouts(
            session.0,
            initial_ms.min(8_000),
            initial_ms.min(10_000),
            initial_ms.min(15_000),
            initial_ms,
        )
    })?;
    configure_tls(&session)?;
    option_raw(session.0, WINHTTP_OPTION_CONNECT_RETRIES, 0)?;
    let host = wide("openrouter.ai");
    let connection = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) })?;
    let path = wide("/api/v1/auth/keys");
    let verb = wide("POST");
    let request = SharedRequest::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    request.call(cancel, deadline, |raw| {
        option_raw(
            raw,
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
        )?;
        option_raw(
            raw,
            WINHTTP_OPTION_ENABLE_FEATURE,
            WINHTTP_ENABLE_SSL_REVOCATION,
        )?;
        Ok(())
    })??;
    let _watcher = CancelWatcher::spawn(request.clone(), cancel.clone(), deadline)?;
    let headers = wide(
        "Content-Type: application/json\r\nAccept-Encoding: identity\r\nX-Title: FocusView\r\n",
    );
    let sent = request.call(cancel, deadline, |raw| unsafe {
        WinHttpSendRequest(
            raw,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            body_ptr.cast(),
            body_len as u32,
            body_len as u32,
            0,
        )
    })?;
    completed_io(sent, cancel, deadline)?;
    let received_resp = request.call(cancel, deadline, |raw| unsafe {
        WinHttpReceiveResponse(raw, ptr::null_mut())
    })?;
    completed_io(received_resp, cancel, deadline)?;
    let status = header_number(&request, cancel, deadline, WINHTTP_QUERY_STATUS_CODE)?;
    if !(200..300).contains(&status) {
        return Err(Error::Provider(status as u16));
    }
    let mut output = Vec::new();
    let mut buffer = [0u8; 4096];
    let read_res: Result<()> = (|| {
        loop {
            update_request_timeouts(&request, cancel, deadline)?;
            let mut count = 0u32;
            let read_ok = request.call(cancel, deadline, |raw| unsafe {
                WinHttpReadData(
                    raw,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut count,
                )
            })?;
            completed_io(read_ok, cancel, deadline)?;
            if count == 0 {
                break;
            }
            if output.len().saturating_add(count as usize) > 65536 {
                return Err(Error::Limit);
            }
            output.extend_from_slice(&buffer[..count as usize]);
        }
        Ok(())
    })();
    for b in &mut buffer {
        unsafe {
            ptr::write_volatile(b, 0);
        }
    }
    if let Err(err) = read_res {
        for b in &mut output {
            unsafe {
                ptr::write_volatile(b, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        return Err(err);
    }
    Ok(output)
}

/// Explicit user-triggered GitHub Releases latest-version lookup
/// (`GET https://api.github.com/repos/cosmic-raz/FocusView/releases/latest`).
/// Isolated WinHTTP with TLS 1.2/1.3, no redirects, no cookies, no credentials,
/// and strict 256 KiB response cap. Returns `Ok(None)` on HTTP 404 (no releases yet).
pub fn fetch_github_latest_release(
    owner_repo: &str,
    cancel: &Cancellation,
) -> Result<Option<Vec<u8>>> {
    if owner_repo.is_empty()
        || owner_repo.len() > 128
        || !owner_repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.'))
        || owner_repo.contains("..")
        || owner_repo.matches('/').count() != 1
    {
        return Err(Error::InvalidRequest);
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    checkpoint(cancel, deadline)?;
    let agent = wide("FocusViewRust/1.0");
    let session = Handle::new(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    })?;
    let initial_ms = remaining_timeout_ms(deadline)?;
    ok(unsafe {
        WinHttpSetTimeouts(
            session.0,
            initial_ms.min(6_000),
            initial_ms.min(8_000),
            initial_ms.min(8_000),
            initial_ms,
        )
    })?;
    configure_tls(&session)?;
    option_raw(session.0, WINHTTP_OPTION_CONNECT_RETRIES, 0)?;
    let host = wide("api.github.com");
    let connection = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) })?;
    let path = wide(&format!("/repos/{owner_repo}/releases/latest"));
    let verb = wide("GET");
    let request = SharedRequest::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    request.call(cancel, deadline, |raw| {
        option_raw(
            raw,
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
        )?;
        option_raw(
            raw,
            WINHTTP_OPTION_ENABLE_FEATURE,
            WINHTTP_ENABLE_SSL_REVOCATION,
        )?;
        Ok(())
    })??;
    let _watcher = CancelWatcher::spawn(request.clone(), cancel.clone(), deadline)?;
    let headers = wide("Accept: application/vnd.github+json\r\nAccept-Encoding: identity\r\n");
    let sent = request.call(cancel, deadline, |raw| unsafe {
        WinHttpSendRequest(
            raw,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            ptr::null_mut(),
            0,
            0,
            0,
        )
    })?;
    completed_io(sent, cancel, deadline)?;
    let received_resp = request.call(cancel, deadline, |raw| unsafe {
        WinHttpReceiveResponse(raw, ptr::null_mut())
    })?;
    completed_io(received_resp, cancel, deadline)?;
    let status = header_number(&request, cancel, deadline, WINHTTP_QUERY_STATUS_CODE)?;
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(Error::Provider(status as u16));
    }
    let mut output = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        update_request_timeouts(&request, cancel, deadline)?;
        let mut count = 0u32;
        let read_ok = request.call(cancel, deadline, |raw| unsafe {
            WinHttpReadData(
                raw,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut count,
            )
        })?;
        completed_io(read_ok, cancel, deadline)?;
        if count == 0 {
            break;
        }
        if output.len().saturating_add(count as usize) > 256 * 1024 {
            return Err(Error::Limit);
        }
        output.extend_from_slice(&buffer[..count as usize]);
    }
    Ok(Some(output))
}

fn serde_json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    fn server(
        status: u16,
        extra: &str,
        body: Vec<u8>,
    ) -> (url::Url, std::thread::JoinHandle<Vec<u8>>) {
        server_with_delay(status, extra, body, Duration::ZERO)
    }
    fn server_with_delay(
        status: u16,
        extra: &str,
        body: Vec<u8>,
        delay: Duration,
    ) -> (url::Url, std::thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let extra = extra.to_owned();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut request = vec![];
            let mut buffer = [0; 4096];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                assert!(request.len() < 65536);
                if let Some(end) = request.windows(4).position(|b| b == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|s| s.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let header = format!(
                "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\n{extra}\r\n",
                body.len()
            );
            std::thread::sleep(delay);
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            request
        });
        (
            url::Url::parse(&format!("http://{address}/fixture")).unwrap(),
            thread,
        )
    }
    #[test]
    fn actual_winhttp_uses_only_explicit_headers_and_bounded_post_on_loopback() {
        let request = focusview_cloud::chat::Request::text(
            Provider::OpenAI,
            "fixture-model".into(),
            "synthetic text only".into(),
        );
        let wire = focusview_cloud::chat::build(&request, false).unwrap();
        let (route, server) = server(
            200,
            "Content-Type: application/json\r\n",
            br#"{"output_text":"local reply"}"#.to_vec(),
        );
        let mut http = Http {
            route: Some(route),
            last_error: None,
        };
        let mut received = vec![];
        assert_eq!(
            http.send(
                &wire,
                &Secret::new("synthetic-only-key").unwrap(),
                &Cancellation::default(),
                &mut |bytes| {
                    received.extend_from_slice(bytes);
                    Ok(())
                }
            )
            .unwrap(),
            200
        );
        assert_eq!(
            focusview_cloud::chat::parse(&request, &received)
                .unwrap()
                .text,
            "local reply"
        );
        let sent = String::from_utf8(server.join().unwrap()).unwrap();
        let lower = sent.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer synthetic-only-key"));
        assert!(!lower.contains("cookie:"));
        assert!(sent.contains("synthetic text only"));
    }
    #[test]
    fn redirects_are_not_followed_and_non_success_body_is_redacted_and_not_delivered() {
        for status in [302, 401, 429, 500] {
            let wire = focusview_cloud::models::build(Provider::Gemini);
            let (route, server) = server(
                status,
                "Location: https://example.com/must-not-follow\r\n",
                br#"{"error":{"message":"Invalid key synthetic-only-key for model"}}"#.to_vec(),
            );
            let mut http = Http {
                route: Some(route),
                last_error: None,
            };
            let mut deliveries = 0;
            assert_eq!(
                http.send(
                    &wire,
                    &Secret::new("synthetic-only-key").unwrap(),
                    &Cancellation::default(),
                    &mut |_| {
                        deliveries += 1;
                        Ok(())
                    }
                )
                .unwrap(),
                status
            );
            assert_eq!(deliveries, 0);
            let detail = http.error_detail();
            if status == 302 {
                assert!(detail.is_none());
            } else {
                let text = detail.expect("4xx/5xx error snippet");
                assert!(text.contains("Invalid key [REDACTED] for model"), "{text}");
                assert!(!text.contains("synthetic-only-key"), "{text}");
            }
            let sent = String::from_utf8(server.join().unwrap())
                .unwrap()
                .to_ascii_lowercase();
            assert!(sent.contains("x-goog-api-key: synthetic-only-key"));
            assert!(!sent.contains("authorization:"));
        }
    }
    #[test]
    fn response_exceeding_five_seconds_succeeds_within_request_deadline() {
        let wire = focusview_cloud::models::build(Provider::OpenAI);
        let (route, server) = server_with_delay(
            200,
            "Content-Type: application/json\r\n",
            br#"{"data":[{"id":"gpt-5"}]}"#.to_vec(),
            Duration::from_millis(5600),
        );
        let mut http = Http {
            route: Some(route),
            last_error: None,
        };
        let mut body = Vec::new();
        let status = http
            .send(
                &wire,
                &Secret::new("synthetic-only-key").unwrap(),
                &Cancellation::default(),
                &mut |chunk| {
                    body.extend_from_slice(chunk);
                    Ok(())
                },
            )
            .unwrap();
        server.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(
            focusview_cloud::models::parse(Provider::OpenAI, &body).unwrap(),
            vec!["gpt-5".to_string()]
        );
    }
    #[test]
    fn cancelled_request_does_not_open_a_connection() {
        let wire = focusview_cloud::models::build(Provider::OpenAI);
        let cancel = Cancellation::default();
        cancel.cancel();
        assert_eq!(
            Http::default()
                .send(
                    &wire,
                    &Secret::new("synthetic-only-key").unwrap(),
                    &cancel,
                    &mut |_| Ok(())
                )
                .unwrap_err(),
            Error::Cancelled
        );
    }
    #[test]
    fn generated_download_never_forwards_any_credential_to_the_output_host() {
        let download = focusview_cloud::matrix::parse(
            br#"{"success_items":[{"output_url":"https://cdn.example.com/output.png"}]}"#,
        )
        .unwrap();
        let wire = download.wire();
        let (route, server) = server(
            200,
            "Content-Type: image/png\r\n",
            b"synthetic-response".to_vec(),
        );
        let mut http = Http {
            route: Some(route),
            last_error: None,
        };
        assert_eq!(
            http.send(
                &wire,
                &Secret::new("must-never-forward-this").unwrap(),
                &Cancellation::default(),
                &mut |_| Ok(())
            )
            .unwrap(),
            200
        );
        let sent = String::from_utf8(server.join().unwrap())
            .unwrap()
            .to_ascii_lowercase();
        assert!(!sent.contains("authorization:"));
        assert!(!sent.contains("api-key"));
        assert!(!sent.contains("must-never-forward-this"));
    }
    #[test]
    fn cancellation_during_response_wait_discards_every_response_byte() {
        let wire = focusview_cloud::models::build(Provider::OpenAI);
        let (route, server) = server_with_delay(
            200,
            "",
            b"private response".to_vec(),
            Duration::from_millis(400),
        );
        let cancel = Cancellation::default();
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            worker_cancel.cancel();
        });
        let mut deliveries = 0;
        let result = Http {
            route: Some(route),
            last_error: None,
        }
        .send(
            &wire,
            &Secret::new("synthetic-only-key").unwrap(),
            &cancel,
            &mut |_| {
                deliveries += 1;
                Ok(())
            },
        );
        worker.join().unwrap();
        server.join().unwrap();
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(deliveries, 0);
    }
    #[test]
    fn declared_oversize_response_is_refused_before_body_delivery() {
        let wire = focusview_cloud::models::build(Provider::OpenAI);
        let (route, server) = server(200, "", vec![b'x'; wire.response_limit() + 1]);
        let mut deliveries = 0;
        let result = Http {
            route: Some(route),
            last_error: None,
        }
        .send(
            &wire,
            &Secret::new("synthetic-only-key").unwrap(),
            &Cancellation::default(),
            &mut |_| {
                deliveries += 1;
                Ok(())
            },
        );
        server.join().unwrap();
        assert_eq!(result, Err(Error::Limit));
        assert_eq!(deliveries, 0);
        assert_eq!(
            completed_io(
                1,
                &Cancellation::default(),
                Instant::now() - Duration::from_secs(1)
            ),
            Err(Error::Timeout)
        );
    }
}
