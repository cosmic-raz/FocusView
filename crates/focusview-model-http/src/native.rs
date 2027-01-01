//! Confined WinHTTP FFI; handles are synchronized and closed on cancellation.
//! Raw windows-sys avoids expanding the viewer's broad WinRT binding feature set.
//! GET only, TLS 1.2/1.3, normal certificate checks, no cookies/default credentials,
//! explicit HTTPS redirects, bounded headers/reads/deadline. No OS settings change.
use super::*;
use std::{
    ffi::c_void,
    io, ptr,
    sync::Condvar,
    thread::{self, JoinHandle},
};
use windows_sys::Win32::Networking::WinHttp::*;

const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3_COMPAT: u32 = 0x0000_2000;

pub(crate) struct Http;
struct Handle(*mut c_void);
fn error(step: &str) -> String {
    let e = io::Error::last_os_error();
    let code = e.raw_os_error().unwrap_or(1) as u32;
    format!("{step}: {e} (0x{:08X})", 0x80070000 | (code & 0xffff))
}
fn checked(ok: i32, step: &str) -> Result<()> {
    if ok == 0 { Err(error(step)) } else { Ok(()) }
}
impl Handle {
    fn new(p: *mut c_void) -> Result<Self> {
        if p.is_null() {
            Err(error("HTTPS handle creation failed"))
        } else {
            Ok(Self(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct RequestState {
    ptr: *mut c_void,
    closed: bool,
}
// SAFETY: WinHTTP `HINTERNET` values are internal table handles with generation counters,
// and `WinHttpCloseHandle` is thread-safe for aborting an in-flight synchronous WinHTTP call.
// The `Mutex` guarantees `WinHttpCloseHandle` runs at most once.
unsafe impl Send for RequestState {}

struct SharedRequest(Mutex<RequestState>);
impl SharedRequest {
    fn new(p: *mut c_void) -> Result<Arc<Self>> {
        if p.is_null() {
            Err(error("HTTPS request handle creation failed"))
        } else {
            Ok(Arc::new(Self(Mutex::new(RequestState {
                ptr: p,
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
            let _ = unsafe { WinHttpCloseHandle(ptr) };
        }
    }
    fn call<T>(
        &self,
        cancel: &AtomicBool,
        deadline: Instant,
        f: impl FnOnce(*mut c_void) -> T,
    ) -> Result<T> {
        check(cancel, deadline)?;
        let raw = {
            let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if state.closed || state.ptr.is_null() {
                check(cancel, deadline)?;
                return Err("Model download cancelled; unfinished artifact discarded.".into());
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
    fn spawn(
        request: Arc<SharedRequest>,
        cancel: Arc<AtomicBool>,
        deadline: Instant,
    ) -> Result<Self> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = stop.clone();
        let join = thread::Builder::new()
            .name("focusview-model-http-cancel".into())
            .spawn(move || {
                let (lock, cvar) = &*signal;
                let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !*stopped {
                    if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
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
            .map_err(|e| format!("Cannot spawn HTTPS cancel watcher: {e}"))?;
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

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn option_raw(h: *mut c_void, name: u32, value: u32) -> Result<()> {
    let bytes = value.to_ne_bytes();
    checked(
        unsafe { WinHttpSetOption(h, name, bytes.as_ptr().cast(), 4) },
        "HTTPS request policy could not be set",
    )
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
fn remaining_ms(deadline: Instant) -> Result<i32> {
    let now = Instant::now();
    if now >= deadline {
        return Err("Model download exceeded its30-minute job limit.".into());
    }
    Ok(deadline
        .saturating_duration_since(now)
        .as_millis()
        .clamp(1, i32::MAX as u128) as i32)
}
fn update_timeouts(request: &SharedRequest, cancel: &AtomicBool, deadline: Instant) -> Result<()> {
    let rem = remaining_ms(deadline)?;
    let ok = request.call(cancel, deadline, |raw| unsafe {
        WinHttpSetTimeouts(raw, rem.min(10_000), rem.min(15_000), rem.min(60_000), rem)
    })?;
    checked(ok, "Cannot update HTTPS timeouts")
}
fn header(
    request: &SharedRequest,
    cancel: &AtomicBool,
    deadline: Instant,
    name: u32,
) -> Result<String> {
    let mut data = vec![0u16; 8192];
    let mut bytes = (data.len() * 2) as u32;
    let ok = request.call(cancel, deadline, |raw| unsafe {
        WinHttpQueryHeaders(
            raw,
            name,
            ptr::null(),
            data.as_mut_ptr().cast(),
            &mut bytes,
            ptr::null_mut(),
        )
    })?;
    checked(ok, "HTTP header query failed")
        .map_err(|_| "Required HTTP header missing or larger than16KiB")?;
    if bytes as usize > data.len() * 2 || !bytes.is_multiple_of(2) {
        return Err("Invalid HTTP header length.".into());
    }
    data.truncate(bytes as usize / 2);
    if let Some(at) = data.iter().position(|&v| v == 0) {
        data.truncate(at);
    }
    String::from_utf16(&data).map_err(|_| "Invalid HTTP header encoding.".into())
}
struct Body {
    _watcher: CancelWatcher,
    request: Arc<SharedRequest>,
    _connection: Handle,
    _session: Handle,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
}
impl Read for Body {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let map_cancel = |e: String| {
            io::Error::new(
                if self.cancel.load(Ordering::Acquire) {
                    io::ErrorKind::Interrupted
                } else {
                    io::ErrorKind::TimedOut
                },
                e,
            )
        };
        check(&self.cancel, self.deadline).map_err(map_cancel)?;
        if b.is_empty() {
            return Ok(0);
        }
        update_timeouts(&self.request, &self.cancel, self.deadline).map_err(map_cancel)?;
        let count = b.len().min(65536) as u32;
        let mut read = 0;
        let ok = self
            .request
            .call(&self.cancel, self.deadline, |raw| unsafe {
                WinHttpReadData(raw, b.as_mut_ptr().cast(), count, &mut read)
            })
            .map_err(map_cancel)?;
        if ok == 0 {
            if let Err(e) = check(&self.cancel, self.deadline) {
                return Err(map_cancel(e));
            }
            return Err(io::Error::other(error("HTTPS body read failed")));
        }
        if read > count {
            return Err(io::Error::other("Invalid HTTPS read length"));
        }
        check(&self.cancel, self.deadline).map_err(map_cancel)?;
        Ok(read as usize)
    }
}
impl Transport for Http {
    fn open(
        &mut self,
        initial: &url::Url,
        cancel: Arc<AtomicBool>,
        deadline: Instant,
    ) -> Result<Response> {
        check(&cancel, deadline)?;
        let agent = wide("FocusViewRust/0.1 explicit-model-download");
        let session = Handle::new(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        })?;
        let init_ms = remaining_ms(deadline)?;
        checked(
            unsafe {
                WinHttpSetTimeouts(
                    session.0,
                    init_ms.min(10_000),
                    init_ms.min(15_000),
                    init_ms.min(60_000),
                    init_ms,
                )
            },
            "Cannot set HTTPS timeouts",
        )?;
        configure_tls(&session)?;
        option_raw(session.0, WINHTTP_OPTION_CONNECT_RETRIES, 1)?;
        let mut current = super::url(initial.as_str())?;
        for hop in 0..=5 {
            check(&cancel, deadline)?;
            let host = wide(current.host_str().ok_or("Missing HTTPS host")?);
            let path = wide(&format!(
                "{}{}",
                current.path(),
                current.query().map_or(String::new(), |q| format!("?{q}"))
            ));
            let verb = wide("GET");
            let connection = Handle::new(unsafe {
                WinHttpConnect(session.0, host.as_ptr(), current.port().unwrap_or(443), 0)
            })?;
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
            request.call(&cancel, deadline, |raw| {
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
                option_raw(
                    raw,
                    WINHTTP_OPTION_ENABLE_FEATURE,
                    WINHTTP_ENABLE_SSL_REVOCATION,
                )
            })??;
            let watcher = CancelWatcher::spawn(request.clone(), cancel.clone(), deadline)?;
            update_timeouts(&request, &cancel, deadline)?;
            let sent = request.call(&cancel, deadline, |raw| unsafe {
                WinHttpSendRequest(raw, ptr::null(), 0, ptr::null(), 0, 0, 0)
            })?;
            if sent == 0 {
                check(&cancel, deadline)?;
                return Err(error("HTTPS send failed"));
            }
            update_timeouts(&request, &cancel, deadline)?;
            let received = request.call(&cancel, deadline, |raw| unsafe {
                WinHttpReceiveResponse(raw, ptr::null_mut())
            })?;
            if received == 0 {
                check(&cancel, deadline)?;
                return Err(error("HTTPS response failed"));
            }
            check(&cancel, deadline)?;
            let status = header(&request, &cancel, deadline, WINHTTP_QUERY_STATUS_CODE)?
                .parse::<u16>()
                .map_err(|_| "Invalid HTTP status")?;
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if hop == 5 {
                    return Err("HTTPS model redirect limit exceeded.".into());
                }
                current = redirect(
                    &current,
                    &header(&request, &cancel, deadline, WINHTTP_QUERY_LOCATION)?,
                )?;
                continue;
            }
            if status != 200 {
                return Err(format!(
                    "Model server returned HTTP{status}; no artifact published."
                ));
            }
            let declared = header(&request, &cancel, deadline, WINHTTP_QUERY_CONTENT_LENGTH)
                .ok()
                .map(|v| v.parse::<u64>().map_err(|_| "Invalid HTTP content length"))
                .transpose()?;
            return Ok(Response {
                declared,
                body: Box::new(Body {
                    _watcher: watcher,
                    request,
                    _connection: connection,
                    _session: session,
                    cancel,
                    deadline,
                }),
            });
        }
        Err("HTTPS model redirect limit exceeded.".into())
    }
}
