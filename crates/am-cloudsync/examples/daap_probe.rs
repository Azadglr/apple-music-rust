//! Probe DAAP in sola lettura con la sessione salvata dell'app.
//!
//! Uso:
//! `cargo run -p am-cloudsync --example daap_probe -- <cartella-dati>`
//!
//! `AM_DAAP_DUMP_DIR` salva request e response DMAP in una cartella.
//! `AM_DAAP_BASE` permette di puntare a un endpoint di test.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data_dir = std::env::args()
        .nth(1)
        .expect("serve il percorso della cartella dati dell'app");
    match am_cloudsync::daap::probe(std::path::Path::new(&data_dir)).await {
        Ok(report) => println!("{report}"),
        Err(error) => eprintln!("ERRORE DAAP: {error}"),
    }
    Ok(())
}
