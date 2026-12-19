//! Probe READ-ONLY: checkUpdateProcessingStatus con un CUID arbitrario.
//! Uso: `cargo run -p am-cloudsync --example cuid_probe -- <cartella-dati> <cuid> [update-id]`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = args
        .first()
        .expect("serve il percorso della cartella dati dell'app")
        .clone();
    let cuid = args
        .get(1)
        .expect("serve il CUID (es. 4590083d84310c84130ceea0338f590c)")
        .clone();
    let update_id = args.get(2).map(|s| s.as_str());
    let report = am_cloudsync::upload::cuid_check_probe(
        std::path::Path::new(&data_dir),
        &cuid,
        update_id,
    )
    .await?;
    println!("{report}");
    Ok(())
}
