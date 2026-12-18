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

    /// Moves the song at `from` to the place `to` of one of the account's own
    /// playlists, saving the order on Apple's servers. This is what the web
    /// player itself does, as the public API has no call that moves a single
    /// one: the whole order is read from the playlist, the carried song is
    /// taken out and put back at its new place, and every track is sent back
    /// in order with a `PUT`.
    pub async fn reorder_playlist(&self, playlist: &str, from: usize, to: usize) -> Result<()> {
        let resource = self.library_playlist(playlist).await?;
        let mut order: Vec<(String, String)> = resource
            .track_list()
            .data
            .iter()
            .map(|song| {
                (
                    song.id.clone(),
                    song.kind
                        .clone()
                        .unwrap_or_else(|| "library-songs".to_string()),
                )
            })
            .collect();
        let count = order.len();
        if from >= count || to >= count {
            return Err(AppleError::BadMove { from, to, count });
        }
        let moved = order.remove(from);
        order.insert(to, moved);
        let data: Vec<serde_json::Value> = order
            .into_iter()
            .map(|(id, kind)| serde_json::json!({ "id": id, "type": kind }))
            .collect();
        let _: serde_json::Value = self
            .request(
                Method::PUT,
                &format!("/v1/me/library/playlists/{playlist}/tracks"),
                &[],
                true,
                Some(serde_json::json!({ "data": data })),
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

    #[tokio::test]
    async fn reordering_puts_the_whole_order_back() {
        let playlist = serde_json::json!({"data": [{
            "id": "p.1",
            "relationships": {"tracks": {"data": [
                {"id": "i.a", "type": "library-songs", "attributes": {}},
                {"id": "i.b", "type": "library-songs", "attributes": {}},
                {"id": "i.c", "type": "library-songs", "attributes": {}}
            ]}}
        }]})
        .to_string();
        let (client, handle) = server(vec![
            ("200 OK", playlist),
            ("200 OK", "{\"data\":[]}".to_string()),
        ])
        .await;
        // The third song goes to the first place.
        client.reorder_playlist("p.1", 2, 0).await.expect("reorder");
        let requests = handle.await.expect("server task");
        assert!(requests[1].starts_with("PUT /v1/me/library/playlists/p.1/tracks "));
        let body = requests[1].rsplit("\r\n\r\n").next().expect("body");
        let sent: serde_json::Value = serde_json::from_str(body).expect("json body");
        let ids: Vec<&str> = sent["data"]
            .as_array()
            .expect("data")
            .iter()
            .map(|song| song["id"].as_str().expect("id"))
            .collect();
        assert_eq!(ids, ["i.c", "i.a", "i.b"]);
        assert_eq!(sent["data"][0]["type"], "library-songs");
    }

    #[tokio::test]
    async fn reordering_rejects_a_place_outside_the_playlist() {
        let playlist = serde_json::json!({"data": [{
            "id": "p.1",
            "relationships": {"tracks": {"data": [
                {"id": "i.a", "type": "library-songs", "attributes": {}}
            ]}}
        }]})
        .to_string();
        let (client, handle) = server(vec![("200 OK", playlist)]).await;
        let error = client
            .reorder_playlist("p.1", 0, 7)
            .await
            .expect_err("out of range");
        assert!(error.to_string().contains("from 0 to 7"));
        // Nothing was sent to Apple.
        assert_eq!(handle.await.expect("server task").len(), 1);
    }
}
