//! Sonda in sola lettura: quali tag DMAP il server restituisce per i brani
//! della libreria (`/databases/1/items`, `meta=all`), con quante occorrenze,
//! quali lunghezze e qualche valore di esempio.
//!
//! ```text
//! cargo run -p am-cloudsync --example daap_track_tags_probe -- <cartella dati> [parte del titolo]
//! ```

use am_cloudsync::daap::{DaapClient, DmapNode};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct TagStats {
    count: usize,
    lengths: BTreeSet<usize>,
    samples: BTreeSet<String>,
}

fn preview(node: &DmapNode) -> String {
    let bytes = &node.payload;
    match bytes.len() {
        1 | 2 | 4 | 8 => {
            let value = bytes.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
            let text = node.text();
            if text.len() == bytes.len() && text.chars().all(|c| c.is_ascii_graphic()) {
                format!("{value}|{text}")
            } else {
                value.to_string()
            }
        }
        _ => node.text().chars().take(40).collect(),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let data_dir = args.next().ok_or("manca la cartella dati")?;
    let filter = args.next().map(|text| {
        if text.starts_with("id:") {
            text
        } else {
            text.to_lowercase()
        }
    });
    let client = DaapClient::connect(std::path::Path::new(&data_dir)).await?;
    println!("revisione {}", client.current_revision().await?);
    // `id:<i.xxx o ID di catalogo>` legge i tag come fa la finestra Proprietà.
    if let Some(id) = filter.as_deref().and_then(|text| text.strip_prefix("id:")) {
        println!("{:#?}", client.track_tags(id).await?);
        return Ok(());
    }
    let nodes = client.library_items_raw().await?;
    let mut items = Vec::new();
    for node in &nodes {
        node.descendants("mlit", &mut items);
    }
    println!("elementi {}", items.len());
    if let Some(filter) = filter {
        for item in items {
            let title = item.child("minm").map(DmapNode::text).unwrap_or_default();
            // `tag:ajEd` elenca i brani che hanno quel tag.
            let wanted = match filter.strip_prefix("tag:") {
                Some(tag) => item
                    .children
                    .iter()
                    .any(|field| field.tag.eq_ignore_ascii_case(tag)),
                None => title.to_lowercase().contains(&filter),
            };
            if wanted {
                println!("--- {title}");
                for field in &item.children {
                    println!("{} [{}] {}", field.tag, field.payload.len(), preview(field));
                }
            }
        }
        return Ok(());
    }
    let mut stats: BTreeMap<String, TagStats> = BTreeMap::new();
    for item in items {
        for field in &item.children {
            let entry = stats.entry(field.tag.clone()).or_default();
            entry.count += 1;
            entry.lengths.insert(field.payload.len());
            if entry.samples.len() < 5 {
                entry.samples.insert(preview(field));
            }
        }
    }
    for (tag, entry) in stats {
        let lengths: Vec<_> = entry.lengths.iter().take(4).collect();
        println!(
            "{tag} n={} len={lengths:?} {:?}",
            entry.count, entry.samples
        );
    }
    Ok(())
}
