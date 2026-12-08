//! Full scans, live updates from the watcher, and problem refresh.
//!
//! Read-only: this module opens media files only to read (for `quick_hash`)
//! and never writes, renames or deletes anything on a drive.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use mediaorg_api::settings::{DriveSetting, LibrarySettings};
use mediaorg_core::catalog::NewDrive;
use mediaorg_core::checks::{ProblemKind, needs_hash, run_checks};
use mediaorg_core::parser::{ParseRules, parse_path};
use mediaorg_core::{Drive, NewFile, Scanner};
use walkdir::WalkDir;

use crate::platform::MountState;
use crate::state::{AppState, Shared, blocking, now};

/// A media file found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub rel_path: String,
    pub size: i64,
    pub mtime: i64,
}

/// File filter built from the library settings.
pub struct Filter {
    extensions: HashSet<String>,
    ignore: GlobSet,
}

impl Filter {
    pub fn new(lib: &LibrarySettings) -> Result<Self> {
        let mut b = GlobSetBuilder::new();
        for pattern in &lib.ignore {
            let glob = GlobBuilder::new(pattern)
                .case_insensitive(true)
                .literal_separator(true)
                .build()
                .with_context(|| format!("bad ignore pattern {pattern:?}"))?;
            b.add(glob);
        }
        Ok(Self {
            extensions: lib
                .extensions
                .iter()
                .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
                .collect(),
            ignore: b.build()?,
        })
    }

    /// A folder is skipped when it, or anything inside it, matches.
    fn skips_dir(&self, rel: &str) -> bool {
        self.ignore.is_match(rel) || self.ignore.is_match(format!("{rel}/x"))
    }

    fn wants_file(&self, rel: &str) -> bool {
        let ext = rel
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        self.extensions.contains(&ext) && !self.ignore.is_match(rel)
    }

    /// Whether any part of `rel` is ignored (for live events).
    fn ignores(&self, rel: &str) -> bool {
        let mut acc = String::new();
        let parts: Vec<&str> = rel.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            let last = i + 1 == parts.len();
            if (!last && self.skips_dir(&acc)) || (last && self.ignore.is_match(&acc)) {
                return true;
            }
        }
        false
    }
}

fn rel_of(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let s = rel.to_string_lossy().replace('\\', "/");
    (!s.is_empty()).then_some(s)
}

fn mtime_of(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Walk `root` (or the folder `sub` inside it). Symlinks are never followed
/// or catalogued. Unreadable paths are returned as errors and skipped.
pub fn walk(root: &Path, sub: Option<&str>, filter: &Filter) -> (Vec<Entry>, Vec<String>) {
    let start = match sub {
        Some(s) => root.join(s),
        None => root.to_path_buf(),
    };
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let walker = WalkDir::new(&start)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 && sub.is_none() {
                return true;
            }
            match rel_of(root, e.path()) {
                Some(rel) if e.file_type().is_dir() => !filter.skips_dir(&rel),
                _ => true,
            }
        });
    for item in walker {
        let e = match item {
            Ok(e) => e,
            Err(err) => {
                errors.push(err.to_string());
                continue;
            }
        };
        if !e.file_type().is_file() {
            continue; // folders, symlinks, devices
        }
        let Some(rel) = rel_of(root, e.path()) else {
            continue;
        };
        if !filter.wants_file(&rel) {
            continue;
        }
        match e.metadata() {
            Ok(meta) => entries.push(Entry {
                rel_path: rel,
                size: meta.len() as i64,
                mtime: mtime_of(&meta),
            }),
            Err(err) => errors.push(format!("{rel}: {err}")),
        }
    }
    (entries, errors)
}

pub fn new_file(drive_id: i64, e: &Entry, rules: &ParseRules) -> NewFile {
    let p = parse_path(&e.rel_path, rules);
    NewFile {
        drive_id,
        rel_path: e.rel_path.clone(),
        size_bytes: e.size,
        mtime: e.mtime,
        ext: p.ext,
        kind: p.kind,
        title_key: p.title_key,
        title_id: p.title_id,
        title: p.title,
        year: p.year,
        season: p.season,
        episode: p.episode,
        episode_end: p.episode_end,
    }
}

/// Make the catalog's drives match the settings. Drives are matched by UUID,
/// then label, then root; drives no longer in settings are removed from the
/// catalog (their files are untouched on disk).
pub fn sync_drives(state: &AppState) -> Result<Vec<(DriveSetting, Drive)>> {
    let settings = state.settings();
    state.db(|c| {
        let mut existing = c.drives()?;
        let mut out = Vec::new();
        for s in &settings.drives {
            let pos = existing
                .iter()
                .position(|d| s.uuid.is_some() && d.uuid == s.uuid && d.root == s.root)
                .or_else(|| existing.iter().position(|d| d.label == s.label))
                .or_else(|| existing.iter().position(|d| d.root == s.root))
                .or_else(|| existing.iter().position(|d| s.uuid.is_some() && d.uuid == s.uuid));
            let fields = NewDrive {
                label: s.label.clone(),
                root: s.root.clone(),
                uuid: s.uuid.clone(),
                role: s.role,
                mounted: false,
            };
            let id = match pos {
                Some(i) => {
                    let d = existing.remove(i);
                    if d.label != s.label
                        || d.root != s.root
                        || d.uuid != s.uuid
                        || d.role != s.role
                    {
                        c.update_drive(d.id, &fields)?;
                    }
                    d.id
                }
                None => c.add_drive(&fields)?,
            };
            if let Some(d) = c.drive(id)? {
                out.push((s.clone(), d));
            }
        }
        for gone in existing {
            c.remove_drive(gone.id)?;
        }
        Ok(out)
    })
}

/// Probe a drive and record changes (mounted flag, new mount point).
/// Returns the root to use when mounted. Logs a change of state.
pub fn check_mount(
    state: &AppState,
    setting: &DriveSetting,
    drive: &Drive,
) -> Result<Option<String>> {
    let probe = state.probe.probe(&drive.root, drive.uuid.as_deref());
    match probe {
        MountState::Mounted { root } => {
            if root != drive.root {
                state.db(|c| c.set_drive_root(drive.id, &root))?;
                update_setting_root(state, &setting.label, &root)?;
                state.log(
                    "drive",
                    &format!(
                        "{}: now mounted at {root} (was {})",
                        drive.label, drive.root
                    ),
                );
            }
            if !drive.mounted {
                state.db(|c| c.set_drive_mounted(drive.id, true))?;
                state.log("drive", &format!("{}: mounted at {root}", drive.label));
            }
            Ok(Some(root))
        }
        MountState::NotMounted => {
            if drive.mounted {
                state.db(|c| c.set_drive_mounted(drive.id, false))?;
                let note = if setting.removable {
                    " (may be unplugged)"
                } else {
                    ""
                };
                state.log(
                    "drive",
                    &format!(
                        "{}: not mounted{note}; its catalog entries are kept",
                        drive.label
                    ),
                );
            }
            Ok(None)
        }
    }
}

fn update_setting_root(state: &AppState, label: &str, root: &str) -> Result<()> {
    let mut s = state.settings();
    if let Some(d) = s.drives.iter_mut().find(|d| d.label == label) {
        d.root = root.to_string();
        crate::config::save_settings(&state.settings_path, &s)?;
        state.set_settings(s);
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanCounts {
    pub files: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

/// Write one drive's walk results to the catalog in a single transaction.
fn apply_full(
    state: &AppState,
    drive_id: i64,
    entries: &[Entry],
    rules: &ParseRules,
    started: &str,
) -> Result<ScanCounts> {
    state.db(|c| {
        c.transaction(|c| {
            let known = c.file_stats(drive_id)?;
            let mut counts = ScanCounts {
                files: entries.len(),
                ..Default::default()
            };
            for e in entries {
                match known.get(&e.rel_path) {
                    Some(&(size, mtime)) if size == e.size && mtime == e.mtime => {
                        c.touch_file(drive_id, &e.rel_path, started)?;
                    }
                    other => {
                        c.upsert_file(&new_file(drive_id, e, rules), started)?;
                        if other.is_some() {
                            counts.changed += 1;
                        } else {
                            counts.added += 1;
                        }
                    }
                }
            }
            counts.removed = c.remove_unseen(drive_id, started)?;
            c.set_drive_last_scan(drive_id, started)?;
            Ok(counts)
        })
    })
}

pub struct MediaScanner;

impl mediaorg_core::Scanner<AppState> for MediaScanner {
    fn name(&self) -> &'static str {
        "media"
    }

    fn scan(&self, ctx: &AppState) -> mediaorg_core::Result<mediaorg_core::ScanOutput> {
        let counts = scan_media_blocking(ctx)
            .map_err(|e| mediaorg_core::Error::Scan(format!("{e:#}")))?;
        Ok(mediaorg_core::ScanOutput {
            files: counts.files,
            added: counts.added,
            changed: counts.changed,
            removed: counts.removed,
        })
    }
}

/// Full scan of every mounted drive, then problem refresh. Waits if a scan
/// is already running.
pub async fn full_scan(state: Shared) -> Result<()> {
    let _guard = state.scan_lock.lock().await;
    state.scan_cancel.store(false, Ordering::Relaxed);
    state.scanning.store(true, Ordering::Relaxed);
    let result = blocking({
        let state = state.clone();
        move || full_scan_blocking(&state)
    })
    .await;
    state.scanning.store(false, Ordering::Relaxed);
    let cancelled = state.scan_cancel.swap(false, Ordering::Relaxed);
    if let Err(e) = &result {
        state.log("error", &format!("full scan failed: {e:#}"));
    }
    drop(_guard);
    if !cancelled && result.is_ok() && state.roles.media && state.settings().plex.enabled {
        let st = state.clone();
        tokio::spawn(async move {
            let _ = crate::plex::sync(st).await;
        });
    }
    result
}

fn full_scan_blocking(state: &AppState) -> Result<()> {
    if state.roles.media {
        MediaScanner
            .scan(state)
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    if state.roles.games {
        crate::games::GamesScanner
            .scan(state)
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    }
    Ok(())
}

fn scan_media_blocking(state: &AppState) -> Result<ScanCounts> {
    let settings = state.settings();
    let filter = Filter::new(&settings.library)?;
    let rules = state.rules();
    let drives = sync_drives(state)?;
    let mut total = ScanCounts::default();
    let mut mount_changed = false;
    for (setting, drive) in &drives {
        if state.is_scan_cancelled() {
            state.log("scan", "media: scan stopped");
            return Ok(total);
        }
        let was_mounted = drive.mounted;
        let Some(root) = check_mount(state, setting, drive)? else {
            mount_changed |= was_mounted;
            continue;
        };
        mount_changed |= !was_mounted;
        let started = now();
        let clock = Instant::now();
        let (entries, errors) = walk(Path::new(&root), None, &filter);
        for e in errors.iter().take(20) {
            tracing::warn!(drive = %drive.label, "skipped: {e}");
        }
        if !errors.is_empty() {
            state.log(
                "error",
                &format!("{}: {} unreadable paths skipped", drive.label, errors.len()),
            );
        }
        // Second guard: a mounted drive that suddenly has no files is treated
        // as unmounted rather than emptied.
        let known = state.db(|c| c.file_count(Some(drive.id)))?;
        if entries.is_empty() && known > 0 {
            state.db(|c| c.set_drive_mounted(drive.id, false))?;
            state.log(
                "drive",
                &format!(
                    "{}: no files found at {root}; treated as unmounted, catalog kept",
                    drive.label
                ),
            );
            mount_changed = true;
            continue;
        }
        let counts = apply_full(state, drive.id, &entries, &rules, &started)?;
        total.files += counts.files;
        total.added += counts.added;
        total.changed += counts.changed;
        total.removed += counts.removed;
        if let Some((total_bytes, free)) = crate::platform::space(Path::new(&root)) {
            state.db(|c| c.set_drive_space(drive.id, total_bytes, free))?;
        }
        state.log(
            "scan",
            &format!(
                "{}: full scan, {} files ({} added, {} changed, {} removed) in {:.1} s",
                drive.label,
                counts.files,
                counts.added,
                counts.changed,
                counts.removed,
                clock.elapsed().as_secs_f32()
            ),
        );
    }
    if mount_changed {
        state.watch_restart.notify_one();
    }
    refresh_problems(state)?;
    Ok(total)
}

/// Apply live changes for `paths` (absolute paths from the watcher).
pub fn apply_paths(state: &AppState, paths: &[PathBuf]) -> Result<ScanCounts> {
    let settings = state.settings();
    let filter = Filter::new(&settings.library)?;
    let rules = state.rules();
    let drives = sync_drives(state)?;
    let mut total = ScanCounts::default();
    let mut per_drive: BTreeMap<String, (ScanCounts, Vec<String>)> = BTreeMap::new();

    let unique: HashSet<&PathBuf> = paths.iter().collect();
    let mut sorted: Vec<&PathBuf> = unique.into_iter().collect();
    sorted.sort();
    for path in sorted {
        // Longest matching root wins.
        let Some((setting, drive)) = drives
            .iter()
            .filter(|(_, d)| d.mounted && path.starts_with(&d.root))
            .max_by_key(|(_, d)| d.root.len())
        else {
            continue;
        };
        let root = Path::new(&drive.root);
        let Some(rel) = rel_of(root, path) else {
            continue;
        };
        if filter.ignores(&rel) {
            continue;
        }
        let seen = now();
        let (counts, names) = per_drive.entry(drive.label.clone()).or_default();
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => {
                let (entries, _) = walk(root, Some(&rel), &filter);
                let c = apply_subtree(state, drive.id, &rel, &entries, &rules, &seen)?;
                counts.added += c.added;
                counts.changed += c.changed;
                counts.removed += c.removed;
            }
            Ok(meta) if meta.is_file() => {
                if !filter.wants_file(&rel) {
                    continue;
                }
                let e = Entry {
                    rel_path: rel.clone(),
                    size: meta.len() as i64,
                    mtime: mtime_of(&meta),
                };
                let before = state.db(|c| c.file(drive.id, &rel))?;
                if before
                    .as_ref()
                    .is_some_and(|b| b.size_bytes == e.size && b.mtime == e.mtime)
                {
                    continue;
                }
                state.db(|c| c.upsert_file(&new_file(drive.id, &e, &rules), &seen))?;
                if before.is_some() {
                    counts.changed += 1;
                } else {
                    counts.added += 1;
                    names.push(format!("added {rel}"));
                }
            }
            Ok(_) => {} // symlink or special file
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Gone. Make sure the drive itself is still there first.
                if check_mount(state, setting, drive)?.is_none() {
                    state.watch_restart.notify_one();
                    continue;
                }
                let n = state.db(|c| c.remove_under(drive.id, &rel))?;
                if n > 0 {
                    counts.removed += n;
                    names.push(format!("removed {rel}"));
                }
            }
            Err(e) => tracing::warn!("{}: {e}", path.display()),
        }
    }

    for (label, (c, names)) in &per_drive {
        if c.added + c.changed + c.removed == 0 {
            continue;
        }
        let msg = if names.len() == 1 && c.added + c.changed + c.removed == 1 {
            format!("{label}: {}", names[0])
        } else {
            format!(
                "{label}: {} added, {} changed, {} removed",
                c.added, c.changed, c.removed
            )
        };
        state.log("files", &msg);
        total.added += c.added;
        total.changed += c.changed;
        total.removed += c.removed;
    }
    if total.added + total.changed + total.removed > 0 {
        refresh_problems(state)?;
    }
    Ok(total)
}

fn apply_subtree(
    state: &AppState,
    drive_id: i64,
    prefix: &str,
    entries: &[Entry],
    rules: &ParseRules,
    seen: &str,
) -> Result<ScanCounts> {
    state.db(|c| {
        c.transaction(|c| {
            let mut counts = ScanCounts {
                files: entries.len(),
                ..Default::default()
            };
            for e in entries {
                match c.file(drive_id, &e.rel_path)? {
                    Some(f) if f.size_bytes == e.size && f.mtime == e.mtime => {
                        c.touch_file(drive_id, &e.rel_path, seen)?;
                    }
                    before => {
                        c.upsert_file(&new_file(drive_id, e, rules), seen)?;
                        if before.is_some() {
                            counts.changed += 1;
                        } else {
                            counts.added += 1;
                        }
                    }
                }
            }
            counts.removed = c.remove_unseen_under(drive_id, prefix, seen)?;
            Ok(counts)
        })
    })
}

/// blake3 of the size plus the first and last 1 MiB (the whole file when
/// it is 2 MiB or smaller).
pub fn quick_hash(path: &Path) -> std::io::Result<String> {
    const CHUNK: u64 = 1 << 20;
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let mut h = blake3::Hasher::new();
    h.update(&size.to_le_bytes());
    let mut buf = Vec::with_capacity(CHUNK as usize);
    if size <= 2 * CHUNK {
        f.read_to_end(&mut buf)?;
        h.update(&buf);
    } else {
        (&mut f).take(CHUNK).read_to_end(&mut buf)?;
        h.update(&buf);
        buf.clear();
        f.seek(SeekFrom::Start(size - CHUNK))?;
        f.take(CHUNK).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Hash duplicate candidates, run the checks and store the problems.
pub fn refresh_problems(state: &AppState) -> Result<()> {
    let (files, drives) = state.db(|c| Ok((c.all_files()?, c.drives()?)))?;
    let to_hash = needs_hash(&files);
    if !to_hash.is_empty() {
        let mut hashed = Vec::new();
        for id in &to_hash {
            let Some(f) = files.iter().find(|f| f.id == *id) else {
                continue;
            };
            let Some(d) = drives.iter().find(|d| d.id == f.drive_id && d.mounted) else {
                continue;
            };
            match quick_hash(Path::new(&d.abs_path(&f.rel_path))) {
                Ok(h) => hashed.push((*id, h)),
                Err(e) => tracing::warn!("hashing {}: {e}", f.rel_path),
            }
        }
        state.db(|c| {
            c.transaction(|c| {
                for (id, h) in &hashed {
                    c.set_quick_hash(*id, h)?;
                }
                Ok(())
            })
        })?;
    }
    let files = if to_hash.is_empty() {
        files
    } else {
        state.db(|c| c.all_files())?
    };
    let drafts = run_checks(&files, &drives, &state.rules());
    let (added, removed) =
        state.db(|c| c.replace_problems(&ProblemKind::LOCAL, &drafts, &now()))?;
    if added + removed > 0 {
        state.log(
            "problems",
            &format!("{added} new, {removed} resolved, {} open", drafts.len()),
        );
    }
    crate::plex::refresh_problems(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_patterns() {
        let f = Filter::new(&LibrarySettings::default()).unwrap();
        assert!(f.wants_file("Movies/Alien (1979)/Alien (1979).mkv"));
        assert!(f.wants_file("Movies/A/a.SRT"));
        assert!(!f.wants_file("Movies/A/poster.jpg"));
        assert!(!f.wants_file("Movies/A/alien-sample.mkv"));
        assert!(!f.wants_file("Movies/A/sample.mkv"));
        assert!(f.wants_file("Movies/Sample People (2001)/Sample People (2001).mkv"));
        assert!(f.skips_dir("Movies/A/Sample"));
        assert!(f.skips_dir(".Trash-1000"));
        assert!(f.skips_dir("lost+found"));
        assert!(!f.skips_dir("Movies"));
        assert!(f.ignores("Movies/A/Sample/clip.mkv"));
        assert!(f.ignores(".Trash-1000/x/y.mkv"));
        assert!(!f.ignores("Movies/A/a.mkv"));
    }

    #[test]
    fn quick_hash_small_and_large() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::write(&a, b"hello").unwrap();
        std::fs::write(&b, b"hello").unwrap();
        assert_eq!(quick_hash(&a).unwrap(), quick_hash(&b).unwrap());

        // Large files differing only in the middle hash the same (by design);
        // differing at the end do not.
        let mut big = vec![0u8; 3 << 20];
        std::fs::write(&a, &big).unwrap();
        big[(3 << 20) / 2] = 1;
        std::fs::write(&b, &big).unwrap();
        assert_eq!(quick_hash(&a).unwrap(), quick_hash(&b).unwrap());
        *big.last_mut().unwrap() = 1;
        std::fs::write(&b, &big).unwrap();
        assert_ne!(quick_hash(&a).unwrap(), quick_hash(&b).unwrap());
    }
}
