//! Sessione SAP/Mescal per la firma delle richieste UCGovernor.
//!
//! Nel client desktop la firma è attiva solo dopo il setup Mescal
//! (decider in FUN_14051b028, `re-am/findings-sap.md` §capabilità); senza
//! setup il flusso prosegue con degrado nativo (richiesta non firmata).
//! Qui il setup è possibile grazie a `am-auth::sap::open_platform` con
//! `Platform::Windows`.
//!
//! I nomi degli header di firma (`X-Apple-MD-Data`, `X-Apple-MD-Action`)
//! derivano dalle osservazioni Mescal in `re-am/findings-sap.md` e vanno
//! confermati col confronto live; il flag `signature-generation-capable` nel
//! body di `requestLibraryUpdate` li attiva lato server.

use crate::bag::LibraryBag;
use crate::error::CloudSyncError;
use am_auth::sap;

/// Certificato statico di setup SAP (fallback se il bag non lo dichiara).
pub const DEFAULT_SETUP_CERT_URL: &str = "https://s.mzstatic.com/content/sign-sap-setup-cert.plist";

/// Endpoint legacy di firma del setup (fallback dal bag).
pub const DEFAULT_SETUP_URL: &str = "https://fpinit.itunes.apple.com/v1/signSapSetup/legacy";

/// Versione SAP usata dal client desktop.
pub const SAP_VERSION: u32 = 200;

/// Sessione SAP aperta, pronta a firmare i corpi delle richieste.
pub struct SapContext {
    session: sap::Session,
}

impl SapContext {
    /// Apre la sessione risolvendo cert/setup dal bag, con fallback noti.
    pub async fn open(
        http: &reqwest::Client,
        bag: &LibraryBag,
        headers: &[(String, String)],
    ) -> Result<Self, CloudSyncError> {
        let certificate_url = bag
            .url("sign-sap-setup-cert")
            .unwrap_or(DEFAULT_SETUP_CERT_URL);
        let setup_url = bag.url("sign-sap-setup").unwrap_or(DEFAULT_SETUP_URL);
        let session = sap::open_platform(
            http,
            certificate_url,
            setup_url,
            sap::Platform::Windows,
            headers,
        )
        .await?;
        Ok(Self { session })
    }

    /// Costruttore diretto per sessioni già aperte (es. riuso am-auth).
    pub fn from_session(session: sap::Session) -> Self {
        Self { session }
    }

    /// Firma il corpo di una richiesta e restituisce gli header da allegare.
    ///
    /// Il client Windows firma le richieste store con la coppia
    /// `X-Apple-AMD-Action`/`X-Apple-AMD-Data` (SAP sul payload esatto
    /// inviato) sui domini `amd-domains`, e `X-Apple-MD-Action`/`X-Apple-MD-Data`
    /// altrove. Il valore dell'azione (`SP`, `message`, ...) è quello
    /// osservato nel client (`X-Apple-AMD-Action_message` nella string table).
    pub fn signature_headers(&self, body: &[u8]) -> Result<Vec<(String, String)>, CloudSyncError> {
        self.signature_headers_for(body, "SP", true)
    }

    /// Variante esplicita: nome famiglia (`X-Apple-AMD-*` se `amd`) e azione.
    pub fn signature_headers_for(
        &self,
        body: &[u8],
        action: &str,
        amd: bool,
    ) -> Result<Vec<(String, String)>, CloudSyncError> {
        use base64::Engine as _;
        let signature = self.session.sign(body).map_err(CloudSyncError::from)?;
        let prefix = if amd { "X-Apple-AMD" } else { "X-Apple-MD" };
        Ok(vec![
            (format!("{prefix}-Action"), action.to_string()),
            (
                format!("{prefix}-Data"),
                base64::engine::general_purpose::STANDARD.encode(signature),
            ),
        ])
    }

    /// Firma DAAP/SGCourier come `X-Apple-ActionSignature`.
    ///
    /// Il client Windows aggiunge una coda di 9 byte all'envelope SAP; senza
    /// questa coda il server non riconosce la firma delle richieste DAAP.
    pub fn action_signature(&self, body: &[u8]) -> Result<String, CloudSyncError> {
        use base64::Engine as _;

        const ACTION_TAIL: [u8; 9] = [0x01, 0x04, 0x04, 0x02, 0x01, 0x00, 0x0d, 0xab, 0x5e];
        let mut envelope = self.session.sign(body).map_err(CloudSyncError::from)?;
        envelope.extend_from_slice(&ACTION_TAIL);
        Ok(base64::engine::general_purpose::STANDARD.encode(envelope))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_re_findings() {
        assert!(DEFAULT_SETUP_URL.ends_with("/signSapSetup/legacy"));
        assert_eq!(SAP_VERSION, 200);
        assert!(DEFAULT_SETUP_CERT_URL.ends_with("sign-sap-setup-cert.plist"));
    }
}
