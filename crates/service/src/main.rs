//! `mediaorgd`: catalogs the media drives and serves the HTTP API.
//!
//! Usage: `mediaorgd [--config PATH]` (default `/etc/mediaorg/config.toml`,
//! or `$MEDIAORG_CONFIG`).

use std::path::PathBuf;

use anyhow::{Context, Result};
use mediaorg_core::Catalog;
use mediaorg_service::{
    AppState, api, config, first_start_detection, platform, schedule, state, watch,
};
use tracing_subscriber::EnvFilter;

fn config_path() -> Result<PathBuf> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => {}
        ["--config" | "-c", path] => return Ok(PathBuf::from(path)),
        ["--version" | "-V"] => {
            println!("gameorgd {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        ["--help" | "-h"] => {
            println!("usage: gameorgd [--config PATH]");
            std::process::exit(0);
        }
        other => anyhow::bail!("unexpected arguments {other:?}; usage: gameorgd [--config PATH]"),
    }
    Ok(std::env::var_os("GAMEORG_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| config::DEFAULT_CONFIG.into()))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .without_time() // journald adds timestamps
        .init();

    let boot = config::Bootstrap::load(&config_path()?)?;
    std::fs::create_dir_all(&boot.data_dir)
        .with_context(|| format!("creating {}", boot.data_dir.display()))?;
    let catalog = Catalog::open(boot.catalog_path()).context("opening catalog")?;
    let settings = config::load_settings(&boot.settings_path())?;
    let state = AppState::new_with_roles(
        catalog,
        settings,
        boot.settings_path(),
        boot.api.token.clone(),
        boot.roles,
        platform::default_probe(),
    );

    state.log(
        "service",
        &format!("gameorgd {} started", env!("CARGO_PKG_VERSION")),
    );
    {
        let st = state.clone();
        state::blocking(move || first_start_detection(&st)).await?;
    }
    schedule::spawn_scan(&state);
    tokio::spawn(watch::run(state.clone()));
    tokio::spawn(schedule::run(state.clone()));

    let listener = tokio::net::TcpListener::bind(&boot.api.listen)
        .await
        .with_context(|| format!("listening on {}", boot.api.listen))?;
    tracing::info!("API listening on {}", boot.api.listen);
    axum::serve(listener, api::router(state.clone()))
        .with_graceful_shutdown(shutdown())
        .await?;
    state.log("service", "mediaorgd stopped");
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("installing SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
