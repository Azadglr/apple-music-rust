//! The folders the account keeps its playlists in.

use std::collections::{HashMap, HashSet, VecDeque};

use am_core::PlaylistFolder;
use reqwest::Method;
use serde::Deserialize;

use crate::model::ResourceList;
use crate::{AppleClient, AppleError, Result};

/// The folder that holds everything which is in no other folder.
const ROOT: &str = "p.playlistsroot";
const FOLDERS: &str = "library-playlist-folders";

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
    /// ones no folder has. Copies of a folder are joined (see [`tidy`]).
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
                if child.kind == FOLDERS {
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
        let read = folders.len();
        let folders = tidy(folders);
        tracing::info!(read, shown = folders.len(), "playlist folders read");
        Ok(folders)
    }

    /// Makes a folder in the account's library, inside `parent` or at the top, and
    /// returns its id. When there is one with that name already, it is that one:
    /// Apple would keep both.
    pub async fn create_playlist_folder(&self, name: &str, parent: Option<&str>) -> Result<String> {
        let parent = parent.unwrap_or(ROOT);
        if let Some(id) = self.folder_named(name, parent).await? {
            return Ok(id);
        }
        let body = serde_json::json!({
            "attributes": { "name": name },
            "relationships": { "parent": { "data": [{ "id": parent, "type": FOLDERS }] } },
        });
        // Sent once: after an error of the server the folder may be there anyway, and
        // sending it again would make a copy.
        let made: Result<ResourceList<Child>> = self
            .request_with(
                0,
                Method::POST,
                "/v1/me/library/playlist-folders",
                &[],
                true,
                Some(body),
            )
            .await;
        match made {
            Ok(list) => match list.data.into_iter().next() {
                Some(folder) => Ok(folder.id),
                None => Err(AppleError::Manifest("folder created without id".into())),
            },
            Err(error) => match self.folder_named(name, parent).await {
                Ok(Some(id)) => Ok(id),
                _ => Err(error),
            },
        }
    }

    async fn folder_named(&self, name: &str, parent: &str) -> Result<Option<String>> {
        let children = self.folder_children(parent).await?;
        let same =
            |child: &Child| child.kind == FOLDERS && child.attributes.name.trim() == name.trim();
        Ok(children.into_iter().find(same).map(|child| child.id))
    }

    /// Puts a playlist of the library in `folder`, or out of every folder, the way
    /// the web player does.
    pub async fn move_playlist_to_folder(
        &self,
        playlist: &str,
        folder: Option<&str>,
    ) -> Result<()> {
        let folder = folder.unwrap_or(ROOT);
        let _: serde_json::Value = self
            .request(
                Method::PUT,
                &format!("/v1/me/library/playlists/{playlist}/parent"),
                &[],
                true,
                Some(serde_json::json!({ "data": [{ "id": folder, "type": FOLDERS }] })),
            )
            .await?;
        Ok(())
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

/// Makes a clean tree of `folders`, a folder always before the ones inside it.
///
/// Apple keeps several copies of the same folder for some accounts, each with an
/// id of its own, that its own apps show as one: folders with the same name in
/// the same place become one with the content of all. No playlist is lost, and
/// each is listed once, in the innermost folder that has it: Apple may list it in
/// the folders above too. A folder whose parent is missing, or that is inside
/// itself, goes to the top.
fn tidy(folders: Vec<PlaylistFolder>) -> Vec<PlaylistFolder> {
    let mut known: HashMap<String, usize> = HashMap::new();
    let mut unique: Vec<PlaylistFolder> = Vec::new();
    for folder in folders {
        if let Some(&index) = known.get(&folder.id) {
            unique[index].playlists.extend(folder.playlists);
        } else {
            known.insert(folder.id.clone(), unique.len());
            unique.push(folder);
        }
    }
    let mut parents: Vec<Option<usize>> = unique
        .iter()
        .map(|folder| known.get(folder.parent.as_ref()?).copied())
        .collect();
    for index in 0..parents.len() {
        let mut above = parents[index];
        for _ in 0..parents.len() {
            match above {
                Some(folder) if folder == index => {
                    parents[index] = None;
                    break;
                }
                Some(folder) => above = parents[folder],
                None => break,
            }
        }
    }
    let mut inside: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (index, parent) in parents.into_iter().enumerate() {
        inside.entry(parent).or_default().push(index);
    }

    let mut tree: Vec<PlaylistFolder> = Vec::new();
    // How deep each folder of the tree is.
    let mut depths: Vec<usize> = Vec::new();
    // The places still to fill: the id of the folder, all its copies, and the depth.
    let mut queue = VecDeque::from([(None, vec![None], 0)]);
    while let Some((parent, copies, depth)) = queue.pop_front() {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        for index in copies.iter().filter_map(|copy| inside.get(copy)).flatten() {
            let name = unique[*index].name.trim();
            // Folders without a name say nothing about being the same.
            match by_name.get(name).filter(|_| !name.is_empty()) {
                Some(&group) => groups[group].push(*index),
                None => {
                    by_name.insert(name, groups.len());
                    groups.push(vec![*index]);
                }
            }
        }
        for group in groups {
            // The smallest id, so that it stays the same when Apple's order changes.
            let id = group.iter().map(|&index| &unique[index].id).min();
            let id = id.cloned().unwrap_or_default();
            let playlists = group
                .iter()
                .flat_map(|&index| &unique[index].playlists)
                .cloned()
                .collect();
            tree.push(PlaylistFolder {
                id: id.clone(),
                name: unique[group[0]].name.clone(),
                parent: parent.clone(),
                playlists,
            });
            depths.push(depth);
            queue.push_back((Some(id), group.into_iter().map(Some).collect(), depth + 1));
        }
    }
    let mut homes: HashMap<String, usize> = HashMap::new();
    for (index, folder) in tree.iter().enumerate() {
        for playlist in &folder.playlists {
            let home = homes.entry(playlist.clone()).or_insert(index);
            if depths[index] > depths[*home] {
                *home = index;
            }
        }
    }
    for (index, folder) in tree.iter_mut().enumerate() {
        // Removed once kept, so that a second time in the same folder goes away.
        let kept = |playlist: &String| {
            homes.get(playlist) == Some(&index) && homes.remove(playlist).is_some()
        };
        folder.playlists.retain(kept);
    }
    tree
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use am_core::PlaylistFolder;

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

    #[tokio::test]
    async fn a_folder_is_made_once_even_when_the_server_fails_after_making_it() {
        let none = || ("404 Not Found", String::new());
        let there = || {
            let list = r#"{"data": [
                {"id": "p.new", "type": "library-playlist-folders", "attributes": {"name": "Trip"}}
            ]}"#;
            ("200 OK", list.to_string())
        };
        let made = r#"{"data": [{"id": "p.new", "type": "library-playlist-folders"}]}"#;
        let posts = |requests: &[String]| {
            let sent = requests.iter().filter(|r| r.starts_with("POST "));
            sent.count()
        };

        let (client, handle) = server(vec![none(), ("201 Created", made.into())]).await;
        let id = client.create_playlist_folder("Trip", Some("p.up")).await;
        assert_eq!(id.expect("folder"), "p.new");
        let requests = handle.await.expect("server");
        assert!(requests[1].starts_with("POST /v1/me/library/playlist-folders "));
        assert!(requests[1].contains(r#""name":"Trip""#));
        assert!(requests[1].contains(r#""id":"p.up""#));

        // The answer is lost, the folder is there.
        let lost = ("504 Gateway Timeout", String::new());
        let (client, handle) = server(vec![none(), lost.clone(), there()]).await;
        let id = client.create_playlist_folder("Trip", None).await;
        assert_eq!(id.expect("folder"), "p.new");
        assert_eq!(posts(&handle.await.expect("server")), 1);

        // It really failed: said, and not tried again.
        let (client, handle) = server(vec![none(), lost, none()]).await;
        assert!(client.create_playlist_folder("Trip", None).await.is_err());
        assert_eq!(posts(&handle.await.expect("server")), 1);

        // Made on another device in the meantime.
        let (client, handle) = server(vec![there()]).await;
        let id = client.create_playlist_folder("Trip ", None).await;
        assert_eq!(id.expect("folder"), "p.new");
        assert_eq!(posts(&handle.await.expect("server")), 0);
    }

    #[tokio::test]
    async fn a_playlist_goes_in_a_folder_and_out_of_it() {
        for (folder, wanted) in [(Some("p.trip"), "p.trip"), (None, super::ROOT)] {
            let (client, handle) = server(vec![("204 No Content", String::new())]).await;
            let moved = client.move_playlist_to_folder("p.1", folder).await;
            moved.expect("moved");
            let requests = handle.await.expect("server");
            assert!(requests[0].starts_with("PUT /v1/me/library/playlists/p.1/parent "));
            assert!(requests[0].contains(&format!(r#""id":"{wanted}""#)));
        }
    }

    fn folder(id: &str, name: &str, parent: Option<&str>, playlists: &[&str]) -> PlaylistFolder {
        PlaylistFolder {
            id: id.into(),
            name: name.into(),
            parent: parent.map(Into::into),
            playlists: playlists.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn copies_of_a_folder_become_one_at_every_level() {
        let tree = super::tidy(vec![
            folder("p.b", "Decades", None, &["p.1"]),
            folder("p.live", "Live", None, &[]),
            folder("p.a", "Decades", None, &["p.1", "p.2"]),
            folder("p.c", "Decades", None, &[]),
            folder("p.b2000", "2000", Some("p.b"), &["p.3"]),
            folder("p.a1990", "1990", Some("p.a"), &["p.5"]),
            folder("p.a2000", "2000", Some("p.a"), &["p.3", "p.4"]),
            folder("p.a2000live", "Live", Some("p.a2000"), &["p.6"]),
        ]);
        let expected = [
            folder("p.a", "Decades", None, &["p.1", "p.2"]),
            // The same name in another place is another folder.
            folder("p.live", "Live", None, &[]),
            folder("p.a2000", "2000", Some("p.a"), &["p.3", "p.4"]),
            folder("p.a1990", "1990", Some("p.a"), &["p.5"]),
            folder("p.a2000live", "Live", Some("p.a2000"), &["p.6"]),
        ];
        assert_eq!(tree, expected);
        // Reading the same again, or in another order, changes nothing.
        assert_eq!(super::tidy(tree.clone()), expected);
    }

    #[test]
    fn a_playlist_stays_in_the_innermost_folder_that_has_it() {
        let tree = super::tidy(vec![
            folder("p.decades", "Decades", None, &["p.1", "p.2", "p.1"]),
            folder("p.other", "Other", None, &["p.2"]),
            folder("p.2000", "2000", Some("p.decades"), &["p.1", "p.3", "p.3"]),
        ]);
        let expected = [
            folder("p.decades", "Decades", None, &["p.2"]),
            folder("p.other", "Other", None, &[]),
            folder("p.2000", "2000", Some("p.decades"), &["p.1", "p.3"]),
        ];
        assert_eq!(tree, expected);
    }

    #[test]
    fn folders_that_lead_nowhere_are_still_shown() {
        let tree = super::tidy(vec![
            folder("p.lost", "Lost", Some("p.gone"), &["p.1"]),
            folder("p.self", "Self", Some("p.self"), &["p.2"]),
            folder("p.x", "X", Some("p.y"), &["p.3"]),
            folder("p.y", "Y", Some("p.x"), &["p.4"]),
            folder("p.in", "In", Some("p.y"), &["p.5"]),
            folder("p.n1", "", None, &["p.6"]),
            folder("p.n2", "", None, &["p.7"]),
        ]);
        let place = |id: &str| {
            let folder = tree.iter().find(|folder| folder.id == id).expect(id);
            assert_eq!(folder.playlists.len(), 1);
            folder.parent.as_deref()
        };
        assert_eq!(tree.len(), 7);
        assert_eq!(place("p.lost"), None);
        assert_eq!(place("p.self"), None);
        assert_eq!(place("p.x"), None);
        assert_eq!(place("p.y"), Some("p.x"));
        assert_eq!(place("p.in"), Some("p.y"));
        assert_eq!((place("p.n1"), place("p.n2")), (None, None));
    }

    #[tokio::test]
    async fn a_playlist_sent_twice_is_listed_once() {
        let first = r#"{"data": [
            {"id": "p.a", "attributes": {"name": "Mix"}},
            {"id": "p.a", "attributes": {"name": "Mix"}}
        ], "next": "/v1/me/library/playlists?offset=2"}"#;
        // Another playlist with the same name stays.
        let second = r#"{"data": [
            {"id": "p.a", "attributes": {"name": "Mix"}},
            {"id": "p.b", "attributes": {"name": "Mix"}}
        ], "next": "/v1/me/library/playlists?offset=2"}"#;
        let (client, _) = server(vec![("200 OK", first.into()), ("200 OK", second.into())]).await;
        let playlists = client.library_playlists(100).await.expect("playlists");
        let ids: Vec<_> = playlists.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["p.a", "p.b"]);
    }
}
