//! Probe matrice: varianti del payload per sbloccare il server.
//! Uso: `cargo run -p am-cloudsync --example matrix_probe -- <cartella-dati> <pid> <titolo> <artista> <album> <durata-ms> <percorso>`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = args
        .first()
        .expect("serve il percorso della cartella dati dell'app")
        .clone();
    let track = am_cloudsync::upload::TrackUpload {
        persistent_id: args.get(1).cloned().unwrap_or_else(|| "14".into()),
        title: args.get(2).cloned().unwrap_or_else(|| "Test".into()),
        artist: args.get(3).cloned().unwrap_or_else(|| "Artista".into()),
        album: args.get(4).cloned().unwrap_or_default(),
        duration_ms: args
            .get(5)
            .and_then(|s| s.parse().ok())
            .unwrap_or(14832),
        path: args
            .get(6)
            .map(std::path::PathBuf::from)
            .expect("serve il percorso del file"),
        artwork: None,
    };
    let report =
        am_cloudsync::upload::matrix_probe(std::path::Path::new(&data_dir), &track).await?;
    println!("{report}");
    Ok(())
}
