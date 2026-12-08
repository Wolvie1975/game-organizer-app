//! System detection and ROM filename / region parsing.

use std::sync::LazyLock;

use regex::Regex;

use crate::normalize;

pub struct SystemSpec {
    pub slug: &'static str,
    pub label: &'static str,
    pub folders: &'static [&'static str],
    pub exts: &'static [&'static str],
}

pub const SYSTEMS: &[SystemSpec] = &[
    SystemSpec {
        slug: "nes",
        label: "NES",
        folders: &["nes", "famicom"],
        exts: &["nes"],
    },
    SystemSpec {
        slug: "snes",
        label: "SNES",
        folders: &["snes", "sfc", "superfamicom"],
        exts: &["sfc", "smc"],
    },
    SystemSpec {
        slug: "n64",
        label: "N64",
        folders: &["n64", "nintendo64"],
        exts: &["z64", "n64", "v64"],
    },
    SystemSpec {
        slug: "gb",
        label: "Game Boy / Color",
        folders: &["gb", "gbc"],
        exts: &["gb", "gbc"],
    },
    SystemSpec {
        slug: "gba",
        label: "GBA",
        folders: &["gba"],
        exts: &["gba"],
    },
    SystemSpec {
        slug: "nds",
        label: "Nintendo DS",
        folders: &["nds"],
        exts: &["nds"],
    },
    SystemSpec {
        slug: "3ds",
        label: "Nintendo 3DS",
        folders: &["3ds", "n3ds"],
        exts: &["3ds", "cia", "cci", "cxi"],
    },
    SystemSpec {
        slug: "gc",
        label: "GameCube / Wii",
        folders: &["gc", "gamecube", "wii"],
        exts: &["rvz", "wbfs", "gcz", "ciso", "wia", "gcm"],
    },
    SystemSpec {
        slug: "genesis",
        label: "Genesis / Mega Drive",
        folders: &["genesis", "megadrive", "md"],
        exts: &["md", "gen", "smd"],
    },
    SystemSpec {
        slug: "ps1",
        label: "PS1",
        folders: &["psx", "ps1"],
        exts: &[],
    },
    SystemSpec {
        slug: "ps2",
        label: "PS2",
        folders: &["ps2"],
        exts: &[],
    },
    SystemSpec {
        slug: "ps3",
        label: "PS3",
        folders: &["ps3"],
        exts: &["pkg"],
    },
    SystemSpec {
        slug: "psp",
        label: "PSP",
        folders: &["psp"],
        exts: &["cso"],
    },
    SystemSpec {
        slug: "xbox360",
        label: "Xbox 360",
        folders: &["xbox360", "x360", "360"],
        exts: &[],
    },
    SystemSpec {
        slug: "dreamcast",
        label: "Dreamcast",
        folders: &["dreamcast", "dc"],
        exts: &["gdi"],
    },
    SystemSpec {
        slug: "arcade",
        label: "Arcade",
        folders: &["arcade", "mame", "fbneo"],
        exts: &[],
    },
];

pub fn system_from_folder(folder: &str) -> Option<&'static str> {
    let lower = folder.trim().to_ascii_lowercase();
    SYSTEMS
        .iter()
        .find(|s| s.folders.contains(&lower.as_str()))
        .map(|s| s.slug)
}

pub fn system_from_extension(ext: &str) -> Option<&'static str> {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    SYSTEMS
        .iter()
        .find(|s| s.exts.contains(&lower.as_str()))
        .map(|s| s.slug)
}

pub fn is_known_system_folder(folder: &str) -> bool {
    system_from_folder(folder).is_some()
}

pub fn system_label(slug: &str) -> &str {
    if slug == "pc" {
        return "PC";
    }
    if slug == "unknown" {
        return "Unknown";
    }
    SYSTEMS
        .iter()
        .find(|s| s.slug == slug)
        .map(|s| s.label)
        .unwrap_or(slug)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRom {
    pub title: String,
    pub title_key: String,
    pub region: Option<String>,
    pub disc: Option<String>,
}

static PAREN_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^)]+)\)").unwrap());
static BRACKET_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]").unwrap());
static DISC_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^dis[ck]\s*(\d+|[a-z])$").unwrap());

const KNOWN_REGIONS: &[&str] = &[
    "usa",
    "europe",
    "japan",
    "world",
    "eur",
    "jpn",
    "us",
    "eu",
    "jp",
    "asia",
    "australia",
    "korea",
    "france",
    "germany",
    "spain",
    "italy",
    "brazil",
    "uk",
    "pal",
    "ntsc",
    "ntsc-u",
    "ntsc-j",
];

fn is_region_tag(tag: &str) -> bool {
    tag.split(',').all(|part| {
        let p = part.trim().to_ascii_lowercase();
        KNOWN_REGIONS.contains(&p.as_str())
    })
}

/// Parse a ROM filename (with or without extension) or folder name into a
/// clean title, normalized `title_key`, optional region, and optional disc tag.
pub fn parse_rom_name(name: &str) -> ParsedRom {
    let stem = match name.rsplit_once('.') {
        Some((s, ext)) if !ext.is_empty() && ext.len() <= 6 && !s.is_empty() => s,
        _ => name,
    };

    let mut region: Option<String> = None;
    let mut disc: Option<String> = None;
    for cap in PAREN_TAG.captures_iter(stem) {
        let tag = cap[1].trim();
        if DISC_TAG.is_match(tag) {
            disc = Some(tag.to_string());
        } else if region.is_none() && is_region_tag(tag) {
            region = Some(tag.to_string());
        }
    }

    let stripped = PAREN_TAG.replace_all(stem, " ");
    let stripped = BRACKET_TAG.replace_all(&stripped, " ");
    let title: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = if title.is_empty() {
        stem.trim().to_string()
    } else {
        title
    };
    let title_key = normalize::title_key(&title);

    ParsedRom {
        title,
        title_key,
        region,
        disc,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_detection_folders_and_extensions() {
        assert_eq!(system_from_folder("SNES"), Some("snes"));
        assert_eq!(system_from_folder("psx"), Some("ps1"));
        assert_eq!(system_from_folder("Xbox360"), Some("xbox360"));
        assert_eq!(system_from_folder("n3ds"), Some("3ds"));
        assert_eq!(system_from_folder("GameCube"), Some("gc"));
        assert_eq!(system_from_folder("random"), None);

        assert_eq!(system_from_extension("sfc"), Some("snes"));
        assert_eq!(system_from_extension(".3ds"), Some("3ds"));
        assert_eq!(system_from_extension("rvz"), Some("gc"));
        // .iso is folder-only (ambiguous across PS2/PS3/GC/Xbox 360)
        assert_eq!(system_from_extension("iso"), None);
        assert_eq!(system_from_extension("chd"), None);
    }

    #[test]
    fn rom_name_and_region_parsing() {
        let p = parse_rom_name("Super Metroid (USA).sfc");
        assert_eq!(p.title, "Super Metroid");
        assert_eq!(p.title_key, "super metroid");
        assert_eq!(p.region.as_deref(), Some("USA"));
        assert_eq!(p.disc, None);

        let d = parse_rom_name("Final Fantasy VII (USA) (Disc 1) [!].chd");
        assert_eq!(d.title, "Final Fantasy VII");
        assert_eq!(d.region.as_deref(), Some("USA"));
        assert_eq!(d.disc.as_deref(), Some("Disc 1"));

        let multi = parse_rom_name("Sonic the Hedgehog (USA, Europe) (Rev A).md");
        assert_eq!(multi.title, "Sonic the Hedgehog");
        assert_eq!(multi.region.as_deref(), Some("USA, Europe"));
    }
}
