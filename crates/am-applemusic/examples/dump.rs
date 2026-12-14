//! Prints the manifest chain for a song, for debugging the parser.
//!
//! `cargo run -p am-applemusic --example dump -- <song-id>`

use am_applemusic::SessionStore;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let id = std::env::args().nth(1).expect("song id");
    let paths = am_config::Paths::resolve()?;
    let store = SessionStore::new(paths.data_dir.join("session.json"));
    let session = store.load().expect("session: run --login first");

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
        .expect("no enhancedHls");
    println!("MASTER {master_url}");

    let master = client.get_text(&master_url).await?;
    println!("--- master ---\n{master}\n--- end master ---");

    let parsed = am_applemusic::manifest::parse_master(&master);
    for rendition in &parsed.renditions {
        println!(
            "rendition group={} uri={} quality={:?}",
            rendition.group_id, rendition.uri, rendition.quality
        );
    }

    let chosen = am_applemusic::manifest::select_rendition(&parsed, true).expect("rendition");
    let base = url::Url::parse(&master_url)?;
    let media_url = base.join(&chosen.uri)?;
    println!("MEDIA {media_url}");
    let media = client.get_text(media_url.as_str()).await?;
    println!(
        "--- media (first 2000) ---\n{}",
        &media.chars().take(2000).collect::<String>()
    );
    let media_parsed = am_applemusic::manifest::parse_media(&media);
    println!(
        "segments={} keys={} map={:?}",
        media_parsed.segments.len(),
        media_parsed.keys.len(),
        media_parsed.map
    );
    for segment in media_parsed.segments.iter().take(6) {
        println!(
            "segment range={:?} dur={:?} uri={}",
            segment.range, segment.duration, segment.uri
        );
    }

    if std::env::args().nth(2).as_deref() == Some("fetch") {
        let keys = am_applemusic::EmbeddedKeySource::embedded_binary()?;
        let out = std::path::Path::new("dump-out.m4a");
        let job = am_applemusic::fetch::FetchJob {
            http: client.http_client(),
            master_url: master_url.clone(),
            adam_id: id.clone(),
            quality: Some(chosen.quality),
            keys: &keys,
            max_bytes: None,
            prefer_high_res: true,
        };
        let report = am_applemusic::fetch::fetch_track(&job, out, |_, _| {}).await?;
        println!("FETCHED {:?} bytes={}", report.quality, report.bytes);
        let data = std::fs::read(out)?;
        println!("head: {:02x?}", &data[..data.len().min(64)]);
        println!("init parse: {:?}", am_applemusic::fmp4::parse_init(&data));
    }
    if std::env::args().nth(2).as_deref() == Some("init") {
        let url = base.join(media_parsed.map.as_deref().expect("map"))?;
        let http = client.http_client();
        let mut request = http.get(url);
        if let Some((len, Some(off))) = media_parsed.map_range {
            request = request.header(
                reqwest::header::RANGE,
                format!("bytes={off}-{}", off + len - 1),
            );
        }
        let raw = request.send().await?.bytes().await?;
        println!(
            "INIT len={} head={:02x?}",
            raw.len(),
            &raw[..raw.len().min(48)]
        );
        println!("parse_init: {:?}", am_applemusic::fmp4::parse_init(&raw));
        let text = String::from_utf8_lossy(&raw);
        for fourcc in ["enca", "alac", "sinf", "wave", "mp4a", "esds"] {
            if let Some(pos) = text.find(fourcc) {
                println!("found {fourcc} at {pos}");
            }
        }
        std::fs::write("dump-init.mp4", &raw)?;
        println!("wrote dump-init.mp4 ({} byte)", raw.len());
    }
    Ok(())
}
