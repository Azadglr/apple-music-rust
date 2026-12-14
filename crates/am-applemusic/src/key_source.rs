//! Key sources for FairPlay decryption.
//!
//! A key source turns an `(adamId, skd://…)` pair into a [`Template`]. Two are
//! implemented:
//!
//! | Source | Context |
//! |---|---|
//! | [`WrapperKeySource`] | HTTP service that performs the FairPlay handshake |
//! | [`EmbeddedKeySource`] | a preshare context baked into the app |
//!
//! The embedded one is a **preset**, not a substitute: it is content-independent, so
//! it is correct only while the service is unavailable. Which source produced a
//! template is recorded in the fetch outcome, so a wrong-sounding result can be
//! traced back.

use std::time::Duration;

use am_fairplay::Template;
use reqwest::Client;

use crate::error::{AppleError, Result};

/// Provides decrypt templates.
#[async_trait::async_trait]
pub trait KeySource: Send + Sync {
    async fn template(&self, adam_id: &str, uri: &str) -> Result<Template>;
    /// Short description for the diagnostics panel.
    fn describe(&self) -> String;
}

/// wrapper/lite style key endpoint.
#[derive(Debug, Clone)]
pub struct WrapperKeySource {
    http: Client,
    base: String,
    timeout: Duration,
}

impl WrapperKeySource {
    pub fn new(base: impl Into<String>, http: Client) -> Self {
        Self {
            http,
            base: base.into().trim_end_matches('/').to_string(),
            timeout: Duration::from_secs(20),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

#[async_trait::async_trait]
impl KeySource for WrapperKeySource {
    async fn template(&self, adam_id: &str, uri: &str) -> Result<Template> {
        let url = format!("{}/key", self.base);
        let response = tokio::time::timeout(
            self.timeout,
            self.http
                .get(&url)
                .query(&[("adamId", adam_id), ("uri", uri)])
                .send(),
        )
        .await
        .map_err(|_| AppleError::KeySource("key request timed out".into()))??;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(AppleError::Rejected { status, body });
        }
        let body = response.text().await?;
        Ok(Template::from_key_json(&body)?)
    }

    fn describe(&self) -> String {
        format!("wrapper {}", self.base)
    }
}

/// Preset context baked into the binary.
#[derive(Debug, Clone)]
pub struct EmbeddedKeySource {
    template: Template,
}

impl EmbeddedKeySource {
    pub fn new(template: Template) -> Self {
        Self { template }
    }

    /// Loads the build-time preset.
    pub fn embedded_binary() -> Result<Self> {
        let template = Template::from_key_json(crate::assets::PREFETCH_TEMPLATE_JSON)?;
        Ok(Self::new(template))
    }
}

#[async_trait::async_trait]
impl KeySource for EmbeddedKeySource {
    async fn template(&self, _adam_id: &str, _uri: &str) -> Result<Template> {
        Ok(self.template.clone())
    }

    fn describe(&self) -> String {
        "embedded preshare context".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn embedded_source_returns_the_preset() {
        let source = EmbeddedKeySource::embedded_binary().expect("preset");
        let a = source
            .template("anything", "skd://x;c23")
            .await
            .expect("template");
        assert_eq!(a.ctx.len(), am_fairplay::CTX_SIZE);
        let b = source
            .template("anything", "skd://x;c23")
            .await
            .expect("template");
        assert_eq!(a.ctx, b.ctx);
    }

    #[test]
    fn wrapper_describes_itself() {
        let http = Client::new();
        let s = WrapperKeySource::new("http://127.0.0.1:12340/", http);
        assert!(s.describe().starts_with("wrapper http://127.0.0.1:12340"));
    }
}
