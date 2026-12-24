//! Dumps the GrandSlam URL bag for the stored device state, to inspect
//! which keys (e.g. `validateCode`) Apple serves to this client.

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, CONTENT_TYPE};

const LOOKUP: &str = "https://gsa.apple.com/grandslam/GsService2/lookup";

fn anisette(state: &am_auth::adi::State, now: u64) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/x-xml-plist"));
    headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
    let (client_info, app_name, agent) = match state.secondary.len() {
        208 => (
            "<PC> <Windows;6.2(0,0);9200> <com.apple.AuthKitWin/1 (com.apple.iCloud/1)>",
            "Setup",
            "iCloud/7.4",
        ),
        _ => (
            "<Pixel 8> <Android;14;UQ1A.240205.004> <com.apple.AuthKit/1 (com.apple.android.music/4.9.6)>",
            "Music",
            "AppleMusic/4.9.6",
        ),
    };
    headers.insert(
        "X-Apple-I-MD",
        HeaderValue::from_str(&am_auth::adi::otp_header(state, now).expect("otp")).unwrap(),
    );
    headers.insert(
        "X-Apple-I-MD-M",
        HeaderValue::from_str(&am_auth::adi::machine_header(state)).unwrap(),
    );
    let routing = state
        .routing_info
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "84215040".into());
    headers.insert(
        "X-Apple-I-MD-RINFO",
        HeaderValue::from_str(&routing).unwrap(),
    );
    if let Some(lu) = state.local_user_hash.as_deref().filter(|v| !v.is_empty()) {
        headers.insert("X-Apple-I-MD-LU", HeaderValue::from_str(lu).unwrap());
    }
    if let Some(id) = state.device_id.as_deref() {
        headers.insert("X-Mme-Device-Id", HeaderValue::from_str(id).unwrap());
    }
    headers.insert("X-MMe-Client-Info", HeaderValue::from_static(client_info));
    headers.insert(
        "X-Apple-Client-App-Name",
        HeaderValue::from_static(app_name),
    );
    headers.insert(reqwest::header::USER_AGENT, HeaderValue::from_static(agent));
    headers.insert("X-Apple-I-TimeZone", HeaderValue::from_static("UTC"));
    headers.insert("X-Apple-Locale", HeaderValue::from_static("en_US"));
    let days = now / 86_400;
    let rest = now % 86_400;
    let stamp = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        1970 + days / 365,
        1,
        1,
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    );
    headers.insert(
        "X-Apple-I-Client-Time",
        HeaderValue::from_str(&stamp).unwrap(),
    );
    headers
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "device.json".to_string());
    let text = std::fs::read_to_string(&path)?;
    let state = am_auth::adi::State::from_json(&text)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let http = reqwest::Client::builder()
        // `gsa.apple.com` serves a chain rustls does not trust; same as the app.
        .danger_accept_invalid_certs(true)
        .build()?;
    let response = http
        .get(LOOKUP)
        .headers(anisette(&state, now))
        .send()
        .await?;
    let status = response.status();
    let body = response.text().await?;
    println!("status {status}");
    println!("{body}");
    Ok(())
}
