//! Exchanges the account session (PET) for an Apple Music `media-user-token`.

use crate::AuthError;

const FAST: &str = "https://auth.itunes.apple.com/auth/v1/native/fast";

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// What the store handed back.
pub struct StoreToken {
    pub token: String,
    pub storefront: Option<String>,
}

/// The store login payload: the PET token goes in the password field.
fn body(email: &str, guid: &str, pet: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<plist version=\"1.0\"><dict>\
<key>appleId</key><string>{}</string>\
<key>createSession</key><true/>\
<key>credentialSource</key><integer>5</integer>\
<key>deviceOffersCheck</key><string>true</string>\
<key>guid</key><string>{}</string>\
<key>isSilentAuthentication</key><false/>\
<key>password</key><string>{}</string>\
<key>passwordSettings</key><dict><key>free</key><string>always</string>\
<key>paid</key><string>always</string></dict>\
<key>rmp</key><string>0</string>\
</dict></plist>",
        escape(email),
        escape(guid),
        escape(pet)
    )
}

/// Reads a `<key>name</key>` string out of a plist answer.
fn field(text: &str, key: &str) -> Option<String> {
    let marker = format!("<key>{key}</key>");
    let rest = text.split(&marker).nth(1)?;
    let start = rest.find("<string>")? + 8;
    let end = rest[start..].find("</string>")? + start;
    let value = rest[start..end].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Performs the store login and pulls the media token out of the answer.
pub async fn exchange(
    http: &reqwest::Client,
    email: &str,
    guid: &str,
    pet: &str,
    state: &crate::adi::State,
    now: u64,
) -> Result<StoreToken, AuthError> {
    let mut request = reqwest::header::HeaderMap::new();
    {
        use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE, USER_AGENT};
        request.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-apple-plist"));
        request.insert(ACCEPT, HeaderValue::from_static("*/*"));
        request.insert(USER_AGENT, HeaderValue::from_static("iCloud/7.4"));
        request.insert(
            "X-Apple-Client-Application",
            HeaderValue::from_static("com.apple.AMPLibraryAgent"),
        );
        let put = |map: &mut reqwest::header::HeaderMap, name: &'static str, value: String| {
            if let Ok(value) = HeaderValue::from_str(&value) {
                map.insert(name, value);
            }
        };
        put(&mut request, "X-Apple-I-MD", crate::adi::otp_header(state, now)?);
        put(&mut request, "X-Apple-I-MD-M", crate::adi::machine_header(state));
        if let Some(value) = state.routing_info.clone().filter(|v| !v.is_empty()) {
            put(&mut request, "X-Apple-I-MD-RINFO", value);
        }
        if let Some(value) = state.local_user_hash.clone().filter(|v| !v.is_empty()) {
            put(&mut request, "X-Apple-I-MD-LU", value);
        }
        if let Some(value) = state.device_id.clone().filter(|v| !v.is_empty()) {
            put(&mut request, "X-Mme-Device-Id", value);
        }
        put(&mut request, "X-Apple-I-Client-Time", utc_stamp(now));
        put(&mut request, "X-Apple-I-TimeZone", "UTC".into());
        put(&mut request, "X-Apple-Locale", "en_US".into());
        put(&mut request, "X-Apple-Tz", "0".into());
    }

    let payload = body(email, guid, pet);
    // Apple only accepts the store login when it carries a SAP signature.
    let signature = {
        const CERT: &str = "https://s.mzstatic.com/sap/setupCert.plist";
        const SETUP: &str = "https://fpinit.itunes.apple.com/v1/signSapSetup/legacy";
        let session = crate::sap::open(http, CERT, SETUP).await?;
        session.sign(payload.as_bytes())?
    };
    {
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&signature);
        if let Ok(value) = reqwest::header::HeaderValue::from_str(&encoded) {
            request.insert("X-Apple-ActionSignature", value);
        }
    }
    let response = http
        .post(FAST)
        .headers(request)
        .body(payload)
        .send()
        .await?;
    let status = response.status().as_u16();
    let text = response.text().await?;
    if status != 200 {
        return Err(AuthError::Unexpected(
            status,
            format!("store: {}", text.chars().take(160).collect::<String>()),
        ));
    }
    let token = field(&text, "media-user-token")
        .or_else(|| field(&text, "mediaUserToken"))
        .or_else(|| field(&text, "music-user-token"))
        .or_else(|| field(&text, "passwordToken"))
        .ok_or_else(|| {
            AuthError::Unexpected(
                200,
                format!("store senza token: {}", text.chars().take(200).collect::<String>()),
            )
        })?;
    Ok(StoreToken {
        token,
        storefront: field(&text, "storefront"),
    })
}

fn utc_stamp(seconds: u64) -> String {
    let days = seconds / 86_400;
    let rest = seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}
