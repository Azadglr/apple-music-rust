//! Header "anisette" (ADI/Mescal) e credenziali store per le richieste
//! UCGovernor.
//!
//! Inventario header ricavato dal RE del client desktop
//! (`re-am/findings-upload.md` §1.5, materiale richieste in
//! `re-am/findings-sap.md`): `X-Token`, `X-Dsid`, `X-Guid`/`X-Apple-Cuid`,
//! storefront, fuso orario, lingua e coppia anisette MD/MD-M (più i sinonimi
//! `X-Apple-I-*` accettati da alcuni endpoint).

use crate::error::CloudSyncError;
use am_auth::adi::{self, State};
use am_auth::store::StoreSession;

/// Applicazione dichiarata dal client desktop durante l'upload.
pub const CLIENT_APPLICATION: &str = "com.apple.AMPLibraryAgent";

/// Famiglia di header anisette da usare per una richiesta.
///
/// Il bag (`amd-domains`) elenca i domini store (buy.itunes.apple.com,
/// play, radio, auth, ...) su cui il client usa la famiglia `X-Apple-AMD*`;
/// gli altri (genius/UCGovernor) usano `X-Apple-MD*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Famiglia store: `X-Apple-AMD*` (domini in `amd-domains`).
    Amd,
    /// Famiglia legacy: `X-Apple-MD*` (UCGovernor e servizi non-store).
    Md,
    /// Entrambe (sovra-inclusivo; utile per il confronto live).
    Both,
}

/// Domini store che usano la famiglia `X-Apple-AMD*` (dal bag live,
/// chiave `amd-domains`).
pub const AMD_DOMAINS: &[&str] = &[
    "buy.itunes.apple.com",
    "play.itunes.apple.com",
    "radio-activity.itunes.apple.com",
    "radio.itunes.apple.com",
    "sp.itunes.apple.com",
    "search.itunes.apple.com",
    "auth.itunes.apple.com",
    "mzstorekit.itunes.apple.com",
    "amp-account.itunes.apple.com",
];

/// true se `host` (o un suo suffisso) è nella lista `amd-domains`.
pub fn is_amd_domain(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    AMD_DOMAINS
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

/// Famiglia predefinita per un host.
pub fn family_for_host(host: &str) -> Family {
    if is_amd_domain(host) {
        Family::Amd
    } else {
        Family::Md
    }
}

/// User-Agent predefinito (stile client desktop Windows; da raffinare col
/// confronto live con il traffico reale).
pub const DEFAULT_USER_AGENT: &str = "AMPLibraryAgent/1.7.3.57 Windows/10.0 (19045)";

/// Lingua predefinita delle richieste.
pub const DEFAULT_LOCALE: &str = "en-US";

/// Identità completa necessaria al protocollo UCGovernor: credenziali store
/// più gli stati ADI per la generazione degli header anisette.
///
/// Il client reale usa due stati ADI distinti (vedi `am-auth/src/fps.rs`,
/// flusso FairPlay funzionante): quello **store** (`store_device.json`) per la
/// famiglia `X-Apple-AMD*` e quello **windows/auth** (`auth_device.json`) per
/// la famiglia `X-Apple-I-MD*`.
#[derive(Debug, Clone)]
pub struct UcIdentity {
    pub store: StoreSession,
    /// Stato ADI del dispositivo store (famiglia `X-Apple-AMD*`).
    pub adi: State,
    /// Stato ADI del dispositivo windows/auth (famiglia `X-Apple-I-MD*`).
    pub windows_adi: Option<State>,
    /// Fuso orario IANA dell'utente (es. `Europe/Rome`).
    pub timezone: String,
    /// Offset UTC locale in secondi (es. `3600`); `X-Apple-Tz`.
    pub tz_offset_seconds: i32,
    /// Lingua (default `en-US`).
    pub locale: String,
    /// User-Agent (default `DEFAULT_USER_AGENT`).
    pub user_agent: String,
}

impl UcIdentity {
    pub fn new(store: StoreSession, adi: State, timezone: impl Into<String>) -> Self {
        Self {
            store,
            adi,
            windows_adi: None,
            timezone: timezone.into(),
            tz_offset_seconds: 0,
            locale: DEFAULT_LOCALE.into(),
            user_agent: DEFAULT_USER_AGENT.into(),
        }
    }

    /// Aggiunge lo stato ADI windows/auth (`auth_device.json`).
    pub fn with_windows_adi(mut self, state: State) -> Self {
        self.windows_adi = Some(state);
        self
    }

    /// GUID macchina usato sia come `X-Guid` sia come `X-Apple-Cuid`.
    pub fn guid(&self) -> &str {
        &self.store.guid
    }
}

/// Formatta `seconds` (epoch UTC) come `2026-02-06T12:34:56Z`, formato
/// richiesto dagli header anisette `X-Apple-Client-Time`.
pub fn client_time(seconds: u64) -> String {
    let days = seconds / 86_400;
    let secs_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    )
}

/// Conversione giorni dall'epoca → data civile (algoritmo di Hinnant).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Header di credenziali e contesto (senza anisette): dipendono solo dallo
/// store e dalla localizzazione, quindi verificabili offline.
///
/// Famiglia e formato ricalcati sul flusso FairPlay funzionante
/// (`am-auth/src/fps.rs`): `X-Apple-Tz` in secondi, `Cache-Control`, cookie
/// di sessione.
pub fn store_headers(identity: &UcIdentity) -> Vec<(String, String)> {
    let store = &identity.store;
    let locale_underscore = identity.locale.replace('-', "_");
    let mut headers: Vec<(String, String)> = vec![
        ("User-Agent".into(), identity.user_agent.clone()),
        ("X-Token".into(), store.password_token.clone()),
        ("X-Dsid".into(), store.dsid.clone()),
        ("X-Guid".into(), store.guid.clone()),
        ("X-Apple-Cuid".into(), store.guid.clone()),
        ("X-Apple-Store-Front".into(), store.storefront.clone()),
        ("X-Apple-Tz".into(), identity.tz_offset_seconds.to_string()),
        ("X-Apple-I-Time-Zone".into(), identity.timezone.clone()),
        ("X-Apple-Locale".into(), locale_underscore),
        ("X-Apple-I-Locale".into(), identity.locale.clone()),
        ("Accept-Language".into(), identity.locale.clone()),
        (
            "X-Apple-Client-Application".into(),
            CLIENT_APPLICATION.into(),
        ),
        ("Cache-Control".into(), "no-cache".into()),
    ];
    if let Some(cookie) = &store.cookie {
        if !cookie.is_empty() {
            headers.push(("Cookie".into(), cookie.clone()));
        }
    }
    headers
}

/// Header da allegare a ogni richiesta UCGovernor/store, nell'ordine di invio.
pub fn uc_headers(
    identity: &UcIdentity,
    adi_seconds: u64,
) -> Result<Vec<(String, String)>, CloudSyncError> {
    uc_headers_family(identity, adi_seconds, Family::Both)
}

/// Variante con famiglia esplicita (`Family::Amd` per i domini store,
/// `Family::Md` per UCGovernor; `Family::Both` sovra-inclusivo).
pub fn uc_headers_family(
    identity: &UcIdentity,
    adi_seconds: u64,
    family: Family,
) -> Result<Vec<(String, String)>, CloudSyncError> {
    let store_otp = adi::otp_header(&identity.adi, adi_seconds)?;
    let store_machine = adi::machine_header(&identity.adi);
    let mut headers = store_headers(identity);
    match family {
        Family::Amd => {
            headers.extend([
                ("X-Apple-AMD".to_string(), store_otp),
                ("X-Apple-AMD-M".to_string(), store_machine),
            ]);
        }
        Family::Md => {
            headers.extend([
                ("X-Apple-MD".to_string(), store_otp),
                ("X-Apple-MD-M".to_string(), store_machine),
            ]);
        }
        Family::Both => {
            headers.extend([
                ("X-Apple-AMD".to_string(), store_otp.clone()),
                ("X-Apple-AMD-M".to_string(), store_machine.clone()),
                ("X-Apple-MD".to_string(), store_otp),
                ("X-Apple-MD-M".to_string(), store_machine),
            ]);
        }
    }
    let windows = identity.windows_adi.as_ref().unwrap_or(&identity.adi);
    let mut extra = vec![
        (
            "X-Apple-I-MD".to_string(),
            adi::otp_header(windows, adi_seconds)?,
        ),
        ("X-Apple-I-MD-M".to_string(), adi::machine_header(windows)),
        (
            "X-Apple-I-MD-RINFO".to_string(),
            windows
                .routing_info
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "84215040".to_string()),
        ),
        (
            "X-Apple-I-Client-Time".to_string(),
            client_time(adi_seconds),
        ),
    ];
    if let Some(local_user_hash) = windows
        .local_user_hash
        .clone()
        .filter(|value| !value.is_empty())
    {
        extra.push(("X-Apple-I-MD-LU".to_string(), local_user_hash));
    }
    headers.extend(extra);
    Ok(headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_identity() -> UcIdentity {
        let store = StoreSession::new("ABC123", "1234567890", "token-x", "143450-2,31")
            .with_cookie("mz_at=abc");
        let adi = State {
            profile_data: Vec::new(),
            secondary: Vec::new(),
            encrypted_seed: Vec::new(),
            routing_info: None,
            local_user_hash: None,
            device_id: None,
            guid: None,
            user_agent: None,
        };
        UcIdentity::new(store, adi, "Europe/Rome")
    }

    #[test]
    fn formats_client_time() {
        // 1_800_000_000 = 2027-01-15T08:00:00Z
        assert_eq!(client_time(1_800_000_000), "2027-01-15T08:00:00Z");
        assert_eq!(client_time(0), "1970-01-01T00:00:00Z");
        // Anno bisestile: 1_709_164_800 = 2024-02-29T00:00:00Z
        assert_eq!(client_time(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn store_headers_carry_credentials() {
        let identity = sample_identity();
        let headers = store_headers(&identity);
        let get = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("X-Token"), Some("token-x"));
        assert_eq!(get("X-Dsid"), Some("1234567890"));
        assert_eq!(get("X-Guid"), Some("ABC123"));
        assert_eq!(get("X-Apple-Cuid"), Some("ABC123"));
        assert_eq!(get("X-Apple-Store-Front"), Some("143450-2,31"));
        // X-Apple-Tz in secondi (formato del client reale), non IANA.
        assert_eq!(get("X-Apple-Tz"), Some("0"));
        assert_eq!(get("X-Apple-I-Time-Zone"), Some("Europe/Rome"));
        assert_eq!(get("X-Apple-I-Locale"), Some(DEFAULT_LOCALE));
        assert_eq!(get("X-Apple-Client-Application"), Some(CLIENT_APPLICATION));
        assert_eq!(get("Cookie"), Some("mz_at=abc"));
    }

    #[test]
    fn uc_headers_propagate_adi_errors() {
        // Stato ADI vuoto: otp_header deve fallire e l'errore arrivare qui.
        let err = uc_headers(&sample_identity(), 1_800_000_000);
        assert!(matches!(err, Err(CloudSyncError::Auth(_))));
    }
}
