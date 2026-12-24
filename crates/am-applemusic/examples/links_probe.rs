//! Prints the pages the interface of Apple leads to, and what is known of some.
//!
//! `cargo run -p am-applemusic --example links_probe -- [<api path>?<query> …]`
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data =
        PathBuf::from(std::env::var("APPDATA")?).join("apple-music-rust/AppleMusicRust/data");
    let session = am_applemusic::SessionStore::new(data.join("session.json"))
        .load()
        .expect("login first");
    let storefront = session.storefront.clone().unwrap_or_else(|| "it".into());
    let client = am_applemusic::AppleClient::new(am_applemusic::ClientConfig {
        storefront: am_core::Storefront::new(storefront),
        ..Default::default()
    })?;
    client.set_credentials(session.credentials());
    client.sign_in().await?;
    for path in std::env::args().skip(1) {
        if path == "browse" {
            println!("{path}\n{}", client.browse_json().await?);
            continue;
        }
        let answer: Result<serde_json::Value, _> = client
            .request(reqwest::Method::GET, &path, &[], false, None)
            .await;
        match answer {
            Ok(value) => println!("{path}\n{value}"),
            Err(error) => println!("{path}\nERR {error}"),
        }
    }
    Ok(())
}
