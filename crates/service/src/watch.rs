//! Live watching: inotify (Linux) or ReadDirectoryChangesW (Windows) via
//! `notify`, debounced for 2 seconds, then applied with `scan::apply_paths`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use notify_debouncer_full::notify::RecursiveMode;
use notify_debouncer_full::{DebounceEventResult, new_debouncer};
use tokio::sync::mpsc;

use crate::scan;
use crate::state::{Shared, blocking};

const DEBOUNCE: Duration = Duration::from_secs(2);

/// Runs forever; rebuilds the watches whenever `watch_restart` is signalled.
pub async fn run(state: Shared) {
    loop {
        let restart = state.watch_restart.notified();
        tokio::pin!(restart);
        restart.as_mut().enable();

        if !state.settings().scan.watch_live {
            state.watching.store(false, Ordering::Relaxed);
            restart.await;
            continue;
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<DebounceEventResult>();
        let mut debouncer = match new_debouncer(DEBOUNCE, None, move |res| {
            let _ = tx.send(res);
        }) {
            Ok(d) => d,
            Err(e) => {
                state.log("error", &format!("live watching unavailable: {e}"));
                state.watching.store(false, Ordering::Relaxed);
                restart.await;
                continue;
            }
        };

        let mut watched = 0;
        if state.roles.media {
            let drives = state.db(|c| c.drives()).unwrap_or_default();
            for d in drives.iter().filter(|d| d.mounted) {
                match debouncer.watch(&d.root, RecursiveMode::Recursive) {
                    Ok(()) => watched += 1,
                    Err(e) => state.log(
                        "error",
                        &format!(
                            "{}: cannot watch {} ({e}); if this says 'no space left', raise fs.inotify.max_user_watches",
                            d.label, d.root
                        ),
                    ),
                }
            }
        }
        if state.roles.games {
            for (path, mode) in game_watch_paths(&state) {
                if debouncer.watch(&path, mode).is_ok() {
                    watched += 1;
                }
            }
        }
        state.watching.store(watched > 0, Ordering::Relaxed);
        tracing::info!("watching {watched} path(s)");

        loop {
            tokio::select! {
                _ = &mut restart => break,
                msg = rx.recv() => {
                    let Some(res) = msg else { break };
                    let paths = collect_paths(res);
                    if paths.is_empty() {
                        continue;
                    }
                    if state.roles.media {
                        let st = state.clone();
                        if let Err(e) = blocking(move || scan::apply_paths(&st, &paths)).await {
                            state.log("error", &format!("applying live changes failed: {e:#}"));
                        }
                    }
                    if state.roles.games && !state.is_scanning() {
                        crate::schedule::spawn_scan(&state);
                    }
                }
            }
        }
        drop(debouncer);
    }
}

fn game_watch_paths(state: &crate::state::AppState) -> Vec<(PathBuf, RecursiveMode)> {
    use crate::games::{expand_roots, faugus, heroic, resolve_user_homes, roms, steam};
    let settings = state.settings();
    let g = &settings.games;
    let homes = resolve_user_homes(&g.users);
    let mut out = Vec::new();
    for h in &homes {
        if g.steam {
            for s in steam::steam_roots(h) {
                let sa = s.join("steamapps");
                if sa.is_dir() {
                    out.push((sa, RecursiveMode::NonRecursive));
                }
            }
        }
        if g.heroic {
            for hr in heroic::heroic_roots(h) {
                out.push((hr, RecursiveMode::Recursive));
            }
        }
        if g.faugus {
            for fr in faugus::faugus_roots(h) {
                out.push((fr, RecursiveMode::NonRecursive));
            }
        }
        if g.retroarch {
            for pl in roms::retroarch_playlist_dirs(h) {
                out.push((pl, RecursiveMode::NonRecursive));
            }
        }
        if g.esde {
            for gl in roms::esde_gamelist_dirs(h) {
                out.push((gl, RecursiveMode::Recursive));
            }
        }
    }
    for r in expand_roots(&g.rom_roots, &homes) {
        if r.is_dir() {
            out.push((r, RecursiveMode::Recursive));
        }
    }
    for r in expand_roots(&g.loose_roots, &homes) {
        if r.is_dir() {
            out.push((r, RecursiveMode::NonRecursive));
        }
    }
    out
}

fn collect_paths(res: DebounceEventResult) -> Vec<PathBuf> {
    match res {
        Ok(events) => {
            let set: BTreeSet<PathBuf> = events.into_iter().flat_map(|e| e.event.paths).collect();
            set.into_iter().collect()
        }
        Err(errors) => {
            for e in errors {
                tracing::warn!("watch error: {e}");
            }
            Vec::new()
        }
    }
}
