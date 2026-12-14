//! Exchanges an authenticated Apple ID session for an Apple Music `media-user-token`.

use serde::Deserialize;

use crate::AuthError;

const STORE_AUTH: &str = "https://buy.itunes.apple.com/account/web/auth";

#[derive(Debug, Deserialize)]
struct StoreAuth {
    #[serde(rename = "dsPersonId")]
    ds_person_id: Option<String>,
}

/// What the store handed back.
pub struct StoreToken {
    pub token: String,
    pub storefront: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MediaToken {
    #[serde(rename = "mediaUserToken", alias = "music-user-token")]
    token: Option<String>,
}

/// Requests a media-user-token for `dsid`.
pub async fn exchange(
    http: &reqwest::Client,
    dsid: &str,
    _email: &str,
) -> Result<StoreToken, AuthError> {
    let guid = uuid::Uuid::new_v4().to_string().to_uppercase();
    let auth: StoreAuth = http
        .post(STORE_AUTH)
        .query(&[("guid", guid.as_str())])
        .header("Content-Type", "application/x-www-form-urlencoded")
        .form(&[("dsPersonId", dsid), ("guid", guid.as_str())])
        .send()
        .await?
        .json()
        .await
        .map_err(|e| AuthError::Unexpected(200, format!("store auth: {e}")))?;
    let dsid = auth.ds_person_id.unwrap_or_else(|| dsid.to_string());

    let response = http
        .post(format!(
            "https://buy.itunes.apple.com/WebObjects/MZFinance.woa/wa/\
             fetchMusicToken?dsid={dsid}"
        ))
        .send()
        .await?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    if status != 200 && !body.contains("mediaUserToken") {
        return Err(AuthError::Unexpected(
            status,
            format!("token: {}", body.chars().take(160).collect::<String>()),
        ));
    }
    let parsed: MediaToken = serde_json::from_str(&body)
        .map_err(|e| AuthError::Unexpected(status, format!("{e}: {body}")))?;
    let token = parsed
        .token
        .ok_or_else(|| AuthError::Unexpected(status, "nessun media-user-token".into()))?;
    Ok(StoreToken {
        token,
        storefront: None,
    })
}
