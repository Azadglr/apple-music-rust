//! Upload reale di un brano con il protocollo SGCourier (client ufficiale).
//!
//! Uso:
//! `cargo run -p am-cloudsync --example upload_real -- <file.mp3> <titolo> <artista> [album]`
//!
//! Usa la sessione dell'app (`%APPDATA%/apple-music-rust/AppleMusicRust/data`).

use am_cloudsync::sgcourier::{self, UploadStage};
use am_cloudsync::upload::TrackUpload;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, title, artist, album) = match (args.first(), args.get(1), args.get(2), args.get(3)) {
        (Some(p), Some(t), Some(a), album) => (
            PathBuf::from(p),
            t.clone(),
            a.clone(),
            album.cloned().unwrap_or_default(),
        ),
        _ => anyhow::bail!("uso: upload_real <file.mp3> <titolo> <artista> [album]"),
    };
    if !path.exists() {
        anyhow::bail!("file non trovato: {}", path.display());
    }
    let data_dir = std::env::var("APPDATA")
        .map(|app| PathBuf::from(app).join("apple-music-rust/AppleMusicRust/data"))
        .unwrap_or_else(|_| PathBuf::from("data"));

    let artwork = am_meta::read_artwork(&path).map(|(bytes, _)| bytes);
    let track = TrackUpload {
        // persistent-id locale stabile: qui hash del percorso.
        persistent_id: format!("{:X}", md5::compute(path.to_string_lossy().as_bytes())),
        title,
        artist,
        album,
        // Durata REALE letta dal container audio (il client ufficiale legge i tag;
        // la stima filesize/16 è errata e fa fallire l'elaborazione server con 4010).
        duration_ms: {
            use am_audio::source::TrackSource as _;
            am_audio::source::FileTrackSource::open(&path)
                .ok()
                .and_then(|s| s.duration())
                .map(|d| d.as_millis() as u64)
                .unwrap_or_else(|| std::fs::metadata(&path).map(|m| m.len() / 16).unwrap_or(0))
        },
        path,
        artwork,
    };
    println!(
        "[track] duration_ms={} size={}",
        track.duration_ms,
        std::fs::metadata(&track.path)?.len()
    );
    let outcome = sgcourier::upload_track(&data_dir, &track, &|stage| match stage {
        UploadStage::Connecting => println!("· connessione…"),
        UploadStage::LibrarySent => println!("· libreria inviata, attesa server…"),
        UploadStage::Waiting { attempt } => println!("· attesa sessione (#{attempt})…"),
        UploadStage::Working { action } => println!("· azione: {action}"),
        UploadStage::Uploading { sent, total } => println!("· upload {} / {} B", sent, total),
        UploadStage::Done { cloud_id } => println!("· completato (cloud-id {cloud_id:?})"),
    })
    .await?;
    println!("esito: status={} {}", outcome.status, outcome.message);
    Ok(())
}
