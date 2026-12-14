//! Apple ID sign-in, kept apart from the catalog client.
//!
//! Apple's web sign-in is SRP-6a over `idmsa.apple.com`: the password never leaves the
//! machine. This crate performs the proof, handles the two-factor step and exchanges the
//! resulting session for an Apple Music `media-user-token`.
//!
//! Nothing here is Apple-official; the parameters and endpoints are the ones the web
//! player uses.

mod http;
mod srp;
mod token;

use serde::Deserialize;
use thiserror::Error;

pub use token::StoreToken;

/// Sign-in failures worth telling apart.
#[derive(Debug, Error)]
pub enum AuthError {
    #[error("credenziali rifiutate")]
    BadCredentials,
    #[error("serve il codice a due fattori")]
    TwoFactorRequired,
    #[error("codice a due fattori errato o scaduto")]
    BadTwoFactorCode,
    #[error("account bloccato o da verificare: {0}")]
    AccountLocked(String),
    #[error("la richiesta è fallita: {0}")]
    Transport(String),
    #[error("risposta inattesa {0}: {1}")]
    Unexpected(u16, String),
}

impl From<reqwest::Error> for AuthError {
    fn from(error: reqwest::Error) -> Self {
        AuthError::Transport(error.to_string())
    }
}

/// A sign-in that has passed the password step and is waiting for a code.
#[derive(Debug, Clone)]
pub struct PendingTwoFactor {
    /// Session id Apple assigned to this attempt.
    pub session_id: String,
    /// Anti-replay token to echo back.
    pub scnt: String,
    /// Where the code can be sent, when Apple offers options.
    pub options: Vec<String>,
}

/// Completed sign-in.
#[derive(Debug, Clone)]
pub struct SignedIn {
    pub media_user_token: String,
    pub storefront: Option<String>,
    pub display_name: Option<String>,
}

/// Client for one Apple ID sign-in attempt.
pub struct SignIn {
    email: String,
    password: String,
    http: reqwest::Client,
    state: Option<srp::Client>,
}

#[derive(Debug, Deserialize)]
struct InitResponse {
    iteration: u32,
    salt: String,
    b: String,
    #[serde(default)]
    c: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
}

impl SignIn {
    pub fn new(email: impl Into<String>, password: impl Into<String>) -> Result<Self, AuthError> {
        Ok(Self {
            email: email.into(),
            password: password.into(),
            http: http::client()?,
            state: None,
        })
    }

    /// Password step: returns either the finished sign-in or the 2FA challenge.
    pub async fn begin(mut self) -> Result<Outcome, AuthError> {
        let client = srp::Client::new(&self.email, &self.password);
        let a = client.public_value();
        let response = self
            .http
            .post(http::SIGNIN_INIT)
            .headers(http::headers()?)
            .json(&serde_json::json!({
                "a": a,
                "accountName": self.email,
                "protocols": ["s2k", "s2k_fo"],
                "hashName": "SHA256",
            }))
            .send()
            .await?;
        let status = response.status().as_u16();
        let body = response.text().await?;
        if status != 200 {
            return Err(interpret(status, &body));
        }
        let init: InitResponse = serde_json::from_str(&body)
            .map_err(|e| AuthError::Unexpected(status, format!("{e}: {body}")))?;
        let salt = decode(&init.salt)?;
        let server_public = decode(&init.b)?;
        let protocol = init.protocol.clone().unwrap_or_else(|| "s2k".into());
        let proof = client.proof(
            &salt,
            &server_public,
            init.iteration,
            &protocol,
            init.c.as_deref(),
        )?;

        self.state = Some(client);
        let response = self
            .http
            .post(http::SIGNIN_COMPLETE)
            .headers(http::headers()?)
            .json(&serde_json::json!({
                "accountName": self.email,
                "c": proof.client_public,
                "m1": proof.client_proof,
                "m2": proof.server_proof,
                "rememberMe": true,
            }))
            .send()
            .await?;
        let status = response.status().as_u16();
        let session_id = header(response.headers(), "x-apple-id-session-id");
        let scnt = header(response.headers(), "scnt");
        let body = response.text().await?;

        match status {
            200 | 201 => Ok(Outcome::Done(self.finish(body).await?)),
            409 => {
                let (session_id, scnt) = (
                    session_id.ok_or(AuthError::TwoFactorRequired)?,
                    scnt.unwrap_or_default(),
                );
                Ok(Outcome::TwoFactor(PendingTwoFactor {
                    session_id,
                    scnt,
                    options: two_factor_options(&body),
                }))
            }
            401 | 400 => Err(AuthError::BadCredentials),
            403 => Err(AuthError::AccountLocked(summary(&body))),
            other => Err(interpret(other, &body)),
        }
    }

    /// Submits the six digit code and finishes the sign-in.
    pub async fn verify(
        self,
        pending: PendingTwoFactor,
        code: &str,
    ) -> Result<SignedIn, AuthError> {
        let response = self
            .http
            .post(http::VERIFY_CODE)
            .headers(http::headers()?)
            .header("X-Apple-ID-Session-Id", &pending.session_id)
            .header("scnt", &pending.scnt)
            .json(&serde_json::json!({ "securityCode": { "code": code } }))
            .send()
            .await?;
        let status = response.status().as_u16();
        let body = response.text().await?;
        match status {
            200 | 201 | 204 => self.finish(body).await,
            400 | 401 => Err(AuthError::BadTwoFactorCode),
            other => Err(interpret(other, &body)),
        }
    }

    /// Turns a successful auth answer into a media-user-token.
    async fn finish(self, body: String) -> Result<SignedIn, AuthError> {
        let value: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        let dsid = value
            .pointer("/dsInfo/dsPersonId")
            .and_then(|v| v.as_str().or_else(|| v.as_i64().map(|_| "")))
            .map(|s| s.to_string())
            .or_else(|| {
                value
                    .pointer("/dsInfo/dsPersonId")
                    .and_then(|v| v.as_i64())
                    .map(|n| n.to_string())
            })
            .ok_or_else(|| AuthError::Unexpected(200, "manca dsPersonId".into()))?;
        let display_name = value
            .pointer("/dsInfo/fullName")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let token = token::exchange(&self.http, &dsid, &self.email).await?;
        Ok(SignedIn {
            media_user_token: token.token,
            storefront: token.storefront,
            display_name,
        })
    }
}

/// Result of the password step.
#[derive(Debug, Clone)]
pub enum Outcome {
    TwoFactor(PendingTwoFactor),
    Done(SignedIn),
}

fn decode(value: &str) -> Result<Vec<u8>, AuthError> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .map_err(|e| AuthError::Unexpected(200, format!("base64: {e}")))
}

fn header(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

fn two_factor_options(body: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    value
        .pointer("/authType")
        .and_then(|v| v.as_str())
        .map(|_| vec!["trusteddevice".to_string()])
        .unwrap_or_else(|| vec!["trusteddevice".to_string()])
}

fn summary(body: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    value
        .pointer("/serviceErrors/0/message")
        .and_then(|v| v.as_str())
        .unwrap_or("verifica richiesta")
        .to_string()
}

fn interpret(status: u16, body: &str) -> AuthError {
    if body.contains("invalid") || status == 401 {
        AuthError::BadCredentials
    } else {
        AuthError::Unexpected(status, summary(body))
    }
}
