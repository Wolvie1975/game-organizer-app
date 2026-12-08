//! SQLite catalog. Schema from docs/BUILD_SPEC.md, versioned with
//! `PRAGMA user_version`: each entry in [`MIGRATIONS`] moves the schema up
//! one version, inside a transaction. Never edit a released migration; add a
//! new one.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::model::{Drive, DriveRole, FileKind, FileRecord, NewFile};
use crate::{Error, Result};

mod games;
mod library;
mod plex;
pub use games::{GameFilter, GameRecord, GameSortBy, NewGame, NewGameFile};
pub use library::{DriveUsage, Problem, ShowUsage, TitleFilter, TitleKind, TitleRow};
pub use plex::{PlexItem, PlexPart, PlexWatch};

const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    r#"
    CREATE TABLE drives (
      id INTEGER PRIMARY KEY, label TEXT UNIQUE NOT NULL, root TEXT NOT NULL, uuid TEXT UNIQUE,
      role TEXT NOT NULL DEFAULT 'mixed',
      total_bytes INTEGER, free_bytes INTEGER, mounted INTEGER NOT NULL, last_scan TEXT
    );
    CREATE TABLE files (
      id INTEGER PRIMARY KEY,
      drive_id INTEGER NOT NULL REFERENCES drives(id),
      rel_path TEXT NOT NULL, size_bytes INTEGER NOT NULL, mtime INTEGER NOT NULL,
      ext TEXT NOT NULL,
      kind TEXT NOT NULL,
      title_key TEXT,
      title_id TEXT,
      title TEXT, year INTEGER, season INTEGER, episode INTEGER, episode_end INTEGER,
      quick_hash TEXT,
      plex_rating_key TEXT,
      last_seen TEXT NOT NULL,
      UNIQUE (drive_id, rel_path)
    );
    CREATE TABLE plex_items (
      rating_key TEXT PRIMARY KEY, kind TEXT, title TEXT, year INTEGER,
      show_title TEXT, season INTEGER, episode INTEGER,
      thumb TEXT, view_count INTEGER, last_viewed_at INTEGER
    );
    CREATE TABLE plex_parts (
      id INTEGER PRIMARY KEY,
      rating_key TEXT NOT NULL REFERENCES plex_items(rating_key) ON DELETE CASCADE,
      plex_path TEXT NOT NULL,
      host_path TEXT,
      size_bytes INTEGER
    );
    CREATE TABLE problems (
      id INTEGER PRIMARY KEY, kind TEXT NOT NULL, title_id TEXT,
      fingerprint TEXT UNIQUE NOT NULL,
      detail TEXT NOT NULL, file_ids TEXT, created TEXT NOT NULL, dismissed INTEGER DEFAULT 0
    );
    CREATE TABLE activity (
      id INTEGER PRIMARY KEY, at TEXT NOT NULL, kind TEXT NOT NULL, message TEXT NOT NULL
    );
    CREATE TABLE secrets (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE INDEX idx_files_title ON files(title_id);
    CREATE INDEX idx_files_show  ON files(title_id, season, episode);
    CREATE INDEX idx_plex_parts_host ON plex_parts(host_path);
    CREATE INDEX idx_activity_at ON activity(at);
    "#,
    // 2: games and game_files tables
    r#"
    CREATE TABLE games (
      id INTEGER PRIMARY KEY,
      source TEXT NOT NULL,
      source_id TEXT NOT NULL,
      title TEXT NOT NULL,
      title_key TEXT NOT NULL,
      kind TEXT NOT NULL,
      system TEXT,
      region TEXT,
      platform TEXT,
      runner TEXT,
      install_path TEXT NOT NULL,
      prefix_path TEXT,
      size_bytes INTEGER,
      disk_id INTEGER REFERENCES drives(id),
      playtime_min INTEGER,
      last_played INTEGER,
      cover_path TEXT,
      last_seen TEXT NOT NULL,
      UNIQUE (source, source_id)
    );
    CREATE TABLE game_files (
      game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
      abs_path TEXT NOT NULL,
      size_bytes INTEGER,
      PRIMARY KEY (game_id, abs_path)
    );
    CREATE INDEX idx_games_title ON games(title_key);
    CREATE INDEX idx_games_system ON games(system);
    "#,
    // 3: allow multiple drives (e.g. Btrfs subvolumes) to share a filesystem uuid
    r#"
    CREATE TABLE drives_new (
      id INTEGER PRIMARY KEY, label TEXT UNIQUE NOT NULL, root TEXT NOT NULL, uuid TEXT,
      role TEXT NOT NULL DEFAULT 'mixed',
      total_bytes INTEGER, free_bytes INTEGER, mounted INTEGER NOT NULL, last_scan TEXT
    );
    INSERT INTO drives_new (id, label, root, uuid, role, total_bytes, free_bytes, mounted, last_scan)
      SELECT id, label, root, uuid, role, total_bytes, free_bytes, mounted, last_scan FROM drives;
    DROP TABLE drives;
    ALTER TABLE drives_new RENAME TO drives;
    "#,
];

/// Latest schema version this build knows.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// One activity log entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Activity {
    pub id: i64,
    /// RFC 3339 / ISO 8601 timestamp, supplied by the caller.
    pub at: String,
    pub kind: String,
    pub message: String,
}

/// Fields for adding a drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDrive {
    pub label: String,
    pub root: String,
    pub uuid: Option<String>,
    pub role: DriveRole,
    pub mounted: bool,
}

pub struct Catalog {
    conn: Connection,
}

impl Catalog {
    /// Open (creating if needed) the catalog file and bring the schema up to date.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    /// An in-memory catalog, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut catalog = Self { conn };
        catalog.migrate()?;
        Ok(catalog)
    }

    fn migrate(&mut self) -> Result<()> {
        let current: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        if current > SCHEMA_VERSION {
            return Err(Error::SchemaTooNew {
                found: current,
                supported: SCHEMA_VERSION,
            });
        }
        if current < SCHEMA_VERSION {
            self.conn.pragma_update(None, "foreign_keys", "OFF")?;
        }
        let res = (|| -> Result<()> {
            for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
                let tx = self.conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.pragma_update(None, "user_version", (i + 1) as i64)?;
                tx.commit()?;
            }
            Ok(())
        })();
        if current < SCHEMA_VERSION {
            self.conn.pragma_update(None, "foreign_keys", "ON")?;
        }
        res
    }

    /// Write a consistent copy of the catalog to `dest` (which must not exist),
    /// without secrets: the Plex token never leaves the server in a backup.
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        self.conn
            .execute("VACUUM INTO ?1", [dest.to_string_lossy().as_ref()])?;
        let copy = Connection::open(dest)?;
        copy.execute("DELETE FROM secrets", [])?;
        copy.execute_batch("VACUUM")?;
        Ok(())
    }

    /// Size of the database in bytes (pages in use, WAL not included).
    pub fn size_bytes(&self) -> Result<i64> {
        let pages: i64 = self
            .conn
            .pragma_query_value(None, "page_count", |r| r.get(0))?;
        let size: i64 = self
            .conn
            .pragma_query_value(None, "page_size", |r| r.get(0))?;
        Ok(pages * size)
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    // ----- drives -----

    pub fn add_drive(&self, d: &NewDrive) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO drives (label, root, uuid, role, mounted) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![d.label, d.root, d.uuid, d.role.as_str(), d.mounted],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn drives(&self) -> Result<Vec<Drive>> {
        let mut stmt = self.conn.prepare(&format!("{DRIVE_SELECT} ORDER BY id"))?;
        let rows = stmt.query_map([], drive_from_row)?;
        collect(rows)
    }

    pub fn drive(&self, id: i64) -> Result<Option<Drive>> {
        let sql = format!("{DRIVE_SELECT} WHERE id = ?1");
        flatten(self.conn.query_row(&sql, [id], drive_from_row).optional()?)
    }

    pub fn drive_by_uuid(&self, uuid: &str) -> Result<Option<Drive>> {
        let sql = format!("{DRIVE_SELECT} WHERE uuid = ?1");
        flatten(
            self.conn
                .query_row(&sql, [uuid], drive_from_row)
                .optional()?,
        )
    }

    pub fn set_drive_mounted(&self, id: i64, mounted: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE drives SET mounted = ?2 WHERE id = ?1",
            params![id, mounted],
        )?;
        Ok(())
    }

    pub fn set_drive_root(&self, id: i64, root: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE drives SET root = ?2 WHERE id = ?1",
            params![id, root],
        )?;
        Ok(())
    }

    pub fn set_drive_space(&self, id: i64, total_bytes: i64, free_bytes: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE drives SET total_bytes = ?2, free_bytes = ?3 WHERE id = ?1",
            params![id, total_bytes, free_bytes],
        )?;
        Ok(())
    }

    pub fn set_drive_last_scan(&self, id: i64, at: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE drives SET last_scan = ?2 WHERE id = ?1",
            params![id, at],
        )?;
        Ok(())
    }

    // ----- files -----

    /// Insert or update a file by (drive, rel_path). Clears `quick_hash` when
    /// size or mtime changed, since the content may differ. Returns the row id.
    pub fn upsert_file(&self, f: &NewFile, seen_at: &str) -> Result<i64> {
        let id = self.conn.query_row(
            "INSERT INTO files (drive_id, rel_path, size_bytes, mtime, ext, kind, title_key, title_id,
                                title, year, season, episode, episode_end, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT (drive_id, rel_path) DO UPDATE SET
               quick_hash = CASE WHEN size_bytes = excluded.size_bytes AND mtime = excluded.mtime
                                 THEN quick_hash ELSE NULL END,
               size_bytes = excluded.size_bytes, mtime = excluded.mtime, ext = excluded.ext,
               kind = excluded.kind, title_key = excluded.title_key, title_id = excluded.title_id,
               title = excluded.title, year = excluded.year, season = excluded.season,
               episode = excluded.episode, episode_end = excluded.episode_end,
               last_seen = excluded.last_seen
             RETURNING id",
            params![
                f.drive_id, f.rel_path, f.size_bytes, f.mtime, f.ext, f.kind.as_str(), f.title_key,
                f.title_id, f.title, f.year, f.season, f.episode, f.episode_end, seen_at
            ],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    /// Mark a file as seen without changing anything else (unchanged rescan).
    pub fn touch_file(&self, drive_id: i64, rel_path: &str, seen_at: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE files SET last_seen = ?3 WHERE drive_id = ?1 AND rel_path = ?2",
            params![drive_id, rel_path, seen_at],
        )?;
        Ok(n > 0)
    }

    pub fn file(&self, drive_id: i64, rel_path: &str) -> Result<Option<FileRecord>> {
        let sql = format!("{FILE_SELECT} WHERE drive_id = ?1 AND rel_path = ?2");
        flatten(
            self.conn
                .query_row(&sql, params![drive_id, rel_path], file_from_row)
                .optional()?,
        )
    }

    pub fn files_for_title(&self, title_id: &str) -> Result<Vec<FileRecord>> {
        let sql = format!("{FILE_SELECT} WHERE title_id = ?1 ORDER BY season, episode, rel_path");
        let mut stmt = self.conn.prepare(&sql)?;
        collect(stmt.query_map([title_id], file_from_row)?)
    }

    pub fn files_for_drive(&self, drive_id: i64) -> Result<Vec<FileRecord>> {
        let sql = format!("{FILE_SELECT} WHERE drive_id = ?1 ORDER BY rel_path");
        let mut stmt = self.conn.prepare(&sql)?;
        collect(stmt.query_map([drive_id], file_from_row)?)
    }

    pub fn set_quick_hash(&self, file_id: i64, hash: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE files SET quick_hash = ?2 WHERE id = ?1",
            params![file_id, hash],
        )?;
        Ok(())
    }

    pub fn remove_file(&self, drive_id: i64, rel_path: &str) -> Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM files WHERE drive_id = ?1 AND rel_path = ?2",
            params![drive_id, rel_path],
        )?;
        Ok(n > 0)
    }

    /// After a full scan of a mounted drive: delete its rows not seen in that
    /// scan. Refuses (returns 0) if the drive is marked unmounted, so an
    /// unplugged drive never loses its rows.
    pub fn remove_unseen(&self, drive_id: i64, scan_started: &str) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM files WHERE drive_id = ?1 AND last_seen < ?2
               AND EXISTS (SELECT 1 FROM drives WHERE id = ?1 AND mounted = 1)",
            params![drive_id, scan_started],
        )?;
        Ok(n)
    }

    pub fn file_count(&self, drive_id: Option<i64>) -> Result<i64> {
        Ok(match drive_id {
            Some(id) => self.conn.query_row(
                "SELECT COUNT(*) FROM files WHERE drive_id = ?1",
                [id],
                |r| r.get(0),
            )?,
            None => self
                .conn
                .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?,
        })
    }

    // ----- activity -----

    pub fn log_activity(&self, at: &str, kind: &str, message: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO activity (at, kind, message) VALUES (?1, ?2, ?3)",
            params![at, kind, message],
        )?;
        Ok(())
    }

    /// Most recent first.
    pub fn recent_activity(&self, limit: u32) -> Result<Vec<Activity>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, at, kind, message FROM activity ORDER BY at DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(Activity {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: r.get(2)?,
                message: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Delete activity older than `before` (same timestamp format as `at`).
    pub fn prune_activity(&self, before: &str) -> Result<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM activity WHERE at < ?1", [before])?)
    }

    // ----- secrets -----

    pub fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO secrets (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn secret(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM secrets WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }
}

const DRIVE_SELECT: &str =
    "SELECT id, label, root, uuid, role, total_bytes, free_bytes, mounted, last_scan FROM drives";

const FILE_SELECT: &str =
    "SELECT id, drive_id, rel_path, size_bytes, mtime, ext, kind, title_key, title_id,
    title, year, season, episode, episode_end, quick_hash, plex_rating_key, last_seen FROM files";

/// Rows decode in two steps: SQLite values, then our enums (which can fail
/// with a catalog error rather than a SQLite one).
type Decoded<T> = std::result::Result<T, Error>;

fn drive_from_row(r: &Row<'_>) -> rusqlite::Result<Decoded<Drive>> {
    let role: String = r.get(4)?;
    let drive = |role: DriveRole| -> rusqlite::Result<Drive> {
        Ok(Drive {
            id: r.get(0)?,
            label: r.get(1)?,
            root: r.get(2)?,
            uuid: r.get(3)?,
            role,
            total_bytes: r.get(5)?,
            free_bytes: r.get(6)?,
            mounted: r.get(7)?,
            last_scan: r.get(8)?,
        })
    };
    Ok(match role.parse() {
        Ok(role) => Ok(drive(role)?),
        Err(e) => Err(e),
    })
}

fn file_from_row(r: &Row<'_>) -> rusqlite::Result<Decoded<FileRecord>> {
    let kind: String = r.get(6)?;
    let kind: FileKind = match kind.parse() {
        Ok(k) => k,
        Err(e) => return Ok(Err(e)),
    };
    Ok(Ok(FileRecord {
        id: r.get(0)?,
        drive_id: r.get(1)?,
        rel_path: r.get(2)?,
        size_bytes: r.get(3)?,
        mtime: r.get(4)?,
        ext: r.get(5)?,
        kind,
        title_key: r.get(7)?,
        title_id: r.get(8)?,
        title: r.get(9)?,
        year: r.get(10)?,
        season: r.get(11)?,
        episode: r.get(12)?,
        episode_end: r.get(13)?,
        quick_hash: r.get(14)?,
        plex_rating_key: r.get(15)?,
        last_seen: r.get(16)?,
    }))
}

fn flatten<T>(row: Option<Decoded<T>>) -> Result<Option<T>> {
    row.transpose()
}

fn collect<T>(rows: impl Iterator<Item = rusqlite::Result<Decoded<T>>>) -> Result<Vec<T>> {
    rows.map(|r| r?).collect()
}
