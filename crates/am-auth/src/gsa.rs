//! GrandSlam SRP sign-in, the flow the Windows client uses.
//!
//! `o=init` carries the SRP public value and yields salt/iterations/server value plus a
//! challenge; `o=complete` carries the proof. No password ever leaves the machine.

#[allow(dead_code)]
use serde_json::json;

use crate::srp;
use crate::AuthError;

pub const URL: &str = "https://gsa.apple.com/grandslam/GsService2";
pub const LOOKUP: &str = "https://gsa.apple.com/grandslam/GsService2/lookup";

const AGENT: &str = "AMPLibraryAgent/1.7 (Windows 10.0.26300 x64; x64) \
Chromium/158.0.4370.45 build/156 (dt:2)";

fn headers() -> reqwest::header::HeaderMap {
    use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE, USER_AGENT};
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-apple-plist"),
    );
    headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
    headers.insert(USER_AGENT, HeaderValue::from_static(AGENT));
    headers.insert("X-Apple-Locale", HeaderValue::from_static("it_IT"));
    headers.insert(
        "X-Apple-I-TimeZone",
        HeaderValue::from_static("Europe/Rome"),
    );
    headers.insert(
        "X-Apple-I-Client-Time",
        HeaderValue::from_static("2026-01-01T00:00:00Z"),
    );
    headers
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn data(value: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(value)
}

/// First message: the SRP public value, wrapped in the GrandSlam envelope.
pub fn init_body(email: &str, public: &[u8]) -> String {
    envelope(&format!(
        "<key>A2k</key><data>{}</data>\
<key>o</key><string>init</string>\
<key>ps</key><array><string>s2k</string><string>s2k_fo</string></array>\
<key>u</key><string>{}</string>",
        data(public),
        escape(email)
    ))
}

/// Second message: the proof, in the same envelope.
pub fn complete_body(email: &str, proof: &[u8], challenge: &str) -> String {
    envelope(&format!(
        "<key>M1</key><data>{}</data>\
<key>c</key><string>{}</string>\
<key>o</key><string>complete</string>\
<key>u</key><string>{}</string>",
        data(proof),
        escape(challenge),
        escape(email)
    ))
}

/// GrandSlam expects `Header` + `Request`, not a bare dictionary.
fn envelope(request: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<plist version=\"1.0\"><dict>\
<key>Header</key><dict><key>Version</key><string>1.0.1</string></dict>\
<key>Request</key><dict>{request}</dict>\
</dict></plist>"
    )
}

/// Reads `<key>`/`<data>` or `<key>`/`<string>`/`<integer>` out of a plist answer.
pub struct Answer {
    #[allow(dead_code)]
    body: String,
}

impl Answer {
    pub fn text(body: &str) -> Self {
        Self {
            body: body.to_string(),
        }
    }

    fn raw(&self, key: &str) -> Option<&str> {
        let marker = format!("<key>{key}</key>");
        let rest = self.body.split(&marker).nth(1)?;
        let start = rest.find('<')?;
        let tail = &rest[start..];
        for (open, close) in [
            ("<string>", "</string>"),
            ("<data>", "</data>"),
            ("<integer>", "</integer>"),
        ] {
            if let Some(value) = tail.strip_prefix(open) {
                let end = value.find(close)?;
                return Some(&value[..end]);
            }
        }
        None
    }

    pub fn string(&self, key: &str) -> Option<String> {
        self.raw(key).map(|v| v.to_string())
    }

    pub fn integer(&self, key: &str) -> Option<u32> {
        self.raw(key)?.trim().parse().ok()
    }

    pub fn bytes(&self, key: &str) -> Option<Vec<u8>> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(self.raw(key)?.trim())
            .ok()
    }

    /// `Status.ec`, the numeric outcome Apple reports.
    pub fn code(&self) -> Option<i64> {
        let marker = "<key>Status</key>";
        let rest = self.body.split(marker).nth(1)?;
        let at = rest.find("<key>ec</key>")?;
        let tail = &rest[at + 13..];
        let start = tail.find("<integer>")? + 9;
        let end = tail[start..].find("</integer>")? + start;
        tail[start..end].trim().parse().ok()
    }

    #[allow(dead_code)]
    pub fn message(&self) -> Option<String> {
        self.string("em")
    }

    #[allow(dead_code)]
    pub fn json(&self) -> serde_json::Value {
        json!({ "body": self.body })
    }
}

/// Adds the anisette headers Apple requires for GrandSlam.
fn anisette(headers: &mut reqwest::header::HeaderMap, state: &crate::adi::State, now: u64) {
    use reqwest::header::HeaderValue;
    if let Ok(value) = crate::adi::otp_header(state, now) {
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.insert("X-Apple-I-MD", value);
        }
    }
    if let Ok(value) = HeaderValue::from_str(&crate::adi::machine_header(state)) {
        headers.insert("X-Apple-I-MD-M", value);
    }
    if let Some(value) = state
        .routing_info
        .as_deref()
        .and_then(|v| HeaderValue::from_str(v).ok())
    {
        headers.insert("X-Apple-I-MD-RINFO", value);
    }
    if let Some(value) = state
        .local_user_hash
        .as_deref()
        .filter(|v| !v.is_empty())
        .and_then(|v| HeaderValue::from_str(v).ok())
    {
        headers.insert("X-Apple-I-MD-LU", value);
    }
    if let Some(value) = state
        .device_id
        .as_deref()
        .and_then(|v| HeaderValue::from_str(v).ok())
    {
        headers.insert("X-Mme-Device-Id", value);
    }
    // The client environment is what tells Apple which app is calling.
    // The client fingerprint has to match the profile the state was provisioned for.
    let (client_info, app_name) = match state.secondary.len() {
        208 => (
            "<PC> <Windows;6.2(0,0);9200> <com.apple.AuthKitWin/1 (com.apple.iCloud/1)>",
            "Setup",
        ),
        _ => (
            "<Pixel 8> <Android;14;UQ1A.240205.004> \
<com.apple.AuthKit/1 (com.apple.android.music/4.9.6)>",
            "Music",
        ),
    };
    headers.insert("X-MMe-Client-Info", HeaderValue::from_static(client_info));
    headers.insert(
        "X-Apple-Client-App-Name",
        HeaderValue::from_static(app_name),
    );
    if let Some(agent) = state
        .user_agent
        .as_deref()
        .and_then(|v| HeaderValue::from_str(v).ok())
    {
        headers.insert(reqwest::header::USER_AGENT, agent);
    }
    headers.insert("X-Apple-I-TimeZone", HeaderValue::from_static("UTC"));
    headers.insert("X-Apple-Locale", HeaderValue::from_static("en_US"));
    if let Ok(value) = HeaderValue::from_str(&utc_stamp(now)) {
        headers.insert("X-Apple-I-Client-Time", value);
    }
}

fn utc_stamp(seconds: u64) -> String {
    // Enough precision for the header: `YYYY-MM-DDTHH:MM:SSZ`.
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

/// Runs init and complete for a password.
pub async fn sign_in(
    http: &reqwest::Client,
    email: &str,
    password: &str,
    state: &crate::adi::State,
    now: u64,
) -> Result<Answer, AuthError> {
    let client = srp::Client::new(email, password);
    let public = client.public_bytes();
    // The session has to exist first: Apple ties the SRP exchange to the lookup.
    let mut lookup_headers = headers();
    anisette(&mut lookup_headers, state, now);
    let _ = http.get(LOOKUP).headers(lookup_headers).send().await?;

    let mut first = headers();
    anisette(&mut first, state, now);
    let response = http
        .post(URL)
        .headers(first)
        .body(init_body(email, &public))
        .send()
        .await?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    if status != 200 {
        return Err(AuthError::Unexpected(status, body));
    }
    let init = Answer::text(&body);
    let iterations = init
        .integer("i")
        .ok_or_else(|| AuthError::Unexpected(200, "i".into()))?;
    let salt = init
        .bytes("s")
        .ok_or_else(|| AuthError::Unexpected(200, "s".into()))?;
    let server = init
        .bytes("B")
        .ok_or_else(|| AuthError::Unexpected(200, "B".into()))?;
    let protocol = init.string("sp").unwrap_or_else(|| "s2k".into());
    let challenge = init.string("c").unwrap_or_default();

    let proof = client.proof(&salt, &server, iterations, &protocol, Some(&challenge))?;
    let response = http
        .post(URL)
        .headers(headers())
        .body(complete_body(
            email,
            &proof.client_proof_bytes(),
            &challenge,
        ))
        .send()
        .await?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    if status != 200 {
        return Err(AuthError::Unexpected(status, body));
    }
    Ok(Answer::text(&body))
}
