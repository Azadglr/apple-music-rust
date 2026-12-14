//! HTTP plumbing for the sign-in calls.

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE, USER_AGENT};

use crate::AuthError;

pub const SIGNIN_INIT: &str = "https://idmsa.apple.com/appleauth/auth/signin/init";
pub const SIGNIN_COMPLETE: &str = "https://idmsa.apple.com/appleauth/auth/signin/complete";
pub const VERIFY_CODE: &str =
    "https://idmsa.apple.com/appleauth/auth/verify/trusteddevice/securitycode";

/// Public client id of the Apple Music web player.
const OAUTH_CLIENT: &str = "d0e2e4b7-9d1f-4f1d-9a3a-1f8d0c4b9e11";
/// Widget key the web player sends with auth calls.
const WIDGET_KEY: &str = "d39ba9916b7251055b22c7f910e2ea796ee65e98b2ddecea8f5dde8d9d1a815d";

pub fn client() -> Result<reqwest::Client, AuthError> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT_VALUE)
        .build()
        .map_err(|e| AuthError::Transport(e.to_string()))
}

const USER_AGENT_VALUE: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

pub fn headers() -> Result<HeaderMap, AuthError> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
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
        "X-Apple-OAuth-Client-Id",
        HeaderValue::from_static(OAUTH_CLIENT),
    );
    headers.insert(
        "X-Apple-I-Client-Time",
        HeaderValue::from_static("2026-01-01T00:00:00Z"),
    );
    Ok(headers)
}
