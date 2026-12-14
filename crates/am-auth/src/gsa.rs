//! GrandSlam SRP sign-in, the flow the Windows client uses.
//!
//! `o=init` carries the SRP public value and yields salt/iterations/server value plus a
//! challenge; `o=complete` carries the proof. No password ever leaves the machine.

#[allow(dead_code)]
use serde_json::json;

use crate::srp;
use crate::AuthError;

pub const URL: &str = "https://gsa.apple.com/grandslam/GsService2";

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
    headers.insert(
        "X-Apple-Client-Application",
        HeaderValue::from_static("com.apple.AMPLibraryAgent"),
    );
    headers.insert(
        "X-Apple-Client-Bundle-ID",
        HeaderValue::from_static("com.apple.AMPLibraryAgent"),
    );
    headers.insert(
        "X-Apple-Client-Build-Version",
        HeaderValue::from_static("156"),
    );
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

/// First message: the SRP public value.
pub fn init_body(email: &str, public: &[u8]) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<plist version=\"1.0\"><dict>\
<key>A2k</key><data>{}</data>\
<key>o</key><string>init</string>\
<key>ps</key><array><string>s2k</string><string>s2k_fo</string></array>\
<key>u</key><string>{}</string>\
</dict></plist>",
        data(public),
        escape(email)
    )
}

/// Second message: the proof.
pub fn complete_body(email: &str, proof: &[u8], challenge: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<plist version=\"1.0\"><dict>\
<key>M1</key><data>{}</data>\
<key>c</key><string>{}</string>\
<key>o</key><string>complete</string>\
<key>u</key><string>{}</string>\
</dict></plist>",
        data(proof),
        escape(challenge),
        escape(email)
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

/// Runs init and complete for a password.
pub async fn sign_in(
    http: &reqwest::Client,
    email: &str,
    password: &str,
) -> Result<Answer, AuthError> {
    let client = srp::Client::new(email, password);
    let public = client.public_bytes();
    let response = http
        .post(URL)
        .headers(headers())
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
