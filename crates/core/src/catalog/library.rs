//! Catalog queries used by the service: titles, drive usage, problems,
//! transactions and bulk file operations.

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Catalog, FILE_SELECT, NewDrive, collect, file_from_row, flatten};
use crate::checks::{ProblemDraft, ProblemKind};
use crate::model::FileRecord;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleKind {
    Movie,
    Show,
}

impl TitleKind {
    pub fn of_id(title_id: &str) -> TitleKind {
        if title_id.starts_with("s-") {
            TitleKind::Show
        } else {
            TitleKind::Movie
        }
    }
    fn id_prefix(self) -> &'static str {
        match self {
            TitleKind::Movie => "m-",
            TitleKind::Show => "s-",
        }
    }
}

/// Filters for [`Catalog::titles`].
#[derive(Debug, Clone, Default)]
pub struct TitleFilter {
    /// Substring of the title key (pass it through `normalize::title_key`).
    pub q: Option<String>,
    pub kind: Option<TitleKind>,
    /// Titles with at least one file on this drive.
    pub drive_id: Option<i64>,
    /// Only titles with an active (not dismissed) problem.
    pub problems_only: bool,
    /// Starting character: `"a"`..`"z"` or `"#"` for numbers/symbols.
    pub initial: Option<String>,
    pub limit: u32,
    pub offset: u32,
}

/// One movie or show, aggregated over its files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleRow {
    pub title_id: String,
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<i32>,
    pub season_count: i64,
    /// Video files (movies or episodes), not counting subtitles.
    pub video_count: i64,
    pub size_bytes: i64,
    pub drive_ids: Vec<i64>,
    pub problem_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowUsage {
    pub title_id: String,
    pub title: String,
    pub bytes: i64,
}

/// What fills one drive.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DriveUsage {
    pub file_count: i64,
    pub movie_count: i64,
    pub show_count: i64,
    pub movie_bytes: i64,
    pub tv_bytes: i64,
    /// Subtitles and unrecognized files.
    pub other_bytes: i64,
    /// Every show on the drive, largest first.
    pub shows: Vec<ShowUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub id: i64,
    pub kind: ProblemKind,
    pub title_id: Option<String>,
    pub fingerprint: String,
    pub detail: String,
    pub file_ids: Vec<i64>,
    pub created: String,
    pub dismissed: bool,
}

const PROBLEM_SELECT: &str =
    "SELECT id, kind, title_id, fingerprint, detail, file_ids, created, dismissed FROM problems";

fn problem_from_row(
    r: &rusqlite::Row<'_>,
) -> rusqlite::Result<std::result::Result<Problem, Error>> {
    let kind: String = r.get(1)?;
    let kind: ProblemKind = match kind.parse() {
        Ok(k) => k,
        Err(e) => return Ok(Err(e)),
    };
    let file_ids: Option<String> = r.get(5)?;
    let file_ids = file_ids
        .unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    Ok(Ok(Problem {
        id: r.get(0)?,
        kind,
        title_id: r.get(2)?,
        fingerprint: r.get(3)?,
        detail: r.get(4)?,
        file_ids,
        created: r.get(6)?,
        dismissed: r.get(7)?,
    }))
}

impl Catalog {
    /// Run `f` in one write transaction; rolled back if it returns an error.
    pub fn transaction<T>(&self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    // ----- drives -----

    pub fn update_drive(&self, id: i64, d: &NewDrive) -> Result<()> {
        self.conn.execute(
            "UPDATE drives SET label = ?2, root = ?3, uuid = ?4, role = ?5 WHERE id = ?1",
            params![id, d.label, d.root, d.uuid, d.role.as_str()],
        )?;
        Ok(())
    }

    /// Remove a drive and its files from the catalog (the drive itself is untouched).
    pub fn remove_drive(&self, id: i64) -> Result<()> {
        self.transaction(|c| {
            c.conn
                .execute("DELETE FROM files WHERE drive_id = ?1", [id])?;
            c.conn.execute("DELETE FROM drives WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn drive_usage(&self, drive_id: i64) -> Result<DriveUsage> {
        let mut u = self.conn.query_row(
            "SELECT COUNT(*),
                    COUNT(DISTINCT CASE WHEN kind = 'movie' THEN title_id END),
                    COUNT(DISTINCT CASE WHEN kind = 'episode' THEN title_id END),
                    COALESCE(SUM(CASE WHEN kind = 'movie' THEN size_bytes END), 0),
                    COALESCE(SUM(CASE WHEN kind = 'episode' THEN size_bytes END), 0),
                    COALESCE(SUM(CASE WHEN kind NOT IN ('movie', 'episode') THEN size_bytes END), 0)
             FROM files WHERE drive_id = ?1",
            [drive_id],
            |r| {
                Ok(DriveUsage {
                    file_count: r.get(0)?,
                    movie_count: r.get(1)?,
                    show_count: r.get(2)?,
                    movie_bytes: r.get(3)?,
                    tv_bytes: r.get(4)?,
                    other_bytes: r.get(5)?,
                    shows: Vec::new(),
                })
            },
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT title_id, MIN(title), SUM(size_bytes) AS bytes FROM files
             WHERE drive_id = ?1 AND kind = 'episode' AND title_id IS NOT NULL
             GROUP BY title_id ORDER BY bytes DESC",
        )?;
        let rows = stmt.query_map([drive_id], |r| {
            Ok(ShowUsage {
                title_id: r.get(0)?,
                title: r.get(1)?,
                bytes: r.get(2)?,
            })
        })?;
        u.shows = rows.collect::<rusqlite::Result<_>>()?;
        Ok(u)
    }

    // ----- files -----

    pub fn all_files(&self) -> Result<Vec<FileRecord>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{FILE_SELECT} ORDER BY drive_id, rel_path"))?;
        collect(stmt.query_map([], file_from_row)?)
    }

    pub fn file_by_id(&self, id: i64) -> Result<Option<FileRecord>> {
        let sql = format!("{FILE_SELECT} WHERE id = ?1");
        flatten(self.conn.query_row(&sql, [id], file_from_row).optional()?)
    }

    /// `rel_path -> (size, mtime)` for a drive, to skip unchanged files in a scan.
    pub fn file_stats(&self, drive_id: i64) -> Result<HashMap<String, (i64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT rel_path, size_bytes, mtime FROM files WHERE drive_id = ?1")?;
        let rows = stmt.query_map([drive_id], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Delete a file or every file under a folder (`prefix` without a trailing `/`).
    pub fn remove_under(&self, drive_id: i64, prefix: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM files WHERE drive_id = ?1
               AND (rel_path = ?2 OR substr(rel_path, 1, length(?2) + 1) = ?2 || '/')",
            params![drive_id, prefix],
        )?)
    }

    /// Like `remove_unseen`, limited to one folder. Refuses on an unmounted drive.
    pub fn remove_unseen_under(&self, drive_id: i64, prefix: &str, since: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM files WHERE drive_id = ?1 AND last_seen < ?3
               AND substr(rel_path, 1, length(?2) + 1) = ?2 || '/'
               AND EXISTS (SELECT 1 FROM drives WHERE id = ?1 AND mounted = 1)",
            params![drive_id, prefix, since],
        )?)
    }

    // ----- titles -----

    /// One page of titles and the total matching count.
    pub fn titles(&self, f: &TitleFilter) -> Result<(Vec<TitleRow>, i64)> {
        let q =
            f.q.as_ref()
                .filter(|q| !q.is_empty())
                .map(|q| format!("%{q}%"));
        let kind = f.kind.map(TitleKind::id_prefix);
        let (initial_non_alpha, initial_char) = match f.initial.as_deref() {
            Some("#") => (1_i64, None),
            Some(s) => {
                let c = s
                    .chars()
                    .find(|c| c.is_ascii_alphabetic())
                    .map(|c| c.to_ascii_lowercase().to_string());
                (0_i64, c)
            }
            None => (0_i64, None),
        };
        let mut stmt = self.conn.prepare(
            "WITH t AS (
               SELECT title_id, MIN(title_key) AS title_key, MIN(title) AS title, MAX(year) AS year,
                      COUNT(DISTINCT CASE WHEN kind = 'episode' THEN season END) AS seasons,
                      SUM(CASE WHEN kind IN ('movie', 'episode') THEN 1 ELSE 0 END) AS videos,
                      SUM(size_bytes) AS size, GROUP_CONCAT(DISTINCT drive_id) AS drives
               FROM files WHERE title_id IS NOT NULL GROUP BY title_id
             ),
             p AS (SELECT title_id, COUNT(*) AS n FROM problems WHERE dismissed = 0 GROUP BY title_id)
             SELECT t.title_id, t.title, t.year, t.seasons, t.videos, t.size, t.drives,
                    COALESCE(p.n, 0), COUNT(*) OVER ()
             FROM t LEFT JOIN p ON p.title_id = t.title_id
             WHERE t.videos > 0
               AND (?1 IS NULL OR t.title_key LIKE ?1)
               AND (?2 IS NULL OR substr(t.title_id, 1, 2) = ?2)
               AND (?3 IS NULL OR EXISTS (SELECT 1 FROM files f2
                                          WHERE f2.title_id = t.title_id AND f2.drive_id = ?3))
               AND (?4 = 0 OR COALESCE(p.n, 0) > 0)
               AND (?5 = 0 OR NOT (substr(t.title_key, 1, 1) BETWEEN 'a' AND 'z'))
               AND (?6 IS NULL OR substr(t.title_key, 1, 1) = ?6)
             ORDER BY t.title_key, t.year
             LIMIT ?7 OFFSET ?8",
        )?;
        let mut total = 0;
        let rows = stmt.query_map(
            params![
                q,
                kind,
                f.drive_id,
                f.problems_only,
                initial_non_alpha,
                initial_char,
                f.limit,
                f.offset
            ],
            |r| {
                let title_id: String = r.get(0)?;
                let drives: Option<String> = r.get(6)?;
                total = r.get(8)?;
                Ok(TitleRow {
                    kind: TitleKind::of_id(&title_id),
                    title_id,
                    title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    year: r.get(2)?,
                    season_count: r.get(3)?,
                    video_count: r.get(4)?,
                    size_bytes: r.get(5)?,
                    drive_ids: drives
                        .unwrap_or_default()
                        .split(',')
                        .filter_map(|s| s.parse().ok())
                        .collect(),
                    problem_count: r.get(7)?,
                })
            },
        )?;
        let items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((items, total))
    }

    /// `title_id -> display title`, for labelling problems.
    pub fn title_names(&self) -> Result<HashMap<String, String>> {
        let mut stmt = self.conn.prepare(
            "SELECT title_id, MIN(title) FROM files WHERE title_id IS NOT NULL AND title IS NOT NULL GROUP BY title_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// (movies, shows): distinct titles with at least one video file.
    pub fn title_counts(&self) -> Result<(i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT COUNT(DISTINCT CASE WHEN kind = 'movie' THEN title_id END),
                    COUNT(DISTINCT CASE WHEN kind = 'episode' THEN title_id END) FROM files",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    // ----- problems -----

    /// Replace all problems of `kinds` with `drafts`: existing fingerprints keep
    /// their id, `created` and `dismissed`; new ones are added; the rest of
    /// those kinds are deleted. Returns (added, removed).
    pub fn replace_problems(
        &self,
        kinds: &[ProblemKind],
        drafts: &[ProblemDraft],
        now: &str,
    ) -> Result<(usize, usize)> {
        self.transaction(|c| {
            let mut existing: HashSet<String> = HashSet::new();
            {
                let mut stmt = c
                    .conn
                    .prepare("SELECT fingerprint FROM problems WHERE kind = ?1")?;
                for k in kinds {
                    for fp in stmt.query_map([k.as_str()], |r| r.get::<_, String>(0))? {
                        existing.insert(fp?);
                    }
                }
            }
            let mut added = 0;
            let mut keep: HashSet<&str> = HashSet::new();
            {
                let mut upsert = c.conn.prepare(
                    "INSERT INTO problems (kind, title_id, fingerprint, detail, file_ids, created)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT (fingerprint) DO UPDATE SET
                       kind = excluded.kind, title_id = excluded.title_id,
                       detail = excluded.detail, file_ids = excluded.file_ids",
                )?;
                for d in drafts {
                    let ids: Vec<String> = d.file_ids.iter().map(i64::to_string).collect();
                    upsert.execute(params![
                        d.kind.as_str(),
                        d.title_id,
                        d.fingerprint,
                        d.detail,
                        ids.join(","),
                        now
                    ])?;
                    if !existing.contains(&d.fingerprint) {
                        added += 1;
                    }
                    keep.insert(&d.fingerprint);
                }
            }
            let mut removed = 0;
            let mut delete = c
                .conn
                .prepare("DELETE FROM problems WHERE fingerprint = ?1")?;
            for fp in existing.iter().filter(|fp| !keep.contains(fp.as_str())) {
                removed += delete.execute([fp])?;
            }
            Ok((added, removed))
        })
    }

    pub fn problems(
        &self,
        kind: Option<ProblemKind>,
        include_dismissed: bool,
    ) -> Result<Vec<Problem>> {
        let sql = format!(
            "{PROBLEM_SELECT} WHERE (?1 IS NULL OR kind = ?1) AND (?2 = 1 OR dismissed = 0) ORDER BY kind, detail"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        collect(stmt.query_map(
            params![kind.map(ProblemKind::as_str), include_dismissed],
            problem_from_row,
        )?)
    }

    pub fn problems_for_title(&self, title_id: &str) -> Result<Vec<Problem>> {
        let sql =
            format!("{PROBLEM_SELECT} WHERE title_id = ?1 AND dismissed = 0 ORDER BY kind, detail");
        let mut stmt = self.conn.prepare(&sql)?;
        collect(stmt.query_map([title_id], problem_from_row)?)
    }

    /// Returns false if there is no such problem.
    pub fn dismiss_problem(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .execute("UPDATE problems SET dismissed = 1 WHERE id = ?1", [id])?
            > 0)
    }

    /// Active problems per kind.
    pub fn problem_counts(&self) -> Result<Vec<(ProblemKind, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT kind, COUNT(*) FROM problems WHERE dismissed = 0 GROUP BY kind ORDER BY kind",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, n) = row?;
            out.push((kind.parse()?, n));
        }
        Ok(out)
    }
}
