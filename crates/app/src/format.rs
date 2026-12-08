//! Display formatting: sizes, dates, labels.

use chrono::{DateTime, Local, TimeZone, Utc};
use mediaorg_api::{DriveRole, ProblemKind};

/// 1.2 TB, 734 GB, 12.5 MB...
pub fn bytes(n: i64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = n.max(0) as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 || v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// RFC 3339 timestamp from the service, as local "2026-12-05 14:03".
pub fn timestamp(rfc3339: &str) -> String {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| rfc3339.to_string())
}

/// "3 min ago", "2 h ago", "yesterday", or a date.
pub fn ago(rfc3339: &str) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(rfc3339) else {
        return rfc3339.to_string();
    };
    let secs = (Utc::now() - t.with_timezone(&Utc)).num_seconds().max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => timestamp(rfc3339)
            .split(' ')
            .next()
            .unwrap_or_default()
            .to_string(),
    }
}

/// File modification time (Unix seconds) as a local date.
pub fn mtime(secs: i64) -> String {
    Local
        .timestamp_opt(secs, 0)
        .single()
        .map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

pub fn problem_kind(k: ProblemKind) -> &'static str {
    match k {
        ProblemKind::Duplicate => "Duplicate",
        ProblemKind::SplitShow => "Split show",
        ProblemKind::WrongDrive => "Wrong drive",
        ProblemKind::MissingEpisode => "Missing episodes",
        ProblemKind::Naming => "Naming",
        ProblemKind::OrphanSubtitle => "Orphan subtitle",
        ProblemKind::PlexUnmatched => "Not in Plex",
        ProblemKind::PlexMissing => "Missing from disk",
        ProblemKind::GameDuplicate => "Duplicate game",
        ProblemKind::GameBroken => "Broken game entry",
        ProblemKind::OrphanPrefix => "Orphan prefix",
        ProblemKind::RomUnknown => "Unknown ROM",
    }
}

pub fn role(r: DriveRole) -> &'static str {
    match r {
        DriveRole::Movies => "Movies",
        DriveRole::Tv => "TV",
        DriveRole::Mixed => "Mixed",
    }
}

/// Initials for a title tile: "The Dark Knight" -> "DK".
pub fn initials(title: &str) -> String {
    let words: Vec<&str> = title
        .split_whitespace()
        .filter(|w| {
            !matches!(
                w.to_ascii_lowercase().as_str(),
                "the" | "a" | "an" | "of" | "and" | "&" | "-"
            )
        })
        .collect();
    let pick: Vec<&str> = if words.is_empty() {
        title.split_whitespace().collect()
    } else {
        words
    };
    pick.iter()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// "1 movie", "3 movies".
pub fn count(n: i64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// File name from a path.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Folder part of a path.
pub fn parent(path: &str) -> &str {
    path.rfind(['/', '\\']).map_or("", |i| &path[..i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1_500), "1.5 KB");
        assert_eq!(bytes(734_000_000_000), "734 GB");
        assert_eq!(bytes(3_210_000_000_000), "3.2 TB");
        assert_eq!(initials("The Dark Knight"), "DK");
        assert_eq!(initials("Alien"), "A");
        assert_eq!(initials("The"), "T");
        assert_eq!(initials("1917"), "1");
        assert_eq!(
            file_name("/mnt/media1/Movies/Alien (1979)/Alien (1979).mkv"),
            "Alien (1979).mkv"
        );
        assert_eq!(
            parent("/mnt/media1/Movies/Alien (1979)/Alien (1979).mkv"),
            "/mnt/media1/Movies/Alien (1979)"
        );
    }
}
