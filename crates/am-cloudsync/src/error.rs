//! Errori del flusso di sincronizzazione cloud.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CloudSyncError {
    /// Il bag versionato non contiene le chiavi attese o non è parsabile.
    #[error("bag non valido: {0}")]
    Bag(String),

    /// Il corpo della richiesta/risposta non è un plist valido.
    #[error("plist non valido: {0}")]
    Plist(String),

    /// Risposta HTTP inattesa dal servizio.
    #[error("risposta inattesa {status}: {body}")]
    Unexpected { status: u16, body: String },

    /// Errore di trasporto (connessione, redirect, timeout...).
    #[error("trasporto: {0}")]
    Transport(String),

    /// Errore propagato dal crate di autenticazione (anisette, SAP, store).
    #[error(transparent)]
    Auth(#[from] am_auth::AuthError),
}

impl CloudSyncError {
    /// Costruttore rapido per errori di trasporto.
    pub fn transport<E: std::fmt::Display>(err: &E) -> Self {
        CloudSyncError::Transport(err.to_string())
    }
}
