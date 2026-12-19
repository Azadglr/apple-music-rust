//! Sincronizzazione della libreria con i server Apple Music (upload di brani
//! custom e aggiornamenti della libreria cloud).
//!
//! Implementa il flusso **Genius Fiber / UCGovernor** osservato nel client
//! Windows ufficiale (AMPLibraryAgent), ricavato dal reverse engineering in
//! `re-am/findings-upload.md`:
//!
//! 1. bag versionato (`bag.xml?ix=6`) → URL dei servizi;
//! 2. sessione SAP/Mescal (capacità di firma opzionale, con degrado nativo);
//! 3. `requestLibraryUpdate` → lo scheduler apre una sessione sul cloud;
//! 4. ciclo di download/upload del payload della libreria con retry.
//!
//! La firma della richiesta è il file di progetto `am-cloudsync`, mentre le
//! credenziali e la crittografia (anisette ADI, SAP) arrivano da `am-auth`.

pub mod account;
pub mod anisette;
pub mod bag;
pub mod error;
pub mod genius;
pub mod sap;
pub mod sgcourier;
pub mod session;
pub mod upload;
pub use session::refresh_saved_session;

pub use error::CloudSyncError;

/// Client HTTP per i servizi Apple: cookie jar (la sessione SAP ne dipende) e
/// catene TLS incomplete di `gsa.apple.com` accettate, come in `am-auth`.
pub fn http_client() -> Result<reqwest::Client, CloudSyncError> {
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    reqwest::Client::builder()
        .cookie_provider(jar)
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| CloudSyncError::Transport(format!("client HTTP: {e}")))
}
