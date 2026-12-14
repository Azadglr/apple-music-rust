//! Exchanges the account session (PET) for an Apple Music `media-user-token`.

use crate::AuthError;

use reqwest::cookie::CookieStore as _;

const FAST: &str = "https://auth.itunes.apple.com/auth/v1/native";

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

/// The store login payload used by the Store channel itself.
///
/// It differs from the app login: `attempt`/`why` select the store session, and the
/// password goes in clear because the request is signed with SAP.
fn body(email: &str, password: &str, guid: &str) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n",
    );
    fn entry(out: &mut String, key: &str, value: &str, tag: &str) {
        out.push_str(&format!("\t<key>{key}</key>\n\t<{tag}>{value}</{tag}>\n"));
    }
    entry(&mut out, "attempt", "1", "string");
    entry(&mut out, "appleId", &escape(email), "string");
    entry(&mut out, "createSession", "true", "string");
    entry(&mut out, "guid", &escape(guid), "string");
    entry(&mut out, "password", &escape(password), "string");
    entry(&mut out, "rmp", "0", "string");
    entry(&mut out, "why", "signIn", "string");
    out.push_str("</dict>\n</plist>\n");
    out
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


/// Reads a value from the store bag, which arrives as JSON.
fn bag_value(text: &str, key: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let bag = value.get("urlBag").unwrap_or(&value);
    let found = bag.get(key)?;
    match found {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The `X-Apple-Store-Front` string, built from the store URL bag.
async fn storefront_of(http: &reqwest::Client) -> Option<String> {
    let response = http
        .get("https://init.itunes.apple.com/bag.xml?ix=6&format=json&locale=it-IT")
        .send()
        .await
        .ok()?;
    let text = response.text().await.ok()?;
    let id = bag_value(&text, "storeFrontId")?;
    let suffix = bag_value(&text, "storefront-header-suffix").unwrap_or_default();
    Some(format!("{id}{suffix}"))
}

/// Reads a value out of either a JSON or a plist answer.
fn any_field(text: &str, key: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        fn walk(value: &serde_json::Value, key: &str) -> Option<String> {
            match value {
                serde_json::Value::Object(map) => {
                    if let Some(found) = map.get(key) {
                        if let Some(text) = found.as_str() {
                            return Some(text.to_string());
                        }
                        if let Some(number) = found.as_i64() {
                            return Some(number.to_string());
                        }
                    }
                    map.values().find_map(|child| walk(child, key))
                }
                serde_json::Value::Array(items) => items.iter().find_map(|child| walk(child, key)),
                _ => None,
            }
        }
        if let Some(found) = walk(&value, key) {
            return Some(found);
        }
    }
    field(text, key)
}

/// Performs the store login and pulls the media token out of the answer.
#[allow(clippy::too_many_arguments)]
pub async fn exchange(
    http: &reqwest::Client,
    email: &str,
    guid: &str,
    pet: &str,
    dsid: &str,
    assertion: &str,
    state: &crate::adi::State,
    store: &crate::adi::State,
    now: u64,
) -> Result<StoreToken, AuthError> {
    exchange_inner(http, None, email, guid, pet, dsid, assertion, state, store, now).await
}

/// Jar-aware variant: the session cookies are sent explicitly on the play channel.
#[allow(clippy::too_many_arguments)]
pub async fn exchange_with_jar(
    http: &reqwest::Client,
    jar: &reqwest::cookie::Jar,
    email: &str,
    guid: &str,
    pet: &str,
    dsid: &str,
    assertion: &str,
    state: &crate::adi::State,
    store: &crate::adi::State,
    now: u64,
) -> Result<StoreToken, AuthError> {
    exchange_inner(http, Some(jar), email, guid, pet, dsid, assertion, state, store, now).await
}

#[allow(clippy::too_many_arguments)]
async fn exchange_inner(
    http: &reqwest::Client,
    jar: Option<&reqwest::cookie::Jar>,
    email: &str,
    guid: &str,
    pet: &str,
    dsid: &str,
    assertion: &str,
    state: &crate::adi::State,
    store: &crate::adi::State,
    now: u64,
) -> Result<StoreToken, AuthError> {
    // The store channel speaks only through the store device: same guid, same AMD,
    // same storefront. Mixing the Windows anisette here mints a token Apple will not
    // accept on createMusicToken.
    let storefront = storefront_of(http).await;
    let mut request = reqwest::header::HeaderMap::new();
    {
        use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE, USER_AGENT};
        request.insert(CONTENT_TYPE, HeaderValue::from_static("application/x-apple-plist"));
        request.insert(ACCEPT, HeaderValue::from_static("*/*"));
        request.insert(
            "Accept-Language",
            HeaderValue::from_static("en-US"),
        );
        let agent = store
            .user_agent
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| {
                "Music/6.0 Android/14 model/Pixel 8 Pro build/UQ1A.240205.004 (dt:66)".to_string()
            });
        if let Ok(value) = HeaderValue::from_str(&agent) {
            request.insert(USER_AGENT, value);
        }
        let put = |map: &mut reqwest::header::HeaderMap, name: &'static str, value: String| {
            if let Ok(value) = HeaderValue::from_str(&value) {
                map.insert(name, value);
            }
        };
        if let Some(value) = storefront.clone() {
            put(&mut request, "X-Apple-Store-Front", value);
        }
        put(&mut request, "X-Apple-AMD", crate::adi::otp_header(store, now)?);
        put(&mut request, "X-Apple-AMD-M", crate::adi::machine_header(store));
    }

    let payload = body(email, pet, guid);
    // Apple only accepts the store login when it carries a SAP signature.
    if std::env::var_os("AM_NO_SAP").is_none() {
        let signature = {
            const CERT: &str = "https://s.mzstatic.com/sap/setupCert.plist";
            const SETUP: &str = "https://fpinit.itunes.apple.com/v1/signSapSetup/legacy";
            let session = crate::sap::open(http, CERT, SETUP).await?;
            session.sign(payload.as_bytes())?
        };
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&signature);
        if let Ok(value) = reqwest::header::HeaderValue::from_str(&encoded) {
            request.insert("X-Apple-ActionSignature", value);
        }
    }
    if let Some(target) = std::env::var_os("AM_DEBUG_AUTH") {
        let mut path = std::path::PathBuf::from(&target);
        path.set_extension("store");
        let mut listing = String::new();
        for (name, value) in &request {
            listing.push_str(&format!("{name}: {}\n", value.to_str().unwrap_or("?")));
        }
        listing.push_str("\n--- corpo ---\n");
        let redacted = hide_password(&payload);
        listing.push_str(&redacted);
        let _ = std::fs::write(path, listing);
    }
    let response = http
        .post(FAST)
        .headers(request)
        .body(payload)
        .send()
        .await?;
    let status = response.status().as_u16();
    let response_headers = response.headers().clone();
    let response_storefront = response
        .headers()
        .get("x-set-apple-store-front")
        .or_else(|| response.headers().get("x-apple-store-front"))
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let text = response.text().await?;
    if let Some(target) = std::env::var_os("AM_DEBUG_AUTH") {
        let mut path = std::path::PathBuf::from(&target);
        path.set_extension("store-resp");
        let mut dump = String::new();
        for (name, value) in headers_of(&response_headers) {
            dump.push_str(&format!("{name}: {value}\n"));
        }
        dump.push_str("\n--- corpo ---\n");
        dump.push_str(&text);
        let _ = std::fs::write(path, dump);
    }
    if status != 200 {
        return Err(AuthError::Unexpected(
            status,
            format!("store: {}", text.chars().take(160).collect::<String>()),
        ));
    }
    let account_dsid = any_field(&text, "dsPersonId");
    let token = any_field(&text, "media-user-token")
        .or_else(|| field(&text, "mediaUserToken"))
        .or_else(|| field(&text, "music-user-token"))
        .or_else(|| any_field(&text, "passwordToken"))
        .ok_or_else(|| {
            let reason = any_field(&text, "customerMessage")
                .or_else(|| field(&text, "message"))
                .unwrap_or_else(|| text.chars().take(160).collect::<String>());
            AuthError::Unexpected(200, format!("store senza token: {reason}"))
        })?;
    let response_storefront = response_storefront
        .or_else(|| any_field(&text, "storefront"))
        .or(storefront.clone());
    // The token above is the store password token; Apple Music needs the media token.
    let media = media_token(
        http,
        jar,
        guid,
        &token,
        account_dsid.as_deref().unwrap_or(dsid),
        assertion,
        response_storefront.as_deref(),
        state,
        store,
        now,
    )
    .await?;
    Ok(StoreToken {
        token: media,
        storefront,
    })
}

const CREATE_MUSIC_TOKEN: &str =
    "https://play.itunes.apple.com/WebObjects/MZPlay.woa/wa/createMusicToken";

/// Exchanges the store session for the Apple Music `media-user-token`.
#[allow(clippy::too_many_arguments)]
async fn media_token(
    http: &reqwest::Client,
    jar: Option<&reqwest::cookie::Jar>,
    guid: &str,
    password_token: &str,
    dsid: &str,
    assertion: &str,
    storefront: Option<&str>,
    _state: &crate::adi::State,
    store: &crate::adi::State,
    now: u64,
) -> Result<String, AuthError> {
    // The password token is bound to the guid used at login.
    let play_guid = guid.to_string();
    let body = format!(
        "{{\"guid\":\"{}\",\"assertion\":\"{}\",\"tcc-acceptance-date\":\"{}\"}}",
        escape(&play_guid),
        escape(assertion),
        now * 1000
    );
    let mut request = reqwest::header::HeaderMap::new();
    {
        use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE};
        request.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=UTF-8"),
        );
        request.insert(ACCEPT, HeaderValue::from_static("application/json"));
        request.insert(
            "X-Apple-Requesting-Bundle-Id",
            HeaderValue::from_static("com.apple.android.music"),
        );
        request.insert(
            "X-Apple-Requesting-Bundle-Version",
            HeaderValue::from_static("Music/6.0 Android/14 model/Pixel 8 build/1447 (dt:66)"),
        );
        let put = |map: &mut reqwest::header::HeaderMap, name: &'static str, value: String| {
            if let Ok(value) = HeaderValue::from_str(&value) {
                map.insert(name, value);
            }
        };
        put(&mut request, "X-Dsid", dsid.to_string());
        put(&mut request, "X-Token", password_token.to_string());
        if let Some(value) = storefront {
            put(&mut request, "X-Apple-Store-Front", value.to_string());
        }
        put(&mut request, "X-Apple-AMD", crate::adi::otp_header(store, now)?);
        put(&mut request, "X-Apple-AMD-M", crate::adi::machine_header(store));
        put(&mut request, "Accept-Language", "en-US".into());
        let agent = store
            .user_agent
            .clone()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "Music/6.0 Android/14 model/Pixel 8 Pro build/UQ1A.240205.004 (dt:66)".into());
        put(&mut request, "User-Agent", agent);
    }
    if let Some(jar) = jar {
        if let Ok(url) = reqwest::Url::parse(CREATE_MUSIC_TOKEN) {
            if let Some(cookie) = jar.cookies(&url) {
                request.insert(reqwest::header::COOKIE, cookie);
            }
        }
    }
    if let Some(target) = std::env::var_os("AM_DEBUG_AUTH") {
        let mut path = std::path::PathBuf::from(&target);
        path.set_extension("playreq");
        let mut dump = String::new();
        for (name, value) in &request {
            let value = value.to_str().unwrap_or("?");
            if name.as_str().eq_ignore_ascii_case("cookie") {
                let names: Vec<&str> = value
                    .split(';')
                    .filter_map(|part| part.split('=').next())
                    .map(|part| part.trim())
                    .collect();
                dump.push_str(&format!("{name}: <cookie {}>\n", names.join(",")));
            } else {
                dump.push_str(&format!("{name}: {value}\n"));
            }
        }
        dump.push_str("\n--- corpo ---\n");
        dump.push_str(&body);
        let _ = std::fs::write(path, dump);
    }
    let response = http
        .post(CREATE_MUSIC_TOKEN)
        .headers(request)
        .body(body)
        .send()
        .await?;
    let status = response.status().as_u16();
    let text = response.text().await?;
    if status != 200 {
        return Err(AuthError::Unexpected(
            status,
            format!("createMusicToken: {}", text.chars().take(160).collect::<String>()),
        ));
    }
    let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    value
        .get("token")
        .and_then(|token| token.as_str())
        .map(|token| token.to_string())
        .or_else(|| {
            value
                .as_object()?
                .iter()
                .find(|(key, item)| key.ends_with("_token") && item.is_string())
                .and_then(|(_, item)| item.as_str())
                .map(|token| token.to_string())
        })
        .ok_or_else(|| {
            AuthError::Unexpected(
                200,
                format!("createMusicToken senza token: {}", text.chars().take(160).collect::<String>()),
            )
        })
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

/// Runs only the `createMusicToken` step, for diagnostics.
#[allow(clippy::too_many_arguments)]
pub async fn media_token_for(
    http: &reqwest::Client,
    guid: &str,
    password_token: &str,
    dsid: &str,
    assertion: &str,
    storefront: Option<&str>,
    state: &crate::adi::State,
    store: &crate::adi::State,
    now: u64,
) -> Result<String, AuthError> {
    media_token(
        http,
        None,
        guid,
        password_token,
        dsid,
        assertion,
        storefront,
        state,
        store,
        now,
    )
    .await
}

fn headers_of(headers: &reqwest::header::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                value.to_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

/// Replaces the password value before it reaches a trace file.
fn hide_password(payload: &str) -> String {
    let Some(start) = payload.find("<key>password</key>") else {
        return payload.to_string();
    };
    let value_start = match payload[start..].find("<string>") {
        Some(offset) => start + offset + "<string>".len(),
        None => return payload.to_string(),
    };
    let value_end = match payload[value_start..].find("</string>") {
        Some(offset) => value_start + offset,
        None => return payload.to_string(),
    };
    format!(
        "{}***{}",
        &payload[..value_start],
        &payload[value_end..]
    )
}

/// Gets a media token using a stored store session (`hiro/store.json`), as a fallback
/// when the store channel refuses to mint a fresh password token.
#[allow(clippy::too_many_arguments)]
pub async fn media_from_store_session(
    http: &reqwest::Client,
    jar: &reqwest::cookie::Jar,
    session_json: &str,
    assertion: &str,
    state: &crate::adi::State,
    store: &crate::adi::State,
    now: u64,
) -> Result<StoreToken, AuthError> {
    let value: serde_json::Value =
        serde_json::from_str(session_json).map_err(|error| AuthError::Unexpected(200, error.to_string()))?;
    let account = value.get("account").cloned().unwrap_or_default();
    let password_token = value
        .get("passwordToken")
        .and_then(|item| item.as_str())
        .or_else(|| account.get("passwordToken").and_then(|item| item.as_str()))
        .ok_or_else(|| AuthError::Unexpected(200, "store.json senza passwordToken".into()))?
        .to_string();
    let dsid = account
        .get("dsPersonId")
        .and_then(|item| item.as_str().map(|text| text.to_string()).or_else(|| item.as_i64().map(|n| n.to_string())))
        .or_else(|| value.get("dsid").and_then(|item| item.as_str().map(|text| text.to_string())))
        .ok_or_else(|| AuthError::Unexpected(200, "store.json senza dsid".into()))?;
    let guid = value
        .get("guid")
        .and_then(|item| item.as_str())
        .ok_or_else(|| AuthError::Unexpected(200, "store.json senza guid".into()))?
        .to_string();
    let storefront = value
        .get("storefront")
        .and_then(|item| item.as_str())
        .map(|text| text.to_string());

    if let Some(cookies) = value.get("cookies").and_then(|item| item.as_array()) {
        for cookie in cookies {
            let (Some(name), Some(content), Some(domain)) = (
                cookie.get("name").and_then(|item| item.as_str()),
                cookie.get("value").and_then(|item| item.as_str()),
                cookie.get("domain").and_then(|item| item.as_str()),
            ) else {
                continue;
            };
            let path = cookie.get("path").and_then(|item| item.as_str()).unwrap_or("/");
            let pair = format!("{name}={content}; Domain={domain}; Path={path}");
            if let Ok(url) = reqwest::Url::parse("https://play.itunes.apple.com/") {
                jar.add_cookie_str(&pair, &url);
            }
        }
    }

    let media = media_token(
        http,
        Some(jar),
        &guid,
        &password_token,
        &dsid,
        assertion,
        storefront.as_deref(),
        state,
        store,
        now,
    )
    .await?;
    Ok(StoreToken {
        token: media,
        storefront,
    })
}
