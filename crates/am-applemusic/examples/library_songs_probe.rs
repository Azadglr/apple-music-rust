//! Lista i brani della libreria cloud della sessione salvata e cerca
//! un titolo su tutte le pagine: serve a verificare che un upload sia
//! arrivato su Apple e a che posizione compare.
//!
//! Uso: `cargo run -p am-applemusic --example library_songs_probe -- <cartella-dati> [filtro-titolo]`

use am_applemusic::auth::Credentials;
use am_applemusic::{session::SessionStore, AppleClient, ClientConfig};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = args
        .first()
        .expect("serve il percorso della cartella dati dell'app");
    let filter = args.get(1).cloned();
    let session = SessionStore::new(std::path::Path::new(data_dir).join("session.json"))
        .load()
        .ok_or_else(|| anyhow::anyhow!("session.json assente o illeggibile"))?;
    let client = AppleClient::new(ClientConfig {
        storefront: am_core::Storefront::new(
            session.storefront.clone().unwrap_or_else(|| "it".into()),
        ),
        language: "it-IT".into(),
        ..Default::default()
    })?;
    let expires_at = session
        .expires_at
        .and_then(|secs| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(secs)));
    client.set_credentials(Credentials {
        developer_token: session.developer_token.clone(),
        user_token: Some(session.user_token.clone()),
        storefront: session.storefront.clone(),
        expires_at,
    });
    client.set_user_token(session.user_token.clone());
    let mut found = false;
    let mut total = 0usize;
    for offset in (0..30).map(|page| page * 100) {
        let songs = match client.library_songs(100, offset).await {
            Ok(songs) => songs,
            Err(e) => {
                println!("pagina {offset}: errore {e}");
                break;
            }
        };
        let count = songs.data.len();
        if count == 0 {
            break;
        }
        total += count;
        for song in &songs.data {
            let track = song.to_track();
            let matcha = filter
                .as_ref()
                .map(|f| track.title.to_lowercase().contains(&f.to_lowercase()))
                .unwrap_or(false);
            if matcha {
                println!(
                    "TROVATO a offset+{}: id={} | {} — {}",
                    offset, track.id.0, track.title, track.artist
                );
                found = true;
            }
        }
        if count < 100 {
            break;
        }
    }
    println!("scansionati {total} brani; trovato: {found}");
    if !found {
        if let Some(f) = &filter {
            println!("(filtro: {f})");
        } else {
            // senza filtro mostra i primi 10, per vedere l'ordine
            let songs = client.library_songs(10, 0).await?;
            for song in &songs.data {
                let track = song.to_track();
                println!("prima pagina: {} — {}", track.title, track.artist);
            }
        }
    }
    Ok(())
}
