//! Faugus Launcher (native & Flatpak) scanner: games.json, icons, and ~/Faugus prefixes.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use mediaorg_core::catalog::NewGame;
use mediaorg_core::checks::{BrokenGame, OrphanPrefix};
use mediaorg_core::model::{GameKind, GameSource};
use mediaorg_core::normalize;
use serde_json::Value;

use super::{SourceScanResult, steam::dir_size};

pub fn faugus_roots(home: &Path) -> Vec<PathBuf> {
    [
        home.join(".config/faugus-launcher"),
        home.join(".var/app/io.github.Faugus.faugus-launcher/config/faugus-launcher"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

pub fn scan_home(home: &Path) -> SourceScanResult {
    let mut out = SourceScanResult::default();
    let mut used_prefixes: HashSet<PathBuf> = HashSet::new();

    for root in faugus_roots(home) {
        let games_json = root.join("games.json");
        let Ok(text) = std::fs::read_to_string(&games_json) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&text) else {
            continue;
        };

        for (slug, entry) in extract_entries(&json) {
            let title = str_field(&entry, &["title", "name", "game"]).unwrap_or_else(|| slug.clone());
            let title_key = normalize::title_key(&title);
            let raw_path = str_field(&entry, &["path", "game_path", "exe", "executable", "launch"]);
            let Some(install_path) = raw_path else {
                continue;
            };

            let prefix = str_field(&entry, &["prefix", "wineprefix", "wine_prefix"])
                .map(|p| expand_tilde(&p, home))
                .unwrap_or_else(|| home.join("Faugus").join(&slug));
            used_prefixes.insert(prefix.clone());

            let install_p = Path::new(&install_path);
            if !install_p.exists() {
                out.broken.push(BrokenGame {
                    source: "Faugus".into(),
                    title,
                    title_key,
                    install_path,
                });
                continue;
            }

            let size_dir = if install_p.is_file() {
                install_p.parent().unwrap_or(install_p)
            } else {
                install_p
            };
            let size_bytes = Some(dir_size(size_dir)).filter(|&n| n > 0);
            let runner = str_field(&entry, &["runner", "proton", "proton_version"])
                .or_else(|| Some("proton".into()));
            let cover_path = find_icon(&root, &slug, &title);

            out.games.push((
                NewGame {
                    source: GameSource::Faugus,
                    source_id: slug,
                    title,
                    title_key,
                    kind: GameKind::Pc,
                    system: Some("pc".into()),
                    region: None,
                    platform: Some("windows".into()),
                    runner,
                    install_path,
                    prefix_path: prefix.exists().then(|| prefix.to_string_lossy().into_owned()),
                    size_bytes,
                    disk_id: None,
                    playtime_min: None,
                    last_played: None,
                    cover_path,
                },
                Vec::new(),
            ));
        }
    }

    // Check ~/Faugus/* for unused prefixes
    let faugus_prefix_root = home.join("Faugus");
    if faugus_prefix_root.is_dir()
        && let Ok(rd) = std::fs::read_dir(&faugus_prefix_root)
    {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() && !used_prefixes.contains(&p) {
                out.orphan_prefixes.push(OrphanPrefix {
                    source: "Faugus".into(),
                    prefix_path: p.to_string_lossy().into_owned(),
                    size_bytes: dir_size(&p),
                });
            }
        }
    }

    out
}

fn extract_entries(json: &Value) -> Vec<(String, Value)> {
    match json {
        Value::Object(map) => map
            .iter()
            .filter_map(|(k, v)| v.is_object().then(|| (k.clone(), v.clone())))
            .collect(),
        Value::Array(arr) => arr
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                if !v.is_object() {
                    return None;
                }
                let slug = str_field(v, &["slug", "id", "title", "name"])
                    .unwrap_or_else(|| format!("game-{i}"));
                Some((slug, v.clone()))
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn str_field(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

fn find_icon(root: &Path, slug: &str, title: &str) -> Option<String> {
    let icons = root.join("icons");
    if !icons.is_dir() {
        return None;
    }
    let s_low = slug.to_ascii_lowercase();
    let t_low = title.to_ascii_lowercase();
    let Ok(rd) = std::fs::read_dir(&icons) else {
        return None;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let stem = p
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem == s_low || stem == t_low {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}
