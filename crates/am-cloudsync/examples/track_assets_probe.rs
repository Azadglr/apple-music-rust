//! Testo e copertina personalizzati di un brano: stato, caricamento, rimozione.
//!
//! `status` è in sola lettura; gli altri comandi MODIFICANO L'ACCOUNT e vanno
//! lanciati solo con l'ok esplicito del proprietario.
//!
//! ```text
//! track_assets_probe <cartella dati> <i.xxx> status
//! track_assets_probe <cartella dati> <i.xxx> put-lyrics "testo"
//! track_assets_probe <cartella dati> <i.xxx> put-artwork <immagine>
//! track_assets_probe <cartella dati> <i.xxx> remove-lyrics | remove-artwork
//! ```

use am_cloudsync::daap::{
    CloudAssetInfo, CloudAssetRequestType, DaapClient, DmapNode, TrackAssetKind,
};
use am_cloudsync::track_assets::{self, TrackAssets};
use std::path::Path;

type Failure = Box<dyn std::error::Error>;

async fn status(client: &DaapClient, id: &str, cloud_id: u32) -> Result<(), Failure> {
    let nodes = client.library_items_raw().await?;
    let mut items = Vec::new();
    for node in &nodes {
        node.descendants("mlit", &mut items);
    }
    let item = items
        .into_iter()
        .find(|item| item.child("ulid").is_some_and(|node| node.text() == id))
        .ok_or("brano non trovato")?;
    for tag in ["aeCT", "aeCt", "ajly", "ajTS", "asac", "ascr", "asda"] {
        let value = item.child(tag).map(|node| match node.payload.len() {
            1 | 2 | 4 => format!("{:?}", node.payload),
            _ => DmapNode::text(node),
        });
        println!("{tag}: {value:?}");
    }
    for kind in [
        CloudAssetRequestType::TrackLyrics,
        CloudAssetRequestType::TrackArtwork,
    ] {
        match client
            .cloud_asset_info(1, kind, &[CloudAssetInfo::SagaId(cloud_id)])
            .await
        {
            Ok(info) => println!("{kind:?}: {info:#?}"),
            Err(error) => println!("{kind:?}: ERRORE {error}"),
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data_dir, id, command, rest @ ..] = args.as_slice() else {
        return Err("uso: <cartella dati> <i.xxx> <comando> [valore]".into());
    };
    let data_dir = Path::new(data_dir);
    let client = DaapClient::connect(data_dir).await?;
    let tags = client.track_tags(id).await?.ok_or("brano non trovato")?;
    println!("{} (miid {})", tags.title, tags.cloud_id);
    let value = || rest.first().ok_or("manca il valore");
    match command.as_str() {
        "status" => {}
        "put-lyrics" => {
            let assets = TrackAssets {
                lyrics: Some(value()?.clone()),
                ..Default::default()
            };
            track_assets::upload(data_dir, tags.cloud_id, assets).await?;
        }
        "put-artwork" => {
            let assets = TrackAssets {
                artwork: Some(std::fs::read(value()?)?),
                ..Default::default()
            };
            track_assets::upload(data_dir, tags.cloud_id, assets).await?;
        }
        "remove-lyrics" => {
            client
                .remove_track_asset(tags.cloud_id, TrackAssetKind::Lyrics)
                .await?;
        }
        "remove-artwork" => {
            client
                .remove_track_asset(tags.cloud_id, TrackAssetKind::Artwork)
                .await?;
        }
        other => return Err(format!("comando sconosciuto: {other}").into()),
    }
    status(&client, id, tags.cloud_id).await
}
