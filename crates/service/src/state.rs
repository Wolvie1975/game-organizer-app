//! Shared service state.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use anyhow::{Result, anyhow};
use mediaorg_api::Settings;
use mediaorg_core::{Catalog, ParseRules};

use crate::config::RolesConfig;
use crate::platform::MountProbe;

pub type Shared = Arc<AppState>;

pub struct AppState {
    catalog: Mutex<Catalog>,
    settings: RwLock<Settings>,
    pub settings_path: PathBuf,
    pub token: String,
    pub roles: RolesConfig,
    pub started: Instant,
    pub probe: Arc<dyn MountProbe>,
    /// Held for the length of a full scan, so scans never overlap.
    pub scan_lock: tokio::sync::Mutex<()>,
    pub scanning: AtomicBool,
    pub scan_cancel: AtomicBool,
    pub watching: AtomicBool,
    /// Signalled when the watcher must rebuild (settings or mounts changed).
    pub watch_restart: tokio::sync::Notify,
    pub plex: crate::plex::PlexState,
    /// Held while a Plex sync runs.
    pub plex_sync_lock: tokio::sync::Mutex<()>,
}

impl AppState {
    pub fn new(
        catalog: Catalog,
        settings: Settings,
        settings_path: PathBuf,
        token: String,
        probe: Arc<dyn MountProbe>,
    ) -> Shared {
        Self::new_with_roles(
            catalog,
            settings,
            settings_path,
            token,
            RolesConfig::default(),
            probe,
        )
    }

    pub fn new_with_roles(
        catalog: Catalog,
        settings: Settings,
        settings_path: PathBuf,
        token: String,
        roles: RolesConfig,
        probe: Arc<dyn MountProbe>,
    ) -> Shared {
        Arc::new(Self {
            catalog: Mutex::new(catalog),
            settings: RwLock::new(settings),
            settings_path,
            token,
            roles,
            started: Instant::now(),
            probe,
            scan_lock: tokio::sync::Mutex::new(()),
            scanning: AtomicBool::new(false),
            scan_cancel: AtomicBool::new(false),
            watching: AtomicBool::new(false),
            watch_restart: tokio::sync::Notify::new(),
            plex: Default::default(),
            plex_sync_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// Run `f` with the catalog. Blocking: call from `spawn_blocking` or
    /// other blocking code, never hold across an await.
    pub fn db<T>(&self, f: impl FnOnce(&Catalog) -> mediaorg_core::Result<T>) -> Result<T> {
        let guard = self
            .catalog
            .lock()
            .map_err(|_| anyhow!("catalog lock poisoned"))?;
        Ok(f(&guard)?)
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set_settings(&self, s: Settings) {
        if let Ok(mut guard) = self.settings.write() {
            *guard = s;
        }
    }

    /// Folder for cached posters (next to settings.toml).
    pub fn poster_dir(&self) -> PathBuf {
        self.data_dir().join("posters")
    }

    /// Where the catalog, settings, posters and reports live.
    pub fn data_dir(&self) -> PathBuf {
        self.settings_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn rules(&self) -> ParseRules {
        let s = self.settings();
        ParseRules::new(s.library.movie_dirs, s.library.tv_dirs)
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::Relaxed)
    }

    pub fn is_scan_cancelled(&self) -> bool {
        self.scan_cancel.load(Ordering::Relaxed)
    }

    pub fn request_scan_stop(&self) -> bool {
        if self.is_scanning() {
            self.scan_cancel.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    pub fn is_watching(&self) -> bool {
        self.watching.load(Ordering::Relaxed)
    }

    /// Record an activity entry (also logged).
    pub fn log(&self, kind: &str, message: &str) {
        tracing::info!(kind, "{message}");
        if let Err(e) = self.db(|c| c.log_activity(&now(), kind, message)) {
            tracing::warn!("could not record activity: {e:#}");
        }
    }
}

/// Current time as UTC RFC 3339 with milliseconds; sorts as text.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Run blocking work (catalog or file system) off the async runtime.
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow!("blocking task failed: {e}"))?
}
