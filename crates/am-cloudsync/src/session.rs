//! Rinnovo della sessione store Windows (`windows_store_login`).
//!
//! Il canale MZFinance di `buy.itunes.apple.com`, e quindi DAAP, accetta solo
//! sessioni store di canale Windows **con i loro cookie**. Il fast endpoint di
//! `auth.itunes.apple.com` ne conia una da una credenziale monouso: il PET della
//! sign-in GrandSlam oppure il `passwordToken` dell'ultima sessione Windows.
//! Ogni credenziale si consuma, perciò si rinnova solo quando serve, uno alla
//! volta, e una credenziale rifiutata non viene più ripresentata.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use crate::error::CloudSyncError;
use am_auth::adi::State;
use am_auth::store::StoreSession;
use am_auth::AuthError;

/// Com'è andato l'ultimo rinnovo. Il lucchetto fa anche in modo che due rinnovi
/// non consumino la stessa credenziale.
static LAST: tokio::sync::Mutex<Last> = tokio::sync::Mutex::const_new(Last {
    refused: None,
    busy: None,
});

struct Last {
    /// Impronta delle ultime credenziali rifiutate.
    refused: Option<u64>,
    /// Quando Apple ha risposto di essere sovraccarica.
    busy: Option<std::time::Instant>,
}

/// Per quanto non si insiste con un server sovraccarico: più parti dell'app
/// chiedono la stessa sessione insieme, e ogni richiesta peggiora le cose.
const REST: std::time::Duration = std::time::Duration::from_secs(2);

/// true se la sessione porta i cookie che il canale MZFinance richiede.
pub fn is_usable(session: &StoreSession) -> bool {
    session
        .cookie
        .as_deref()
        .is_some_and(|cookie| !cookie.is_empty())
}

/// Le credenziali da provare, dalla più promettente, senza ripetizioni.
fn credentials(windows: Option<&StoreSession>, store: Option<&StoreSession>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let candidates = [
        // Il token Windows è a sua volta un equivalente-password e riminta una
        // sessione completa: così il ciclo si regge da solo.
        windows.map(|session| session.password_token.as_str()),
        windows.and_then(|session| session.pet.as_deref()),
        store.and_then(|session| session.pet.as_deref()),
    ];
    for candidate in candidates.into_iter().flatten() {
        if !candidate.is_empty() && !found.iter().any(|known| known == candidate) {
            found.push(candidate.to_string());
        }
    }
    found
}

fn fingerprint(credentials: &[String]) -> u64 {
    let mut hasher = DefaultHasher::new();
    credentials.hash(&mut hasher);
    hasher.finish()
}

/// Conia una sessione store Windows da una delle credenziali salvate.
///
/// `device` è lo stato ADI del canale windows/auth (`auth_device.json`),
/// `store_device` quello dello store (`store_device.json`); il GUID usato per
/// il login è quello del dispositivo windows, come nel client reale.
pub async fn refresh_store_session(
    windows: Option<&StoreSession>,
    store: Option<&StoreSession>,
    device: &State,
    store_device: &State,
) -> Result<StoreSession, CloudSyncError> {
    let current = windows
        .or(store)
        .ok_or_else(|| CloudSyncError::SignIn("nessun accesso salvato".into()))?;
    let apple_id = windows
        .and_then(|session| session.apple_id.as_deref())
        .or_else(|| store.and_then(|session| session.apple_id.as_deref()))
        .ok_or_else(|| CloudSyncError::SignIn("Apple ID non salvato".into()))?;
    let pet = windows
        .and_then(|session| session.pet.clone())
        .or_else(|| store.and_then(|session| session.pet.clone()));
    let guid = device
        .guid
        .clone()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| current.guid.clone());
    let mut refusal = "nessuna credenziale salvata".to_string();
    for (index, credential) in credentials(windows, store).iter().enumerate() {
        // Il jar deve essere quello del client: è lì che finiscono i cookie
        // della risposta, senza i quali la sessione non serve.
        let (http, jar) = crate::http_client_with_jar()?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let minted = am_auth::token::windows_store_login(
            &http,
            &jar,
            apple_id,
            &guid,
            credential,
            &current.dsid,
            device,
            store_device,
            now,
        )
        .await;
        match minted {
            Ok(mut session) => {
                tracing::info!(
                    cookie = is_usable(&session),
                    "sessione store Windows rinnovata"
                );
                // Il login memorizza come PET la credenziale appena consumata.
                session.pet = pet;
                return Ok(session);
            }
            Err(AuthError::Unexpected(200, reason))
                if reason.starts_with("store fast senza passwordToken") =>
            {
                tracing::info!(attempt = index + 1, %reason, "credenziale store rifiutata");
                refusal = reason;
            }
            // Rete o server in difficoltà: la credenziale può essere ancora buona.
            Err(error) => return Err(error.into()),
        }
    }
    Err(CloudSyncError::SignIn(refusal))
}

/// true se la sessione può essere rinnovata (PET e Apple ID presenti).
pub fn can_refresh(session: &StoreSession) -> bool {
    session.pet.is_some() && session.apple_id.is_some()
}

/// La sessione store Windows salvata in `session.json`, rinnovata solo quando
/// le mancano i cookie. `None` quando non c'è alcun accesso.
pub async fn refresh_saved_session(
    data_dir: &Path,
) -> Result<Option<StoreSession>, CloudSyncError> {
    renew(data_dir, None).await
}

/// Rinnova la sessione che il server ha appena rifiutato. Se nel frattempo è
/// già stata sostituita, restituisce quella nuova.
pub async fn replace_rejected_session(
    data_dir: &Path,
    rejected: &StoreSession,
) -> Result<Option<StoreSession>, CloudSyncError> {
    renew(data_dir, Some(rejected)).await
}

async fn renew(
    data_dir: &Path,
    rejected: Option<&StoreSession>,
) -> Result<Option<StoreSession>, CloudSyncError> {
    let mut last = LAST.lock().await;
    let session_store = am_applemusic::SessionStore::new(data_dir.join("session.json"));
    let Some(loaded) = session_store.load() else {
        return Ok(None);
    };
    let (windows, store) = (loaded.store_windows.as_ref(), loaded.store.as_ref());
    if windows.is_none() && store.is_none() {
        return Ok(None);
    }
    if let Some(saved) = windows.filter(|saved| is_usable(saved)) {
        if rejected.is_none_or(|old| old.password_token != saved.password_token) {
            return Ok(Some(saved.clone()));
        }
    }
    let tried = fingerprint(&credentials(windows, store));
    if last.busy.is_some_and(|at| at.elapsed() < REST) {
        return Err(CloudSyncError::Unexpected {
            status: 503,
            body: "i server di Apple sono sovraccarichi".into(),
        });
    }
    if last.refused == Some(tried) {
        return Err(CloudSyncError::SignIn(
            "Apple ha già rifiutato le credenziali salvate".into(),
        ));
    }
    // Stati ADI: windows/auth (auth_device.json) e store (store_device.json).
    let read_state = |name: &str| -> Result<State, CloudSyncError> {
        let text = std::fs::read_to_string(data_dir.join(name))
            .map_err(|e| CloudSyncError::Bag(format!("{name} non leggibile: {e}")))?;
        State::from_json(&text).map_err(|e| CloudSyncError::Bag(format!("{name} non valido: {e}")))
    };
    let device = read_state("auth_device.json")?;
    let store_device = read_state("store_device.json")?;
    let fresh = match refresh_store_session(windows, store, &device, &store_device).await {
        Ok(fresh) => fresh,
        Err(error) => {
            if error.needs_sign_in() {
                last.refused = Some(tried);
            } else if error.is_busy() {
                last.busy = Some(std::time::Instant::now());
            }
            return Err(error);
        }
    };
    // Ricarica il file prima di salvare, per non sovrascrivere campi scritti
    // nel frattempo (es. token aggiornati dalla UI). Si salva anche senza
    // cookie: la credenziale vecchia è consumata, quella nuova no.
    let Some(mut latest) = session_store.load() else {
        return Ok(None);
    };
    latest.store_windows = Some(fresh.clone());
    session_store
        .save(&latest)
        .map_err(|e| CloudSyncError::Bag(format!("session.json non scrivibile: {e}")))?;
    if !is_usable(&fresh) {
        return Err(CloudSyncError::Bag(
            "Apple ha accettato l'accesso ma non ha mandato i cookie".into(),
        ));
    }
    Ok(Some(fresh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overloaded_server_is_told_from_a_refusal() {
        let answer = |status| CloudSyncError::from(AuthError::Unexpected(status, String::new()));
        assert!(answer(503).is_busy() && answer(429).is_busy());
        assert!(!answer(200).is_busy() && !answer(403).is_busy());
        assert!(!CloudSyncError::SignIn(String::new()).is_busy());
    }

    #[test]
    fn can_refresh_requires_pet_and_email() {
        let bare = StoreSession::new("g", "1", "t", "143450-2,31");
        assert!(!can_refresh(&bare));
        let with_both = bare
            .clone()
            .with_pet("pet-token")
            .with_apple_id("user@example.com");
        assert!(can_refresh(&with_both));
    }

    #[test]
    fn the_windows_token_comes_first_and_nothing_is_tried_twice() {
        let store = StoreSession::new("g", "1", "android", "143450-2,31").with_pet("pet");
        let windows = StoreSession::new("g", "1", "windows", "143450-2,31").with_pet("pet");
        assert_eq!(
            credentials(Some(&windows), Some(&store)),
            ["windows", "pet"]
        );
        assert_eq!(credentials(None, Some(&store)), ["pet"]);
        assert!(credentials(None, None).is_empty());
    }

    #[tokio::test]
    async fn a_session_with_cookies_is_kept_as_it_is() {
        let dir = std::env::temp_dir().join(format!("am-session-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let windows = StoreSession::new("g", "1", "windows", "143450-2,31")
            .with_cookie("mz_at_ssl-1=abc")
            .with_pet("pet");
        let mut saved = am_applemusic::Session::new("user", "dev");
        saved.store_windows = Some(windows.clone());
        let file = am_applemusic::SessionStore::new(dir.join("session.json"));
        file.save(&saved).unwrap();
        // Senza stati del dispositivo un rinnovo fallirebbe: non viene tentato.
        let kept = refresh_saved_session(&dir).await.unwrap();
        assert_eq!(kept, Some(windows.clone()));
        // Rifiutata un'altra sessione, quella salvata è già il ricambio.
        let old = StoreSession::new("g", "1", "old", "143450-2,31");
        let kept = replace_rejected_session(&dir, &old).await.unwrap();
        assert_eq!(kept, Some(windows.clone()));
        assert!(replace_rejected_session(&dir, &windows).await.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
