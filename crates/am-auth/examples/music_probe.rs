//! Calls only the media token exchange, using a stored store session.

use am_auth::token::media_token_for;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let base = std::path::PathBuf::from(std::env::args().nth(1).expect("cartella dati"));
    let windows = std::fs::read_to_string(base.join("grandslam.json"))?;
    let store = std::fs::read_to_string(base.join("device.json"))?;
    let session = std::fs::read_to_string(base.join("store.json"))?;
    let app = std::fs::read_to_string(base.join("../session.json"))?;

    let windows = am_auth::adi::State::from_json(&windows)?;
    let store = am_auth::adi::State::from_json(&store)?;
    let session: serde_json::Value = serde_json::from_str(&session)?;
    let app: serde_json::Value = serde_json::from_str(&app)?;

    let password_token = session["account"]["passwordToken"]
        .as_str()
        .or_else(|| session["passwordToken"].as_str())
        .expect("passwordToken");
    let dsid = session["account"]["dsPersonId"]
        .as_str()
        .map(|value| value.to_string())
        .or_else(|| session["dsid"].as_str().map(|value| value.to_string()))
        .expect("dsid");
    let guid = session["guid"].as_str().expect("guid");
    let storefront = session["storefront"].as_str();
    let assertion = app["developer_token"].as_str().expect("developer token");

    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    if let Some(cookies) = session["cookies"].as_array() {
        for cookie in cookies {
            let (Some(name), Some(value), Some(domain)) = (
                cookie["name"].as_str(),
                cookie["value"].as_str(),
                cookie["domain"].as_str(),
            ) else {
                continue;
            };
            let url = format!("https://{}{}", domain.trim_start_matches('.'), "/");
            let pair = format!("{name}={value}; Domain={domain}; Path=/");
            jar.add_cookie_str(&pair, &url.parse().expect("url"));
        }
    }
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .cookie_provider(jar.clone())
        .build()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    match media_token_for(
        &http,
        guid,
        password_token,
        &dsid,
        assertion,
        storefront,
        &windows,
        &store,
        now,
    )
    .await
    {
        Ok(token) => println!("TOKEN OK {} {}", token.len(), &token[..token.len().min(16)]),
        Err(error) => println!("esito: {error}"),
    }
    Ok(())
}
