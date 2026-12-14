//! Prints the raw search JSON so a deserialisation error can be located.
//!
//! `cargo run -p am-applemusic --example searchjson -- "<term>"`

use am_applemusic::SessionStore;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let term = std::env::args().nth(1).expect("term");
    let paths = am_config::Paths::resolve()?;
    let store = SessionStore::new(paths.data_dir.join("session.json"));
    let session = store.load().expect("login first");

    let config = am_applemusic::ClientConfig {
        storefront: am_core::Storefront::new(
            session.storefront.clone().unwrap_or_else(|| "it".into()),
        ),
        ..Default::default()
    };
    let client = am_applemusic::AppleClient::new(config)?;
    client.set_credentials(session.credentials());
    client.sign_in().await?;

    let body = client
        .search_json(&term, "songs,albums,artists,playlists", 50)
        .await?;
    std::fs::write("search.json", &body)?;
    println!("{} byte", body.len());
    match client.parse_search(&body) {
        Ok(r) => println!("ok: {} brani", r.songs.map(|s| s.data.len()).unwrap_or(0)),
        Err(e) => println!(
            "errore: {e}\ncontesto: {}",
            &body[11_000.min(body.len())..11_300.min(body.len())]
        ),
    }
    Ok(())
}
