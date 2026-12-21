//! Client nativo per il protocollo DAAP/iCloud della libreria Apple.
//!
//! Il web API REST e il client desktop non condividono lo stesso modello dei
//! pin: i client ufficiali leggono `/databases/1/pins` e scrivono gli edit con
//! DMAP su `/databases/1/edit`. Questo modulo riusa la sessione store, ADI e
//! SAP già implementata in `upload`, senza dipendenze specifiche di Windows.

use crate::anisette::{self, Family};
use crate::error::CloudSyncError;
use crate::sgcourier::AGENT_USER_AGENT;
use crate::upload::{self, CloudConnection};
use std::path::Path;
use url::form_urlencoded;

/// Base DAAP osservata nel client ufficiale AMPLibraryAgent.
pub const DEFAULT_DAAP_BASE: &str =
    "https://librarydaap.itunes.apple.com/WebObjects/MZDaap.woa/daap";

/// Metadati richiesti dal client per la lista delle playlist.
pub const CONTAINERS_META: &str = "dmap.itemid,dmap.itemname,dmap.persistentid,dmap.parentcontainerid,com.apple.itunes.is-podcast-playlist,com.apple.itunes.special-playlist,com.apple.itunes.playlist-kind,com.apple.itunes.playlist-data,com.apple.itunes.genius-seed-track-id-listing,daap.playlistsongs";

/// Un elemento DMAP: tag a 4 byte, payload e eventuali figli.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmapNode {
    pub tag: String,
    pub payload: Vec<u8>,
    pub children: Vec<DmapNode>,
}

impl DmapNode {
    /// Primo figlio con il tag richiesto.
    pub fn child(&self, tag: &str) -> Option<&DmapNode> {
        self.children.iter().find(|node| node.tag == tag)
    }

    /// Tutti i discendenti con il tag richiesto, in ordine di apparizione.
    pub fn descendants<'a>(&'a self, tag: &str, out: &mut Vec<&'a DmapNode>) {
        for child in &self.children {
            if child.tag == tag {
                out.push(child);
            }
            child.descendants(tag, out);
        }
    }

    /// Intero a 32 bit big-endian.
    pub fn u32(&self) -> Option<u32> {
        let bytes: [u8; 4] = self.payload.as_slice().try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    }

    /// Intero a 64 bit big-endian.
    pub fn u64(&self) -> Option<u64> {
        let bytes: [u8; 8] = self.payload.as_slice().try_into().ok()?;
        Some(u64::from_be_bytes(bytes))
    }

    /// Testo DMAP, senza terminatori nulli finali.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.payload)
            .trim_end_matches('\0')
            .to_string()
    }

    /// Primo discendente con il tag richiesto (compreso il nodo stesso).
    pub fn find<'a>(&'a self, tag: &str) -> Option<&'a DmapNode> {
        if self.tag == tag {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(tag))
    }
}

fn dmap_error(message: impl Into<String>) -> CloudSyncError {
    CloudSyncError::Bag(format!("DMAP non valido: {}", message.into()))
}

fn printable_tag(tag: &[u8]) -> bool {
    tag.len() == 4 && tag.iter().all(|byte| (32..=126).contains(byte))
}

/// I tag che il client usa come container; per gli altri si prova il parsing
/// ricorsivo solo se occupa esattamente tutto il payload.
fn known_container(tag: &str) -> bool {
    matches!(
        tag,
        "msrv"
            | "mupd"
            | "agar"
            | "agal"
            | "adbs"
            | "aply"
            | "ajnr"
            | "ajne"
            | "ajns"
            | "mebr"
            | "mebp"
            | "mbcl"
            | "mida"
            | "mlcl"
            | "mlit"
            | "ajna"
            | "ajnm"
            | "ajnd"
            | "ajpn"
    )
}

/// Parsa una sequenza completa di elementi DMAP.
pub fn parse_dmap(data: &[u8]) -> Result<Vec<DmapNode>, CloudSyncError> {
    let mut nodes = Vec::new();
    let mut offset = 0usize;
    while offset < data.len() {
        if data.len() - offset < 8 {
            return Err(dmap_error("intestazione troncata"));
        }
        let tag_bytes = &data[offset..offset + 4];
        if !printable_tag(tag_bytes) {
            return Err(dmap_error(format!("tag non ASCII a offset {offset}")));
        }
        let tag = String::from_utf8(tag_bytes.to_vec()).map_err(|_| dmap_error("tag"))?;
        let length = u32::from_be_bytes(
            data[offset + 4..offset + 8]
                .try_into()
                .map_err(|_| dmap_error("lunghezza"))?,
        ) as usize;
        let payload_start = offset + 8;
        let end = payload_start
            .checked_add(length)
            .ok_or_else(|| dmap_error("lunghezza overflow"))?;
        if end > data.len() {
            return Err(dmap_error(format!(
                "{tag} dichiara {length} byte oltre la fine del buffer"
            )));
        }
        let payload = data[payload_start..end].to_vec();
        let children = if known_container(&tag) {
            parse_dmap(&payload)?
        } else {
            // alcuni container nuovi non sono ancora nell'elenco: accettiamo
            // il parsing ricorsivo soltanto se consuma tutto il payload.
            parse_dmap(&payload).unwrap_or_default()
        };
        nodes.push(DmapNode {
            tag,
            payload,
            children,
        });
        offset = end;
    }
    if nodes.is_empty() && !data.is_empty() {
        return Err(dmap_error("nessun elemento"));
    }
    Ok(nodes)
}

/// Codifica un body `application/x-www-form-urlencoded` preservando l'ordine.
pub fn encode_form(fields: &[(&str, String)]) -> Vec<u8> {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (name, value) in fields {
        serializer.append_pair(name, value);
    }
    serializer.finish().into_bytes()
}

/// Connessione DAAP con la stessa identità usata per l'upload cloud.
pub struct DaapClient {
    connection: CloudConnection,
    base: String,
    cuid: String,
}

impl DaapClient {
    /// Apre la sessione e recupera il CUID con il flusso `cloud-info` esistente.
    pub async fn connect(data_dir: &Path) -> Result<Self, CloudSyncError> {
        let (connection, _store_device) = upload::connect(data_dir).await?;
        let machine_guid = connection.identity.store.guid.clone();
        let info = upload::ensure_enabled(&connection, &machine_guid).await?;
        let base = std::env::var("AM_DAAP_BASE")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_DAAP_BASE.to_string());
        Ok(Self {
            connection,
            base: base.trim_end_matches('/').to_string(),
            cuid: info.cuid,
        })
    }

    fn headers(
        &self,
        body: &[u8],
        content_type: &str,
    ) -> Result<Vec<(String, String)>, CloudSyncError> {
        let now = upload::now_seconds();
        let mut headers = anisette::uc_headers_family(&self.connection.identity, now, Family::Md)?;
        // DAAP usa la famiglia X-Apple-I-* del dispositivo Windows; non serve
        // duplicare le famiglie MD/AMD destinate ad altri servizi.
        headers.retain(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            !lower.starts_with("x-apple-md") && !lower.starts_with("x-apple-amd")
        });
        for (name, value) in headers.iter_mut() {
            match name.to_ascii_lowercase().as_str() {
                "user-agent" => *value = AGENT_USER_AGENT.to_string(),
                "accept-language" => *value = "en-us".to_string(),
                "x-apple-cuid" => *value = self.cuid.clone(),
                _ => {}
            }
        }
        headers.extend([
            ("X-Apple-Itre".to_string(), "0".to_string()),
            (
                "Client-ITunes-Sharing-Version".to_string(),
                "3.15".to_string(),
            ),
            ("Client-DAAP-Version".to_string(), "3.13".to_string()),
            (
                "Client-Cloud-DAAP-Version".to_string(),
                "1.6/AMPLibraryAgent-1.7.3.57".to_string(),
            ),
            ("X-Apple-Private-Listening".to_string(), "false".to_string()),
            ("X-DAAP-Supported-Features".to_string(), "1867".to_string()),
            ("Cache-Control".to_string(), "no-cache".to_string()),
            ("Content-Type".to_string(), content_type.to_string()),
        ]);
        if let Some(sap) = &self.connection.sap {
            match sap.action_signature(body) {
                Ok(signature) => headers.push(("X-Apple-ActionSignature".to_string(), signature)),
                Err(error) => {
                    tracing::warn!("firma DAAP non riuscita ({error}); invio senza firma")
                }
            }
        }
        Ok(headers)
    }

    async fn post(
        &self,
        path: &str,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<Vec<u8>, CloudSyncError> {
        let url = format!("{}{}", self.base, path);
        let headers = self.headers(&body, content_type)?;
        let mut request = self.connection.http.post(url).body(body);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = request
            .send()
            .await
            .map_err(|error| CloudSyncError::transport(&error))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| CloudSyncError::transport(&error))?;
        if !status.is_success() {
            return Err(CloudSyncError::Unexpected {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&bytes).chars().take(300).collect(),
            });
        }
        Ok(bytes.to_vec())
    }

    async fn post_form(
        &self,
        path: &str,
        fields: &[(&str, String)],
    ) -> Result<Vec<u8>, CloudSyncError> {
        self.post(
            path,
            encode_form(fields),
            "application/x-www-form-urlencoded",
        )
        .await
    }
}

/// Playlist letta dal DAAP, con entrambi gli identificatori necessari ai pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistRef {
    /// ID REST/library (`ulid`, per esempio `p.vMO5...`).
    pub id: String,
    pub name: String,
    /// ID numerico cloud (`miid`), usato negli edit DMAP.
    pub cloud_id: u32,
    /// Persistent ID a 64 bit (`mper`).
    pub persistent_id: u64,
    /// ID della playlist catalogue, se presente (`ajPG`).
    pub catalog_id: Option<String>,
}

/// Un pin letto da `/databases/1/pins`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinRef {
    pub position_uuid: String,
    pub item_kind: u8,
    pub cloud_id: u32,
    pub pin_action: i32,
}

/// Snapshot coerente della libreria DAAP usato per costruire un edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaapSnapshot {
    pub revision: u32,
    pub playlists: Vec<PlaylistRef>,
    pub pins: Vec<PinRef>,
}

impl DaapSnapshot {
    pub fn playlist(&self, id: &str) -> Option<&PlaylistRef> {
        self.playlists.iter().find(|playlist| playlist.id == id)
    }

    pub fn pin_for(&self, playlist: &PlaylistRef) -> Option<&PinRef> {
        self.pins
            .iter()
            .find(|pin| pin.cloud_id == playlist.cloud_id)
    }
}

/// Destinazione di un riordino: in cima oppure dopo un altro pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinMoveTarget {
    Top,
    After(String),
}

/// Una operazione di pin da serializzare in un unico edit DAAP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinEdit {
    Append {
        playlist: PlaylistRef,
        position_uuid: String,
        pin_action: i32,
    },
    Delete {
        playlist: PlaylistRef,
    },
    Move {
        playlist: PlaylistRef,
        position_uuid: String,
        after: PinMoveTarget,
    },
    SetAction {
        playlist: PlaylistRef,
        position_uuid: String,
        pin_action: i32,
    },
}

impl PinEdit {
    /// Append con l'azione `drillIn` osservata nei pin ufficiali (3).
    pub fn append(playlist: PlaylistRef, position_uuid: impl Into<String>) -> Self {
        Self::Append {
            playlist,
            position_uuid: position_uuid.into(),
            pin_action: 3,
        }
    }

    pub fn delete(playlist: PlaylistRef) -> Self {
        Self::Delete { playlist }
    }

    /// Costruisce un move con il location UUID fornito dal caller.
    ///
    /// Il client ufficiale genera un UUID nuovo per ogni move: non riusa
    /// quello del pin letto dallo snapshot.
    pub fn move_to_top(playlist: PlaylistRef, position_uuid: impl Into<String>) -> Self {
        Self::Move {
            playlist,
            position_uuid: position_uuid.into(),
            after: PinMoveTarget::Top,
        }
    }

    pub fn move_after(
        playlist: PlaylistRef,
        position_uuid: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self::Move {
            playlist,
            position_uuid: position_uuid.into(),
            after: PinMoveTarget::After(after.into()),
        }
    }

    /// Move in cima con un nuovo location UUID, come nel client ufficiale.
    pub fn move_to_top_fresh(playlist: PlaylistRef) -> Self {
        Self::move_to_top(playlist, uuid::Uuid::new_v4().to_string())
    }

    /// Move dopo un altro pin con un nuovo location UUID.
    pub fn move_after_fresh(playlist: PlaylistRef, after: impl Into<String>) -> Self {
        Self::move_after(playlist, uuid::Uuid::new_v4().to_string(), after)
    }
}

fn one_root(nodes: Vec<DmapNode>, expected: &str) -> Result<DmapNode, CloudSyncError> {
    if nodes.len() != 1 || nodes[0].tag != expected {
        return Err(dmap_error(format!(
            "risposta attesa {expected}, ricevute {} radici",
            nodes.len()
        )));
    }
    Ok(nodes.into_iter().next().expect("una radice"))
}

fn list_items(root: &DmapNode) -> Result<Vec<&DmapNode>, CloudSyncError> {
    // Una lista vuota (per esempio nessun pin) arriva senza `mlcl`.
    let Some(list) = root.child("mlcl") else {
        return Ok(Vec::new());
    };
    Ok(list
        .children
        .iter()
        .filter(|node| node.tag == "mlit")
        .collect())
}

fn required_u32(node: &DmapNode, tag: &str) -> Result<u32, CloudSyncError> {
    node.child(tag)
        .and_then(DmapNode::u32)
        .ok_or_else(|| dmap_error(format!("campo {tag} assente o non uint32")))
}

fn required_text(node: &DmapNode, tag: &str) -> Result<String, CloudSyncError> {
    node.child(tag)
        .map(DmapNode::text)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| dmap_error(format!("campo {tag} assente o vuoto")))
}

fn parse_playlists(root: &DmapNode) -> Result<Vec<PlaylistRef>, CloudSyncError> {
    let mut playlists = Vec::new();
    for item in list_items(root)? {
        let id = required_text(item, "ulid")?;
        let name = required_text(item, "minm")?;
        let cloud_id = required_u32(item, "miid")?;
        let persistent_id = item
            .child("mper")
            .and_then(DmapNode::u64)
            .unwrap_or(cloud_id as u64);
        let catalog_id = item.child("ajPG").map(DmapNode::text);
        playlists.push(PlaylistRef {
            id,
            name,
            cloud_id,
            persistent_id,
            catalog_id,
        });
    }
    Ok(playlists)
}

fn parse_pins(root: &DmapNode) -> Result<Vec<PinRef>, CloudSyncError> {
    let mut pins = Vec::new();
    for item in list_items(root)? {
        pins.push(PinRef {
            position_uuid: required_text(item, "ajlp")?,
            item_kind: item
                .child("mikd")
                .map(|node| node.payload.first().copied().unwrap_or(0))
                .unwrap_or(0),
            cloud_id: required_u32(item, "miid")?,
            pin_action: item.child("ajtp").and_then(DmapNode::u32).unwrap_or(0) as i32,
        });
    }
    Ok(pins)
}

impl DaapClient {
    /// Legge revision, playlist e pin con richieste DAAP in sola lettura.
    pub async fn snapshot(&self) -> Result<DaapSnapshot, CloudSyncError> {
        let update = self
            .post_form("/update", &[("session-id", "0".to_string())])
            .await?;
        let update_root = one_root(parse_dmap(&update)?, "mupd")?;
        let revision = required_u32(&update_root, "musr")?;

        let containers = self
            .post_form(
                "/databases/1/containers",
                &[
                    ("session-id", "0".to_string()),
                    ("revision-number", "1".to_string()),
                    ("delta", "0".to_string()),
                    ("meta", CONTAINERS_META.to_string()),
                ],
            )
            .await?;
        let containers_root = one_root(parse_dmap(&containers)?, "aply")?;
        let playlists = parse_playlists(&containers_root)?;

        let pins = self
            .post_form(
                "/databases/1/pins",
                &[
                    ("session-id", "0".to_string()),
                    ("revision-number", "1".to_string()),
                    ("type", "music".to_string()),
                    ("meta", "all".to_string()),
                ],
            )
            .await?;
        let pins_root = one_root(parse_dmap(&pins)?, "ajnr")?;
        let pins = parse_pins(&pins_root)?;
        Ok(DaapSnapshot {
            revision,
            playlists,
            pins,
        })
    }

    /// Revisione corrente della libreria, senza scaricare playlist o pin.
    pub async fn current_revision(&self) -> Result<u32, CloudSyncError> {
        let update = self
            .post_form("/update", &[("session-id", "0".to_string())])
            .await?;
        let root = one_root(parse_dmap(&update)?, "mupd")?;
        required_u32(&root, "musr")
    }

    /// Long-poll DAAP: `/update?revision-number=<since>` resta in attesa finché
    /// un altro client modifica la libreria. Restituisce la nuova revisione,
    /// oppure `None` se `wait` scade senza novità (o il server risponde con la
    /// stessa revisione).
    pub async fn wait_for_revision(
        &self,
        since: u32,
        wait: std::time::Duration,
    ) -> Result<Option<u32>, CloudSyncError> {
        // Il client ufficiale passa `revision-number` nella query string: nel
        // corpo form il server risponde subito con la revisione corrente.
        let fields = [("session-id", "0".to_string())];
        let path = format!("/update?revision-number={since}");
        let request = self.post_form(&path, &fields);
        match tokio::time::timeout(wait, request).await {
            Err(_elapsed) => Ok(None),
            Ok(Err(error)) => Err(error),
            Ok(Ok(bytes)) => {
                let root = one_root(parse_dmap(&bytes)?, "mupd")?;
                let revision = required_u32(&root, "musr")?;
                Ok((revision != since).then_some(revision))
            }
        }
    }

    /// Richiesta `delta`: solo i contenitori (playlist) cambiati tra
    /// `since` e `current`. Restituisce la risposta DMAP grezza decodificata.
    pub async fn containers_delta(
        &self,
        current: u32,
        since: u32,
    ) -> Result<Vec<DmapNode>, CloudSyncError> {
        let bytes = self
            .post_form(
                "/databases/1/containers",
                &[
                    ("session-id", "0".to_string()),
                    ("revision-number", current.to_string()),
                    ("delta", since.to_string()),
                    ("meta", CONTAINERS_META.to_string()),
                ],
            )
            .await?;
        parse_dmap(&bytes)
    }

    /// Elementi di una playlist (`miid`) con delta: aggiunti in `mlcl`,
    /// cancellati in `mudl`. Solo per sondare il formato della risposta.
    pub async fn container_items_delta(
        &self,
        container: u32,
        current: u32,
        since: u32,
    ) -> Result<Vec<DmapNode>, CloudSyncError> {
        let bytes = self
            .post_form(
                &format!("/databases/1/containers/{container}/items"),
                &[
                    ("session-id", "0".to_string()),
                    ("revision-number", current.to_string()),
                    ("delta", since.to_string()),
                    ("meta", "all".to_string()),
                ],
            )
            .await?;
        parse_dmap(&bytes)
    }

    /// ID delle playlist cambiate tra `since` e `current` secondo il delta
    /// DAAP. `None` quando la risposta segnala cancellazioni (`mudl`) o non è
    /// interpretabile: il chiamante deve ripiegare su una sync completa.
    pub async fn changed_playlists(
        &self,
        current: u32,
        since: u32,
    ) -> Result<Option<Vec<String>>, CloudSyncError> {
        let nodes = self.containers_delta(current, since).await?;
        let root = one_root(nodes, "aply")?;
        if root
            .child("mudl")
            .is_some_and(|deleted| !deleted.children.is_empty())
        {
            return Ok(None);
        }
        if root.child("mlcl").is_none() {
            return Ok(Some(Vec::new()));
        }
        Ok(Some(
            parse_playlists(&root)?
                .into_iter()
                .map(|playlist| playlist.id)
                .collect(),
        ))
    }

    /// Scrive una sequenza di edit pin e rilegge lo snapshot.
    ///
    /// La chiamata modifica lo stato dell'account: è deliberatamente separata
    /// dal probe e va usata solo dopo la validazione offline.
    pub async fn write_pin_edits(&self, edits: &[PinEdit]) -> Result<DaapSnapshot, CloudSyncError> {
        let current = self.snapshot().await?;
        self.write_pin_edits_with_snapshot(&current, edits).await
    }

    /// Scrive usando uno snapshot già letto, evitando una doppia handshake.
    pub async fn write_pin_edits_with_snapshot(
        &self,
        current: &DaapSnapshot,
        edits: &[PinEdit],
    ) -> Result<DaapSnapshot, CloudSyncError> {
        let body = build_pin_edit_body(edits, current.revision, upload::now_seconds() as u32)?;
        let response = self
            .post("/databases/1/edit", body, "application/x-dmap-tagged")
            .await?;
        let root = one_root(parse_dmap(&response)?, "ajns")?;
        let status = root.find("mstt").and_then(DmapNode::u32).unwrap_or(0);
        if status != 200 {
            return Err(CloudSyncError::Unexpected {
                status: 200,
                body: format_dmap(&response),
            });
        }
        self.snapshot().await
    }
}

/// Esito di un passo di [`DaapWatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchOutcome {
    /// Prima lettura della revisione: nessun cambiamento da segnalare.
    Baseline(u32),
    /// Un altro client ha modificato la libreria. `playlists` sono gli ID
    /// (`ulid`) delle sole playlist cambiate secondo il delta DAAP; `None`
    /// se il delta non è disponibile o contiene cancellazioni: serve una sync
    /// completa.
    Changed {
        revision: u32,
        playlists: Option<Vec<String>>,
    },
    /// Nessuna novità entro l'attesa.
    Quiet,
}

/// Resta in ascolto delle modifiche della libreria Apple (DAAP `/update`
/// long-poll) riusando una sola sessione, invece di riscaricare tutto a
/// intervalli fissi. Il valore passa per mano tra un passo e il successivo:
/// non serve alcun lock.
#[derive(Default)]
pub struct DaapWatcher {
    client: Option<DaapClient>,
    revision: Option<u32>,
}

impl DaapWatcher {
    /// Attesa massima di una singola richiesta long-poll.
    pub const WAIT: std::time::Duration = std::time::Duration::from_secs(25);
    /// Se il server risponde subito senza novità (niente long-poll vero),
    /// si aspetta almeno questo tempo prima di richiedere di nuovo.
    const MIN_CYCLE: std::time::Duration = std::time::Duration::from_secs(5);

    pub fn new() -> Self {
        Self::default()
    }

    /// Un passo: connette se serve, poi attende una nuova revisione. In caso
    /// di errore la sessione viene scartata e si riparte da capo.
    pub async fn step(mut self, data_dir: &Path) -> (Self, Result<WatchOutcome, CloudSyncError>) {
        let result = self.step_inner(data_dir).await;
        if result.is_err() {
            self.client = None;
            self.revision = None;
        }
        (self, result)
    }

    async fn step_inner(&mut self, data_dir: &Path) -> Result<WatchOutcome, CloudSyncError> {
        if self.client.is_none() {
            self.client = Some(DaapClient::connect(data_dir).await?);
            self.revision = None;
        }
        let client = self.client.as_ref().expect("client appena creato");
        let Some(known) = self.revision else {
            let revision = client.current_revision().await?;
            self.revision = Some(revision);
            return Ok(WatchOutcome::Baseline(revision));
        };
        let started = std::time::Instant::now();
        let outcome = client.wait_for_revision(known, Self::WAIT).await?;
        match outcome {
            Some(revision) => {
                self.revision = Some(revision);
                let playlists = match client.changed_playlists(revision, known).await {
                    Ok(list) => list,
                    Err(error) => {
                        tracing::warn!("delta DAAP non disponibile ({error}); sync completa");
                        None
                    }
                };
                Ok(WatchOutcome::Changed {
                    revision,
                    playlists,
                })
            }
            None => {
                let elapsed = started.elapsed();
                if elapsed < Self::MIN_CYCLE {
                    tokio::time::sleep(Self::MIN_CYCLE - elapsed).await;
                }
                Ok(WatchOutcome::Quiet)
            }
        }
    }
}

fn dmap_element(tag: &[u8; 4], payload: Vec<u8>) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&payload);
    out
}

fn dmap_container(tag: &[u8; 4], children: Vec<Vec<u8>>) -> Vec<u8> {
    dmap_element(tag, children.concat())
}

fn dmap_u32(tag: &[u8; 4], value: u32) -> Vec<u8> {
    dmap_element(tag, value.to_be_bytes().to_vec())
}

fn dmap_byte(tag: &[u8; 4], value: u8) -> Vec<u8> {
    dmap_element(tag, vec![value])
}

fn dmap_text(tag: &[u8; 4], value: &str) -> Vec<u8> {
    dmap_element(tag, value.as_bytes().to_vec())
}

fn normalized_uuid(value: &str) -> Result<String, CloudSyncError> {
    let uuid = uuid::Uuid::parse_str(value)
        .map_err(|error| dmap_error(format!("UUID non valido {value}: {error}")))?;
    Ok(uuid.to_string().to_uppercase())
}

/// Serializza un edit `ajne` come prodotto dal client ufficiale.
pub fn build_pin_edit_body(
    edits: &[PinEdit],
    revision: u32,
    timestamp: u32,
) -> Result<Vec<u8>, CloudSyncError> {
    if edits.is_empty() {
        return Err(dmap_error("nessun edit pin da serializzare"));
    }
    let mut operations = Vec::new();
    for edit in edits {
        let (tag, playlist, position_uuid, pin_action, after) = match edit {
            PinEdit::Append {
                playlist,
                position_uuid,
                pin_action,
            } => (
                b"ajna",
                playlist,
                Some(position_uuid),
                Some(*pin_action),
                None,
            ),
            PinEdit::Delete { playlist } => (b"ajnd", playlist, None, None, None),
            PinEdit::Move {
                playlist,
                position_uuid,
                after,
            } => (b"ajnm", playlist, Some(position_uuid), None, Some(after)),
            PinEdit::SetAction {
                playlist,
                position_uuid,
                pin_action,
            } => (
                b"ajpn",
                playlist,
                Some(position_uuid),
                Some(*pin_action),
                None,
            ),
        };
        let mut fields = vec![dmap_u32(b"miid", playlist.cloud_id), dmap_byte(b"mikd", 1)];
        if let Some(position_uuid) = position_uuid {
            fields.push(dmap_text(b"ajlp", &normalized_uuid(position_uuid)?));
        }
        if let Some(pin_action) = pin_action {
            fields.push(dmap_u32(b"ajtp", pin_action as u32));
        }
        if let Some(after) = after {
            match after {
                PinMoveTarget::Top => fields.push(dmap_u32(b"ajpt", 1)),
                PinMoveTarget::After(uuid) => {
                    fields.push(dmap_text(b"ajli", &normalized_uuid(uuid)?));
                }
            }
        }
        operations.push(dmap_container(tag, fields));
    }
    let tracker = dmap_container(b"mbcl", operations);
    Ok(dmap_container(
        b"ajne",
        vec![
            dmap_u32(b"mstc", timestamp),
            dmap_u32(b"mlid", 0),
            dmap_u32(b"musr", revision),
            tracker,
        ],
    ))
}

fn value_preview(node: &DmapNode) -> String {
    if let Some(value) = node.u32() {
        return format!("{value} (0x{value:08x})");
    }
    let text = node.text();
    if !text.is_empty() && text.chars().all(|character| !character.is_control()) {
        return text.chars().take(180).collect();
    }
    let mut hex = node
        .payload
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if hex.len() > 360 {
        hex.truncate(360);
        hex.push_str("…");
    }
    hex
}

fn format_node(node: &DmapNode, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    if node.children.is_empty() {
        out.push_str(&format!(
            "{indent}{} [{}]={}\n",
            node.tag,
            node.payload.len(),
            value_preview(node)
        ));
        return;
    }
    out.push_str(&format!(
        "{indent}{} container[{}]\n",
        node.tag,
        node.payload.len()
    ));
    for child in &node.children {
        format_node(child, depth + 1, out);
    }
}

fn format_dmap(bytes: &[u8]) -> String {
    match parse_dmap(bytes) {
        Ok(nodes) => {
            let mut out = String::new();
            for node in &nodes {
                format_node(node, 0, &mut out);
            }
            out
        }
        Err(error) => format!(
            "DMAP non parsabile: {error}\nhex: {}\n",
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        ),
    }
}

async fn attempt(
    client: &DaapClient,
    label: &str,
    path: &str,
    fields: Vec<(&str, String)>,
) -> String {
    let body = encode_form(&fields);
    if let Ok(directory) = std::env::var("AM_DAAP_DUMP_DIR") {
        let _ = std::fs::create_dir_all(&directory);
        let _ = std::fs::write(format!("{directory}/{label}-request.bin"), &body);
    }
    match client.post_form(path, &fields).await {
        Ok(response) => {
            if let Ok(directory) = std::env::var("AM_DAAP_DUMP_DIR") {
                let _ = std::fs::create_dir_all(&directory);
                let _ = std::fs::write(format!("{directory}/{label}-response.bin"), &response);
            }
            let mut formatted = format_dmap(&response);
            if formatted.len() > 16_000 {
                formatted.truncate(16_000);
                formatted.push_str("\n… output troncato …\n");
            }
            format!("=== {label} {path} ===\n{formatted}")
        }
        Err(error) => format!("=== {label} {path} ===\nERRORE: {error}\n"),
    }
}

/// Probe in sola lettura: handshake, update, playlist, brani e pin.
///
/// Le risposte vengono stampate come albero DMAP. Se `AM_DAAP_DUMP_DIR` è
/// impostato, request e response vengono salvate anche in quel percorso.
pub async fn probe(data_dir: &Path) -> Result<String, CloudSyncError> {
    let client = DaapClient::connect(data_dir).await?;
    let mut report = format!(
        "DAAP base: {}\nCUID len: {}\nSAP: {}\n",
        client.base,
        client.cuid.len(),
        client.connection.sap.is_some()
    );
    report.push_str(
        &attempt(
            &client,
            "server-info",
            "/server-info",
            vec![("session-id", "0".to_string())],
        )
        .await,
    );
    report.push('\n');
    report.push_str(
        &attempt(
            &client,
            "update",
            "/update",
            vec![("session-id", "0".to_string())],
        )
        .await,
    );
    report.push('\n');
    report.push_str(
        &attempt(
            &client,
            "containers-full",
            "/databases/1/containers",
            vec![
                ("session-id", "0".to_string()),
                ("revision-number", "1".to_string()),
                ("delta", "0".to_string()),
                ("meta", CONTAINERS_META.to_string()),
            ],
        )
        .await,
    );
    report.push('\n');
    report.push_str(
        &attempt(
            &client,
            "items-full",
            "/databases/1/items",
            vec![
                ("session-id", "0".to_string()),
                ("revision-number", "1".to_string()),
                ("delta", "0".to_string()),
                ("type", "music".to_string()),
                ("meta", "all".to_string()),
            ],
        )
        .await,
    );
    report.push('\n');
    report.push_str(
        &attempt(
            &client,
            "pins-full",
            "/databases/1/pins",
            vec![
                ("session-id", "0".to_string()),
                ("revision-number", "1".to_string()),
                ("type", "music".to_string()),
                ("meta", "all".to_string()),
            ],
        )
        .await,
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn integer(tag: &[u8; 4], value: u32) -> Vec<u8> {
        element(tag, &value.to_be_bytes())
    }

    #[test]
    fn parses_nested_pin_response() {
        let pin = [
            element(b"ajlp", b"3BA3B928-9406-458C-8A82-C5FDECA8A7F8"),
            integer(b"ajtp", 3),
            element(b"mikd", &[1]),
            integer(b"miid", 256_000_777),
        ]
        .concat();
        let list = element(b"mlcl", &element(b"mlit", &pin));
        let response = element(b"ajnr", &[integer(b"mstt", 200), list].concat());
        let nodes = parse_dmap(&response).expect("pin DMAP");
        let root = &nodes[0];
        assert_eq!(root.tag, "ajnr");
        let list = root.child("mlcl").expect("lista");
        let item = list.child("mlit").expect("voce");
        assert_eq!(
            item.child("miid").and_then(DmapNode::u32),
            Some(256_000_777)
        );
        assert_eq!(
            item.child("ajlp").map(DmapNode::text).as_deref(),
            Some("3BA3B928-9406-458C-8A82-C5FDECA8A7F8")
        );
    }

    #[test]
    fn form_encoding_matches_daap_meta() {
        let body = encode_form(&[("meta", "dmap.itemid,dmap.itemname".to_string())]);
        assert_eq!(body, b"meta=dmap.itemid%2Cdmap.itemname");
    }

    #[test]
    fn rejects_truncated_dmap() {
        assert!(parse_dmap(b"miid\0\0").is_err());
    }

    fn playlist() -> PlaylistRef {
        PlaylistRef {
            id: "p.vMO5Bq8ugEmDLYr".to_string(),
            name: "upload".to_string(),
            cloud_id: 256_001_809,
            persistent_id: 256_001_809,
            catalog_id: Some("pl.u-pMyl1DaFW7EkeM2".to_string()),
        }
    }

    fn decode_hex(value: &str) -> Vec<u8> {
        (0..value.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&value[index..index + 2], 16).expect("hex"))
            .collect()
    }

    #[test]
    fn matches_real_native_append_and_delete_captures() {
        let mut playlist = playlist();
        playlist.id = "p.B0A8vrlcxkmKlEM".to_string();
        playlist.name = "TikTok Songs".to_string();
        playlist.cloud_id = 256_001_025;
        playlist.persistent_id = 256_001_025;
        playlist.catalog_id = None;

        let append = PinEdit::append(playlist.clone(), "F9B70D81-A781-4D2D-BD29-C020773BC181");
        let body =
            build_pin_edit_body(&[append], 0x0131_3526, 0x6b26_d941).expect("append capturato");
        let expected_append = decode_hex(concat!(
            "616a6e65000000816d737463000000046b26d941",
            "6d6c696400000004000000006d7573720000000401313526",
            "6d62636c00000055616a6e610000004d6d696964000000040f424401",
            "6d696b640000000101616a6c700000002446394237304438312d413738312d344432442d",
            "424432392d433032303737334243313831616a74700000000400000003"
        ));
        assert_eq!(body, expected_append, "append DMAP diverso dalla cattura");

        let delete = PinEdit::delete(playlist);
        let body =
            build_pin_edit_body(&[delete], 0x0131_3527, 0x6b26_d945).expect("delete catturato");
        let expected_delete = decode_hex(concat!(
            "616a6e65000000496d737463000000046b26d945",
            "6d6c696400000004000000006d7573720000000401313527",
            "6d62636c0000001d616a6e64000000156d696964000000040f424401",
            "6d696b640000000101"
        ));
        assert_eq!(body, expected_delete, "delete DMAP diverso dalla cattura");
    }

    #[test]
    fn matches_real_native_move_captures() {
        let mut playlist = playlist();
        playlist.id = "p.B0A8vrlcxkmKlEM".to_string();
        playlist.name = "TikTok Songs".to_string();
        playlist.cloud_id = 256_001_025;
        playlist.persistent_id = 256_001_025;
        playlist.catalog_id = None;

        let after = PinEdit::move_after(
            playlist.clone(),
            "C510DD9C-D7B5-4029-8F66-12B96C77041F",
            "9484AC4F-0B60-4D0A-899B-07307424458A",
        );
        let body =
            build_pin_edit_body(&[after], 0x0131_352a, 0x6b26_d9d2).expect("move after catturato");
        let expected_after = decode_hex(concat!(
            "616a6e65000000a16d737463000000046b26d9d2",
            "6d6c696400000004000000006d757372000000040131352a",
            "6d62636c00000075616a6e6d0000006d6d696964000000040f424401",
            "6d696b640000000101616a6c700000002443353130444439432d443742352d343032392d384636362d",
            "313242393643373730343146616a6c690000002439343834414334462d304236302d344430412d",
            "383939422d303733303734323434353841"
        ));
        assert_eq!(
            body, expected_after,
            "move after DMAP diverso dalla cattura"
        );

        let top = PinEdit::move_to_top(playlist, "25084C30-E4E4-4DE1-97BA-97084D997BC5");
        let body =
            build_pin_edit_body(&[top], 0x0131_352a, 0x6b26_d9d4).expect("move top catturato");
        let expected_top = decode_hex(concat!(
            "616a6e65000000816d737463000000046b26d9d4",
            "6d6c696400000004000000006d757372000000040131352a",
            "6d62636c00000055616a6e6d0000004d6d696964000000040f424401",
            "6d696b640000000101616a6c700000002432353038344333302d453445342d344445312d",
            "393742412d393730383444393937424335616a70740000000400000001"
        ));
        assert_eq!(body, expected_top, "move top DMAP diverso dalla cattura");
    }

    #[test]
    fn writes_native_append_delete_and_move_envelopes() {
        let playlist = playlist();
        let edits = vec![
            PinEdit::append(playlist.clone(), "5a1c1bdc-af43-44d8-98e7-080d8ece60d3"),
            PinEdit::delete(playlist.clone()),
            PinEdit::move_to_top(playlist.clone(), "3BA3B928-9406-458C-8A82-C5FDECA8A7F8"),
            PinEdit::move_after(
                playlist.clone(),
                "9484AC4F-0B60-4D0A-899B-07307424458A",
                "3BA3B928-9406-458C-8A82-C5FDECA8A7F8",
            ),
        ];
        let body = build_pin_edit_body(&edits, 20_002_082, 1_797_677_095).expect("body");
        let root = one_root(parse_dmap(&body).expect("parse"), "ajne").expect("root");
        assert_eq!(
            root.child("mstc").and_then(DmapNode::u32),
            Some(1_797_677_095)
        );
        assert_eq!(root.child("mlid").and_then(DmapNode::u32), Some(0));
        assert_eq!(root.child("musr").and_then(DmapNode::u32), Some(20_002_082));
        let tracker = root.child("mbcl").expect("tracker");
        let tags: Vec<&str> = tracker
            .children
            .iter()
            .map(|node| node.tag.as_str())
            .collect();
        assert_eq!(tags, ["ajna", "ajnd", "ajnm", "ajnm"]);
        let append = &tracker.children[0];
        assert_eq!(
            append.child("miid").and_then(DmapNode::u32),
            Some(256_001_809)
        );
        assert_eq!(
            append
                .child("mikd")
                .and_then(|node| node.payload.first().copied()),
            Some(1)
        );
        assert_eq!(append.child("ajtp").and_then(DmapNode::u32), Some(3));
        assert_eq!(
            append.child("ajlp").map(DmapNode::text).as_deref(),
            Some("5A1C1BDC-AF43-44D8-98E7-080D8ECE60D3")
        );
        let delete = &tracker.children[1];
        assert!(delete.child("ajlp").is_none());
        assert!(delete.child("ajtp").is_none());
        let top = &tracker.children[2];
        assert_eq!(top.child("ajpt").and_then(DmapNode::u32), Some(1));
        assert!(top.child("ajli").is_none());
        let after = &tracker.children[3];
        assert_eq!(
            after.child("ajli").map(DmapNode::text).as_deref(),
            Some("3BA3B928-9406-458C-8A82-C5FDECA8A7F8")
        );
        assert!(after.child("ajpt").is_none());
    }
}
