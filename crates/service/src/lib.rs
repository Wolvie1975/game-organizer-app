//! `mediaorgd` internals, as a library so integration tests can run the
//! service in-process.

pub mod api;
pub mod config;
pub mod detect;
pub mod games;
pub mod platform;
pub mod plex;
pub mod reports;
pub mod scan;
pub mod schedule;
pub mod state;
pub mod watch;

use anyhow::Result;
pub use state::{AppState, Shared};

/// First start: with no drives configured, detect them and save the result.
pub fn first_start_detection(state: &AppState) -> Result<()> {
    if state.roles.games {
        games::first_start_detection(state)?;
    }
    if !state.roles.media {
        return Ok(());
    }
    let mut settings = state.settings();
    if !settings.drives.is_empty() {
        return Ok(());
    }
    let found = detect::detect(
        &platform::read_mounts(),
        &settings,
        platform::uuid_of_device,
    );
    let added = detect::add_candidates(&mut settings, &found);
    config::save_settings(&state.settings_path, &settings)?;
    state.set_settings(settings.clone());
    if added.is_empty() {
        state.log("drive", "no media drives detected; add them in Settings");
    } else {
        let list: Vec<String> = settings
            .drives
            .iter()
            .map(|d| format!("{} ({}, {})", d.label, d.root, d.role))
            .collect();
        state.log("drive", &format!("detected drives: {}", list.join("; ")));
    }
    Ok(())
}
