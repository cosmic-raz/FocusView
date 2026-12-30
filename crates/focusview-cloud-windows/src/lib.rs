//! No calls at construction/startup. Credentials are accessed only for an
//! explicit settings operation or approved request, under a Rust-only prefix.
use focusview_cloud::{Error, Provider, Result, Secret};
#[cfg(windows)]
mod credentials;
#[cfg(windows)]
mod http;
#[cfg(windows)]
pub use http::{Http, exchange_openrouter_pkce, fetch_github_latest_release};

#[derive(Clone)]
pub struct CredentialStore {
    prefix: String,
}
impl Default for CredentialStore {
    fn default() -> Self {
        Self {
            prefix: "FocusViewRust/CloudAI/".into(),
        }
    }
}
impl CredentialStore {
    /// Disposable test profiles can address only their own Rust namespace.
    pub fn isolated(profile: &str) -> Result<Self> {
        if profile.is_empty()
            || profile.len() > 64
            || !profile
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Credential);
        }
        Ok(Self {
            prefix: format!("FocusViewRust/CloudAI/Test/{profile}/"),
        })
    }
    fn target(&self, provider: Provider) -> String {
        format!("{}{}", self.prefix, provider.profile().name)
    }
    #[cfg(windows)]
    pub fn has(&self, provider: Provider) -> Result<bool> {
        credentials::has(&self.target(provider))
    }
    #[cfg(windows)]
    pub fn read(&self, provider: Provider) -> Result<Option<Secret>> {
        credentials::read(&self.target(provider))
    }
    #[cfg(windows)]
    pub fn save(&self, provider: Provider, secret: &Secret) -> Result<()> {
        credentials::save(&self.target(provider), secret)
    }
    #[cfg(windows)]
    pub fn remove(&self, provider: Provider) -> Result<()> {
        credentials::remove(&self.target(provider))
    }
    #[cfg(windows)]
    pub fn has_matrix(&self) -> Result<bool> {
        credentials::has(&format!("{}Matrix", self.prefix))
    }
    #[cfg(windows)]
    pub fn read_matrix(&self) -> Result<Option<Secret>> {
        credentials::read(&format!("{}Matrix", self.prefix))
    }
    #[cfg(windows)]
    pub fn save_matrix(&self, secret: &Secret) -> Result<()> {
        credentials::save(&format!("{}Matrix", self.prefix), secret)
    }
    #[cfg(windows)]
    pub fn remove_matrix(&self) -> Result<()> {
        credentials::remove(&format!("{}Matrix", self.prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_namespace_cannot_reach_legacy_or_another_profile() {
        let store = CredentialStore::isolated("synthetic-123").unwrap();
        assert_eq!(
            store.target(Provider::OpenAI),
            "FocusViewRust/CloudAI/Test/synthetic-123/OpenAI"
        );
        assert_eq!(
            CredentialStore::default().target(Provider::Gemini),
            "FocusViewRust/CloudAI/Gemini"
        );
        for profile in ["", "../owner", "a/b", "a\\b", "a\0b", "a.b"] {
            assert!(CredentialStore::isolated(profile).is_err());
        }
    }
    #[cfg(windows)]
    #[test]
    fn isolated_windows_credentials_roundtrip_replace_and_remove_without_plaintext_files() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let store = CredentialStore::isolated(&format!("{}-{nonce}", std::process::id())).unwrap();
        struct Cleanup(CredentialStore);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for provider in focusview_cloud::PROVIDERS {
                    let _ = self.0.remove(provider);
                }
                let _ = self.0.remove_matrix();
            }
        }
        let _cleanup = Cleanup(store.clone());
        assert!(!store.has_matrix().unwrap());
        let matrix = Secret::new("synthetic-only-Matrix-token").unwrap();
        store.save_matrix(&matrix).unwrap();
        let reopened =
            CredentialStore::isolated(&format!("{}-{nonce}", std::process::id())).unwrap();
        assert_eq!(
            reopened.read_matrix().unwrap().unwrap().expose(),
            matrix.expose()
        );
        store.remove_matrix().unwrap();
        assert!(store.read_matrix().unwrap().is_none());
        for provider in focusview_cloud::PROVIDERS {
            assert!(!store.has(provider).unwrap());
            assert!(store.read(provider).unwrap().is_none());
            let key = Secret::new("synthetic-only-never-sent-A").unwrap();
            store.save(provider, &key).unwrap();
            assert!(store.has(provider).unwrap());
            assert_eq!(
                store.read(provider).unwrap().unwrap().expose(),
                key.expose()
            );
            let replacement = Secret::new("synthetic-only-never-sent-B").unwrap();
            store.save(provider, &replacement).unwrap();
            assert_eq!(
                store.read(provider).unwrap().unwrap().expose(),
                replacement.expose()
            );
            store.remove(provider).unwrap();
            store.remove(provider).unwrap();
            assert!(!store.has(provider).unwrap());
        }
    }
}
