//! HTTP JSON API (docs/BUILD_SPEC.md, "HTTP API"). Every route needs
//! `Authorization: Bearer <token>`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use mediaorg_api::{
    ActivityEntry, ActivityQuery, ApiError, DiskStorage, DriveCandidate, DriveInfo, FileInfo,
    GameDetail, GameFileInfo, GameInstall, GamePage, GameQuery, GameShelves, GameSort,
    GameStorage, GameSummary, PathMapSuggestion, PlexInfo, PlexStatus, PlexTestRequest,
    PlexTestResult, PlexTokenRequest, ProblemCount, ProblemInfo, ProblemList, ProblemQuery,
    ReportFormat, ReportKind, ReportQuery, ScanStarted, ScanStopped, SeasonInfo, Settings, ShelfCount,
    SourceBytes, SpaceBlock, Status, TitleDetail, TitleKind, TitlePage, TitleQuery, TitleRow,
    TitleSummary,
};
use mediaorg_core::catalog::{GameFilter, GameRecord, GameSortBy, Problem, TitleFilter};
use mediaorg_core::games::system_label;
use mediaorg_core::parser::{self, ParseRules, SUBTITLE_EXTS, parse_path};
use mediaorg_core::{Drive, FileKind, FileRecord, normalize};

use crate::state::{Shared, blocking};
use crate::{config, detect, platform, plex, reports, scan, schedule};

/// Shows using at least this share of a drive get their own block in the map.
const LARGE_SHOW_PERCENT: i64 = 1;
const DEFAULT_PER_PAGE: u32 = 100;
const MAX_PER_PAGE: u32 = 500;

pub fn router(state: Shared) -> Router {
    Router::new()
        .route("/status", get(status))
        .route("/drives", get(drives))
        .route("/drives/detect", post(detect_drives))
        .route("/titles", get(titles))
        .route("/titles/{title_id}", get(title_detail))
        .route("/posters/{title_id}", get(poster))
        .route("/games", get(games_list))
        .route("/games/shelves", get(games_shelves))
        .route("/games/storage", get(games_storage))
        .route("/games/covers/{id}", get(game_cover))
        .route("/games/{id}", get(game_detail))
        .route("/problems", get(problems))
        .route("/problems/{id}/dismiss", post(dismiss))
        .route("/activity", get(activity))
        .route("/scan", post(start_scan))
        .route("/scan/stop", post(stop_scan))
        .route("/reports/{kind}", get(report))
        .route("/catalog/backup", get(backup))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/plex/status", get(plex_status))
        .route("/plex/test", post(plex_test))
        .route("/plex/token", put(plex_token))
        .route("/plex/sync", post(plex_sync))
        .route("/plex/path-map/suggest", get(plex_suggest))
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state)
}

// ----- errors and auth -----

pub struct Error(StatusCode, String);

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(ApiError { error: self.1 })).into_response()
    }
}

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("request failed: {e:#}");
        Error(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}

type ApiResult<T> = Result<Json<T>, Error>;

fn not_found(what: &str) -> Error {
    Error(StatusCode::NOT_FOUND, format!("{what} not found"))
}

fn require_media(state: &crate::state::AppState) -> Result<(), Error> {
    if state.roles.media {
        Ok(())
    } else {
        Err(Error(StatusCode::NOT_FOUND, "role_disabled".into()))
    }
}

fn require_games(state: &crate::state::AppState) -> Result<(), Error> {
    if state.roles.games {
        Ok(())
    } else {
        Err(Error(StatusCode::NOT_FOUND, "role_disabled".into()))
    }
}

/// Constant-time comparison, so the token can't be guessed byte by byte.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn auth(State(state): State<Shared>, req: Request, next: Next) -> Response {
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if same(given.as_bytes(), state.token.as_bytes()) {
        next.run(req).await
    } else {
        Error(StatusCode::UNAUTHORIZED, "missing or wrong token".into()).into_response()
    }
}

// ----- status and drives -----

async fn status(State(state): State<Shared>) -> ApiResult<Status> {
    let st = state.clone();
    let games_on = state.roles.games;
    let (files, (movies, shows), (game_count, rom_count), problems, drives, catalog_bytes) =
        blocking(move || {
            st.db(|c| {
                Ok((
                    c.file_count(None)?,
                    c.title_counts()?,
                    if games_on {
                        c.game_counts()?
                    } else {
                        (0, 0)
                    },
                    c.problem_counts()?,
                    c.drives()?,
                    c.size_bytes()?,
                ))
            })
        })
        .await?;
    let st = state.clone();
    let plex = if state.roles.media && state.settings().plex.enabled {
        Some(blocking(move || plex::status(&st)).await?)
    } else {
        None
    };
    Ok(Json(Status {
        version: env!("CARGO_PKG_VERSION").into(),
        uptime_secs: state.started.elapsed().as_secs(),
        watching: state.is_watching(),
        scanning: state.is_scanning(),
        last_scan: drives.iter().filter_map(|d| d.last_scan.clone()).max(),
        capabilities: state.roles.capabilities(),
        file_count: files,
        movie_count: movies,
        show_count: shows,
        game_count,
        rom_count,
        problem_count: problems.iter().map(|(_, n)| n).sum(),
        catalog_bytes,
        plex,
    }))
}

async fn drives(State(state): State<Shared>) -> ApiResult<Vec<DriveInfo>> {
    let settings = state.settings();
    let st = state.clone();
    let rows = blocking(move || {
        st.db(|c| {
            let mut out = Vec::new();
            for d in c.drives()? {
                let usage = c.drive_usage(d.id)?;
                out.push((d, usage));
            }
            Ok(out)
        })
    })
    .await?;
    let infos = rows
        .into_iter()
        .map(|(d, u)| {
            let used = u.movie_bytes + u.tv_bytes + u.other_bytes;
            let scale = d.total_bytes.unwrap_or(used).max(1);
            let mut space = Vec::new();
            if u.movie_bytes > 0 {
                space.push(SpaceBlock {
                    label: "Movies".into(),
                    bytes: u.movie_bytes,
                    title_id: None,
                });
            }
            let mut other_tv = 0;
            for s in &u.shows {
                if s.bytes * 100 >= scale * LARGE_SHOW_PERCENT {
                    space.push(SpaceBlock {
                        label: s.title.clone(),
                        bytes: s.bytes,
                        title_id: Some(s.title_id.clone()),
                    });
                } else {
                    other_tv += s.bytes;
                }
            }
            if other_tv > 0 {
                space.push(SpaceBlock {
                    label: "Other TV".into(),
                    bytes: other_tv,
                    title_id: None,
                });
            }
            if u.other_bytes > 0 {
                space.push(SpaceBlock {
                    label: "Other files".into(),
                    bytes: u.other_bytes,
                    title_id: None,
                });
            }
            if let Some(free) = d.free_bytes {
                space.push(SpaceBlock {
                    label: "Free".into(),
                    bytes: free,
                    title_id: None,
                });
            }
            DriveInfo {
                removable: settings
                    .drives
                    .iter()
                    .any(|s| s.label == d.label && s.removable),
                id: d.id,
                label: d.label,
                root: d.root,
                uuid: d.uuid,
                role: d.role,
                mounted: d.mounted,
                total_bytes: d.total_bytes,
                free_bytes: d.free_bytes,
                last_scan: d.last_scan,
                file_count: u.file_count,
                movie_count: u.movie_count,
                show_count: u.show_count,
                space,
            }
        })
        .collect();
    Ok(Json(infos))
}

async fn detect_drives(State(state): State<Shared>) -> ApiResult<Vec<DriveCandidate>> {
    let settings = state.settings();
    let media = state.roles.media;
    let games = state.roles.games;
    let found = blocking(move || {
        let mounts = platform::read_mounts();
        let mut out = if media {
            detect::detect(&mounts, &settings, platform::uuid_of_device)
        } else {
            Vec::new()
        };
        if games {
            for c in crate::games::detect_game_candidates(&mounts, &settings, platform::uuid_of_device) {
                if !out.iter().any(|x| x.root == c.root) {
                    out.push(c);
                }
            }
        }
        Ok(out)
    })
    .await?;
    Ok(Json(found))
}

// ----- titles -----

fn badge(kind: TitleKind, drives: &[String]) -> String {
    match (drives.len(), kind) {
        (0, _) => "none".into(),
        (1, _) => drives[0].clone(),
        (_, TitleKind::Movie) => "both".into(),
        (_, TitleKind::Show) => "split".into(),
    }
}

fn summary(row: TitleRow, labels: &HashMap<i64, String>) -> TitleSummary {
    let mut drives: Vec<String> = row
        .drive_ids
        .iter()
        .filter_map(|id| labels.get(id).cloned())
        .collect();
    drives.sort();
    TitleSummary {
        drive_badge: badge(row.kind, &drives),
        drives,
        title_id: row.title_id,
        kind: row.kind,
        title: row.title,
        year: row.year,
        season_count: row.season_count,
        video_count: row.video_count,
        size_bytes: row.size_bytes,
        problem_count: row.problem_count,
    }
}

async fn titles(State(state): State<Shared>, Query(q): Query<TitleQuery>) -> ApiResult<TitlePage> {
    require_media(&state)?;
    let per_page = q
        .per_page
        .unwrap_or(DEFAULT_PER_PAGE)
        .clamp(1, MAX_PER_PAGE);
    let page = q.page.unwrap_or(1).max(1);
    let st = state.clone();
    let (rows, total, labels) = blocking(move || {
        st.db(|c| {
            let drives = c.drives()?;
            let drive_id = match &q.drive {
                Some(label) => match drives.iter().find(|d| &d.label == label) {
                    Some(d) => Some(d.id),
                    None => return Ok((Vec::new(), 0, HashMap::new())),
                },
                None => None,
            };
            let filter = TitleFilter {
                q: q.q.as_deref().map(normalize::title_key),
                kind: q.kind,
                drive_id,
                problems_only: q.problems.unwrap_or(false),
                initial: q.initial,
                limit: per_page,
                offset: (page - 1) * per_page,
            };
            let (rows, total) = c.titles(&filter)?;
            let labels = drives.into_iter().map(|d| (d.id, d.label)).collect();
            Ok((rows, total, labels))
        })
    })
    .await?;
    let items = rows.into_iter().map(|r| summary(r, &labels)).collect();
    Ok(Json(TitlePage {
        total,
        page,
        per_page,
        items,
    }))
}

fn split_dir(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn file_info(
    f: &FileRecord,
    drive: Option<&Drive>,
    rules: &ParseRules,
    plex_folders: Option<&[String]>,
) -> FileInfo {
    let abs_path = drive
        .map(|d| d.abs_path(&f.rel_path))
        .unwrap_or_else(|| f.rel_path.clone());
    // "Not in Plex" only inside a Plex library folder; elsewhere unknown.
    let in_plex = plex_folders.and_then(|folders| {
        if f.plex_rating_key.is_some() {
            Some(true)
        } else {
            plex::is_under_any(&abs_path, folders).then_some(false)
        }
    });
    FileInfo {
        id: f.id,
        kind: f.kind,
        drive: drive.map(|d| d.label.clone()).unwrap_or_default(),
        drive_mounted: drive.is_some_and(|d| d.mounted),
        rel_path: f.rel_path.clone(),
        abs_path,
        size_bytes: f.size_bytes,
        mtime: f.mtime,
        quality: parse_path(&f.rel_path, rules).quality,
        season: f.season,
        episode: f.episode,
        episode_end: f.episode_end,
        subtitles: Vec::new(),
        in_plex,
    }
}

fn problem_info(p: Problem, names: &HashMap<String, String>) -> ProblemInfo {
    ProblemInfo {
        title: p.title_id.as_ref().and_then(|id| names.get(id).cloned()),
        id: p.id,
        kind: p.kind,
        title_id: p.title_id,
        detail: p.detail,
        file_ids: p.file_ids,
        created: p.created,
        dismissed: p.dismissed,
    }
}

async fn title_detail(
    State(state): State<Shared>,
    Path(title_id): Path<String>,
) -> ApiResult<TitleDetail> {
    require_media(&state)?;
    let rules = state.rules();
    let st = state.clone();
    let id = title_id.clone();
    let plex_on = state.settings().plex.enabled;
    let (files, drives, problems, watch, thumb, plex_parts) = blocking(move || {
        st.db(|c| {
            Ok((
                c.files_for_title(&id)?,
                c.drives()?,
                c.problems_for_title(&id)?,
                c.plex_watch(&id)?,
                c.poster_thumb(&id)?,
                c.plex_counts()?.1,
            ))
        })
    })
    .await?;
    if files.is_empty() {
        return Err(not_found("title"));
    }
    let by_id: HashMap<i64, &Drive> = drives.iter().map(|d| (d.id, d)).collect();
    let plex_folders = (plex_on && plex_parts > 0).then(|| plex::host_locations(&state));
    let folders = plex_folders.as_deref();
    let is_sub =
        |f: &FileRecord| f.kind == FileKind::Subtitle || SUBTITLE_EXTS.contains(&f.ext.as_str());

    let mut videos: Vec<FileInfo> = Vec::new();
    for f in files.iter().filter(|f| !is_sub(f)) {
        videos.push(file_info(
            f,
            by_id.get(&f.drive_id).copied(),
            &rules,
            folders,
        ));
    }
    let mut orphans = Vec::new();
    for f in files.iter().filter(|f| is_sub(f)) {
        let (dir, name) = split_dir(&f.rel_path);
        let base = parser::strip_subtitle_flags(stem(name)).to_lowercase();
        let drive = by_id.get(&f.drive_id).copied();
        let owner = videos.iter_mut().find(|v| {
            let (vdir, vname) = split_dir(&v.rel_path);
            v.drive == drive.map(|d| d.label.as_str()).unwrap_or_default()
                && vdir == dir
                && stem(vname).to_lowercase() == base
        });
        match owner {
            Some(v) => v.subtitles.push(
                drive
                    .map(|d| d.abs_path(&f.rel_path))
                    .unwrap_or_else(|| f.rel_path.clone()),
            ),
            None => orphans.push(file_info(f, drive, &rules, None)),
        }
    }

    let kind = TitleKind::of_id(&title_id);
    let first = files.iter().find(|f| !is_sub(f)).unwrap_or(&files[0]);
    let mut drive_labels: BTreeSet<String> = BTreeSet::new();
    let mut seasons: BTreeMap<i32, (i64, BTreeSet<String>)> = BTreeMap::new();
    for v in &videos {
        drive_labels.insert(v.drive.clone());
        if let Some(s) = v.season {
            let e = seasons.entry(s).or_default();
            e.0 += 1;
            e.1.insert(v.drive.clone());
        }
    }
    let drive_list: Vec<String> = drive_labels.into_iter().collect();
    let names = HashMap::from([(title_id.clone(), first.title.clone().unwrap_or_default())]);
    let summary = TitleSummary {
        title_id: title_id.clone(),
        kind,
        title: first.title.clone().unwrap_or_default(),
        year: first.year,
        season_count: seasons.len() as i64,
        video_count: videos.len() as i64,
        size_bytes: files.iter().map(|f| f.size_bytes).sum(),
        drive_badge: badge(kind, &drive_list),
        drives: drive_list,
        problem_count: problems.len() as i64,
    };
    Ok(Json(TitleDetail {
        summary,
        files: videos,
        orphan_subtitles: orphans,
        seasons: seasons
            .into_iter()
            .map(|(season, (n, d))| SeasonInfo {
                season,
                episode_count: n,
                drives: d.into_iter().collect(),
            })
            .collect(),
        problems: problems
            .into_iter()
            .map(|p| problem_info(p, &names))
            .collect(),
        plex: watch.filter(|_| plex_on).map(|w| PlexInfo {
            items: w.items,
            watched: w.watched,
            view_count: w.view_count,
            last_viewed_at: w.last_viewed_at,
        }),
        has_poster: plex_on && thumb.is_some(),
    }))
}

// ----- problems and activity -----

async fn problems(
    State(state): State<Shared>,
    Query(q): Query<ProblemQuery>,
) -> ApiResult<ProblemList> {
    let st = state.clone();
    let (items, counts, names, plex_names) = blocking(move || {
        st.db(|c| {
            Ok((
                c.problems(q.kind, q.include_dismissed.unwrap_or(false))?,
                c.problem_counts()?,
                c.title_names()?,
                c.plex_title_names()?,
            ))
        })
    })
    .await?;
    Ok(Json(ProblemList {
        counts: counts
            .into_iter()
            .map(|(kind, count)| ProblemCount { kind, count })
            .collect(),
        items: items
            .into_iter()
            .map(|p| {
                let mut info = problem_info(p, &names);
                if info.title.is_none()
                    && let Some(id) = info.title_id.take()
                {
                    // No files on disk, so no title page: name it from Plex.
                    info.title = plex_names.get(&id).cloned();
                }
                info
            })
            .collect(),
    }))
}

async fn dismiss(State(state): State<Shared>, Path(id): Path<i64>) -> Result<StatusCode, Error> {
    let st = state.clone();
    if blocking(move || st.db(|c| c.dismiss_problem(id))).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(not_found("problem"))
    }
}

async fn activity(
    State(state): State<Shared>,
    Query(q): Query<ActivityQuery>,
) -> ApiResult<Vec<ActivityEntry>> {
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let st = state.clone();
    let rows = blocking(move || st.db(|c| c.recent_activity(limit))).await?;
    Ok(Json(
        rows.into_iter()
            .map(|a| ActivityEntry {
                id: a.id,
                at: a.at,
                kind: a.kind,
                message: a.message,
            })
            .collect(),
    ))
}

// ----- scan and settings -----

async fn start_scan(State(state): State<Shared>) -> ApiResult<ScanStarted> {
    let started = !state.is_scanning() && state.scan_lock.try_lock().is_ok();
    if started {
        state.log("scan", "full scan requested");
        schedule::spawn_scan(&state);
    }
    Ok(Json(ScanStarted { started }))
}

async fn stop_scan(State(state): State<Shared>) -> ApiResult<ScanStopped> {
    let stopped = state.request_scan_stop();
    if stopped {
        state.log("scan", "scan stop requested");
    }
    Ok(Json(ScanStopped { stopped }))
}

async fn get_settings(State(state): State<Shared>) -> ApiResult<Settings> {
    Ok(Json(state.settings()))
}

async fn put_settings(
    State(state): State<Shared>,
    Json(new): Json<Settings>,
) -> ApiResult<Settings> {
    new.validate()
        .map_err(|e| Error(StatusCode::BAD_REQUEST, e))?;
    scan::Filter::new(&new.library)
        .map_err(|e| Error(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    let old = state.settings();
    let remap = old.plex.path_map != new.plex.path_map;
    let st = state.clone();
    let saved = new.clone();
    blocking(move || {
        config::save_settings(&st.settings_path, &saved)?;
        st.set_settings(saved);
        scan::sync_drives(&st)?;
        if remap {
            plex::remap(&st)?;
        }
        Ok(())
    })
    .await?;
    state.log("settings", "settings saved");
    state.watch_restart.notify_one();
    schedule::spawn_scan(&state);
    Ok(Json(new))
}

// ----- posters and Plex -----

/// Cache file name: the title id, made safe for a file name, plus a hash of
/// the Plex thumb path so a new poster in Plex gives a new file.
fn poster_file(title_id: &str, thumb: &str) -> String {
    let safe: String = title_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let hash = blake3::hash(thumb.as_bytes()).to_hex();
    format!("{safe}-{}.jpg", &hash[..12])
}

async fn poster(
    State(state): State<Shared>,
    Path(title_id): Path<String>,
) -> Result<Response, Error> {
    require_media(&state)?;
    if !state.settings().plex.enabled {
        return Err(not_found("poster"));
    }
    let st = state.clone();
    let id = title_id.clone();
    let thumb = blocking(move || st.db(|c| c.poster_thumb(&id)))
        .await?
        .ok_or_else(|| not_found("poster"))?;
    let path = state.poster_dir().join(poster_file(&title_id, &thumb));
    let bytes = match tokio::fs::read(&path).await {
        Ok(b) => b,
        Err(_) => {
            let st = state.clone();
            let client = blocking(move || plex::client_for(&st)).await?;
            let bytes = client
                .poster(&thumb)
                .await
                .map_err(|e| Error(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
            if let Some(dir) = path.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            if let Err(e) = tokio::fs::write(&path, &bytes).await {
                tracing::warn!("could not cache poster {}: {e}", path.display());
            }
            bytes
        }
    };
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "max-age=86400"),
        ],
        bytes,
    )
        .into_response())
}

async fn plex_status(State(state): State<Shared>) -> ApiResult<PlexStatus> {
    require_media(&state)?;
    let st = state.clone();
    Ok(Json(blocking(move || plex::status(&st)).await?))
}

/// Body optional: without one, tests the saved address and token.
async fn plex_test(State(state): State<Shared>, body: Bytes) -> ApiResult<PlexTestResult> {
    require_media(&state)?;
    let req: PlexTestRequest = if body.iter().all(u8::is_ascii_whitespace) {
        PlexTestRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| Error(StatusCode::BAD_REQUEST, e.to_string()))?
    };
    Ok(Json(plex::test(&state, req.url, req.token).await))
}

async fn plex_token(
    State(state): State<Shared>,
    Json(req): Json<PlexTokenRequest>,
) -> Result<StatusCode, Error> {
    require_media(&state)?;
    let st = state.clone();
    let token = req.token.trim().to_string();
    blocking(move || st.db(|c| c.set_secret(plex::TOKEN_KEY, &token))).await?;
    state.log(
        "settings",
        if req.token.trim().is_empty() {
            "Plex token cleared"
        } else {
            "Plex token saved"
        },
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Sync now and return the status after it (errors are in `status.error`).
async fn plex_sync(State(state): State<Shared>) -> ApiResult<PlexStatus> {
    require_media(&state)?;
    if !state.settings().plex.enabled {
        return Err(Error(
            StatusCode::CONFLICT,
            "Plex is turned off in settings".into(),
        ));
    }
    let _ = plex::sync_now(state.clone()).await;
    let st = state.clone();
    Ok(Json(blocking(move || plex::status(&st)).await?))
}

async fn plex_suggest(State(state): State<Shared>) -> ApiResult<Vec<PathMapSuggestion>> {
    require_media(&state)?;
    let st = state.clone();
    Ok(Json(blocking(move || plex::suggest(&st)).await?))
}

// ----- reports and backup -----

fn attachment(content_type: &'static str, name: &str, body: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        body,
    )
        .into_response()
}

async fn report(
    State(state): State<Shared>,
    Path(kind): Path<String>,
    Query(q): Query<ReportQuery>,
) -> Result<Response, Error> {
    let kind = ReportKind::from_slug(&kind).ok_or_else(|| not_found("report"))?;
    if kind == ReportKind::GamesInventory {
        require_games(&state)?;
    } else if kind != ReportKind::Problems {
        require_media(&state)?;
    }
    let format = q.format.unwrap_or_default();
    let st = state.clone();
    let big_unplayed = q.big_unplayed.unwrap_or(false);
    let body = blocking(move || {
        let r = if kind == ReportKind::GamesInventory {
            reports::build_games_inventory(&st, big_unplayed)?
        } else {
            reports::build(
                &st,
                kind,
                q.problem_kind,
                q.include_dismissed.unwrap_or(false),
            )?
        };
        Ok(reports::render(&r, format))
    })
    .await?;
    let content_type = match format {
        ReportFormat::Csv => "text/csv; charset=utf-8",
        ReportFormat::Html => "text/html; charset=utf-8",
    };
    Ok(attachment(
        content_type,
        &reports::file_name(kind, format),
        body.into_bytes(),
    ))
}

/// A consistent copy of the catalog, without the Plex token.
async fn backup(State(state): State<Shared>) -> Result<Response, Error> {
    let st = state.clone();
    let bytes = blocking(move || {
        let tmp = st
            .data_dir()
            .join(format!("backup-{}.db.tmp", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let result = st
            .db(|c| c.backup_to(&tmp))
            .and_then(|()| Ok(std::fs::read(&tmp)?));
        let _ = std::fs::remove_file(&tmp);
        result
    })
    .await?;
    state.log("backup", "catalog backup downloaded");
    let name = format!(
        "mediaorg-catalog-{}.db",
        chrono::Local::now().format("%Y-%m-%d")
    );
    Ok(attachment("application/vnd.sqlite3", &name, bytes))
}

// ----- games -----

fn game_summary(
    g: GameRecord,
    drives: &HashMap<i64, String>,
    problems: &HashMap<String, i64>,
) -> GameSummary {
    let tid = format!("g-{}", g.title_key);
    let problem_count = problems.get(&tid).copied().unwrap_or(0);
    let disk_label = g.disk_id.and_then(|id| drives.get(&id).cloned());
    let has_cover = g.cover_path.as_deref().is_some_and(|p| !p.is_empty());
    GameSummary {
        id: g.id,
        source: g.source,
        title: g.title,
        title_key: g.title_key,
        kind: g.kind,
        system: g.system,
        region: g.region,
        platform: g.platform,
        runner: g.runner,
        install_path: g.install_path,
        size_bytes: g.size_bytes,
        disk_id: g.disk_id,
        disk_label,
        playtime_min: g.playtime_min,
        last_played: g.last_played,
        has_cover,
        problem_count,
    }
}

async fn games_list(
    State(state): State<Shared>,
    Query(q): Query<GameQuery>,
) -> ApiResult<GamePage> {
    require_games(&state)?;
    let page = q.page.unwrap_or(1).max(1);
    let per_page = q.per_page.unwrap_or(DEFAULT_PER_PAGE).clamp(1, MAX_PER_PAGE);
    let sort = match q.sort.unwrap_or_default() {
        GameSort::Title => GameSortBy::Title,
        GameSort::Size => GameSortBy::Size,
        GameSort::LastPlayed => GameSortBy::LastPlayed,
    };
    let filter = GameFilter {
        q: q.q.filter(|s| !s.trim().is_empty()),
        source: q.source,
        system: q.system.filter(|s| !s.trim().is_empty()),
        kind: q.kind,
        problems_only: q.problems.unwrap_or(false),
        initial: q.initial.filter(|s| !s.trim().is_empty()),
        sort,
    };
    let st = state.clone();
    let (total, rows, drives, problems) = blocking(move || {
        st.db(|c| {
            let (total, rows) = c.query_games(&filter, page, per_page)?;
            let drives: HashMap<i64, String> =
                c.drives()?.into_iter().map(|d| (d.id, d.label)).collect();
            let problems = c.game_problem_counts_by_title_id()?;
            Ok((total, rows, drives, problems))
        })
    })
    .await?;

    let items = rows
        .into_iter()
        .map(|g| game_summary(g, &drives, &problems))
        .collect();
    Ok(Json(GamePage {
        total,
        page,
        per_page,
        items,
    }))
}

async fn game_detail(State(state): State<Shared>, Path(id): Path<i64>) -> ApiResult<GameDetail> {
    require_games(&state)?;
    let st = state.clone();
    let (main, installs_raw, drives, problems) = blocking(move || {
        st.db(|c| {
            let main = c.game_by_id(id)?;
            let Some(ref g) = main else {
                return Ok((None, Vec::new(), HashMap::new(), Vec::new()));
            };
            let same = c.games_by_title_key(&g.title_key)?;
            let mut installs = Vec::with_capacity(same.len());
            for inst in same {
                let files = c.game_files(inst.id)?;
                installs.push((inst, files));
            }
            let drives: HashMap<i64, String> =
                c.drives()?.into_iter().map(|d| (d.id, d.label)).collect();
            let tid = format!("g-{}", g.title_key);
            let problems = c.problems_for_title(&tid)?;
            Ok((main, installs, drives, problems))
        })
    })
    .await?;

    let main = main.ok_or_else(|| not_found("game"))?;
    let installs = installs_raw
        .into_iter()
        .map(|(g, files)| GameInstall {
            id: g.id,
            source: g.source,
            source_id: g.source_id,
            title: g.title,
            kind: g.kind,
            system: g.system,
            region: g.region,
            platform: g.platform,
            runner: g.runner,
            install_path: g.install_path,
            prefix_path: g.prefix_path,
            size_bytes: g.size_bytes,
            disk_id: g.disk_id,
            disk_label: g.disk_id.and_then(|id| drives.get(&id).cloned()),
            playtime_min: g.playtime_min,
            last_played: g.last_played,
            has_cover: g.cover_path.as_deref().is_some_and(|p| !p.is_empty()),
            files: files
                .into_iter()
                .map(|(abs_path, size_bytes)| GameFileInfo {
                    abs_path,
                    size_bytes,
                })
                .collect(),
        })
        .collect();

    let problems = problems
        .into_iter()
        .map(|p| ProblemInfo {
            id: p.id,
            kind: p.kind,
            title_id: p.title_id,
            title: Some(main.title.clone()),
            detail: p.detail,
            file_ids: p.file_ids,
            created: p.created,
            dismissed: p.dismissed,
        })
        .collect();

    Ok(Json(GameDetail {
        title: main.title,
        title_key: main.title_key,
        kind: main.kind,
        system: main.system,
        installs,
        problems,
    }))
}

async fn games_shelves(State(state): State<Shared>) -> ApiResult<GameShelves> {
    require_games(&state)?;
    let st = state.clone();
    let (sources, systems) = blocking(move || st.db(|c| c.games_shelves())).await?;
    let by_source = sources
        .into_iter()
        .map(|(s, count, total_bytes)| ShelfCount {
            key: s.as_str().to_string(),
            label: s.label().to_string(),
            count,
            total_bytes,
        })
        .collect();
    let by_system = systems
        .into_iter()
        .map(|(slug, count, total_bytes)| ShelfCount {
            label: system_label(&slug).to_string(),
            key: slug,
            count,
            total_bytes,
        })
        .collect();
    Ok(Json(GameShelves {
        by_source,
        by_system,
    }))
}

async fn games_storage(State(state): State<Shared>) -> ApiResult<GameStorage> {
    require_games(&state)?;
    let st = state.clone();
    let (drives, rows) = blocking(move || st.db(|c| Ok((c.drives()?, c.games_storage()?)))).await?;
    let mut by_disk: HashMap<i64, Vec<SourceBytes>> = HashMap::new();
    for (disk_id, source, bytes, count) in rows {
        by_disk
            .entry(disk_id)
            .or_default()
            .push(SourceBytes {
                source,
                bytes,
                count,
            });
    }
    let disks = drives
        .into_iter()
        .map(|d| DiskStorage {
            disk_id: d.id,
            label: d.label,
            root: d.root,
            total_bytes: d.total_bytes,
            free_bytes: d.free_bytes,
            by_source: by_disk.remove(&d.id).unwrap_or_default(),
        })
        .collect();
    Ok(Json(GameStorage { disks }))
}

async fn game_cover(State(state): State<Shared>, Path(id): Path<i64>) -> Result<Response, Error> {
    require_games(&state)?;
    let st = state.clone();
    let game = blocking(move || st.db(|c| c.game_by_id(id)))
        .await?
        .ok_or_else(|| not_found("cover"))?;
    let cover_path = game.cover_path.ok_or_else(|| not_found("cover"))?;
    let bytes = tokio::fs::read(&cover_path)
        .await
        .map_err(|_| not_found("cover"))?;
    let lower = cover_path.to_ascii_lowercase();
    let ct = if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    };
    Ok((
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "max-age=86400"),
        ],
        bytes,
    )
        .into_response())
}
