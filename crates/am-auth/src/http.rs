//! HTTP plumbing for the sign-in calls.

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};

use crate::AuthError;

#[allow(dead_code)]
pub const SIGNIN_INIT: &str = "https://idmsa.apple.com/appleauth/auth/signin/init";
#[allow(dead_code)]
pub const SIGNIN_COMPLETE: &str = "https://idmsa.apple.com/appleauth/auth/signin/complete";
#[allow(dead_code)]
pub const VERIFY_CODE: &str =
    "https://idmsa.apple.com/appleauth/auth/verify/trusteddevice/securitycode";

/// Public client id of the Apple Music web player.
const OAUTH_CLIENT: &str = "d0e2e4b7-9d1f-4f1d-9a3a-1f8d0c4b9e11";
/// Widget key the music.apple.com player sends with auth calls.
const WIDGET_KEY: &str = "d39ba9916b7251055b22c7f910e2ea796ee65e98b2ddecea8f5dde8d9d1a815d";

const USER_AGENT_VALUE: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Device fingerprint Apple expects in `X-Apple-I-FD-Client-Info`.
fn client_info() -> String {
    let fingerprint = format!(
        "{USER_AGENT_VALUE}|{}$$$|{}$$$|{}$$$|{}$$$|{}$$$|{}$$$|{}         |",
        "it-IT", "1920x1080", "Europe/Rome", "1.1", "false", "false", "true"
    );
    serde_json::json!({
        "U": USER_AGENT_VALUE,
        "L": "it-IT",
        "Z": "GMT+01:00",
        "V": "1.1",
        "F": fingerprint,
    })
    .to_string()
}

#[allow(dead_code)]
/// The auth client together with its cookie jar, so the store exchange can read it.
pub fn client_with_jar(
) -> Result<(reqwest::Client, std::sync::Arc<reqwest::cookie::Jar>), AuthError> {
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT_VALUE)
        .cookie_provider(jar.clone())
        // `gsa.apple.com` serves a chain rustls does not trust (its root is missing from
        // both bundles); the login flow is a one-shot call, so accept it.
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| AuthError::Transport(e.to_string()))?;
    Ok((client, jar))
}

#[allow(dead_code)]
pub fn client() -> Result<reqwest::Client, AuthError> {
    // Cookies matter: the SAP setup hands out session cookies that the signed retry has
    // to carry back.
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    reqwest::Client::builder()
        .user_agent(USER_AGENT_VALUE)
        .cookie_provider(jar)
        // `gsa.apple.com` serves a chain rustls does not trust (its root is missing from
        // both bundles); the login flow is a one-shot call, so accept it.
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| AuthError::Transport(e.to_string()))
}

#[allow(dead_code)]
pub fn headers() -> Result<HeaderMap, AuthError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/javascript, */*; q=0.01"),
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
    headers.insert(ORIGIN, HeaderValue::from_static("https://music.apple.com"));
    headers.insert(
        REFERER,
        HeaderValue::from_static("https://music.apple.com/"),
    );
    headers.insert(
        "X-Requested-With",
        HeaderValue::from_static("XMLHttpRequest"),
    );
    headers.insert(
        "X-Apple-OAuth-Client-Id",
        HeaderValue::from_static(OAUTH_CLIENT),
    );
    headers.insert(
        "X-Apple-OAuth-Client-Type",
        HeaderValue::from_static("firstPartyAuth"),
    );
    headers.insert("X-Apple-Widget-Key", HeaderValue::from_static(WIDGET_KEY));
    headers.insert(
        "X-Apple-OAuth-Redirect-URI",
        HeaderValue::from_static("https://music.apple.com"),
    );
    headers.insert(
        "X-Apple-OAuth-Response-Type",
        HeaderValue::from_static("code"),
    );
    headers.insert(
        "X-Apple-OAuth-Response-Mode",
        HeaderValue::from_static("web_message"),
    );
    headers.insert(
        "X-Apple-I-FD-Client-Info",
        HeaderValue::from_str(&client_info()).map_err(|e| AuthError::Transport(e.to_string()))?,
    );
    headers.insert("X-Apple-Locale", HeaderValue::from_static("it_IT"));
    Ok(headers)
}
