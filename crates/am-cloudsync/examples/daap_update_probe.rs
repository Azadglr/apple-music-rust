//! Sonda in sola lettura: verifica se `/update?revision-number=` è un long-poll
//! e se `delta=` restituisce solo le differenze.
//!
//! Uso: `cargo run -p am-cloudsync --example daap_update_probe -- <cartella-dati> [secondi]`

use std::time::{Duration, Instant};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let data_dir = args.next().expect("serve la cartella dati");
    let wait: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(40);
    let client = am_cloudsync::daap::DaapClient::connect(std::path::Path::new(&data_dir)).await?;

    let t = Instant::now();
    let revision = client.current_revision().await?;
    println!("revision={revision} ({:?})", t.elapsed());

    let t = Instant::now();
    let full = client
        .containers_delta(revision, 0)
        .await?
        .iter()
        .map(|n| n.payload.len() + n.children.len())
        .sum::<usize>();
    println!("containers delta=0 -> size~{full} ({:?})", t.elapsed());

    let since = revision.saturating_sub(1);
    let t = Instant::now();
    let nodes = client.containers_delta(revision, since).await?;
    println!(
        "containers delta={since} -> {} nodi ({:?})",
        nodes.len(),
        t.elapsed()
    );
    for node in &nodes {
        println!(
            "  {} payload={} figli={}",
            node.tag,
            node.payload.len(),
            node.children.len()
        );
    }

    let snapshot = client.snapshot().await?;
    println!(
        "playlist={} pin={}",
        snapshot.playlists.len(),
        snapshot.pins.len()
    );
    if let Some(playlist) = snapshot.playlists.first() {
        let forced: Option<u32> = std::env::var("PROBE_SINCE")
            .ok()
            .and_then(|v| v.parse().ok());
        for since in forced
            .into_iter()
            .chain(std::iter::once(revision.saturating_sub(1)))
        {
            let t = Instant::now();
            let nodes = client
                .container_items_delta(playlist.cloud_id, revision, since)
                .await?;
            println!("items {} delta={since} ({:?})", playlist.name, t.elapsed());
            for node in &nodes {
                dump(node, 1, 2);
            }
        }
    }

    println!("attendo long-poll fino a {wait}s (modifica una playlist da un altro client)…");
    let t = Instant::now();
    let result = client
        .wait_for_revision(revision, Duration::from_secs(wait))
        .await?;
    println!("esito={result:?} dopo {:?}", t.elapsed());
    Ok(())
}

fn dump(node: &am_cloudsync::daap::DmapNode, depth: usize, max: usize) {
    let text = String::from_utf8_lossy(&node.payload);
    let short: String = text.chars().take(40).collect();
    println!(
        "{}{} len={} figli={} {}",
        "  ".repeat(depth),
        node.tag,
        node.payload.len(),
        node.children.len(),
        if node.children.is_empty() {
            short
        } else {
            String::new()
        }
    );
    for (i, child) in node.children.iter().enumerate() {
        if i >= 40 && child.tag == "mlit" {
            continue;
        }
        if depth < max + 2 {
            dump(child, depth + 1, max);
        }
    }
}
