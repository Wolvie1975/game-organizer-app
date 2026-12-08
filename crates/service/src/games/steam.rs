//! Steam (native & Flatpak) scanner: libraryfolders.vdf, appmanifest_*.acf,
//! compatdata Proton prefixes, localconfig.vdf playtime, and librarycache covers.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use globset::GlobSet;
use mediaorg_core::catalog::NewGame;
use mediaorg_core::checks::{BrokenGame, OrphanPrefix};
use mediaorg_core::model::{GameKind, GameSource};
use mediaorg_core::normalize;
use walkdir::WalkDir;

use super::{SourceScanResult, vdf};

pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    [
        home.join(".local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

use std::sync::atomic::{AtomicBool, Ordering};

pub fn scan_home(home: &Path, ignore: &GlobSet) -> SourceScanResult {
    scan_home_until(home, ignore, &AtomicBool::new(false))
}

pub fn scan_home_until(home: &Path, ignore: &GlobSet, cancel: &AtomicBool) -> SourceScanResult {
    let mut out = SourceScanResult::default();
    for steam_dir in steam_roots(home) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        scan_steam_root(&steam_dir, ignore, cancel, &mut out);
    }
    out
}

fn scan_steam_root(
    steam_dir: &Path,
    ignore: &GlobSet,
    cancel: &AtomicBool,
    out: &mut SourceScanResult,
) {
    let playtime = read_localconfig_playtime(steam_dir);
    let mut libraries = read_library_folders(steam_dir);
    if !libraries.iter().any(|p| p == steam_dir) {
        libraries.insert(0, steam_dir.to_path_buf());
    }

    let mut installed_appids: HashSet<String> = HashSet::new();
    let mut compat_dirs: Vec<PathBuf> = Vec::new();

    for lib in &libraries {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let steamapps = lib.join("steamapps");
        if !steamapps.is_dir() {
            continue;
        }
        let compatdata = steamapps.join("compatdata");
        if compatdata.is_dir() {
            compat_dirs.push(compatdata.clone());
        }

        let Ok(rd) = std::fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in rd.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let fname = entry.file_name();
            let fname = fname.to_string_lossy();
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let Some(root) = vdf::parse(&text) else {
                continue;
            };
            let Some(app) = root.get("AppState") else {
                continue;
            };
            let Some(appid) = app.get_str("appid").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(name) = app.get_str("name").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(installdir) = app
                .get_str("installdir")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };

            installed_appids.insert(appid.to_string());

            if is_steam_tool(name, installdir, ignore) {
                continue;
            }

            let install_path = steamapps.join("common").join(installdir);
            let title_key = normalize::title_key(name);
            if !install_path.exists() {
                out.broken.push(BrokenGame {
                    source: "Steam".into(),
                    title: name.to_string(),
                    title_key,
                    install_path: install_path.to_string_lossy().into_owned(),
                });
                continue;
            }

            let prefix = compatdata.join(appid);
            let (prefix_path, platform, runner) = if prefix.is_dir() {
                (
                    Some(prefix.to_string_lossy().into_owned()),
                    Some("windows".into()),
                    Some("proton".into()),
                )
            } else {
                (None, Some("linux".into()), Some("native".into()))
            };

            let size_bytes = app
                .get_str("SizeOnDisk")
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|&n| n > 0);
            let (playtime_min, last_played) = playtime
                .get(appid)
                .copied()
                .unwrap_or((None, None));
            let cover_path = find_cover(steam_dir, appid);

            out.games.push((
                NewGame {
                    source: GameSource::Steam,
                    source_id: appid.to_string(),
                    title: name.to_string(),
                    title_key,
                    kind: GameKind::Pc,
                    system: Some("pc".into()),
                    region: None,
                    platform,
                    runner,
                    install_path: install_path.to_string_lossy().into_owned(),
                    prefix_path,
                    size_bytes,
                    disk_id: None,
                    playtime_min,
                    last_played,
                    cover_path,
                },
                Vec::new(),
            ));
        }
    }

    // Check for orphan Proton prefixes in compatdata/<appid>
    for compat in compat_dirs {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(rd) = std::fs::read_dir(&compat) else {
            continue;
        };
        for entry in rd.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let appid = entry.file_name().to_string_lossy().to_string();
            if appid == "0" || !appid.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if !installed_appids.contains(&appid) {
                let Some(size_bytes) = dir_size_until(&p, cancel) else {
                    return;
                };
                out.orphan_prefixes.push(OrphanPrefix {
                    source: "Steam".into(),
                    prefix_path: p.to_string_lossy().into_owned(),
                    size_bytes,
                });
            }
        }
    }
}

fn is_steam_tool(name: &str, installdir: &str, ignore: &GlobSet) -> bool {
    let n = name.to_ascii_lowercase();
    if n.starts_with("proton ")
        || n == "proton"
        || n.starts_with("steam linux runtime")
        || n.contains("steamworks common redistributables")
    {
        return true;
    }
    ignore.is_match(name) || ignore.is_match(installdir)
}

pub fn read_library_folders(steam_dir: &Path) -> Vec<PathBuf> {
    let path = steam_dir.join("steamapps/libraryfolders.vdf");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Some(root) = vdf::parse(&text) else {
        return Vec::new();
    };
    let Some(folders) = root.get("libraryfolders").and_then(|v| v.as_map()) else {
        return Vec::new();
    };
    let mut libs = Vec::new();
    for val in folders.values() {
        if let Some(p) = val.get_str("path") {
            libs.push(PathBuf::from(p));
        } else if let Some(p) = val.as_str()
            && p.starts_with('/')
        {
            libs.push(PathBuf::from(p));
        }
    }
    libs
}

fn read_localconfig_playtime(steam_dir: &Path) -> HashMap<String, (Option<i64>, Option<i64>)> {
    let mut map = HashMap::new();
    let userdata = steam_dir.join("userdata");
    let Ok(rd) = std::fs::read_dir(&userdata) else {
        return map;
    };
    for entry in rd.flatten() {
        let cfg = entry.path().join("config/localconfig.vdf");
        let Ok(text) = std::fs::read_to_string(&cfg) else {
            continue;
        };
        let Some(root) = vdf::parse(&text) else {
            continue;
        };
        let Some(apps) = root
            .get("UserLocalConfigStore")
            .and_then(|v| v.get("Software"))
            .and_then(|v| v.get("Valve"))
            .and_then(|v| v.get("Steam"))
            .and_then(|v| v.get("apps"))
            .and_then(|v| v.as_map())
        else {
            continue;
        };
        for (appid, val) in apps {
            let playtime = val
                .get_str("Playtime")
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|&n| n > 0);
            let last_played = val
                .get_str("LastPlayed")
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|&n| n > 0);
            if playtime.is_some() || last_played.is_some() {
                map.insert(appid.clone(), (playtime, last_played));
            }
        }
    }
    map
}

fn find_cover(steam_dir: &Path, appid: &str) -> Option<String> {
    let cache = steam_dir.join("appcache/librarycache");
    if !cache.is_dir() {
        return None;
    }
    for name in [
        format!("{appid}_library_600x900.jpg"),
        format!("{appid}_library_capsule.jpg"),
        format!("{appid}_header.jpg"),
        format!("{appid}_library_600x900.png"),
    ] {
        let p = cache.join(&name);
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    // Newer Steam builds place assets under appcache/librarycache/<appid>/<hash>/
    let sub = cache.join(appid);
    if sub.is_dir() {
        for entry in WalkDir::new(&sub).max_depth(3).into_iter().flatten() {
            if entry.file_type().is_file() {
                let name = entry.file_name().to_string_lossy();
                if (name.ends_with(".jpg") || name.ends_with(".png"))
                    && (name.contains("library") || name.contains("capsule") || name.contains("header"))
                {
                    return Some(entry.path().to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

pub fn dir_size(path: &Path) -> i64 {
    dir_size_until(path, &AtomicBool::new(false)).unwrap_or(0)
}

pub fn dir_size_until(path: &Path, cancel: &AtomicBool) -> Option<i64> {
    let mut total: i64 = 0;
    for entry in WalkDir::new(path).into_iter().flatten() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if entry.file_type().is_file()
            && let Ok(m) = entry.metadata()
        {
            total += m.len() as i64;
        }
    }
    Some(total)
}
