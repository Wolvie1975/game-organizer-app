//! Games scanning, user/root resolution, and `GamesScanner`.

pub mod faugus;
pub mod heroic;
pub mod loose;
pub mod roms;
pub mod steam;
pub mod vdf;

use std::path::{Path, PathBuf};

use anyhow::Result;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use mediaorg_core::catalog::{NewGame, NewGameFile};
use mediaorg_core::checks::{BrokenGame, OrphanPrefix, ProblemKind, run_game_checks};
use mediaorg_core::model::GameSource;
use mediaorg_core::{Drive, Scanner};

use crate::state::{AppState, now};

#[derive(Debug, Default)]
pub struct SourceScanResult {
    pub games: Vec<(NewGame, Vec<NewGameFile>)>,
    pub broken: Vec<BrokenGame>,
    pub orphan_prefixes: Vec<OrphanPrefix>,
}

pub struct GamesScanner;

impl Scanner<AppState> for GamesScanner {
    fn name(&self) -> &'static str {
        "games"
    }

    fn scan(&self, ctx: &AppState) -> mediaorg_core::Result<mediaorg_core::ScanOutput> {
        scan_games_blocking(ctx).map_err(|e| mediaorg_core::Error::Scan(format!("{e:#}")))
    }
}

/// Resolve each username in `games.users` to a home directory.
/// If an entry is already an absolute path (used in tests), use it directly.
pub fn resolve_user_homes(users: &[String]) -> Vec<PathBuf> {
    users
        .iter()
        .map(|u| {
            let p = Path::new(u);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                PathBuf::from("/home").join(u)
            }
        })
        .filter(|p| p.is_dir())
        .collect()
}

pub fn expand_roots(roots: &[String], homes: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for r in roots {
        if let Some(rest) = r.strip_prefix("~/") {
            for h in homes {
                out.push(h.join(rest));
            }
        } else if r == "~" {
            out.extend(homes.iter().cloned());
        } else {
            out.push(PathBuf::from(r));
        }
    }
    out
}

pub fn build_ignore(patterns: &[String]) -> Result<GlobSet> {
    let mut b = GlobSetBuilder::new();
    for p in patterns {
        let g = GlobBuilder::new(p)
            .case_insensitive(true)
            .literal_separator(true)
            .build()?;
        b.add(g);
    }
    Ok(b.build()?)
}

fn find_disk_id(path: &str, drives: &[Drive]) -> Option<i64> {
    drives
        .iter()
        .filter(|d| {
            let r = d.root.trim_end_matches('/');
            path == r || path.starts_with(&format!("{r}/")) || r == "/"
        })
        .max_by_key(|d| d.root.len())
        .map(|d| d.id)
}

pub fn scan_games_blocking(state: &AppState) -> Result<mediaorg_core::ScanOutput> {
    let clock = std::time::Instant::now();
    let settings = state.settings();
    let gset = &settings.games;
    let ignore = build_ignore(&gset.ignore)?;
    let homes = resolve_user_homes(&gset.users);
    let rom_roots = expand_roots(&gset.rom_roots, &homes);
    let loose_roots = expand_roots(&gset.loose_roots, &homes);

    let drives = crate::scan::sync_drives(state)?;
    for (setting, drive) in &drives {
        let _ = crate::scan::check_mount(state, setting, drive)?;
        if let Some((total, free)) = crate::platform::space(Path::new(&setting.root)) {
            let _ = state.db(|c| c.set_drive_space(drive.id, total, free));
        }
    }
    let db_drives = state.db(|c| c.drives())?;

    let mut combined = SourceScanResult::default();
    let mut scanned_sources: Vec<GameSource> = Vec::new();

    if gset.steam && !state.is_scan_cancelled() {
        scanned_sources.push(GameSource::Steam);
        for h in &homes {
            if state.is_scan_cancelled() {
                break;
            }
            merge_result(&mut combined, steam::scan_home_until(h, &ignore, &state.scan_cancel));
        }
    }
    if gset.heroic && !state.is_scan_cancelled() {
        scanned_sources.extend([
            GameSource::HeroicEpic,
            GameSource::HeroicGog,
            GameSource::HeroicAmazon,
        ]);
        for h in &homes {
            if state.is_scan_cancelled() {
                break;
            }
            merge_result(&mut combined, heroic::scan_home(h));
        }
    }
    if gset.faugus && !state.is_scan_cancelled() {
        scanned_sources.push(GameSource::Faugus);
        for h in &homes {
            if state.is_scan_cancelled() {
                break;
            }
            merge_result(&mut combined, faugus::scan_home(h));
        }
    }

    // ROMs: only prune unseen ROMs under mounted rom_roots so unmounted external drives keep their rows!
    let mounted_rom_roots: Vec<PathBuf> = rom_roots.iter().filter(|r| r.is_dir()).cloned().collect();
    if !mounted_rom_roots.is_empty() && !state.is_scan_cancelled() {
        merge_result(
            &mut combined,
            roms::scan_roms(&mounted_rom_roots, &homes, gset.retroarch, gset.esde, &ignore),
        );
    }

    // Loose installs: only prune unseen loose games under mounted loose_roots
    let mounted_loose_roots: Vec<PathBuf> =
        loose_roots.iter().filter(|r| r.is_dir()).cloned().collect();
    if !mounted_loose_roots.is_empty() && !state.is_scan_cancelled() {
        merge_result(
            &mut combined,
            loose::scan_loose_roots(&mounted_loose_roots, &ignore),
        );
    }

    if state.is_scan_cancelled() {
        state.log("scan", "games: scan stopped");
        return Ok(mediaorg_core::ScanOutput {
            files: 0,
            added: 0,
            changed: 0,
            removed: 0,
        });
    }

    let seen = now();
    let total_found = combined.games.len();
    let mut removed = 0usize;

    state.db(|c| {
        c.transaction(|c| {
            for (mut game, files) in combined.games {
                game.disk_id = find_disk_id(&game.install_path, &db_drives);
                c.upsert_game(&game, &files, &seen)?;
            }
            for src in &scanned_sources {
                removed += c.remove_unseen_games(*src, &seen)?;
            }
            for root in &mounted_rom_roots {
                removed += c.remove_unseen_games_under(
                    GameSource::Rom,
                    &root.to_string_lossy(),
                    &seen,
                )?;
            }
            for root in &mounted_loose_roots {
                removed += c.remove_unseen_games_under(
                    GameSource::Loose,
                    &root.to_string_lossy(),
                    &seen,
                )?;
            }
            Ok(())
        })
    })?;

    // Run games checks
    let all_games = state.db(|c| c.all_games())?;
    let drafts = run_game_checks(&all_games, &combined.broken, &combined.orphan_prefixes);
    let (added_probs, resolved_probs) =
        state.db(|c| c.replace_problems(&ProblemKind::GAMES, &drafts, &seen))?;
    if added_probs + resolved_probs > 0 {
        state.log(
            "problems",
            &format!(
                "games: {added_probs} new, {resolved_probs} resolved, {} open",
                drafts.len()
            ),
        );
    }

    state.log(
        "scan",
        &format!(
            "games: scanned {total_found} items ({removed} removed) in {:.1} s",
            clock.elapsed().as_secs_f32()
        ),
    );

    Ok(mediaorg_core::ScanOutput {
        files: total_found,
        added: 0,
        changed: 0,
        removed,
    })
}

fn merge_result(dst: &mut SourceScanResult, src: SourceScanResult) {
    dst.games.extend(src.games);
    dst.broken.extend(src.broken);
    dst.orphan_prefixes.extend(src.orphan_prefixes);
}

/// Detect users with launchers in `/home/*` and suggest ROM roots + drives on first start.
pub fn first_start_detection(state: &AppState) -> Result<()> {
    let mut settings = state.settings();
    let mut changed = false;

    if settings.games.users.is_empty() {
        let detected = detect_launcher_users(Path::new("/home"));
        if !detected.is_empty() {
            settings.games.users = detected;
            changed = true;
        }
    }

    if settings.games.rom_roots.is_empty() {
        let mounts = crate::platform::read_mounts();
        for m in &mounts {
            if has_rom_folders(Path::new(&m.mount_point)) {
                settings.games.rom_roots.push(m.mount_point.clone());
                changed = true;
            } else {
                let sub = Path::new(&m.mount_point).join("roms");
                if sub.is_dir() && has_rom_folders(&sub) {
                    settings.games.rom_roots.push(sub.to_string_lossy().into_owned());
                    changed = true;
                }
            }
        }
    }

    if settings.drives.is_empty() {
        let homes = resolve_user_homes(&settings.games.users);
        let rom_roots = expand_roots(&settings.games.rom_roots, &homes);
        let loose_roots = expand_roots(&settings.games.loose_roots, &homes);
        let mut target_paths: Vec<PathBuf> = homes.clone();
        for h in &homes {
            for s in steam::steam_roots(h) {
                target_paths.extend(steam::read_library_folders(&s));
            }
        }
        target_paths.extend(rom_roots);
        target_paths.extend(loose_roots);

        let mounts = crate::platform::read_mounts();
        let game_drives = crate::detect::detect_mounts_for_paths(
            &mounts,
            &target_paths,
            crate::platform::uuid_of_device,
        );
        if !game_drives.is_empty() {
            settings.drives.extend(game_drives);
            changed = true;
        }
    }

    if changed {
        crate::config::save_settings(&state.settings_path, &settings)?;
        state.set_settings(settings.clone());
        state.log(
            "games",
            &format!(
                "detected users: {:?}, rom_roots: {:?}",
                settings.games.users, settings.games.rom_roots
            ),
        );
    }
    Ok(())
}

pub fn detect_game_candidates(
    mounts: &[crate::platform::Mount],
    settings: &mediaorg_api::Settings,
    uuid_of: impl Fn(&str) -> Option<String>,
) -> Vec<mediaorg_api::DriveCandidate> {
    let mut users = settings.games.users.clone();
    if users.is_empty() {
        users = detect_launcher_users(Path::new("/home"));
    }
    let homes = resolve_user_homes(&users);
    let mut target_paths: Vec<PathBuf> = homes.clone();
    for h in &homes {
        for s in steam::steam_roots(h) {
            target_paths.extend(steam::read_library_folders(&s));
        }
    }
    target_paths.extend(expand_roots(&settings.games.rom_roots, &homes));
    target_paths.extend(expand_roots(&settings.games.loose_roots, &homes));

    let mut drives = crate::detect::detect_mounts_for_paths(mounts, &target_paths, &uuid_of);
    // Also include any mounted non-system data drives (e.g. external /run/media or /mnt drives).
    for m in crate::detect::candidate_mounts(mounts) {
        if !drives.iter().any(|d| d.root == m.mount_point) {
            let label = Path::new(&m.mount_point)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("drive")
                .to_string();
            drives.push(mediaorg_api::settings::DriveSetting {
                label,
                root: m.mount_point.clone(),
                uuid: uuid_of(&m.source),
                role: mediaorg_api::DriveRole::Mixed,
                removable: m.mount_point.starts_with("/run/media/"),
            });
        }
    }

    drives
        .into_iter()
        .map(|d| {
            let fstype = mounts
                .iter()
                .find(|m| m.mount_point == d.root)
                .map(|m| m.fstype.clone())
                .unwrap_or_default();
            let known_label = settings
                .drives
                .iter()
                .find(|k| (d.uuid.is_some() && k.uuid == d.uuid) || k.root == d.root)
                .map(|k| k.label.clone());
            mediaorg_api::DriveCandidate {
                root: d.root,
                uuid: d.uuid,
                fstype,
                suggested_role: d.role,
                movie_dirs: Vec::new(),
                tv_dirs: Vec::new(),
                video_files_sampled: 0,
                known_label,
            }
        })
        .collect()
}

pub fn detect_launcher_users(home_root: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(home_root) else {
        return Vec::new();
    };
    let mut users = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        if !steam::steam_roots(&p).is_empty()
            || !heroic::heroic_roots(&p).is_empty()
            || !faugus::faugus_roots(&p).is_empty()
        {
            users.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    users.sort();
    users
}

fn has_rom_folders(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let count = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter(|e| mediaorg_core::games::is_known_system_folder(&e.file_name().to_string_lossy()))
        .count();
    count >= 2
}
