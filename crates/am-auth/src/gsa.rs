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
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/x-xml-plist"));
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

/// Apple answers 403 from the frontend when it blocks the device or the network, which is
/// different from a rejected login: the request never reached the account check.
fn frontend_refusal(status: u16, stage: &str, body: &str) -> AuthError {
    if status == 403 {
        return AuthError::Unexpected(
            403,
            format!(
                "{stage}: Apple ha bloccato la richiesta prima di valutare l'account \
(dispositivo nuovo o troppi tentativi ravvicinati). Attendi qualche minuto e riprova."
            ),
        );
    }
    AuthError::Unexpected(
        status,
        format!("{stage}: {}", body.chars().take(160).collect::<String>()),
    )
}

/// Reads one entry out of the GrandSlam URL bag.
pub async fn bag_url(
    http: &reqwest::Client,
    state: &crate::adi::State,
    now: u64,
    key: &str,
) -> Result<String, AuthError> {
    let mut request = headers();
    anisette(&mut request, state, now);
    let response = http.get(LOOKUP).headers(request).send().await?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    if status != 200 {
        return Err(frontend_refusal(status, "bag", &body));
    }
    let answer = Answer::text(&body);
    answer
        .string(key)
        .ok_or_else(|| AuthError::Unexpected(200, format!("bag senza {key}")))
}

/// Submits the six digit trusted-device code, as the Windows client does.
pub async fn submit_code(
    http: &reqwest::Client,
    state: &crate::adi::State,
    now: u64,
    url: &str,
    identity_token: &str,
    code: &str,
) -> Result<(), AuthError> {
    let mut request = headers();
    anisette(&mut request, state, now);
    request.insert(
        "X-Apple-Identity-Token",
        reqwest::header::HeaderValue::from_str(identity_token)
            .map_err(|_| AuthError::Unexpected(200, "token identità".into()))?,
    );
    request.insert(
        "X-Apple-App-Info",
        reqwest::header::HeaderValue::from_static("com.apple.gs.xcode.auth"),
    );
    request.insert(
        reqwest::header::USER_AGENT,
        reqwest::header::HeaderValue::from_static("Xcode"),
    );
    request.insert(
        "X-Xcode-Version",
        reqwest::header::HeaderValue::from_static("27.2 (27B52)"),
    );
    request.insert(
        "security-code",
        reqwest::header::HeaderValue::from_str(code)
            .map_err(|_| AuthError::Unexpected(200, "codice".into()))?,
    );
    request.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("text/x-xml-plist"),
    );
    let response = http.get(url).headers(request).send().await?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    if status != 200 {
        return Err(frontend_refusal(status, "codice", &body));
    }
    let answer = Answer::text(&body);
    let verdict = answer.code().or_else(|| answer.hsc());
    if verdict.unwrap_or(0) != 0 {
        return Err(AuthError::Unexpected(
            200,
            format!("codice non confermato ({verdict:?})"),
        ));
    }
    Ok(())
}

/// The account session decrypted from `spd`.
pub fn session_from(
    answer: &Answer,
    session_key: &[u8],
) -> Result<crate::session::Session, AuthError> {
    let blob = answer
        .bytes("spd")
        .ok_or_else(|| AuthError::Unexpected(200, "manca spd".into()))?;
    crate::session::open(&blob, session_key)
}

/// The complete answer plus the account session it carries.
pub struct Complete {
    pub answer: Answer,
    pub session: crate::session::Session,
}

/// Sends a request, retrying when Apple answers a transient frontend error.
async fn send_with_retry(
    http: &reqwest::Client,
    _url: &str,
    build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    stage: &str,
) -> Result<(u16, String), AuthError> {
    let mut attempt = 0;
    loop {
        let response = build(http).send().await?;
        let status = response.status().as_u16();
        let body = response.text().await?;
        let transient = matches!(status, 429 | 500 | 502 | 503 | 504);
        if !transient || attempt >= 3 {
            if transient && status != 200 {
                return Err(AuthError::Unexpected(
                    status,
                    format!(
                        "{stage}: Apple sta limitando le richieste (HTTP {status}). \
Attendi un minuto e riprova."
                    ),
                ));
            }
            return Ok((status, body));
        }
        let pause = std::time::Duration::from_secs(2u64.pow(attempt) * 3);
        tokio::time::sleep(pause).await;
        attempt += 1;
    }
}

/// Everything the GrandSlam body carries besides the SRP values.
pub struct Cpd {
    pub client_time: String,
    pub md: String,
    pub md_lu: Option<String>,
    pub md_m: String,
    pub md_rinfo: Option<String>,
    pub locale: String,
    pub timezone: String,
    pub client_info: String,
    pub device_id: Option<String>,
}

fn cpd_plist(cpd: &Cpd) -> String {
    let mut out = String::from("<dict>");
    out.push_str(&format!(
        "<key>X-Apple-I-Client-Time</key><string>{}</string>",
        escape(&cpd.client_time)
    ));
    out.push_str(&format!(
        "<key>X-Apple-I-MD</key><string>{}</string>",
        escape(&cpd.md)
    ));
    if let Some(value) = &cpd.md_lu {
        out.push_str(&format!(
            "<key>X-Apple-I-MD-LU</key><string>{}</string>",
            escape(value)
        ));
    }
    out.push_str(&format!(
        "<key>X-Apple-I-MD-M</key><string>{}</string>",
        escape(&cpd.md_m)
    ));
    if let Some(value) = &cpd.md_rinfo {
        out.push_str(&format!(
            "<key>X-Apple-I-MD-RINFO</key><string>{}</string>",
            escape(value)
        ));
    }
    out.push_str(&format!(
        "<key>X-Apple-I-TimeZone</key><string>{}</string>",
        escape(&cpd.timezone)
    ));
    out.push_str(&format!(
        "<key>X-Apple-Locale</key><string>{}</string>",
        escape(&cpd.locale)
    ));
    out.push_str(&format!(
        "<key>X-MMe-Client-Info</key><string>{}</string>",
        escape(&cpd.client_info)
    ));
    if let Some(value) = &cpd.device_id {
        out.push_str(&format!(
            "<key>X-Mme-Device-Id</key><string>{}</string>",
            escape(value)
        ));
    }
    out.push_str(
        "<key>bootstrap</key><true/>\
<key>icscrec</key><true/>\
<key>pbe</key><false/>\
<key>prkgen</key><true/>\
<key>svct</key><string>iCloud</string>",
    );
    out.push_str("</dict>");
    out
}

/// First message: the SRP public value, with the device data in `cpd`.
pub fn init_body(email: &str, public: &[u8], cpd: &Cpd) -> String {
    envelope(&format!(
        "<key>A2k</key><data>{}</data>\
<key>cpd</key>{}\
<key>o</key><string>init</string>\
<key>ps</key><array><string>s2k</string><string>s2k_fo</string></array>\
<key>u</key><string>{}</string>",
        data(public),
        cpd_plist(cpd),
        escape(email)
    ))
}

/// Second message: the proof, with the same device data.
pub fn complete_body(email: &str, proof: &[u8], challenge: &str, cpd: &Cpd) -> String {
    envelope(&format!(
        "<key>M1</key><data>{}</data>\
<key>c</key><string>{}</string>\
<key>cpd</key>{}\
<key>o</key><string>complete</string>\
<key>u</key><string>{}</string>",
        data(proof),
        escape(challenge),
        cpd_plist(cpd),
        escape(email)
    ))
}

/// GrandSlam expects `Header` + `Request`, not a bare dictionary.
fn envelope(request: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\"><dict>\
<key>Header</key><dict><key>Version</key><string>1.0.1</string></dict>\
<key>Request</key><dict>{request}</dict>\
</dict></plist>"
    )
}

/// Reads `<key>`/`<data>` or `<key>`/`<string>`/`<integer>` out of a plist answer.
pub struct Answer {
    body: String,
    #[allow(dead_code)]
    session_id: Option<String>,
    #[allow(dead_code)]
    scnt: Option<String>,
    status_code: Option<u16>,
}

impl Answer {
    #[allow(dead_code)]
    pub fn text(body: &str) -> Self {
        Self {
            body: body.to_string(),
            session_id: None,
            scnt: None,
            status_code: None,
        }
    }

    /// Builds an answer carrying the headers the following steps depend on.
    pub fn with_response(body: &str, headers: &reqwest::header::HeaderMap, status: u16) -> Self {
        let read = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.to_string())
        };
        Self {
            body: body.to_string(),
            session_id: read("x-apple-id-session-id"),
            scnt: read("scnt"),
            status_code: Some(status),
        }
    }

    #[allow(dead_code)]
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    #[allow(dead_code)]
    pub fn scnt(&self) -> Option<&str> {
        self.scnt.as_deref()
    }

    #[allow(dead_code)]
    pub fn status_code(&self) -> Option<u16> {
        self.status_code
    }

    /// `Status.au`, which says whether Apple wants a trusted device or an SMS code.
    #[allow(dead_code)]
    pub fn au(&self) -> Option<String> {
        self.string("au")
    }

    /// `Status.hsc`, the HTTP-like code Apple reports inside the body.
    pub fn hsc(&self) -> Option<i64> {
        let marker = "<key>hsc</key>";
        let rest = self.body.split(marker).nth(1)?;
        let start = rest.find("<integer>")? + 9;
        let end = rest[start..].find("</integer>")? + start;
        rest[start..end].trim().parse().ok()
    }

    #[allow(dead_code)]
    pub fn body(&self) -> &str {
        &self.body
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
    // Apple always sends a routing info value; the Windows client uses this default.
    let routing = state
        .routing_info
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or("84215040");
    if let Ok(value) = HeaderValue::from_str(routing) {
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
    // The user agent follows the client environment, not the stored store agent.
    let agent = match state.secondary.len() {
        208 => "iCloud/7.4",
        _ => "AppleMusic/4.9.6",
    };
    headers.insert(reqwest::header::USER_AGENT, HeaderValue::from_static(agent));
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
) -> Result<Complete, AuthError> {
    let client = srp::Client::new(email, password);
    let public = client.public_minimal();
    // The session has to exist first: Apple ties the SRP exchange to the lookup.
    // Apple's frontend sometimes answers 502/503/504 («Threads not available»)
    // when it is overloaded: that is temporary, so retry a few times.
    let mut attempt = 0u32;
    loop {
        let mut lookup_headers = headers();
        anisette(&mut lookup_headers, state, now);
        let lookup = http.get(LOOKUP).headers(lookup_headers).send().await?;
        let lookup_status = lookup.status().as_u16();
        if lookup_status == 200 {
            break;
        }
        let body = lookup.text().await.unwrap_or_default();
        if matches!(lookup_status, 502 | 503 | 504) && attempt < 4 {
            attempt += 1;
            tracing::warn!(
                lookup_status,
                attempt,
                "GrandSlam lookup unavailable; retrying"
            );
            tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
            continue;
        }
        return Err(frontend_refusal(lookup_status, "lookup", &body));
    }

    let cpd = Cpd {
        client_time: utc_stamp(now),
        md: crate::adi::otp_header(state, now).unwrap_or_default(),
        md_lu: state.local_user_hash.clone().filter(|v| !v.is_empty()),
        md_m: crate::adi::machine_header(state),
        md_rinfo: Some(
            state
                .routing_info
                .clone()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "84215040".into()),
        ),
        locale: "en_US".into(),
        timezone: "UTC".into(),
        client_info: match state.secondary.len() {
            208 => "<PC> <Windows;6.2(0,0);9200> <com.apple.AuthKitWin/1 (com.apple.iCloud/1)>",
            _ => {
                "<Pixel 8> <Android;14;UQ1A.240205.004> \
<com.apple.AuthKit/1 (com.apple.android.music/4.9.6)>"
            }
        }
        .to_string(),
        device_id: state.device_id.clone().filter(|v| !v.is_empty()),
    };

    let mut first = headers();
    anisette(&mut first, state, now);
    let sent_headers = first.clone();
    let _ = &sent_headers;
    let sent_headers = first.clone();
    let _ = &sent_headers;
    let init_text = init_body(email, &public, &cpd);
    let (status, body) = send_with_retry(
        http,
        URL,
        |client| {
            client
                .post(URL)
                .headers(sent_headers.clone())
                .body(init_text.clone())
        },
        "init",
    )
    .await?;
    if status != 200 {
        return Err(frontend_refusal(status, "init", &body));
    }
    let init = Answer::with_response(&body, &sent_headers, status);
    // A non-zero status is a verdict, not a challenge: hand it to the caller.
    if let Some(code) = init.code() {
        if code != 0 {
            return Err(AuthError::Unexpected(
                200,
                format!("init rifiutato: ec={code} {:?}", init.message()),
            ));
        }
    }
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
    // The proof request needs the same anisette headers as the first one.
    let mut second = headers();
    anisette(&mut second, state, now);
    let complete_text = complete_body(email, &proof.client_proof_bytes(), &challenge, &cpd);
    let (status, body) = send_with_retry(
        http,
        URL,
        |client| {
            client
                .post(URL)
                .headers(second.clone())
                .body(complete_text.clone())
        },
        "complete",
    )
    .await?;
    let answer = Answer::with_response(&body, &Default::default(), status);
    if status == 409 {
        // Verifica in due passaggi: il 409 porta comunque lo `spd` cifrato con la
        // chiave SRP, dentro cui viaggiano `adsid` e `GsIdmsToken` — servono a
        // coniare il token d'identità per validare il codice a sei cifre.
        tracing::info!(au = ?answer.au(), "GSA chiede la verifica in due passaggi");
        let session = session_from(&answer, &proof.session_key)?;
        return Ok(Complete { answer, session });
    }
    if status != 200 {
        return Err(frontend_refusal(status, "complete", &body));
    }
    let session = session_from(&answer, &proof.session_key)?;
    Ok(Complete { answer, session })
}
