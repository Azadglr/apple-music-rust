//! Sends a store login with a fake PET so the request shape can be inspected.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "device.json".to_string());
    let text = std::fs::read_to_string(&path)?;
    let state = am_auth::adi::State::from_json(&text)?;
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .cookie_provider(jar)
        .build()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    match am_auth::token_probe(&http, "ciao@gmail.com", "6021E94F-E3C0-4D3A-9A0F-000000000000", "finto-pet", "1234567890", &state, &state, now).await {
        Ok(_) => println!("token ottenuto"),
        Err(error) => println!("esito: {error}"),
    }
    Ok(())
}
