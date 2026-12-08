//! ROM roots, RetroArch playlists (.lpl), and ES-DE gamelists (gamelist.xml).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use globset::GlobSet;
use mediaorg_core::catalog::{NewGame, NewGameFile};
use mediaorg_core::checks::BrokenGame;
use mediaorg_core::games::{parse_rom_name, system_from_extension, system_from_folder};
use mediaorg_core::model::{GameKind, GameSource};
use mediaorg_core::normalize;
use serde_json::Value;

use super::SourceScanResult;
use super::steam::dir_size;

const ROM_EXTS: &[&str] = &[
    "nes", "sfc", "smc", "z64", "n64", "v64", "gb", "gbc", "gba", "nds", "3ds", "cia", "cci",
    "cxi", "rvz", "wbfs", "gcz", "ciso", "wia", "gcm", "md", "gen", "smd", "iso", "chd", "cso",
    "pkg", "cue", "bin", "gdi", "m3u", "zip", "7z",
];

#[derive(Debug, Clone)]
pub struct RetroArchMeta {
    pub path: String,
    pub label: Option<String>,
    pub core_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EsdeMeta {
    pub path: String,
    pub name: Option<String>,
    pub playcount: Option<i64>,
    pub lastplayed: Option<i64>,
}

pub fn scan_roms(
    rom_roots: &[PathBuf],
    homes: &[PathBuf],
    retroarch_enabled: bool,
    esde_enabled: bool,
    ignore: &GlobSet,
) -> SourceScanResult {
    let mut out = SourceScanResult::default();
    let mut path_to_idx: HashMap<String, usize> = HashMap::new();

    for root in rom_roots {
        if !root.is_dir() {
            continue;
        }
        let Ok(top) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in top.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if ignore.is_match(&name) {
                continue;
            }
            if p.is_dir() {
                let sys = system_from_folder(&name).unwrap_or("unknown");
                walk_system_dir(&p, sys, ignore, &mut out, &mut path_to_idx);
            } else if p.is_file() && is_rom_file(&p) {
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                let sys = system_from_extension(ext).unwrap_or("unknown");
                push_single_rom(&p, sys, &mut out, &mut path_to_idx);
            }
        }
    }

    if retroarch_enabled {
        for home in homes {
            for meta in read_retroarch_playlists(home) {
                if let Some(&idx) = path_to_idx.get(&meta.path) {
                    let g = &mut out.games[idx].0;
                    if let Some(label) = meta.label
                        && !label.is_empty()
                    {
                        g.title = label;
                        g.title_key = normalize::title_key(&g.title);
                    }
                    if meta.core_name.is_some() {
                        g.runner = meta.core_name;
                    }
                } else if !Path::new(&meta.path).exists() {
                    let title = meta.label.unwrap_or_else(|| {
                        Path::new(&meta.path)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Unknown")
                            .to_string()
                    });
                    out.broken.push(BrokenGame {
                        source: "RetroArch".into(),
                        title_key: normalize::title_key(&title),
                        title,
                        install_path: meta.path,
                    });
                }
            }
        }
    }

    if esde_enabled {
        for home in homes {
            for meta in read_esde_gamelists(home, rom_roots) {
                if let Some(&idx) = path_to_idx.get(&meta.path) {
                    let g = &mut out.games[idx].0;
                    if let Some(name) = meta.name
                        && !name.is_empty()
                    {
                        g.title = name;
                        g.title_key = normalize::title_key(&g.title);
                    }
                    if meta.lastplayed.is_some() {
                        g.last_played = meta.lastplayed;
                    }
                    if let Some(pc) = meta.playcount
                        && g.playtime_min.is_none()
                    {
                        g.playtime_min = Some(pc);
                    }
                } else if !Path::new(&meta.path).exists() {
                    let title = meta.name.unwrap_or_else(|| {
                        Path::new(&meta.path)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Unknown")
                            .to_string()
                    });
                    out.broken.push(BrokenGame {
                        source: "ES-DE".into(),
                        title_key: normalize::title_key(&title),
                        title,
                        install_path: meta.path,
                    });
                }
            }
        }
    }

    out
}

fn walk_system_dir(
    dir: &Path,
    system: &str,
    ignore: &GlobSet,
    out: &mut SourceScanResult,
    path_to_idx: &mut HashMap<String, usize>,
) {
    // Extracted disc/game folders: PS3 JB (PS3_GAME/PARAM.SFO) or Xbox 360 (default.xex)
    if is_extracted_game_folder(dir) {
        let folder_name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown");
        let parsed = parse_rom_name(folder_name);
        let size = dir_size(dir);
        let abs = dir.to_string_lossy().into_owned();
        let idx = out.games.len();
        path_to_idx.insert(abs.clone(), idx);
        out.games.push((
            NewGame {
                source: GameSource::Rom,
                source_id: abs.clone(),
                title: parsed.title,
                title_key: parsed.title_key,
                kind: GameKind::Emulated,
                system: Some(system.to_string()),
                region: parsed.region,
                platform: None,
                runner: None,
                install_path: abs,
                prefix_path: None,
                size_bytes: Some(size),
                disk_id: None,
                playtime_min: None,
                last_played: None,
                cover_path: None,
            },
            Vec::new(),
        ));
        return;
    }

    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if ignore.is_match(&name) {
            continue;
        }
        if p.is_dir() {
            subdirs.push(p);
        } else if p.is_file() && is_rom_file(&p) {
            files.push(p);
        }
    }

    files.sort();
    group_folder_roms(dir, &files, system, out, path_to_idx);

    for sub in subdirs {
        walk_system_dir(&sub, system, ignore, out, path_to_idx);
    }
}

fn is_extracted_game_folder(dir: &Path) -> bool {
    dir.join("PS3_GAME/PARAM.SFO").is_file() || dir.join("default.xex").is_file()
}

fn is_rom_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    ROM_EXTS.contains(&lower.as_str())
}

fn group_folder_roms(
    dir: &Path,
    files: &[PathBuf],
    system: &str,
    out: &mut SourceScanResult,
    path_to_idx: &mut HashMap<String, usize>,
) {
    let mut consumed: HashSet<PathBuf> = HashSet::new();

    // 1. .m3u playlists consume their referenced files
    for f in files {
        if ext_lower(f) == "m3u"
            && let Ok(text) = std::fs::read_to_string(f)
        {
            consumed.insert(f.clone());
            let mut set_files = vec![new_game_file(f)];
            for line in text.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                let target = dir.join(t);
                if target.is_file() {
                    consumed.insert(target.clone());
                    set_files.push(new_game_file(&target));
                }
            }
            push_rom_set(f, set_files, system, out, path_to_idx);
        }
    }

    // 2. .cue and .gdi sheets consume their referenced/sibling .bin/.raw/.iso tracks
    for f in files {
        if consumed.contains(f) {
            continue;
        }
        let ext = ext_lower(f);
        if ext == "cue" || ext == "gdi" {
            consumed.insert(f.clone());
            let mut set_files = vec![new_game_file(f)];
            if let Ok(text) = std::fs::read_to_string(f) {
                for cand in extract_sheet_refs(&text, &ext) {
                    let target = dir.join(&cand);
                    if target.is_file() && !consumed.contains(&target) {
                        consumed.insert(target.clone());
                        set_files.push(new_game_file(&target));
                    }
                }
            }
            // Fallback: any .bin sharing the exact stem (e.g. Game.cue + Game.bin)
            let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            for other in files {
                if !consumed.contains(other)
                    && ext_lower(other) == "bin"
                    && other.file_stem().and_then(|s| s.to_str()) == Some(stem)
                {
                    consumed.insert(other.clone());
                    set_files.push(new_game_file(other));
                }
            }
            push_rom_set(f, set_files, system, out, path_to_idx);
        }
    }

    // 3. (Disc N) siblings in the same folder
    let mut disc_groups: BTreeMap<(String, Option<String>), Vec<PathBuf>> = BTreeMap::new();
    let mut singles = Vec::new();
    for f in files {
        if consumed.contains(f) {
            continue;
        }
        let fname = f.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let parsed = parse_rom_name(fname);
        if parsed.disc.is_some() {
            disc_groups
                .entry((parsed.title_key, parsed.region))
                .or_default()
                .push(f.clone());
        } else {
            singles.push(f.clone());
        }
    }

    for (_k, group) in disc_groups {
        if let Some(first) = group.first() {
            let set_files: Vec<NewGameFile> = group.iter().map(|p| new_game_file(p)).collect();
            push_rom_set(first, set_files, system, out, path_to_idx);
        }
    }

    // 4. Remaining single ROMs
    for f in singles {
        push_single_rom(&f, system, out, path_to_idx);
    }
}

fn push_single_rom(
    path: &Path,
    system: &str,
    out: &mut SourceScanResult,
    path_to_idx: &mut HashMap<String, usize>,
) {
    let gf = new_game_file(path);
    push_rom_set(path, vec![gf], system, out, path_to_idx);
}

fn push_rom_set(
    main_path: &Path,
    files: Vec<NewGameFile>,
    system: &str,
    out: &mut SourceScanResult,
    path_to_idx: &mut HashMap<String, usize>,
) {
    let fname = main_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown");
    let parsed = parse_rom_name(fname);
    let total_size: i64 = files.iter().filter_map(|f| f.size_bytes).sum();
    let abs = main_path.to_string_lossy().into_owned();
    let idx = out.games.len();
    path_to_idx.insert(abs.clone(), idx);
    for f in &files {
        path_to_idx.entry(f.abs_path.clone()).or_insert(idx);
    }
    out.games.push((
        NewGame {
            source: GameSource::Rom,
            source_id: abs.clone(),
            title: parsed.title,
            title_key: parsed.title_key,
            kind: GameKind::Emulated,
            system: Some(system.to_string()),
            region: parsed.region,
            platform: None,
            runner: None,
            install_path: abs,
            prefix_path: None,
            size_bytes: Some(total_size),
            disk_id: None,
            playtime_min: None,
            last_played: None,
            cover_path: None,
        },
        files,
    ));
}

fn new_game_file(path: &Path) -> NewGameFile {
    let size_bytes = std::fs::metadata(path).ok().map(|m| m.len() as i64);
    NewGameFile {
        abs_path: path.to_string_lossy().into_owned(),
        size_bytes,
    }
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

fn extract_sheet_refs(text: &str, ext: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if ext == "cue" {
            if let Some(rest) = t.strip_prefix("FILE ").or_else(|| t.strip_prefix("file ")) {
                if let Some(q1) = rest.find('"')
                    && let Some(q2) = rest[q1 + 1..].find('"')
                {
                    out.push(rest[q1 + 1..q1 + 1 + q2].to_string());
                } else if let Some(tok) = rest.split_whitespace().next() {
                    out.push(tok.to_string());
                }
            }
        } else if ext == "gdi" {
            // GDI track lines: `<num> <offset> <type> <sector> <filename> <offset>`
            if let Some(q1) = t.find('"')
                && let Some(q2) = t[q1 + 1..].find('"')
            {
                out.push(t[q1 + 1..q1 + 1 + q2].to_string());
            } else {
                let parts: Vec<&str> = t.split_whitespace().collect();
                if parts.len() >= 5 {
                    out.push(parts[4].to_string());
                }
            }
        }
    }
    out
}

pub fn retroarch_playlist_dirs(home: &Path) -> Vec<PathBuf> {
    [
        home.join(".config/retroarch/playlists"),
        home.join(".var/app/org.libretro.RetroArch/config/retroarch/playlists"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

fn read_retroarch_playlists(home: &Path) -> Vec<RetroArchMeta> {
    let mut out = Vec::new();
    for dir in retroarch_playlist_dirs(home) {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if ext_lower(&p) != "lpl" {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let Some(items) = json.get("items").and_then(|v| v.as_array()) else {
                continue;
            };
            for item in items {
                let Some(path) = item.get("path").and_then(|v| v.as_str()) else {
                    continue;
                };
                // Archive entries in RetroArch can look like `/path/game.zip#inner.sfc`
                let clean_path = path.split('#').next().unwrap_or(path).to_string();
                let label = item
                    .get("label")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let core_name = item
                    .get("core_name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "DETECT")
                    .map(str::to_string);
                out.push(RetroArchMeta {
                    path: clean_path,
                    label,
                    core_name,
                });
            }
        }
    }
    out
}

pub fn esde_gamelist_dirs(home: &Path) -> Vec<PathBuf> {
    [
        home.join("ES-DE/gamelists"),
        home.join(".emulationstation/gamelists"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

fn read_esde_gamelists(home: &Path, rom_roots: &[PathBuf]) -> Vec<EsdeMeta> {
    let mut out = Vec::new();
    for base in esde_gamelist_dirs(home) {
        let Ok(rd) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in rd.flatten() {
            let sys_dir = entry.path();
            if !sys_dir.is_dir() {
                continue;
            }
            let sys_name = entry.file_name().to_string_lossy().to_string();
            let xml_path = sys_dir.join("gamelist.xml");
            let Ok(text) = std::fs::read_to_string(&xml_path) else {
                continue;
            };
            for block in xml_blocks(&text, "game") {
                let Some(raw_path) = xml_tag(block, "path") else {
                    continue;
                };
                let resolved = resolve_esde_path(&raw_path, &sys_name, rom_roots);
                let name = xml_tag(block, "name");
                let playcount = xml_tag(block, "playcount").and_then(|s| s.parse::<i64>().ok());
                let lastplayed = xml_tag(block, "lastplayed")
                    .as_deref()
                    .and_then(parse_esde_timestamp);
                out.push(EsdeMeta {
                    path: resolved,
                    name,
                    playcount,
                    lastplayed,
                });
            }
        }
    }
    out
}

fn xml_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start..];
        let Some(gt) = after_open.find('>') else {
            break;
        };
        let body = &after_open[gt + 1..];
        let Some(end) = body.find(&close) else {
            break;
        };
        out.push(&body[..end]);
        rest = &body[end + close.len()..];
    }
    out
}

fn xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    let raw = block[start..end].trim();
    if raw.is_empty() {
        return None;
    }
    Some(
        raw.replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'"),
    )
}

fn resolve_esde_path(raw: &str, sys_name: &str, rom_roots: &[PathBuf]) -> String {
    if raw.starts_with('/') {
        return raw.to_string();
    }
    let rel = raw.strip_prefix("./").unwrap_or(raw);
    for root in rom_roots {
        let cand = root.join(sys_name).join(rel);
        if cand.exists() {
            return cand.to_string_lossy().into_owned();
        }
    }
    if let Some(first) = rom_roots.first() {
        return first.join(sys_name).join(rel).to_string_lossy().into_owned();
    }
    raw.to_string()
}

/// ES-DE timestamps look like `20251101T143000`.
fn parse_esde_timestamp(s: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%S")
        .ok()
        .map(|dt| dt.and_utc().timestamp())
}
