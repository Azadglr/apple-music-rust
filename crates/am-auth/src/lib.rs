//! Apple ID sign-in, kept apart from the catalog client.
//!
//! Apple's web sign-in is SRP-6a over `idmsa.apple.com`: the password never leaves the
//! machine. This crate performs the proof, handles the two-factor step and exchanges the
//! resulting session for an Apple Music `media-user-token`.
//!
//! Nothing here is Apple-official; the parameters and endpoints are the ones the web
//! player uses.

mod fastauth;
mod http;
pub mod sap;
mod sap_tables;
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

#[allow(dead_code)]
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

    /// Password step against the iTunes endpoint the Windows client uses.
    ///
    /// `idmsa.apple.com` answers 503 to a client without anisette; this endpoint does not.
    pub async fn begin(mut self) -> Result<Outcome, AuthError> {
        let guid = uuid::Uuid::new_v4()
            .to_string()
            .to_uppercase()
            .replace('-', "");
        let body = fastauth::payload(&self.email, &self.password, &guid);
        let response = self
            .http
            .post(fastauth::URL)
            .headers(fastauth::headers()?)
            .body(body.clone())
            .send()
            .await?;
        let status = response.status().as_u16();
        // The SAP retry is tied to this attempt: echo the session headers back.
        let attempt_session = header(response.headers(), "x-apple-id-session-id");
        let attempt_scnt = header(response.headers(), "scnt");
        let bytes = response.bytes().await?;
        if status != 200 {
            return Err(interpret(status, &String::from_utf8_lossy(&bytes)));
        }
        let mut answer = fastauth::Answer::parse(&bytes)?;
        // Apple wants this device registered first: run the SAP handshake and retry the
        // very same body with its signature in the header.
        if answer.action().is_some_and(|action| action.contains("SP")) {
            answer = self
                .register_device(
                    body.as_bytes(),
                    attempt_session.clone(),
                    attempt_scnt.clone(),
                )
                .await?;
        }
        if answer.allowed() && answer.dsid().is_some() {
            let dsid = answer.dsid().unwrap_or_default();
            let signed = self.finish_with_dsid(dsid, answer.display_name()).await?;
            return Ok(Outcome::Done(signed));
        }
        if let Some(action) = answer.action() {
            return Ok(Outcome::NeedsSetup(action));
        }
        if answer.needs_two_factor() {
            let pending = PendingTwoFactor {
                session_id: answer.session_id().unwrap_or_default(),
                scnt: answer.scnt().unwrap_or_default(),
                options: vec!["trusteddevice".into()],
            };
            self.state = None;
            return Ok(Outcome::TwoFactor(pending));
        }
        Err(AuthError::BadCredentials)
    }

    /// SAP setup, then the retried sign-in carrying the signature.
    async fn register_device(
        &self,
        body: &[u8],
        session_id: Option<String>,
        scnt: Option<String>,
    ) -> Result<fastauth::Answer, AuthError> {
        const CERT: &str = "https://s.mzstatic.com/sap/setupCert.plist";
        const SETUP: &str = "https://fpinit.itunes.apple.com/v1/signSapSetup/legacy";
        let session = sap::open(&self.http, CERT, SETUP).await?;
        let signature = session.sign(body)?;
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&signature);
        let mut request = self
            .http
            .post(fastauth::URL)
            .headers(fastauth::headers()?)
            .header("X-Apple-ActionSignature", encoded)
            .header("X-Apple-Client-Application", "com.apple.AMPLibraryAgent")
            .body(body.to_vec());
        if let Some(value) = session_id {
            request = request.header("X-Apple-ID-Session-Id", value);
        }
        if let Some(value) = scnt {
            request = request.header("scnt", value);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await?;
        if status != 200 {
            return Err(interpret(status, &String::from_utf8_lossy(&bytes)));
        }
        fastauth::Answer::parse(&bytes)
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
    async fn finish_with_dsid(
        self,
        dsid: String,
        display_name: Option<String>,
    ) -> Result<SignedIn, AuthError> {
        let token = token::exchange(&self.http, &dsid, &self.email).await?;
        Ok(SignedIn {
            media_user_token: token.token,
            storefront: token.storefront,
            display_name,
        })
    }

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
    /// Apple wants the device-setup handshake before it will finish.
    NeedsSetup(String),
    Done(SignedIn),
}

#[allow(dead_code)]
fn decode(value: &str) -> Result<Vec<u8>, AuthError> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .map_err(|e| AuthError::Unexpected(200, format!("base64: {e}")))
}

#[allow(dead_code)]
fn header(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

#[allow(dead_code)]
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
