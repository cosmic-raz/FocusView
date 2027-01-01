//! Composition only. Protocol/consent, media/source proof and credentials/HTTP
//! are independent packages. No environment lookup or I/O at viewer startup.
use focusview_agent::{media, skills, task::Progress};
use focusview_cloud::{
    Cancellation, Error, Grant, Provider, Result, Secret, Transport, chat, images, matrix, models,
};
#[cfg(any(test, debug_assertions))]
use focusview_cloud::{Operation, WireRequest};
use focusview_cloud_windows::CredentialStore;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct Backend {
    pub cache: PathBuf,
    pub skills: PathBuf,
    store: CredentialStore,
    #[cfg(any(test, debug_assertions))]
    fixture: Option<PathBuf>,
    offline: bool,
}
impl Backend {
    #[cfg(test)]
    pub(super) fn fixture_for_test(root: PathBuf, cache: PathBuf) -> Self {
        Self {
            cache,
            skills: root.join("skills"),
            store: CredentialStore::isolated("no-credential-lookups-in-fixture")
                .expect("fixed test ID"),
            fixture: Some(root),
            offline: true,
        }
    }
    pub fn from_env() -> Result<Self> {
        let profile = std::env::var_os("FOCUSVIEW_PROFILE_DIR").map(PathBuf::from);
        #[cfg(any(test, debug_assertions))]
        let fixture = {
            let fixture = std::env::var_os("FOCUSVIEW_AGENT_FIXTURES").map(PathBuf::from);
            if let Some(fixture) = &fixture {
                let profile = profile.as_ref().ok_or(Error::InvalidRequest)?;
                let root = profile.canonicalize().map_err(|_| Error::InvalidRequest)?;
                let folder = fixture.canonicalize().map_err(|_| Error::InvalidRequest)?;
                if !profile.is_absolute()
                    || !fixture.is_absolute()
                    || !folder.starts_with(&root)
                    || !root.join("local-fixture-session.txt").is_file()
                {
                    return Err(Error::InvalidRequest);
                }
            }
            fixture
        };
        let store = if let Some(profile) = &profile {
            if !profile.is_absolute() {
                return Err(Error::InvalidRequest);
            }
            let hash = Sha256::digest(profile.as_os_str().to_string_lossy().as_bytes());
            CredentialStore::isolated(&format!("profile-{:x}", hash)[..40])?
        } else {
            CredentialStore::default()
        };
        let cache = std::env::var_os("FOCUSVIEW_AGENT_CACHE")
            .map(PathBuf::from)
            .or_else(|| profile.as_ref().map(|p| p.join("agent-previews")))
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|p| {
                    PathBuf::from(p)
                        .join("FocusViewRust")
                        .join("agent-previews")
                })
            })
            .ok_or(Error::InvalidRequest)?;
        if !cache.is_absolute() {
            return Err(Error::InvalidRequest);
        }
        let skill_root = if let Some(profile) = profile {
            profile.join("skills")
        } else {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(Error::InvalidRequest)?)
                .join("FocusViewRust")
                .join("skills")
        };
        if !skill_root.is_absolute() {
            return Err(Error::InvalidRequest);
        }
        Ok(Self {
            cache,
            skills: skill_root,
            store,
            #[cfg(any(test, debug_assertions))]
            fixture,
            offline: std::env::var_os("FOCUSVIEW_OFFLINE").is_some(),
        })
    }
    pub fn fixture(&self) -> bool {
        #[cfg(any(test, debug_assertions))]
        {
            self.fixture.is_some()
        }
        #[cfg(not(any(test, debug_assertions)))]
        {
            false
        }
    }
    pub fn can_send(&self) -> bool {
        self.fixture() || !self.offline
    }
    fn transport(&self) -> Result<Box<dyn Transport>> {
        #[cfg(any(test, debug_assertions))]
        if let Some(root) = &self.fixture {
            return Ok(Box::new(Fixture { root: root.clone() }));
        }
        if self.offline {
            return Err(Error::Unsupported);
        }
        Ok(Box::new(focusview_cloud_windows::Http::default()))
    }
    fn secret(&self, provider: Provider, matrix: bool) -> Result<Secret> {
        #[cfg(any(test, debug_assertions))]
        if self.fixture.is_some() {
            return Secret::new("synthetic-offline-fixture-key");
        }
        if !provider.requires_api_key() && !matrix {
            return Secret::new("local-no-api-key-needed");
        }
        if self.offline {
            return Err(Error::Unsupported);
        }
        if matrix {
            self.store.read_matrix()?
        } else {
            self.store.read(provider)?
        }
        .ok_or(Error::Credential)
    }
    pub fn prepare(
        &self,
        input: Option<media::Input>,
        extra_inputs: Vec<media::Input>,
        annotations: Vec<media::Annotation>,
        skill: skills::Skill,
        cancel: &Cancellation,
    ) -> Result<(
        String,
        Option<Arc<media::Prepared>>,
        Vec<Arc<media::Prepared>>,
    )> {
        focusview_cloud::check(cancel)?;
        let instructions = skills::load(&self.skills, skill)?;
        let prepared = input
            .as_ref()
            .map(|source| {
                media::prepare_with_annotations(source, &annotations, cancel).map(Arc::new)
            })
            .transpose()?;
        let mut extras = Vec::with_capacity(extra_inputs.len());
        for extra in &extra_inputs {
            focusview_cloud::check(cancel)?;
            extras.push(Arc::new(media::prepare(extra, cancel)?));
        }
        Ok((instructions, prepared, extras))
    }
    pub fn chat(
        &self,
        request: chat::Request,
        grant: Grant,
        source: Option<Arc<media::Prepared>>,
        extra_sources: Vec<Arc<media::Prepared>>,
        resume_session_id: Option<String>,
        attachment_names: Vec<String>,
        cancel: &Cancellation,
        progress: &Progress,
    ) -> Result<chat::Reply> {
        let wire = chat::build(&request, request.tools.is_empty())?;
        grant.validate(&wire)?;
        if let Some(source) = source {
            source.verify(cancel)?;
        }
        for extra in &extra_sources {
            extra.verify(cancel)?;
        }
        if request.provider.is_cli() {
            #[cfg(any(test, debug_assertions))]
            if self.fixture.is_some() {
                return Err(Error::Unsupported);
            }
            if self.offline {
                return Err(Error::Unsupported);
            }
            return super::cli_bridge::run_chat(
                &request,
                &self.cache,
                resume_session_id.as_deref(),
                &attachment_names,
                cancel,
                progress,
            );
        }
        let mut transport = self.transport()?;
        let secret = self.secret(request.provider, false)?;
        chat::send(
            &request,
            request.tools.is_empty(),
            grant,
            &secret,
            transport.as_mut(),
            cancel,
            &mut |text| progress.append(text),
        )
    }
    pub fn image(
        &self,
        request: images::Request,
        grant: Grant,
        source: Option<Arc<media::Prepared>>,
        cancel: &Cancellation,
    ) -> Result<Arc<media::Generated>> {
        grant.validate(&images::build(&request)?)?;
        if let Some(source) = &source {
            source.verify(cancel)?;
        }
        let mut transport = self.transport()?;
        let secret = self.secret(request.provider, false)?;
        let output = images::send(&request, grant, &secret, transport.as_mut(), cancel)?;
        media::generated(
            &self.cache,
            output.mime,
            output.bytes(),
            source.map(|s| s.source.clone()),
            cancel,
        )
        .map(Arc::new)
    }
    pub fn models(
        &self,
        provider: Provider,
        base_url: Option<&str>,
        grant: Grant,
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if provider.is_cli() {
            return Ok(Vec::new());
        }
        let wire = models::build_with_base(provider, base_url);
        grant.validate(&wire)?;
        let mut transport = self.transport()?;
        let secret = self.secret(provider, false)?;
        models::send_with_base(
            provider,
            base_url,
            grant,
            &secret,
            transport.as_mut(),
            cancel,
        )
    }
    pub fn probe_local_models(
        &self,
        preferred_base: &str,
        cancel: &Cancellation,
    ) -> Option<(String, Vec<String>)> {
        if self.fixture() || self.offline {
            return None;
        }
        let mut candidates = vec![preferred_base.trim().to_owned()];
        for fallback in ["http://127.0.0.1:11434/v1", "http://127.0.0.1:1234/v1"] {
            if !candidates.iter().any(|c| c == fallback) {
                candidates.push(fallback.to_owned());
            }
        }
        for base in candidates {
            if focusview_cloud::check(cancel).is_err() {
                return None;
            }
            let wire = models::build_with_base(Provider::Ollama, Some(&base));
            if let Ok(grant) = focusview_cloud::Review::new(&wire).approve(false)
                && let Ok(list) = self.models(Provider::Ollama, Some(&base), grant, cancel)
                && !list.is_empty()
            {
                return Some((base, list));
            }
        }
        None
    }
    pub fn connect_openrouter(&self, cancel: &Cancellation) -> Result<()> {
        if self.offline || self.fixture() {
            return Err(Error::Unsupported);
        }
        let secret = super::oauth::connect_openrouter(cancel)?;
        self.store.save(Provider::OpenRouter, &secret)
    }
    pub fn matrix(
        &self,
        request: matrix::Request,
        grant: Grant,
        cancel: &Cancellation,
    ) -> Result<matrix::Download> {
        grant.validate(&matrix::build(&request)?)?;
        let mut transport = self.transport()?;
        let secret = self.secret(Provider::MiniMax, true)?;
        matrix::send(&request, grant, &secret, transport.as_mut(), cancel)
    }
    pub fn download(
        &self,
        download: matrix::Download,
        grant: Grant,
        cancel: &Cancellation,
    ) -> Result<Arc<media::Generated>> {
        grant.validate(&download.wire())?;
        let mut transport = self.transport()?;
        let bytes = matrix::download(&download, grant, transport.as_mut(), cancel)?;
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            "image/jpeg"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            return Err(Error::InvalidResponse);
        };
        media::generated(&self.cache, mime, &bytes, None, cancel).map(Arc::new)
    }
    pub fn has_key(&self, provider: Provider, matrix: bool) -> Result<bool> {
        if matrix {
            self.store.has_matrix()
        } else {
            self.store.has(provider)
        }
    }
    pub fn save_key(&self, provider: Provider, matrix: bool, key: &Secret) -> Result<()> {
        if matrix {
            self.store.save_matrix(key)
        } else {
            self.store.save(provider, key)
        }
    }
    pub fn remove_key(&self, provider: Provider, matrix: bool) -> Result<()> {
        if matrix {
            self.store.remove_matrix()
        } else {
            self.store.remove(provider)
        }
    }
}
#[cfg(any(test, debug_assertions))]
struct Fixture {
    root: PathBuf,
}
#[cfg(any(test, debug_assertions))]
impl Transport for Fixture {
    fn send(
        &mut self,
        request: &WireRequest,
        _: &Secret,
        cancel: &Cancellation,
        receive: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<u16> {
        use std::io::Read;
        let stem = match request.operation() {
            Operation::Chat => {
                if request.streaming() {
                    "stream"
                } else {
                    "chat"
                }
            }
            Operation::Images => "image",
            Operation::Models => "models",
            Operation::MatrixGenerate => "matrix",
            Operation::GeneratedDownload => "download",
        };
        let suffix = if request.operation() == Operation::GeneratedDownload {
            "bin"
        } else if request.streaming() {
            "sse"
        } else {
            "json"
        };
        let file = self.root.join(format!(
            "{}-{stem}.{suffix}",
            request.provider().profile().name.to_ascii_lowercase()
        ));
        let metadata = std::fs::symlink_metadata(&file).map_err(|_| Error::InvalidResponse)?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > request.response_limit() as u64
        {
            return Err(Error::Limit);
        }
        let input = std::fs::File::open(&file).map_err(|_| Error::InvalidResponse)?;
        let mut bytes = vec![];
        input
            .take(request.response_limit() as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::InvalidResponse)?;
        if bytes.len() > request.response_limit() {
            return Err(Error::Limit);
        }
        // Read-only local fixtures never open a socket, persist request content,
        // or consult actual credentials. Real provider names describe protocols.
        let mut delay_text = String::new();
        if let Ok(file) = std::fs::File::open(self.root.join("delay-ms.txt")) {
            let _ = file.take(5).read_to_string(&mut delay_text);
        }
        let delay =
            std::time::Duration::from_millis(delay_text.trim().parse::<u64>().unwrap_or(0).min(25));
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(u64::from(request.timeout_seconds()));
        for chunk in bytes.chunks(31) {
            focusview_cloud::check(cancel)?;
            if std::time::Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            receive(chunk)?;
        }
        Ok(200)
    }
}
