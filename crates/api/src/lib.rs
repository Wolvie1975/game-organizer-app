//! Shared request and response types for the `mediaorgd` HTTP API, and the
//! service settings (`settings.toml`), which the Settings screen edits.

use serde::{Deserialize, Serialize};

pub use mediaorg_core::catalog::{TitleKind, TitleRow};
pub use mediaorg_core::checks::ProblemKind;
pub use mediaorg_core::model::{DriveRole, FileKind, GameKind, GameSource};

pub mod settings;
pub use settings::Settings;

/// Service capabilities advertised in `GET /status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Media,
    Games,
}

/// `GET /status`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub uptime_secs: u64,
    pub watching: bool,
    pub scanning: bool,
    pub last_scan: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    pub file_count: i64,
    pub movie_count: i64,
    pub show_count: i64,
    #[serde(default)]
    pub game_count: i64,
    #[serde(default)]
    pub rom_count: i64,
    pub problem_count: i64,
    /// Catalog database size.
    #[serde(default)]
    pub catalog_bytes: i64,
    /// Present when Plex is enabled.
    #[serde(default)]
    pub plex: Option<PlexStatus>,
}

/// One block of the drive space map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceBlock {
    /// "Movies", a show name, "Other TV", "Other files" or "Free".
    pub label: String,
    pub bytes: i64,
    /// Set for a show block, to link to the title.
    pub title_id: Option<String>,
}

/// `GET /drives`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveInfo {
    pub id: i64,
    pub label: String,
    pub root: String,
    pub uuid: Option<String>,
    pub role: DriveRole,
    pub removable: bool,
    pub mounted: bool,
    pub total_bytes: Option<i64>,
    pub free_bytes: Option<i64>,
    pub last_scan: Option<String>,
    pub file_count: i64,
    pub movie_count: i64,
    pub show_count: i64,
    pub space: Vec<SpaceBlock>,
}

/// Where a title's files are, as shown on its card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleSummary {
    pub title_id: String,
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<i32>,
    pub season_count: i64,
    pub video_count: i64,
    pub size_bytes: i64,
    pub drives: Vec<String>,
    /// A drive label, `both` (a movie on 2+ drives) or `split` (a show on 2+ drives).
    pub drive_badge: String,
    pub problem_count: i64,
}

/// `GET /titles`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitlePage {
    pub total: i64,
    pub page: u32,
    pub per_page: u32,
    pub items: Vec<TitleSummary>,
}

/// Query string of `GET /titles`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleQuery {
    pub q: Option<String>,
    pub kind: Option<TitleKind>,
    /// Drive label.
    pub drive: Option<String>,
    pub problems: Option<bool>,
    /// Starting character: `"a"`..`"z"` or `"#"` for numbers/symbols.
    pub initial: Option<String>,
    /// 1-based.
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

/// One file of a title, with its exact location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub id: i64,
    pub kind: FileKind,
    pub drive: String,
    pub drive_mounted: bool,
    pub rel_path: String,
    pub abs_path: String,
    pub size_bytes: i64,
    /// Seconds since the Unix epoch.
    pub mtime: i64,
    pub quality: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_end: Option<i32>,
    /// Subtitle files paired with this video (same folder and base name).
    pub subtitles: Vec<String>,
    /// Whether Plex lists this file; `None` when Plex is off or not synced.
    #[serde(default)]
    pub in_plex: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonInfo {
    pub season: i32,
    pub episode_count: i64,
    pub drives: Vec<String>,
}

/// `GET /titles/{title_id}`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleDetail {
    pub summary: TitleSummary,
    /// Video files, sorted by season, episode and path.
    pub files: Vec<FileInfo>,
    /// Subtitles that match no video (also listed as problems).
    pub orphan_subtitles: Vec<FileInfo>,
    pub seasons: Vec<SeasonInfo>,
    pub problems: Vec<ProblemInfo>,
    #[serde(default)]
    pub plex: Option<PlexInfo>,
    /// A poster is available at `GET /posters/{title_id}`.
    #[serde(default)]
    pub has_poster: bool,
}

/// `GET /problems`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemInfo {
    pub id: i64,
    pub kind: ProblemKind,
    pub title_id: Option<String>,
    pub title: Option<String>,
    pub detail: String,
    pub file_ids: Vec<i64>,
    pub created: String,
    pub dismissed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemQuery {
    pub kind: Option<ProblemKind>,
    pub include_dismissed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemCount {
    pub kind: ProblemKind,
    pub count: i64,
}

/// `GET /problems` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemList {
    pub counts: Vec<ProblemCount>,
    pub items: Vec<ProblemInfo>,
}

/// `GET /activity`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub id: i64,
    pub at: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityQuery {
    pub limit: Option<u32>,
}

/// `POST /scan`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanStarted {
    /// False if a scan was already running (the request joins it).
    pub started: bool,
}

/// `POST /scan/stop`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanStopped {
    /// False if no scan was running.
    pub stopped: bool,
}

/// `POST /drives/detect`: a mount that looks like a media drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveCandidate {
    pub root: String,
    pub uuid: Option<String>,
    pub fstype: String,
    pub suggested_role: DriveRole,
    pub movie_dirs: Vec<String>,
    pub tv_dirs: Vec<String>,
    pub video_files_sampled: u32,
    /// Already in settings (matched by UUID or root).
    pub known_label: Option<String>,
}

/// Error body for every non-2xx response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

// ----- Plex -----

/// A Plex library folder and where it is on the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexLocation {
    pub section: String,
    /// `movie` or `show`.
    pub kind: String,
    /// As Plex sees it (container path when Plex runs in Docker).
    pub container: String,
    /// Mapped host path; `None` if no mapping applies.
    pub host: Option<String>,
}

/// `GET /plex/status`, and `Status.plex`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlexStatus {
    pub enabled: bool,
    pub token_set: bool,
    pub syncing: bool,
    pub last_sync: Option<String>,
    pub error: Option<String>,
    pub server_name: Option<String>,
    pub items: i64,
    pub parts: i64,
    /// Parts whose path no mapping covers: set up path mapping.
    pub unmapped_parts: i64,
    pub locations: Vec<PlexLocation>,
}

/// `POST /plex/test` body: test these, or the saved address and token.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexTestRequest {
    pub url: Option<String>,
    pub token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexTestResult {
    pub ok: bool,
    pub server_name: Option<String>,
    pub version: Option<String>,
    pub locations: Vec<PlexLocation>,
    pub error: Option<String>,
}

/// `PUT /plex/token` body. An empty token clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexTokenRequest {
    pub token: String,
}

/// `GET /plex/path-map/suggest`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMapSuggestion {
    pub container: String,
    pub host: String,
    /// Sampled files that agree with this mapping.
    pub matched: u32,
    pub sampled: u32,
    pub already_set: bool,
}

/// Plex watch info for a title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexInfo {
    /// Plex items (1 for a movie, episodes for a show) matched to files.
    pub items: i64,
    pub watched: i64,
    pub view_count: i64,
    pub last_viewed_at: Option<i64>,
}

// ----- reports -----

/// `GET /reports/{kind}?format=csv|html`. The problem reports list one row
/// per file involved; `problems` takes an optional `problem_kind` filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    Inventory,
    Problems,
    Duplicates,
    SplitShows,
    MissingEpisodes,
    Naming,
    Plex,
    Space,
    GamesInventory,
}

impl ReportKind {
    pub const ALL: [ReportKind; 9] = [
        ReportKind::Inventory,
        ReportKind::Problems,
        ReportKind::Duplicates,
        ReportKind::SplitShows,
        ReportKind::MissingEpisodes,
        ReportKind::Naming,
        ReportKind::Plex,
        ReportKind::Space,
        ReportKind::GamesInventory,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReportKind::Inventory => "inventory",
            ReportKind::Problems => "problems",
            ReportKind::Duplicates => "duplicates",
            ReportKind::SplitShows => "split_shows",
            ReportKind::MissingEpisodes => "missing_episodes",
            ReportKind::Naming => "naming",
            ReportKind::Plex => "plex",
            ReportKind::Space => "space",
            ReportKind::GamesInventory => "games-inventory",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    pub fn title(self) -> &'static str {
        match self {
            ReportKind::Inventory => "Full inventory",
            ReportKind::Problems => "Problems",
            ReportKind::Duplicates => "Duplicates",
            ReportKind::SplitShows => "Shows split across drives",
            ReportKind::MissingEpisodes => "Missing episodes",
            ReportKind::Naming => "Naming issues",
            ReportKind::Plex => "Plex mismatches",
            ReportKind::Space => "Space by drive",
            ReportKind::GamesInventory => "Games inventory",
        }
    }

    /// The problem kinds a problem report covers; `None` for inventory and
    /// space, empty for all problems.
    pub fn problem_kinds(self) -> Option<Vec<ProblemKind>> {
        match self {
            ReportKind::Inventory | ReportKind::Space | ReportKind::GamesInventory => None,
            ReportKind::Problems => Some(vec![]),
            ReportKind::Duplicates => Some(vec![ProblemKind::Duplicate]),
            ReportKind::SplitShows => Some(vec![ProblemKind::SplitShow]),
            ReportKind::MissingEpisodes => Some(vec![ProblemKind::MissingEpisode]),
            ReportKind::Naming => Some(vec![ProblemKind::Naming]),
            ReportKind::Plex => Some(vec![ProblemKind::PlexUnmatched, ProblemKind::PlexMissing]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportFormat {
    #[default]
    Csv,
    Html,
}

impl ReportFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            ReportFormat::Csv => "csv",
            ReportFormat::Html => "html",
        }
    }
}

/// Query string of `GET /reports/{kind}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportQuery {
    pub format: Option<ReportFormat>,
    /// For `problems`: only this kind.
    pub problem_kind: Option<ProblemKind>,
    pub include_dismissed: Option<bool>,
    /// For `games-inventory`: include installs > 20 GB never played or not played in a year.
    pub big_unplayed: Option<bool>,
}

// ----- games -----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameSort {
    #[default]
    Title,
    Size,
    LastPlayed,
}

/// Query string of `GET /games`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameQuery {
    pub q: Option<String>,
    pub source: Option<GameSource>,
    pub system: Option<String>,
    pub kind: Option<GameKind>,
    pub problems: Option<bool>,
    pub initial: Option<String>,
    pub sort: Option<GameSort>,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSummary {
    pub id: i64,
    pub source: GameSource,
    pub title: String,
    pub title_key: String,
    pub kind: GameKind,
    pub system: Option<String>,
    pub region: Option<String>,
    pub platform: Option<String>,
    pub runner: Option<String>,
    pub install_path: String,
    pub size_bytes: Option<i64>,
    pub disk_id: Option<i64>,
    pub disk_label: Option<String>,
    pub playtime_min: Option<i64>,
    pub last_played: Option<i64>,
    pub has_cover: bool,
    pub problem_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamePage {
    pub total: i64,
    pub page: u32,
    pub per_page: u32,
    pub items: Vec<GameSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameFileInfo {
    pub abs_path: String,
    pub size_bytes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInstall {
    pub id: i64,
    pub source: GameSource,
    pub source_id: String,
    pub title: String,
    pub kind: GameKind,
    pub system: Option<String>,
    pub region: Option<String>,
    pub platform: Option<String>,
    pub runner: Option<String>,
    pub install_path: String,
    pub prefix_path: Option<String>,
    pub size_bytes: Option<i64>,
    pub disk_id: Option<i64>,
    pub disk_label: Option<String>,
    pub playtime_min: Option<i64>,
    pub last_played: Option<i64>,
    pub has_cover: bool,
    pub files: Vec<GameFileInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameDetail {
    pub title: String,
    pub title_key: String,
    pub kind: GameKind,
    pub system: Option<String>,
    pub installs: Vec<GameInstall>,
    pub problems: Vec<ProblemInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfCount {
    pub key: String,
    pub label: String,
    pub count: i64,
    pub total_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameShelves {
    pub by_source: Vec<ShelfCount>,
    pub by_system: Vec<ShelfCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBytes {
    pub source: GameSource,
    pub bytes: i64,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskStorage {
    pub disk_id: i64,
    pub label: String,
    pub root: String,
    pub total_bytes: Option<i64>,
    pub free_bytes: Option<i64>,
    pub by_source: Vec<SourceBytes>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameStorage {
    pub disks: Vec<DiskStorage>,
}
