//! Rinnovo della sessione store (`windows_store_login` con il PET salvato).
//!
//! Il canale MZFinance di `buy.itunes.apple.com` accetta solo sessioni store
//! di canale Windows. La sign-in GrandSlam produce un **PET** (token
//! equivalente-password) che il fast endpoint di `auth.itunes.apple.com`
//! converte in un `passwordToken` fresco: qui quel flusso è automatizzato,
//! così il refresh non richiede mai la password dell'utente.

use crate::error::CloudSyncError;
use am_auth::adi::State;
use am_auth::store::StoreSession;

/// Rinnova la sessione store con il PET salvato.
///
/// `device` è lo stato ADI del canale windows/auth (`auth_device.json`),
/// `store_device` quello dello store (`store_device.json`); il GUID usato per
/// il login è quello del dispositivo windows, come nel client reale.
pub async fn refresh_store_session(
    http: &reqwest::Client,
    current: &StoreSession,
    device: &State,
    store_device: &State,
) -> Result<StoreSession, CloudSyncError> {
    let pet = current.pet.as_deref().ok_or_else(|| {
        CloudSyncError::Bag("sessione senza PET: rifai l'accesso (una volta) per salvarlo".into())
    })?;
    let apple_id = current.apple_id.as_deref().ok_or_else(|| {
        CloudSyncError::Bag(
            "sessione senza Apple ID: rifai l'accesso (una volta) per salvarlo".into(),
        )
    })?;
    let guid = device
        .guid
        .clone()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| current.guid.clone());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    // Il PET GrandSlam è monouso: dopo il primo fast non parla più. Il
    // passwordToken Windows, invece, è a sua volta un equivalente-password:
    // passato al fast endpoint riminta una sessione completa (nuovo token e
    // cookie MZFinance), così il ciclo di refresh si regge da solo.
    let refreshed = match am_auth::token::windows_store_login(
        http,
        &jar,
        apple_id,
        &guid,
        pet,
        &current.dsid,
        device,
        store_device,
        now,
    )
    .await
    {
        Ok(session) => session,
        Err(pet_error) => {
            let token = current.password_token.as_str();
            if token.is_empty() || token == pet {
                return Err(pet_error.into());
            }
            am_auth::token::windows_store_login(
                http,
                &jar,
                apple_id,
                &guid,
                token,
                &current.dsid,
                device,
                store_device,
                now,
            )
            .await?
        }
    };
    Ok(refreshed)
}

/// true se la sessione può essere rinnovata (PET e Apple ID presenti).
pub fn can_refresh(session: &StoreSession) -> bool {
    session.pet.is_some() && session.apple_id.is_some()
}

/// Rinnova la sessione store Windows salvata in `session.json` della cartella
/// dati dell'app e la scrive nel campo `store_windows`.
///
/// Non tocca `store` (canale Android, usato da FairPlay/createMusicToken):
/// `store_windows` serve solo alle richieste MZFinance di buy.itunes.
/// Restituisce `None` quando non c'è nulla da rinnovare (sessione assente o
/// senza PET).
pub async fn refresh_saved_session(
    data_dir: &std::path::Path,
) -> Result<Option<StoreSession>, CloudSyncError> {
    let session_store = am_applemusic::SessionStore::new(data_dir.join("session.json"));
    let Some(loaded) = session_store.load() else {
        return Ok(None);
    };
    let Some(current) = loaded.store.clone() else {
        return Ok(None);
    };
    if !can_refresh(&current) {
        return Ok(None);
    }
    // Stati ADI: windows/auth (auth_device.json) e store (store_device.json).
    let read_state = |name: &str| -> Result<State, CloudSyncError> {
        let text = std::fs::read_to_string(data_dir.join(name))
            .map_err(|e| CloudSyncError::Bag(format!("{name} non leggibile: {e}")))?;
        State::from_json(&text).map_err(|e| CloudSyncError::Bag(format!("{name} non valido: {e}")))
    };
    let device = read_state("auth_device.json")?;
    let store_device = read_state("store_device.json")?;
    let http = crate::http_client()?;
    let windows = refresh_store_session(&http, &current, &device, &store_device).await?;
    // Ricarica il file prima di salvare, per non sovrascrivere campi scritti
    // nel frattempo (es. token aggiornati dalla UI).
    let Some(mut latest) = session_store.load() else {
        return Ok(None);
    };
    latest.store_windows = Some(windows.clone());
    session_store
        .save(&latest)
        .map_err(|e| CloudSyncError::Bag(format!("session.json non scrivibile: {e}")))?;
    Ok(Some(windows))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
