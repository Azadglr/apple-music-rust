//! Changing the tracks of the account's own playlists.

use reqwest::Method;

use crate::{AppleClient, AppleError, Result};

impl AppleClient {
    /// Appends a song to one of the account's playlists. `id` is a catalog id,
    /// or a library one (`i.`) for a song that is not in the catalog.
    pub async fn add_playlist_track(&self, playlist: &str, id: &str) -> Result<()> {
        let kind = if id.starts_with("i.") {
            "library-songs"
        } else {
            "songs"
        };
        let _: serde_json::Value = self
            .request(
                Method::POST,
                &format!("/v1/me/library/playlists/{playlist}/tracks"),
                &[],
                true,
                Some(serde_json::json!({ "data": [{ "id": id, "type": kind }] })),
            )
            .await?;
        Ok(())
    }

    /// Takes every copy of a song out of one of the account's playlists, as the
    /// web player does: Apple's public API has no call for this. `id` is the one
    /// the interface shows, catalog or library.
    pub async fn remove_playlist_track(&self, playlist: &str, id: &str) -> Result<()> {
        let resource = self.library_playlist(playlist).await?;
        let entry = resource
            .track_list()
            .data
            .iter()
            .find(|song| song.id == id || song.playback_id() == id)
            .ok_or_else(|| AppleError::NoRendition(id.to_string()))?;
        let _: serde_json::Value = self
            .request(
                Method::DELETE,
                &format!("/v1/me/library/playlists/{playlist}/tracks"),
                &[
                    ("ids[library-songs]", entry.id.clone()),
                    ("mode", "all".to_string()),
                ],
                true,
                None,
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use crate::{auth::Credentials, AppleClient, ClientConfig};

    /// Answers one connection per reply and returns the requests received.
    async fn server(
        replies: Vec<(&'static str, String)>,
    ) -> (AppleClient, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let handle = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, body) in replies {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.expect("request");
                requests.push(String::from_utf8_lossy(&buffer[..read]).into_owned());
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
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
        (client, handle)
    }

    #[tokio::test]
    async fn adding_accepts_apples_empty_answer() {
        let (client, handle) = server(vec![("204 No Content", String::new())]).await;
        client.add_playlist_track("p.1", "101").await.expect("add");
        let requests = handle.await.expect("server task");
        assert!(requests[0].starts_with("POST /v1/me/library/playlists/p.1/tracks "));
    }

    #[tokio::test]
    async fn removing_finds_the_library_song_behind_a_catalog_id() {
        let playlist = serde_json::json!({"data": [{
            "id": "p.1",
            "relationships": {"tracks": {"data": [{
                "id": "i.one",
                "type": "library-songs",
                "attributes": {"playParams": {"catalogId": "101", "isLibrary": true}}
            }]}}
        }]})
        .to_string();
        let (client, handle) = server(vec![
            ("200 OK", playlist),
            ("204 No Content", String::new()),
        ])
        .await;
        client
            .remove_playlist_track("p.1", "101")
            .await
            .expect("remove");
        let requests = handle.await.expect("server task");
        assert!(requests[1].starts_with(
            "DELETE /v1/me/library/playlists/p.1/tracks?ids%5Blibrary-songs%5D=i.one&mode=all "
        ));
    }
}
