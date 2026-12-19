//! Dump completo della risposta enable.
//! Uso: `cargo run -p am-cloudsync --example enable_dump -- <cartella-dati>`

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let data_dir = std::env::args()
        .nth(1)
        .expect("serve il percorso della cartella dati dell'app");
    let report =
        am_cloudsync::upload::enable_dump_probe(std::path::Path::new(&data_dir)).await?;
    println!("{report}");
    Ok(())
}
