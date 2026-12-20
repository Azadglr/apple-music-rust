//! Letti tipizzati di playlist e pin DAAP, in sola lettura.
//!
//! Uso: `cargo run -p am-cloudsync --example daap_snapshot -- <cartella-dati>`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data_dir = std::env::args()
        .nth(1)
        .expect("serve il percorso della cartella dati dell'app");
    let client = am_cloudsync::daap::DaapClient::connect(std::path::Path::new(&data_dir)).await?;
    let snapshot = client.snapshot().await?;
    println!("revision={}", snapshot.revision);
    println!("playlists={}", snapshot.playlists.len());
    for playlist in &snapshot.playlists {
        let pin = snapshot
            .pin_for(playlist)
            .map(|pin| pin.position_uuid.as_str())
            .unwrap_or("-");
        println!(
            "{} | {} | miid={} | mper={} | pin={}",
            playlist.id, playlist.name, playlist.cloud_id, playlist.persistent_id, pin
        );
    }
    println!("pins={}", snapshot.pins.len());
    for pin in &snapshot.pins {
        println!(
            "{} | miid={} | kind={} | action={}",
            pin.position_uuid, pin.cloud_id, pin.item_kind, pin.pin_action
        );
    }
    Ok(())
}
