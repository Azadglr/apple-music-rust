//! Probe diagnostica di enable + requestLibraryUpdate + payload con la
//! sessione Windows salvata. Con i campi del brano (persistent-id, titolo,
//! artista, album, durata ms, percorso) esegue anche l'upload reale.
//!
//! Uso:
//! `cargo run -p am-cloudsync --example update_probe -- <cartella-dati>`
//! `cargo run -p am-cloudsync --example update_probe -- <cartella-dati> <persistent-id> <titolo> <artista> <album> <durata-ms> <percorso>`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = args
        .first()
        .expect("serve il percorso della cartella dati dell'app")
        .clone();
    let track = if args.len() >= 7 {
        Some(am_cloudsync::upload::TrackUpload {
            persistent_id: args[1].clone(),
            title: args[2].clone(),
            artist: args[3].clone(),
            album: args[4].clone(),
            duration_ms: args[5].parse()?,
            path: args[6].clone().into(),
            artwork: None,
        })
    } else {
        None
    };
    let report =
        am_cloudsync::upload::diagnostic_probe(std::path::Path::new(&data_dir), track).await?;
    println!("{report}");
    Ok(())
}
