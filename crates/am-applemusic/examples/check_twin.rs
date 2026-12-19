//! Verifica se un titolo è presente nella libreria cloud dell'account.
//! Uso: `cargo run -p am-applemusic --example check_twin -- <cartella-dati> <titolo>`

use am_applemusic::{AppleClient, ClientConfig, SessionStore};
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = args.first().expect("cartella dati").clone();
    let title = args.get(1).cloned().unwrap_or_default();
    let store = SessionStore::new(
        std::path::Path::new(&data_dir).join("session.json"),
    );
    let mut session = store.load().ok_or_else(|| {
        anyhow::anyhow!("nessuna sessione salvata in {data_dir}/session.json")
    })?;
    let client = AppleClient::new(ClientConfig::default())?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(Duration::from_secs(60)) {
        client.sign_in().await?;
        session.developer_token = client.credentials().developer_token;
        store.save(&session)?;
    }
    let songs = client.library_songs(100, 0).await?;
    let mut found = false;
    for song in &songs.data {
        let t = song.to_track();
        if t.title.to_lowercase().contains(&title.to_lowercase()) {
            println!(
                "TROVATO: {} — {} (id {})",
                t.title, t.artist, t.id.0
            );
            found = true;
        }
    }
    if !found {
        println!("NON TROVATO tra {} brani libreria", songs.data.len());
        println!("--- primi 10 titoli ---");
        for song in songs.data.iter().take(10) {
            let t = song.to_track();
            println!("  {} — {}", t.title, t.artist);
        }
    }
    Ok(())
}
