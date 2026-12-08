//! Service settings, stored in `/var/lib/mediaorg/settings.toml` and edited
//! through `GET`/`PUT /settings`. Every section has defaults, so a missing
//! or partial file still loads.

use serde::{Deserialize, Serialize};

use crate::DriveRole;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(rename = "drive")]
    pub drives: Vec<DriveSetting>,
    pub library: LibrarySettings,
    pub scan: ScanSettings,
    pub activity: ActivitySettings,
    pub plex: PlexSettings,
    pub open_folder: OpenFolderSettings,
    pub reports: ReportSettings,
    pub games: GamesSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveSetting {
    pub label: String,
    /// Mount point, e.g. `/mnt/media1`.
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    #[serde(default)]
    pub role: DriveRole,
    /// "May be unplugged": shown as offline rather than as an error.
    #[serde(default)]
    pub removable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    pub movie_dirs: Vec<String>,
    pub tv_dirs: Vec<String>,
    pub extensions: Vec<String>,
    pub ignore: Vec<String>,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Self {
            movie_dirs: s(&["Movies"]),
            tv_dirs: s(&["TV Shows"]),
            extensions: s(&[
                "mkv", "mp4", "m4v", "avi", "mov", "wmv", "ts", "m2ts", "webm", "mpg", "mpeg",
                "srt", "ass", "ssa", "sub", "idx", "vtt",
            ]),
            ignore: s(&[
                "**/.Trash-*",
                "**/lost+found",
                "**/Sample/**",
                "**/*-sample.*",
                "**/sample.*",
            ]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanSettings {
    pub watch_live: bool,
    /// Daily local time `HH:MM`, or `manual`.
    pub full_scan: String,
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self {
            watch_live: true,
            full_scan: "03:00".into(),
        }
    }
}

impl ScanSettings {
    /// The daily scan time as (hour, minute); `None` for `manual`.
    pub fn daily_time(&self) -> Option<(u32, u32)> {
        parse_hhmm(&self.full_scan)
    }
}

pub fn parse_hhmm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivitySettings {
    pub keep_days: u32,
}

impl Default for ActivitySettings {
    fn default() -> Self {
        Self { keep_days: 90 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GamesSettings {
    /// Home usernames to read launchers from; detected on first start.
    pub users: Vec<String>,
    pub steam: bool,
    pub heroic: bool,
    pub faugus: bool,
    pub retroarch: bool,
    pub esde: bool,
    /// Folders whose immediate subfolders are named after emulated systems.
    pub rom_roots: Vec<String>,
    /// Folders whose immediate subfolders with an executable are standalone games.
    pub loose_roots: Vec<String>,
    /// Glob patterns to skip (tools, Proton runtimes, etc.).
    pub ignore: Vec<String>,
}

impl Default for GamesSettings {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Self {
            users: Vec::new(),
            steam: true,
            heroic: true,
            faugus: true,
            retroarch: true,
            esde: true,
            rom_roots: Vec::new(),
            loose_roots: s(&["~/Games"]),
            ignore: s(&[
                "**/Proton*",
                "**/Steamworks Shared",
                "**/SteamLinuxRuntime*",
            ]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlexSettings {
    pub enabled: bool,
    pub url: String,
    pub path_map: Vec<PathMap>,
}

impl Default for PlexSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            url: "http://localhost:32400".into(),
            path_map: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMap {
    pub container: String,
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenFolderSettings {
    pub map: Vec<FolderMap>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderMap {
    pub server: String,
    pub client: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportSettings {
    pub weekly_summary: bool,
}

impl Settings {
    /// Problems that make the settings unusable, for `PUT /settings`.
    pub fn validate(&self) -> Result<(), String> {
        let mut labels = std::collections::HashSet::new();
        for d in &self.drives {
            if d.label.trim().is_empty() {
                return Err("a drive has an empty label".into());
            }
            if d.root.trim().is_empty() {
                return Err(format!("drive {} has an empty root", d.label));
            }
            if !labels.insert(d.label.as_str()) {
                return Err(format!("drive label {} is used twice", d.label));
            }
        }
        if self.scan.full_scan.trim() != "manual" && self.scan.daily_time().is_none() {
            return Err(format!(
                "full_scan must be HH:MM or \"manual\", not {:?}",
                self.scan.full_scan
            ));
        }
        if self.library.extensions.is_empty() {
            return Err("library.extensions is empty".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let s: Settings = toml::from_str("").unwrap();
        assert_eq!(s, Settings::default());
        assert_eq!(s.scan.daily_time(), Some((3, 0)));
    }

    #[test]
    fn spec_example_parses_and_roundtrips() {
        let text = r#"
            [[drive]]
            label = "drive1"
            root  = "/mnt/media1"
            uuid  = "abcd"
            role  = "movies"
            removable = false

            [scan]
            watch_live = true
            full_scan  = "manual"

            [plex]
            enabled = true
            url = "http://localhost:32400"

            [[plex.path_map]]
            container = "/data/movies"
            host      = "/mnt/media1/Movies"
        "#;
        let s: Settings = toml::from_str(text).unwrap();
        assert_eq!(s.drives[0].role, DriveRole::Movies);
        assert_eq!(s.scan.daily_time(), None);
        assert_eq!(s.plex.path_map[0].host, "/mnt/media1/Movies");
        assert_eq!(s.library, LibrarySettings::default());
        assert!(s.validate().is_ok());
        let back: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn validation() {
        let mut s = Settings::default();
        s.scan.full_scan = "25:00".into();
        assert!(s.validate().is_err());
        s.scan.full_scan = "manual".into();
        let d = DriveSetting {
            label: "a".into(),
            root: "/x".into(),
            uuid: None,
            role: DriveRole::Mixed,
            removable: false,
        };
        s.drives = vec![d.clone(), d];
        assert!(s.validate().unwrap_err().contains("twice"));
    }
}
