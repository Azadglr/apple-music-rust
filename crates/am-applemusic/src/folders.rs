//! The folders the account keeps its playlists in.

use std::collections::{HashSet, VecDeque};

use am_core::PlaylistFolder;
use reqwest::Method;
use serde::Deserialize;

use crate::model::ResourceList;
use crate::{AppleClient, AppleError, Result};

/// The folder that holds everything which is in no other folder.
const ROOT: &str = "p.playlistsroot";

#[derive(Default, Deserialize)]
struct Child {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    attributes: ChildAttributes,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ChildAttributes {
    name: String,
}

impl AppleClient {
    /// Every playlist folder of the signed-in account, a folder always before
    /// the ones inside it. Playlists at the top are not listed: they are the
    /// ones no folder has.
    pub async fn library_playlist_folders(&self) -> Result<Vec<PlaylistFolder>> {
        let mut folders: Vec<PlaylistFolder> = Vec::new();
        let mut seen = HashSet::from([ROOT.to_string()]);
        // The folders still to open, by their place in `folders`; `None` is the root.
        let mut queue: VecDeque<Option<usize>> = VecDeque::from([None]);
        while let Some(index) = queue.pop_front() {
            let parent = index.map(|index| folders[index].id.clone());
            for child in self
                .folder_children(parent.as_deref().unwrap_or(ROOT))
                .await?
            {
                if child.kind == "library-playlist-folders" {
                    if seen.insert(child.id.clone()) {
                        queue.push_back(Some(folders.len()));
                        folders.push(PlaylistFolder {
                            id: child.id,
                            name: child.attributes.name,
                            parent: parent.clone(),
                            playlists: Vec::new(),
                        });
                    }
                } else if let Some(index) = index {
                    folders[index].playlists.push(child.id);
                }
            }
        }
        Ok(folders)
    }

    async fn folder_children(&self, folder: &str) -> Result<Vec<Child>> {
        let query = [("limit", "100".to_string())];
        let mut path = format!("/v1/me/library/playlist-folders/{folder}/children");
        let mut children = Vec::new();
        let mut seen = HashSet::new();
        while seen.insert(path.clone()) {
            let list: ResourceList<Child> =
                match self.request(Method::GET, &path, &query, true, None).await {
                    Ok(list) => list,
                    // Apple answers "not found" for a folder with nothing in it.
                    Err(AppleError::Rejected { status: 404, .. }) => break,
                    Err(error) => return Err(error),
                };
            children.extend(list.data);
            let Some(next) = list.next else { break };
            path = next;
        }
        Ok(children)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use crate::{auth::Credentials, AppleClient, ClientConfig};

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
    async fn folders_are_read_down_to_the_last_one() {
        let root = r#"{"data": [
            {"id": "p.loose", "type": "library-playlists"},
            {"id": "p.rock", "type": "library-playlist-folders", "attributes": {"name": "Rock"}}
        ]}"#;
        let rock = r#"{"data": [{"id": "p.a", "type": "library-playlists"}],
            "next": "/v1/me/library/playlist-folders/p.rock/children?offset=1"}"#;
        let more = r#"{"data": [
            {"id": "p.old", "type": "library-playlist-folders", "attributes": {"name": "Old"}}
        ]}"#;
        let (client, handle) = server(vec![
            ("200 OK", root.to_string()),
            ("200 OK", rock.to_string()),
            ("200 OK", more.to_string()),
            // An empty folder.
            ("404 Not Found", String::new()),
        ])
        .await;

        let folders = client.library_playlist_folders().await.expect("folders");

        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].name, "Rock");
        assert_eq!(folders[0].parent, None);
        assert_eq!(folders[0].playlists, ["p.a"]);
        assert_eq!(folders[1].parent.as_deref(), Some("p.rock"));
        assert!(folders[1].playlists.is_empty());
        let requests = handle.await.expect("server task");
        assert!(requests[0]
            .starts_with("GET /v1/me/library/playlist-folders/p.playlistsroot/children?"));
        assert!(requests[3].starts_with("GET /v1/me/library/playlist-folders/p.old/children?"));
    }
}
