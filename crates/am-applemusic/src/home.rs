//! The sections of the web player's Home and the charts.

use am_core::{Artwork, Track};
use reqwest::Method;
use serde_json::Value;

use crate::model::{ResourceList, SongResource};
use crate::{AppleClient, Result};

/// One page of a radio station. Apple's `next` link is kept so the UI can
/// ask for more tracks only when the current queue is about to finish.
#[derive(Debug, Clone)]
pub struct StationPage {
    pub tracks: Vec<Track>,
    pub next: Option<String>,
}

impl StationPage {
    fn from_list(list: ResourceList<SongResource>) -> Self {
        Self {
            tracks: list.data.iter().map(SongResource::to_track).collect(),
            next: list.next,
        }
    }

    fn from_body(body: Value) -> Result<Self> {
        // Some web responses put the continuation on the station's tracks
        // relationship instead of on the outer resource list. Apple also uses
        // `{ "href": ... }` objects where ResourceList expects a string.
        let next = nested_next(&body);
        let mut normalized = body;
        normalize_links(&mut normalized);
        let list: ResourceList<SongResource> = serde_json::from_value(normalized)?;
        let mut page = Self::from_list(list);
        page.next = next.or(page.next).filter(|next| !next.is_empty());
        Ok(page)
    }
}

fn continuation_link(value: &Value) -> Option<String> {
    value
        .as_str()
        .or_else(|| value.get("href").and_then(Value::as_str))
        .or_else(|| value.get("url").and_then(Value::as_str))
        .filter(|link| !link.is_empty())
        .map(str::to_string)
}

/// ResourceList uses strings for `next` and `href`, while the web player can
/// return link objects. Normalize only those two fields, including nested
/// relationships, before deserializing the station resources.
fn normalize_links(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches!(key.as_str(), "next" | "href")
                    && !child.is_string()
                    && !child.is_null()
                {
                    *child = continuation_link(child)
                        .map(Value::String)
                        .unwrap_or(Value::Null);
                }
                normalize_links(child);
            }
        }
        Value::Array(items) => {
            for child in items {
                normalize_links(child);
            }
        }
        _ => {}
    }
}

/// Finds the continuation in the envelopes used by the station endpoint.
fn nested_next(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(next) = map.get("next").and_then(continuation_link) {
                return Some(next);
            }
            ["links", "meta", "relationships", "tracks", "data"]
                .iter()
                .find_map(|key| map.get(*key).and_then(nested_next))
        }
        Value::Array(items) => items.iter().find_map(nested_next),
        _ => None,
    }
}

/// One shelf of Home.
#[derive(Debug, Clone, Default)]
pub struct HomeSection {
    pub title: String,
    /// The web player draws these with larger cards.
    pub hero: bool,
    pub items: Vec<HomeItem>,
    /// Songs of a chart; empty for the other shelves.
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Playlist,
    Album,
    Station,
    /// A page only Apple's site can show: the id is its address.
    Link,
}

#[derive(Debug, Clone)]
pub struct HomeItem {
    pub kind: ItemKind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub artwork: Option<Artwork>,
    /// HLS master playlist of the animated cover, when there is one.
    pub motion: Option<String>,
}

/// What the web player asks for when it opens Home.
const HOME_QUERY: [(&str, &str); 8] = [
    ("name", "listen-now"),
    ("platform", "web"),
    ("with", "friendsMix,library,social"),
    ("include[personal-recommendation]", "primary-content"),
    ("include[albums]", "artists"),
    ("extend", "editorialArtwork,editorialNotes,editorialVideo"),
    ("art[url]", "f"),
    (
        "types",
        "activities,albums,apple-curators,artists,curators,editorial-items,library-albums,\
         library-playlists,music-movies,music-videos,playlists,stations,tv-episodes,tv-shows,\
         uploaded-videos,social-profiles",
    ),
];

impl AppleClient {
    /// Home as the web player receives it: needs the account cookie.
    pub async fn home_json(&self) -> Result<serde_json::Value> {
        let mut query: Vec<(&str, String)> = HOME_QUERY
            .iter()
            .map(|(key, value)| (*key, value.to_string()))
            .collect();
        query.push(("l", self.config().language.clone()));
        // Apple refuses the request without the listener's offset, e.g. `+01:00`.
        query.push(("timezone", chrono::Local::now().format("%:z").to_string()));
        self.request(Method::GET, "/v1/me/recommendations", &query, true, None)
            .await
    }

    /// Top playlists, songs, albums and city charts of the storefront.
    pub async fn charts_json(&self) -> Result<serde_json::Value> {
        let path = format!("/v1/catalog/{}/charts", self.config().storefront.0);
        let query = [
            ("types", "playlists,albums,songs".to_string()),
            ("with", "cityCharts,dailyGlobalTopCharts".to_string()),
            ("chart", "most-played".to_string()),
            ("limit", "20".to_string()),
            ("l", self.config().language.clone()),
        ];
        self.request(Method::GET, &path, &query, false, None).await
    }
}

impl AppleClient {
    /// Home followed by the charts. The charts need no account, so they are
    /// shown even when the personal shelves cannot be read.
    pub async fn home(&self) -> Result<Vec<HomeSection>> {
        let (personal, charts) = tokio::join!(self.home_json(), self.charts_json());
        let mut sections = match &personal {
            Ok(body) => personal_sections(body),
            Err(error) => {
                tracing::warn!(%error, "home shelves unavailable");
                Vec::new()
            }
        };
        match charts {
            Ok(body) => sections.extend(chart_sections(&body)),
            Err(error) if sections.is_empty() => return Err(error),
            Err(error) => tracing::warn!(%error, "charts unavailable"),
        }
        match personal {
            Err(error) if sections.is_empty() => Err(error),
            _ => Ok(sections),
        }
    }

    /// The next songs of a radio station.
    ///
    /// MusicKit repeats this POST instead of following the response's `next`
    /// link: every call asks the service for the following batch. The tracks
    /// station controller asks for one song per continuation, while the first
    /// page asks for ten.
    pub async fn station_page(&self, id: &str, next: Option<&str>) -> Result<StationPage> {
        let path = format!("/v1/me/stations/next-tracks/{id}");
        let limit = if next.is_some() { "1" } else { "10" };
        let query = [
            ("limit", limit.to_string()),
            ("l", self.config().language.clone()),
        ];
        let body: Value = self
            .request(Method::POST, &path, &query, true, None)
            .await?;
        let mut page = StationPage::from_body(body)?;
        // A non-empty batch is another continuation opportunity. In
        // particular, do not turn an identical `next` URL into the end of the
        // station: the service generates the following batch on the next POST.
        page.next = (!page.tracks.is_empty()).then(|| path.clone());
        Ok(page)
    }

    /// The first page of a station, retained for callers that only need tracks.
    pub async fn station_tracks(&self, id: &str) -> Result<Vec<Track>> {
        Ok(self.station_page(id, None).await?.tracks)
    }
}

pub(crate) fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

pub(crate) fn list<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Apple's templates also leave the crop and the format to the caller.
fn artwork(resource: &Value) -> Option<Artwork> {
    let url = text(resource, "/attributes/artwork/url")?;
    Some(Artwork {
        url_template: url.replace("{c}", "cc").replace("{f}", "jpg"),
        width: None,
        height: None,
    })
}

/// A card for what the app can open or play. Editorial pages, concerts and live
/// radio have nowhere to lead, so they are left out.
pub(crate) fn item(resource: &Value) -> Option<HomeItem> {
    let kind = match text(resource, "/type")? {
        "playlists" | "library-playlists" => ItemKind::Playlist,
        "albums" => ItemKind::Album,
        "stations" if resource.pointer("/attributes/isLive") != Some(&Value::Bool(true)) => {
            ItemKind::Station
        }
        _ => return None,
    };
    let subtitle = match kind {
        ItemKind::Album => text(resource, "/attributes/artistName"),
        ItemKind::Playlist => text(resource, "/attributes/curatorName"),
        ItemKind::Station => text(resource, "/meta/reason/stringForDisplay"),
        ItemKind::Link => None,
    };
    Some(HomeItem {
        subtitle: subtitle
            .unwrap_or(match kind {
                ItemKind::Album => "Album",
                ItemKind::Playlist => "Playlist",
                ItemKind::Station => "Stazione",
                ItemKind::Link => "Apple Music",
            })
            .to_string(),
        kind,
        id: text(resource, "/id")?.to_string(),
        title: text(resource, "/attributes/name")?.to_string(),
        artwork: artwork(resource),
        motion: resource
            .pointer("/attributes/editorialVideo")
            .and_then(crate::motion::square_of),
    })
}

fn personal_sections(body: &Value) -> Vec<HomeSection> {
    list(body, "/data")
        .iter()
        .filter_map(|shelf| {
            let items: Vec<HomeItem> = list(shelf, "/relationships/contents/data")
                .iter()
                .filter_map(item)
                .collect();
            (!items.is_empty()).then(|| HomeSection {
                title: text(shelf, "/attributes/title/stringForDisplay")
                    .unwrap_or("Per te")
                    .to_string(),
                hero: text(shelf, "/attributes/display/kind") == Some("MusicNotesHeroShelf"),
                items,
                tracks: Vec::new(),
            })
        })
        .collect()
}

fn chart_sections(body: &Value) -> Vec<HomeSection> {
    let mut sections = Vec::new();
    for key in [
        "dailyGlobalTopCharts",
        "playlists",
        "cityCharts",
        "songs",
        "albums",
    ] {
        for chart in list(body, &format!("/results/{key}")) {
            let data = list(chart, "/data");
            let (items, tracks) = if key == "songs" {
                let tracks = data
                    .iter()
                    .filter_map(|song| serde_json::from_value::<SongResource>(song.clone()).ok())
                    .map(|song| song.to_track())
                    .collect();
                (Vec::new(), tracks)
            } else {
                (data.iter().filter_map(item).collect(), Vec::new())
            };
            let section = HomeSection {
                title: text(chart, "/name").unwrap_or("Classifiche").to_string(),
                hero: false,
                items,
                tracks,
            };
            if !section.items.is_empty() || !section.tracks.is_empty() {
                sections.push(section);
            }
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shelves_keep_what_the_app_can_open_in_apple_order() {
        let body = json!({"data": [
            {
                "attributes": {
                    "title": {"stringForDisplay": "Playlist per te"},
                    "display": {"kind": "MusicNotesHeroShelf"}
                },
                "relationships": {"contents": {"data": [
                    {"id": "pl.1", "type": "playlists", "attributes": {
                        "name": "Mix", "curatorName": "Apple Music",
                        "artwork": {"url": "https://a/{w}x{h}{c}.{f}"}
                    }},
                    {"id": "9", "type": "editorial-items", "attributes": {"name": "Guida"}},
                    {"id": "ra.live", "type": "stations",
                     "attributes": {"name": "Radio 1", "isLive": true}}
                ]}}
            },
            {
                "attributes": {"title": {"stringForDisplay": "Concerti"}},
                "relationships": {"contents": {"data": [
                    {"id": "9", "type": "editorial-items", "attributes": {}}
                ]}}
            }
        ]});

        let sections = personal_sections(&body);

        assert_eq!(sections.len(), 1);
        assert!(sections[0].hero);
        assert_eq!(sections[0].items.len(), 1);
        assert_eq!(sections[0].items[0].kind, ItemKind::Playlist);
        assert_eq!(
            sections[0].items[0]
                .artwork
                .as_ref()
                .map(|art| art.sized(256)),
            Some("https://a/256x256cc.jpg".to_string())
        );
    }

    #[test]
    fn station_page_keeps_the_continuation_link() {
        let list: ResourceList<SongResource> = serde_json::from_value(json!({
            "data": [],
            "next": "/v1/me/stations/next-tracks/ra.1?offset=10"
        }))
        .expect("station page");
        let page = StationPage::from_list(list);
        assert!(page.tracks.is_empty());
        assert_eq!(
            page.next.as_deref(),
            Some("/v1/me/stations/next-tracks/ra.1?offset=10")
        );
    }

    #[test]
    fn station_page_reads_a_relationship_continuation() {
        let body = json!({"data": [{
            "id": "1",
            "type": "songs",
            "relationships": {"tracks": {
                "next": "/v1/me/stations/next-tracks/ra.1?cursor=next"
            }}
        }]});
        let page = StationPage::from_body(body).expect("station page");
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(
            page.next.as_deref(),
            Some("/v1/me/stations/next-tracks/ra.1?cursor=next")
        );
    }

    #[test]
    fn charts_keep_songs_as_tracks() {
        let body = json!({"results": {
            "songs": [{"name": "Top brani", "data": [
                {"id": "1", "type": "songs", "attributes": {"name": "Uno"}}
            ]}],
            "playlists": [{"name": "Top playlist", "data": [
                {"id": "pl.2", "type": "playlists", "attributes": {"name": "Virale"}}
            ]}]
        }});

        let sections = chart_sections(&body);

        assert_eq!(sections[0].title, "Top playlist");
        assert_eq!(sections[0].items[0].title, "Virale");
        assert_eq!(sections[1].tracks[0].title, "Uno");
    }
}

#[cfg(test)]
mod station_http_tests {
    use super::*;
    use crate::{auth::Credentials, ClientConfig};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn station_continuation_repeats_post_instead_of_following_next() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for id in 1..=3 {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.expect("request");
                requests.push(String::from_utf8_lossy(&buffer[..read]).into_owned());
                let body = format!(
                    r#"{{"data":[{{"id":"{id}","type":"songs","attributes":{{"name":"Song {id}"}}}}],"next":{{"href":"/v1/me/stations/next-tracks/ra.1?offset=10"}}}}"#
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(), body
                );
                socket.write_all(response.as_bytes()).await.expect("response");
            }
            requests
        });

        let client = AppleClient::new(ClientConfig {
            host: format!("http://{address}"),
            timeout: std::time::Duration::from_secs(2),
            ..ClientConfig::default()
        })
        .expect("client");
        client.set_credentials(Credentials::new("developer"));
        client.set_user_token("user");

        let mut page = client.station_page("ra.1", None).await.expect("first page");
        assert_eq!(page.tracks[0].id.as_str(), "1");
        for expected in 2..=3 {
            let next = page.next.clone();
            page = client
                .station_page("ra.1", next.as_deref())
                .await
                .expect("continuation page");
            assert_eq!(page.tracks[0].id.as_str(), expected.to_string());
            assert!(page.next.is_some());
        }

        let requests = server.await.expect("server task");
        assert_eq!(requests.len(), 3);
        for (index, request) in requests.into_iter().enumerate() {
            assert!(request.starts_with("POST /v1/me/stations/next-tracks/ra.1?"));
            let expected_limit = if index == 0 { "limit=10" } else { "limit=1" };
            assert!(request.contains(expected_limit), "request: {request}");
            assert!(!request.contains("offset="), "request: {request}");
        }
    }
}

#[cfg(test)]
mod live {
    use crate::{AppleClient, ClientConfig, SessionStore};

    /// Writes the live answers to `AM_DUMP_DIR`, using the saved session.
    #[tokio::test]
    #[ignore = "needs a signed-in account and the network"]
    async fn dump_home() {
        let session = std::env::var("AM_SESSION").expect("AM_SESSION");
        let out = std::path::PathBuf::from(std::env::var("AM_DUMP_DIR").expect("AM_DUMP_DIR"));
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
        match client.home().await {
            Ok(sections) => {
                for section in &sections {
                    println!(
                        "{}: {} card, {} brani",
                        section.title,
                        section.items.len(),
                        section.tracks.len()
                    );
                }
                let station = sections
                    .iter()
                    .flat_map(|section| &section.items)
                    .find(|item| item.kind == super::ItemKind::Station);
                if let Some(station) = station {
                    match client.station_tracks(&station.id).await {
                        Ok(tracks) => println!("stazione: {} brani", tracks.len()),
                        Err(error) => println!("stazione: {error}"),
                    }
                }
            }
            Err(error) => println!("home: {error}"),
        }
        for (name, body) in [
            ("home.json", client.home_json().await),
            ("charts.json", client.charts_json().await),
        ] {
            match body {
                Ok(body) => std::fs::write(out.join(name), body.to_string()).expect("write"),
                Err(error) => println!("{name}: {error}"),
            }
        }
    }
}
