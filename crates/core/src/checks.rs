//! Library checks that fill the `problems` table (docs/BUILD_SPEC.md, "Checks").
//!
//! Pure functions over catalog rows: no file system access. The service
//! computes `quick_hash` for duplicate candidates ([`needs_hash`]) before
//! calling [`run_checks`], so exact copies can be told apart.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::catalog::GameRecord;
use crate::model::{Drive, DriveRole, FileKind, FileRecord, GameKind};
use crate::parser::{self, Area, ParseRules, VIDEO_EXTS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    Duplicate,
    SplitShow,
    WrongDrive,
    MissingEpisode,
    Naming,
    OrphanSubtitle,
    PlexUnmatched,
    PlexMissing,
    GameDuplicate,
    GameBroken,
    OrphanPrefix,
    RomUnknown,
}

impl ProblemKind {
    pub const ALL: [ProblemKind; 12] = [
        ProblemKind::Duplicate,
        ProblemKind::SplitShow,
        ProblemKind::WrongDrive,
        ProblemKind::MissingEpisode,
        ProblemKind::Naming,
        ProblemKind::OrphanSubtitle,
        ProblemKind::PlexUnmatched,
        ProblemKind::PlexMissing,
        ProblemKind::GameDuplicate,
        ProblemKind::GameBroken,
        ProblemKind::OrphanPrefix,
        ProblemKind::RomUnknown,
    ];

    /// Kinds produced by [`run_checks`] (the Plex kinds come from the Plex sync).
    pub const LOCAL: [ProblemKind; 6] = [
        ProblemKind::Duplicate,
        ProblemKind::SplitShow,
        ProblemKind::WrongDrive,
        ProblemKind::MissingEpisode,
        ProblemKind::Naming,
        ProblemKind::OrphanSubtitle,
    ];

    /// Kinds produced by [`run_game_checks`].
    pub const GAMES: [ProblemKind; 4] = [
        ProblemKind::GameDuplicate,
        ProblemKind::GameBroken,
        ProblemKind::OrphanPrefix,
        ProblemKind::RomUnknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ProblemKind::Duplicate => "duplicate",
            ProblemKind::SplitShow => "split_show",
            ProblemKind::WrongDrive => "wrong_drive",
            ProblemKind::MissingEpisode => "missing_episode",
            ProblemKind::Naming => "naming",
            ProblemKind::OrphanSubtitle => "orphan_subtitle",
            ProblemKind::PlexUnmatched => "plex_unmatched",
            ProblemKind::PlexMissing => "plex_missing",
            ProblemKind::GameDuplicate => "game_duplicate",
            ProblemKind::GameBroken => "game_broken",
            ProblemKind::OrphanPrefix => "orphan_prefix",
            ProblemKind::RomUnknown => "rom_unknown",
        }
    }
}

impl fmt::Display for ProblemKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProblemKind {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        ProblemKind::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| Error::InvalidValue(format!("problem kind {s:?}")))
    }
}

/// A problem found by a check, before it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemDraft {
    pub kind: ProblemKind,
    pub title_id: Option<String>,
    /// Stable identity, so a dismissal survives rescans. See [`fingerprint`].
    pub fingerprint: String,
    pub detail: String,
    pub file_ids: Vec<i64>,
}

impl ProblemDraft {
    fn new(
        kind: ProblemKind,
        title_id: Option<&str>,
        subject: &[String],
        detail: String,
        file_ids: Vec<i64>,
    ) -> Self {
        Self {
            kind,
            title_id: title_id.map(str::to_string),
            fingerprint: fingerprint(kind, title_id, subject),
            detail,
            file_ids,
        }
    }
}

/// blake3 of the kind, title id and subject (what the problem is about:
/// usually the files involved, as `drive_id:rel_path`, sorted).
pub fn fingerprint(kind: ProblemKind, title_id: Option<&str>, subject: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(kind.as_str().as_bytes());
    h.update(b"\0");
    h.update(title_id.unwrap_or("").as_bytes());
    for s in subject {
        h.update(b"\0");
        h.update(s.as_bytes());
    }
    h.finalize().to_hex()[..32].to_string()
}

fn is_video(f: &FileRecord) -> bool {
    f.kind != FileKind::Subtitle && VIDEO_EXTS.contains(&f.ext.as_str())
}

fn file_ref(f: &FileRecord) -> String {
    format!("{}:{}", f.drive_id, f.rel_path)
}

/// Key of one duplicate group: a movie, or one episode of a show.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum DupKey {
    Movie(String),
    Episode(String, i32, i32),
}

fn dup_keys(f: &FileRecord) -> Vec<DupKey> {
    let Some(id) = f.title_id.clone() else {
        return Vec::new();
    };
    match (f.kind, f.season, f.episode) {
        (FileKind::Movie, _, _) => vec![DupKey::Movie(id)],
        (FileKind::Episode, Some(s), Some(e)) => {
            let end = f.episode_end.unwrap_or(e).max(e);
            (e..=end)
                .map(|n| DupKey::Episode(id.clone(), s, n))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn duplicate_groups(files: &[FileRecord]) -> BTreeMap<DupKey, Vec<&FileRecord>> {
    let mut groups: BTreeMap<DupKey, Vec<&FileRecord>> = BTreeMap::new();
    for f in files.iter().filter(|f| is_video(f)) {
        for k in dup_keys(f) {
            groups.entry(k).or_default().push(f);
        }
    }
    groups.retain(|_, v| v.len() > 1);
    groups
}

/// Ids of files that need a `quick_hash` to decide whether a duplicate is an
/// exact copy: files in a duplicate group that share their size with another
/// file in the group and have no hash yet.
pub fn needs_hash(files: &[FileRecord]) -> Vec<i64> {
    let mut ids = BTreeSet::new();
    for group in duplicate_groups(files).values() {
        for f in group {
            let same_size = group
                .iter()
                .any(|o| o.id != f.id && o.size_bytes == f.size_bytes);
            if same_size && f.quick_hash.is_none() {
                ids.insert(f.id);
            }
        }
    }
    ids.into_iter().collect()
}

/// Run every local check over the whole catalog.
pub fn run_checks(files: &[FileRecord], drives: &[Drive], rules: &ParseRules) -> Vec<ProblemDraft> {
    let labels: HashMap<i64, &str> = drives.iter().map(|d| (d.id, d.label.as_str())).collect();
    let roles: HashMap<i64, DriveRole> = drives.iter().map(|d| (d.id, d.role)).collect();
    let where_is = |f: &FileRecord| {
        format!(
            "{}: {}",
            labels.get(&f.drive_id).copied().unwrap_or("?"),
            f.rel_path
        )
    };

    let mut out = Vec::new();
    check_duplicates(files, &where_is, &mut out);
    check_split_shows(files, &labels, &mut out);
    check_wrong_drive(files, &roles, &labels, &mut out);
    check_missing_episodes(files, &mut out);
    check_naming(files, rules, &where_is, &mut out);
    check_orphan_subtitles(files, &where_is, &mut out);

    // Fingerprints must be unique; keep the first of any repeat.
    let mut seen = BTreeSet::new();
    out.retain(|p| seen.insert(p.fingerprint.clone()));
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenGame {
    pub source: String,
    pub title: String,
    pub title_key: String,
    pub install_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanPrefix {
    pub source: String,
    pub prefix_path: String,
    pub size_bytes: i64,
}

/// Run the v2 games checks over catalogued games, broken entries, and orphan prefixes.
pub fn run_game_checks(
    games: &[GameRecord],
    broken: &[BrokenGame],
    orphan_prefixes: &[OrphanPrefix],
) -> Vec<ProblemDraft> {
    let mut out = Vec::new();

    // 1. game_duplicate (PC: same title_key across >= 2 installs; ROM: same title_key + system + region)
    let mut pc_by_key: BTreeMap<&str, Vec<&GameRecord>> = BTreeMap::new();
    let mut rom_by_key: BTreeMap<(&str, &str, &str), Vec<&GameRecord>> = BTreeMap::new();
    for g in games {
        if g.title_key.is_empty() {
            continue;
        }
        match g.kind {
            GameKind::Pc => pc_by_key.entry(g.title_key.as_str()).or_default().push(g),
            GameKind::Emulated => {
                let sys = g.system.as_deref().unwrap_or("unknown");
                let reg = g.region.as_deref().unwrap_or("");
                rom_by_key
                    .entry((g.title_key.as_str(), sys, reg))
                    .or_default()
                    .push(g);
            }
        }
    }

    for (key, group) in pc_by_key {
        if group.len() < 2 {
            continue;
        }
        let mut subject: Vec<String> = group
            .iter()
            .map(|g| format!("{}:{}", g.source.as_str(), g.source_id))
            .collect();
        subject.sort();
        let places: Vec<String> = group
            .iter()
            .map(|g| format!("{} ({})", g.source.label(), g.install_path))
            .collect();
        let title_id = format!("g-{key}");
        out.push(ProblemDraft::new(
            ProblemKind::GameDuplicate,
            Some(&title_id),
            &subject,
            format!("{} is installed in {} places: {}", group[0].title, group.len(), places.join("; ")),
            Vec::new(),
        ));
    }

    for ((key, sys, reg), group) in rom_by_key {
        if group.len() < 2 {
            continue;
        }
        let mut subject: Vec<String> = group
            .iter()
            .map(|g| format!("{}:{}", g.source.as_str(), g.source_id))
            .collect();
        subject.sort();
        let paths: Vec<&str> = group.iter().map(|g| g.install_path.as_str()).collect();
        let reg_note = if reg.is_empty() {
            String::new()
        } else {
            format!(" ({reg})")
        };
        let title_id = format!("g-{key}");
        out.push(ProblemDraft::new(
            ProblemKind::GameDuplicate,
            Some(&title_id),
            &subject,
            format!(
                "{}{reg_note} [{sys}] appears in {} ROM locations: {}",
                group[0].title,
                group.len(),
                paths.join("; ")
            ),
            Vec::new(),
        ));
    }

    // 2. rom_unknown
    for g in games {
        if g.kind == GameKind::Emulated
            && matches!(g.system.as_deref(), None | Some("unknown"))
        {
            out.push(ProblemDraft::new(
                ProblemKind::RomUnknown,
                None,
                &[g.install_path.clone()],
                format!("Unknown ROM system for {}", g.install_path),
                Vec::new(),
            ));
        }
    }

    // 3. game_broken
    for b in broken {
        let tid = (!b.title_key.is_empty()).then(|| format!("g-{}", b.title_key));
        out.push(ProblemDraft::new(
            ProblemKind::GameBroken,
            tid.as_deref(),
            &[b.install_path.clone()],
            format!(
                "{}: {} points to missing path {}",
                b.source, b.title, b.install_path
            ),
            Vec::new(),
        ));
    }

    // 4. orphan_prefix
    for o in orphan_prefixes {
        let mib = o.size_bytes / (1024 * 1024);
        out.push(ProblemDraft::new(
            ProblemKind::OrphanPrefix,
            None,
            &[o.prefix_path.clone()],
            format!(
                "Leftover {} prefix ({} MiB) with no installed game: {}",
                o.source, mib, o.prefix_path
            ),
            Vec::new(),
        ));
    }

    let mut seen = BTreeSet::new();
    out.retain(|p| seen.insert(p.fingerprint.clone()));
    out
}

fn movie_label(f: &FileRecord) -> String {
    let title = f.title.as_deref().unwrap_or("?");
    match f.year {
        Some(y) => format!("{title} ({y})"),
        None => title.to_string(),
    }
}

fn check_duplicates(
    files: &[FileRecord],
    where_is: &dyn Fn(&FileRecord) -> String,
    out: &mut Vec<ProblemDraft>,
) {
    for (key, group) in duplicate_groups(files) {
        let first = group[0];
        let (title_id, label, key_text) = match &key {
            DupKey::Movie(id) => (id.as_str(), movie_label(first), id.clone()),
            DupKey::Episode(id, s, e) => (
                id.as_str(),
                format!("{} S{s:02}E{e:02}", first.title.as_deref().unwrap_or("?")),
                format!("{id}:{s}:{e}"),
            ),
        };
        let exact = group.iter().all(|f| {
            f.size_bytes == first.size_bytes
                && f.quick_hash.is_some()
                && f.quick_hash == first.quick_hash
        });
        let mut subject: Vec<String> = group.iter().map(|f| file_ref(f)).collect();
        subject.sort();
        subject.insert(0, key_text);
        let places: Vec<String> = group.iter().map(|f| where_is(f)).collect();
        let detail = format!(
            "{label}: {} copies{}. {}",
            group.len(),
            if exact { " (exact copy)" } else { "" },
            places.join("; ")
        );
        out.push(ProblemDraft::new(
            ProblemKind::Duplicate,
            Some(title_id),
            &subject,
            detail,
            group.iter().map(|f| f.id).collect(),
        ));
    }
}

fn check_split_shows(
    files: &[FileRecord],
    labels: &HashMap<i64, &str>,
    out: &mut Vec<ProblemDraft>,
) {
    let mut shows: BTreeMap<&str, Vec<&FileRecord>> = BTreeMap::new();
    for f in files.iter().filter(|f| f.kind == FileKind::Episode) {
        if let Some(id) = f.title_id.as_deref() {
            shows.entry(id).or_default().push(f);
        }
    }
    for (id, eps) in shows {
        let mut per_drive: BTreeMap<i64, usize> = BTreeMap::new();
        for f in &eps {
            *per_drive.entry(f.drive_id).or_default() += 1;
        }
        if per_drive.len() < 2 {
            continue;
        }
        // Subject is the set of drives, not files, so a new episode does not
        // bring back a dismissed problem.
        let subject: Vec<String> = per_drive.keys().map(|d| format!("drive:{d}")).collect();
        let counts: Vec<String> = per_drive
            .iter()
            .map(|(d, n)| format!("{n} on {}", labels.get(d).copied().unwrap_or("?")))
            .collect();
        let show = eps[0].title.as_deref().unwrap_or("?");
        let detail = format!(
            "{show}: episode files on {} drives ({})",
            per_drive.len(),
            counts.join(", ")
        );
        out.push(ProblemDraft::new(
            ProblemKind::SplitShow,
            Some(id),
            &subject,
            detail,
            eps.iter().map(|f| f.id).collect(),
        ));
    }
}

fn check_wrong_drive(
    files: &[FileRecord],
    roles: &HashMap<i64, DriveRole>,
    labels: &HashMap<i64, &str>,
    out: &mut Vec<ProblemDraft>,
) {
    let mut by_title: BTreeMap<&str, Vec<&FileRecord>> = BTreeMap::new();
    for f in files.iter().filter(|f| is_video(f)) {
        let role = roles.get(&f.drive_id).copied().unwrap_or_default();
        let wrong = matches!(
            (f.kind, role),
            (FileKind::Movie, DriveRole::Tv) | (FileKind::Episode, DriveRole::Movies)
        );
        if let (true, Some(id)) = (wrong, f.title_id.as_deref()) {
            by_title.entry(id).or_default().push(f);
        }
    }
    for (id, group) in by_title {
        let first = group[0];
        let drives: BTreeSet<&str> = group
            .iter()
            .map(|f| labels.get(&f.drive_id).copied().unwrap_or("?"))
            .collect();
        let drives = drives.into_iter().collect::<Vec<_>>().join(", ");
        let detail = match first.kind {
            FileKind::Movie => format!("{} is on {drives}, a TV drive", movie_label(first)),
            _ => format!(
                "{}: {} episode file{} on {drives}, a movie drive",
                first.title.as_deref().unwrap_or("?"),
                group.len(),
                if group.len() == 1 { "" } else { "s" }
            ),
        };
        let mut subject: Vec<String> = group.iter().map(|f| file_ref(f)).collect();
        subject.sort();
        out.push(ProblemDraft::new(
            ProblemKind::WrongDrive,
            Some(id),
            &subject,
            detail,
            group.iter().map(|f| f.id).collect(),
        ));
    }
}

fn check_missing_episodes(files: &[FileRecord], out: &mut Vec<ProblemDraft>) {
    // (show id, season) -> episode numbers present, and the show name.
    let mut seasons: BTreeMap<(&str, i32), (BTreeSet<i32>, &str)> = BTreeMap::new();
    for f in files.iter().filter(|f| f.kind == FileKind::Episode) {
        let (Some(id), Some(s), Some(e)) = (f.title_id.as_deref(), f.season, f.episode) else {
            continue;
        };
        if s == 0 {
            continue; // specials are usually incomplete on purpose
        }
        let entry = seasons
            .entry((id, s))
            .or_insert_with(|| (BTreeSet::new(), f.title.as_deref().unwrap_or("?")));
        entry.0.extend(e..=f.episode_end.unwrap_or(e).max(e));
    }
    for ((id, season), (present, show)) in seasons {
        let (Some(&lo), Some(&hi)) = (present.first(), present.last()) else {
            continue;
        };
        let missing: Vec<i32> = (lo..=hi).filter(|e| !present.contains(e)).collect();
        if missing.is_empty() {
            continue;
        }
        let list: Vec<String> = missing.iter().map(|e| format!("E{e:02}")).collect();
        let subject = vec![format!("S{season}"), list.join(",")];
        let detail = format!("{show} season {season}: missing {}", list.join(", "));
        out.push(ProblemDraft::new(
            ProblemKind::MissingEpisode,
            Some(id),
            &subject,
            detail,
            Vec::new(),
        ));
    }
}

fn check_naming(
    files: &[FileRecord],
    rules: &ParseRules,
    where_is: &dyn Fn(&FileRecord) -> String,
    out: &mut Vec<ProblemDraft>,
) {
    for f in files.iter().filter(|f| is_video(f)) {
        let area = parser::area_of(&f.rel_path, rules);
        let mut reasons = Vec::new();
        match f.kind {
            FileKind::Movie if f.year.is_none() => reasons.push("movie has no year"),
            FileKind::Episode if f.episode.is_none() => reasons.push("episode has no SxxEyy code"),
            FileKind::Unknown => reasons.push("not recognized as a movie or episode"),
            _ => {}
        }
        match (area, f.kind) {
            (Area::Other, _) => reasons.push("outside the movie and TV folders"),
            (Area::Movies, FileKind::Episode) => reasons.push("episode inside a movie folder"),
            _ => {}
        }
        if reasons.is_empty() {
            continue;
        }
        let subject = vec![file_ref(f), reasons.join(",")];
        let detail = format!("{}: {}", where_is(f), reasons.join("; "));
        out.push(ProblemDraft::new(
            ProblemKind::Naming,
            f.title_id.as_deref(),
            &subject,
            detail,
            vec![f.id],
        ));
    }
}

fn split_dir(rel_path: &str) -> (&str, &str) {
    match rel_path.rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("", rel_path),
    }
}

fn file_stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn check_orphan_subtitles(
    files: &[FileRecord],
    where_is: &dyn Fn(&FileRecord) -> String,
    out: &mut Vec<ProblemDraft>,
) {
    // (drive, folder) -> lowercase video stems
    let mut videos: HashMap<(i64, &str), BTreeSet<String>> = HashMap::new();
    for f in files.iter().filter(|f| is_video(f)) {
        let (dir, name) = split_dir(&f.rel_path);
        videos
            .entry((f.drive_id, dir))
            .or_default()
            .insert(file_stem(name).to_lowercase());
    }
    for f in files
        .iter()
        .filter(|f| f.kind == FileKind::Subtitle || parser::SUBTITLE_EXTS.contains(&f.ext.as_str()))
    {
        let (dir, name) = split_dir(&f.rel_path);
        let base = parser::strip_subtitle_flags(file_stem(name)).to_lowercase();
        let has_video = videos
            .get(&(f.drive_id, dir))
            .is_some_and(|stems| stems.contains(&base));
        if !has_video {
            let detail = format!("{}: no video named \"{base}\" in this folder", where_is(f));
            out.push(ProblemDraft::new(
                ProblemKind::OrphanSubtitle,
                f.title_id.as_deref(),
                &[file_ref(f)],
                detail,
                vec![f.id],
            ));
        }
    }
}

/// Input for [`plex_checks`].
pub struct PlexCheckInput<'a> {
    pub files: &'a [FileRecord],
    pub drives: &'a [Drive],
    pub parts: &'a [crate::catalog::PlexPart],
    /// Host folders of the Plex libraries (mapped section locations). Only
    /// files under these can be "not in Plex".
    pub host_locations: &'a [String],
    /// Files modified after this (Unix seconds) are skipped: Plex may not
    /// have scanned them yet.
    pub newer_than: i64,
    pub rules: &'a ParseRules,
}

/// `plex_unmatched` and `plex_missing`. Parts with no host path are not
/// judged (the caller reports them once as a path-mapping warning).
pub fn plex_checks(input: &PlexCheckInput<'_>) -> Vec<ProblemDraft> {
    let drives: HashMap<i64, &Drive> = input.drives.iter().map(|d| (d.id, d)).collect();
    let in_plex: BTreeSet<&str> = input
        .parts
        .iter()
        .filter_map(|p| p.host_path.as_deref())
        .collect();
    let under = |path: &str, root: &str| {
        let root = root.trim_end_matches('/');
        path.len() > root.len() && path.starts_with(root) && path.as_bytes()[root.len()] == b'/'
    };
    let mut out = Vec::new();
    let mut on_disk: BTreeSet<String> = BTreeSet::new();

    for f in input.files {
        let Some(d) = drives.get(&f.drive_id) else {
            continue;
        };
        let abs = d.abs_path(&f.rel_path);
        let video = is_video(f);
        if video
            && f.mtime <= input.newer_than
            && !in_plex.contains(abs.as_str())
            && input.host_locations.iter().any(|l| under(&abs, l))
        {
            let detail = format!("{}: {} is not in Plex", d.label, f.rel_path);
            out.push(ProblemDraft::new(
                ProblemKind::PlexUnmatched,
                f.title_id.as_deref(),
                &[file_ref(f)],
                detail,
                vec![f.id],
            ));
        }
        on_disk.insert(abs);
    }

    for p in input.parts {
        let Some(host) = p.host_path.as_deref() else {
            continue;
        };
        if on_disk.contains(host) {
            continue;
        }
        // Only judge files on a mounted drive we know: an unplugged drive's
        // files are expected to be missing.
        let Some(d) = input
            .drives
            .iter()
            .filter(|d| under(host, &d.root))
            .max_by_key(|d| d.root.len())
        else {
            continue;
        };
        if !d.mounted {
            continue;
        }
        let rel = &host[d.root.trim_end_matches('/').len() + 1..];
        let title_id = parser::parse_path(rel, input.rules).title_id;
        let detail = format!("Plex lists {host}, but the file is not on {}", d.label);
        out.push(ProblemDraft::new(
            ProblemKind::PlexMissing,
            title_id.as_deref(),
            &[host.to_string()],
            detail,
            Vec::new(),
        ));
    }

    let mut seen = BTreeSet::new();
    out.retain(|p| seen.insert(p.fingerprint.clone()));
    out
}
