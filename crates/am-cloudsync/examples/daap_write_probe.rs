//! Probe esplicito per gli edit DAAP dei pin.
//!
//! `body` non invia nulla e stampa il DMAP che verrebbe spedito.
//! Le altre modalità modificano lo stato dell'account:
//!   append <playlist-id> [positionUUID]
//!   unpin <playlist-id>
//!   move <playlist-id> top|<positionUUID>
//!
//! Uso: `cargo run -p am-cloudsync --example daap_write_probe -- <cartella-dati> <azione> ...`

use am_cloudsync::daap::{DaapClient, PinEdit};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        anyhow::bail!("usage: <data-dir> body|append|unpin|move ...");
    }
    let client = DaapClient::connect(std::path::Path::new(&args[0])).await?;
    let snapshot = client.snapshot().await?;
    let action = args[1].as_str();
    if action == "snapshot" {
        println!(
            "revision={} playlists={} pins={}",
            snapshot.revision,
            snapshot.playlists.len(),
            snapshot.pins.len()
        );
        return Ok(());
    }
    let playlist_id = args
        .get(2)
        .ok_or_else(|| anyhow::anyhow!("serve il playlist-id"))?;
    let playlist = snapshot
        .playlist(playlist_id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("playlist DAAP non trovata: {playlist_id}"))?;
    let edit = match action {
        "body" => {
            let position = args
                .get(3)
                .cloned()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            PinEdit::append(playlist, position)
        }
        "append" => {
            let position = args
                .get(3)
                .cloned()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            PinEdit::append(playlist, position)
        }
        "unpin" => PinEdit::delete(playlist),
        "move" => {
            if snapshot.pin_for(&playlist).is_none() {
                anyhow::bail!("la playlist non è pinnata nel client nativo");
            }
            let after = args
                .get(3)
                .ok_or_else(|| anyhow::anyhow!("serve top o positionUUID"))?;
            if after == "top" {
                PinEdit::move_to_top_fresh(playlist)
            } else {
                PinEdit::move_after_fresh(playlist, after)
            }
        }
        _ => anyhow::bail!("azione sconosciuta: {action}"),
    };
    if action == "body" {
        let body = am_cloudsync::daap::build_pin_edit_body(
            &[edit],
            snapshot.revision,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as u32)
                .unwrap_or(0),
        )?;
        println!(
            "{}",
            body.iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        return Ok(());
    }
    let updated = client
        .write_pin_edits_with_snapshot(&snapshot, &[edit])
        .await?;
    println!("revision={} pins={}", updated.revision, updated.pins.len());
    for pin in &updated.pins {
        println!("{} | miid={}", pin.position_uuid, pin.cloud_id);
    }
    Ok(())
}
