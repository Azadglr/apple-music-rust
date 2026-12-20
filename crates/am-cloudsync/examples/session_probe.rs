//! Probe di apertura della sessione nativa con retry automatico del 4007.
//!
//! Uso:
//! `cargo run -p am-cloudsync --example session_probe -- <cartella-dati>`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = args
        .first()
        .expect("serve il percorso della cartella dati dell'app")
        .clone();
    match am_cloudsync::upload::open_session(std::path::Path::new(&data_dir)).await {
        Ok(session) => {
            println!("SESSIONE APERTA");
            println!("  cuid={}", session.info.cuid);
            println!("  troveid={:?}", session.info.troveid);
            println!("  upload_url={}", session.upload_url);
            println!("  update_id={:?}", session.update_id);
        }
        Err(error) => {
            println!("ERRORE APERTURA SESSIONE: {error}");
        }
    }
    Ok(())
}
