//! Bag versionato di iTunes: mappa chiave → URL dei servizi Apple.
//!
//! Il client desktop consulta `https://init.itunes.apple.com/bag.xml?ix=6`
//! (versione `ix=6`, vedi `re-am/findings-sap.md` §bag): la struttura è
//! `root["urlBag"][<chiave>] → URL`. Le chiavi rilevanti per l'upload della
//! libreria (bag interno decodificato, `re-am/bag-inner.xml`):
//!
//! - `library-update-request`
//! - `library-update-check`
//! - `library-update-accepting-requests`
//! - `genius-opt-out`
//! - `library-auth-service-token-url`

use crate::error::CloudSyncError;
use plist::Value;
use std::io::Cursor;

/// URL del bag versionato usato dal client desktop Windows.
pub const VERSIONED_BAG_URL: &str = "https://init.itunes.apple.com/bag.xml?ix=6";

/// Bag dei servizi di libreria scaricato e parsato.
#[derive(Debug, Clone)]
pub struct LibraryBag {
    root: Value,
}

impl LibraryBag {
    /// Scarica il bag versionato con il client fornito.
    pub async fn fetch(http: &reqwest::Client) -> Result<Self, CloudSyncError> {
        let response = http
            .get(VERSIONED_BAG_URL)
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
                body: String::from_utf8_lossy(&bytes).chars().take(200).collect(),
            });
        }
        Self::from_plist_bytes(&bytes)
    }

    /// Parsa un bag da byte plist (XML o binario).
    pub fn from_plist_bytes(bytes: &[u8]) -> Result<Self, CloudSyncError> {
        let root = Value::from_reader(Cursor::new(bytes))
            .map_err(|e| CloudSyncError::Bag(format!("plist del bag non parsabile: {e}")))?;
        if root.as_dictionary().is_none() {
            return Err(CloudSyncError::Bag(
                "il bag non è un dizionario alla radice".into(),
            ));
        }
        Ok(Self { root })
    }

    /// Risolve una chiave URL nel bag. Il bag live `ix=6` espone le chiavi
    /// alla radice; i bag più vecchi le annidano sotto `urlBag`: si tenta
    /// prima la radice, poi l'annidamento.
    pub fn url(&self, key: &str) -> Option<&str> {
        let root = self.root.as_dictionary()?;
        if let Some(value) = root.get(key).and_then(Value::as_string) {
            return Some(value);
        }
        root.get("urlBag")?.as_dictionary()?.get(key)?.as_string()
    }

    /// Endpoint `requestLibraryUpdate` (apertura sessione di upload).
    pub fn library_update_request(&self) -> Option<&str> {
        self.url("library-update-request")
    }

    /// Endpoint `checkUpdateProcessingStatus` (stato elaborazione cloud).
    pub fn library_update_check(&self) -> Option<&str> {
        self.url("library-update-check")
    }

    /// Endpoint `libraryUpdateAcceptingRequests`.
    pub fn library_update_accepting_requests(&self) -> Option<&str> {
        self.url("library-update-accepting-requests")
    }

    /// Endpoint di opt-out Genius (rimozione sessione cloud).
    pub fn genius_opt_out(&self) -> Option<&str> {
        self.url("genius-opt-out")
    }

    /// URL del servizio token di autenticazione libreria
    /// (`https://radio.itunes.apple.com/libraryauth/token`).
    pub fn library_auth_token(&self) -> Option<&str> {
        self.url("library-auth-service-token-url")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>urlBag</key>
    <dict>
        <key>library-update-request</key>
        <string>https://genius-3.itunes.apple.com/WebObjects/UCGovernor.woa/wa/requestLibraryUpdate</string>
        <key>library-update-check</key>
        <string>https://genius-3.itunes.apple.com/WebObjects/UCGovernor.woa/wa/checkUpdateProcessingStatus</string>
        <key>library-auth-service-token-url</key>
        <string>https://radio.itunes.apple.com/libraryauth/token</string>
    </dict>
</dict>
</plist>"#;

    #[test]
    fn parses_urls_from_fixture() {
        let bag = LibraryBag::from_plist_bytes(FIXTURE.as_bytes()).unwrap();
        assert_eq!(
            bag.library_update_request().unwrap(),
            "https://genius-3.itunes.apple.com/WebObjects/UCGovernor.woa/wa/requestLibraryUpdate"
        );
        assert!(bag
            .library_update_check()
            .unwrap()
            .contains("checkUpdateProcessingStatus"));
        assert!(bag.library_auth_token().unwrap().contains("libraryauth"));
        // Chiave assente → None, senza panic.
        assert!(bag.genius_opt_out().is_none());
    }

    #[test]
    fn rejects_non_dictionary_root() {
        let err = LibraryBag::from_plist_bytes(b"<plist><string>no</string></plist>");
        assert!(err.is_err());
    }
}
