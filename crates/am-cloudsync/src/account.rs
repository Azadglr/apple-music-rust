//! Abilitazione della libreria cloud per l'account ("AddComputer").
//!
//! Flusso dal RE di `CloudLibraryManager::SendCloudAddComputerRequest`
//! (`re-am/decompiled/fun_1407be480.c` + `fun_1407bfc18.c`):
//!
//! 1. URL dal bag, chiave `cloud-add-computer`
//!    (`https://buy.itunes.apple.com/commerce/music/cloudLibrary/enable`),
//!    con query param `guid=<machineGUID>`;
//! 2. body plist di 4 chiavi (`CreateStoreRequestDictionary`):
//!    `protocol-version`=1, `min-compatible-version`=1, `itunes-version`,
//!    `itunes-platform`;
//! 3. risposta: dizionario con `status` (int, 0 = ok) e il sottodizionario
//!    `cloud-info` con `cuid` (e `troveid` se già iscritto) assegnati dal
//!    server — gli ID che `requestLibraryUpdate` richiede nel body.

use crate::error::CloudSyncError;
use crate::genius;
use plist::Value;

/// Dizionario `cloud-info` estratto dalla risposta di enable.
#[derive(Debug, Clone)]
pub struct CloudAccountInfo {
    /// CUID assegnato dal server (chiave `cuid`).
    pub cuid: String,
    /// Trove ID dell'iscrizione match, quando già presente (chiave `troveid`).
    pub troveid: Option<String>,
}

impl CloudAccountInfo {
    /// Estrae i dati dal dizionario `cloud-info` della risposta.
    pub fn from_response(response: &Value) -> Option<Self> {
        let cloud_info = response
            .as_dictionary()?
            .get("cloud-info")?
            .as_dictionary()?;
        let cuid = cloud_info.get("cuid")?.as_string()?.to_string();
        let troveid = cloud_info
            .get("troveid")
            .and_then(Value::as_string)
            .map(str::to_string);
        Some(Self { cuid, troveid })
    }
}

/// Body comune delle richieste store (`CreateStoreRequestDictionary`).
pub fn store_request_body() -> Value {
    let mut dict = plist::Dictionary::new();
    dict.insert(
        "protocol-version".into(),
        Value::Integer(plist::Integer::from(1)),
    );
    dict.insert(
        "min-compatible-version".into(),
        Value::Integer(plist::Integer::from(1)),
    );
    dict.insert(
        "itunes-version".into(),
        Value::String(genius::PROTOCOL_VERSION.into()),
    );
    dict.insert(
        "itunes-platform".into(),
        Value::String(genius::CLIENT_PLATFORM.into()),
    );
    Value::Dictionary(dict)
}

/// Abilita la libreria cloud e restituisce la risposta completa.
pub async fn enable_cloud_library(
    http: &reqwest::Client,
    bag_url: &str,
    machine_guid: &str,
    headers: &[(String, String)],
) -> Result<Value, CloudSyncError> {
    let url = format!("{bag_url}?guid={machine_guid}");
    let body = store_request_body();
    genius::post_plist(http, &url, headers, &body).await
}

/// Esegue l'azione `Goto` di un dialog di conferma del server.
///
/// I dialog MZFinance (`kind` = `authorization`) portano in
/// `okButtonAction` un URL con `xToken` monouso: il client lo esegue alla
/// conferma dell'utente. Come ogni richiesta store MZFinance è un POST con
/// il dizionario di richiesta; la risposta finale è la plist di AddComputer.
pub async fn perform_dialog_goto(
    http: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
) -> Result<Value, CloudSyncError> {
    let body = store_request_body();
    genius::post_plist(http, url, headers, &body).await
}

/// Estrae l'URL `okButtonAction` di un dialog `authorization`, se presente.
pub fn dialog_goto_url(response: &Value) -> Option<String> {
    let dialog = response.as_dictionary()?.get("dialog")?.as_dictionary()?;
    if dialog.get("kind")?.as_string()? != "authorization" {
        return None;
    }
    let action = dialog.get("okButtonAction")?.as_dictionary()?;
    if action.get("kind")?.as_string()? != "Goto" {
        return None;
    }
    Some(action.get("url")?.as_string()?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_body_has_four_keys() {
        let body = store_request_body();
        let dict = body.as_dictionary().unwrap();
        assert_eq!(dict.len(), 4);
        assert_eq!(
            dict.get("protocol-version").unwrap().as_signed_integer(),
            Some(1)
        );
        assert_eq!(
            dict.get("itunes-version").unwrap().as_string(),
            Some(genius::PROTOCOL_VERSION)
        );
    }

    #[test]
    fn extracts_account_info_from_response() {
        let value = Value::from_reader(std::io::Cursor::new(
            br#"<plist version="1.0"><dict>
                <key>status</key><integer>0</integer>
                <key>cloud-info</key>
                <dict>
                    <key>cuid</key><string>CUID123</string>
                    <key>troveid</key><string>TROVE456</string>
                    <key>code</key><integer>0</integer>
                </dict>
            </dict></plist>"#,
        ))
        .unwrap();
        let info = CloudAccountInfo::from_response(&value).unwrap();
        assert_eq!(info.cuid, "CUID123");
        assert_eq!(info.troveid.as_deref(), Some("TROVE456"));
    }

    #[test]
    fn missing_cloud_info_is_none() {
        let value = Value::Boolean(false);
        assert!(CloudAccountInfo::from_response(&value).is_none());
    }
}
