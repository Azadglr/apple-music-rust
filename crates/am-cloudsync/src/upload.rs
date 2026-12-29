//! Upload di un brano custom nella libreria cloud dell'account.
//!
//! Percorso legacy/diagnostico di AMPLibraryAgent; il flusso attivo è in
//! `sgcourier.rs` e il riferimento consolidato è `docs/DEVELOPMENT.md`:
//!
//! 1. sessione store Windows (`store_windows` in session.json, cookie incluso);
//! 2. bag versionato → URL dei servizi;
//! 3. `cloudLibrary/enable` (AddComputer) → dizionario `cloud-info` con il
//!    CUID (e il TID se già iscritti) assegnati dal server;
//! 4. `requestLibraryUpdate` (UCGovernor) → apre la sessione di lavoro;
//! 5. payload della libreria: **plist XML** (writer ITCF FUN_14044xxx: intestazione
//!    `<?xml …?><plist>`, dict con le chiavi della richiesta, `persistent-library-id`,
//!    `tracks`, `playlists`) compresso GZIP (FUN_140907b2c), inviato con opzioni 0x808;
//! 6. il server risponde con le URL di lavoro (`download-requests-url`,
//!    `upload-responses-url`) e la sessione procede finché `all-work-completed`.
//!
//! Le costanti di protocollo (`1.7.3.57`, `Windows`, versione match 16) sono
//! quelle del client ufficiale.

use crate::account::{self, CloudAccountInfo};
use crate::anisette::{self, Family};
use crate::bag::LibraryBag;
use crate::error::CloudSyncError;
use crate::genius::{self, LibraryIdentity};
use crate::sap;
use am_auth::adi::State;
use flate2::write::GzEncoder;
use flate2::Compression;
use plist::Value;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;

/// Quanti tentativi di `requestLibraryUpdate` si tollerano per retry del server.
const MAX_UPDATE_RETRIES: usize = 3;
/// Quanto attendere tra un poll e l'altro quando il server chiede un retry.
const RETRY_FLOOR_MS: u64 = 1000;

/// Un brano di questo computer da caricare nel cloud.
#[derive(Debug, Clone)]
pub struct TrackUpload {
    pub persistent_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub path: std::path::PathBuf,
    /// Immagine embedded o personalizzata da uploadare come asset artwork.
    pub artwork: Option<Vec<u8>>,
}

/// Esito della conversazione di upload.
#[derive(Debug, Clone)]
pub struct UploadOutcome {
    /// CUID della libreria cloud (dall'enable o dalla risposta).
    pub cuid: String,
    /// Trove ID dell'iscrizione match, se presente.
    pub troveid: Option<String>,
    /// `status` dell'ultima risposta del server.
    pub status: i64,
    /// Stato testuale per l'interfaccia.
    pub message: String,
    /// Cloud-id assegnato al brano dal server (SGCourier), se noto.
    pub cloud_id: Option<String>,
}

/// Contesto di connessione ai servizi cloud: sessione Windows, anisette, bag, SAP.
pub struct CloudConnection {
    pub(crate) http: reqwest::Client,
    pub(crate) identity: anisette::UcIdentity,
    pub(crate) bag: LibraryBag,
    pub(crate) sap: Option<sap::SapContext>,
    pub(crate) signature_capable: bool,
}

/// Apre la connessione: sessione `store_windows` (con cookie), stati ADI,
/// bag versionato e sessione SAP.
pub(crate) async fn connect(data_dir: &Path) -> Result<(CloudConnection, State), CloudSyncError> {
    let session_store = am_applemusic::SessionStore::new(data_dir.join("session.json"));
    let loaded = session_store
        .load()
        .ok_or_else(|| CloudSyncError::Bag("session.json assente: connetti l'account".into()))?;
    drop(loaded);
    // Senza sessione Windows (o senza cookie) la rinnova con le credenziali
    // salvate, come farebbe l'utente rilanciando l'accesso.
    let store = crate::session::refresh_saved_session(data_dir)
        .await?
        .ok_or_else(|| CloudSyncError::SignIn("nessun accesso salvato".into()))?;
    let read_state = |name: &str| -> Result<State, CloudSyncError> {
        let text = std::fs::read_to_string(data_dir.join(name))
            .map_err(|e| CloudSyncError::Bag(format!("{name} non leggibile: {e}")))?;
        State::from_json(&text).map_err(|e| CloudSyncError::Bag(format!("{name} non valido: {e}")))
    };
    // Anisette: il provisioning windows/auth governa le richieste store, come
    // nel client reale (AMbeddedLiquidHarness → ITADIUtilities).
    let device = read_state("auth_device.json")?;
    let store_device = read_state("store_device.json")?;
    let http = crate::http_client()?;
    let timezone = tz_name();
    let mut identity = anisette::UcIdentity::new(store.clone(), device.clone(), timezone);
    identity = identity.with_windows_adi(device);
    identity.tz_offset_seconds = local_tz_offset_seconds();
    let bag = LibraryBag::fetch(&http).await?;
    let headers = anisette::uc_headers_family(&identity, now_seconds(), Family::Amd)?;
    let sap = match sap::SapContext::open(&http, &bag, &headers).await {
        Ok(context) => Some(context),
        Err(e) => {
            tracing::warn!("sessione SAP non aperta ({e}); capability=false");
            None
        }
    };
    let signature_capable = sap.is_some();
    Ok((
        CloudConnection {
            http,
            identity,
            bag,
            sap,
            signature_capable,
        },
        store_device,
    ))
}

/// Copia degli header con `X-Apple-Cuid` sostituito dal CUID della libreria
/// (il server identifica la sessione anche dall'header, non solo dal body).
fn headers_with_cuid(mut headers: Vec<(String, String)>, cuid: &str) -> Vec<(String, String)> {
    for header in headers.iter_mut() {
        if header.0 == "X-Apple-Cuid" {
            header.1 = cuid.to_string();
        }
    }
    headers
}

/// Firma il body e aggiunge gli header di firma (X-Apple-*-Action/Data).
fn signed_headers(
    connection: &CloudConnection,
    body: &[u8],
    action: &str,
    amd: bool,
) -> Vec<(String, String)> {
    if let Some(sap) = &connection.sap {
        match sap.signature_headers_for(body, action, amd) {
            Ok(extra) => return extra,
            Err(e) => tracing::warn!("firma SAP non riuscita ({e}); proseguo senza"),
        }
    }
    Vec::new()
}

/// Abilita la libreria cloud e ricava CUID/TID seguendo l'eventuale dialog.
pub(crate) async fn ensure_enabled(
    connection: &CloudConnection,
    machine_guid: &str,
) -> Result<CloudAccountInfo, CloudSyncError> {
    let enable_url = connection
        .bag
        .url("cloud-add-computer")
        .ok_or_else(|| CloudSyncError::Bag("bag senza cloud-add-computer".into()))?;
    let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Amd)?;
    let body = account::store_request_body();
    let body_bytes = genius::to_xml(&body)?;
    let mut signed = headers.clone();
    signed.extend(signed_headers(connection, &body_bytes, "SP", true));
    let mut response =
        account::enable_cloud_library(&connection.http, enable_url, machine_guid, &signed).await?;
    // Dialog di autorizzazione: il client preme "OK" eseguendo il Goto.
    for _ in 0..3 {
        let Some(goto_url) = account::dialog_goto_url(&response) else {
            break;
        };
        let body = account::store_request_body();
        let body_bytes = genius::to_xml(&body)?;
        let mut goto_headers = headers.clone();
        goto_headers.extend(signed_headers(connection, &body_bytes, "SP", true));
        response = account::perform_dialog_goto(&connection.http, &goto_url, &goto_headers).await?;
    }
    CloudAccountInfo::from_response(&response)
        .inspect(|info| {
            tracing::info!(
                cuid_len = info.cuid.len(),
                troveid_present = info.troveid.is_some(),
                "cloud-info ottenuto dall'enable"
            );
        })
        .ok_or_else(|| {
            let preview = plist_preview(&response);
            CloudSyncError::Rejected(preview)
        })
}

/// Apre la connessione e abilita la libreria. Una sessione scaduta viene
/// rinnovata e riprovata una volta.
pub(crate) async fn connect_enabled(
    data_dir: &Path,
) -> Result<(CloudConnection, CloudAccountInfo), CloudSyncError> {
    let (connection, _store_device) = connect(data_dir).await?;
    let machine_guid = connection.identity.store.guid.clone();
    match ensure_enabled(&connection, &machine_guid).await {
        Ok(info) => Ok((connection, info)),
        Err(
            error @ (CloudSyncError::Rejected(_)
            | CloudSyncError::Unexpected {
                status: 401 | 403, ..
            }),
        ) => {
            tracing::info!(%error, "sessione store Windows scaduta: si rinnova");
            crate::session::replace_rejected_session(data_dir, &connection.identity.store).await?;
            let (connection, _store_device) = connect(data_dir).await?;
            let machine_guid = connection.identity.store.guid.clone();
            let info = ensure_enabled(&connection, &machine_guid).await?;
            Ok((connection, info))
        }
        Err(error) => Err(error),
    }
}

/// CUID/TID della libreria cloud per il flusso SGCourier: apre la connessione
/// ed esegue l'enable (idempotente) per ottenere il cloud-info.
pub async fn cloud_info_for(data_dir: &Path) -> Result<CloudAccountInfo, CloudSyncError> {
    connect_enabled(data_dir).await.map(|(_, info)| info)
}

/// `requestLibraryUpdate`: apre la sessione di lavoro sul cloud e restituisce
/// la risposta del server (con le URL di lavoro).
async fn request_library_update(
    connection: &CloudConnection,
    identity: &LibraryIdentity,
    override_session: bool,
) -> Result<Value, CloudSyncError> {
    let url = connection
        .bag
        .url("library-update-request")
        .ok_or_else(|| CloudSyncError::Bag("bag senza library-update-request".into()))?;
    let url = format!("{url}?{}", identity.request_query());
    let mut override_session = override_session;
    for attempt in 0..MAX_UPDATE_RETRIES {
        let body =
            identity.request_library_update_body(override_session, connection.signature_capable);
        let body_bytes = genius::to_xml(&body)?;
        // UCGovernor parla la famiglia MD.
        let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Md)?;
        let mut signed = headers_with_cuid(headers.clone(), &identity.cuid);
        signed.extend(signed_headers(connection, &body_bytes, "SP", false));
        let response =
            genius::post_plist_ct(&connection.http, &url, &signed, &body, Some("text/xml")).await?;
        let status = genius::response_status(&response).unwrap_or(0);
        if status == 0 {
            return Ok(response);
        }
        // retry-in-ms breve → il server ci dice di ripresentarci.
        let retry = response
            .as_dictionary()
            .and_then(|d| d.get("retry-in-ms"))
            .and_then(Value::as_signed_integer)
            .unwrap_or(0);
        let in_progress = response
            .as_dictionary()
            .and_then(|d| d.get("session-in-progress"))
            .and_then(Value::as_boolean)
            .unwrap_or(false);
        if in_progress && attempt + 1 < MAX_UPDATE_RETRIES {
            override_session = true;
            continue;
        }
        if retry > 0 && retry <= 30_000 && attempt + 1 < MAX_UPDATE_RETRIES {
            tokio::time::sleep(std::time::Duration::from_millis(
                retry.max(RETRY_FLOOR_MS as i64) as u64,
            ))
            .await;
            continue;
        }
        return Ok(response);
    }
    Err(CloudSyncError::Bag(
        "requestLibraryUpdate: troppi retry del server".into(),
    ))
}

/// Costruisce il payload plist dell'upload (stato 10 `UploadLibrary`):
/// dict con le chiavi della richiesta + `persistent-library-id` + `tracks`.
pub fn upload_payload(
    identity: &LibraryIdentity,
    track: &TrackUpload,
    signature_capable: bool,
) -> Result<Value, CloudSyncError> {
    let mut dict = identity
        .request_library_update_body(false, signature_capable)
        .as_dictionary()
        .cloned()
        .unwrap_or_default();
    // FUN_140907b2c: persistent-library-id (dalla TrackData), flag da prefs,
    // poi le collezioni.
    dict.insert(
        "persistent-library-id".into(),
        Value::String(identity.cuid.clone()),
    );
    dict.insert("tracks".into(), Value::Array(vec![track_spec(track)?]));
    Ok(Value::Dictionary(dict))
}

/// Il dict di un brano per il payload. Nomi dei campi ESATTI dal cluster
/// CFString del binario (0x140d23df0-0x140d241f8, estratti col parser PE):
/// `item-name` (non "title"), `kind`, `item-checked`, `item-id`, `filename`,
/// `parent-dir`/`grandparent-dir`, `cddb-fingerprint-not-avail`. I campi
/// extra (album, size, hash-sha256) sono in vocabolari adiacenti e ignorabili.
fn track_spec(track: &TrackUpload) -> Result<Value, CloudSyncError> {
    let file = std::fs::read(&track.path)
        .map_err(|e| CloudSyncError::Bag(format!("file non leggibile: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(&file);
    let hash = format!("{:x}", hasher.finalize());
    let mut spec = plist::Dictionary::new();
    spec.insert(
        "persistent-id".into(),
        Value::String(track.persistent_id.clone()),
    );
    spec.insert("item-name".into(), Value::String(track.title.clone()));
    spec.insert("artist-name".into(), Value::String(track.artist.clone()));
    if !track.album.is_empty() {
        spec.insert("album".into(), Value::String(track.album.clone()));
    }
    spec.insert(
        "duration".into(),
        Value::Integer(plist::Integer::from(track.duration_ms as i64)),
    );
    spec.insert(
        "size".into(),
        Value::Integer(plist::Integer::from(file.len() as i64)),
    );
    spec.insert("kind".into(), Value::String("MPEG audio file".into()));
    spec.insert("item-checked".into(), Value::Boolean(true));
    // id numerico del brano nella libreria locale.
    if let Ok(numeric) = track.persistent_id.parse::<i64>() {
        spec.insert(
            "item-id".into(),
            Value::Integer(plist::Integer::from(numeric)),
        );
    }
    let path = std::path::Path::new(&track.path);
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        spec.insert("filename".into(), Value::String(name.to_string()));
    }
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        spec.insert("parent-dir".into(), Value::String(parent.to_string()));
        if let Some(grand) = path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        {
            spec.insert("grandparent-dir".into(), Value::String(grand.to_string()));
        }
    }
    // Nessun fingerprint Gracenote per i brani custom: il flag dichiara al
    // server che l'identificazione CDDB non è disponibile (come fa il client
    // reale per i file fuori catalogo) e il server chiederà il file.
    spec.insert("cddb-fingerprint-not-avail".into(), Value::Boolean(true));
    spec.insert("hash-sha256".into(), Value::String(hash));
    Ok(Value::Dictionary(spec))
}

/// Comprime in GZIP il payload (FUN_140907b2c: deflate level default, gzip).
fn gzip(data: &[u8]) -> Result<Vec<u8>, CloudSyncError> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| CloudSyncError::Plist(format!("gzip: {e}")))?;
    encoder
        .finish()
        .map_err(|e| CloudSyncError::Plist(format!("gzip: {e}")))
}

/// Sessione di lavoro aperta col server: identità, URL di upload e update-id.
pub struct WorkSession {
    pub connection: CloudConnection,
    pub info: CloudAccountInfo,
    pub identity: LibraryIdentity,
    pub upload_url: String,
    pub update_id: Option<String>,
}

/// Estrae dalla risposta di requestLibraryUpdate la URL di lavoro dello stato 10.
fn extract_upload_url(update: &Value) -> Result<String, CloudSyncError> {
    let dict = update.as_dictionary().cloned().unwrap_or_default();
    let url = ["upload-library-url", "upload-url", "payload-url"]
        .iter()
        .find_map(|key| dict.get(key).and_then(Value::as_string).map(str::to_string))
        .or_else(|| {
            // La chiave della URL non è nei dump (DAT_1411c4820): usa la prima
            // URL di lavoro, come fa il client quando la risposta la
            // sostituisce a quella del bag.
            dict.iter()
                .filter_map(|(key, value)| {
                    value.as_string().and_then(|url| {
                        url.starts_with("http")
                            .then(|| (key.clone(), url.to_string()))
                    })
                })
                .find(|(key, _)| !key.contains("auth-service") && !key.contains("opt-out"))
                .map(|(_, url)| url)
        });
    url.ok_or_else(|| {
        CloudSyncError::Bag("sessione aperta ma senza URL di upload nella risposta".into())
    })
}

/// Apre la conversazione: connessione, enable/cloud-info, requestLibraryUpdate.
pub async fn open_session(data_dir: &Path) -> Result<WorkSession, CloudSyncError> {
    let (connection, _store_device) = connect(data_dir).await?;
    // CUID: quello del client è il GUID dello store, ma il server può
    // riassegnarne uno (cloud-info); l'enable lo porta a casa.
    let machine_guid = connection.identity.store.guid.clone();
    let info = ensure_enabled(&connection, &machine_guid).await?;
    let identity = LibraryIdentity {
        cuid: info.cuid.clone(),
        tid: info.troveid.clone(),
        machine_name: machine_name(),
        library_name: library_name(),
        num_tracks: 1,
    };
    let mut update = request_library_update(&connection, &identity, false).await?;
    let mut status = genius::response_status(&update).unwrap_or(0);
    if status == 4007 {
        // 4007 = "sessione rinviata": capita sulla prima update subito dopo
        // l'enable, mentre il server propaga la libreria. Si ripresenta una
        // volta sola dopo una pausa breve.
        tracing::info!("sessione rinviata (4007), nuovo tentativo tra 12 s");
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        update = request_library_update(&connection, &identity, false).await?;
        status = genius::response_status(&update).unwrap_or(0);
    }
    if status != 0 {
        // Il server di solito spiega il rifiuto nel corpo (customerMessage…):
        // log completo e anteprima nel messaggio per l'utente.
        let preview = plist_preview(&update);
        tracing::warn!(status, %preview, "requestLibraryUpdate rifiutato");
        return Err(CloudSyncError::Bag(format!(
            "requestLibraryUpdate status {status}: {preview}"
        )));
    }
    let upload_url = extract_upload_url(&update)?;
    let dict = update.as_dictionary().cloned().unwrap_or_default();
    let update_id = dict
        .get("update-id")
        .and_then(Value::as_string)
        .map(str::to_string);
    Ok(WorkSession {
        connection,
        info,
        identity,
        upload_url,
        update_id,
    })
}

/// Stato 10: dict a chiave singola {payload: dati gzip}, opzioni 0x808.
pub async fn send_payload(
    session: &WorkSession,
    track: &TrackUpload,
) -> Result<UploadOutcome, CloudSyncError> {
    let connection = &session.connection;
    let payload = upload_payload(&session.identity, track, connection.signature_capable)?;
    let payload_bytes = genius::to_xml(&payload)?;
    let compressed = gzip(&payload_bytes)?;
    let mut body = plist::Dictionary::new();
    body.insert("payload".into(), Value::Data(compressed));
    // L'upload dello stato 10 usa la famiglia store (domini MZFinance).
    let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Amd)?;
    let mut signed = headers_with_cuid(headers, &session.identity.cuid);
    signed.extend(signed_headers(connection, &payload_bytes, "SP", true));
    let response = genius::post_plist_ct(
        &connection.http,
        &session.upload_url,
        &signed,
        &Value::Dictionary(body),
        Some("text/xml"),
    )
    .await
    .map_err(|e| CloudSyncError::Bag(format!("upload payload: {e}")))?;
    let status = genius::response_status(&response).unwrap_or(0);
    let preview = plist_preview(&response);
    if status != 0 {
        tracing::warn!(status, %preview, "payload rifiutato");
        return Ok(UploadOutcome {
            cuid: session.info.cuid.clone(),
            troveid: session.info.troveid.clone(),
            status,
            message: format!("payload rifiutato (status {status}): {preview}"),
            cloud_id: None,
        });
    }
    // La risposta di solito porta gli step successivi (lavori di matching,
    // URL per l'audio…): la teniamo nel log e nel messaggio.
    tracing::info!(status, %preview, "payload accettato");
    Ok(UploadOutcome {
        cuid: session.info.cuid.clone(),
        troveid: session.info.troveid.clone(),
        status,
        message: format!("payload inviato (status {status}): {preview}"),
        cloud_id: None,
    })
}

/// Upload di un brano custom: l'intera conversazione.
///
/// Dal 2026-12 il flusso reale è SGCourier (catturato dal client ufficiale):
/// requestCloudLibraryUpdate → updateLibrary → checkCloudUpdateStatus →
/// ciclo di azioni (hash-track, fingerprint, upload asset presigned).
/// La vecchia macchina a stati resta sotto come probe diagnostici.
pub async fn upload_track(
    data_dir: &Path,
    track: &TrackUpload,
) -> Result<UploadOutcome, CloudSyncError> {
    let noop = |_stage: crate::sgcourier::UploadStage| {};
    crate::sgcourier::upload_track(data_dir, track, &noop).await
}

/// Anteprima testuale di una risposta plist per i messaggi d'errore.
pub fn plist_preview(value: &Value) -> String {
    let mut xml = Vec::new();
    let ok = value.to_writer_xml(&mut xml).is_ok();
    let text = if ok {
        String::from_utf8_lossy(&xml).into_owned()
    } else {
        format!("{value:?}")
    };
    text.chars().take(300).collect()
}

pub(crate) fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn local_tz_offset_seconds() -> i32 {
    chrono::Local::now().offset().local_minus_utc()
}

fn tz_name() -> String {
    chrono::Local::now().format("%Z").to_string()
}

pub fn machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "RustMusic".into())
}

pub fn library_name() -> String {
    "Libreria".into()
}

/// Dump XML completo (con tetto) di una risposta plist.
fn dump_plist(value: &Value, cap: usize) -> String {
    let mut xml = Vec::new();
    if value.to_writer_xml(&mut xml).is_ok() {
        String::from_utf8_lossy(&xml).chars().take(cap).collect()
    } else {
        format!("{value:?}")
    }
}

/// Estrae la prima URL http dal dizionario (chiavi non note a priori).
fn first_http_url(dict: &plist::Dictionary) -> Option<String> {
    dict.iter()
        .filter_map(|(key, value)| {
            value
                .as_string()
                .filter(|url| url.starts_with("http"))
                .map(|url| (key.clone(), url.to_string()))
        })
        .find(|(key, _)| !key.contains("auth-service") && !key.contains("opt-out"))
        .map(|(_, url)| url)
}

/// Probe del flusso COMPLETO post-payload, replicando la macchina a stati del
/// client reale (percorso legacy; vedi docs/DEVELOPMENT.md, sezione SGCourier/upload):
///
/// - stato 9: riproposte di requestLibraryUpdate sull'URL DI SESSIONE
///   dell'ultima risposta (non sul bag!), con body base SENZA `num-tracks`;
/// - stato 0xc/0xd: `checkUpdateProcessingStatus` (bag `library-update-check`)
///   per chiedere se l'elaborazione è finita;
/// - stato 0x17: i lavori di matching arrivano come `download-requests-url`.
///
/// Ogni risposta è dumpata per intero nel report.
pub async fn flow_probe(
    data_dir: &Path,
    track: Option<TrackUpload>,
) -> Result<String, CloudSyncError> {
    let mut report = String::new();
    let (connection, _store_device) = connect(data_dir).await?;
    report.push_str(&format!(
        "connessione ok (SAP: {})\n",
        connection.sap.is_some()
    ));

    let machine_guid = connection.identity.store.guid.clone();
    let info = ensure_enabled(&connection, &machine_guid).await?;
    report.push_str(&format!(
        "enable ok: cuid_len={} troveid={:?}\n",
        info.cuid.len(),
        info.troveid
    ));

    let identity = LibraryIdentity {
        cuid: info.cuid.clone(),
        tid: info.troveid.clone(),
        machine_name: machine_name(),
        library_name: library_name(),
        num_tracks: 1,
    };

    // Stato 4: il server accetta richieste di aggiornamento?
    if let Some(accepting_url) = connection.bag.url("library-update-accepting-requests") {
        let url = format!("{accepting_url}?{}", identity.request_query());
        let body = identity.request_library_update_body(false, connection.signature_capable);
        let body_bytes = genius::to_xml(&body)?;
        let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Md)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        signed.extend(signed_headers(&connection, &body_bytes, "SP", false));
        match genius::post_plist_ct(&connection.http, &url, &signed, &body, Some("text/xml")).await
        {
            Ok(value) => {
                report.push_str(
                    "=== libraryUpdateAcceptingRequests ===
",
                );
                report.push_str(&dump_plist(&value, 2000));
                report.push('\n');
            }
            Err(e) => report.push_str(&format!("accepting-requests: errore {e}\n")),
        }
    }

    let update = request_library_update(&connection, &identity, false).await?;
    report.push_str("=== risposta requestLibraryUpdate ===\n");
    report.push_str(&dump_plist(&update, 4000));
    report.push('\n');
    if genius::response_status(&update).unwrap_or(0) != 0 {
        return Ok(report);
    }
    let mut work_url = extract_upload_url(&update)?;
    report.push_str(&format!("URL di sessione: {work_url}\n"));

    if let Some(track) = track {
        // Stato 10: payload verso l'URL di sessione, dump completo.
        let payload = upload_payload(&identity, &track, connection.signature_capable)?;
        let payload_bytes = genius::to_xml(&payload)?;
        let compressed = gzip(&payload_bytes)?;
        let mut body = plist::Dictionary::new();
        body.insert("payload".into(), Value::Data(compressed));
        let headers =
            anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Amd)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        signed.extend(signed_headers(&connection, &payload_bytes, "SP", true));
        let response = genius::post_plist_ct(
            &connection.http,
            &work_url,
            &signed,
            &Value::Dictionary(body),
            Some("text/xml"),
        )
        .await
        .map_err(|e| CloudSyncError::Bag(format!("upload payload: {e}")))?;
        report.push_str("=== risposta payload ===\n");
        report.push_str(&dump_plist(&response, 4000));
        report.push('\n');
        // La risposta può ruotare l'URL di sessione: aggiorna.
        if let Some(dict) = response.as_dictionary() {
            if let Some(url) = first_http_url(dict) {
                work_url = url;
                report.push_str(&format!("URL di sessione aggiornata: {work_url}\n"));
            }
        }
    }

    // Body dei re-request (stato 9 → rispedisce lo stato 8): body completo
    // con num-tracks, senza override (flag solo su session-in-progress).
    let base = identity.request_library_update_body(false, connection.signature_capable);
    let update_id = update
        .as_dictionary()
        .and_then(|d| d.get("update-id"))
        .and_then(Value::as_string)
        .map(str::to_string);
    // Body del check (stato 0xc): base + update-id salvato dal client.
    let mut check_body = base.clone();
    if let (Some(dict), Some(id)) = (check_body.as_dictionary_mut(), update_id.clone()) {
        dict.insert("update-id".into(), Value::String(id));
    }

    let check_url = connection
        .bag
        .url("library-update-check")
        .map(|url| format!("{url}?{}", identity.request_query()));
    report.push_str(&format!(
        "checkUpdateProcessingStatus: {:?} (update-id={update_id:?})\n",
        check_url
    ));

    // Firma le risposte: se la risposta cambia rispetto alla precedente
    // (o è un errore) la dumpiamo per intero; altrimenti una riga.
    let mut last_signature = String::new();
    for round in 1..=60u32 {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;

        // Stato 9: riproposta sull'URL di sessione corrente.
        let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Md)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        let base_bytes = genius::to_xml(&base)?;
        signed.extend(signed_headers(&connection, &base_bytes, "SP", false));
        match genius::post_plist_ct(
            &connection.http,
            &work_url,
            &signed,
            &base,
            Some("text/xml"),
        )
        .await
        {
            Ok(value) => {
                let signature = dump_plist(&value, 2500);
                let status = genius::response_status(&value).unwrap_or(0);
                if signature != last_signature {
                    report.push_str(&format!(
                        "--- round {round} · riproposta su sessione (status {status}) ---\n{signature}\n"
                    ));
                    last_signature = signature;
                } else {
                    report.push_str(&format!(
                        "round {round}: riproposta status {status} (retry)\n"
                    ));
                }
                if let Some(dict) = value.as_dictionary() {
                    if dict.contains_key("download-requests-url") {
                        report.push_str(">>> download-requests-url presente: lavori disponibili\n");
                    }
                    if dict.get("all-work-completed").and_then(Value::as_boolean) == Some(true) {
                        report.push_str(">>> all-work-completed = true\n");
                    }
                    if let Some(url) = first_http_url(dict) {
                        if url != work_url {
                            work_url = url;
                            report.push_str(&format!("URL di sessione aggiornata: {work_url}\n"));
                        }
                    }
                }
            }
            Err(e) => report.push_str(&format!("round {round} riproposta: errore {e}\n")),
        }

        // Stato 0xc: checkUpdateProcessingStatus sul bag (ogni 2 round).
        if let Some(url) = &check_url {
            if round % 2 == 0 {
                let headers =
                    anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Md)?;
                let mut signed = headers_with_cuid(headers, &identity.cuid);
                signed.extend(signed_headers(&connection, &base_bytes, "SP", false));
                match genius::post_plist_ct(
                    &connection.http,
                    url,
                    &signed,
                    &check_body,
                    Some("text/xml"),
                )
                .await
                {
                    Ok(value) => {
                        let status = genius::response_status(&value).unwrap_or(0);
                        report.push_str(&format!(
                            "--- round {round} · checkUpdateProcessingStatus (status {status}) ---\n{}\n",
                            dump_plist(&value, 2500)
                        ));
                    }
                    Err(e) => report.push_str(&format!("round {round} check: errore {e}\n")),
                }
            }
        }
    }
    Ok(report)
}

/// Diagnostica della conversazione enable + requestLibraryUpdate (+ payload
/// opzionale): esegue le richieste reali con la sessione salvata e restituisce
/// un report leggibile. Una sola enable/update per chiamata, per non irritare
/// il server.
pub async fn diagnostic_probe(
    data_dir: &Path,
    track: Option<TrackUpload>,
) -> Result<String, CloudSyncError> {
    let mut report = String::new();
    let (connection, _store_device) = connect(data_dir).await?;
    report.push_str(&format!(
        "connessione ok (SAP: {})\n",
        connection.sap.is_some()
    ));
    for key in ["library-update-request", "cloud-library-update-request"] {
        report.push_str(&format!("bag[{key}] = {:?}\n", connection.bag.url(key)));
    }
    let machine_guid = connection.identity.store.guid.clone();
    let info = ensure_enabled(&connection, &machine_guid).await?;
    report.push_str(&format!(
        "enable ok: cuid_len={} troveid={:?}\n",
        info.cuid.len(),
        info.troveid
    ));
    let identity = LibraryIdentity {
        cuid: info.cuid.clone(),
        tid: info.troveid.clone(),
        machine_name: machine_name(),
        library_name: library_name(),
        num_tracks: 1,
    };
    report.push_str(&format!(
        "identity: machine-name={:?} library-name={:?}\n",
        identity.machine_name, identity.library_name
    ));
    let update = request_library_update(&connection, &identity, false).await?;
    let status = genius::response_status(&update).unwrap_or(0);
    report.push_str(&format!(
        "requestLibraryUpdate (num-tracks=1): status {status}\n"
    ));
    let mut xml = Vec::new();
    if update.to_writer_xml(&mut xml).is_ok() {
        let text = String::from_utf8_lossy(&xml);
        report.push_str(&format!(
            "risposta: {}\n",
            text.chars().take(1200).collect::<String>()
        ));
    }
    if status != 0 {
        return Ok(report);
    }
    let upload_url = extract_upload_url(&update)?;
    report.push_str(&format!("URL di lavoro: {upload_url}\n"));
    let dict = update.as_dictionary().cloned().unwrap_or_default();
    let update_id = dict
        .get("update-id")
        .and_then(Value::as_string)
        .map(str::to_string);
    let session = WorkSession {
        connection,
        info,
        identity,
        upload_url,
        update_id,
    };
    if let Some(track) = track {
        let outcome = send_payload(&session, &track).await?;
        report.push_str(&format!(
            "payload: status={} {}\n",
            outcome.status, outcome.message
        ));
        // Ciclo di lavorazione: il server risponde al payload con retry-in-ms;
        // il client reale ripresenta requestLibraryUpdate finché non ci sono
        // più lavori. Qui lo seguiamo per vedere cosa chiede il server.
        for round in 1..=8 {
            tokio::time::sleep(std::time::Duration::from_secs(6)).await;
            let update =
                request_library_update(&session.connection, &session.identity, false).await?;
            let status = genius::response_status(&update).unwrap_or(0);
            let mut xml = Vec::new();
            let body = if update.to_writer_xml(&mut xml).is_ok() {
                String::from_utf8_lossy(&xml)
                    .chars()
                    .take(900)
                    .collect::<String>()
            } else {
                format!("{update:?}")
            };
            report.push_str(&format!("round {round}: status {status} | {body}\n"));
            if status != 0 {
                break;
            }
        }
    }
    Ok(report)
}

/// Probe READ-ONLY: checkUpdateProcessingStatus con un CUID dato (default:
/// quello reale del client ufficiale), senza enable né payload. Serve a
/// validare la meccanica del check e a vedere se il server ha lavori pending.
pub async fn cuid_check_probe(
    data_dir: &Path,
    cuid: &str,
    update_id: Option<&str>,
) -> Result<String, CloudSyncError> {
    let mut report = String::new();
    let (connection, _store_device) = connect(data_dir).await?;
    report.push_str(&format!(
        "connessione ok (SAP: {})
",
        connection.sap.is_some()
    ));
    let identity = LibraryIdentity {
        cuid: cuid.to_string(),
        tid: None,
        machine_name: machine_name(),
        library_name: library_name(),
        num_tracks: 0,
    };
    let mut check_body = identity.request_library_update_body(false, connection.signature_capable);
    if let (Some(dict), Some(id)) = (check_body.as_dictionary_mut(), update_id) {
        dict.insert("update-id".into(), Value::String(id.to_string()));
    }
    let body_bytes = genius::to_xml(&check_body)?;
    let url = connection
        .bag
        .url("library-update-check")
        .ok_or_else(|| CloudSyncError::Bag("library-update-check mancante nel bag".into()))?;
    let url = format!("{url}?{}", identity.request_query());
    report.push_str(&format!(
        "check URL: {url}
"
    ));
    for round in 1..=3u32 {
        let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Md)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        signed.extend(signed_headers(&connection, &body_bytes, "SP", false));
        match genius::post_plist_ct(
            &connection.http,
            &url,
            &signed,
            &check_body,
            Some("text/xml"),
        )
        .await
        {
            Ok(value) => {
                let status = genius::response_status(&value).unwrap_or(0);
                report.push_str(&format!(
                    "--- round {round} · checkUpdateProcessingStatus (status {status}) ---
{}
",
                    dump_plist(&value, 4000)
                ));
                if let Some(dict) = value.as_dictionary() {
                    for key in [
                        "sim-url",
                        "sim-md5",
                        "retrieve-sim-delay-in-ms",
                        "need-fingerprints-url",
                        "upload-responses-url",
                        "match-session",
                        "match-state",
                        "download-requests-url",
                        "all-work-completed",
                    ] {
                        if dict.contains_key(key) {
                            report.push_str(&format!(
                                ">>> PRESENTE [{key}]
"
                            ));
                        }
                    }
                }
            }
            Err(e) => report.push_str(&format!(
                "round {round}: errore {e}
"
            )),
        }
        if round < 3 {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        }
    }
    Ok(report)
}

/// Probe: esegue l'enable e dumpa la RISPOSTA COMPLETA (tutte le chiavi),
/// per individuare direttive non gestite (should-pre-fingerprint ecc.).
pub async fn enable_dump_probe(data_dir: &Path) -> Result<String, CloudSyncError> {
    let mut report = String::new();
    let (connection, _store_device) = connect(data_dir).await?;
    let machine_guid = connection.identity.store.guid.clone();
    let enable_url = connection
        .bag
        .url("cloud-add-computer")
        .ok_or_else(|| CloudSyncError::Bag("bag senza cloud-add-computer".into()))?;
    let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Amd)?;
    let body = account::store_request_body();
    let body_bytes = genius::to_xml(&body)?;
    let mut signed = headers.clone();
    signed.extend(signed_headers(&connection, &body_bytes, "SP", true));
    let response =
        account::enable_cloud_library(&connection.http, enable_url, &machine_guid, &signed).await?;
    report.push_str("=== risposta enable COMPLETA ===\n");
    report.push_str(&dump_plist(&response, 20000));
    report.push('\n');
    Ok(report)
}
/// Spec brano "vocabolario puro": SOLO campi presenti in
/// `library-update-fields` del bag, senza inventati (hash-sha256, size,
/// album). persistent-id = GUID hex 16 byte (MD5 dell'id locale).
fn track_spec_vocab(track: &TrackUpload) -> Result<Value, CloudSyncError> {
    let path = std::path::Path::new(&track.path);
    let mut spec = plist::Dictionary::new();
    // persistent-id GUID: MD5 dell'id locale, uppercase, 32 hex (16 byte).
    let digest = md5_hex_upper(&track.persistent_id);
    spec.insert("persistent-id".into(), Value::String(digest));
    spec.insert("item-name".into(), Value::String(track.title.clone()));
    spec.insert("artist-name".into(), Value::String(track.artist.clone()));
    spec.insert(
        "duration".into(),
        Value::Integer(plist::Integer::from(track.duration_ms as i64)),
    );
    spec.insert("kind".into(), Value::String("MPEG audio file".into()));
    spec.insert("item-checked".into(), Value::Boolean(true));
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        spec.insert("filename".into(), Value::String(name.to_string()));
    }
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        spec.insert("parent-dir".into(), Value::String(parent.to_string()));
        if let Some(grand) = path
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        {
            spec.insert("grandparent-dir".into(), Value::String(grand.to_string()));
        }
    }
    spec.insert("protected".into(), Value::Boolean(false));
    spec.insert(
        "track-number".into(),
        Value::Integer(plist::Integer::from(0)),
    );
    spec.insert(
        "track-count".into(),
        Value::Integer(plist::Integer::from(0)),
    );
    spec.insert("year".into(), Value::Integer(plist::Integer::from(0)));
    spec.insert("composer-name".into(), Value::String(String::new()));
    spec.insert("genre-name".into(), Value::String(String::new()));
    spec.insert("cddb-fingerprint-not-avail".into(), Value::Boolean(true));
    Ok(Value::Dictionary(spec))
}

fn md5_hex_upper(input: &str) -> String {
    // GUID 16 byte: primi 16 byte di SHA256 dell'id locale, hex uppercase.
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let out = hasher.finalize();
    out[..16].iter().map(|b| format!("{b:02X}")).collect()
}

/// Esito sintetico di una risposta: elenca le chiavi distintive (per capire
/// se il server ha lavori per noi).
fn summarize_response(value: &Value) -> String {
    let mut keys = Vec::new();
    if let Some(dict) = value.as_dictionary() {
        for key in [
            "retry-in-ms",
            "back-off-delay-in-ms",
            "session-in-progress",
            "work-in-progress",
            "all-work-completed",
            "sim-url",
            "sim-md5",
            "retrieve-sim-delay-in-ms",
            "need-fingerprints-url",
            "download-requests-url",
            "upload-responses-url",
            "additional-fields-url",
            "match-session",
            "match-state",
            "total-tracks",
            "total-tracks-to-match",
            "total-tracks-to-upload",
            "tracks-matched",
            "tracks-uploaded",
            "update-id",
            "status",
        ] {
            if dict.contains_key(key) {
                let v = match &dict[key] {
                    Value::String(s) => s.chars().take(60).collect::<String>(),
                    other => format!("{other:?}"),
                };
                keys.push(format!("{key}={v}"));
            }
        }
    }
    keys.join(" ")
}

/// Probe matrice: varianti del payload/body per capire cosa sblocca il
/// server. Ogni variante usa una sessione fresca (enable, update, payload e
/// poi alternanza check/re-request). Report per variante.
pub async fn matrix_probe(data_dir: &Path, track: &TrackUpload) -> Result<String, CloudSyncError> {
    let mut report = String::new();
    report.push_str(&run_variant(data_dir, track, "A: vocab-only + GUID pid", false, false).await?);
    report.push_str(
        &run_variant(
            data_dir,
            track,
            "B: A + payload gzip RAW (no wrapper)",
            true,
            false,
        )
        .await?,
    );
    Ok(report)
}

async fn run_variant(
    data_dir: &Path,
    track: &TrackUpload,
    label: &str,
    raw_gzip: bool,
    _unused: bool,
) -> Result<String, CloudSyncError> {
    let mut report = format!("\n######## VARIANTE {label} ########\n");
    let (connection, _store_device) = connect(data_dir).await?;
    let machine_guid = connection.identity.store.guid.clone();
    let info = ensure_enabled(&connection, &machine_guid).await?;
    report.push_str(&format!("cuid sessione: {}\n", info.cuid));
    let identity = LibraryIdentity {
        cuid: info.cuid.clone(),
        tid: info.troveid.clone(),
        machine_name: machine_name(),
        library_name: library_name(),
        num_tracks: 1,
    };
    let update = request_library_update(&connection, &identity, false).await?;
    if genius::response_status(&update).unwrap_or(0) != 0 {
        report.push_str(&format!(
            "update status {}\n{}\n",
            genius::response_status(&update).unwrap_or(0),
            dump_plist(&update, 800)
        ));
        return Ok(report);
    }
    let work_url = extract_upload_url(&update)?;
    let update_id = update
        .as_dictionary()
        .and_then(|d| d.get("update-id"))
        .and_then(Value::as_string)
        .map(str::to_string);
    report.push_str(&format!("sessione: {work_url} (update-id {update_id:?})\n"));

    // Payload: plist XML con body base + persistent-library-id + tracks,
    // compresso gzip. Wrapper {"payload": data} o body gzip RAW.
    let mut payload_dict = identity
        .request_library_update_body(false, connection.signature_capable)
        .as_dictionary()
        .cloned()
        .unwrap_or_default();
    payload_dict.insert(
        "persistent-library-id".into(),
        Value::String(identity.cuid.clone()),
    );
    payload_dict.insert(
        "tracks".into(),
        Value::Array(vec![track_spec_vocab(track)?]),
    );
    let payload_bytes = genius::to_xml(&Value::Dictionary(payload_dict))?;
    let compressed = gzip(&payload_bytes)?;

    if raw_gzip {
        let headers =
            anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Amd)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        signed.extend(signed_headers(&connection, &payload_bytes, "SP", true));
        signed.push(("Content-Type".into(), "application/x-gzip".into()));
        let mut req = connection.http.post(&work_url);
        for (k, v) in &signed {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req
            .body(compressed.clone())
            .send()
            .await
            .map_err(|e| CloudSyncError::Bag(format!("raw gzip: {e}")))?;
        let text = resp.text().await.unwrap_or_default();
        let preview: String = text.chars().take(300).collect();
        report.push_str(&format!("payload RAW gzip http: {preview}\n"));
    } else {
        let mut wrapper = plist::Dictionary::new();
        wrapper.insert("payload".into(), Value::Data(compressed));
        let headers =
            anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Amd)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        signed.extend(signed_headers(&connection, &payload_bytes, "SP", true));
        let response = genius::post_plist_ct(
            &connection.http,
            &work_url,
            &signed,
            &Value::Dictionary(wrapper),
            Some("text/xml"),
        )
        .await
        .map_err(|e| CloudSyncError::Bag(format!("upload payload: {e}")))?;
        report.push_str(&format!("payload: {}\n", summarize_response(&response)));
    }

    let base = identity.request_library_update_body(false, connection.signature_capable);
    let mut check_body = base.clone();
    if let (Some(dict), Some(id)) = (check_body.as_dictionary_mut(), update_id.as_deref()) {
        dict.insert("update-id".into(), Value::String(id.to_string()));
    }
    let check_url = connection
        .bag
        .url("library-update-check")
        .map(|u| format!("{u}?{}", identity.request_query()))
        .ok_or_else(|| CloudSyncError::Bag("bag senza library-update-check".into()))?;
    for round in 1..=6u32 {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        let headers = anisette::uc_headers_family(&connection.identity, now_seconds(), Family::Md)?;
        let mut signed = headers_with_cuid(headers, &identity.cuid);
        let bb = genius::to_xml(&check_body)?;
        signed.extend(signed_headers(&connection, &bb, "SP", false));
        match genius::post_plist_ct(
            &connection.http,
            &check_url,
            &signed,
            &check_body,
            Some("text/xml"),
        )
        .await
        {
            Ok(v) => report.push_str(&format!("check {round}: {}\n", summarize_response(&v))),
            Err(e) => report.push_str(&format!("check {round}: errore {e}\n")),
        }
    }
    Ok(report)
}
