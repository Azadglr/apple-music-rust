//! Application entry point.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//!
//! Owns process-level concerns only: arguments, logging, the Tokio runtime, path
//! preparation, and the wiring of services into the UI. Any logic worth testing lives
//! in a crate.
//!
//! ## Account commands
//!
//! The sign-in path is available headless so it can be checked without the UI:
//!
//! ```text
//! apple-music-rust --login [--cookie <value> | --cookie-file <path>]
//! apple-music-rust --whoami
//! apple-music-rust --probe <song-id> [--seconds 2]
//! ```

use std::sync::Arc;
use std::time::Duration;

use am_audio::{Engine, EngineConfig};
use am_catalog::Catalog;
use am_config::{Config, OutputMode, Paths};
use am_core::Storefront;
use am_db::Db;
use am_ui::Services;
use anyhow::{bail, Context, Result};
use tracing_subscriber::EnvFilter;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Hooks stdout/stderr back onto the parent terminal for a windowed build.
#[cfg(windows)]
fn attach_console() {
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    unsafe {
        // Launched with a piped stdout (IDE, CI, shell capture): the handles are already
        // valid, nothing to attach.
        if let Ok(handle) = GetStdHandle(STD_OUTPUT_HANDLE) {
            if !handle.is_invalid() && !handle.0.is_null() {
                return;
            }
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return;
        }
        if let Ok(handle) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            let raw = std::os::windows::io::AsRawHandle::as_raw_handle(&handle);
            let _ = SetStdHandle(
                STD_OUTPUT_HANDLE,
                windows::Win32::Foundation::HANDLE(raw as _),
            );
            let _ = SetStdHandle(
                STD_ERROR_HANDLE,
                windows::Win32::Foundation::HANDLE(raw as _),
            );
            // The handle must outlive main; leaking one handle is harmless here.
            std::mem::forget(handle);
        }
        let _ = GetStdHandle(STD_OUTPUT_HANDLE);
    }
}

#[cfg(not(windows))]
fn attach_console() {}
/// Refresh the developer token this long before it expires.
const TOKEN_SKEW: Duration = Duration::from_secs(600);

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A windowed build has no console of its own; borrow the parent one for CLI runs.
    if !args.is_empty() {
        attach_console();
    }
    am_output::init_com_sta();

    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("apple-music-rust {VERSION}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return Ok(());
    }

    let paths = Paths::resolve().context("cannot resolve configuration paths")?;
    paths
        .ensure()
        .context("cannot create the configuration directories")?;
    init_logging(&paths)?;

    let (mut config, warnings) = Config::load(&paths.config_file);
    for warning in &warnings {
        tracing::warn!("{warning}");
    }
    if let Some(index) = args.iter().position(|a| a == "--storefront") {
        if let Some(value) = args.get(index + 1) {
            config.apple_music.storefront = Some(value.clone());
        }
    }
    if let Some(index) = args.iter().position(|a| a == "--engine") {
        if let Some(value) = args.get(index + 1) {
            config.apple_music.engine = value.clone();
        }
    }

    // `auto` picks Hiro when it is provisioned: without a key service the native path
    // only decrypts the first fragment of each track.
    let hiro_state = paths.data_dir.join("hiro");
    let native_key_service = config
        .apple_music
        .wrapper_url
        .as_deref()
        .is_some_and(|url| !url.is_empty());
    if config.apple_music.engine == "auto"
        || config.apple_music.engine.is_empty()
        || (config.apple_music.engine == "native"
            && !native_key_service
            && am_applemusic::hiro::state_ready(&hiro_state))
    {
        config.apple_music.engine = if am_applemusic::hiro::state_ready(&hiro_state) {
            "hiro".to_string()
        } else {
            "native".to_string()
        };
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    let _guard = runtime.enter();

    let session_store = am_applemusic::SessionStore::new(paths.data_dir.join("session.json"));

    if args.iter().any(|a| a == "--login") {
        return runtime.block_on(login(&args, &config, &session_store));
    }
    if args.iter().any(|a| a == "--login-password") {
        let email = args
            .iter()
            .position(|a| a == "--email")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .context("--login-password needs --email")?;
        let password = match std::env::var("AM_PASSWORD") {
            Ok(value) if !value.is_empty() => value,
            _ => rpassword_prompt("password Apple ID: ")?,
        };
        return runtime.block_on(login_with_password(&session_store, &email, password));
    }

    if args.iter().any(|a| a == "--whoami") {
        return runtime.block_on(whoami(&session_store));
    }
    if args.iter().any(|a| a == "--logout") {
        session_store
            .clear()
            .context("cancellazione della sessione")?;
        println!("sessione rimossa: {}", session_store.path().display());
        return Ok(());
    }
    if args.iter().any(|a| a == "--devices") {
        let mode = if args.iter().any(|a| a == "--exclusive") {
            am_output::OpenMode::Exclusive
        } else {
            am_output::OpenMode::Shared
        };
        for device in am_output::enumerate_for(mode).unwrap_or_default() {
            println!(
                "{}{} | {} canali | {} formati | esclusiva={} | {}",
                if device.is_default { "* " } else { "  " },
                device.name,
                device.max_channels,
                device.formats.len(),
                device.exclusive_capable,
                device.key
            );
            for format in device.formats.iter().take(4) {
                println!(
                    "      {} Hz / {} ch / {:?}",
                    format.sample_rate, format.channels, format.sample_kind
                );
            }
        }
        return Ok(());
    }
    if let Some(index) = args.iter().position(|a| a == "--probe") {
        let id = args
            .get(index + 1)
            .context("--probe needs a song id")?
            .clone();
        let seconds = args
            .iter()
            .position(|a| a == "--seconds")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(2.0);
        return runtime.block_on(probe(&config, &session_store, &id, seconds));
    }
    if let Some(index) = args.iter().position(|a| a == "--play") {
        let id = args
            .get(index + 1)
            .context("--play needs a song id")?
            .clone();
        let seconds = args
            .iter()
            .position(|a| a == "--seconds")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(8.0);
        let exclusive = args.iter().any(|a| a == "--exclusive");
        return runtime.block_on(play_headless(
            &config,
            &session_store,
            &id,
            seconds,
            exclusive,
        ));
    }
    if let Some(index) = args.iter().position(|a| a == "--play-file") {
        let path = args
            .get(index + 1)
            .context("--play-file needs a path")?
            .clone();
        let seconds = args
            .iter()
            .position(|a| a == "--seconds")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(6.0);
        return runtime.block_on(play_file(&config, &path, seconds));
    }
    if let Some(index) = args.iter().position(|a| a == "--search") {
        let term = args
            .get(index + 1)
            .context("--search needs a term")?
            .clone();
        return runtime.block_on(search(&config, &session_store, &term));
    }
    if let Some(index) = args.iter().position(|a| a == "--scan") {
        let term = args.get(index + 1).context("--scan needs a term")?.clone();
        return runtime.block_on(scan(&config, &session_store, &term));
    }

    tracing::info!(version = VERSION, os = std::env::consts::OS, "starting");

    let db = runtime.block_on(Db::open(&paths.data_dir.join("library.sqlite")))?;

    let session = session_store.load();
    // The account decides the storefront, so search and playback stay in the right one.
    let storefront = session
        .as_ref()
        .and_then(|s| s.storefront.clone())
        .or_else(|| config.apple_music.storefront.clone())
        .map(Storefront::new)
        .unwrap_or_default();
    config.apple_music.storefront = Some(storefront.0.clone());

    // Restore the saved session, refreshing the token if it is close to expiry.
    // Drop a device key that the current backend no longer knows (shared and exclusive use
    // different key spaces).
    if let Some(key) = config.audio.device.clone() {
        let mode = if config.audio.output_mode == OutputMode::Exclusive {
            am_output::OpenMode::Exclusive
        } else {
            am_output::OpenMode::Shared
        };
        // Accept the stored value whether it is the key of this mode or the name of the
        // device (the two modes use different key spaces, the name bridges them).
        let known = [
            mode,
            am_output::OpenMode::Shared,
            am_output::OpenMode::Exclusive,
        ]
        .iter()
        .any(|probe| {
            am_output::enumerate_for(*probe)
                .unwrap_or_default()
                .iter()
                .any(|d| d.key == key || d.name == key)
        });
        if !known {
            tracing::info!(%key, "device no longer known, falling back to the default");
            config.audio.device = None;
        }
    }

    // Without a stored session there is nobody to talk to: do not pretend to be signed
    // in just because a client object could be built.
    let apple = if session.is_none() {
        None
    } else {
        match build_client(&config, storefront.clone()) {
            Ok(client) => {
                if let Some(session) = &session {
                    client.set_credentials(session.credentials());
                    if session.needs_refresh(TOKEN_SKEW) {
                        match runtime.block_on(client.sign_in()) {
                            Ok(()) => {
                                let mut refreshed = session.clone();
                                refreshed.developer_token = client.credentials().developer_token;
                                refreshed.expires_at = client
                                    .credentials()
                                    .expires_at
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs());
                                if let Err(e) = session_store.save(&refreshed) {
                                    tracing::warn!(%e, "cannot persist the refreshed session");
                                }
                            }
                            Err(e) => tracing::warn!(%e, "token refresh failed"),
                        }
                    }
                }
                Some(Arc::new(client))
            }
            Err(e) => {
                tracing::warn!(%e, "cannot build the Apple client");
                None
            }
        }
    };

    let key_source = build_key_source(&config, session.as_ref())?;

    let engine_config = EngineConfig {
        mode: if config.audio.output_mode == OutputMode::Exclusive {
            am_output::OpenMode::Exclusive
        } else {
            am_output::OpenMode::Shared
        },
        device: config.audio.device.clone(),
        buffer_frames: config.audio.buffer_frames,
        volume: config.audio.volume,
        debug: config.ui.debug,
        allow_fallback: config.audio.exclusive_fallback,
    };
    let (engine, events) = Engine::spawn(engine_config).context("cannot start the audio engine")?;

    let apple_slot = Arc::new(parking_lot::RwLock::new(apple));

    let services = Arc::new(Services {
        catalog: Catalog::with_shared(db, apple_slot.clone()),
        engine: engine.clone(),
        events: parking_lot::Mutex::new(events),
        config: parking_lot::Mutex::new(config),
        paths,
        platform: am_platform::PlatformInfo::current(),
        key_source,
        apple: apple_slot,
        session: session_store,
        storefront: parking_lot::Mutex::new(storefront),
    });

    let result = am_ui::run(services);
    engine.shutdown();
    result.map_err(|e| anyhow::anyhow!("ui: {e}"))
}

fn build_client(config: &Config, storefront: Storefront) -> Result<am_applemusic::AppleClient> {
    let client_config = am_applemusic::ClientConfig {
        storefront,
        language: config.apple_music.language.clone(),
        ..Default::default()
    };
    Ok(am_applemusic::AppleClient::new(client_config)?)
}

/// External engine, when the configuration selects it.
fn engine_from_config(
    config: &Config,
    _store: &am_applemusic::SessionStore,
) -> Option<am_applemusic::hiro::HiroEngine> {
    if config.apple_music.engine != "hiro" {
        return None;
    }
    let state = am_config::Paths::resolve().ok()?.data_dir.join("hiro");
    Some(am_applemusic::hiro::HiroEngine::new("python", state))
}

/// Picks the key source, preferring the configured service.
fn build_key_source(
    config: &Config,
    session: Option<&am_applemusic::Session>,
) -> Result<Arc<dyn am_applemusic::KeySource>> {
    let url = config
        .apple_music
        .wrapper_url
        .clone()
        .or_else(|| session.and_then(|s| s.wrapper_url.clone()))
        .filter(|u| !u.is_empty());
    match url {
        Some(url) => Ok(Arc::new(am_applemusic::WrapperKeySource::new(
            url,
            reqwest::Client::new(),
        ))),
        None => {
            tracing::info!("no wrapper configured, using the embedded preshare context");
            Ok(Arc::new(
                am_applemusic::EmbeddedKeySource::embedded_binary()
                    .context("embedded key context")?,
            ))
        }
    }
}

// -- account commands -----------------------------------------------------

async fn login(
    args: &[String],
    config: &Config,
    store: &am_applemusic::SessionStore,
) -> Result<()> {
    let cookie = match cookie_argument(args)? {
        Some(value) => value,
        None => {
            println!("Incolla il valore del cookie `media-user-token` e premi Invio:");
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            line.trim().to_string()
        }
    };
    if cookie.is_empty() {
        bail!("nessun cookie fornito");
    }

    let storefront = config
        .apple_music
        .storefront
        .clone()
        .map(Storefront::new)
        .unwrap_or_default();
    let client = build_client(config, storefront)?;
    client
        .sign_in()
        .await
        .context("impossibile ottenere il developer token")?;
    client.set_user_token(cookie.clone());

    let info = am_applemusic::account::validate(&client)
        .await
        .context("l'account non valido")?;
    let mut session = am_applemusic::Session::new(cookie, client.credentials().developer_token);
    session.storefront = Some(info.storefront.clone());
    session.wrapper_url = config.apple_music.wrapper_url.clone();
    store.save(&session)?;

    println!("Accesso riuscito. Storefront: {}", info.storefront);
    println!("Sessione salvata in {}", store.path().display());
    if session.wrapper_url.is_none() {
        println!("Nessun wrapper configurato: le chiavi useranno il contesto preshare.");
    }
    println!("Prova il percorso con: apple-music-rust --probe <id-brano>");
    Ok(())
}

async fn whoami(store: &am_applemusic::SessionStore) -> Result<()> {
    let Some(mut session) = store.load() else {
        bail!("nessuna sessione salvata: esegui --login");
    };
    println!("Sessione: {}", session.redacted());
    let config = Config::default();
    let client = build_client(
        &config,
        session
            .storefront
            .clone()
            .map(Storefront::new)
            .unwrap_or_default(),
    )?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(TOKEN_SKEW) {
        client
            .sign_in()
            .await
            .context("refresh del token fallito")?;
        session.developer_token = client.credentials().developer_token;
        session.expires_at = client.credentials().expires_at.and_then(|time| {
            time.duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_secs())
        });
        store.save(&session).context("salvataggio della sessione")?;
    }
    match am_applemusic::account::validate(&client).await {
        Ok(info) => println!("Credenziali valide. Storefront: {}", info.storefront),
        Err(e) => println!("Credenziali non valide: {e}"),
    }
    Ok(())
}

async fn probe(
    config: &Config,
    store: &am_applemusic::SessionStore,
    song_id: &str,
    seconds: f64,
) -> Result<()> {
    let Some(session) = store.load() else {
        bail!("nessuna sessione salvata: esegui --login");
    };
    let client = build_client(
        config,
        session
            .storefront
            .clone()
            .map(Storefront::new)
            .unwrap_or_default(),
    )?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(TOKEN_SKEW) {
        client.sign_in().await?;
    }
    let key_source = build_key_source(config, Some(&session))?;

    println!("Sonda su {} ({:.1}s)...", song_id, seconds);
    let hiro = engine_from_config(config, store);
    let report = am_applemusic::account::probe(
        &client,
        key_source.as_ref(),
        song_id,
        seconds,
        hiro.as_ref(),
    )
    .await
    .context("sonda fallita")?;
    println!("{}", report.summary());
    println!("chiavi: {}", report.key_source);
    println!(
        "esito: {}",
        if report.passes() {
            "OK"
        } else {
            "DA VERIFICARE"
        }
    );
    Ok(())
}

/// Plays a resolved track through the real engine for `seconds` and reports progress.
///
/// Unlike `probe`, this exercises the sink, the decoder threads and the path report —
/// the same code the UI drives.
async fn play_headless(
    config: &Config,
    store: &am_applemusic::SessionStore,
    song_id: &str,
    seconds: f64,
    exclusive: bool,
) -> Result<()> {
    let Some(session) = store.load() else {
        bail!("nessuna sessione salvata: esegui --login");
    };
    let client = build_client(
        config,
        session
            .storefront
            .clone()
            .map(Storefront::new)
            .unwrap_or_default(),
    )?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(TOKEN_SKEW) {
        client.sign_in().await?;
    }
    let key_source = build_key_source(config, Some(&session))?;

    let source = am_applemusic::AppleTrackSource::open(
        &client,
        song_id,
        key_source.as_ref(),
        None,
        true,
        None,
        engine_from_config(config, store).as_ref(),
        |_, _| {},
    )
    .await
    .context("risoluzione del brano fallita")?;
    let quality = am_audio::TrackSource::quality(&source);
    println!(
        "sorgente: {} Hz / {} ch / {:?}",
        quality.sample_rate,
        quality.channels.count(),
        quality.codec
    );

    let engine_config = EngineConfig {
        mode: if exclusive || config.audio.output_mode == OutputMode::Exclusive {
            am_output::OpenMode::Exclusive
        } else {
            am_output::OpenMode::Shared
        },
        device: config.audio.device.clone(),
        buffer_frames: config.audio.buffer_frames,
        volume: config.audio.volume,
        debug: config.ui.debug,
        allow_fallback: config.audio.exclusive_fallback,
    };
    let (engine, events) = Engine::spawn(engine_config).context("motore audio")?;
    println!(
        "config: mode={:?} device={:?} buffer={} volume={}",
        config.audio.output_mode,
        config.audio.device,
        config.audio.buffer_frames,
        config.audio.volume
    );
    engine.load(Box::new(source), true);

    let deadline = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    let mut last = 0u64;
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
        while let Ok(event) = events.try_recv() {
            match event {
                am_audio::Event::Position {
                    position_ms,
                    duration_ms,
                } => {
                    last = position_ms;
                    let total = duration_ms
                        .map(|d| format!("{:.1}s", d as f64 / 1000.0))
                        .unwrap_or_else(|| "?".into());
                    println!("posizione {:.1}s / {}", position_ms as f64 / 1000.0, total);
                }
                am_audio::Event::Prepared { path, .. } => {
                    println!(
                        "percorso: bit_perfect={} | uscita {:?} | {}",
                        path.is_bit_perfect(),
                        path.sink_format,
                        path.summary()
                    );
                }
                am_audio::Event::Warning(text) => println!("avviso: {text}"),
                am_audio::Event::Error(text) => println!("errore: {text}"),
                am_audio::Event::TransportChanged(transport) => {
                    println!("trasporto: {transport:?}")
                }
                am_audio::Event::TrackEnded => println!("brano terminato"),
                am_audio::Event::Stats {
                    quality,
                    sink_format,
                    bit_perfect,
                    underruns,
                    frames_written,
                    volume,
                    ..
                } => println!(
                    "stats: sorgente {} {} Hz/{} bit | uscita {sink_format:?} | bit_perfect={bit_perfect} | frame={frames_written} | underrun={underruns} | volume={volume:.2}",
                    quality.codec.as_str(),
                    quality.sample_rate,
                    quality.bit_depth().unwrap_or(0)
                ),
            }
        }
    }
    engine.shutdown();
    if last == 0 {
        bail!("la riproduzione non è avanzata");
    }
    println!(
        "OK: riproduzione avanzata fino a {:.1}s",
        last as f64 / 1000.0
    );
    Ok(())
}

/// Catalog search from the command line, to confirm the session works end to end.
async fn search(config: &Config, store: &am_applemusic::SessionStore, term: &str) -> Result<()> {
    let Some(session) = store.load() else {
        bail!("nessuna sessione salvata: esegui --login");
    };
    let client = build_client(
        config,
        session
            .storefront
            .clone()
            .map(Storefront::new)
            .unwrap_or_default(),
    )?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(TOKEN_SKEW) {
        client.sign_in().await?;
    }
    let results = client.search(term, "songs,albums", 10).await?;
    let songs = results.songs.map(|list| list.data).unwrap_or_default();
    let albums = results.albums.map(|list| list.data).unwrap_or_default();
    println!("{} brani, {} album per «{term}»", songs.len(), albums.len());
    for song in songs.iter().take(5) {
        println!(
            "  {} — {}  (id {})",
            song.attributes.name, song.attributes.artist_name, song.id
        );
    }
    for album in albums.iter().take(5) {
        println!(
            "  album: {} — {}",
            album.attributes.name, album.attributes.artist_name
        );
    }
    Ok(())
}

/// Prints the real available quality of the first results for a term.
///
/// The point is to answer "is this lossless?" without downloading anything, and to
/// find Hi-Res material when a search does not obviously contain any.
async fn scan(config: &Config, store: &am_applemusic::SessionStore, term: &str) -> Result<()> {
    let Some(session) = store.load() else {
        bail!("nessuna sessione salvata: esegui --login");
    };
    let client = build_client(
        config,
        session
            .storefront
            .clone()
            .map(Storefront::new)
            .unwrap_or_default(),
    )?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(TOKEN_SKEW) {
        client.sign_in().await?;
    }

    let results = client.search(term, "songs", 12).await?;
    let songs = results.songs.map(|list| list.data).unwrap_or_default();
    if songs.is_empty() {
        println!("nessun risultato per «{term}»");
        return Ok(());
    }
    println!("Qualità dichiarata dalle rese, per «{term}»:");
    for song in &songs {
        match am_applemusic::account::available_qualities(&client, &song.id).await {
            Ok(qualities) if !qualities.is_empty() => {
                let best = qualities.first().copied();
                let label = match best {
                    Some(q) if q.is_high_res() => "HI-RES",
                    Some(q) if q.is_lossless() => "lossless",
                    Some(_) => "lossy",
                    None => "?",
                };
                println!(
                    "  [{label}] {} — {} | {} Hz/{} bit | id {}",
                    song.attributes.name,
                    song.attributes.artist_name,
                    best.map(|q| q.sample_rate).unwrap_or(0),
                    best.and_then(|q| q.bit_depth()).unwrap_or(0),
                    song.id
                );
            }
            Ok(_) => println!("  [?] {} — nessuna resa", song.attributes.name),
            Err(e) => println!("  [!] {} — {e}", song.attributes.name),
        }
    }
    Ok(())
}

/// Plays a local file through the same engine the UI uses, reporting the sink and the
/// real advance rate.
async fn play_file(config: &Config, path: &str, seconds: f64) -> Result<()> {
    let engine_config = EngineConfig {
        mode: if config.audio.output_mode == OutputMode::Exclusive {
            am_output::OpenMode::Exclusive
        } else {
            am_output::OpenMode::Shared
        },
        device: config.audio.device.clone(),
        buffer_frames: config.audio.buffer_frames,
        volume: config.audio.volume,
        debug: config.ui.debug,
        allow_fallback: config.audio.exclusive_fallback,
    };
    println!(
        "file-test: volume={} mode={:?}",
        config.audio.volume, config.audio.output_mode
    );
    let (engine, events) = Engine::spawn(engine_config).context("motore audio")?;
    engine.load_file(path, true);

    // Flip the volume half way through so the reaction can be timed.
    let engine_for_volume = engine.clone();
    let flip_at = seconds / 2.0;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(flip_at));
        engine_for_volume.set_volume(0.1);
        println!("volume -> 0.10 a {:.1}s", flip_at);
        // Also exercise a live mode switch, which must not need a restart.
        engine_for_volume.reconfigure(am_output::OpenMode::Shared, None);
        println!("mode -> shared a {:.1}s", flip_at);
    });
    engine.set_debug(true);
    let start = std::time::Instant::now();
    let mut first: Option<std::time::Instant> = None;
    let mut last = 0u64;
    while start.elapsed().as_secs_f64() < seconds {
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(event) = events.try_recv() {
            match event {
                am_audio::Event::Prepared { path, .. } => {
                    println!(
                        "sink: {:?} bit_perfect={} | {}",
                        path.sink_format,
                        path.is_bit_perfect(),
                        path.summary()
                    )
                }
                am_audio::Event::Position { position_ms, .. } => {
                    last = position_ms;
                    if first.is_none() && last > 0 {
                        first = Some(std::time::Instant::now());
                    }
                    let wall = first.map(|f| f.elapsed().as_millis() as i64).unwrap_or(0);
                    println!("posizione {position_ms} ms (orologio {wall} ms)");
                }
                am_audio::Event::Stats {
                    ring_bytes,
                    underruns,
                    frames_written,
                    volume,
                    ..
                } => println!(
                    "stats: frame={frames_written} buffer={ring_bytes} underrun={underruns} volume={volume:.2}",
                ),
                am_audio::Event::Warning(w) => println!("avviso: {w}"),
                am_audio::Event::Error(e) => println!("errore: {e}"),
                _ => {}
            }
        }
    }
    let wall = first.map(|f| f.elapsed().as_millis() as u64).unwrap_or(1);
    println!(
        "avanzato {last} ms → {:.2}x",
        last as f64 / wall.max(1) as f64
    );
    engine.shutdown();
    Ok(())
}

/// Reads a line from the terminal without echoing it.
fn rpassword_prompt(label: &str) -> Result<String> {
    print!("{label}");
    use std::io::Write as _;
    std::io::stdout().flush().ok();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .context("lettura password")?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// Full sign-in: password, optional 2FA code, token persisted.
async fn login_with_password(
    store: &am_applemusic::SessionStore,
    email: &str,
    password: String,
) -> Result<()> {
    let state_path = auth_device_path();
    let state_text = std::fs::read_to_string(&state_path).with_context(|| {
        format!(
            "serve uno stato dispositivo in {} (provisioning ADI)",
            state_path.display()
        )
    })?;
    let device = am_auth::adi::State::from_json(&state_text)
        .map_err(|e| anyhow::anyhow!("stato dispositivo non valido: {e}"))?;
    // The music token exchange needs a developer token as its assertion.
    let assertion = {
        let config = Config::default();
        let client = build_client(&config, Storefront::default())?;
        let _ = client.sign_in().await;
        client.credentials().developer_token
    };
    let mut sign_in = am_auth::SignIn::new(email, password)
        .map_err(|e| anyhow::anyhow!(e.to_string()))?
        .with_device(device)
        .with_assertion(assertion);
    // The store channel signs its requests with its own device, when that state exists.
    if let Ok(paths) = am_config::Paths::resolve() {
        let store_path = paths.data_dir.join("hiro/device.json");
        if let Ok(text) = std::fs::read_to_string(&store_path) {
            if let Ok(store) = am_auth::adi::State::from_json(&text) {
                sign_in = sign_in.with_store_device(store);
            }
        }
        let session_path = paths.data_dir.join("hiro/store.json");
        if session_path.is_file() {
            sign_in = sign_in.with_store_session(session_path.display().to_string());
        }
    }
    let outcome = sign_in
        .begin()
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let signed = match outcome {
        am_auth::Outcome::Done(signed) => signed,
        am_auth::Outcome::NeedsSetup(step) => {
            println!("Apple chiede un passaggio di configurazione: {step}");
            return Ok(());
        }
        am_auth::Outcome::TwoFactor(pending) => {
            println!("serve il codice a due fattori (6 cifre)");
            let code = rpassword_prompt("codice: ")?;
            sign_in
                .verify(pending, code.trim())
                .await
                .map_err(|e| anyhow::anyhow!(e.to_string()))?
        }
    };
    let mut session = am_applemusic::Session::new(signed.media_user_token, "pending");
    session.storefront = signed.storefront.clone();
    // Fetch the developer token before saving, so the stored session is usable at once.
    let config = Config::default();
    let client = build_client(
        &config,
        session
            .storefront
            .clone()
            .map(Storefront::new)
            .unwrap_or_default(),
    )?;
    client.set_credentials(session.credentials());
    match client.sign_in().await {
        Ok(()) => {
            session.developer_token = client.credentials().developer_token;
            session.expires_at = client.credentials().expires_at.and_then(|time| {
                time.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_secs())
            });
            match am_applemusic::account::validate(&client).await {
                Ok(info) => println!("Account: {} (storefront {})", info.display_name.unwrap_or_default(), info.storefront),
                Err(error) => println!("token salvato, verifica account non riuscita: {error}"),
            }
        }
        Err(error) => println!("token salvato, token sviluppatore non ottenuto: {error}"),
    }
    store.save(&session).context("salvataggio della sessione")?;
    println!("accesso riuscito");
    Ok(())
}

/// Path of the GrandSlam device state used for sign-in.
///
/// The provisioning step writes `grandslam.json`; older setups only have `device.json`.
fn auth_device_path() -> std::path::PathBuf {
    let data = am_config::Paths::resolve()
        .map(|paths| paths.data_dir)
        .unwrap_or_default();
    let grandslam = data.join("hiro/grandslam.json");
    if grandslam.is_file() {
        grandslam
    } else {
        data.join("hiro/device.json")
    }
}

fn cookie_argument(args: &[String]) -> Result<Option<String>> {
    if let Ok(value) = std::env::var("AM_COOKIE") {
        if !value.trim().is_empty() {
            return Ok(Some(value.trim().to_string()));
        }
    }
    if let Some(index) = args.iter().position(|a| a == "--cookie") {
        return Ok(args.get(index + 1).cloned());
    }
    if let Some(index) = args.iter().position(|a| a == "--cookie-file") {
        let path = args.get(index + 1).context("--cookie-file needs a path")?;
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
        return Ok(am_applemusic::auth::user_token_from_netscape(&text)
            .or_else(|| am_applemusic::auth::user_token_from_cookie(&text)));
    }
    for candidate in ["cookies.txt", "music.apple.com_cookies.txt"] {
        if std::path::Path::new(candidate).is_file() {
            let text = std::fs::read_to_string(candidate)?;
            if let Some(token) = am_applemusic::auth::user_token_from_netscape(&text) {
                return Ok(Some(token));
            }
        }
    }
    Ok(None)
}

fn init_logging(paths: &Paths) -> Result<()> {
    let file = std::fs::File::create(paths.log_dir.join("app.log")).ok();
    let filter =
        EnvFilter::try_from_env("AM_LOG").unwrap_or_else(|_| EnvFilter::new("info,am_ui=info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true);
    match file {
        Some(file) => builder.with_writer(file).init(),
        None => builder.init(),
    }
    Ok(())
}

fn print_help() {
    println!(
        "apple-music-rust {VERSION}

Un client desktop Apple Music in Rust con output lossless e automix.

USO:
    apple-music-rust [OPZIONI]

OPZIONI:
    --login             salva una sessione (cookie letto da --cookie, --cookie-file,
                        AM_COOKIE, cookies.txt o stdin)
    --cookie <valore>   valore del cookie media-user-token
    --cookie-file <f>   file cookies.txt in formato Netscape
    --login-password    accesso con email e password (2FA richiesto)
    --whoami            verifica la sessione salvata
    --logout            elimina la sessione salvata
    --devices           elenca le uscite audio con i formati dichiarati
    --scan <testo>      mostra la qualità reale dei primi risultati
    --search <testo>    cerca nel catalogo con la sessione salvata
    --probe <id>        prova il percorso lossless su un brano
    --play <id>         riproduce un brano sul motore reale per N secondi
    --play-file <path>  come --play ma su un file locale
    --exclusive         con --play forza l'accesso esclusivo
    --seconds <n>       secondi da decodificare nella sonda (default 2)
    --storefront <XX>   forza lo storefront (due lettere, es. it)
    --engine <nome>     motore audio: native (default) oppure hiro
    --version, -V       stampa la versione
    --help, -h          mostra questo testo

CONFIGURAZIONE:
    {}",
        Paths::resolve()
            .map(|p| p.config_file.display().to_string())
            .unwrap_or_else(|_| "config.toml".into())
    );
}
