//! Background loop: daily full scan, mount checks and activity pruning.

use std::time::Duration;

use chrono::{Local, NaiveDate, Timelike};

use crate::scan;
use crate::state::{Shared, blocking};

const TICK: Duration = Duration::from_secs(30);
const PLEX_SYNC_EVERY: Duration = Duration::from_secs(30 * 60);

pub async fn run(state: Shared) {
    // The service scans at startup, so a scheduled time already past today
    // counts as done.
    let start = Local::now();
    let mut last_scan_day: Option<NaiveDate> = state
        .settings()
        .scan
        .daily_time()
        .filter(|&(h, m)| (start.hour(), start.minute()) >= (h, m))
        .map(|_| start.date_naive());
    let mut last_prune_day: Option<NaiveDate> = None;
    let mut last_summary_check: Option<NaiveDate> = None;
    // The startup scan triggers the first Plex sync.
    let mut last_plex = std::time::Instant::now();
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let now = Local::now();
        let today = now.date_naive();

        // Mount checks: notice drives plugged in or removed between scans.
        if !state.is_scanning() {
            let st = state.clone();
            match blocking(move || check_mounts(&st)).await {
                Ok(true) => {
                    state.watch_restart.notify_one();
                    spawn_scan(&state);
                }
                Ok(false) => {}
                Err(e) => tracing::warn!("mount check failed: {e:#}"),
            }
        }

        if let Some((h, m)) = state.settings().scan.daily_time()
            && now.minute() >= m
            && now.hour() == h
            && last_scan_day != Some(today)
        {
            last_scan_day = Some(today);
            tracing::info!("scheduled full scan");
            spawn_scan(&state);
        }

        if last_plex.elapsed() >= PLEX_SYNC_EVERY {
            last_plex = std::time::Instant::now();
            if state.roles.media && state.settings().plex.enabled {
                let st = state.clone();
                tokio::spawn(async move {
                    let _ = crate::plex::sync(st).await;
                });
            }
        }

        if state.settings().reports.weekly_summary
            && now.hour() >= crate::reports::SUMMARY_HOUR
            && last_summary_check != Some(today)
        {
            last_summary_check = Some(today);
            let st = state.clone();
            if let Err(e) =
                blocking(move || crate::reports::weekly_summary_if_due(&st, today).map(|_| ()))
                    .await
            {
                state.log("error", &format!("weekly summary failed: {e:#}"));
            }
        }

        if last_prune_day != Some(today) {
            last_prune_day = Some(today);
            let keep = i64::from(state.settings().activity.keep_days.max(1));
            let cutoff = (chrono::Utc::now() - chrono::Duration::days(keep))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let st = state.clone();
            if let Err(e) = blocking(move || st.db(|c| c.prune_activity(&cutoff))).await {
                tracing::warn!("activity prune failed: {e:#}");
            }
        }
    }
}

/// Returns true if a drive became mounted (it needs a scan).
fn check_mounts(state: &crate::state::AppState) -> anyhow::Result<bool> {
    let mut newly_mounted = false;
    for (setting, drive) in scan::sync_drives(state)? {
        let was = drive.mounted;
        let root = scan::check_mount(state, &setting, &drive)?;
        if root.is_some() && !was {
            newly_mounted = true;
        }
        if root.is_none() && was {
            state.watch_restart.notify_one();
        }
    }
    Ok(newly_mounted)
}

pub fn spawn_scan(state: &Shared) {
    let st = state.clone();
    tokio::spawn(async move {
        let _ = scan::full_scan(st).await;
    });
}
