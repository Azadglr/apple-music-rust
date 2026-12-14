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
    /// Whether one context is reused for every key uri.
    ///
    /// The preset is content-independent, so it only holds where Apple uses the
    /// preshare key; a real key service answers per track.
    fn content_independent(&self) -> bool {
        false
    }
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
        // Two shapes exist: a `/key` endpoint (wrapper-lite / manager) and the bare root
        // of the native wrapper's key port. Try both.
        let mut last = AppleError::KeySource("no key endpoint answered".into());
        for suffix in ["/key", "/"] {
            let url = format!("{}{suffix}", self.base);
            let response = match tokio::time::timeout(
                self.timeout,
                self.http
                    .get(&url)
                    .query(&[("adamId", adam_id), ("uri", uri)])
                    .send(),
            )
            .await
            {
                Err(_) => {
                    last = AppleError::KeySource("key request timed out".into());
                    continue;
                }
                Ok(Err(e)) => {
                    last = AppleError::from(e);
                    continue;
                }
                Ok(Ok(response)) => response,
            };
            if !response.status().is_success() {
                let status = response.status().as_u16();
                let body = response.text().await.unwrap_or_default();
                last = AppleError::Rejected { status, body };
                continue;
            }
            let body = response.text().await?;
            return Ok(Template::from_key_json(&body)?);
        }
        Err(last)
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

    fn content_independent(&self) -> bool {
        true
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
