//! Animated album covers ("motion artwork").
//!
//! The documented Apple Music API does not describe them; the web player asks its
//! own host for `extend=editorialVideo` on an album, and so does this module.
//! Many albums have none.

use reqwest::Method;
use serde_json::Value;

use crate::client::AppleClient;
use crate::error::Result;

/// Width of the cover video: the player draws it at about this size.
const WIDTH: u32 = 480;

/// Larger previews of a music video are not downloaded.
const MAX_PREVIEW: u64 = 40 * 1024 * 1024;

/// Square renditions first: the player draws the cover in a square.
const SQUARE_KEYS: [&str; 2] = ["motionDetailSquare", "motionSquareVideo1x1"];

impl AppleClient {
    /// The animated cover of the song as one H.264 MP4 file, about 3 MB.
    pub async fn motion_video(&self, song_id: &str) -> Result<Option<Vec<u8>>> {
        let Some(master) = self.motion_artwork(song_id).await? else {
            return Ok(None);
        };
        self.motion_file(&master, WIDTH).await
    }

    /// The animated cover behind `key`: either the address of an HLS master
    /// playlist, or `albums/{id}` and `playlists/{id}` of the catalog. The file
    /// is at least `width` wide when Apple has one that large.
    pub async fn cover_motion(&self, key: &str, width: u32) -> Result<Option<Vec<u8>>> {
        if key.starts_with("https://") {
            return self.motion_file(key, width).await;
        }
        let storefront = self.config().storefront.0.clone();
        let collection: Value = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{storefront}/{key}"),
                &[("extend", "editorialVideo".to_string())],
                false,
                None,
            )
            .await?;
        match square_video(&collection) {
            Some(master) => self.motion_file(&master, width).await,
            None => Ok(None),
        }
    }

    /// The half minute preview of the music video of the song, as one MP4 file.
    /// Many songs have no video, and some previews are too large to be kept.
    pub async fn video_preview(&self, song_id: &str) -> Result<Option<Vec<u8>>> {
        let storefront = self.config().storefront.0.clone();
        let song: Value = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{storefront}/songs/{song_id}"),
                &[("include", "music-videos".to_string())],
                false,
                None,
            )
            .await?;
        let Some(url) = preview_of(&song) else {
            return Ok(None);
        };
        let response = self.public(&url).await?;
        if response
            .content_length()
            .is_some_and(|size| size > MAX_PREVIEW)
        {
            return Ok(None);
        }
        Ok(Some(response.bytes().await?.to_vec()))
    }

    async fn motion_file(&self, master: &str, width: u32) -> Result<Option<Vec<u8>>> {
        let playlist = self.public(master).await?.text().await?;
        let Some(variant) = pick_variant(&playlist, master, width) else {
            return Ok(None);
        };
        let playlist = self.public(&variant).await?.text().await?;
        let Some(file) = single_file(&playlist, &variant) else {
            return Ok(None);
        };
        Ok(Some(self.public(&file).await?.bytes().await?.to_vec()))
    }

    /// The video host takes no credentials.
    async fn public(&self, url: &str) -> Result<reqwest::Response> {
        Ok(self
            .http_client()
            .get(url)
            .send()
            .await?
            .error_for_status()?)
    }

    /// The HLS master playlist of the animated cover of the album that holds
    /// the catalog song `song_id`, if Apple has one.
    pub async fn motion_artwork(&self, song_id: &str) -> Result<Option<String>> {
        let storefront = self.config().storefront.0.clone();
        let song: Value = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{storefront}/songs/{song_id}"),
                &[("include", "albums".to_string())],
                false,
                None,
            )
            .await?;
        let Some(album) = song
            .pointer("/data/0/relationships/albums/data/0/id")
            .and_then(Value::as_str)
        else {
            return Ok(None);
        };
        let album: Value = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{storefront}/albums/{album}"),
                &[("extend", "editorialVideo".to_string())],
                false,
                None,
            )
            .await?;
        Ok(square_video(&album))
    }
}

fn absolute(base: &str, uri: &str) -> Option<String> {
    Some(reqwest::Url::parse(base).ok()?.join(uri).ok()?.to_string())
}

/// The smallest H.264 rendition at least `wanted` wide, or the widest one.
fn pick_variant(master: &str, base: &str, wanted: u32) -> Option<String> {
    let mut lines = master.lines();
    let mut variants = Vec::new();
    while let Some(line) = lines.next() {
        let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") else {
            continue;
        };
        if !attributes.contains("avc1") {
            continue;
        }
        let value = |key: &str| {
            attributes
                .split(',')
                .find_map(|attribute| attribute.strip_prefix(key))
        };
        let width: u32 = value("RESOLUTION=")?.split('x').next()?.parse().ok()?;
        let bandwidth = value("BANDWIDTH=")
            .and_then(|value| value.parse().ok())
            .unwrap_or(u32::MAX);
        variants.push((width, bandwidth, lines.next()?));
    }
    variants.sort();
    let chosen = variants
        .iter()
        .find(|(width, ..)| *width >= wanted)
        .or_else(|| variants.last())?;
    absolute(base, chosen.2)
}

/// The file every segment of a media playlist is a byte range of.
fn single_file(playlist: &str, base: &str) -> Option<String> {
    let map = playlist
        .lines()
        .find_map(|line| line.strip_prefix("#EXT-X-MAP:URI=\""))?;
    let file = map.split('"').next()?;
    let same = playlist
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .all(|line| line.trim() == file);
    if !same {
        return None;
    }
    absolute(base, file)
}

/// The preview file of the first music video of a song.
fn preview_of(song: &Value) -> Option<String> {
    song.pointer("/data/0/relationships/music-videos/data")?
        .as_array()?
        .iter()
        .filter_map(|video| video.pointer("/attributes/previews/0/url")?.as_str())
        .find(|url| url.starts_with("https://") && !url.contains(".m3u8"))
        .map(str::to_string)
}

fn square_video(collection: &Value) -> Option<String> {
    square_of(collection.pointer("/data/0/attributes/editorialVideo")?)
}

/// The square animation among those of an `editorialVideo` attribute.
pub(crate) fn square_of(videos: &Value) -> Option<String> {
    SQUARE_KEYS
        .iter()
        .find_map(|key| videos.get(key)?.get("video")?.as_str())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_square_video_of_an_album() {
        let album = serde_json::json!({"data": [{"attributes": {"editorialVideo": {
            "motionDetailTall": {"video": "tall.m3u8"},
            "motionSquareVideo1x1": {"video": "square.m3u8"}
        }}}]});
        assert_eq!(square_video(&album).as_deref(), Some("square.m3u8"));
    }

    #[test]
    fn picks_the_small_h264_rendition() {
        let master = "#EXTM3U\n\
            #EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=1,BANDWIDTH=900,CODECS=\"hvc1\",RESOLUTION=486x486\nhevc.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2800,CODECS=\"avc1.64001f\",RESOLUTION=768x768\nbig.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1200,CODECS=\"avc1.64001f\",RESOLUTION=486x486\nheavy.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=890,CODECS=\"avc1.64001f\",RESOLUTION=486x486\nlight.m3u8\n";
        let picked = pick_variant(master, "https://host/a/master.m3u8", WIDTH);
        assert_eq!(picked.as_deref(), Some("https://host/a/light.m3u8"));
    }

    #[test]
    fn reads_the_file_behind_the_segments() {
        let playlist = "#EXT-X-MAP:URI=\"v.mp4\",BYTERANGE=\"8@0\"\n#EXTINF:1,\nv.mp4\n";
        let file = single_file(playlist, "https://host/a/b.m3u8");
        assert_eq!(file.as_deref(), Some("https://host/a/v.mp4"));
        assert_eq!(
            single_file("#EXT-X-MAP:URI=\"v.mp4\"\nother.mp4\n", "https://h/"),
            None
        );
    }

    #[test]
    fn reads_the_preview_of_a_music_video() {
        let song = serde_json::json!({"data": [{"relationships": {"music-videos": {"data": [
            {"attributes": {"previews": []}},
            {"attributes": {"previews": [{"url": "https://host/clip.m4v"}]}}
        ]}}}]});
        assert_eq!(preview_of(&song).as_deref(), Some("https://host/clip.m4v"));
        assert_eq!(preview_of(&serde_json::json!({"data": [{}]})), None);
    }

    /// Needs AM_SESSION; AM_TERM is a song to search and AM_CLIP a file to write.
    #[tokio::test]
    #[ignore = "needs a signed-in account and the network"]
    async fn downloads_a_live_preview() {
        let path = std::env::var("AM_SESSION").expect("AM_SESSION");
        let session = crate::SessionStore::new(path).load().expect("session");
        let client = AppleClient::new(crate::ClientConfig {
            storefront: am_core::Storefront::new(session.storefront.clone().expect("storefront")),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(session.credentials());
        client
            .ensure_token(std::time::Duration::from_secs(600))
            .await
            .expect("token");
        let term = std::env::var("AM_TERM").unwrap_or_else(|_| "blinding lights".into());
        let sections = client.search_page(&term).await.expect("search");
        let songs: Vec<_> = sections
            .iter()
            .flat_map(|section| &section.items)
            .filter(|item| item.track.is_some())
            .take(4)
            .collect();
        for song in songs {
            let clip = client.video_preview(&song.id).await.expect("request");
            println!("{} {:?} bytes", song.title, clip.as_ref().map(Vec::len));
            if let (Some(clip), Ok(path)) = (clip, std::env::var("AM_CLIP")) {
                std::fs::write(path, clip).expect("write");
                break;
            }
        }
    }

    #[test]
    fn an_album_without_video_has_none() {
        let album = serde_json::json!({"data": [{"attributes": {}}]});
        assert_eq!(square_video(&album), None);
    }
}
