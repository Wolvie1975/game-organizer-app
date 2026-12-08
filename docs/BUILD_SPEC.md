# Media Organizer v1: Build Spec

As of 2026-12-05 · Repo: [Wolvie1975/Media-Organizer-App](https://github.com/Wolvie1975/Media-Organizer-App) · Screen designs: [Media Organizer concepts](https://claude.ai/artifact/KH8Tufp1VrhNbtBPxbZaoG) (row "Desktop app: four screens")

## 1. Summary

Media Organizer is a native Rust desktop app, backed by a Rust background service, that shows where every movie and TV episode lives across the two drives of a Fedora 45 Plex server. It also reports duplicates, shows split across drives, missing episodes and names Plex may misread.

**v1 is view and report first.** The service is strictly read-only. The desktop app offers one file action: **Move to Trash** for a single file, behind a confirm step, using the desktop's own Trash so it can be restored. Nothing is moved, renamed or permanently deleted.

**v1 is done when** the owner can open the app, find any title and see its drive and folder in seconds, see what fills each drive, and review and export a report of problems.

### Environment

- **Server:** Fedora 45 with GNOME (Wayland), Plex Media Server running in Docker, two data drives, detected automatically (see Drive detection).
- **Drive layout:** one drive holds movies, the other holds TV shows. A movie on the TV drive, or an episode on the movie drive, is a problem.
- **Library size:** about 1,937 movies and 136 TV series. Estimated 10,000 to 15,000 video and subtitle files in total.
- **Content:** mostly movies and TV. Video `mkv mp4 m4v avi mov wmv ts m2ts webm mpg mpeg`; subtitles `srt ass ssa sub idx vtt`. No intentional duplicate versions (e.g. 1080p plus 4K) and no extras on disk; Plex supplies extras itself.
- **Where the app runs:** on the server's desktop, or on another Linux PC on the home network. Both talk to the same service.
- **Development:** done on Windows; the only deployment target is the Fedora server (see Developing on Windows).

### Not in v1

Moving or renaming files, permanent deletes and bulk actions; games (planned for v2, section 9); music and photo libraries; shipping Windows/macOS builds (Windows is used for development only); tray icon (GNOME has none without an extension); editing Plex's database; downloading metadata from the internet (posters come from Plex only); remote access from outside the home network; multiple users.

## 2. Architecture

Two programs share one Rust workspace:

1. **`mediaorgd` (service)** runs on the server under systemd. It owns the SQLite catalog, detects and watches the drives, runs scheduled full scans, reads from Plex, and serves a small HTTP JSON API on the LAN. It only needs read access to the drives.
2. **`mediaorg` (desktop app)** is a GUI client. It reads everything through the service's API and never touches the drives or the catalog directly.

**Room for more machines.** v1 connects the app to one service. v2 (section 9) turns that into a list of machines, adds `capabilities` to `GET /status`, and puts scanners behind a `Scanner` trait so the games scanner plugs into the same service.

```
 Desktop app  ──HTTP/JSON + token──▶  mediaorgd  ──▶  SQLite catalog
 (server or LAN PC)                      │
                                         ├──▶  /mnt/media1, /mnt/media2  (inotify + scans)
                                         └──▶  Plex local API (localhost:32400, Docker)
```

### Developing on Windows

Development happens on Windows; only Fedora is deployed to. This affects the build:

- **Linux-only code is isolated** behind `#[cfg(target_os = "linux")]` in one `platform` module in `service`: `/proc/self/mountinfo` parsing, `/dev/disk/by-uuid` lookup, systemd/journald, and `xdg-open` in the app. On Windows the module compiles to a fallback: drives come only from settings, a drive counts as mounted if its root exists, and Open folder uses `explorer`.
- **Logic stays portable.** The mountinfo parser takes text, not a file path, so its tests run on Windows against sample files. Parser, catalog, checks and API tests run on both systems.
- **The service runs on Windows for development** against a fake library folder (e.g. `D:\media-test\drive1`), with `notify` using Windows file events. The app runs on Windows and points at either the local service or the real server.
- **Paths are stored with `/` separators.** `rel_path` is always stored with forward slashes, whatever the OS, and `abs_path` is joined with the drive root.
- **Release builds are made on the server.** Cross-compiling the GUI from Windows to Linux isn't worth the trouble: the server builds from source (section 7).
- **Running the service locally:** copy `packaging/dev-config.example.toml` to `dev/config.toml` (git-ignored), list test drives in `dev/data/settings.toml`, and run `cargo run -p mediaorg-service -- --config dev/config.toml`. The config path can also come from `$MEDIAORG_CONFIG`.
- **Running the app locally:** `cargo run -p mediaorg-app`. `$MEDIAORG_APP_CONFIG` points it at a different `app.toml` (useful against a test service), and `$MEDIAORG_START=library:m-alien-1979` opens a given screen and title at launch.
- **Line endings:** add a `.gitattributes` with `* text=auto eol=lf` so the systemd unit, `.desktop` file and install script keep LF endings when committed from Windows. A shell script with CRLF endings fails on Fedora.
- **Before merging phases 2 to 5,** pull the branch on the server and run `cargo test` there, so the Linux-only code is tested too.

### Workspace layout

```
media-organizer-app/
  Cargo.toml              # [workspace]
  crates/
    core/                 # models, file name parser, catalog (SQLite), checks
    api/                  # shared request/response types (serde)
    service/              # mediaorgd binary: drive detection, watcher, scheduler, HTTP API, Plex, reports
    app/                  # mediaorg GUI binary
  packaging/
    mediaorgd.service     # systemd unit
    media-organizer.desktop
    media-organizer.svg   # app icon
    install.sh            # creates user, dirs, config, token, sysctl, ACLs; installs binaries
  .gitattributes          # LF line endings
  docs/BUILD_SPEC.md
```

### Suggested crates (use latest stable versions at build time)

| Purpose | Crate |
| --- | --- |
| GUI | `iced` (pure Rust; chosen) |
| HTTP server (service) | `axum` + `tokio` |
| HTTP client (app, Plex) | `reqwest` |
| Database | `rusqlite` (`bundled`) with `r2d2` or a single writer task |
| File watching | `notify` (inotify on Linux) |
| Directory walking | `walkdir` or `jwalk` |
| Scheduling | `tokio` interval + `chrono` (simple daily time), or `tokio-cron-scheduler` |
| Parsing | `regex` |
| Config | `serde` + `toml`, paths via `directories` |
| Hashing | `blake3` |
| Logging | `tracing` + `tracing-subscriber` (journald-friendly) |
| Errors | `anyhow` (bins), `thiserror` (libs) |

## 3. Service (`mediaorgd`)

### Config

Config is split in two files. The bootstrap file is written once by `install.sh` and the service only reads it. The settings file belongs to the service user, which writes it during drive detection and from the Settings screen.

**`/etc/mediaorg/config.toml`** (root-owned, readable by `mediaorg`):

```toml
[api]
listen = "127.0.0.1:8740"         # install.sh sets "0.0.0.0:8740" if the app will run on another PC
token  = "…"                      # random 32 bytes, hex, generated by install.sh
# data_dir = "/var/lib/mediaorg"  # optional; where the catalog and settings.toml live
```

**`/var/lib/mediaorg/settings.toml`** (owned by `mediaorg`; created with defaults on first start):

```toml
# Drives are detected on first start and written here; the user can rename,
# add or remove them in Settings.
[[drive]]
label = "drive1"
root  = "/mnt/media1"          # example; filled in by detection
uuid  = "…"                    # filesystem UUID, so a drive is recognized even if its mount point changes
role  = "movies"               # movies | tv | mixed; suggested by detection from the folders found
removable = false              # "may be unplugged": an unmounted drive shows as offline rather than as an error

[library]
movie_dirs = ["Movies"]
tv_dirs    = ["TV Shows"]
extensions = ["mkv","mp4","m4v","avi","mov","wmv","ts","m2ts","webm","mpg","mpeg","srt","ass","ssa","sub","idx","vtt"]
ignore     = ["**/.Trash-*","**/lost+found","**/Sample/**","**/*-sample.*","**/sample.*"]

[scan]
watch_live = true
full_scan  = "03:00"               # daily local time; "manual" to disable

[activity]
keep_days = 90                     # older activity rows are pruned daily

[plex]
enabled = false
url     = "http://localhost:32400" # the Docker container must use host networking or publish port 32400

# Plex runs in Docker, so it sees container paths, not host paths.
# Mappings are suggested automatically (see Plex integration) and confirmed in Settings.
[[plex.path_map]]
container = "/data/movies"     # example
host      = "/mnt/media1/Movies"

[open_folder]
# Only for the app on another PC; see Library detail panel.
# map = [{ server = "/mnt/media1", client = "smb://plexbox/media1" }]
```

The Plex token is kept in the catalog's `secrets` table, not in `settings.toml`.

Catalog: `/var/lib/mediaorg/catalog.db`. Runs as a dedicated `mediaorg` user with read-only access to the drives (set by `install.sh` with `setfacl -R -m u:mediaorg:rX` and a default ACL on each drive root). It never writes to the media drives.

### Catalog schema

```sql
CREATE TABLE drives (
  id INTEGER PRIMARY KEY, label TEXT UNIQUE NOT NULL, root TEXT NOT NULL, uuid TEXT UNIQUE,
  role TEXT NOT NULL DEFAULT 'mixed',   -- movies | tv | mixed (mirrors settings.toml)
  total_bytes INTEGER, free_bytes INTEGER, mounted INTEGER NOT NULL, last_scan TEXT
);
CREATE TABLE files (
  id INTEGER PRIMARY KEY,
  drive_id INTEGER NOT NULL REFERENCES drives(id),
  rel_path TEXT NOT NULL, size_bytes INTEGER NOT NULL, mtime INTEGER NOT NULL,
  ext TEXT NOT NULL,
  kind TEXT NOT NULL,              -- movie | episode | subtitle | unknown
  title_key TEXT,                  -- normalized for matching
  title_id TEXT,                   -- stable title identity, see Title IDs
  title TEXT, year INTEGER, season INTEGER, episode INTEGER, episode_end INTEGER,
  quick_hash TEXT,                 -- blake3(size + first/last 1 MiB), lazy
  plex_rating_key TEXT,            -- set when Plex has matched this file
  last_seen TEXT NOT NULL,
  UNIQUE (drive_id, rel_path)
);
CREATE TABLE plex_items (           -- cached from Plex, refreshed after scans
  rating_key TEXT PRIMARY KEY, kind TEXT, title TEXT, year INTEGER,
  show_title TEXT, season INTEGER, episode INTEGER,
  thumb TEXT, view_count INTEGER, last_viewed_at INTEGER
);
CREATE TABLE plex_parts (           -- one Plex item can have several files (versions, parts)
  id INTEGER PRIMARY KEY,
  rating_key TEXT NOT NULL REFERENCES plex_items(rating_key) ON DELETE CASCADE,
  plex_path TEXT NOT NULL,         -- as Plex sees it (container path)
  host_path TEXT,                  -- after path_map; NULL if no mapping applies
  size_bytes INTEGER
);
CREATE TABLE problems (
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, title_id TEXT,
  fingerprint TEXT UNIQUE NOT NULL, -- blake3(kind + title_id + sorted subject), see Checks
  detail TEXT NOT NULL, file_ids TEXT, created TEXT NOT NULL, dismissed INTEGER DEFAULT 0
);
CREATE TABLE activity (
  id INTEGER PRIMARY KEY, at TEXT NOT NULL, kind TEXT NOT NULL, message TEXT NOT NULL
);
CREATE TABLE secrets (key TEXT PRIMARY KEY, value TEXT NOT NULL);  -- Plex token
CREATE INDEX idx_files_title ON files(title_id);
CREATE INDEX idx_files_show  ON files(title_id, season, episode);
CREATE INDEX idx_plex_parts_host ON plex_parts(host_path);
CREATE INDEX idx_activity_at ON activity(at);
```

### Title IDs

`title_key` alone is not unique: *Dune* (1984) and *Dune* (2021) share it. Every title gets a `title_id`, used in API paths and problems:

- Movie: `m-<title_key with spaces as hyphens>-<year>`, e.g. `m-alien-1979`; with no year, `m-<key>-0`.
- Show: `s-<title_key with spaces as hyphens>`, e.g. `s-breaking-bad`.
- Unknown files have no `title_id` and appear only in Problems and reports.

### Drive detection

The owner should not have to type mount points.

1. On first start (and when "Detect drives" is pressed in Settings), read `/proc/self/mountinfo` and list real filesystems (ext4, xfs, btrfs, ntfs, exfat and similar), skipping system mounts (`/`, `/boot`, `/home`, `/var`, `/proc`, `/sys`, `/run`, tmpfs, overlay, snap/flatpak).
2. Keep mounts that contain a folder matching `movie_dirs`/`tv_dirs`, or more than 100 video files in the top 3 levels. If Plex is configured and `path_map` entries exist, also keep the mounts holding the mapped host folders. Plex runs in Docker, so its own folder paths are container paths and can't be used directly.
3. Record each drive's filesystem UUID (from `/dev/disk/by-uuid`), so it is recognized even if its mount point changes after a reboot.
4. Suggest each drive's `role`: `movies` if it holds only movie folders, `tv` if only TV folders, otherwise `mixed`.
5. Show the detected drives in Settings for the owner to confirm, rename, change the role or remove. The `movie_dirs`/`tv_dirs` folder names are suggested from what the scan finds.

### Scanning and watching

- **Full scan** walks each mounted drive, upserts changed files (size or mtime differ), and removes rows not seen. Runs at startup, on the schedule, and on "Rescan now".
- **Live watching** uses `notify` on each drive root. Debounce events for 2 s, then update affected paths. Large libraries may need `fs.inotify.max_user_watches` raised; the installer sets it via `/etc/sysctl.d/`.
- **Unmounted drive safety:** before every scan, and when the watcher reports the root gone, check `/proc/self/mountinfo` for a mount with the drive's UUID. Don't just test whether the root folder exists: when a drive is unplugged, its mount point usually remains as an empty folder on the system disk.
  - If the UUID isn't mounted, mark the drive `mounted = 0`, log an activity entry, skip it, and **never** delete its rows.
  - If the UUID is mounted at a different path, update `root` and log it.
  - As a second guard, if a mounted drive's scan finds no files at all while the catalog has files for it, treat it as unmounted.
- Never follow symlinks out of a root. Unreadable paths are logged and skipped.
- Performance target (about 15,000 files): first full scan under 2 minutes, unchanged rescan under 10 s, live change visible in the app within 5 s.

### File name parsing

- **Episode:** `S01E02`, `s1e2`, `1x02`, multi-episode `S01E01-E02` / `S01E01E02` / `S01E01-02`. Show name from the show folder when under a `tv_dirs` folder (as Plex does), else from text before the code, else from the nearest non-season folder. A video under a TV folder with no code is an episode with no number (`naming` problem); its season comes from a `Season N` / `Specials` folder.
- **Movie:** title then year as `(1999)`, `[1999]` or `.1999.` (1900 to next year). A bracketed year wins over a bare one ("Wonder Woman 1984 (2020)" is 2020), and a year with no title before it belongs to the title ("1917 (2019)"). A file with no year takes title and year from its folder if the folder has one.
- **Cleanup:** names with no spaces (scene style) have `.` turned into spaces; `_` always is. Everything after the year or code is dropped. With no year, the title ends at the first release tag (`1080p`, `2160p`, `x264`, `x265`, `HEVC`, `BluRay`, `WEB-DL`, `HDR`, bracketed groups).
- **Subtitles:** language and flag suffixes (`.en`, `.eng`, `.forced`, `.sdh`) are removed before parsing, so a subtitle gets the same `title_id` as its video.
- **title_key:** lowercase, no punctuation (apostrophes dropped without a gap), `&` as "and", no leading "the", single spaces. For shows, a trailing year is removed first, so `Doctor Who (2005)` and `Doctor Who` match (shows that differ only by year would merge; accepted).
- Folder hints from `movie_dirs` / `tv_dirs`. Anything unparsed is `unknown`.

### Checks (fill the `problems` table after each scan)

| Kind | Rule |
| --- | --- |
| `duplicate` | Same movie `title_key`+year, or same show+season+episode, in 2+ places. "Exact copy" if size and `quick_hash` match. |
| `split_show` | One show with episode files on more than one drive. |
| `wrong_drive` | A movie on a drive with role `tv`, or an episode on a drive with role `movies`. Skipped for `mixed` drives. |
| `missing_episode` | Gaps between lowest and highest episode found in a season. Specials (season 0) are skipped. Known limit: episodes missing before the first or after the last file on disk are not detected. |
| `naming` | Movie with no year, episode with no code, video outside movie/TV dirs. |
| `orphan_subtitle` | Subtitle with no video of the same base name in its folder. |
| `plex_unmatched` | (Plex on) video on disk with no `plex_parts.host_path` equal to its absolute path. |
| `plex_missing` | (Plex on) Plex part whose `host_path` is not in the catalog. Parts with no mapping are reported once as a Settings warning ("set up Plex path mapping"), not one problem per file. |

**Keeping dismissals.** Each problem has a `fingerprint`: blake3 of its kind, `title_id` and subject. The subject is the sorted files involved (`drive_id:rel_path`); for `missing_episode` it is the season and the missing episode numbers; for `split_show` it is the set of drives, so a new episode does not bring back a dismissed problem. After each check run, problems are upserted by fingerprint (keeping `dismissed` and `created`), and rows whose fingerprint no longer occurs are deleted. A dismissed problem stays dismissed until its files change.

### Plex integration (optional)

All calls send `X-Plex-Token`. Strictly read-only.

- `GET /library/sections`: find movie and TV libraries and their folder locations (container paths).
- `GET /library/sections/{id}/all` (and episode listings for shows): fill `plex_items`, including `thumb`, `viewCount`, `lastViewedAt`, and every `Media`/`Part` as a row in `plex_parts`.
- **Path mapping (Plex in Docker).** Plex reports container paths such as `/data/movies/Alien (1979)/Alien (1979).mkv`. To suggest a mapping for each section location:
  1. Take up to 50 of its part paths.
  2. Find catalog files whose `rel_path` ends with the same last two path components and has the same size.
  3. The differing prefixes give a `container` → `host` pair. If at least 90% of the sample agree, show it in Settings for one-click confirmation.

  Once confirmed, `host_path` is filled for every part. Documented manual fallback: `docker inspect <container>` lists the volume mounts.
- Posters: the service fetches each `thumb` once through Plex's `/photo/:/transcode` (resized to 300 px wide), caches it in `<data_dir>/posters/` (`/var/lib/mediaorg/posters/`), and serves it to the app. A new `thumb` in Plex gives a new cache file.
- **When it syncs:** after every full scan, every 30 minutes, and on "Sync now". Changing the path mapping re-maps the cached parts at once, with no new sync. A failed sync keeps the last good data and shows the error in Settings.
- `plex_unmatched` skips files modified less than an hour before the last sync (Plex may not have scanned them yet), and only covers files inside a mapped Plex library folder. The detail panel marks such files "not in Plex"; files outside every Plex folder are not marked.

### Reports

- The service keeps the `problems` table current after every scan or live change.
- `GET /reports/{kind}` returns a report as CSV or a self-contained HTML page: full inventory (`inventory`), all problems (`problems`, optionally one `problem_kind`), duplicates, split shows, missing episodes, naming issues, Plex mismatches (`plex`), and space by drive (`space`). Problem reports have one row per file involved, so a duplicate lists each copy with its drive, path and size. Dismissed problems are left out unless `include_dismissed=true`.
- CSV is RFC 4180 with a UTF-8 byte order mark (so spreadsheets read accented titles), with sizes both readable and in bytes. HTML works offline, follows the light or dark theme, and can be filtered and sorted by column.
- The app saves exports to the user's Downloads folder (never overwriting: `name (2).csv`), and offers Open and Show in folder.
- Optional weekly summary (setting, off by default): from 06:00, once a week, the service writes `summary-<date>.html` to `/var/lib/mediaorg/reports/` with library counts, drive use, open problems by kind and the problems found that week. It keeps the last 26. Whether one is due is read from the files on disk, so restarts don't cause extra summaries.
- Settings → about shows the catalog size and **Back up catalog**, which downloads a consistent copy (`VACUUM INTO`) without the `secrets` table, so the Plex token never leaves the server.

### HTTP API (JSON, `Authorization: Bearer <token>`)

| Method and path | Purpose |
| --- | --- |
| `GET /status` | Service version, uptime, watching state, last scan, counts. |
| `GET /drives` | Drives with size, free, mounted, file counts, space by category. |
| `GET /titles?q=&kind=&drive=&problems=&initial=&page=` (`initial`: `a`–`z` or `#`) | Library grid: movies and shows grouped as titles. |
| `GET /titles/{title_id}` | Title detail: locations per drive, seasons, files, problems, Plex info. |
| `GET /posters/{title_id}` | Cached poster image. |
| `GET /problems?kind=` · `POST /problems/{id}/dismiss` | Problems list. |
| `GET /activity?limit=` | Recent activity. |
| `POST /scan` | Start a full scan. |
| `POST /drives/detect` | Re-run drive detection and return candidates. |
| `GET /reports/{kind}?format=csv|html&problem_kind=` | Download a report (attachment). |
| `GET /catalog/backup` | Download a copy of the catalog without secrets. ||html` | Download a report. |
| `GET /settings` · `PUT /settings` | Settings screen (writes `settings.toml`). |
| `GET /plex/status` | Plex sync state: last sync, error, item and file counts, unmapped files, library folders. Also in `GET /status` when Plex is on. |
| `POST /plex/test` | Test an address and token (body optional; without one, the saved ones): server name, version, library folders. |
| `PUT /plex/token` | Save the Plex token (empty clears it). Write-only: never returned. |
| `POST /plex/sync` | Sync now; returns the Plex status after it. |
| `GET /plex/path-map/suggest` | Suggested container → host path mappings (needs one sync). |

## 4. Desktop app (`mediaorg`)

Dark theme by default, one window with a left sidebar. First launch asks for the service address (default `http://localhost:8740`) and token, then remembers them in `~/.config/mediaorg/app.toml`.

| Screen | v1 contents |
| --- | --- |
| **Overview** | Search box (jumps to Library results), one card per drive (path, used/total bar, movie and show counts), quick results, problem counts by kind, last scan time. |
| **Library** | Filters: All, Movies, TV, each drive, Has problems, plus an **A–Z bar** (A to Z, and # for titles starting with a number or symbol). Poster grid (Plex posters, or a coloured tile with initials if Plex is off). Title, year or season count, drive badge (drive1, drive2, both, split). Clicking a title opens a detail panel (see below). |
| **Drives** | Per drive: used/total and a block map of space by Movies, each large show (any show using 1% or more of the drive), other TV and free. A "Needs attention" panel (split shows, exact duplicates with the space they use) with **Show files** linking to the title. Recent activity list. |
| **Problems** | Opens on a **summary by kind**: count, a one-line explanation and what to do about it (e.g. duplicates: open the title, compare paths and Move to Trash), with CSV/HTML export per kind. Picking a kind shows a paginated list (Previous/Next) with title, detail, **Show title**, **Dismiss** and a "Back to summary" link. A toggle shows dismissed problems. |
| **Activity** | Chronological log: files added/removed, drives mounted/unmounted, scans, errors. |
| **Settings** | Drives (detected list, mounted status, Detect drives, rename/remove, role, "may be unplugged"), Background service (status, live watching, full scan schedule, last scan, Rescan now), Library rules, Plex (address, token, Test connection, path mappings with suggestions), Open folder mapping (app on another PC only), Reports (export inventory and problem reports, optional weekly summary), Appearance and about (theme, version, catalog size, back up catalog). |

**Library detail panel: exact file locations.** Selecting a title must show where every file is, not just the folder:

- Summary: kind, size, drive(s), episode count, problems.
- For a movie: each video file with its **full absolute path** (e.g. `/mnt/media1/Movies/Alien (1979)/Alien (1979).mkv`), drive, size, modified date, quality parsed from the name (e.g. 1080p) and any paired subtitle files.
- For a show: season chips (S01, S02, ...); picking a season lists every episode file with the same details, and each season shows which drive it is on.
- Selecting a file highlights it and shows its full path in a copyable box.
- **Copy full path** copies the selected file's path. **Open folder** opens the containing folder in the file manager (`xdg-open`) when the app runs on the server; on another PC it is hidden unless a path mapping (e.g. `/mnt/media1` to `smb://plexbox/media1`) is set in Settings.
- **Move to Trash** on a file: the first click turns into **Confirm Trash** / Cancel; confirming sends that one file to the desktop Trash (`gio trash` on Linux, Recycle Bin on Windows). This runs in the desktop app with the user's own permissions, through the same path mapping as Open folder, so the service stays read-only. Afterwards the app reloads the title, Library and Problems, and the service's watcher records the removal.
- `GET /titles/{title_id}` returns all of this, including `abs_path` for each file.

The app must stay responsive: all API calls are async, the grid loads in pages, posters load lazily.

## 5. Build phases

There is no CI. Each phase ends with a PR merged into `development`, after these pass locally on Windows: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. For phases 2 to 5, `cargo test` must also pass on the Fedora server (see Developing on Windows).

1. **Foundation.** Workspace, `.gitattributes`, `core` parser and catalog with migrations, parser test table of 40+ real-world names (including tricky titles such as `2001 A Space Odyssey (1968)` and `1917 (2019)`). *Done when:* `cargo test` passes on the parser and catalog.
2. **Service: detect, scan, watch, API.** Drive detection, full scan, live watching, unmounted-drive safety, checks (including `wrong_drive` and fingerprints), API endpoints, systemd unit. *Done when:* the service runs on the server, catalogs both drives, and `curl /titles?q=alien` returns the right drive and path.
3. **Desktop app: read-only screens.** Overview, Library, Drives (map only), Problems, Activity, Settings (view and save). *Done when:* the owner finds any title and its folder from the app, on the server and from another PC.
4. **Plex.** Section discovery, item and part sync, Docker path-map suggestion, posters, `plex_unmatched`/`plex_missing` checks, Test connection. *Done when:* Library shows Plex posters and Problems lists items Plex didn't match.
5. **Reports and polish.** CSV and HTML reports, Export buttons, optional weekly summary, packaging (`.desktop` file, systemd unit, `install.sh`, Fedora RPM via `packaging/build-rpm.sh`). *Done when:* the owner exports a duplicates report and a full inventory, and a fresh install on the server works by following section 7.

## 6. Testing

- Unit: parser (table-driven), title normalization, title IDs, each check rule, problem fingerprints (a dismissed problem survives a rescan), drive detection against sample `mountinfo` text (runs on Windows too).
- Integration: build a fake two-drive library in a temp dir with `tempfile`, run the service in-process, assert API responses; take one fake drive offline between scans and confirm rows remain.
- Plex: mock its responses with recorded JSON fixtures (`wiremock`), using container paths, and check that the path-map suggestion finds the right mapping.
- Read-only guarantee: a test runs a full scan and checks over a fake library and asserts no file's content, name or mtime changed.
- Manual: run on the real server for a few days and compare counts with Plex.

## 7. Install

Step-by-step instructions live in [FEDORA_SETUP.md](FEDORA_SETUP.md). In short:

- Drives must be mounted at boot through `/etc/fstab` (e.g. under `/mnt`). Drives automounted under `/run/media/<user>` only appear after a desktop login, so the service would not see them at boot.
- Rust 1.85 or newer is required. If Fedora's packaged Rust is older, remove it (`sudo dnf remove rust cargo`) and install current Rust with rustup.
- **RPM (recommended):** see "Building and installing the RPM" below.


### Building and installing the RPM

The RPM installs both programs system-wide (`/usr/bin/mediaorgd`, `/usr/bin/mediaorg`), the systemd unit, the desktop launcher and icon, the inotify limit, the `mediaorg` user and `/var/lib/mediaorg`. On first install it writes `/etc/mediaorg/config.toml` with a random token. Use either the RPM or `install.sh` on a machine, not both.

**1. Build tools (once, on the machine that builds):**

```bash
sudo dnf install git gcc pkgconf-pkg-config rpm-build acl \
  libxkbcommon-devel wayland-devel fontconfig-devel
rustc --version        # needs 1.85+; if older: sudo dnf remove rust cargo, then install rustup
```

**2. Build the package:**

```bash
cd ~/Media-Organizer-App
git pull
cargo test             # optional, recommended
packaging/build-rpm.sh # builds release binaries, then the RPM
```

The package lands in `target/rpm/`, named like `media-organizer-0.1.0-1.fc45.x86_64.rpm`. The version comes from `version` in the workspace `Cargo.toml`. Use `packaging/build-rpm.sh --no-build` to package binaries you already built.

**3. Install it** (on the same machine, or copy it first, e.g. `scp target/rpm/media-organizer-*.rpm gamerig:~`):

```bash
sudo dnf install ./target/rpm/media-organizer-*.rpm
```

If this machine used `install.sh` before, remove those copies first so only one is on the path (the catalog, settings and config are kept):

```bash
sudo systemctl disable --now mediaorgd
sudo rm -f /usr/local/bin/mediaorgd /etc/systemd/system/mediaorgd.service
rm -f ~/.local/bin/mediaorg ~/.local/share/applications/media-organizer.desktop
sudo systemctl daemon-reload
```

**4. Let the service read the drives.** The RPM does not change permissions on your drives. For each media root (repeat per drive):

```bash
sudo setfacl -R -m u:mediaorg:rX /mnt/media1
sudo find /mnt/media1 -type d -exec setfacl -d -m u:mediaorg:rX {} +
sudo -u mediaorg ls /mnt/media1    # should list the folders
```

If that last command fails with "Permission denied" on a parent folder, add pass-through on it: `sudo setfacl -m u:mediaorg:x /run/media/<you>` (for example). NTFS and exFAT drives have no ACLs; mount them with options that let other users read them.

**5. Optional, app on another PC:** edit `/etc/mediaorg/config.toml`, set `listen = "0.0.0.0:8740"`, and open the port to your home network only (adjust the subnet):

```bash
sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=8740 protocol=tcp accept'
sudo firewall-cmd --reload
```

**6. Start the service and check it:**

```bash
sudo systemctl enable --now mediaorgd
systemctl status mediaorgd
TOKEN=$(sudo sed -n 's/^token *= *"\(.*\)"/\1/p' /etc/mediaorg/config.toml)
curl -s -H "Authorization: Bearer $TOKEN" http://localhost:8740/status
```

**7. Open the app.** Launch **Media Organizer** from the app menu (or run `mediaorg`). On first launch enter the address `http://localhost:8740` (or `http://<server>:8740` from another PC) and the token from step 6. Then open Settings, click **Detect drives**, and confirm them.

**Upgrading:** pull, rebuild with `packaging/build-rpm.sh`, then `sudo dnf upgrade ./target/rpm/media-organizer-*.rpm`. The service restarts automatically and the config, catalog and Plex token are kept. The release number is always `1`, so if `version` in `Cargo.toml` hasn't changed, use `sudo dnf reinstall ./target/rpm/media-organizer-*.rpm` instead (or bump the version).

**Uninstalling:** `sudo dnf remove media-organizer`. `/etc/mediaorg` and `/var/lib/mediaorg` are left in place; delete them by hand to remove all data.

**Gaming PC (v2):** install the same RPM the same way, then set the games role and grant read access to the launcher and ROM folders as described in [BUILD_SPEC_V2_GAMES.md](BUILD_SPEC_V2_GAMES.md), section 5.

### Manual install with install.sh

On the Fedora server, from a clone of the repo:

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config acl \
  libxkbcommon-devel wayland-devel fontconfig-devel   # GUI libraries; check iced's current requirements
cargo build --release
sudo packaging/install.sh            # add --lan if the app will run on another PC
```

`install.sh` is idempotent and does the following:

1. Creates the system user: `useradd --system --no-create-home mediaorg`.
2. Creates `/etc/mediaorg/` and `/var/lib/mediaorg/{posters,reports}` (the latter owned by `mediaorg`).
3. Writes `/etc/mediaorg/config.toml` if it doesn't exist, with a random token (`openssl rand -hex 32`) and `listen = "127.0.0.1:8740"`, or `0.0.0.0:8740` with `--lan`. It prints the token for the app's first launch.
4. Sets `fs.inotify.max_user_watches = 524288` in `/etc/sysctl.d/90-mediaorg.conf` and applies it.
5. Grants read access on each drive root it finds (asking for confirmation first): `setfacl -R -m u:mediaorg:rX <root>` and `setfacl -d -m u:mediaorg:rX <root>`. Re-run it after adding a drive.
6. Installs `mediaorgd` to `/usr/local/bin/` and the systemd unit, then `systemctl enable --now mediaorgd`. The unit runs with `ProtectSystem=strict` and only `/var/lib/mediaorg` writable, so systemd itself enforces that the service never writes to the drives.
7. Installs `mediaorg` to `~/.local/bin/`, `media-organizer.desktop` to `~/.local/share/applications/` and its icon to `~/.local/share/icons/hicolor/scalable/apps/` for the invoking user, and writes `~/.config/mediaorg/app.toml` (mode 600) with the local address and token if it doesn't exist, so the app on the server skips the first-launch prompt. The app sets its Wayland app ID to `media-organizer` to match the launcher.

Options: `--lan` (listen on `0.0.0.0`; also switches an existing config), `--yes` (grant drive access without asking), `--no-app` (service only).

Details of step 5: default ACLs go on every existing folder, not only the root, so files added later to existing folders stay readable. Parent folders the service can't pass through (such as `/run/media/<user>`) get `u:mediaorg:x`. NTFS and exFAT have no ACLs; the script warns and the drive must be mounted with options that let other users read it. On SELinux (Fedora default) the installed files are relabelled with `restorecon`; a service in `/usr/local/bin` runs as `unconfined_service_t`, so ACLs are all it needs to read the drives.

Plex in Docker: the container must use `--network host` or publish `32400`, so the service can reach `http://localhost:32400`.

Open port 8740 to the local subnet only if the app will run on another PC:
`sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=192.168.1.0/24 port port=8740 protocol=tcp accept'` (adjust the subnet), then `sudo firewall-cmd --reload`.

## 8. Decisions

- **Scope:** view and report, plus single-file Move to Trash with confirmation (added by Jason, 2026-12-06). The service stays read-only; no moves, renames, permanent deletes or bulk actions.
- **GUI toolkit:** `iced`.
- **Drives:** detected automatically (mounts + Plex library folders + filesystem UUID), confirmed in Settings.
- **Size:** about 1,937 movies and 136 TV series, estimated 10,000 to 15,000 files.
- **Drive roles:** one movie drive and one TV drive; content on the wrong drive is a `wrong_drive` problem.
- **Duplicates:** no intentional multiple versions, so every duplicate is a problem. No extras on disk.
- **Plex:** runs in Docker; container paths are mapped to host paths, with mappings suggested automatically.
- **Platform:** developed on Windows, deployed only to Fedora 45 GNOME. Linux-only code sits behind `cfg`; release builds are made on the server.
- **Workflow:** no CI; PRs into `development`, checks run locally (and on the server for phases 2 to 5).
- **No tray icon** in v1 (GNOME has none by default).
- **Games:** v2, after movies and TV ship, on the separate Linux gaming PC (section 9). Confirmed 2026-12-06.

## 9. Games (v2)

Games tracking for the separate Fedora gaming PC is specified in its own document: [BUILD_SPEC_V2_GAMES.md](BUILD_SPEC_V2_GAMES.md). In short: the same `mediaorgd` RPM runs there with a games role (Steam incl. Proton, Heroic, Lutris, ROM folders, RetroArch/ES-DE, loose installs), the desktop app connects to both machines, and a Games screen offers Library, Shelves and Storage views. It stays read-only and starts after v1 ships (build phases 6 to 9).
