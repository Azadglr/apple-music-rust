//! Prova reale di `ChangeTracks`: scrive BPM, stelle e commento su un brano,
//! li rilegge dal server e ripristina i valori di partenza.
//!
//! MODIFICA L'ACCOUNT: va lanciata solo con l'ok esplicito del proprietario.
//!
//! ```text
//! cargo run -p am-cloudsync --example daap_track_tags_roundtrip -- <cartella dati> <i.xxx>
//! ```

use am_cloudsync::daap::{ChangeTracksEdit, DaapClient, TrackMetadataEdit};
use am_cloudsync::track_tags::TrackTags;

type Failure = Box<dyn std::error::Error>;

async fn write(client: &DaapClient, edit: &TrackMetadataEdit) -> Result<(), Failure> {
    let request = ChangeTracksEdit {
        revision: client.current_revision().await?,
        session_id: 0,
        timestamp: None,
        aj_fa: None,
        aj_fl: None,
        tracks: vec![edit.clone()],
    };
    client.write_change_tracks_edit(1, &request).await?;
    Ok(())
}

/// Rilegge finché il server riporta l'edit; restituisce i campi mancanti.
async fn verify(
    client: &DaapClient,
    id: &str,
    edit: &TrackMetadataEdit,
) -> Result<(TrackTags, Vec<&'static str>), Failure> {
    let mut last = None;
    for wait in [0, 2, 4] {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let tags = client.track_tags(id).await?.ok_or("brano sparito")?;
        let missing = tags.missing_from(edit);
        let done = missing.is_empty();
        last = Some((tags, missing));
        if done {
            break;
        }
    }
    last.ok_or_else(|| "nessuna lettura".into())
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let mut args = std::env::args().skip(1);
    let data_dir = args.next().ok_or("manca la cartella dati")?;
    let id = args.next().ok_or("manca l'ID del brano (i.xxx)")?;
    let client = DaapClient::connect(std::path::Path::new(&data_dir)).await?;
    let before = client.track_tags(&id).await?.ok_or("brano non trovato")?;
    println!("prima: {before:#?}");

    let test = TrackMetadataEdit {
        bpm: Some(120),
        rating: Some(20),
        comment: Some("prova sync".into()),
        ..TrackMetadataEdit::new(before.cloud_id)
    };
    let restore = TrackMetadataEdit {
        bpm: Some(before.bpm),
        rating: Some(u16::from(before.rating)),
        comment: Some(before.comment.clone()),
        ..TrackMetadataEdit::new(before.cloud_id)
    };

    // Il ripristino parte comunque, anche se la scrittura o la lettura falliscono.
    let outcome = match write(&client, &test).await {
        Ok(()) => verify(&client, &id, &test).await,
        Err(error) => Err(error),
    };
    match &outcome {
        Ok((tags, missing)) => println!(
            "scritto: bpm={} stelle={} commento={:?} mancanti={missing:?}",
            tags.bpm, tags.rating, tags.comment
        ),
        Err(error) => println!("scrittura non verificata: {error}"),
    }

    write(&client, &restore).await?;
    let (after, missing) = verify(&client, &id, &restore).await?;
    println!("ripristino: mancanti={missing:?}");
    let same = after
        == TrackTags {
            play_count: after.play_count,
            last_played: after.last_played,
            ..before
        };
    println!("tutti i tag uguali a prima: {same}");
    if !same {
        println!("dopo: {after:#?}");
    }
    Ok(())
}
