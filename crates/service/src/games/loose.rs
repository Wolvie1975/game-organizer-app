//! Loose PC game installs (folders with an ELF executable, .AppImage, or start.sh).

use std::io::Read;
use std::path::{Path, PathBuf};

use globset::GlobSet;
use mediaorg_core::catalog::NewGame;
use mediaorg_core::model::{GameKind, GameSource};
use mediaorg_core::normalize;

use super::SourceScanResult;
use super::steam::dir_size;

pub fn scan_loose_roots(roots: &[PathBuf], ignore: &GlobSet) -> SourceScanResult {
    let mut out = SourceScanResult::default();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if ignore.is_match(&name) {
                continue;
            }
            if has_game_entrypoint(&p) {
                let abs = p.to_string_lossy().into_owned();
                let title_key = normalize::title_key(&name);
                out.games.push((
                    NewGame {
                        source: GameSource::Loose,
                        source_id: abs.clone(),
                        title: name,
                        title_key,
                        kind: GameKind::Pc,
                        system: Some("pc".into()),
                        region: None,
                        platform: Some("linux".into()),
                        runner: Some("native".into()),
                        install_path: abs,
                        prefix_path: None,
                        size_bytes: Some(dir_size(&p)),
                        disk_id: None,
                        playtime_min: None,
                        last_played: None,
                        cover_path: None,
                    },
                    Vec::new(),
                ));
            }
        }
    }
    out
}

fn has_game_entrypoint(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname == "start.sh" || fname.to_ascii_lowercase().ends_with(".appimage") {
            return true;
        }
        if is_elf_file(&p) {
            return true;
        }
    }
    false
}

fn is_elf_file(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && magic == *b"\x7fELF"
}
