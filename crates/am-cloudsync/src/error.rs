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

    /// Il server non ha riconosciuto la sessione store.
    #[error("sessione store non accettata: {0}")]
    Rejected(String),

    /// Apple non accetta più le credenziali salvate: solo l'utente può
    /// rimediare, con email e password.
    #[error("serve un nuovo accesso all'account Apple ({0})")]
    SignIn(String),

    /// Errore propagato dal crate di autenticazione (anisette, SAP, store).
    #[error(transparent)]
    Auth(#[from] am_auth::AuthError),
}

impl CloudSyncError {
    /// true se riprovare non serve finché l'utente non rifà l'accesso.
    pub fn needs_sign_in(&self) -> bool {
        matches!(self, CloudSyncError::SignIn(_))
    }

    /// true se i server di Apple sono sovraccarichi: tra poco risponderanno.
    pub fn is_busy(&self) -> bool {
        let status = match self {
            Self::Unexpected { status, .. } => *status,
            Self::Auth(am_auth::AuthError::Unexpected(status, _)) => *status,
            _ => return false,
        };
        status == 429 || (500..600).contains(&status)
    }

    /// Costruttore rapido per errori di trasporto.
    pub fn transport<E: std::fmt::Display>(err: &E) -> Self {
        CloudSyncError::Transport(err.to_string())
    }
}
