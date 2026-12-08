//! Games catalog queries and storage.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{OptionalExtension, Row, params};

use crate::Result;
use crate::model::{GameKind, GameSource};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGame {
    pub source: GameSource,
    pub source_id: String,
    pub title: String,
    pub title_key: String,
    pub kind: GameKind,
    pub system: Option<String>,
    pub region: Option<String>,
    pub platform: Option<String>,
    pub runner: Option<String>,
    pub install_path: String,
    pub prefix_path: Option<String>,
    pub size_bytes: Option<i64>,
    pub disk_id: Option<i64>,
    pub playtime_min: Option<i64>,
    pub last_played: Option<i64>,
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGameFile {
    pub abs_path: String,
    pub size_bytes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRecord {
    pub id: i64,
    pub source: GameSource,
    pub source_id: String,
    pub title: String,
    pub title_key: String,
    pub kind: GameKind,
    pub system: Option<String>,
    pub region: Option<String>,
    pub platform: Option<String>,
    pub runner: Option<String>,
    pub install_path: String,
    pub prefix_path: Option<String>,
    pub size_bytes: Option<i64>,
    pub disk_id: Option<i64>,
    pub playtime_min: Option<i64>,
    pub last_played: Option<i64>,
    pub cover_path: Option<String>,
    pub last_seen: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameSortBy {
    #[default]
    Title,
    Size,
    LastPlayed,
}

#[derive(Debug, Clone, Default)]
pub struct GameFilter {
    pub q: Option<String>,
    pub source: Option<GameSource>,
    pub system: Option<String>,
    pub kind: Option<GameKind>,
    pub problems_only: bool,
    pub initial: Option<String>,
    pub sort: GameSortBy,
}

fn game_from_row(row: &Row<'_>) -> rusqlite::Result<GameRecord> {
    let source_s: String = row.get(1)?;
    let kind_s: String = row.get(5)?;
    let source = source_s.parse().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let kind = kind_s.parse().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(GameRecord {
        id: row.get(0)?,
        source,
        source_id: row.get(2)?,
        title: row.get(3)?,
        title_key: row.get(4)?,
        kind,
        system: row.get(6)?,
        region: row.get(7)?,
        platform: row.get(8)?,
        runner: row.get(9)?,
        install_path: row.get(10)?,
        prefix_path: row.get(11)?,
        size_bytes: row.get(12)?,
        disk_id: row.get(13)?,
        playtime_min: row.get(14)?,
        last_played: row.get(15)?,
        cover_path: row.get(16)?,
        last_seen: row.get(17)?,
    })
}

const GAME_COLS: &str = "id, source, source_id, title, title_key, kind, system, region, platform,
    runner, install_path, prefix_path, size_bytes, disk_id, playtime_min, last_played,
    cover_path, last_seen";

impl super::Catalog {
    pub fn upsert_game(&self, g: &NewGame, files: &[NewGameFile], seen: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO games (
                source, source_id, title, title_key, kind, system, region, platform,
                runner, install_path, prefix_path, size_bytes, disk_id, playtime_min,
                last_played, cover_path, last_seen
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(source, source_id) DO UPDATE SET
                title = excluded.title,
                title_key = excluded.title_key,
                kind = excluded.kind,
                system = excluded.system,
                region = excluded.region,
                platform = excluded.platform,
                runner = excluded.runner,
                install_path = excluded.install_path,
                prefix_path = excluded.prefix_path,
                size_bytes = excluded.size_bytes,
                disk_id = excluded.disk_id,
                playtime_min = excluded.playtime_min,
                last_played = excluded.last_played,
                cover_path = excluded.cover_path,
                last_seen = excluded.last_seen",
            params![
                g.source.as_str(),
                g.source_id,
                g.title,
                g.title_key,
                g.kind.as_str(),
                g.system,
                g.region,
                g.platform,
                g.runner,
                g.install_path,
                g.prefix_path,
                g.size_bytes,
                g.disk_id,
                g.playtime_min,
                g.last_played,
                g.cover_path,
                seen,
            ],
        )?;
        let id: i64 = self.conn.query_row(
            "SELECT id FROM games WHERE source = ?1 AND source_id = ?2",
            params![g.source.as_str(), g.source_id],
            |r| r.get(0),
        )?;
        self.conn
            .execute("DELETE FROM game_files WHERE game_id = ?1", params![id])?;
        if !files.is_empty() {
            let mut stmt = self.conn.prepare(
                "INSERT INTO game_files (game_id, abs_path, size_bytes) VALUES (?1, ?2, ?3)",
            )?;
            for f in files {
                stmt.execute(params![id, f.abs_path, f.size_bytes])?;
            }
        }
        Ok(id)
    }

    pub fn remove_unseen_games(&self, source: GameSource, seen: &str) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM games WHERE source = ?1 AND last_seen != ?2",
            params![source.as_str(), seen],
        )?;
        Ok(n)
    }

    pub fn remove_unseen_games_under(
        &self,
        source: GameSource,
        root_prefix: &str,
        seen: &str,
    ) -> Result<usize> {
        let prefix = format!("{}/", root_prefix.trim_end_matches('/'));
        let n = self.conn.execute(
            "DELETE FROM games WHERE source = ?1 AND (install_path = ?2 OR substr(install_path, 1, length(?3)) = ?3) AND last_seen != ?4",
            params![source.as_str(), root_prefix.trim_end_matches('/'), prefix, seen],
        )?;
        Ok(n)
    }

    pub fn game_counts(&self) -> Result<(i64, i64)> {
        let total: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM games", [], |r| r.get(0))?;
        let roms: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM games WHERE kind = 'emulated'",
            [],
            |r| r.get(0),
        )?;
        Ok((total, roms))
    }

    pub fn all_games(&self) -> Result<Vec<GameRecord>> {
        let sql = format!("SELECT {GAME_COLS} FROM games ORDER BY title COLLATE NOCASE");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], game_from_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn game_by_id(&self, id: i64) -> Result<Option<GameRecord>> {
        let sql = format!("SELECT {GAME_COLS} FROM games WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, params![id], game_from_row)
            .optional()?;
        Ok(row)
    }

    pub fn games_by_title_key(&self, title_key: &str) -> Result<Vec<GameRecord>> {
        let sql = format!(
            "SELECT {GAME_COLS} FROM games WHERE title_key = ?1 ORDER BY source, install_path"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![title_key], game_from_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn game_files(&self, game_id: i64) -> Result<Vec<(String, Option<i64>)>> {
        let mut stmt = self.conn.prepare(
            "SELECT abs_path, size_bytes FROM game_files WHERE game_id = ?1 ORDER BY abs_path",
        )?;
        let rows = stmt.query_map(params![game_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn query_games(
        &self,
        filter: &GameFilter,
        page: u32,
        per_page: u32,
    ) -> Result<(i64, Vec<GameRecord>)> {
        let all = self.all_games()?;
        let problem_counts = self.game_problem_counts_by_title_id()?;
        let q_lower = filter.q.as_deref().map(|s| s.trim().to_ascii_lowercase());

        let mut filtered: Vec<GameRecord> = all
            .into_iter()
            .filter(|g| {
                if let Some(ref q) = q_lower
                    && !q.is_empty()
                    && !g.title.to_ascii_lowercase().contains(q)
                    && !g.title_key.contains(q)
                {
                    return false;
                }
                if let Some(src) = filter.source
                    && g.source != src
                {
                    return false;
                }
                if let Some(ref sys) = filter.system
                    && g.system.as_deref() != Some(sys.as_str())
                {
                    return false;
                }
                if let Some(k) = filter.kind
                    && g.kind != k
                {
                    return false;
                }
                if filter.problems_only {
                    let tid = format!("g-{}", g.title_key);
                    if problem_counts.get(&tid).copied().unwrap_or(0) == 0 {
                        return false;
                    }
                }
                if let Some(ref init) = filter.initial {
                    let first = g.title.chars().next().unwrap_or('#');
                    if init == "#" {
                        if first.is_ascii_alphabetic() {
                            return false;
                        }
                    } else if !first
                        .to_ascii_lowercase()
                        .to_string()
                        .eq_ignore_ascii_case(init)
                    {
                        return false;
                    }
                }
                true
            })
            .collect();

        match filter.sort {
            GameSortBy::Title => filtered.sort_by(|a, b| {
                a.title
                    .to_ascii_lowercase()
                    .cmp(&b.title.to_ascii_lowercase())
                    .then_with(|| a.id.cmp(&b.id))
            }),
            GameSortBy::Size => filtered.sort_by(|a, b| {
                b.size_bytes
                    .unwrap_or(0)
                    .cmp(&a.size_bytes.unwrap_or(0))
                    .then_with(|| a.title.cmp(&b.title))
            }),
            GameSortBy::LastPlayed => filtered.sort_by(|a, b| {
                b.last_played
                    .unwrap_or(0)
                    .cmp(&a.last_played.unwrap_or(0))
                    .then_with(|| a.title.cmp(&b.title))
            }),
        }

        let total = filtered.len() as i64;
        let per = per_page.max(1) as usize;
        let start = (page.max(1) as usize - 1) * per;
        let page_items = filtered.into_iter().skip(start).take(per).collect();
        Ok((total, page_items))
    }

    pub fn game_problem_counts_by_title_id(&self) -> Result<HashMap<String, i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT title_id, COUNT(*) FROM problems
             WHERE dismissed = 0 AND title_id LIKE 'g-%'
             GROUP BY title_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut map = HashMap::new();
        for r in rows {
            let (k, v) = r?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn games_shelves(
        &self,
    ) -> Result<(Vec<(GameSource, i64, i64)>, Vec<(String, i64, i64)>)> {
        let all = self.all_games()?;
        let mut by_source: BTreeMap<GameSource, (i64, i64)> = BTreeMap::new();
        let mut by_system: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        for g in all {
            let sz = g.size_bytes.unwrap_or(0);
            let e = by_source.entry(g.source).or_default();
            e.0 += 1;
            e.1 += sz;
            if g.kind == GameKind::Emulated {
                let sys = g.system.unwrap_or_else(|| "unknown".into());
                let se = by_system.entry(sys).or_default();
                se.0 += 1;
                se.1 += sz;
            }
        }
        let sources = by_source
            .into_iter()
            .map(|(s, (c, b))| (s, c, b))
            .collect();
        let systems = by_system
            .into_iter()
            .map(|(s, (c, b))| (s, c, b))
            .collect();
        Ok((sources, systems))
    }

    pub fn games_storage(&self) -> Result<Vec<(i64, GameSource, i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT disk_id, source, COALESCE(SUM(size_bytes), 0), COUNT(*)
             FROM games
             WHERE disk_id IS NOT NULL
             GROUP BY disk_id, source
             ORDER BY disk_id, source",
        )?;
        let rows = stmt.query_map([], |r| {
            let src_s: String = r.get(1)?;
            let src: GameSource = src_s.parse().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?;
            Ok((r.get(0)?, src, r.get(2)?, r.get(3)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}
