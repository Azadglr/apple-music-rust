//! Application entry point.
//!
//! Owns process-level concerns only: arguments, logging, the Tokio runtime, path
//! preparation, and the wiring of services into the UI. Any logic worth testing lives
//! in a crate.

use std::sync::Arc;

use am_audio::{Engine, EngineConfig};
use am_catalog::Catalog;
use am_config::{Config, OutputMode, Paths};
use am_core::Storefront;
use am_db::Db;
use am_ui::Services;
use anyhow::{Context, Result};
use tracing_subscriber::EnvFilter;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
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

    tracing::info!(version = VERSION, os = std::env::consts::OS, "starting");

    // The Apple client uses `reqwest`, so a runtime must exist for the whole session.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    let _guard = runtime.enter();

    let db = runtime.block_on(Db::open(&paths.data_dir.join("library.sqlite")))?;

    let storefront = config
        .apple_music
        .storefront
        .clone()
        .map(Storefront::new)
        .unwrap_or_default();

    let client_config = am_applemusic::ClientConfig {
        storefront,
        language: config.apple_music.language.clone(),
        ..Default::default()
    };
    let apple = am_applemusic::AppleClient::new(client_config)
        .ok()
        .map(Arc::new);

    let key_source: Arc<dyn am_applemusic::KeySource> = match config.apple_music.wrapper_url.clone()
    {
        Some(url) if !url.is_empty() => Arc::new(am_applemusic::WrapperKeySource::new(
            url,
            reqwest::Client::new(),
        )),
        _ => {
            tracing::info!("no wrapper configured, using the embedded preshare context");
            Arc::new(
                am_applemusic::EmbeddedKeySource::embedded_binary()
                    .context("embedded key context")?,
            )
        }
    };

    let engine_config = EngineConfig {
        mode: if config.audio.output_mode == OutputMode::Exclusive {
            am_output::OpenMode::Exclusive
        } else {
            am_output::OpenMode::Shared
        },
        device: config.audio.device.clone(),
        buffer_frames: config.audio.buffer_frames,
        volume: 1.0,
        allow_fallback: config.audio.exclusive_fallback,
    };
    let (engine, events) = Engine::spawn(engine_config).context("cannot start the audio engine")?;

    let services = Arc::new(Services {
        catalog: Catalog::new(db, apple),
        engine: engine.clone(),
        events: parking_lot::Mutex::new(events),
        config: parking_lot::Mutex::new(config.clone()),
        paths,
        platform: am_platform::PlatformInfo::current(),
        key_source,
        apple: parking_lot::Mutex::new(None),
    });

    let result = am_ui::run(services);
    engine.shutdown();
    result.map_err(|e| anyhow::anyhow!("ui: {e}"))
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
