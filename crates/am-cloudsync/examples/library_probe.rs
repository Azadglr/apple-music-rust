//! Probe live del flusso di sincronizzazione libreria.
//!
//! Esegue i primi passi del protocollo Genius Fiber contro i server Apple:
//! 1. scarica il bag versionato e stampa gli endpoint di libreria;
//! 2. genera gli header anisette dallo stato ADI;
//! 3. apre una sessione SAP Windows (`--sap`, opzionale);
//! 4. invia `requestLibraryUpdate` (capability=false, degrado nativo
//!    verificato nel RE) e stampa la risposta.
//!
//! Uso:
//! `cargo run -p am-cloudsync --example library_probe -- <device.json> <session.json> [timezone] [--sap]`
//!
//! `device.json` è lo stato del dispositivo (es. `data/store_device.json`
//! dell'app: lo stato ADI sta nel campo `state`), `session.json` è la sessione
//! dell'app (la StoreSession sta nel campo `store`).

use am_auth::adi::State;
use am_auth::store::StoreSession;
use am_cloudsync::{account, anisette, bag, genius, sap, session};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let with_sap = args.iter().any(|a| a == "--sap");
    let positional: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let (device_path, store_path) = match (positional.first(), positional.get(1)) {
        (Some(d), Some(s)) => ((*d).clone(), (*s).clone()),
        _ => anyhow::bail!("uso: library_probe <device.json> <session.json> [timezone] [--sap]"),
    };
    let timezone = positional
        .get(2)
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Europe/Rome".into());

    let http = am_cloudsync::http_client()?;

    // 1. Bag versionato.
    let library_bag = bag::LibraryBag::fetch(&http).await?;
    println!("== bag versionato ({}) ==", bag::VERSIONED_BAG_URL);
    for key in [
        "library-update-request",
        "library-update-check",
        "library-update-accepting-requests",
        "genius-opt-out",
        "library-auth-service-token-url",
    ] {
        println!("  {key}: {:?}", library_bag.url(key).unwrap_or("<assente>"));
    }

    // 2. Identità e header anisette.
    let device_text = std::fs::read_to_string(&device_path)?;
    let adi_state = State::from_json(&device_text)?;
    let store_text = std::fs::read_to_string(&store_path)?;
    let root: serde_json::Value = serde_json::from_str(&store_text)?;
    // session.json dell'app: la StoreSession sta sotto la chiave "store".
    let android: StoreSession = match root.get("store") {
        Some(store_value) => serde_json::from_value(store_value.clone())?,
        None => serde_json::from_value(root.clone())?,
    };
    // buy.itunes (famiglia AMD/MZFinance) accetta solo la sessione di canale
    // Windows: quando l'app l'ha salvata, e' quella che governa le richieste
    // store della probe.
    let store = match root_windows_session(&root) {
        Some(windows) => {
            println!("  sessione store: Windows (store_windows)");
            windows
        }
        None => {
            println!("  sessione store: canale Android (store)");
            android
        }
    };
    let identity = anisette::UcIdentity::new(store, adi_state, timezone.clone());
    // Stato ADI windows/auth separato (auth_device.json), come nel client.
    let device_dir = std::path::Path::new(&device_path)
        .parent()
        .map(std::path::Path::to_path_buf);
    let identity = match device_dir
        .clone()
        .map(|dir| dir.join("auth_device.json"))
        .map(std::fs::read_to_string)
    {
        Some(Ok(text)) => match State::from_json(&text) {
            Ok(windows_state) => identity.with_windows_adi(windows_state),
            Err(_) => identity,
        },
        _ => identity,
    };
    // Offset UTC locale per X-Apple-Tz (il client reale lo manda in secondi).
    let mut identity = identity;
    identity.tz_offset_seconds = chrono::Local::now().offset().local_minus_utc();

    // --refresh: rinnova la sessione store con il PET salvato (login store
    // Windows) e salva la sessione nuova in session.json. Serve un accesso
    // una volta sola per memorizzare PET e Apple ID.
    let do_refresh = args.iter().any(|a| a == "--refresh");
    if do_refresh {
        println!("\n== refresh sessione store (windows_store_login) ==");
        if !session::can_refresh(&identity.store) {
            anyhow::bail!(
                "la sessione non ha PET/Apple ID salvati: rifai l'accesso una volta con il comando di accesso dell'app"
            );
        }
        let windows_state = identity.windows_adi.clone().ok_or_else(|| {
            anyhow::anyhow!("auth_device.json mancante: serve lo stato ADI windows")
        })?;
        let store_device_path = device_dir
            .as_ref()
            .map(|dir| dir.join("store_device.json"))
            .ok_or_else(|| anyhow::anyhow!("cartella dati non trovata"))?;
        let store_device = State::from_json(&std::fs::read_to_string(&store_device_path)?)?;
        let current = Some(&identity.store);
        match session::refresh_store_session(current, None, &windows_state, &store_device).await {
            Ok(fresh) => {
                println!(
                    "  sessione rinnovata: {} (windows={})",
                    fresh.redacted(),
                    fresh.windows
                );
                // Salva la sessione nuova in session.json (campo
                // "store_windows": non tocca "store", usato da FairPlay).
                let session_path = std::path::Path::new(&store_path);
                let mut root: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(session_path)?)?;
                root["store_windows"] = serde_json::to_value(&fresh)?;
                std::fs::write(session_path, serde_json::to_string_pretty(&root)?)?;
                println!("  session.json aggiornato (store_windows)");
                identity = anisette::UcIdentity::new(fresh, windows_state, &timezone);
                identity.tz_offset_seconds = chrono::Local::now().offset().local_minus_utc();
            }
            Err(e) => anyhow::bail!("refresh non riuscito: {e}"),
        }
    }

    // Header anisette: famiglia AMD per i domini store (buy.itunes, dal bag
    // `amd-domains`), famiglia MD per UCGovernor. Entrambe derivate dagli
    // stessi stati ADI.
    let now = now_seconds();
    let headers = anisette::uc_headers_family(&identity, now, anisette::Family::Amd)?;
    let headers_uc = anisette::uc_headers_family(&identity, now, anisette::Family::Md)?;
    // Azione firma (PROBE_ACT, default "SP"); PROBE_SIG=none la disattiva.
    let sig_action = std::env::var("PROBE_ACT").unwrap_or_else(|_| "SP".into());
    let sig_enabled = std::env::var("PROBE_SIG").ok().as_deref() != Some("none");
    // PROBE_NOCOOKIE=1: senza cookie (prima richiesta store del client reale).
    let no_cookie = std::env::var("PROBE_NOCOOKIE").ok().as_deref() == Some("1");
    let strip_cookie = |headers: &Vec<(String, String)>| -> Vec<(String, String)> {
        headers
            .iter()
            .filter(|(name, _)| !name.eq_ignore_ascii_case("cookie"))
            .cloned()
            .collect()
    };
    let headers = if no_cookie {
        strip_cookie(&headers)
    } else {
        headers.clone()
    };
    let headers_uc = if no_cookie {
        strip_cookie(&headers_uc)
    } else {
        headers_uc.clone()
    };
    println!(
        "\n== header anisette == ({} header generati)",
        headers.len()
    );

    // 3. Sessione SAP (opzionale) — aperta una volta, riusata per firmare
    //    enable e le azioni Goto dei dialog.
    let mut sap_context: Option<sap::SapContext> = None;
    if with_sap {
        println!("\n== apertura sessione SAP (Windows) ==");
        match sap::SapContext::open(&http, &library_bag, &headers).await {
            Ok(context) => {
                println!("  sessione SAP aperta: firma disponibile");
                sap_context = Some(context);
            }
            Err(e) => println!("  sessione SAP NON riuscita ({e}); proseguo con capability=false"),
        }
    }

    // Diagnostica sessione store (PROBE_DIAG=1): accountSummary è un'azione
    // store di sola lettura; risponde con i dati account se la sessione è
    // autenticata, con il dialog "Sign-In Required" se non lo è.
    if std::env::var("PROBE_DIAG").ok().as_deref() == Some("1") {
        // Echo locale: mostra gli header HTTP effettivamente inviati.
        if let Ok(echo_url) = std::env::var("PROBE_ECHO_URL") {
            println!("\n== diagnostica: echo header su {echo_url} ==");
            match genius::post_plist(&http, &echo_url, &headers, &account::store_request_body())
                .await
            {
                Ok(_) => println!("  (risposta echo ricevuta)"),
                Err(e) => println!("  (echo: {e})"),
            }
        }
        let summary_url = "https://buy.itunes.apple.com/WebObjects/MZFinance.woa/wa/accountSummary";
        println!("\n== diagnostica: accountSummary ==");
        match genius::post_plist(&http, summary_url, &headers, &account::store_request_body()).await
        {
            Ok(resp) => {
                let mut xml = Vec::new();
                let preview = resp
                    .to_writer_xml(&mut xml)
                    .map(|_| String::from_utf8_lossy(&xml).to_string())
                    .unwrap_or_else(|_| format!("{resp:?}"));
                let preview: String = preview.chars().take(1500).collect();
                println!("{preview}");
            }
            Err(e) => println!("  ERRORE: {e}"),
        }
    }

    // 4. requestLibraryUpdate (capability=false: degrado nativo del client).
    let update_url = library_bag
        .library_update_request()
        .ok_or_else(|| anyhow::anyhow!("bag senza library-update-request"))?;
    let mut cuid = identity.guid().to_string();
    let mut troveid: Option<String> = None;

    // Abilitazione libreria cloud (AddComputer) -> cloud-info con CUID/TID.
    if let Some(enable_url) = library_bag.url("cloud-add-computer") {
        println!("\n== cloudLibrary/enable (AddComputer) -> {enable_url} ==");
        // Firmiamo con SAP quando la sessione è aperta (il client firma le
        // richieste store con kPerformOptionNativeFairPlaySAPSign).
        let mut signed_headers: Vec<(String, String)> = headers.clone();
        if with_sap && sig_enabled {
            // La firma SAP va calcolata sui byte esatti del body serializzato.
            let body_bytes = genius::to_xml(&account::store_request_body())?;
            if let Some(context) = &sap_context {
                match context.signature_headers_for(&body_bytes, &sig_action, true) {
                    Ok(extra) => {
                        signed_headers.extend(extra);
                        println!("  richiesta firmata SAP (azione {sig_action})");
                    }
                    Err(e) => println!("  firma SAP non riuscita ({e}); proseguo senza"),
                }
            }
        } else if with_sap {
            println!("  firma SAP disattivata (PROBE_SIG=none)");
        }
        match account::enable_cloud_library(&http, enable_url, &cuid, &signed_headers).await {
            Ok(response) => {
                match account::CloudAccountInfo::from_response(&response) {
                    Some(info) => {
                        println!(
                            "  cloud-info OK: cuid={} troveid={:?}",
                            info.cuid, info.troveid
                        );
                        cuid = info.cuid;
                        troveid = info.troveid;
                    }
                    None => {
                        // Il server chiede conferma (dialog authorization):
                        // eseguiamo l'azione Goto con xToken monouso, come
                        // farebbe il client alla pressione di "OK".
                        match account::dialog_goto_url(&response) {
                            Some(goto_url) => {
                                println!("  dialog autorizzazione; eseguo Goto -> {goto_url}");
                                // Firma SAP fresca per il body del POST Goto.
                                let mut goto_headers = headers.clone();
                                if with_sap && sig_enabled {
                                    if let Some(context) = &sap_context {
                                        let body_bytes =
                                            genius::to_xml(&account::store_request_body())?;
                                        match context.signature_headers_for(
                                            &body_bytes,
                                            &sig_action,
                                            true,
                                        ) {
                                            Ok(extra) => goto_headers.extend(extra),
                                            Err(e) => {
                                                println!("  firma Goto non riuscita ({e})")
                                            }
                                        }
                                    }
                                }
                                match account::perform_dialog_goto(&http, &goto_url, &goto_headers)
                                    .await
                                {
                                    Ok(final_response) => {
                                        let mut xml = Vec::new();
                                        let preview = match final_response.to_writer_xml(&mut xml) {
                                            Ok(()) => String::from_utf8_lossy(&xml).to_string(),
                                            Err(_) => format!("{final_response:?}"),
                                        };
                                        let preview: String = preview.chars().take(3000).collect();
                                        println!("  risposta finale:\n{preview}");
                                        match account::CloudAccountInfo::from_response(
                                            &final_response,
                                        ) {
                                            Some(info) => {
                                                println!(
                                                    "  cloud-info OK: cuid={} troveid={:?}",
                                                    info.cuid, info.troveid
                                                );
                                                cuid = info.cuid;
                                                troveid = info.troveid;
                                            }
                                            None => {
                                                println!(
                                                    "  cloud-info ASSENTE nella risposta finale"
                                                )
                                            }
                                        }
                                    }
                                    Err(e) => println!("  ERRORE Goto: {e}"),
                                }
                            }
                            None => {
                                let mut xml = Vec::new();
                                let preview = match response.to_writer_xml(&mut xml) {
                                    Ok(()) => String::from_utf8_lossy(&xml).to_string(),
                                    Err(_) => format!("{response:?}"),
                                };
                                let preview: String = preview.chars().take(2000).collect();
                                println!("  risposta:\n{preview}");
                                println!("  cloud-info ASSENTE nella risposta");
                            }
                        }
                    }
                }
            }
            Err(e) => println!("  ERRORE: {e}"),
        }
    } else {
        println!("\n== bag senza cloud-add-computer ==");
    }

    let num_tracks: u64 = std::env::var("PROBE_NUM_TRACKS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let override_session = std::env::var("PROBE_OVERRIDE").ok().as_deref() == Some("1");
    let library_identity = genius::LibraryIdentity {
        cuid,
        tid: troveid,
        machine_name: "am-cloudsync-probe".into(),
        library_name: "Libreria".into(),
        num_tracks,
    };
    let request_body = library_identity.request_library_update_body(override_session, false);
    let machine_param = match std::env::var("PROBE_MACHINE_PARAM").as_deref() {
        Ok("none") => String::new(),
        Ok("name") => format!("machine-id={}", library_identity.machine_name),
        _ => format!("machine-id={}", library_identity.cuid),
    };
    let url = if machine_param.is_empty() {
        update_url.to_string()
    } else {
        format!("{update_url}?{machine_param}")
    };

    // Genius sign-in (enrollment/account info, PROBE_SIGNIN=1).
    if std::env::var("PROBE_SIGNIN").ok().as_deref() == Some("1") {
        if let Some(signin) = library_bag.url("genius-sign-in") {
            println!("\n== userCollectionsSignIn -> {signin} ==");
            let empty = plist::Value::Dictionary(plist::Dictionary::new());
            match genius::post_plist(&http, signin, &headers_uc, &empty).await {
                Ok(response) => {
                    let mut xml = Vec::new();
                    let preview = match response.to_writer_xml(&mut xml) {
                        Ok(()) => String::from_utf8_lossy(&xml).to_string(),
                        Err(_) => format!("{response:?}"),
                    };
                    let preview: String = preview.chars().take(3000).collect();
                    println!("  risposta:\n{preview}");
                    if let Some(ci) = response.as_dictionary().and_then(|d| d.get("cloud-info")) {
                        println!("  cloud-info TROVATO: {ci:?}");
                    }
                }
                Err(e) => println!("  ERRORE: {e}"),
            }
        }
    }

    // Endpoint accepting-requests (opzionale, PROBE_ACCEPTING=1).
    if std::env::var("PROBE_ACCEPTING").ok().as_deref() == Some("1") {
        if let Some(accepting) = library_bag.library_update_accepting_requests() {
            let accepting_url = if machine_param.is_empty() {
                accepting.to_string()
            } else {
                format!("{accepting}?{machine_param}")
            };
            println!("\n== libraryUpdateAcceptingRequests -> {accepting_url} ==");
            match http
                .get(&accepting_url)
                .headers(header_map(&headers_uc))
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status();
                    let text = resp.text().await.unwrap_or_default();
                    let preview: String = text.chars().take(800).collect();
                    println!("  status HTTP {status}\n  corpo: {preview}");
                }
                Err(e) => println!("  ERRORE: {e}"),
            }
        }
    }
    println!("\n== requestLibraryUpdate -> {url} ==");
    match genius::post_plist(&http, &url, &headers_uc, &request_body).await {
        Ok(response) => {
            let mut xml = Vec::new();
            let preview = match response.to_writer_xml(&mut xml) {
                Ok(()) => String::from_utf8_lossy(&xml).to_string(),
                Err(_) => format!("{response:?}"),
            };
            let preview: String = preview.chars().take(2000).collect();
            println!("  risposta:\n{preview}");
            if let Some(status) = genius::response_status(&response) {
                println!("  status: {status}");
            }
        }
        Err(e) => println!("  ERRORE: {e}"),
    }
    Ok(())
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_800_000_000)
}

fn header_map(headers: &[(String, String)]) -> reqwest::header::HeaderMap {
    let mut map = reqwest::header::HeaderMap::new();
    for (name, value) in headers {
        if let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::try_from(name.as_str()),
            reqwest::header::HeaderValue::try_from(value.as_str()),
        ) {
            map.insert(n, v);
        }
    }
    map
}

/// Estrae `store_windows` dalla session.json dell'app, se presente.
fn root_windows_session(root: &serde_json::Value) -> Option<StoreSession> {
    root.get("store_windows")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}
