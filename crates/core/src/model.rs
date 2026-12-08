//! Plain data types shared by the catalog, the service and the API.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Error;

/// What a catalogued file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Movie,
    Episode,
    Subtitle,
    Unknown,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FileKind::Movie => "movie",
            FileKind::Episode => "episode",
            FileKind::Subtitle => "subtitle",
            FileKind::Unknown => "unknown",
        }
    }
}

impl fmt::Display for FileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FileKind {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "movie" => Ok(FileKind::Movie),
            "episode" => Ok(FileKind::Episode),
            "subtitle" => Ok(FileKind::Subtitle),
            "unknown" => Ok(FileKind::Unknown),
            other => Err(Error::InvalidValue(format!("file kind {other:?}"))),
        }
    }
}

/// What a drive is meant to hold. Used by the `wrong_drive` check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriveRole {
    Movies,
    Tv,
    #[default]
    Mixed,
}

impl DriveRole {
    pub fn as_str(self) -> &'static str {
        match self {
            DriveRole::Movies => "movies",
            DriveRole::Tv => "tv",
            DriveRole::Mixed => "mixed",
        }
    }
}

impl fmt::Display for DriveRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DriveRole {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "movies" => Ok(DriveRole::Movies),
            "tv" => Ok(DriveRole::Tv),
            "mixed" => Ok(DriveRole::Mixed),
            other => Err(Error::InvalidValue(format!("drive role {other:?}"))),
        }
    }
}

/// Where a game was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GameSource {
    Steam,
    HeroicEpic,
    HeroicGog,
    HeroicAmazon,
    Faugus,
    Rom,
    Loose,
}

impl GameSource {
    pub const ALL: [GameSource; 7] = [
        GameSource::Steam,
        GameSource::HeroicEpic,
        GameSource::HeroicGog,
        GameSource::HeroicAmazon,
        GameSource::Faugus,
        GameSource::Rom,
        GameSource::Loose,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            GameSource::Steam => "steam",
            GameSource::HeroicEpic => "heroic-epic",
            GameSource::HeroicGog => "heroic-gog",
            GameSource::HeroicAmazon => "heroic-amazon",
            GameSource::Faugus => "faugus",
            GameSource::Rom => "rom",
            GameSource::Loose => "loose",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GameSource::Steam => "Steam",
            GameSource::HeroicEpic => "Heroic (Epic)",
            GameSource::HeroicGog => "Heroic (GOG)",
            GameSource::HeroicAmazon => "Heroic (Amazon)",
            GameSource::Faugus => "Faugus",
            GameSource::Rom => "ROM",
            GameSource::Loose => "Loose",
        }
    }
}

impl fmt::Display for GameSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GameSource {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "steam" => Ok(GameSource::Steam),
            "heroic-epic" => Ok(GameSource::HeroicEpic),
            "heroic-gog" => Ok(GameSource::HeroicGog),
            "heroic-amazon" => Ok(GameSource::HeroicAmazon),
            "faugus" => Ok(GameSource::Faugus),
            "rom" => Ok(GameSource::Rom),
            "loose" => Ok(GameSource::Loose),
            other => Err(Error::InvalidValue(format!("game source {other:?}"))),
        }
    }
}

/// Whether a game is a PC install or an emulated ROM/image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameKind {
    Pc,
    Emulated,
}

impl GameKind {
    pub fn as_str(self) -> &'static str {
        match self {
            GameKind::Pc => "pc",
            GameKind::Emulated => "emulated",
        }
    }
}

impl fmt::Display for GameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GameKind {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "pc" => Ok(GameKind::Pc),
            "emulated" => Ok(GameKind::Emulated),
            other => Err(Error::InvalidValue(format!("game kind {other:?}"))),
        }
    }
}

/// A media drive as stored in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drive {
    pub id: i64,
    pub label: String,
    /// Mount point, e.g. `/mnt/media1`.
    pub root: String,
    /// Filesystem UUID, so the drive is recognized if its mount point changes.
    pub uuid: Option<String>,
    pub role: DriveRole,
    pub total_bytes: Option<i64>,
    pub free_bytes: Option<i64>,
    pub mounted: bool,
    pub last_scan: Option<String>,
}

impl Drive {
    /// Absolute path of a file on this drive. `rel_path` always uses `/`.
    pub fn abs_path(&self, rel_path: &str) -> String {
        let root = self.root.trim_end_matches(['/', '\\']);
        format!("{root}/{rel_path}")
    }
}

/// A file to insert or update in the catalog (output of a scan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFile {
    pub drive_id: i64,
    /// Path relative to the drive root, with `/` separators.
    pub rel_path: String,
    pub size_bytes: i64,
    /// Modification time, seconds since the Unix epoch.
    pub mtime: i64,
    pub ext: String,
    pub kind: FileKind,
    pub title_key: Option<String>,
    pub title_id: Option<String>,
    pub title: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_end: Option<i32>,
}

/// A file as stored in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecord {
    pub id: i64,
    pub drive_id: i64,
    pub rel_path: String,
    pub size_bytes: i64,
    pub mtime: i64,
    pub ext: String,
    pub kind: FileKind,
    pub title_key: Option<String>,
    pub title_id: Option<String>,
    pub title: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_end: Option<i32>,
    pub quick_hash: Option<String>,
    pub plex_rating_key: Option<String>,
    pub last_seen: String,
}
