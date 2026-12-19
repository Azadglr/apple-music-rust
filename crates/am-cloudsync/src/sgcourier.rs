//! Upload di brani custom con il protocollo **SGCourier reale** del client

//! ufficiale Apple Music Windows (AMPLibraryAgent 1.7.3).

//!

//! L'intero flusso Ã¨ stato catturato dal traffico live del client (hook

//! schannel su AMPLibraryAgent, dicembre 2026) e documentato in

//! `progress-upload.md` (scratch di sessione). Sequenza:

//!

//! 1. `shouldPreFingerprint` (plist vuoto, senza firma) â€” best effort;

//! 2. `requestCloudLibraryUpdate` (UCGovernor) â†’ URL di upload + update-id;

//! 3. `POST url` (updateLibrary) con il dict completo della traccia;

//! 4. `checkCloudUpdateStatus` in polling finchÃ© il server non apre la

//!    sessione SGCourier (session-id + URL di lavoro);

//! 5. `getLibraryUpdateResponse` â†’ cloud-id del brano;

//! 6. ciclo di lavoro server-driven: `downloadRequests` â†’ azioni

//!    (`hash-track`, `prepare-fingerprint`, `upload-fingerprint`,

//!    `prepare-track`, `upload-track`) â†’ report su `uploadResponses`; ogni

//!    risposta puÃ² contenere l'azione successiva.

//!

//! I PUT degli asset (fingerprint + audio) vanno su URL presigned AWS SigV4

//! (store-XXX.blobstore.apple.com) fornite dal server, con gli header

//! `requiredHeaders` dettati dall'azione (Content-Type/Content-Length/

//! Content-MD5/Date).

//!

//! La firma SAP (`X-Apple-ActionSignature`, envelope 510B) Ã¨ presente nel

//! client reale su requestCloudLibraryUpdate, updateLibrary,

//! checkCloudUpdateStatus, SGCourier/downloadRequests e

//! SGCourier/uploadResponses (catture 0099/0101/0104/0108/0112/2594/2597/â€¦).

//! Struttura envelope: `[02 | nonce16 | prev16 | blob_len u32 | blob | tail]`

//! dove il nostro `am_auth::sap::sign` produce i primi 501B e il tail Ã¨ la

//! costante di 9 byte `0104040201000dab5e` (identica su tutte le catture;

//! nessun CRC su packet/blob la riproduce â†’ costante del client Windows).

//! Con la firma attiva `signature-generation-capable` = true (come il

//! client reale). Il body firmato Ã¨ quello gzip sul wire di default;

//! `AM_SAP_SIG_BODY=plain` per firmare il plist non compresso.



use crate::error::CloudSyncError;

use crate::upload::{machine_name, TrackUpload};

use am_auth::adi::{self, State};

use am_auth::sap::{self, Platform};

use base64::Engine as _;

use flate2::write::GzEncoder;

use flate2::Compression;

use plist::Value;

use sha2::{Digest, Sha256};

use std::io::{Read, Write};

use std::path::Path;

use std::time::Duration;



/// Coda costante dell'envelope X-Apple-ActionSignature del client Windows

/// (presente identica su tutte le firme catturate, dopo i 501B di SAP).

const SAP_ACTION_TAIL: [u8; 9] = [0x01, 0x04, 0x04, 0x02, 0x01, 0x00, 0x0d, 0xab, 0x5e];



/// Log di debug: stampa solo se AM_DEBUG è impostato.

macro_rules! dbg {

    ($($arg:tt)*) => {

        if std::env::var("AM_DEBUG").is_ok() {

            println!($($arg)*);

        }

    };

}



/// Host dei servizi genius (pattern UCGovernor/SGCourier del client reale).

pub const GENIUS_BASE: &str = "https://genius-3.itunes.apple.com";



/// User-Agent ESATTO dell'agent del client ufficiale (dalle catture).

pub const AGENT_USER_AGENT: &str =

    "AMPLibraryAgent/1.7.3 (Windows 10.0.26200 x64; x64) Chromium/159.0.4402.55 build/57 (dt:2)";



/// Codec audio dichiarato per gli mp3 (dalla cattura: 0x6D703327).

const AUDIO_CODEC_MP3: i64 = 1_836_082_535;





/// Accesso a una chiave di un dizionario plist (Value non ha `.get`).

fn vget<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {

    value.as_dictionary().and_then(|d| d.get(key))

}



/// Copia di una chiave stringa.

fn vstr(value: &Value, key: &str) -> Option<String> {

    vget(value, key).and_then(Value::as_string).map(str::to_string)

}



/// Copia di una chiave intera.

fn vint(value: &Value, key: &str) -> Option<i64> {

    vget(value, key).and_then(Value::as_signed_integer)

}



/// Fase di lavoro, per l'interfaccia (spinner, percentuali, esito).

#[derive(Debug, Clone)]

pub enum UploadStage {

    /// Connessione ai servizi.

    Connecting,

    /// Libreria inviata, il server la elabora.

    LibrarySent,

    /// Attesa apertura sessione (polling).

    Waiting { attempt: u32 },

    /// Azione in corso (hash, fingerprint, upload assetâ€¦).

    Working { action: String },

    /// Trasferimento asset verso il blobstore.

    Uploading { sent: u64, total: u64 },

    /// Completato: cloud-id assegnato.

    Done { cloud_id: Option<String> },

}



/// Contesto autenticato per le richieste genius.

struct SgContext {

    http: reqwest::Client,

    /// CUID della libreria cloud.

    cuid: String,

    /// Troveid dell'iscrizione, se noto.

    troveid: Option<String>,

    /// Base comune di tutti i body (chiavi esatte della cattura).

    base: plist::Dictionary,

    /// Header comuni (senza Cookie/Data, che cambiano per richiesta).

    cookie: String,

    dsid: String,

    token: String,

    storefront: String,

    guid: String,

    adi_state: State,

    tz_offset: i32,

    /// Sessione SAP viva per X-Apple-ActionSignature (se il setup Ã¨ riuscito).

    sap: Option<sap::Session>,

}



impl SgContext {

    /// Header di una richiesta genius (ordine e nomi dalla cattura).

    fn headers(&self, cuid_override: bool) -> Vec<(String, String)> {

        let now = std::time::SystemTime::now();

        let mut headers = vec![

            (

                "User-Agent".into(),

                AGENT_USER_AGENT.to_string(),

            ),

            ("Accept-Language".into(), "en-us".into()),

            ("X-Apple-Store-Front".into(), self.storefront.clone()),

            ("X-Apple-Tz".into(), self.tz_offset.to_string()),

            ("X-Token".into(), self.token.clone()),

            (

                "X-Apple-Cuid".into(),

                if cuid_override {

                    self.cuid.clone()

                } else {

                    self.guid.clone()

                },

            ),

            (

                "X-Apple-I-MD".into(),

                adi::otp_header(&self.adi_state, now_seconds())

                    .unwrap_or_default(),

            ),

            (

                "X-Apple-I-MD-M".into(),

                adi::machine_header(&self.adi_state),

            ),

            ("X-Apple-I-MD-RINFO".into(), "84215040".into()),

            ("Cache-Control".into(), "no-cache".into()),

            ("Connection".into(), "Keep-Alive".into()),

            ("Content-Type".into(), "application/x-apple-plist".into()),

        ];

        if !self.cookie.is_empty() {

            headers.push(("Cookie".into(), self.cookie.clone()));

        }

        if let Ok(date) = http_date(now) {

            headers.push(("Date".into(), date));

        }

        headers

    }



    /// Copia dei body base (ogni richiesta ha il suo dict).

    fn body_base(&self) -> Value {

        Value::Dictionary(self.base.clone())

    }

}



/// Apre il contesto: sessione store, CUID/TID dal cloud-info, base body.

async fn open_context(data_dir: &Path) -> Result<SgContext, CloudSyncError> {

    let session_store = am_applemusic::SessionStore::new(data_dir.join("session.json"));

    let loaded = session_store

        .load()

        .ok_or_else(|| CloudSyncError::Bag("session.json assente: connetti l'account".into()))?;

    let mut store = loaded.store_windows.clone();

    if store

        .as_ref()

        .map(|w| w.cookie.as_deref().unwrap_or("").is_empty())

        .unwrap_or(true)

    {

        if let Ok(Some(fresh)) = crate::session::refresh_saved_session(data_dir).await {

            store = Some(fresh);

        }

    }

    let mut store = store.ok_or_else(|| {

        CloudSyncError::Bag("sessione store Windows assente: rifai l'accesso".into())

    })?;

    if store.cookie.as_deref().unwrap_or("").is_empty() {

        return Err(CloudSyncError::Bag(

            "sessione store Windows senza cookie: rifai l'accesso".into(),

        ));

    }

    // Debug: override del cookie (e token) da file, per test A/B con catture.

    if let Ok(path) = std::env::var("AM_COOKIE_FILE") {

        if let Ok(text) = std::fs::read_to_string(&path) {

            store.cookie = Some(text.trim().to_string());

            eprintln!("[sgcourier] cookie override da {path}");

        }

    }

    if let Ok(path) = std::env::var("AM_TOKEN_FILE") {

        if let Ok(text) = std::fs::read_to_string(&path) {

            store.password_token = text.trim().to_string();

            eprintln!("[sgcourier] token override da {path}");

        }

    }

    let read_state = |name: &str| -> Result<State, CloudSyncError> {

        let text = std::fs::read_to_string(data_dir.join(name))

            .map_err(|e| CloudSyncError::Bag(format!("{name} non leggibile: {e}")))?;

        State::from_json(&text).map_err(|e| CloudSyncError::Bag(format!("{name} non valido: {e}")))

    };

    let device = read_state("auth_device.json")?;

    let http = crate::http_client()?;



    // CUID/TROVEID: dal cloud-info (enable) â€” l'enable Ã¨ idempotente e il

    // server risponde con i dati della libreria giÃ  iscritta.

    let info = crate::upload::cloud_info_for(data_dir).await?;

    // Test: override del CUID con quello della libreria reale (variabile d'ambiente).

    let cuid = std::env::var("AM_CUID").unwrap_or(info.cuid.clone());

    let troveid = info.troveid.clone();



    // Sessione SAP per la firma delle richieste (X-Apple-ActionSignature).

    // Il client reale rifÃ  il setup a ogni avvio (blob diverso per sessione)

    // e lo manda AUTENTICATO (cookie store, X-Token, CUID, anisette): se il

    // setup fallisce prosegui senza firma, come il client in modalitÃ  degradata.

    let sap_headers: Vec<(String, String)> = vec![

        ("User-Agent".into(), AGENT_USER_AGENT.to_string()),

        ("Accept-Language".into(), "en-us".into()),

        ("X-Apple-Store-Front".into(), store.storefront.clone()),

        ("X-Apple-Tz".into(), local_tz_offset_seconds().to_string()),

        ("X-Token".into(), store.password_token.clone()),

        ("X-Apple-Cuid".into(), cuid.clone()),

        (

            "X-Apple-I-MD".into(),

            adi::otp_header(&device, now_seconds()).unwrap_or_default(),

        ),

        ("X-Apple-I-MD-M".into(), adi::machine_header(&device)),

        ("X-Apple-I-MD-RINFO".into(), "84215040".into()),

        ("Cookie".into(), store.cookie.clone().unwrap_or_default()),

    ];

    let sap_session = match sap::open_platform(

        &http,

        "https://s.mzstatic.com/sap/setupCert.plist",

        "https://fpinit.itunes.apple.com/v1/signSapSetup",

        Platform::Windows,

        &sap_headers,

    )

    .await

    {

        Ok(session) => Some(session),

        Err(e) => {

            eprintln!("[sgcourier] setup SAP fallito ({e}); invio senza firma");

            None

        }

    };



    let mut base = plist::Dictionary::new();

    base.insert("auto-update".into(), Value::Boolean(true));

    base.insert("cloud-incremental-update".into(), Value::Boolean(true));

    base.insert("cloud-manual-update".into(), Value::Boolean(false));

    base.insert("cuid".into(), Value::String(cuid.clone()));

    base.insert("incremental".into(), Value::Boolean(false));

    base.insert(

        "itunes-match-protocol-version".into(),

        Value::Integer(16.into()),

    );

    base.insert("itunes-platform".into(), Value::String("Windows".into()));

    base.insert(

        "itunes-version".into(),

        Value::String(crate::genius::PROTOCOL_VERSION.into()),

    );

    base.insert("library-name".into(), Value::String(library_name()));

    base.insert("machine-name".into(), Value::String(machine_name()));

    base.insert("min-compatible-version".into(), Value::Integer(1.into()));

    base.insert(

        "min-itunes-match-compatible-version".into(),

        Value::Integer(4.into()),

    );

    base.insert("protocol-version".into(), Value::Integer(1.into()));

    // true con firma attiva (come il client reale), false nel degrado.

    base.insert(

        "signature-generation-capable".into(),

        Value::Boolean(sap_session.is_some()),

    );

    base.insert("sims-are-optional".into(), Value::Boolean(true));

    if let Some(tid) = &troveid {

        base.insert("troveid".into(), Value::String(tid.clone()));

    }



    Ok(SgContext {

        http,

        cuid,

        troveid,

        base,

        cookie: store.cookie.clone().unwrap_or_default(),

        dsid: store.dsid.clone(),

        token: store.password_token.clone(),

        storefront: store.storefront.clone(),

        guid: store.guid.clone(),

        adi_state: device,

        tz_offset: local_tz_offset_seconds(),

        sap: sap_session,

    })

}



/// POST plist gzip â†’ risposta plist.

async fn post_gzip(

    context: &SgContext,

    url: &str,

    body: &Value,

    sign: bool,

) -> Result<Value, CloudSyncError> {

    // AM_BODY_FILE: sostituisce il body con il contenuto di un file (test A/B

    // col body reale catturato, byte-identico a quello del client ufficiale).

    let xml = match std::env::var("AM_BODY_FILE") {

        Ok(path) => std::fs::read(&path)

            .map_err(|e| CloudSyncError::Bag(format!("AM_BODY_FILE {path}: {e}")))?,

        Err(_) => crate::genius::to_xml(body)?,

    };

    let gzipped = gzip(&xml)?;

    let mut headers = context.headers(true);

    if sign {

        if let Some(session) = &context.sap {

            // Il client reale firma il body inviato (gzip sul wire di

            // default); AM_SAP_SIG_BODY=plain per firmare il plist nudo.

            let signed: &[u8] = match std::env::var("AM_SAP_SIG_BODY").as_deref() {

                Ok("plain") => &xml,

                _ => &gzipped,

            };

            let mut envelope = session.sign(signed)?;

            envelope.extend_from_slice(&SAP_ACTION_TAIL);

            headers.push((

                "X-Apple-ActionSignature".into(),

                base64::engine::general_purpose::STANDARD.encode(&envelope),

            ));

        }

    }

    let mut request = context.http.post(url).body(gzipped);

    request = request.header("Content-Encoding", "gzip");

    let mut dump_headers = String::new();

    for (name, value) in headers.drain(..) {

        dump_headers.push_str(&format!("{name}: {value}\r\n"));

        request = request.header(name, value);

    }

    if let Ok(dump_path) = std::env::var("AM_DUMP_REQ") {

        let mut content = format!("POST {url}\r\n\r\n{dump_headers}\r\n").into_bytes();

        content.extend_from_slice(b"\r\n=== BODY XML ===\r\n");

        content.extend_from_slice(&xml);

        let _ = std::fs::write(&dump_path, content);

    }
    if let Ok(dir) = std::env::var("AM_DUMP_DIR") {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::SeqCst);
        let mut content = format!("POST {url}\r\n\r\n{dump_headers}\r\n").into_bytes();
        content.extend_from_slice(b"\r\n=== BODY XML ===\r\n");
        content.extend_from_slice(&xml);
        let _ = std::fs::write(format!("{dir}/{n:04}.txt"), content);
    }

    let response = request

        .send()

        .await

        .map_err(|e| CloudSyncError::transport(&e))?;

    let status = response.status();

    let bytes = response

        .bytes()

        .await

        .map_err(|e| CloudSyncError::transport(&e))?;

    if let Ok(dir) = std::env::var("AM_DUMP_DIR") {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RCOUNT: AtomicUsize = AtomicUsize::new(0);
        let n = RCOUNT.fetch_add(1, Ordering::SeqCst);
        let _ = std::fs::write(format!("{dir}/resp_{n:04}.bin"), &bytes);
    }

    if !status.is_success() {

        return Err(CloudSyncError::Unexpected {

            status: status.as_u16(),

            body: String::from_utf8_lossy(&bytes).chars().take(400).collect(),

        });

    }

    // La risposta puÃ² essere gzip o plain.

    let text = if bytes.starts_with(&[0x1f, 0x8b]) {

        let mut decoder = flate2::read::GzDecoder::new(&bytes[..]);

        let mut out = Vec::new();

        decoder

            .read_to_end(&mut out)

            .map_err(|e| CloudSyncError::Plist(format!("gunzip risposta: {e}")))?;

        out

    } else {

        bytes.to_vec()

    };

    Value::from_reader(std::io::Cursor::new(text))

        .map_err(|e| CloudSyncError::Plist(format!("risposta non parsabile: {e}")))

}



/// Estrae il valore di un parametro dalla query string di un URL.
fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split('?').nth(1)?;
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        let k = it.next().unwrap_or_default();
        if k == key {
            return Some(it.next().unwrap_or_default().to_string());
        }
    }
    None
}

/// 1+2: shouldPreFingerprint (restituisce l'URL di updateLibrary della sessione).

async fn should_pre_fingerprint(context: &SgContext) -> Option<String> {

    let url = format!("{GENIUS_BASE}/SGCourier/shouldPreFingerprint/?dsid={}", context.dsid);

    let body = Value::Dictionary(plist::Dictionary::new());

    // Body PLAIN (non gzip), senza firma.

    if let Ok(xml) = crate::genius::to_xml(&body) {

        let mut request = context.http.post(&url).body(xml);

        for (name, value) in context.headers(true) {

            request = request.header(name, value);

        }

        match request.send().await {

            Ok(response) => {

                let status = response.status();

                let bytes = response.bytes().await.unwrap_or_default();

                // La risposta può essere gzip: decomprimi prima di parsificare.
                let text_bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
                    use std::io::Read as _;
                    let mut decoder = flate2::read::GzDecoder::new(&bytes[..]);
                    let mut out = Vec::new();
                    if decoder.read_to_end(&mut out).is_err() {
                        return None;
                    }
                    out
                } else {
                    bytes.to_vec()
                };

                let text = String::from_utf8_lossy(&text_bytes);

                tracing::info!(%status, body = %text, "shouldPreFingerprint");

                dbg!("[shouldPreFingerprint] http {status}: {text}");

                // Il client reale usa il `url` (di updateLibrary) e il `cuid`
                // restituiti da shouldPreFingerprint per le chiamate successive.
                let parsed = plist::Value::from_reader_xml(text.as_bytes()).ok()?;
                let upload_url = vstr(&parsed, "url").map(|s| s.to_string());
                if let Some(cuid) = vstr(&parsed, "cuid") {
                    dbg!("[shouldPreFingerprint] cuid={cuid}");
                }
                upload_url
            }

            Err(error) => {
                dbg!("[shouldPreFingerprint] errore: {error}");
                None
            }
        }
    } else {
        None
    }

}



/// 3: requestCloudLibraryUpdate â†’ (url di upload, update-id corto).

async fn request_cloud_library_update(

    context: &SgContext,

    num_tracks: i64,

) -> Result<(String, String), CloudSyncError> {

    let mut body = context.body_base();

    let dict = body.as_dictionary_mut().expect("base Ã¨ un dict");

    dict.insert("num-tracks".into(), Value::Integer(num_tracks.into()));

    let url = format!("{GENIUS_BASE}/WebObjects/UCGovernor.woa/wa/requestCloudLibraryUpdate");

    let response = post_gzip(context, &url, &body, true).await?;

    dbg!("[rclu] risposta: {}", preview(&response).chars().take(1200).collect::<String>());

    let status = vint(&response, "status").unwrap_or(-1);

    if status != 0 {

        return Err(CloudSyncError::Bag(format!(

            "requestCloudLibraryUpdate status {status}: {}",

            preview(&response)

        )));

    }

    let url = vstr(&response, "url")

        .ok_or_else(|| CloudSyncError::Bag("requestCloudLibraryUpdate senza url".into()))?;

    let update_id = vstr(&response, "update-id").unwrap_or_default();

    Ok((url, update_id))

}



/// 4: updateLibrary con il dict completo del brano.

async fn send_library_update(

    context: &SgContext,

    upload_url: &str,

    track: &TrackUpload,

) -> Result<Value, CloudSyncError> {

    let mut body = context.body_base();

    let dict = body.as_dictionary_mut().expect("base Ã¨ un dict");

    dict.insert(

        "persistent-library-id".into(),

        Value::String(persistent_library_id(&context.cuid)),

    );

    dict.insert("itre".into(), Value::Integer(0.into()));

    dict.insert(

        "tracks".into(),

        Value::Array(vec![track_dictionary(track)?]),

    );

    if let Ok(dump_path) = std::env::var("AM_DUMP_REQ") {

        if let Ok(xml) = crate::genius::to_xml(&body) {

            let _ = std::fs::write(format!("{dump_path}.library"), xml);

        }

    }

    let response = post_gzip(context, upload_url, &body, true).await?;

    let status = vint(&response, "status").unwrap_or(-1);

    if status != 0 {

        return Err(CloudSyncError::Bag(format!(

            "updateLibrary status {status}: {}",

            preview(&response)

        )));

    }

    // Il client reale rispetta retry-in-ms di updateLibrary (es. 5000) prima di

    // fare checkCloudUpdateStatus: senza attesa il server risponde 4010.

    if let Some(retry) = vint(&response, "retry-in-ms") {

        dbg!("[updateLibrary] retry-in-ms={retry}; attesa come il client reale");

        tokio::time::sleep(Duration::from_millis(retry.clamp(1_000, 60_000) as u64)).await;

    }

    Ok(response)

}



/// 5: checkCloudUpdateStatus in polling â†’ sessione SGCourier.

async fn wait_for_session(

    context: &SgContext,

    update_id: &str,

    progress: &(dyn Fn(UploadStage) + Send + Sync),

) -> Result<Value, CloudSyncError> {

    let url = format!("{GENIUS_BASE}/WebObjects/UCGovernor.woa/wa/checkCloudUpdateStatus");

    let deadline = std::time::Instant::now() + Duration::from_secs(15 * 60);

    for attempt in 1..=120u32 {

        progress(UploadStage::Waiting { attempt });

        let mut body = context.body_base();

        body.as_dictionary_mut()

            .expect("base Ã¨ un dict")

            .insert("update-id".into(), Value::String(update_id.to_string()));

        let response = post_gzip(context, &url, &body, true).await?;

        let status = vint(&response, "status").unwrap_or(-1);

        println!(

            "[poll] attempt {attempt} status={status} retry={:?} body={}",

            vint(&response, "retry-in-ms"),

            preview(&response).chars().take(300).collect::<String>()

        );

        let has_session = vget(&response, "session-id").is_some()

            && vget(&response, "download-requests-url").is_some();

        if has_session {

            return Ok(response);

        }

        // 0 = in elaborazione, 4010/4030 = transitori (come il client reale che

        // fa polling finchÃ© il server non apre la sessione): si riprova con il

        // retry-in-ms del server invece di fallire al primo errore.

        if status == 0 || status == 4010 || status == 4030 {

            if std::time::Instant::now() > deadline {

                return Err(CloudSyncError::Bag(

                    "il server non ha aperto la sessione di upload in tempo".into(),

                ));

            }

            // Rispetta retry-in-ms del server (puÃ² essere 60s per l'elaborazione

            // del brano): il clamp alto evita di bombardare il server.

            let retry = vint(&response, "retry-in-ms")

                .unwrap_or(5_000)

                .clamp(1_000, 90_000) as u64;

            tokio::time::sleep(Duration::from_millis(retry)).await;

            continue;

        }

        return Err(CloudSyncError::Bag(format!(

            "checkCloudUpdateStatus status {status}: {}",

            preview(&response)

        )));

    }

    Err(CloudSyncError::Bag(

        "il server non ha aperto la sessione di upload in tempo".into(),

    ))

}



/// 6: getLibraryUpdateResponse â†’ cloud-id del brano (per l'interfaccia).

async fn fetch_cloud_ids(context: &SgContext, additional_fields_url: &str) -> Vec<(String, i64)> {

    let body = context.body_base();

    match post_gzip(context, additional_fields_url, &body, false).await {

        Ok(response) => vget(&response, "tracks")

            .and_then(Value::as_array)

            .map(|tracks| {

                tracks

                    .iter()

                    .filter_map(|t| {

                        let pid = vstr(t, "persistent-id")?;

                        let cid = vint(t, "cloud-id")?;

                        Some((pid, cid))

                    })

                    .collect()

            })

            .unwrap_or_default(),

        Err(_) => Vec::new(),

    }

}



/// 7: ciclo di lavoro SGCourier finchÃ© il server non ha piÃ¹ azioni.

async fn run_work_loop(

    context: &SgContext,

    session: &Value,

    track: &TrackUpload,

    progress: &(dyn Fn(UploadStage) + Send + Sync),

) -> Result<Option<i64>, CloudSyncError> {

    let session_id = vint(session, "session-id").unwrap_or(0);

    let download_url = vstr(session, "download-requests-url")

        .ok_or_else(|| CloudSyncError::Bag("sessione senza download-requests-url".into()))?;

    let upload_responses_url = vstr(session, "upload-responses-url")

        .ok_or_else(|| CloudSyncError::Bag("sessione senza upload-responses-url".into()))?;



    // Dati del file, calcolati una volta.

    let file = std::fs::read(&track.path)

        .map_err(|e| CloudSyncError::Bag(format!("file non leggibile: {e}")))?;

    let mut sha = Sha256::new();

    sha.update(&file);

    let sha256_upper = format!("{:X}", sha.finalize());

    let md5_upper = format!("{:X}", md5::compute(&file));



    // Coda di azioni da eseguire: (cloud-id, azione).

    let mut pending: Vec<(i64, Value)> = Vec::new();

    let mut match_state: i64 = 12;
    let mut download_count: i64 = 0;

    let mut cloud_id_seen: Option<i64> = None;

    let mut completed = false;



    for round in 0..60u32 {

        // 1. Se non ci sono azioni pendenti, chiedi lavoro al server.

        if pending.is_empty() {

            if completed {

                break;

            }

            let mut body = context.body_base();

            let d = body.as_dictionary_mut().expect("base Ã¨ un dict");

            d.insert("match-state".into(), Value::Integer(match_state.into()));
            d.insert("session-id".into(), Value::Integer(session_id.into()));
            // Il client reale: la prima downloadRequests non ha sequence-id e
            // work-in-progress=false; le successive incrementano sequence-id e
            // segno work-in-progress=true finché c'è lavoro da fare.
            if download_count > 0 {
                d.insert("sequence-id".into(), Value::Integer(download_count.into()));
                d.insert("work-in-progress".into(), Value::Boolean(true));
            } else {
                d.insert("work-in-progress".into(), Value::Boolean(false));
            }
            download_count += 1;
            let response = post_gzip(context, &download_url, &body, true).await?;

            pending.extend(extract_actions(&response));

            let back_off = vint(&response, "back-off-delay-in-ms")

                .unwrap_or(500)

                .clamp(200, 5_000) as u64;

            if pending.is_empty() {

                // Nessun lavoro: il server sta elaborando (es. il fingerprint
                // appena uploaddato). Il client reale continua a fare polling
                // con downloadRequests finché non arriva prepare-track.
                if round > 40 {

                    break;

                }

                tokio::time::sleep(Duration::from_millis(back_off.max(1_000))).await;

                continue;

            }

            tokio::time::sleep(Duration::from_millis(back_off)).await;

        }



        // 2. Esegui le azioni pendenti (un report per gruppo di cloud-id).

        let mut reports: Vec<Value> = Vec::new();

        for (action_cloud_id, action) in pending.drain(..) {

            let name = vstr(&action, "action").unwrap_or_default();

            progress(UploadStage::Working { action: name.clone() });

            if let Some(cid) = Some(action_cloud_id) {

                cloud_id_seen.get_or_insert(cid);

            }

            let report = match name.as_str() {

                "hash-track" => {

                    let mut r = echo_action(&action);

                    r.insert("action".into(), Value::String("hash-track".into()));

                    let mut audio = plist::Dictionary::new();

                    audio.insert("hash-type".into(), Value::String("sha256".into()));

                    audio.insert("hash-value".into(), Value::String(sha256_upper.clone()));

                    audio.insert("status".into(), Value::Integer(0.into()));

                    let mut assets = plist::Dictionary::new();

                    assets.insert("audio".into(), Value::Dictionary(audio));

                    r.insert("assets".into(), Value::Dictionary(assets));

                    r

                }

                "prepare-fingerprint" => {

                    // Blob signature: override da file (AM_FP_FILE) per test col
                    // fingerprint reale catturato; altrimenti sintetico.
                    let blob = match std::env::var("AM_FP_FILE").ok().and_then(|p| std::fs::read(p).ok()) {
                        Some(b) if !b.is_empty() => {
                            tracing::info!(len = b.len(), "fingerprint override da AM_FP_FILE");
                            b
                        }
                        _ => synthetic_fingerprint(track.duration_ms as u64),
                    };

                    let mut r = echo_action(&action);

                    r.insert("action".into(), Value::String("prepare-fingerprint".into()));

                    r.insert(

                        "file-size".into(),

                        Value::Integer((blob.len() as i64).into()),

                    );

                    r.insert(

                        "fingerprint-type".into(),

                        Value::String(

                            vstr(&action, "fingerprint-type").unwrap_or_else(|| "signature".into()),

                        ),

                    );

                    r.insert("hash-type".into(), Value::String("md5".into()));

                    r.insert(

                        "hash-value".into(),

                        Value::String(format!("{:X}", md5::compute(&blob)).to_uppercase()),

                    );

                    FP_BLOB.with(|cell| *cell.borrow_mut() = Some(blob));

                    r

                }

                "upload-fingerprint" => {

                    let blob = FP_BLOB.with(|cell| cell.borrow_mut().take()).unwrap_or_default();

                    let code = execute_presigned(context, &action, &blob, progress).await?;

                    // Il client reale fa polling dopo il PUT e prima di
                    // inviare il report: diamo tempo al server di elaborare
                    // l'asset sul blobstore.
                    tokio::time::sleep(std::time::Duration::from_secs(8)).await;

                    let mut r = echo_action(&action);

                    r.insert("action".into(), Value::String("upload-fingerprint".into()));

                    // Il server si aspetta fingerprint-type nel report (il reale
                    // lo manda = "signature"); senza il server risponde "complete".
                    let fpt = vstr(&action, "fingerprint-type")
                        .unwrap_or_else(|| "signature".into());
                    r.insert("fingerprint-type".into(), Value::String(fpt));

                    r.insert("response-code".into(), Value::Integer(code.into()));

                    r

                }

                "prepare-track" => {

                    let mut r = echo_action(&action);

                    r.insert("action".into(), Value::String("prepare-track".into()));

                    let mut audio = plist::Dictionary::new();

                    audio.insert(

                        "file-size".into(),

                        Value::Integer((file.len() as i64).into()),

                    );

                    audio.insert("hash-type".into(), Value::String("md5".into()));

                    audio.insert("hash-value".into(), Value::String(md5_upper.clone()));

                    audio.insert("status".into(), Value::Integer(0.into()));

                    audio.insert("upload-type".into(), Value::String("clean".into()));

                    let mut assets = plist::Dictionary::new();

                    assets.insert("audio".into(), Value::Dictionary(audio));

                    r.insert("assets".into(), Value::Dictionary(assets));

                    r

                }

                "upload-track" => {

                    let code = execute_presigned(context, &action, &file, progress).await?;

                    tokio::time::sleep(std::time::Duration::from_secs(8)).await;

                    let mut r = echo_action(&action);

                    r.insert("action".into(), Value::String("upload-track".into()));

                    r.insert("response-code".into(), Value::Integer(code.into()));

                    r

                }

                other => {

                    tracing::info!(action = %other, "azione SGCourier non gestita: segnalo senza dati");

                    let mut r = echo_action(&action);

                    r.insert("action".into(), Value::String(other.to_string()));

                    r.insert("response-code".into(), Value::Integer(0.into()));

                    r

                }

            };

            match_state = match name.as_str() {

                // Sequenza reale catturata: match-state resta 13 per hash-track,
                // prepare-fingerprint E upload-fingerprint; diventa 5 solo dopo
                // prepare-track. upload-fingerprint NON cambia lo stato.
                "hash-track" | "prepare-fingerprint" | "upload-fingerprint" => 13,

                "prepare-track" | "upload-track" => 5,

                _ => match_state,

            };

            // Raggruppa i report per cloud-id.

            let existing = reports

                .iter_mut()

                .find(|r| vint(r, "cloud-id") == Some(action_cloud_id));

            if let Some(entry) = existing {

                if let Some(actions) = entry

                    .as_dictionary_mut()

                    .and_then(|d| d.get_mut("actions"))

                    .and_then(Value::as_array_mut)

                {

                    actions.push(Value::Dictionary(report));

                }

            } else {

                let mut item = plist::Dictionary::new();

                item.insert("cloud-id".into(), Value::Integer(action_cloud_id.into()));

                item.insert(

                    "actions".into(),

                    Value::Array(vec![Value::Dictionary(report)]),

                );

                reports.push(Value::Dictionary(item));

            }

        }



        // 3. Invia i report; la risposta puÃ² contenere NUOVE azioni.

        let mut body = context.body_base();

        {

            let d = body.as_dictionary_mut().expect("base Ã¨ un dict");

            d.insert("match-state".into(), Value::Integer(match_state.into()));

            d.insert("session-id".into(), Value::Integer(session_id.into()));

            d.insert("work-in-progress".into(), Value::Boolean(false));

            d.insert("payload".into(), Value::Array(reports));

        }

        let response = post_gzip(context, &upload_responses_url, &body, true).await?;
        if let Ok(dump_path) = std::env::var("AM_DUMP_REQ") {
            if let Ok(xml) = crate::genius::to_xml(&body) {
                let _ = std::fs::write(format!("{dump_path}.upresponses"), xml);
            }
        }

        // Le prossime azioni NON arrivano necessariamente in questa risposta:
        // il client reale fa una nuova downloadRequests per chiederle. Non
        // impostiamo completed qui: il loop deve continuare a downloadRequests.
        let next = extract_actions(&response);
        pending.extend(next);

    }



    Ok(cloud_id_seen)

}



/// Esegue il PUT presigned descritto dall'azione (upload-fingerprint /

/// upload-track) e restituisce il codice HTTP.

async fn execute_presigned(

    context: &SgContext,

    action: &Value,

    payload: &[u8],

    progress: &(dyn Fn(UploadStage) + Send + Sync),

) -> Result<i64, CloudSyncError> {

    let upload_info = vget(action, "upload-info")

        .cloned()

        .or_else(|| {

            vget(action, "assets").and_then(|assets| {

                assets.as_dictionary().and_then(|dict| {

                    dict.values().find_map(|v| vstr(v, "upload-info").map(|_| v.clone()))

                })

            })

        })

        .ok_or_else(|| CloudSyncError::Bag("azione di upload senza upload-info".into()))?;

    let operations = vget(&upload_info, "operations")

        .and_then(Value::as_array)

        .ok_or_else(|| CloudSyncError::Bag("upload-info senza operations".into()))?;

    let operation = operations

        .first()

        .ok_or_else(|| CloudSyncError::Bag("operations vuoto".into()))?;

    let endpoint = vstr(operation, "endpoint")

        .ok_or_else(|| CloudSyncError::Bag("operazione senza endpoint".into()))?;

    // Gli endpoint arrivano con &amp; XML-escapati: la lettura plist li

    // decodifica giÃ , ma per sicurezza normalizziamo.

    let endpoint = endpoint.replace("&amp;", "&");



    let mut request = context.http.put(&endpoint).body(payload.to_vec());

    request = request.header("User-Agent", AGENT_USER_AGENT);

    request = request.header("Accept-Encoding", "gzip");

    request = request.header("Cache-Control", "no-cache");

    if let Some(headers) = vget(operation, "requiredHeaders").and_then(Value::as_array) {

        for header in headers {

            let key = vstr(header, "key").unwrap_or_default();

            let value = vstr(header, "value");

            let generated = vget(header, "clientGenerated")

                .and_then(Value::as_boolean)

                .unwrap_or(false);

            match key.as_str() {

                "Content-Type" => {

                    let ct = value.unwrap_or_else(|| "application/octet-stream".into());

                    request = request.header("Content-Type", ct);

                }

                "Content-Length" => {

                    request = request.header("Content-Length", payload.len().to_string());

                }

                "Content-MD5" => {

                    let digest = base64_md5(payload);

                    request = request.header("Content-MD5", digest);

                }

                "Date" if generated => {

                    if let Ok(date) = http_date(std::time::SystemTime::now()) {

                        request = request.header("Date", date);

                    }

                }

                other => {

                    if let Some(value) = value {

                        request = request.header(other, value);

                    }

                }

            }

        }

    }

    progress(UploadStage::Uploading {

        sent: 0,

        total: payload.len() as u64,

    });

    let response = request

        .send()

        .await

        .map_err(|e| CloudSyncError::transport(&e))?;

    let status = response.status().as_u16();

    if !(200..300).contains(&status) {

        let body = response.text().await.unwrap_or_default();

        tracing::warn!(status, %endpoint, "PUT presigned rifiutato");

        return Err(CloudSyncError::Unexpected {

            status,

            body: body.chars().take(300).collect(),

        });

    }

    Ok(status as i64)

}



/// Estrae le azioni dal payload di una risposta (downloadRequests o

/// uploadResponses): [(cloud-id, azione)].

fn extract_actions(response: &Value) -> Vec<(i64, Value)> {

    let mut out = Vec::new();

    let Some(payload) = vget(response, "payload").and_then(Value::as_array) else {

        return out;

    };

    for item in payload {

        let cloud_id = vint(item, "cloud-id").unwrap_or(0);

        if let Some(actions) = vget(item, "actions").and_then(Value::as_array) {

            for action in actions {

                out.push((cloud_id, action.clone()));

            }

        }

    }

    out

}



/// Copia `response-data` (e altri metadati) dall'azione del server nel report.

fn echo_action(action: &Value) -> plist::Dictionary {

    let mut report = plist::Dictionary::new();

    for key in ["response-data", "cloud-id", "duration", "timestamp", "resets"] {

        if let Some(value) = vget(action, key) {

            report.insert(key.to_string(), value.clone());

        }

    }

    report

}



// Thread-local per passare il blob della fingerprint tra le azioni.

thread_local! {

    static FP_BLOB: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };

}



/// Blob fingerprint sintetico: header reale catturato (magic 0xCAFE2580,

/// versione, payload-len) + payload nullo proporzionale alla durata

/// (un'entry da 12 byte ogni 64 ms, come nel campione reale).

fn synthetic_fingerprint(duration_ms: u64) -> Vec<u8> {

    let entries = (duration_ms / 64).max(1) as usize;

    let payload_len = entries * 12;

    let mut blob = Vec::with_capacity(48 + payload_len);

    // Header: copia dei primi 12 byte catturati (magic + versione), poi i

    // campi chiave: payload-len (u32 LE a offset 8) e flag 0x43006010.

    blob.extend_from_slice(&[0x80, 0x25, 0xfe, 0xca, 0x32, 0x3d, 0xbc, 0x12, 0xbc, 0x34, 0x00, 0x00]);

    blob.extend_from_slice(&(payload_len as u32).to_le_bytes());

    blob.extend_from_slice(&[0x10, 0x60, 0x00, 0x43]);

    blob.extend_from_slice(&[0u8; 16]); // campi riservati (zero nel campione)

    blob.extend_from_slice(&[0u8; 12]); // fino a 48 byte totali

    blob.resize(48 + payload_len, 0);

    blob

}



/// Content-MD5 base64 del payload.

fn base64_md5(data: &[u8]) -> String {

    use base64::Engine as _;

    let digest = md5::compute(data);

    base64::engine::general_purpose::STANDARD.encode(digest.0)

}



/// Compressione gzip del body.

fn gzip(data: &[u8]) -> Result<Vec<u8>, CloudSyncError> {

    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());

    encoder

        .write_all(data)

        .map_err(|e| CloudSyncError::Plist(format!("gzip: {e}")))?;

    encoder

        .finish()

        .map_err(|e| CloudSyncError::Plist(format!("gzip: {e}")))

}



/// Data HTTP (RFC 1123) per gli header Date.

fn http_date(time: std::time::SystemTime) -> Result<String, CloudSyncError> {

    let seconds = time

        .duration_since(std::time::UNIX_EPOCH)

        .map(|d| d.as_secs() as i64)

        .unwrap_or(0);

    let dt = chrono::DateTime::from_timestamp(seconds, 0)

        .ok_or_else(|| CloudSyncError::Bag("timestamp non valido".into()))?;

    Ok(dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string())

}



/// Data plist da SystemTime.

fn plist_date(time: std::time::SystemTime) -> Value {

    // Il formato plist standard (come il client reale) NON ammette fractions of

    // second: se i nanosecondi sono non-zero la crate plist li stampa e il body

    // diventa non parsabile dal server. Tronchiamo ai secondi interi.

    let secs = time

        .duration_since(std::time::UNIX_EPOCH)

        .map(|d| d.as_secs())

        .unwrap_or(0);

    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);

    Value::Date(plist::Date::from(time))

}



/// persistent-library-id: 16 hex uppercase stabili dal CUID (come il client:

/// 321A6C8AAFDAB01B).

fn persistent_library_id(cuid: &str) -> String {

    // Il client reale usa il `db-persistent-id` della libreria iTunes locale

    // (iTunes Library.plist), in esadecimale maiuscolo a 16 cifre. Lo leggiamo

    // se presente; override via AM_LIBRARY_PERSISTENT_ID; fallback: hash del CUID.

    if let Ok(v) = std::env::var("AM_LIBRARY_PERSISTENT_ID") {

        if !v.is_empty() {

            return v;

        }

    }

    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {

        let home = std::path::PathBuf::from(home);

        let candidates = [

            home.join("Music/iTunes/iTunes Library.plist"),

            home.join("Music/Apple Music/iTunes Library.plist"),

        ];

        for path in candidates {

            if let Ok(data) = std::fs::read(&path) {

                if let Ok(Value::Dictionary(dict)) = plist::Value::from_reader(std::io::Cursor::new(data)) {

                    if let Some(id) = dict.get("db-persistent-id").and_then(Value::as_unsigned_integer) {

                        return format!("{id:016X}");

                    }

                }

            }

        }

    }

    let mut hasher = Sha256::new();

    hasher.update(cuid.as_bytes());

    hasher.update(b"persistent-library");

    let out = hasher.finalize();

    out[..8].iter().map(|b| format!("{b:02X}")).collect()

}



/// persistent-id del brano: 16 hex uppercase stabili.

pub fn track_persistent_id(local_id: &str) -> String {

    let mut hasher = Sha256::new();

    hasher.update(local_id.as_bytes());

    let out = hasher.finalize();

    out[..8].iter().map(|b| format!("{b:02X}")).collect()

}



/// album-id: u64 stabile dal nome album (il client usa 4795262492326605547).

fn album_id(album: &str) -> u64 {

    let mut hasher = Sha256::new();

    hasher.update(album.as_bytes());

    let out = hasher.finalize();

    u64::from_be_bytes(out[..8].try_into().unwrap_or([0; 8]))

}



/// Dict della traccia per updateLibrary: campi ESATTI dalla cattura del

/// client ufficiale (updateLibrary_body_FULL.xml).

fn track_dictionary(track: &TrackUpload) -> Result<Value, CloudSyncError> {

    let file = std::fs::metadata(&track.path)

        .map_err(|e| CloudSyncError::Bag(format!("file non accessibile: {e}")))?;

    let bytes = file.len() as i64;

    let modified = file

        .modified()

        .unwrap_or_else(|_| std::time::SystemTime::now());

    let path = Path::new(&track.path);

    let filename = path

        .file_name()

        .and_then(|n| n.to_str())

        .unwrap_or("track.mp3")

        .to_string();

    let format = path

        .extension()

        .and_then(|e| e.to_str())

        .unwrap_or("mp3")

        .to_ascii_lowercase();

    let duration_ms = track.duration_ms.max(1) as i64;

    // Bitrate intero (il client: 128 per 1152313B/72s).

    let bit_rate = ((bytes * 8) / duration_ms).clamp(8, 1_000) as i64;

    // Gapless: costanti standard del client per mp3 + campioni stimati.

    // Override via env per testare i valori reali lettidal file (AM_GAPLESS_*).

    let sample_rate = 44_100.0;

    let env_i64 = |name: &str, default: i64| -> i64 {

        std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)

    };

    let gapless_duration = env_i64(

        "AM_GAPLESS_DURATION",

        ((duration_ms as f64) * sample_rate / 1000.0) as i64,

    );

    let gapless_delay = env_i64("AM_GAPLESS_DELAY", 528);

    let gapless_drain = env_i64("AM_GAPLESS_DRAIN", 924);

    let gapless_resynch = env_i64("AM_GAPLESS_RESYNCH", gapless_duration);



    let mut spec = plist::Dictionary::new();

    spec.insert("item-checked".into(), Value::Boolean(true));

    spec.insert("bit-rate".into(), Value::Integer(bit_rate.into()));

    spec.insert("cddb-fingerprint-not-avail".into(), Value::Boolean(true));

    spec.insert("added-date".into(), plist_date(std::time::SystemTime::now()));

    spec.insert(

        "gapless-duration".into(),

        Value::Integer(gapless_duration.into()),

    );

    spec.insert("filename".into(), Value::String(filename));

    let track_pid = std::env::var("AM_TRACK_PERSISTENT_ID")

        .ok()

        .filter(|v| !v.is_empty())

        .unwrap_or_else(|| track_persistent_id(&track.persistent_id));

    spec.insert("persistent-id".into(), Value::String(track_pid));

    spec.insert("duration".into(), Value::Integer(duration_ms.into()));

    spec.insert("use-work-name-as-display-name".into(), Value::Boolean(false));

    spec.insert("is-ams-video".into(), Value::Boolean(false));

    spec.insert("is-playlist-only".into(), Value::Boolean(false));

    spec.insert("gapless-encoding-delay".into(), Value::Integer(gapless_delay.into()));

    spec.insert("part-of-gapless-album".into(), Value::Boolean(false));

    // Il typo `gappless-encoding-drain` Ã¨ nel client reale: si replica.

    spec.insert("gappless-encoding-drain".into(), Value::Integer(gapless_drain.into()));

    spec.insert("sample-rate".into(), Value::Real(sample_rate));

    spec.insert("item-name".into(), Value::String(track.title.clone()));

    spec.insert("compilation".into(), Value::Boolean(false));

    spec.insert("lacks-cover-art".into(), Value::Boolean(true));

    spec.insert(

        "gapless-frame-resynch".into(),

        Value::Integer(gapless_resynch.into()),

    );

    if let Some(parent) = path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) {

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

    spec.insert("format".into(), Value::String(format.clone()));

    spec.insert(

        "gapless-heuristic".into(),

        Value::Integer(33_554_435i64.into()),

    );

    spec.insert("kind".into(), Value::String("song".into()));

    spec.insert("size".into(), Value::Integer(bytes.into()));

    spec.insert("audio-codec-sub-type".into(), Value::Integer(3.into()));

    let album_id_val = std::env::var("AM_ALBUM_ID")

        .ok()

        .and_then(|v| v.parse::<i64>().ok())

        .unwrap_or_else(|| album_id(&track.album) as i64);

    spec.insert("album-id".into(), Value::Integer(album_id_val.into()));

    spec.insert("show-composer-as-artist".into(), Value::Boolean(false));

    spec.insert("gapless-encoding-drain".into(), Value::Integer(gapless_drain.into()));

    spec.insert("album-rating-status".into(), Value::Integer(32.into()));

    spec.insert("modified-date".into(), plist_date(modified));

    spec.insert("bookmarkable".into(), Value::Boolean(false));

    spec.insert(

        "audio-codec".into(),

        Value::Integer(AUDIO_CODEC_MP3.into()),

    );

    spec.insert("valid-fields".into(), Value::Integer(255.into()));

    if !track.artist.is_empty() {

        // NB: il client reale NON manda artist-name nel dict (lo ricava dai tag).

        // Non lo inseriamo per replicare il comportamento esatto.

    }

    Ok(Value::Dictionary(spec))

}



/// Nome libreria (il client: "<nome utente minuscolo>â€™s Library" con U+2019).

fn library_name() -> String {

    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {

        if let Some(name) = std::path::PathBuf::from(home)

            .file_name()

            .and_then(|n| n.to_str())

        {

            return format!("{}â€™s Library", name.to_lowercase());

        }

    }

    "chrisâ€™s Library".into()

}



fn now_seconds() -> u64 {

    std::time::SystemTime::now()

        .duration_since(std::time::UNIX_EPOCH)

        .map(|d| d.as_secs())

        .unwrap_or(0)

}



fn local_tz_offset_seconds() -> i32 {

    chrono::Local::now().offset().local_minus_utc()

}



fn preview(value: &Value) -> String {

    let mut xml = Vec::new();

    if value.to_writer_xml(&mut xml).is_ok() {

        String::from_utf8_lossy(&xml).chars().take(1500).collect()

    } else {

        format!("{value:?}")

    }

}



/// Upload COMPLETO di un brano con il protocollo SGCourier reale.

pub async fn upload_track(

    data_dir: &Path,

    track: &TrackUpload,

    progress: &(dyn Fn(UploadStage) + Send + Sync),

) -> Result<crate::upload::UploadOutcome, CloudSyncError> {

    progress(UploadStage::Connecting);

    let context = open_context(data_dir).await?;

    dbg!("[ctx] cuid={} troveid={:?} dsid={}", context.cuid, context.troveid, context.dsid);

    let spf_url = should_pre_fingerprint(&context).await;

    // 3: apertura sessione cloud (num-tracks = 1).

    // AM_RESUME_UPLOAD_URL + AM_RESUME_UPDATE_ID: riprende una update gia'

    // aperta (per completarla e liberare il CUID senza aprire una nuova).

    let (upload_url, update_id) = match (

        std::env::var("AM_RESUME_UPLOAD_URL"),

        std::env::var("AM_RESUME_UPDATE_ID"),

    ) {

        (Ok(u), Ok(id)) => {

            dbg!("[resume] update aperta {id}");

            (u, id)

        }

        _ => {

            // Il client reale usa l'URL di updateLibrary restituito da
            // shouldPreFingerprint (con cuid/update-id della sessione
            // preparata per il fingerprint); in alternativa apre una nuova
            // update con requestCloudLibraryUpdate.
            if let Some(u) = spf_url {

                let id = query_param(&u, "update-id").unwrap_or_default();

                dbg!("[shouldPreFingerprint] uso url={u} update-id={id}");

                (u, id)

            } else {

                request_cloud_library_update(&context, 1).await?

            }

        }

    };

    dbg!("[update] url={upload_url} update-id={update_id}");

    tracing::info!(%upload_url, %update_id, "sessione cloud aperta");



    // 4: libreria con la traccia.

    send_library_update(&context, &upload_url, track).await?;

    progress(UploadStage::LibrarySent);



    // 5: attesa sessione SGCourier.

    let session = wait_for_session(&context, &update_id, progress).await?;



    // 6: cloud-id (miglior sforzo, per l'interfaccia).

    let additional = vstr(&session, "additional-fields-url");

    if let Some(url) = &additional {

        let ids = fetch_cloud_ids(&context, url).await;

        if let Some((_, cid)) = ids.first() {

            tracing::info!(cloud_id = cid, "cloud-id assegnato");

        }

    }



    // 7: ciclo di lavoro (hash, fingerprint, upload asset).

    let cloud_id = run_work_loop(&context, &session, track, progress).await?;



    // Cloud-id aggiornato dal getLibraryUpdateResponse finale.

    let mut final_cloud: Option<String> = cloud_id.map(|c| c.to_string());

    if let Some(url) = &additional {

        let ids = fetch_cloud_ids(&context, url).await;

        if let Some((pid, cid)) = ids.first() {

            if pid == track_persistent_id(&track.persistent_id).as_str() {

                final_cloud = Some(cid.to_string());

            }

        }

    }



    progress(UploadStage::Done {

        cloud_id: final_cloud.clone(),

    });

    Ok(crate::upload::UploadOutcome {

        cuid: context.cuid.clone(),

        troveid: context.troveid.clone(),

        status: 0,

        message: match &final_cloud {

            Some(id) => format!("upload completato (cloud-id {id})"),

            None => "upload completato".into(),

        },

        cloud_id: final_cloud,

    })

}

