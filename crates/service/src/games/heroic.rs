//! Heroic Games Launcher (native & Flatpak) scanner: Epic (Legendary),
//! GOG, and Amazon (Nile) installed.json, GamesConfig prefixes, and images-cache.

use std::path::{Path, PathBuf};

use mediaorg_core::catalog::NewGame;
use mediaorg_core::checks::BrokenGame;
use mediaorg_core::model::{GameKind, GameSource};
use mediaorg_core::normalize;
use serde_json::Value;

use super::SourceScanResult;

/// Store manifest paths relative to Heroic's config directory.
const HEROIC_STORES: &[(GameSource, &str)] = &[
    (GameSource::HeroicEpic, "legendaryConfig/legendary/installed.json"),
    (GameSource::HeroicGog, "gog_store/installed.json"),
    (GameSource::HeroicAmazon, "nile_config/nile/installed.json"),
];

pub fn heroic_roots(home: &Path) -> Vec<PathBuf> {
    [
        home.join(".config/heroic"),
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

pub fn scan_home(home: &Path) -> SourceScanResult {
    let mut out = SourceScanResult::default();
    for root in heroic_roots(home) {
        scan_heroic_root(&root, &mut out);
    }
    out
}

fn scan_heroic_root(root: &Path, out: &mut SourceScanResult) {
    for &(source, rel_manifest) in HEROIC_STORES {
        let path = root.join(rel_manifest);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        for (app_name, entry) in extract_entries(&json) {
            let Some(install_path) = str_field(&entry, &["install_path", "installPath"]) else {
                continue;
            };
            let title = str_field(&entry, &["title", "app_title"])
                .unwrap_or_else(|| app_name.clone());
            let title_key = normalize::title_key(&title);

            if !Path::new(&install_path).exists() {
                out.broken.push(BrokenGame {
                    source: source.label().into(),
                    title,
                    title_key,
                    install_path,
                });
                continue;
            }

            let size_bytes = entry
                .get("install_size")
                .or_else(|| entry.get("installSize"))
                .and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                })
                .filter(|&n| n > 0);

            let platform_raw = str_field(&entry, &["platform"]).map(|s| s.to_ascii_lowercase());
            let platform = match platform_raw.as_deref() {
                Some("linux") => Some("linux".to_string()),
                Some("windows") | Some("win32") => Some("windows".to_string()),
                _ => None,
            };

            let (prefix_path, runner) = read_games_config(root, &app_name, platform.as_deref());
            let cover_path = find_cover(root, &app_name);

            out.games.push((
                NewGame {
                    source,
                    source_id: app_name,
                    title,
                    title_key,
                    kind: GameKind::Pc,
                    system: Some("pc".into()),
                    region: None,
                    platform,
                    runner,
                    install_path,
                    prefix_path,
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
}

fn extract_entries(json: &Value) -> Vec<(String, Value)> {
    match json {
        Value::Object(map) => {
            // Either `{ "<appName>": { ... } }` (Legendary) or `{ "installed": [ ... ] }` (GOG/Nile)
            if let Some(arr) = map.get("installed").and_then(|v| v.as_array()) {
                return arr
                    .iter()
                    .filter_map(|item| {
                        let id = str_field(item, &["appName", "app_name", "id"])?;
                        Some((id, item.clone()))
                    })
                    .collect();
            }
            map.iter()
                .filter_map(|(k, v)| {
                    if v.is_object() {
                        Some((k.clone(), v.clone()))
                    } else {
                        None
                    }
                })
                .collect()
        }
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| {
                let id = str_field(item, &["appName", "app_name", "id"])?;
                Some((id, item.clone()))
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

fn read_games_config(
    root: &Path,
    app_name: &str,
    platform: Option<&str>,
) -> (Option<String>, Option<String>) {
    let cfg_path = root.join("GamesConfig").join(format!("{app_name}.json"));
    let Ok(text) = std::fs::read_to_string(&cfg_path) else {
        let runner = match platform {
            Some("linux") => Some("native".into()),
            Some("windows") => Some("wine".into()),
            _ => None,
        };
        return (None, runner);
    };
    let Ok(json) = serde_json::from_str::<Value>(&text) else {
        return (None, None);
    };
    let obj = json.get(app_name).unwrap_or(&json);
    let prefix = str_field(obj, &["winePrefix", "wine_prefix"]);
    let runner = obj
        .get("wineVersion")
        .and_then(|w| str_field(w, &["type", "name"]))
        .or_else(|| match platform {
            Some("linux") => Some("native".into()),
            Some("windows") => Some("wine".into()),
            _ => None,
        });
    (prefix, runner)
}

fn find_cover(root: &Path, app_name: &str) -> Option<String> {
    let cache = root.join("images-cache");
    if !cache.is_dir() {
        return None;
    }
    let Ok(rd) = std::fs::read_dir(&cache) else {
        return None;
    };
    let needle = app_name.to_ascii_lowercase();
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if fname.contains(&needle)
            && (fname.ends_with(".jpg")
                || fname.ends_with(".jpeg")
                || fname.ends_with(".png")
                || fname.ends_with(".webp"))
        {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}
