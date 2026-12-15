//! Apple Music web API client.
//!
//! Two hosts are in play and the distinction matters:
//!
//! | Host | Endpoints |
//! |---|---|
//! | `amp-api.music.apple.com` | everything the **web player** uses, including `extend=extendedAssetUrls` and `l=` |
//! | `api.music.apple.com` | the documented public host; same resources, fewer web-only extras |
//!
//! `amp-api` is the default because lossless discovery needs its extensions. Every
//! request carries the browser `Origin`/`User-Agent` pair Apple expects; without them
//! the host answers `403`.
//!
//! The client never retries blindly: 429 and 5xx are retried with backoff, 401 forces
//! a token refresh once, and 404 is returned as-is because it usually means "not
//! licensed in this storefront".

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use am_core::Storefront;
use parking_lot::RwLock;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, COOKIE, ORIGIN, USER_AGENT};
use reqwest::{Client, Method, Response, StatusCode};
use serde::de::DeserializeOwned;

use crate::auth::{self, Credentials};
use crate::error::{AppleError, Result};
use crate::model::{
    AlbumResource, ArtistResource, LyricsBody, PlaylistResource, SearchResponse, SongResource,
};

/// Web-flavoured API host.
pub const AMP_HOST: &str = "https://amp-api.music.apple.com";
/// Documented public host.
pub const PUBLIC_HOST: &str = "https://api.music.apple.com";
/// Everything requests sends this.
pub const BROWSER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Client configuration.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub host: String,
    pub storefront: Storefront,
    /// `l=` for localized metadata.
    pub language: String,
    pub max_retries: u32,
    pub base_backoff: Duration,
    pub timeout: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            host: AMP_HOST.to_string(),
            storefront: Storefront::default(),
            language: "en-US".to_string(),
            max_retries: 3,
            base_backoff: Duration::from_millis(400),
            timeout: Duration::from_secs(30),
        }
    }
}

pub struct AppleClient {
    http: Client,
    creds: Arc<RwLock<Credentials>>,
    config: ClientConfig,
}

impl std::fmt::Debug for AppleClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppleClient")
            .field("host", &self.config.host)
            .field("storefront", &self.config.storefront)
            .finish()
    }
}

impl AppleClient {
    pub fn new(mut config: ClientConfig) -> Result<Self> {
        if config.max_retries == 0 {
            config.max_retries = 1;
        }
        let http = Client::builder()
            .timeout(config.timeout)
            .connect_timeout(Duration::from_secs(10))
            .user_agent(BROWSER_AGENT)
            .build()?;
        Ok(Self {
            http,
            creds: Arc::new(RwLock::new(Credentials::new(""))),
            config,
        })
    }

    pub fn config(&self) -> &ClientConfig {
        &self.config
    }

    /// Replaces the credentials (after sign-in or token load).
    pub fn set_credentials(&self, creds: Credentials) {
        *self.creds.write() = creds;
    }

    pub fn credentials(&self) -> Credentials {
        self.creds.read().clone()
    }

    /// Shares the underlying HTTP client (connection pool reuse).
    pub fn http_client(&self) -> Client {
        self.http.clone()
    }

    /// Signs in: scrapes the developer token from the public web bundle.
    ///
    /// This is exactly the flow the web player performs on our behalf, no more.
    pub async fn sign_in(&self) -> Result<()> {
        let html: String = self
            .http
            .get(auth::WEB_ORIGIN)
            .header(USER_AGENT, BROWSER_AGENT)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        let path = auth::find_bundle_path(&html).ok_or(AppleError::TokenNotFound)?;
        let bundle = auth::bundle_url(&path)?;
        let js: String = self
            .http
            .get(&bundle)
            .header(USER_AGENT, BROWSER_AGENT)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        let token = auth::find_jwt(&js).ok_or(AppleError::TokenNotFound)?;
        auth::validate_token(&token)?;
        let mut creds = self.creds.write();
        creds.developer_token = token;
        creds.expires_at = auth::jwt_expiry(&creds.developer_token);
        Ok(())
    }

    /// Refreshes the developer token when it is close to expiry.
    pub async fn ensure_token(&self, skew: Duration) -> Result<()> {
        let needs =
            self.creds.read().needs_refresh(skew) || self.creds.read().developer_token.is_empty();
        if needs {
            self.sign_in().await?;
        }
        Ok(())
    }

    /// Attaches the Music-User-Token cookie.
    pub fn set_user_token(&self, user_token: impl Into<String>) {
        self.creds.write().user_token = Some(user_token.into());
    }

    /// Imports the user token out of a raw `Cookie:` header or a Netscape file.
    pub fn import_cookies(&self, text: &str) -> Result<()> {
        let token = auth::user_token_from_netscape(text)
            .or_else(|| auth::user_token_from_cookie(text))
            .ok_or(AppleError::NoUserToken)?;
        self.set_user_token(token);
        Ok(())
    }

    fn headers(&self, needs_account: bool) -> Result<HeaderMap> {
        let creds = self.creds.read();
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ORIGIN, HeaderValue::from_static(auth::WEB_ORIGIN));
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_AGENT));

        let bearer = format!("Bearer {}", creds.developer_token);
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&bearer).map_err(|e| AppleError::KeySource(e.to_string()))?,
        );

        if needs_account {
            let user = creds.user_token.as_deref().ok_or(AppleError::NoUserToken)?;
            let cookie = format!(
                "media-user-token={user}; itcouid={storefront}",
                storefront = self.config.storefront
            );
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&cookie).map_err(|e| AppleError::KeySource(e.to_string()))?,
            );
        }
        Ok(headers)
    }

    /// URL builder: path relative to the configured host and storefront.
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.config.host, path)
    }

    /// Sends `method` to `path` and decodes the json body into `T`.
    pub async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        needs_account: bool,
        body: Option<serde_json::Value>,
    ) -> Result<T> {
        let url = self.url(path);
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let headers = self.headers(needs_account)?;
            let mut req = self.http.request(method.clone(), &url).headers(headers);
            if !query.is_empty() {
                req = req.query(query);
            }
            if let Some(body) = &body {
                req = req.json(body);
            }
            let resp = req.send().await?;
            let status = resp.status();
            if status.is_success() {
                return decode(resp).await;
            }
            if status == StatusCode::UNAUTHORIZED && attempt == 1 {
                // The token may simply be stale.
                self.sign_in().await?;
                continue;
            }
            let retriable = status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
            if retriable && attempt <= self.config.max_retries {
                let backoff = self.config.base_backoff * 2u32.pow(attempt - 1);
                tracing::warn!(%status, ?backoff, "retrying Apple request");
                tokio::time::sleep(backoff).await;
                continue;
            }
            let body = resp.text().await.unwrap_or_default();
            return Err(AppleError::Rejected {
                status: status.as_u16(),
                body,
            });
        }
    }

    // -- catalog ---------------------------------------------------------

    /// Fetches a text resource (manifest) with the browser headers.
    pub async fn get_text(&self, url: &str) -> Result<String> {
        let response = self
            .http
            .get(url)
            .headers(self.headers(false)?)
            .send()
            .await?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            return Err(AppleError::Rejected { status, body });
        }
        Ok(response.text().await?)
    }

    /// Full-text search across the configured storefront.
    /// Raw search body, for diagnosing parse errors.
    pub async fn search_json(&self, term: &str, kinds: &str, limit: u32) -> Result<String> {
        let sf = self.config.storefront.0.clone();
        let url = self.url(&format!("/v1/catalog/{sf}/search"));
        let headers = self.headers(false)?;
        let resp = self
            .http
            .request(Method::GET, &url)
            .headers(headers)
            .query(&[
                ("term", term),
                ("types", kinds),
                ("limit", &limit.to_string()),
                ("l", self.config.language.as_str()),
            ])
            .send()
            .await?;
        Ok(resp.text().await?)
    }

    /// Parses a search body.
    pub fn parse_search(&self, body: &str) -> Result<crate::model::SearchResponseBody> {
        Ok(serde_json::from_str::<SearchResponse>(body)?.body())
    }

    pub async fn search(
        &self,
        term: &str,
        kinds: &str,
        limit: u32,
    ) -> Result<crate::model::SearchResponseBody> {
        let sf = self.config.storefront.0.clone();
        let response: SearchResponse = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{sf}/search"),
                &[
                    ("term", term.to_string()),
                    ("types", kinds.to_string()),
                    ("limit", limit.to_string()),
                    ("l", self.config.language.clone()),
                ],
                false,
                None,
            )
            .await?;
        Ok(response.body())
    }

    pub async fn song(&self, id: &str) -> Result<SongResource> {
        let sf = self.config.storefront.0.clone();
        let mut list: crate::model::ResourceList<SongResource> = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{sf}/songs/{id}"),
                &[
                    ("extend", "extendedAssetUrls".to_string()),
                    ("l", self.config.language.clone()),
                ],
                false,
                None,
            )
            .await?;
        list.data
            .pop()
            .ok_or_else(|| AppleError::NoRendition(id.to_string()))
    }

    pub async fn album(&self, id: &str) -> Result<AlbumResource> {
        let sf = self.config.storefront.0.clone();
        let mut list: crate::model::ResourceList<AlbumResource> = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{sf}/albums/{id}"),
                &[
                    ("include", "tracks".to_string()),
                    ("limit[tracks]", "100".to_string()),
                    ("l", self.config.language.clone()),
                ],
                false,
                None,
            )
            .await?;
        let resource = list
            .data
            .pop()
            .ok_or_else(|| AppleError::NoRendition(id.to_string()))?;
        self.with_all_album_tracks(resource).await
    }

    pub async fn artist(&self, id: &str) -> Result<ArtistResource> {
        let sf = self.config.storefront.0.clone();
        let mut list: crate::model::ResourceList<ArtistResource> = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{sf}/artists/{id}"),
                &[("l", self.config.language.clone())],
                false,
                None,
            )
            .await?;
        list.data
            .pop()
            .ok_or_else(|| AppleError::NoRendition(id.to_string()))
    }

    /// The playlists of the signed-in account.
    pub async fn library_playlists(&self, limit: u32) -> Result<Vec<PlaylistResource>> {
        let list: crate::model::ResourceList<PlaylistResource> = self
            .request(
                Method::GET,
                "/v1/me/library/playlists",
                &[("limit", limit.to_string())],
                true,
                None,
            )
            .await?;
        Ok(list.data)
    }

    pub async fn playlist(&self, id: &str) -> Result<PlaylistResource> {
        let resource = self.playlist_first_page(id).await?;
        self.with_all_playlist_tracks(resource, is_library_playlist_id(id))
            .await
    }

    /// First page of a catalog or personal playlist. The UI uses this to show tracks
    /// immediately instead of waiting for every page of a large playlist.
    pub async fn playlist_first_page(&self, id: &str) -> Result<PlaylistResource> {
        if is_library_playlist_id(id) {
            return self.library_playlist_first_page(id).await;
        }
        let sf = self.config.storefront.0.clone();
        let mut list: crate::model::ResourceList<PlaylistResource> = self
            .request(
                Method::GET,
                &format!("/v1/catalog/{sf}/playlists/{id}"),
                &[
                    ("include", "tracks".to_string()),
                    ("limit[tracks]", "100".to_string()),
                    ("l", self.config.language.clone()),
                ],
                false,
                None,
            )
            .await?;
        let resource = list
            .data
            .pop()
            .ok_or_else(|| AppleError::NoRendition(id.to_string()))?;
        Ok(resource)
    }

    /// One of the signed-in account's own playlists, including every track page.
    pub async fn library_playlist(&self, id: &str) -> Result<PlaylistResource> {
        let resource = self.library_playlist_first_page(id).await?;
        self.with_all_playlist_tracks(resource, true).await
    }

    async fn library_playlist_first_page(&self, id: &str) -> Result<PlaylistResource> {
        let mut list: crate::model::ResourceList<PlaylistResource> = self
            .request(
                Method::GET,
                &format!("/v1/me/library/playlists/{id}"),
                &[
                    ("include", "tracks".to_string()),
                    ("limit[tracks]", "100".to_string()),
                    ("l", self.config.language.clone()),
                ],
                true,
                None,
            )
            .await?;
        let resource = list
            .data
            .pop()
            .ok_or_else(|| AppleError::NoRendition(id.to_string()))?;
        Ok(resource)
    }

    /// One relative `next` page returned by a playlist relationship.
    pub async fn playlist_track_page(
        &self,
        next: &str,
        needs_account: bool,
    ) -> Result<crate::model::ResourceList<SongResource>> {
        self.request(Method::GET, next, &[], needs_account, None)
            .await
    }

    async fn with_all_album_tracks(&self, mut resource: AlbumResource) -> Result<AlbumResource> {
        let tracks = self
            .fetch_track_pages(resource.track_list().clone(), false)
            .await?;
        resource.relationships.tracks = tracks;
        Ok(resource)
    }

    async fn with_all_playlist_tracks(
        &self,
        mut resource: PlaylistResource,
        needs_account: bool,
    ) -> Result<PlaylistResource> {
        let tracks = self
            .fetch_track_pages(resource.track_list().clone(), needs_account)
            .await?;
        resource.relationships.tracks = tracks;
        Ok(resource)
    }

    /// Follows Apple's relative `next` links without dropping tracks after the first
    /// hundred. A repeated link is ignored rather than spinning forever on a bad proxy.
    async fn fetch_track_pages(
        &self,
        first: crate::model::ResourceList<SongResource>,
        needs_account: bool,
    ) -> Result<crate::model::ResourceList<SongResource>> {
        let mut result = crate::model::ResourceList {
            data: first.data,
            next: None,
            href: first.href,
        };
        let mut next = first.next;
        let mut seen = HashSet::new();
        while let Some(path) = next {
            if !seen.insert(path.clone()) {
                tracing::warn!(%path, "Apple playlist pagination loop ignored");
                break;
            }
            let page = self.playlist_track_page(&path, needs_account).await?;
            result.data.extend(page.data);
            next = page.next;
        }
        Ok(result)
    }

    /// Personalized recommendations (needs the account cookie).
    pub async fn recommendations(&self) -> Result<serde_json::Value> {
        self.request(Method::GET, "/v1/me/recommendations", &[], true, None)
            .await
    }

    /// Recently played items.
    pub async fn recently_played(&self, limit: u32) -> Result<serde_json::Value> {
        self.request(
            Method::GET,
            "/v1/me/recent/played",
            &[("limit", limit.to_string())],
            true,
            None,
        )
        .await
    }

    // -- account ---------------------------------------------------------

    /// Library songs, page by page.
    pub async fn library_songs(
        &self,
        limit: u32,
        offset: u32,
    ) -> Result<crate::model::ResourceList<SongResource>> {
        self.request(
            Method::GET,
            "/v1/me/library/songs",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
            true,
            None,
        )
        .await
    }

    pub async fn add_library_song(&self, id: &str) -> Result<serde_json::Value> {
        self.request(
            Method::POST,
            "/v1/me/library",
            &[("ids[songs]", id.to_string())],
            true,
            None,
        )
        .await
    }

    /// Favourite / unfavourite a song.
    pub async fn set_favourite(&self, song_id: &str, favourite: bool) -> Result<()> {
        let path = format!("/v1/me/ratings/songs/{song_id}");
        let method = if favourite {
            Method::PUT
        } else {
            Method::DELETE
        };
        let _: serde_json::Value = self.request(method, &path, &[], true, None).await?;
        Ok(())
    }

    /// Favourites listing.
    pub async fn favourites(&self) -> Result<serde_json::Value> {
        self.request(Method::GET, "/v1/me/favorites", &[], true, None)
            .await
    }

    // -- lyrics ----------------------------------------------------------

    /// Timed lyrics. Prefers TTML so word timing is preserved.
    pub async fn lyrics(&self, song_id: &str) -> Result<LyricsBody> {
        let sf = self.config.storefront.0.clone();
        self.request(
            Method::GET,
            &format!("/v1/catalog/{sf}/songs/{song_id}/lyrics"),
            &[
                ("l", self.config.language.clone()),
                ("ext", "ttml".to_string()),
            ],
            false,
            None,
        )
        .await
    }
}

fn is_library_playlist_id(id: &str) -> bool {
    id.starts_with("p.")
}

async fn decode<T: DeserializeOwned>(response: Response) -> Result<T> {
    let bytes = response.bytes().await?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Builds the `Cookie` value Apple expects for a storefront.
pub fn account_cookie(user_token: &str, storefront: &Storefront) -> String {
    format!("media-user-token={user_token}; itcouid={storefront}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_concatenates_host_and_path() {
        let client = AppleClient::new(ClientConfig::default()).expect("client");
        assert_eq!(
            client.url("/v1/catalog/us/songs/1"),
            "https://amp-api.music.apple.com/v1/catalog/us/songs/1"
        );
    }

    #[test]
    fn account_cookies_include_storefront() {
        assert_eq!(
            account_cookie("abc", &Storefront::new("it")),
            "media-user-token=abc; itcouid=it"
        );
    }

    #[test]
    fn personal_playlist_ids_are_not_catalog_ids() {
        assert!(is_library_playlist_id("p.8Wx6L7ZUM0b8WRr"));
        assert!(!is_library_playlist_id("pl.u-example"));
    }

    #[test]
    fn missing_user_token_is_reported() {
        let client = AppleClient::new(ClientConfig::default()).expect("client");
        assert!(client.headers(true).is_err());
    }

    #[tokio::test]
    async fn personal_playlist_uses_library_api_and_follows_track_pages() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let bodies = vec![
            serde_json::json!({
                "data": [{
                    "id": "p.1",
                    "attributes": {"name": "Personal"},
                    "relationships": {"tracks": {
                        "data": [{
                            "id": "i.one",
                            "type": "library-songs",
                            "attributes": {
                                "name": "One",
                                "playParams": {"catalogId": "101", "isLibrary": true}
                            }
                        }],
                        "next": "/v1/me/library/playlists/p.1/tracks?offset=1"
                    }}
                }]
            })
            .to_string(),
            serde_json::json!({
                "data": [{"id": "102", "attributes": {"name": "Two"}}]
            })
            .to_string(),
        ];
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for body in bodies {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.expect("request");
                let request = String::from_utf8_lossy(&buffer[..read]);
                requests.push(request.lines().next().unwrap_or_default().to_string());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
            }
            requests
        });

        let client = AppleClient::new(ClientConfig {
            host: format!("http://{address}"),
            timeout: Duration::from_secs(2),
            ..ClientConfig::default()
        })
        .expect("client");
        client.set_credentials(Credentials::new("developer"));
        client.set_user_token("user");
        let playlist = client.playlist("p.1").await.expect("playlist");
        let tracks = playlist.track_list();
        assert_eq!(tracks.data.len(), 2);
        assert_eq!(tracks.data[0].to_track().id.as_str(), "101");
        assert_eq!(tracks.data[1].to_track().id.as_str(), "102");
        assert!(tracks.next.is_none());

        let requests = server.await.expect("server task");
        assert!(requests[0].starts_with("GET /v1/me/library/playlists/p.1?"));
        assert!(requests[1].starts_with("GET /v1/me/library/playlists/p.1/tracks?offset=1 "));
    }
}
