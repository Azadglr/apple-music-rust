//! Content-key acquisition for FairPlay Streaming.
//!
//! A key source turns `(adamId, skd://…)` into the AES content key and IV returned by
//! Apple's FPS endpoint. There is one implementation: [`FpsKeySource`], which builds
//! the SPC, signs the store request with SAP and unwraps the CKC.

use std::path::PathBuf;

use reqwest::Client;

use crate::error::{AppleError, Result};
use crate::session::SessionStore;

pub use am_auth::fps::ContentKey;

/// Provides FairPlay content keys.
#[async_trait::async_trait]
pub trait KeySource: Send + Sync {
    async fn key(&self, adam_id: &str, uri: &str) -> Result<ContentKey>;
    /// Short description for the diagnostics panel.
    fn describe(&self) -> String;
}

/// Native FairPlay Streaming key source.
///
/// The store session lives in `session.json`; reading it on each request means a new
/// sign-in takes effect without rebuilding the services. The certificate bundle is
/// cached next to the session.
pub struct FpsKeySource {
    http: Client,
    store_device: am_auth::adi::State,
    windows_device: Option<am_auth::adi::State>,
    session: SessionStore,
    cert_path: PathBuf,
    cert: tokio::sync::OnceCell<Vec<u8>>,
}

impl FpsKeySource {
    pub fn new(
        http: Client,
        store_device: am_auth::adi::State,
        session: SessionStore,
        cert_path: PathBuf,
    ) -> Self {
        Self {
            http,
            store_device,
            windows_device: None,
            session,
            cert_path,
            cert: tokio::sync::OnceCell::new(),
        }
    }

    /// Adds the Windows GrandSlam ADI state used by sessions minted through the
    /// Windows fast Store login.
    pub fn with_windows_device(mut self, device: am_auth::adi::State) -> Self {
        self.windows_device = Some(device);
        self
    }

    async fn certificate(&self) -> Result<Vec<u8>> {
        let cached = self
            .cert
            .get_or_try_init(|| async {
                if let Ok(bytes) = std::fs::read(&self.cert_path) {
                    if !bytes.is_empty() {
                        return Ok::<Vec<u8>, AppleError>(bytes);
                    }
                }
                let bytes = am_auth::fps::fetch_certificate(&self.http)
                    .await
                    .map_err(|error| AppleError::KeySource(error.to_string()))?;
                if let Some(parent) = self.cert_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&self.cert_path, &bytes);
                Ok(bytes)
            })
            .await?;
        Ok(cached.clone())
    }
}

#[async_trait::async_trait]
impl KeySource for FpsKeySource {
    async fn key(&self, adam_id: &str, uri: &str) -> Result<ContentKey> {
        let session = self
            .session
            .load()
            .ok_or_else(|| AppleError::KeySource("nessuna sessione salvata: accedi".into()))?;
        let store = session.store.as_ref().ok_or_else(|| {
            AppleError::KeySource("sessione store assente: accedi con email e password".into())
        })?;
        let cert = self.certificate().await?;
        am_auth::fps::fetch_content_key(
            &self.http,
            &self.store_device,
            self.windows_device.as_ref(),
            store,
            &cert,
            adam_id,
            uri,
        )
        .await
        .map_err(|error| AppleError::KeySource(error.to_string()))
    }

    fn describe(&self) -> String {
        "FairPlay nativo (SPC/CKC)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_source_describes_itself() {
        let source = FpsKeySource::new(
            Client::new(),
            am_auth::adi::State {
                profile_data: Vec::new(),
                secondary: Vec::new(),
                encrypted_seed: Vec::new(),
                routing_info: None,
                local_user_hash: None,
                device_id: None,
                guid: None,
                user_agent: None,
            },
            SessionStore::new(PathBuf::from("missing.json")),
            PathBuf::from("cert.der"),
        );
        assert!(source.describe().contains("FairPlay"));
    }
}
