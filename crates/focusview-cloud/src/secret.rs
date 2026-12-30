use crate::{Error, Result};
use std::sync::atomic::{Ordering, compiler_fence};

/// Not Clone/Serialize/Display. Debug is always redacted. No transport or store
/// is invoked by constructing or dropping this value.
pub struct Secret(Vec<u8>);
impl Secret {
    pub fn new(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() || value.len() > 2560 || value.chars().any(char::is_control) {
            return Err(Error::Credential);
        }
        Ok(Self(value.as_bytes().to_vec()))
    }
    pub fn expose(&self) -> &str {
        std::str::from_utf8(&self.0).expect("validated UTF-8 secret")
    }
    /// Linear-time check for literal reflected credentials in untrusted bytes.
    pub fn appears_in(&self, bytes: &[u8]) -> bool {
        let mut prefix = vec![0usize; self.0.len()];
        let mut matched = 0;
        for i in 1..self.0.len() {
            while matched > 0 && self.0[i] != self.0[matched] {
                matched = prefix[matched - 1];
            }
            if self.0[i] == self.0[matched] {
                matched += 1;
            }
            prefix[i] = matched;
        }
        matched = 0;
        for byte in bytes {
            while matched > 0 && *byte != self.0[matched] {
                matched = prefix[matched - 1];
            }
            if *byte == self.0[matched] {
                matched += 1;
            }
            if matched == self.0.len() {
                return true;
            }
        }
        false
    }
    pub fn from_owned(mut value: String) -> Result<Self> {
        let result = Self::new(&value);
        // SAFETY: replacing every initialized UTF-8 byte with NUL keeps valid
        // UTF-8; the local string is dropped immediately after this scrub.
        unsafe {
            clear(value.as_bytes_mut());
        }
        result
    }
}
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        clear(&mut self.0);
    }
}
pub(crate) fn clear(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each pointer refers to an exclusively borrowed initialized
        // byte. Volatile writes plus the fence prevent dead-store elimination.
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    compiler_fence(Ordering::SeqCst);
}

/// Redacts an exact credential even when a malicious response splits it across
/// arbitrary progress chunks. A retained matching prefix is flushed verbatim
/// at stream end if it never completed the full credential.
pub struct Redactor<'a> {
    key: &'a str,
    pending: String,
}
impl<'a> Redactor<'a> {
    pub fn new(secret: &'a Secret) -> Self {
        Self {
            key: secret.expose(),
            pending: String::new(),
        }
    }
    pub fn push(&mut self, value: &str) -> String {
        self.pending.push_str(value);
        let mut output = String::new();
        while let Some(index) = self.pending.find(self.key) {
            output.push_str(&self.pending[..index]);
            output.push_str("[REDACTED]");
            self.pending.drain(..index + self.key.len());
        }
        let retain = self
            .pending
            .char_indices()
            .map(|(i, _)| i)
            .find(|i| self.key.starts_with(&self.pending[*i..]))
            .unwrap_or(self.pending.len());
        output.push_str(&self.pending[..retain]);
        self.pending.drain(..retain);
        output
    }
    pub fn finish(self) -> String {
        self.pending
    }
}

/// Extracts and sanitizes a bounded diagnostic snippet from an untrusted non-2xx
/// provider error body, redacting any echoed `secret` and stripping control chars.
pub fn sanitize_error_snippet(raw: &[u8], secret: &Secret, max_chars: usize) -> Option<String> {
    if raw.is_empty() || max_chars == 0 {
        return None;
    }
    let extracted = serde_json::from_slice::<serde_json::Value>(raw)
        .ok()
        .and_then(|json| {
            json.get("error")
                .and_then(|e| {
                    e.get("message")
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| e.as_str())
                })
                .or_else(|| json.get("message").and_then(serde_json::Value::as_str))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| String::from_utf8_lossy(raw).into_owned());

    let mut redactor = Redactor::new(secret);
    let mut redacted = redactor.push(&extracted);
    redacted.push_str(&redactor.finish());

    let collapsed = redacted
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut out = String::new();
    for (idx, ch) in collapsed.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redactor_flushes_incomplete_trailing_prefix_verbatim_while_redacting_split_secrets() {
        let secret = Secret::new("sk-live-secret-token").unwrap();

        let mut redactor = Redactor::new(&secret);
        let mut out = redactor.push("This photo shows mountains");
        out.push_str(&redactor.finish());
        assert_eq!(out, "This photo shows mountains");

        let mut redactor = Redactor::new(&secret);
        let mut out = redactor.push("Ends with partial sk");
        out.push_str(&redactor.finish());
        assert_eq!(out, "Ends with partial sk");

        let mut redactor = Redactor::new(&secret);
        let mut out = redactor.push("leaked sk-live-");
        out.push_str(&redactor.push("secret-token!"));
        out.push_str(&redactor.finish());
        assert_eq!(out, "leaked [REDACTED]!");
    }
}
