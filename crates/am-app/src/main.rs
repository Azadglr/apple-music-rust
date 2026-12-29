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

/// Keeps glibc from hoarding per-thread arenas and multi-MB Hi-Res segments.
///
/// The UI's Tokio runtime uses worker threads, so glibc gives each
/// worker its own arena. Once the dynamic mmap threshold has grown, freed Hi-Res
/// fragment buffers stay in those arenas instead of returning to the OS; on a
/// 16-core machine RSS reached ~190 MB. Capping the arenas and pinning the
/// mmap/trim thresholds keeps it flat (~50 MB during a 45 s Hi-Res playback).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tune_allocator() {
    const KB: i32 = 1024;
    // SAFETY: mallopt only adjusts glibc allocator parameters; it is called once
    // before any worker thread is spawned.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * KB);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * KB);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn tune_allocator() {}

/// Refresh the developer token this long before it expires.
const TOKEN_SKEW: Duration = Duration::from_secs(600);

fn main() -> Result<()> {
    tune_allocator();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A windowed build has no console of its own; borrow the parent one for CLI runs.
    let link = args
        .iter()
        .position(|arg| arg == "--open")
        .and_then(|at| args.get(at + 1))
        .cloned();
    // The window already open takes the link, or just comes to the front.
    let shown = link.as_deref().or(args.is_empty().then_some(""));
    if shown.is_some_and(am_ui::link_handler::hand_over) {
        return Ok(());
    }
    if !args.is_empty() && link.is_none() {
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
    if let Some(index) = args.iter().position(|a| a == "--lyrics") {
        let id = args
            .get(index + 1)
            .context("--lyrics needs a song id")?
            .clone();
        return runtime.block_on(lyrics(&config, &session_store, &id));
    }
    if let Some(index) = args.iter().position(|a| a == "--motion") {
        let term = args
            .get(index + 1)
            .context("--motion needs a term")?
            .clone();
        return runtime.block_on(motion(&config, &session_store, &term));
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

    // The window plays through the system, beside the other sounds. Who had it take
    // the device for itself chose that device by a key only that way knows.
    if std::mem::take(&mut config.audio.output_mode) == OutputMode::Exclusive {
        let taken = am_output::enumerate_for(am_output::OpenMode::Exclusive).unwrap_or_default();
        let chosen = config.audio.device.take();
        config.audio.device = chosen.map(|key| {
            let device = taken.iter().find(|device| device.key == key);
            device.map_or(key, |device| device.name.clone())
        });
    }

    // Restore the saved session, refreshing the token if it is close to expiry.
    // Drop a device key that the current backend no longer knows (shared and exclusive use
    // different key spaces).
    if let Some(key) = config.audio.device.clone() {
        let mode = am_output::OpenMode::Shared;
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

    let key_source = build_key_source(&session_store)?;

    let engine_config = EngineConfig {
        mode: am_output::OpenMode::Shared,
        device: config.audio.device.clone(),
        buffer_frames: config.audio.buffer_frames,
        volume: config.audio.volume,
        debug: config.ui.debug,
        allow_fallback: config.audio.exclusive_fallback,
    };
    let (engine, events) = Engine::spawn(engine_config).context("cannot start the audio engine")?;

    let apple_slot = Arc::new(parking_lot::RwLock::new(apple));

    let ram_cache = Arc::new(am_applemusic::RamCachePolicy::new(
        config.apple_music.cache_track_in_ram,
    ));

    let services = Arc::new(Services {
        catalog: Catalog::with_shared(db, apple_slot.clone()),
        engine: engine.clone(),
        events: parking_lot::Mutex::new(events),
        config: parking_lot::Mutex::new(config),
        paths,
        artwork_http: reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .build()
            .context("cannot create the artwork HTTP client")?,
        platform: am_platform::PlatformInfo::current(),
        key_source,
        ram_cache,
        apple: apple_slot,
        session: session_store,
        storefront: parking_lot::Mutex::new(storefront),
    });

    runtime.spawn(am_ui::link_handler::receive(|link| {
        am_ui::open_from_outside(link);
    }));
    let result = am_ui::run(services, link);
    tracing::info!(?result, "UI returned");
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

fn build_key_source(
    session: &am_applemusic::SessionStore,
) -> Result<Arc<dyn am_applemusic::KeySource>> {
    let paths = am_config::Paths::resolve()?;
    Ok(Arc::new(am_applemusic::FpsKeySource::new(
        reqwest::Client::new(),
        session.clone(),
        paths.data_dir.join("fps_cert.der"),
    )))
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
    let previous_store = store.load().and_then(|session| session.store);
    let mut session = am_applemusic::Session::new(cookie, client.credentials().developer_token);
    session.storefront = Some(info.storefront.clone());
    session.store = previous_store;
    store.save(&session)?;

    println!("Accesso riuscito. Storefront: {}", info.storefront);
    println!("Sessione salvata in {}", store.path().display());
    println!("Il brano si riproduce con FairPlay nativo (SPC/CKC).");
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
    let key_source = build_key_source(store)?;

    println!("Sonda su {} ({:.1}s)...", song_id, seconds);
    let report = am_applemusic::account::probe(&client, key_source.clone(), song_id, seconds)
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
    let key_source = build_key_source(store)?;
    let ram_cache = Some(Arc::new(am_applemusic::RamCachePolicy::new(
        config.apple_music.cache_track_in_ram,
    )));

    let source = am_applemusic::AppleTrackSource::open(
        &client,
        song_id,
        key_source.clone(),
        None,
        config.apple_music.format,
        None,
        ram_cache,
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
                am_audio::Event::SeekCompleted { position_ms, .. } => {
                    last = position_ms;
                    println!("posizione ripristinata {:.1}s", position_ms as f64 / 1000.0);
                }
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
                am_audio::Event::Error(text)
                | am_audio::Event::TrackFailed(text)
                | am_audio::Event::OutputFailed(text) => println!("errore: {text}"),
                am_audio::Event::TransportChanged(transport) => {
                    println!("trasporto: {transport:?}")
                }
                am_audio::Event::TrackEnded => println!("brano terminato"),
                am_audio::Event::Mixing(since) => println!("mix: {since:?}"),
                am_audio::Event::NextStarted { id } => println!("brano successivo: {id}"),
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

/// Asks Apple for the lyrics of a song and reports what came back, without
/// printing the text.
async fn lyrics(config: &Config, store: &am_applemusic::SessionStore, id: &str) -> Result<()> {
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
    let body = client.lyrics(id).await?;
    let timed = body
        .ttml
        .as_deref()
        .map(am_applemusic::lyrics::parse_ttml)
        .unwrap_or_default();
    println!(
        "testo di {id}: ttml {} byte, {} righe sincronizzate, {} parola per parola, {} all'istante zero, {} con entità XML",
        body.ttml.as_deref().map_or(0, str::len),
        timed.len(),
        timed.iter().filter(|line| line.word_timed).count(),
        timed.iter().filter(|line| line.begin == 0.0).count(),
        timed.iter().filter(|line| line.text.contains('&')).count()
    );
    Ok(())
}

/// Prints which of the first results for a term have an animated cover.
async fn motion(config: &Config, store: &am_applemusic::SessionStore, term: &str) -> Result<()> {
    let Some(session) = store.load() else {
        bail!("nessuna sessione salvata: esegui --login");
    };
    let storefront = session.storefront.clone().map(Storefront::new);
    let client = build_client(config, storefront.unwrap_or_default())?;
    client.set_credentials(session.credentials());
    if session.needs_refresh(TOKEN_SKEW) {
        client.sign_in().await?;
    }
    let results = client.search(term, "songs", 5).await?;
    for song in results.songs.map(|list| list.data).unwrap_or_default() {
        let video = client.motion_artwork(&song.id).await?;
        println!(
            "{}  {} - {}: {}",
            song.id,
            song.attributes.artist_name,
            song.attributes.name,
            video.as_deref().unwrap_or("nessuna copertina animata")
        );
        if let Some(file) = client.motion_video(&song.id).await? {
            println!("    video scaricato: {} KB", file.len() / 1024);
        }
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
                am_audio::Event::Error(e)
                | am_audio::Event::TrackFailed(e)
                | am_audio::Event::OutputFailed(e) => println!("errore: {e}"),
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
    let data_dir = store
        .path()
        .parent()
        .context("cartella dati della sessione sconosciuta")?;
    let report = am_auth::provision::ensure_device_state(data_dir)
        .await
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if report.windows_provisioned || report.store_provisioned {
        println!(
            "Dispositivo ADI preparato (Windows={}, Store={}).",
            report.windows_provisioned, report.store_provisioned
        );
    }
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
        let store_path = paths.data_dir.join("store_device.json");
        if let Ok(text) = std::fs::read_to_string(&store_path) {
            if let Ok(store) = am_auth::adi::State::from_json(&text) {
                sign_in = sign_in.with_store_device(store);
            }
        }
        if let Some(saved) = store.load() {
            if let Some(store_session) = saved.store {
                sign_in = sign_in.with_store_session(store_session);
            }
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
    let previous_store = store.load().and_then(|session| session.store);
    let mut session = am_applemusic::Session::new(signed.media_user_token, "pending");
    session.storefront = signed
        .storefront
        .as_deref()
        .and_then(|value| am_auth::catalog_storefront(Some(value)))
        .or_else(|| signed.storefront.clone());
    session.store = signed.store.clone().or(previous_store);
    if let Some(warning) = &signed.store_warning {
        println!("Avviso: {warning}");
    }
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
                Ok(info) => {
                    session.storefront = Some(info.storefront.clone());
                    println!(
                        "Account: {} (storefront {})",
                        info.display_name.unwrap_or_default(),
                        info.storefront
                    );
                }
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
    data.join("auth_device.json")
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
    --open <link>       apre un link di Apple Music, nella finestra già aperta se c'è
    --login             salva una sessione da cookie (catalogo; per la riproduzione
                        FairPlay serve --login-password)
    --cookie <valore>   valore del cookie media-user-token
    --cookie-file <f>   file cookies.txt in formato Netscape
    --login-password    accesso con email e password (2FA richiesto)
    --whoami            verifica la sessione salvata
    --logout            elimina la sessione salvata
    --devices           elenca le uscite audio con i formati dichiarati
    --scan <testo>      mostra la qualità reale dei primi risultati
    --search <testo>    cerca nel catalogo con la sessione salvata
    --lyrics <id>       controlla che Apple fornisca il testo di un brano
    --probe <id>        prova il percorso lossless su un brano
    --play <id>         riproduce un brano sul motore reale per N secondi
    --play-file <path>  come --play ma su un file locale
    --exclusive         con --play forza l'accesso esclusivo
    --seconds <n>       secondi da decodificare nella sonda (default 2)
    --storefront <XX>   forza lo storefront (due lettere, es. it)
    --version, -V       stampa la versione
    --help, -h          mostra questo testo

CONFIGURAZIONE:
    {}",
        Paths::resolve()
            .map(|p| p.config_file.display().to_string())
            .unwrap_or_else(|_| "config.toml".into())
    );
}
