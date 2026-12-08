//! Cached Plex data: `plex_items` (movies and episodes) and `plex_parts`
//! (their files, as Plex sees them and mapped to host paths).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::Catalog;
use crate::Result;

/// A movie or episode from Plex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexItem {
    pub rating_key: String,
    /// `movie` or `episode`.
    pub kind: String,
    pub title: String,
    pub year: Option<i32>,
    pub show_title: Option<String>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    /// Poster path on the Plex server (the show's poster for an episode).
    pub thumb: Option<String>,
    pub view_count: Option<i64>,
    pub last_viewed_at: Option<i64>,
}

/// One file of a Plex item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlexPart {
    pub rating_key: String,
    /// As Plex sees it (container path when Plex runs in Docker).
    pub plex_path: String,
    /// After path mapping; `None` when no mapping applies.
    pub host_path: Option<String>,
    pub size_bytes: Option<i64>,
}

/// Watch info for one title.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlexWatch {
    pub items: i64,
    pub watched: i64,
    pub view_count: i64,
    pub last_viewed_at: Option<i64>,
}

impl Catalog {
    /// Replace all cached Plex data in one transaction.
    pub fn replace_plex(&self, items: &[PlexItem], parts: &[PlexPart]) -> Result<()> {
        self.transaction(|c| {
            c.conn.execute("DELETE FROM plex_parts", [])?;
            c.conn.execute("DELETE FROM plex_items", [])?;
            let mut ins = c.conn.prepare(
                "INSERT OR REPLACE INTO plex_items (rating_key, kind, title, year, show_title, season, episode,
                                                    thumb, view_count, last_viewed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for i in items {
                ins.execute(params![
                    i.rating_key,
                    i.kind,
                    i.title,
                    i.year,
                    i.show_title,
                    i.season,
                    i.episode,
                    i.thumb,
                    i.view_count,
                    i.last_viewed_at
                ])?;
            }
            let mut ins = c.conn.prepare(
                "INSERT INTO plex_parts (rating_key, plex_path, host_path, size_bytes) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for p in parts {
                ins.execute(params![p.rating_key, p.plex_path, p.host_path, p.size_bytes])?;
            }
            Ok(())
        })
    }

    pub fn plex_parts(&self) -> Result<Vec<PlexPart>> {
        let mut stmt = self
            .conn
            .prepare("SELECT rating_key, plex_path, host_path, size_bytes FROM plex_parts")?;
        let rows = stmt.query_map([], |r| {
            Ok(PlexPart {
                rating_key: r.get(0)?,
                plex_path: r.get(1)?,
                host_path: r.get(2)?,
                size_bytes: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rewrite every part's `host_path` (after the path mapping changed).
    pub fn set_part_host_paths(&self, map: impl Fn(&str) -> Option<String>) -> Result<()> {
        let parts: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare("SELECT id, plex_path FROM plex_parts")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        self.transaction(|c| {
            let mut upd = c
                .conn
                .prepare("UPDATE plex_parts SET host_path = ?2 WHERE id = ?1")?;
            for (id, path) in &parts {
                upd.execute(params![id, map(path)])?;
            }
            Ok(())
        })
    }

    /// Set `files.plex_rating_key` (None clears it).
    pub fn set_plex_keys(&self, keys: &[(i64, Option<String>)]) -> Result<()> {
        self.transaction(|c| {
            let mut upd = c
                .conn
                .prepare("UPDATE files SET plex_rating_key = ?2 WHERE id = ?1")?;
            for (id, key) in keys {
                upd.execute(params![id, key])?;
            }
            Ok(())
        })
    }

    /// Plex poster path for a title, from any of its files Plex matched.
    pub fn poster_thumb(&self, title_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT pi.thumb FROM files f JOIN plex_items pi ON pi.rating_key = f.plex_rating_key
                 WHERE f.title_id = ?1 AND pi.thumb IS NOT NULL LIMIT 1",
                [title_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Watch counts over the Plex items matched to a title's files.
    pub fn plex_watch(&self, title_id: &str) -> Result<Option<PlexWatch>> {
        let w = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN view_count > 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(view_count), 0), MAX(last_viewed_at)
             FROM plex_items WHERE rating_key IN
               (SELECT DISTINCT plex_rating_key FROM files WHERE title_id = ?1 AND plex_rating_key IS NOT NULL)",
            [title_id],
            |r| Ok(PlexWatch { items: r.get(0)?, watched: r.get(1)?, view_count: r.get(2)?, last_viewed_at: r.get(3)? }),
        )?;
        Ok((w.items > 0).then_some(w))
    }

    /// Title id -> name for every title Plex knows (also those with no files
    /// on disk, which `title_names` cannot name).
    pub fn plex_title_names(&self) -> Result<std::collections::HashMap<String, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT kind, title, year, show_title FROM plex_items")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i32>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (kind, title, year, show) = row?;
            let (id, name) = match (kind.as_str(), show) {
                ("episode", Some(show)) => (
                    crate::normalize::show_id(&crate::normalize::title_key(&show)),
                    show,
                ),
                _ => (
                    crate::normalize::movie_id(&crate::normalize::title_key(&title), year),
                    title,
                ),
            };
            out.entry(id).or_insert(name);
        }
        Ok(out)
    }

    /// (items, parts) cached.
    pub fn plex_counts(&self) -> Result<(i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM plex_items), (SELECT COUNT(*) FROM plex_parts)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }
}
