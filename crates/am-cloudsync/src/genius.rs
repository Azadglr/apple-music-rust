//! Genius Fiber: apertura della sessione di aggiornamento libreria
//! (`requestLibraryUpdate`) presso UCGovernor.
//!
//! Percorso legacy/diagnostico; il flusso attivo è in `sgcourier.rs`.
//! Riferimento consolidato: `docs/DEVELOPMENT.md`.
//! - endpoint `https://genius-3.itunes.apple.com/WebObjects/UCGovernor.woa/wa/requestLibraryUpdate`
//!   (dal bag: `library-update-request`);
//! - body plist con versione protocollo `1.7.3.57` e piattaforma `Windows`
//!   (costanti hard-coded nel client, FUN_140905e08);
//! - flag `signature-generation-capable` = capacità SAP (con degrado nativo a
//!   false);
//! - la risposta è un plist dizionario con lo stato della sessione cloud.

use crate::error::CloudSyncError;
use plist::Value;
use std::io::Cursor;

/// Versione del client dichiarata in `itunes-version` (stringa, hard-coded
/// nel binario: build `MusicDesktopWin_Final-1.7.3.57`).
pub const PROTOCOL_VERSION: &str = "1.7.3.57";

/// Piattaforma dichiarata in `itunes-platform` (stringa, hard-coded).
pub const CLIENT_PLATFORM: &str = "Windows";

/// Valore intero di `itunes-match-protocol-version` nel client desktop.
pub const MATCH_PROTOCOL_VERSION: i64 = 16;

/// Valore intero di `min-itunes-match-compatible-version` nel client desktop.
pub const MATCH_MIN_COMPATIBLE_VERSION: i64 = 4;

/// Identità della libreria locale vista dal cloud.
#[derive(Debug, Clone)]
pub struct LibraryIdentity {
    /// Library persistent ID (CUID, stringa; `StartUploadConversation: CUID:%s`).
    pub cuid: String,
    /// iTunes Match library ID ("troveid"), presente dopo la prima sessione.
    pub tid: Option<String>,
    /// Nome macchina dichiarato.
    pub machine_name: String,
    /// Nome libreria dichiarato.
    pub library_name: String,
    /// Numero di brani della libreria locale.
    pub num_tracks: u64,
}

impl LibraryIdentity {
    /// Costruisce il dizionario plist del body `requestLibraryUpdate`.
    ///
    /// Mappa ESATTA ricavata dal decompile di FUN_140905e08 con le chiavi
    /// CFString risolte dagli initializer (`cuid`, `itunes-version`,
    /// `itunes-platform`, `protocol-version`, `min-compatible-version`,
    /// `incremental`, `auto-update`, `cloud-manual-update`; blocco match:
    /// `itunes-match-protocol-version`=16, `min-itunes-match-compatible-version`=4,
    /// `troveid`, `cloud-incremental-update`, `sims-are-optional`,
    /// `process-playlists`, `machine-name`, `library-name`,
    /// `signature-generation-capable`).
    pub fn request_library_update_body(
        &self,
        override_existing_session: bool,
        signature_capable: bool,
    ) -> Value {
        let mut dict = plist::Dictionary::new();
        // Blocco sempre presente (conversazione UCGovernor).
        dict.insert(
            "protocol-version".into(),
            Value::Integer(plist::Integer::from(1)),
        );
        dict.insert(
            "min-compatible-version".into(),
            Value::Integer(plist::Integer::from(1)),
        );
        dict.insert("cuid".into(), Value::String(self.cuid.clone()));
        dict.insert("auto-update".into(), Value::Boolean(true));
        dict.insert("cloud-manual-update".into(), Value::Boolean(false));
        dict.insert("incremental".into(), Value::Boolean(false));
        dict.insert(
            "itunes-version".into(),
            Value::String(PROTOCOL_VERSION.into()),
        );
        dict.insert(
            "itunes-platform".into(),
            Value::String(CLIENT_PLATFORM.into()),
        );
        dict.insert(
            "num-tracks".into(),
            Value::Integer(plist::Integer::from(self.num_tracks)),
        );
        // Il client la aggiunge solo nei retry dopo il rifiuto della sessione.
        if override_existing_session {
            dict.insert("override-existing-session".into(), Value::Boolean(true));
        }
        // Blocco match (sessione iscritta; troveid solo se noto).
        dict.insert(
            "itunes-match-protocol-version".into(),
            Value::Integer(plist::Integer::from(MATCH_PROTOCOL_VERSION)),
        );
        dict.insert(
            "min-itunes-match-compatible-version".into(),
            Value::Integer(plist::Integer::from(MATCH_MIN_COMPATIBLE_VERSION)),
        );
        if let Some(tid) = &self.tid {
            dict.insert("troveid".into(), Value::String(tid.clone()));
        }
        dict.insert("cloud-incremental-update".into(), Value::Boolean(false));
        dict.insert("sims-are-optional".into(), Value::Boolean(true));
        dict.insert("process-playlists".into(), Value::Boolean(true));
        dict.insert(
            "machine-name".into(),
            Value::String(self.machine_name.clone()),
        );
        dict.insert(
            "library-name".into(),
            Value::String(self.library_name.clone()),
        );
        dict.insert(
            "signature-generation-capable".into(),
            Value::Boolean(signature_capable),
        );
        Value::Dictionary(dict)
    }

    /// Query string del client: il CUID viaggia come parametro `machine-id`
    /// (funzione con `mutableParams != nullptr` → `machine-id` nel binario).
    pub fn request_query(&self) -> String {
        format!("machine-id={}", self.cuid)
    }
}

/// Serializza un valore plist in XML (formato delle richieste UCGovernor).
pub fn to_xml(value: &Value) -> Result<Vec<u8>, CloudSyncError> {
    let mut body = Vec::new();
    value
        .to_writer_xml(&mut body)
        .map_err(|e| CloudSyncError::Plist(format!("serializzazione body: {e}")))?;
    Ok(body)
}

/// POST plist → risposta plist, con gestione degli errori HTTP comuni.
pub async fn post_plist(
    http: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    body: &Value,
) -> Result<Value, CloudSyncError> {
    post_plist_ct(http, url, headers, body, None).await
}

/// Come `post_plist` ma con Content-Type esplicito: gli endpoint UCGovernor
/// (genius-3) vogliono `text/xml`, gli endpoint store MZFinance nessuno.
pub async fn post_plist_ct(
    http: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    body: &Value,
    content_type: Option<&str>,
) -> Result<Value, CloudSyncError> {
    let mut serialized = to_xml(body)?;
    let mut request = http.post(url).body(std::mem::take(&mut serialized));
    if let Some(ct) = content_type {
        request = request.header("Content-Type", ct);
    }
    for (name, value) in headers {
        request = request.header(name, value);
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
    if !status.is_success() {
        return Err(CloudSyncError::Unexpected {
            status: status.as_u16(),
            body: String::from_utf8_lossy(&bytes).chars().take(400).collect(),
        });
    }
    Value::from_reader(Cursor::new(&bytes[..]))
        .map_err(|e| CloudSyncError::Plist(format!("risposta non parsabile: {e}")))
}

/// Estrae dal dizionario di risposta la chiave `status` (se presente).
pub fn response_status(value: &Value) -> Option<i64> {
    value.as_dictionary()?.get("status")?.as_signed_integer()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_identity() -> LibraryIdentity {
        LibraryIdentity {
            cuid: "0123456789ABCDEF".into(),
            tid: Some("FEDCBA9876543210".into()),
            machine_name: "CHRIS-DESKTOP".into(),
            library_name: "Libreria".into(),
            num_tracks: 4242,
        }
    }

    #[test]
    fn body_carries_protocol_constants_and_flags() {
        let body = sample_identity().request_library_update_body(false, false);
        let dict = body.as_dictionary().unwrap();
        let get_int = |k: &str| dict.get(k).unwrap().as_signed_integer();
        let get_bool = |k: &str| dict.get(k).unwrap().as_boolean();
        let get_str = |k: &str| dict.get(k).unwrap().as_string();
        assert_eq!(get_str("cuid"), Some("0123456789ABCDEF"));
        assert_eq!(get_str("itunes-version"), Some(PROTOCOL_VERSION));
        assert_eq!(get_str("itunes-platform"), Some("Windows"));
        assert_eq!(get_int("protocol-version"), Some(1));
        assert_eq!(get_int("min-compatible-version"), Some(1));
        assert_eq!(get_int("itunes-match-protocol-version"), Some(16));
        assert_eq!(get_int("min-itunes-match-compatible-version"), Some(4));
        assert_eq!(get_str("troveid"), Some("FEDCBA9876543210"));
        assert_eq!(get_str("machine-name"), Some("CHRIS-DESKTOP"));
        assert_eq!(get_str("library-name"), Some("Libreria"));
        assert_eq!(get_bool("signature-generation-capable"), Some(false));
        assert_eq!(get_bool("process-playlists"), Some(true));
        assert_eq!(get_bool("auto-update"), Some(true));
        assert_eq!(get_bool("incremental"), Some(false));
    }

    #[test]
    fn body_without_tid_omits_troveid() {
        let identity = LibraryIdentity {
            tid: None,
            ..sample_identity()
        };
        let body = identity.request_library_update_body(false, false);
        assert!(body.as_dictionary().unwrap().get("troveid").is_none());
    }

    #[test]
    fn query_carries_machine_id() {
        assert_eq!(
            sample_identity().request_query(),
            "machine-id=0123456789ABCDEF"
        );
    }

    #[test]
    fn body_serializes_to_xml() {
        let body = sample_identity().request_library_update_body(true, true);
        let xml = String::from_utf8(to_xml(&body).unwrap()).unwrap();
        assert!(xml.contains("itunes-match-protocol-version"));
        assert!(xml.contains(PROTOCOL_VERSION));
    }

    #[test]
    fn response_status_reads_integer() {
        let fixture = "<plist version=\"1.0\"><dict><key>status</key>\
<integer>0</integer></dict></plist>";
        let value = Value::from_reader(Cursor::new(fixture.as_bytes())).unwrap();
        assert_eq!(response_status(&value), Some(0));
        assert_eq!(response_status(&Value::Boolean(true)), None);
    }
}
