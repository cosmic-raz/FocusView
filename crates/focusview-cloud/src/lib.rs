//! No HTTP/GUI/credentials/filesystem adapter. Requests can leave the application
//! only through an explicit transport supplied by its host and a consumed grant.
pub mod chat;
mod consent;
pub mod images;
pub mod matrix;
pub mod models;
mod provider;
mod secret;
pub mod stream;

pub use consent::*;
pub use focusview_components::Cancellation;
pub use provider::*;
pub use secret::{Redactor, Secret, sanitize_error_snippet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidRequest,
    Unsupported,
    Limit,
    InvalidResponse,
    Provider(u16),
    ProviderMessage(u16, String),
    Transport,
    Cancelled,
    ConsentRequired,
    ConsentMismatch,
    ConsentExpired,
    Credential,
    Timeout,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
pub const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Chat,
    Images,
    Models,
    MatrixGenerate,
    GeneratedDownload,
}
pub fn check(cancel: &Cancellation) -> Result<()> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

/// Safe public errors contain no provider body, URL, key or request content.
pub struct WireRequest {
    pub(crate) operation: Operation,
    pub(crate) provider: Provider,
    pub(crate) method: &'static str,
    pub(crate) url: String,
    pub(crate) body: Vec<u8>,
    pub(crate) streaming: bool,
    pub(crate) response_limit: usize,
    pub(crate) attachment_bytes: usize,
    pub(crate) content_type: String,
    pub(crate) timeout_seconds: u32,
}
impl WireRequest {
    pub fn operation(&self) -> Operation {
        self.operation
    }
    pub fn provider(&self) -> Provider {
        self.provider
    }
    pub fn method(&self) -> &str {
        self.method
    }
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
    pub fn streaming(&self) -> bool {
        self.streaming
    }
    pub fn response_limit(&self) -> usize {
        self.response_limit
    }
    pub fn attachment_bytes(&self) -> usize {
        self.attachment_bytes
    }
    pub fn content_type(&self) -> &str {
        &self.content_type
    }
    pub fn timeout_seconds(&self) -> u32 {
        self.timeout_seconds
    }
}
impl Drop for WireRequest {
    fn drop(&mut self) {
        secret::clear(&mut self.body);
    }
}
pub trait Transport {
    /// Must reject redirects, enforce a whole-request deadline and the declared
    /// response bound, deliver body chunks only for successful status codes,
    /// and stop when either cancellation or `receive` fails.
    fn send(
        &mut self,
        request: &WireRequest,
        credential: &Secret,
        cancel: &Cancellation,
        receive: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<u16>;

    /// Optional bounded, credential-redacted diagnostic snippet for the last non-2xx response.
    fn error_detail(&mut self) -> Option<String> {
        None
    }

    fn provider_error(&mut self, status: u16) -> Error {
        match self.error_detail() {
            Some(detail) if !detail.is_empty() => Error::ProviderMessage(status, detail),
            _ => Error::Provider(status),
        }
    }
}
