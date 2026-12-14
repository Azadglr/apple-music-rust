//! Prints one raw and one decrypted sample side by side, to see which ranges are
//! actually encrypted and which must stay clear.
//!
//! `cargo run -p am-applemusic --example sample -- <song-id>`

use am_applemusic::SessionStore;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let id = std::env::args().nth(1).expect("song id");
    let paths = am_config::Paths::resolve()?;
    let store = SessionStore::new(paths.data_dir.join("session.json"));
    let session = store.load().expect("login first");

    let config = am_applemusic::ClientConfig {
        storefront: am_core::Storefront::new(
            session.storefront.clone().unwrap_or_else(|| "it".into()),
        ),
        ..Default::default()
    };
    let client = am_applemusic::AppleClient::new(config)?;
    client.set_credentials(session.credentials());
    client.sign_in().await?;

    let song = client.song(&id).await?;
    let master_url = song
        .attributes
        .extended_asset_urls
        .and_then(|u| u.enhanced_hls)
        .expect("no hls");
    let master = am_applemusic::manifest::parse_master(&client.get_text(&master_url).await?);
    let rendition = am_applemusic::manifest::select_rendition(&master, true).expect("rendition");
    let base = url::Url::parse(&master_url)?;
    let media_url = base.join(&rendition.uri)?;
    let media = am_applemusic::manifest::parse_media(&client.get_text(media_url.as_str()).await?);

    println!("resa: {:?}", rendition.quality);
    println!(
        "segmenti: {} chiavi: {:?}",
        media.segments.len(),
        media.keys
    );
    for segment in media.segments.iter().take(3) {
        println!("  range={:?} key={:?}", segment.range, segment.key);
    }

    let first = media.segments.first().expect("segment");
    // tfdt of the first raw segments: tells whether each one restarts the timeline.
    for (index, segment) in media.segments.iter().take(3).enumerate() {
        let url = base.join(&segment.uri)?;
        let mut request = client.http_client().get(url);
        if let Some((len, Some(off))) = segment.range {
            let take = len.min(4096);
            request = request.header(
                reqwest::header::RANGE,
                format!("bytes={off}-{}", off + take - 1),
            );
        }
        let bytes = request.send().await?.bytes().await?;
        let text = String::from_utf8_lossy(&bytes);
        match text.find("tfdt") {
            Some(pos) => {
                let body = &bytes[pos + 4..(pos + 12).min(bytes.len())];
                println!("segmento {index} tfdt: {:02x?}", body);
            }
            None => println!("segmento {index}: nessun tfdt nei primi byte"),
        }
    }

    let url = base.join(&first.uri)?;
    let mut request = client.http_client().get(url);
    if let Some((len, Some(off))) = first.range {
        request = request.header(
            reqwest::header::RANGE,
            format!("bytes={off}-{}", off + len - 1),
        );
    }
    let raw = request.send().await?.bytes().await?.to_vec();
    let (fragment, _) = am_applemusic::fmp4::parse_fragment(&raw, 0)?.expect("fragment");
    println!(
        "moof={} sample_sizes={:?}",
        fragment.moof.len(),
        &fragment.sample_sizes[..5.min(fragment.sample_sizes.len())]
    );
    println!(
        "mdat_payload={} mdat_len={}",
        fragment.mdat_payload, fragment.mdat_len
    );

    let keys = am_applemusic::EmbeddedKeySource::embedded_binary()?;
    let key_uri = first.key.clone().expect("first segment key");
    use am_applemusic::key_source::KeySource;
    let template = keys.template(&id, &key_uri).await?;

    for (index, size) in fragment.sample_sizes.iter().take(3).enumerate() {
        let mut cursor = fragment.mdat_payload;
        for previous in fragment.sample_sizes.iter().take(index) {
            cursor += *previous as usize;
        }
        let len = (*size as usize).min(96);
        let cipher = &raw[cursor..cursor + len];
        let plain = am_fairplay::decrypt(&template, cipher);
        println!("\n--- campione {index} (primi {len} byte su {size}) ---");
        println!("cifrato : {}", hex(cipher));
        println!("decifrato: {}", hex(&plain));
        let changed = cipher
            .iter()
            .zip(plain.iter())
            .filter(|(a, b)| a != b)
            .count();
        println!("byte cambiati: {changed}/{len}");
    }

    // Compare a rebuilt fragment against the source bytes to isolate container damage.
    let second = &media.segments[1];
    let url = base.join(&second.uri)?;
    let (len, off) = second.range.expect("range");
    let off = off.expect("offset");
    let raw = client
        .http_client()
        .get(url)
        .header(
            reqwest::header::RANGE,
            format!("bytes={off}-{}", off + len - 1),
        )
        .send()
        .await?
        .bytes()
        .await?
        .to_vec();
    println!("segmento 1: attesi {len} byte, ricevuti {}", raw.len());
    let (frag, _) = am_applemusic::fmp4::parse_fragment(&raw, 0)?.expect("frag");
    let sizes_sum: u64 = frag.sample_sizes.iter().map(|s| u64::from(*s)).sum();
    println!(
        "campioni={} somma={} mdat_len={} payload={} moof_end={} raw={}",
        frag.sample_sizes.len(),
        sizes_sum,
        frag.mdat_len,
        frag.mdat_payload,
        frag.moof.len(),
        raw.len()
    );
    let payload = &raw[frag.mdat_payload..frag.mdat_payload + frag.mdat_len];
    let rebuilt = am_applemusic::fetch::rewrite_fragment(&raw, &frag, payload)?;
    println!(
        "\nmoof originale {} byte, ricostruito {} byte, totale ricostruito {}",
        frag.moof.len(),
        rebuilt.len() - payload.len() - 8,
        rebuilt.len()
    );
    println!("moof identico: {}", rebuilt.starts_with(&frag.moof));
    if let Some(pos) = rebuilt
        .iter()
        .zip(frag.moof.iter())
        .position(|(a, b)| a != b)
    {
        println!("prima differenza al byte {pos}");
        println!(
            "  originale: {:02x?}",
            &frag.moof[pos.saturating_sub(8)..(pos + 8).min(frag.moof.len())]
        );
        println!(
            "  ricostruito: {:02x?}",
            &rebuilt[pos.saturating_sub(8)..(pos + 8).min(frag.moof.len())]
        );
    }

    // Build a file with only fragment 1, to judge its content without fragment 0.
    let map = media.map.as_deref().expect("map");
    let map_url = base.join(map)?;
    let (map_len, map_off) = media.map_range.expect("map range");
    let map_off = map_off.expect("map offset");
    let init_raw = client
        .http_client()
        .get(map_url)
        .header(
            reqwest::header::RANGE,
            format!("bytes={map_off}-{}", map_off + map_len - 1),
        )
        .send()
        .await?
        .bytes()
        .await?
        .to_vec();
    let entry = am_applemusic::fmp4::parse_init(&init_raw)?;
    let init = am_applemusic::fmp4::retype_init(&init_raw, *b"alac", true)?;
    println!("init formato {:?}", entry.format);

    // Decrypt fragment 1 with its own key.
    let second_key = second.key.clone().expect("key");
    let second_template = keys.template(&id, &second_key).await?;
    let mut plain_payload = Vec::with_capacity(frag.mdat_len);
    let mut cursor = frag.mdat_payload;
    for size in &frag.sample_sizes {
        let take = (*size as usize).min(raw.len() - cursor);
        plain_payload.extend_from_slice(&am_fairplay::decrypt(
            &second_template,
            &raw[cursor..cursor + take],
        ));
        cursor += take;
    }
    let only_second = am_applemusic::fetch::rewrite_fragment(&raw, &frag, &plain_payload)?;
    let mut file = init.clone();
    file.extend_from_slice(&only_second);
    std::fs::write("seg1.m4a", &file)?;
    println!(
        "scritto seg1.m4a ({} byte, chiave {second_key})",
        file.len()
    );
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take(48)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}
