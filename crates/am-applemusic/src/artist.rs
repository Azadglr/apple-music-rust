//! The artist page of the web player.

use am_core::{Artwork, Track};
use reqwest::Method;
use serde_json::Value;

use crate::model::{ResourceList, SongResource};
use crate::{AppleClient, Result};

/// Every block of the page, asked for in one request.
const VIEWS: &str = "featured-release,latest-release,top-songs,featured-albums,full-albums,\
    singles,top-music-videos,featured-playlists,live-albums,compilation-albums,\
    appears-on-albums,similar-artists";

/// The shelves under the top songs, in the order of the web player.
const SHELVES: [(&str, CardShape); 9] = [
    ("featured-albums", CardShape::Cover),
    ("full-albums", CardShape::Cover),
    ("singles", CardShape::Cover),
    ("top-music-videos", CardShape::Video),
    ("featured-playlists", CardShape::Cover),
    ("live-albums", CardShape::Cover),
    ("compilation-albums", CardShape::Cover),
    ("appears-on-albums", CardShape::Cover),
    ("similar-artists", CardShape::Circle),
];

#[derive(Debug, Clone, Default)]
pub struct ArtistPage {
    pub name: String,
    /// The wide photo behind the name, twice as wide as it is tall.
    pub hero: Option<Artwork>,
    pub bio: Option<String>,
    pub born: Option<String>,
    pub origin: Option<String>,
    pub genre: Option<String>,
    /// The release shown beside the top songs.
    pub featured: Option<Featured>,
    pub top_title: String,
    pub top: Vec<Track>,
    /// Release year of each top song.
    pub top_years: Vec<String>,
    pub shelves: Vec<ArtistShelf>,
}

#[derive(Debug, Clone)]
pub struct Featured {
    pub heading: String,
    pub card: ArtistCard,
    pub date: String,
    pub tracks: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardShape {
    Cover,
    /// 16:9.
    Video,
    Circle,
}

#[derive(Debug, Clone)]
pub struct ArtistShelf {
    pub title: String,
    pub shape: CardShape,
    pub cards: Vec<ArtistCard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardLink {
    Album(String),
    Playlist(String),
    Artist {
        id: String,
        name: String,
    },
    /// Music videos open in the browser.
    Web(String),
}

#[derive(Debug, Clone)]
pub struct ArtistCard {
    pub title: String,
    pub subtitle: String,
    pub artwork: Option<Artwork>,
    pub link: CardLink,
}

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// An image of exactly `width` by `height`, cut around the center.
fn sized(url: &str, width: u32, height: u32) -> Artwork {
    Artwork {
        url_template: url
            .replace("{w}x{h}bb", &format!("{width}x{height}cc"))
            .replace("{w}", &width.to_string())
            .replace("{h}", &height.to_string())
            .replace("{c}", "cc")
            .replace("{f}", "jpg"),
        width: Some(width),
        height: Some(height),
    }
}

fn card(resource: &Value, shape: CardShape, view: &str) -> Option<ArtistCard> {
    let id = text(resource, "/id")?.to_string();
    let title = text(resource, "/attributes/name")?.to_string();
    let link = match text(resource, "/type")? {
        "albums" => CardLink::Album(id),
        "playlists" => CardLink::Playlist(id),
        "artists" => CardLink::Artist {
            id,
            name: title.clone(),
        },
        "music-videos" => CardLink::Web(text(resource, "/attributes/url")?.to_string()),
        _ => return None,
    };
    let subtitle = match link {
        CardLink::Playlist(_) => text(resource, "/attributes/curatorName"),
        CardLink::Artist { .. } => None,
        _ if view == "appears-on-albums" => text(resource, "/attributes/artistName"),
        _ => text(resource, "/attributes/releaseDate").and_then(|date| date.get(..4)),
    };
    let artwork = text(resource, "/attributes/artwork/url").map(|url| match shape {
        CardShape::Video => sized(url, 640, 360),
        _ => Artwork {
            url_template: url.replace("{c}", "cc").replace("{f}", "jpg"),
            width: None,
            height: None,
        },
    });
    Some(ArtistCard {
        title,
        subtitle: subtitle.unwrap_or_default().to_string(),
        artwork,
        link,
    })
}

/// `2026-09-24` as `24 set 2026`.
fn italian_date(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
    ];
    let mut parts = date.split('-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return date.to_string();
    };
    let month = month
        .parse::<usize>()
        .ok()
        .and_then(|month| month.checked_sub(1));
    match (
        month.and_then(|month| MONTHS.get(month)),
        day.parse::<u32>(),
    ) {
        (Some(month), Ok(day)) => format!("{day} {month} {year}"),
        _ => date.to_string(),
    }
}

/// The notes of Apple carry a few HTML tags.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut tag = false;
    for c in text.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
}

fn view<'a>(artist: &'a Value, name: &str) -> (&'a str, &'a [Value]) {
    let pointer = format!("/views/{name}");
    let Some(view) = artist.pointer(&pointer) else {
        return ("", &[]);
    };
    (
        text(view, "/attributes/title").unwrap_or_default(),
        view.pointer("/data")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice),
    )
}

fn parse(body: &Value) -> Option<ArtistPage> {
    let artist = body.pointer("/data/0")?;
    let attribute = |name: &str| text(artist, &format!("/attributes/{name}")).map(plain);
    let hero = text(
        artist,
        "/attributes/editorialArtwork/centeredFullscreenBackground/url",
    )
    .or_else(|| text(artist, "/attributes/artwork/url"))
    .map(|url| sized(url, 1600, 800));

    let featured = ["featured-release", "latest-release"]
        .iter()
        .find_map(|name| {
            let (heading, data) = view(artist, name);
            let release = data.first()?;
            let count = release
                .pointer("/attributes/trackCount")
                .and_then(Value::as_u64);
            Some(Featured {
                heading: heading.to_string(),
                card: card(release, CardShape::Cover, name)?,
                date: text(release, "/attributes/releaseDate")
                    .map(italian_date)
                    .unwrap_or_default(),
                tracks: match count {
                    Some(1) => "1 brano".to_string(),
                    Some(count) => format!("{count} brani"),
                    None => String::new(),
                },
            })
        });

    let (top_title, songs) = view(artist, "top-songs");
    let songs: ResourceList<SongResource> =
        serde_json::from_value(serde_json::json!({ "data": songs }))
            .map_err(|error| tracing::warn!(%error, "top songs unreadable"))
            .ok()?;

    let shelves = SHELVES
        .iter()
        .filter_map(|&(name, shape)| {
            let (title, data) = view(artist, name);
            let cards: Vec<ArtistCard> = data
                .iter()
                .filter_map(|resource| card(resource, shape, name))
                .collect();
            (!cards.is_empty()).then(|| ArtistShelf {
                title: title.to_string(),
                shape,
                cards,
            })
        })
        .collect();

    Some(ArtistPage {
        name: attribute("name")?,
        hero,
        bio: attribute("artistBio"),
        born: attribute("bornOrFormed"),
        origin: attribute("origin"),
        genre: text(artist, "/attributes/genreNames/0").map(str::to_string),
        featured,
        top_title: top_title.to_string(),
        top_years: songs
            .data
            .iter()
            .map(|song| {
                let date = song.attributes.release_date.as_deref();
                date.and_then(|date| date.get(..4))
                    .unwrap_or_default()
                    .to_string()
            })
            .collect(),
        top: songs.data.iter().map(SongResource::to_track).collect(),
        shelves,
    })
}

impl AppleClient {
    pub async fn artist_page(&self, id: &str) -> Result<ArtistPage> {
        let path = format!("/v1/catalog/{}/artists/{id}", self.config().storefront.0);
        let query = [
            ("views", VIEWS.to_string()),
            (
                "extend",
                "artistBio,bornOrFormed,editorialArtwork,origin".to_string(),
            ),
            ("l", self.config().language.clone()),
        ];
        let body: Value = self
            .request(Method::GET, &path, &query, false, None)
            .await?;
        parse(&body).ok_or_else(|| crate::AppleError::NoRendition(id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_keeps_the_order_of_the_web_player() {
        let album = json!({ "id": "1", "type": "albums", "attributes": {
            "name": "Uno", "releaseDate": "2026-09-24", "trackCount": 16 } });
        let artist = json!({ "id": "9", "type": "artists", "attributes": { "name": "Altro" } });
        let body = json!({ "data": [{
            "attributes": { "name": "Nome", "artistBio": "Pop <i>vero</i>" },
            "views": {
                "similar-artists": { "attributes": { "title": "Simili" }, "data": [artist] },
                "latest-release": { "attributes": { "title": "Ultima uscita" }, "data": [album] },
                "singles": { "attributes": { "title": "Singoli" }, "data": [] },
                "full-albums": { "attributes": { "title": "Album" }, "data": [album] },
            }
        }] });
        let page = parse(&body).expect("page");
        assert_eq!(page.bio.as_deref(), Some("Pop vero"));
        let titles: Vec<&str> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Album", "Simili"]);
        let featured = page.featured.expect("featured");
        assert_eq!(featured.date, "24 set 2026");
        assert_eq!(featured.tracks, "16 brani");
        assert_eq!(featured.card.link, CardLink::Album("1".into()));
    }
}

#[cfg(test)]
mod live {
    use crate::{AppleClient, ClientConfig, SessionStore};

    /// Reads the live page of `AM_ARTIST` with the saved session.
    #[tokio::test]
    #[ignore = "needs a signed-in account and the network"]
    async fn read_live_artist() {
        let session = std::env::var("AM_SESSION").expect("AM_SESSION");
        let id = std::env::var("AM_ARTIST").unwrap_or_else(|_| "159260351".into());
        let session = SessionStore::new(session).load().expect("session");
        let client = AppleClient::new(ClientConfig {
            storefront: am_core::Storefront::new(session.storefront.clone().expect("storefront")),
            language: "it".to_string(),
            ..Default::default()
        })
        .expect("client");
        client.set_credentials(session.credentials());
        client
            .ensure_token(std::time::Duration::from_secs(600))
            .await
            .expect("token");
        let page = client.artist_page(&id).await.expect("artist");
        println!("{}: {} brani", page.name, page.top.len());
        if let Some(featured) = &page.featured {
            println!("{}: {}", featured.heading, featured.card.title);
        }
        for shelf in &page.shelves {
            println!("{}: {}", shelf.title, shelf.cards.len());
        }
    }
}
