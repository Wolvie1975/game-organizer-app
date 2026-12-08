//! File name parser: turns a path relative to a drive root into a kind,
//! title, year and season/episode numbers.
//!
//! Rules (see docs/BUILD_SPEC.md, "File name parsing"):
//! - Episodes: `S01E02`, `s1e2`, `1x02`, multi-episode `S01E01-E02`,
//!   `S01E01E02`, `S01E01-02`, `1x01-02`.
//! - Movies: title then year as `(1999)`, `[1999]` or `.1999.`, year from
//!   1900 to next year. A bracketed year wins over a bare one, so
//!   "Wonder Woman 1984 (2020)" is 2020; a year with no title before it is
//!   part of the title, so "1917 (2019)" is "1917", 2019.
//! - Scene-style names (no spaces) have `.` turned into spaces; `_` always is.
//! - Under a TV folder the show name comes from the show folder (as Plex
//!   does), otherwise from the text before the episode code, otherwise from
//!   the parent folder.
//! - A movie file with no year takes title and year from its folder when the
//!   folder has one (`Movies/Alien (1979)/alien.mkv`).

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::model::FileKind;
use crate::normalize::{movie_id, show_id, title_key};

pub const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "wmv", "ts", "m2ts", "webm", "mpg", "mpeg",
];
pub const SUBTITLE_EXTS: &[&str] = &["srt", "ass", "ssa", "sub", "idx", "vtt"];

/// Folder names that mark where movies and TV shows live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseRules {
    pub movie_dirs: Vec<String>,
    pub tv_dirs: Vec<String>,
    /// Latest year accepted as a movie year (next year, by default).
    pub max_year: i32,
}

impl ParseRules {
    pub fn new(movie_dirs: Vec<String>, tv_dirs: Vec<String>) -> Self {
        Self {
            movie_dirs,
            tv_dirs,
            max_year: current_year() + 1,
        }
    }
}

impl Default for ParseRules {
    fn default() -> Self {
        Self::new(vec!["Movies".into()], vec!["TV Shows".into()])
    }
}

/// Which library folder a file sits under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Area {
    Movies,
    Tv,
    /// Outside every movie and TV folder.
    Other,
}

/// Result of parsing one path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parsed {
    pub kind: FileKind,
    /// Lowercase extension without the dot.
    pub ext: String,
    pub area: Area,
    /// Movie title or show name, for display.
    pub title: Option<String>,
    pub title_key: Option<String>,
    pub title_id: Option<String>,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_end: Option<i32>,
    /// Resolution from the name, e.g. `1080p`.
    pub quality: Option<String>,
}

static RE_SXXEYY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bs(\d{1,2})\s?e(\d{1,3})(?:(?:\s?-\s?|\s?)e(\d{1,3})|-(\d{1,3}))?\b").unwrap()
});
static RE_NXNN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})(?:-(?:\d{1,2}x)?(\d{2,3}))?\b").unwrap()
});
static RE_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:19|20)\d{2}\b").unwrap());
static RE_SEASON_DIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:season|series|staffel)\s*(\d{1,3})|s(\d{1,2}))$").unwrap()
});
static RE_QUALITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(2160p|1080p|720p|576p|480p|4k|uhd)\b").unwrap());
static RE_RESOLUTION_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\d{3,4}[pi]$").unwrap());

/// Release tags that end a title when no year or episode code is found.
/// Deliberately leaves out words that appear in real titles ("web", "dvd").
const TAGS: &[&str] = &[
    "4k", "uhd", "x264", "x265", "h264", "h265", "hevc", "avc", "bluray", "blu-ray", "bdrip",
    "brrip", "webrip", "web-dl", "webdl", "hdtv", "dvdrip", "remux", "hdr", "hdr10", "10bit",
];

/// Subtitle name suffixes that are not part of the title (`Movie.en.forced.srt`).
const SUBTITLE_FLAGS: &[&str] = &["forced", "sdh", "cc", "hi", "default", "english", "full"];

/// Which library folder a path is under.
pub fn area_of(rel_path: &str, rules: &ParseRules) -> Area {
    let normalized = rel_path.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    let dirs = parts.split_last().map_or(&[][..], |(_, d)| d);
    find_area(dirs, rules).0
}

/// Parse a path relative to a drive root. Accepts `/` or `\` separators.
pub fn parse_path(rel_path: &str, rules: &ParseRules) -> Parsed {
    let normalized = rel_path.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    let (dirs, file_name) = match parts.split_last() {
        Some((file, dirs)) => (dirs, *file),
        None => (&[][..], ""),
    };
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e.to_ascii_lowercase()),
        _ => (file_name, String::new()),
    };

    let (area, area_idx) = find_area(dirs, rules);
    let is_video = VIDEO_EXTS.contains(&ext.as_str());
    let is_subtitle = SUBTITLE_EXTS.contains(&ext.as_str());

    let mut parsed = Parsed {
        kind: FileKind::Unknown,
        ext,
        area,
        title: None,
        title_key: None,
        title_id: None,
        year: None,
        season: None,
        episode: None,
        episode_end: None,
        quality: None,
    };
    if !is_video && !is_subtitle {
        return parsed;
    }

    let stem = if is_subtitle {
        strip_subtitle_flags(stem)
    } else {
        stem
    };
    let cleaned = clean(stem);
    parsed.quality = RE_QUALITY.captures(&cleaned).map(|c| {
        let q = c[1].to_ascii_lowercase();
        if q == "4k" || q == "uhd" {
            "2160p".to_string()
        } else {
            q
        }
    });

    // Directories below the area folder (show folder, season folder...).
    let inner_dirs = match area_idx {
        Some(i) => &dirs[i + 1..],
        None => dirs,
    };

    let content = if let Some(ep) = find_episode(&cleaned) {
        let show = show_name(area, inner_dirs, &cleaned[..ep.start]);
        Some(Content::Episode {
            show,
            season: Some(ep.season),
            episode: Some(ep.episode),
            end: ep.end,
        })
    } else if area == Area::Tv {
        // An episode file with no code: show and season from the folders.
        let show = inner_dirs
            .first()
            .map(|d| d.trim().to_string())
            .filter(|s| !s.is_empty());
        let season = inner_dirs.iter().skip(1).find_map(|d| season_from_dir(d));
        Some(Content::Episode {
            show,
            season,
            episode: None,
            end: None,
        })
    } else {
        let parent = dirs
            .last()
            .filter(|_| area_idx.is_none_or(|i| i + 1 < dirs.len()));
        movie_from(&cleaned, parent.copied(), area, rules)
    };

    match content {
        Some(Content::Episode {
            show: Some(show),
            season,
            episode,
            end,
        }) => {
            let key = title_key(&strip_trailing_year(&show));
            if key.is_empty() {
                return parsed;
            }
            parsed.kind = FileKind::Episode;
            parsed.title_id = Some(show_id(&key));
            parsed.title_key = Some(key);
            parsed.title = Some(show);
            parsed.season = season;
            parsed.episode = episode;
            parsed.episode_end = end;
        }
        Some(Content::Movie { title, year }) => {
            let key = title_key(&title);
            if key.is_empty() {
                return parsed;
            }
            parsed.kind = FileKind::Movie;
            parsed.title_id = Some(movie_id(&key, year));
            parsed.title_key = Some(key);
            parsed.title = Some(title);
            parsed.year = year;
        }
        _ => return parsed,
    }
    if is_subtitle {
        parsed.kind = FileKind::Subtitle;
    }
    parsed
}

enum Content {
    Episode {
        show: Option<String>,
        season: Option<i32>,
        episode: Option<i32>,
        end: Option<i32>,
    },
    Movie {
        title: String,
        year: Option<i32>,
    },
}

struct EpisodeCode {
    start: usize,
    season: i32,
    episode: i32,
    end: Option<i32>,
}

fn find_area(dirs: &[&str], rules: &ParseRules) -> (Area, Option<usize>) {
    let matches = |d: &str, list: &[String]| list.iter().any(|m| m.eq_ignore_ascii_case(d));
    for (i, d) in dirs.iter().enumerate() {
        if matches(d, &rules.tv_dirs) {
            return (Area::Tv, Some(i));
        }
        if matches(d, &rules.movie_dirs) {
            return (Area::Movies, Some(i));
        }
    }
    (Area::Other, None)
}

/// Scene-style names have no spaces: turn `.` into spaces. `_` always is.
fn clean(s: &str) -> String {
    let s = if s.contains(' ') {
        s.replace('_', " ")
    } else {
        s.replace(['.', '_'], " ")
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Remove language and flag suffixes from a subtitle stem
/// (`Alien (1979).en.forced` becomes `Alien (1979)`).
pub fn strip_subtitle_flags(mut stem: &str) -> &str {
    while let Some((head, last)) = stem.rsplit_once('.') {
        let lower = last.to_ascii_lowercase();
        let is_lang =
            (2..=3).contains(&last.len()) && last.chars().all(|c| c.is_ascii_alphabetic());
        if !head.is_empty() && (is_lang || SUBTITLE_FLAGS.contains(&lower.as_str())) {
            stem = head;
        } else {
            break;
        }
    }
    stem
}

fn find_episode(s: &str) -> Option<EpisodeCode> {
    let num = |m: Option<regex::Match>| m.and_then(|m| m.as_str().parse::<i32>().ok());
    let caps = RE_SXXEYY.captures(s).or_else(|| RE_NXNN.captures(s))?;
    let start = caps.get(0)?.start();
    let season = num(caps.get(1))?;
    let episode = num(caps.get(2))?;
    let end = num(caps.get(3))
        .or_else(|| num(caps.get(4)))
        .filter(|&e| e > episode);
    Some(EpisodeCode {
        start,
        season,
        episode,
        end,
    })
}

fn season_from_dir(d: &str) -> Option<i32> {
    let d = d.trim();
    if d.eq_ignore_ascii_case("specials") {
        return Some(0);
    }
    let caps = RE_SEASON_DIR.captures(d)?;
    caps.get(1).or(caps.get(2))?.as_str().parse().ok()
}

fn trim_separators(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "-–.,([_:".contains(c))
}

/// Show name: show folder under a TV folder, else text before the code,
/// else the nearest folder that is not a season folder.
fn show_name(area: Area, inner_dirs: &[&str], before_code: &str) -> Option<String> {
    let non_empty = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    if area == Area::Tv
        && let Some(show) = inner_dirs.first().and_then(|d| non_empty(d))
    {
        return Some(show);
    }
    non_empty(trim_separators(before_code)).or_else(|| {
        inner_dirs
            .iter()
            .rev()
            .find(|d| season_from_dir(d).is_none())
            .and_then(|d| non_empty(d))
    })
}

/// "Doctor Who (2005)" and "Doctor Who 2005" both match "Doctor Who".
/// A name that is only a year ("1883") is kept.
fn strip_trailing_year(show: &str) -> String {
    let t = show.trim();
    let t2 = t.trim_end_matches([')', ']']).trim_end();
    if let Some(m) = RE_YEAR.find_iter(t2).last()
        && m.end() == t2.len()
    {
        let head = trim_separators(&t2[..m.start()]);
        if !head.is_empty() {
            return head.to_string();
        }
    }
    t.to_string()
}

/// Movie title and year from the file name, falling back to the folder.
fn movie_from(
    cleaned: &str,
    parent: Option<&str>,
    area: Area,
    rules: &ParseRules,
) -> Option<Content> {
    if let Some((title, year)) = title_year(cleaned, rules) {
        return Some(Content::Movie {
            title,
            year: Some(year),
        });
    }
    if let Some((title, year)) = parent.and_then(|p| title_year(&clean(p), rules)) {
        return Some(Content::Movie {
            title,
            year: Some(year),
        });
    }
    // No year anywhere: a movie (with a naming problem) only inside a movie folder.
    if area != Area::Movies {
        return None;
    }
    let title = strip_tags(cleaned);
    (!title.is_empty()).then_some(Content::Movie { title, year: None })
}

/// Find "title year" in a cleaned name. See the module docs for the rules.
fn title_year(s: &str, rules: &ParseRules) -> Option<(String, i32)> {
    let mut best_plain = None;
    let mut best_bracketed = None;
    for m in RE_YEAR.find_iter(s) {
        let year: i32 = m.as_str().parse().ok()?;
        if !(1900..=rules.max_year).contains(&year) {
            continue;
        }
        let title = trim_separators(&s[..m.start()]);
        if !title.chars().any(char::is_alphanumeric) {
            continue;
        }
        let before = s[..m.start()].chars().next_back();
        let after = s[m.end()..].chars().next();
        let bracketed = matches!(before, Some('(' | '[')) && matches!(after, Some(')' | ']'));
        let found = Some((title.to_string(), year));
        if bracketed {
            best_bracketed = found;
        } else {
            best_plain = found;
        }
    }
    best_bracketed.or(best_plain)
}

/// Title before the first release tag or bracketed group.
fn strip_tags(s: &str) -> String {
    let mut words = Vec::new();
    for w in s.split_whitespace() {
        let lower = w.to_ascii_lowercase();
        if w.starts_with('[') || TAGS.contains(&lower.as_str()) || RE_RESOLUTION_TOKEN.is_match(w) {
            break;
        }
        words.push(w);
    }
    trim_separators(&words.join(" ")).to_string()
}

fn current_year() -> i32 {
    const SECS_PER_YEAR: u64 = 31_556_952; // mean Gregorian year
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    1970 + i32::try_from(secs / SECS_PER_YEAR).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_year_is_plausible() {
        assert!((2024..2200).contains(&current_year()));
    }

    #[test]
    fn subtitle_flags() {
        assert_eq!(
            strip_subtitle_flags("Alien (1979).en.forced"),
            "Alien (1979)"
        );
        assert_eq!(strip_subtitle_flags("Alien (1979).eng"), "Alien (1979)");
        assert_eq!(strip_subtitle_flags("Mr. Bean (1990)"), "Mr. Bean (1990)");
    }

    #[test]
    fn season_dirs() {
        assert_eq!(season_from_dir("Season 1"), Some(1));
        assert_eq!(season_from_dir("Season 01"), Some(1));
        assert_eq!(season_from_dir("S02"), Some(2));
        assert_eq!(season_from_dir("Specials"), Some(0));
        assert_eq!(season_from_dir("Breaking Bad"), None);
    }

    #[test]
    fn trailing_year() {
        assert_eq!(strip_trailing_year("Doctor Who (2005)"), "Doctor Who");
        assert_eq!(strip_trailing_year("Doctor Who 2005"), "Doctor Who");
        assert_eq!(strip_trailing_year("1883"), "1883");
        assert_eq!(strip_trailing_year("Fargo"), "Fargo");
    }
}
