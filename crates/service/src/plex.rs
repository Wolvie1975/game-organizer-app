//! Plex integration, strictly read-only: library sections, items and their
//! files, posters. Plex runs in Docker, so it reports container paths; they
//! are mapped to host paths with `settings.plex.path_map` (suggested by
//! [`suggest`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use mediaorg_api::settings::PathMap;
use mediaorg_api::{PathMapSuggestion, PlexLocation, PlexStatus, PlexTestResult};
use mediaorg_core::catalog::{PlexItem, PlexPart};
use mediaorg_core::checks::{PlexCheckInput, ProblemKind, plex_checks};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

use crate::state::{AppState, Shared, blocking, now};

pub const TOKEN_KEY: &str = "plex_token";
/// Plex needs time to scan new files; newer files are not reported as
/// missing from Plex.
const SCAN_GRACE_SECS: i64 = 3600;
const PAGE: usize = 1000;
const SUGGEST_SAMPLE: usize = 50;

// ----- runtime state -----

/// In-memory Plex state (refilled by every sync).
#[derive(Debug, Default)]
pub struct PlexRuntime {
    pub syncing: bool,
    pub last_sync: Option<String>,
    /// Unix seconds of the last successful sync start.
    pub last_sync_epoch: Option<i64>,
    pub error: Option<String>,
    pub server_name: Option<String>,
    pub locations: Vec<PlexLocation>,
}

pub type PlexState = Mutex<PlexRuntime>;

fn runtime<T>(state: &AppState, f: impl FnOnce(&mut PlexRuntime) -> T) -> T {
    let mut guard = state.plex.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

// ----- Plex JSON -----

#[derive(Deserialize)]
struct Envelope<T> {
    #[serde(rename = "MediaContainer")]
    mc: T,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RootMc {
    #[serde(rename = "friendlyName")]
    friendly_name: Option<String>,
    version: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SectionsMc {
    #[serde(rename = "Directory")]
    directory: Vec<Section>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Section {
    #[serde(deserialize_with = "string_or_number")]
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    #[serde(rename = "Location", default)]
    pub locations: Vec<Location>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Location {
    pub path: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ItemsMc {
    #[serde(rename = "Metadata")]
    metadata: Vec<Metadata>,
    #[serde(rename = "totalSize")]
    total_size: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Metadata {
    #[serde(rename = "ratingKey", deserialize_with = "string_or_number")]
    pub rating_key: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    pub year: Option<i32>,
    pub thumb: Option<String>,
    #[serde(rename = "grandparentTitle")]
    pub grandparent_title: Option<String>,
    #[serde(rename = "grandparentThumb")]
    pub grandparent_thumb: Option<String>,
    #[serde(rename = "parentIndex")]
    pub parent_index: Option<i32>,
    pub index: Option<i32>,
    #[serde(rename = "viewCount")]
    pub view_count: Option<i64>,
    #[serde(rename = "lastViewedAt")]
    pub last_viewed_at: Option<i64>,
    #[serde(rename = "Media", default)]
    pub media: Vec<Media>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Media {
    #[serde(rename = "Part", default)]
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Part {
    pub file: Option<String>,
    pub size: Option<i64>,
}

fn string_or_number<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    })
}

// ----- client -----

#[derive(Clone)]
pub struct PlexClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl PlexClient {
    pub fn new(url: &str, token: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default();
        Self {
            base: url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http,
        }
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<reqwest::Response> {
        let res = self
            .http
            .get(format!("{}{path}", self.base))
            .header("X-Plex-Token", &self.token)
            .header("Accept", "application/json")
            .query(query)
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() {
                    anyhow!(
                        "cannot reach Plex at {} (is the container publishing port 32400?)",
                        self.base
                    )
                } else {
                    anyhow!("Plex request failed: {e}")
                }
            })?;
        match res.status().as_u16() {
            200..=299 => Ok(res),
            401 => bail!("Plex rejected the token"),
            code => bail!("Plex answered {code} for {path}"),
        }
    }

    async fn json<T: DeserializeOwned + Default>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        let res = self.get(path, query).await?;
        let env: Envelope<T> = res
            .json()
            .await
            .with_context(|| format!("unexpected reply from Plex for {path}"))?;
        Ok(env.mc)
    }

    /// (friendly name, version)
    pub async fn server(&self) -> Result<(Option<String>, Option<String>)> {
        let mc: RootMc = self.json("/", &[]).await?;
        Ok((mc.friendly_name, mc.version))
    }

    pub async fn sections(&self) -> Result<Vec<Section>> {
        let mc: SectionsMc = self.json("/library/sections", &[]).await?;
        Ok(mc.directory)
    }

    /// All items of a section; `plex_type` 1 = movies, 4 = episodes.
    pub async fn items(&self, section: &str, plex_type: u8) -> Result<Vec<Metadata>> {
        let mut out = Vec::new();
        loop {
            let query = [
                ("type", plex_type.to_string()),
                ("X-Plex-Container-Start", out.len().to_string()),
                ("X-Plex-Container-Size", PAGE.to_string()),
            ];
            let mc: ItemsMc = self
                .json(&format!("/library/sections/{section}/all"), &query)
                .await?;
            let got = mc.metadata.len();
            out.extend(mc.metadata);
            let total = mc.total_size.unwrap_or(out.len());
            if got == 0 || out.len() >= total {
                return Ok(out);
            }
        }
    }

    /// A poster, resized by Plex to 300 px wide.
    pub async fn poster(&self, thumb: &str) -> Result<Vec<u8>> {
        let query = [
            ("width", "300".to_string()),
            ("height", "450".to_string()),
            ("minSize", "1".to_string()),
            ("upscale", "1".to_string()),
            ("url", thumb.to_string()),
        ];
        let res = self.get("/photo/:/transcode", &query).await?;
        let is_image = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("image/"));
        anyhow::ensure!(is_image, "Plex did not return an image for {thumb}");
        Ok(res.bytes().await?.to_vec())
    }
}

// ----- path mapping -----

fn under(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    path == root || (path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/'))
}

/// Container path to host path: the longest matching mapping wins. A path
/// already under a drive root (Plex not in Docker) is used as is.
pub fn map_path(path: &str, maps: &[PathMap], drive_roots: &[String]) -> Option<String> {
    if let Some(m) = maps
        .iter()
        .filter(|m| !m.container.is_empty() && under(path, &m.container))
        .max_by_key(|m| m.container.len())
    {
        let rest = &path[m.container.trim_end_matches('/').len()..];
        return Some(format!("{}{rest}", m.host.trim_end_matches('/')));
    }
    drive_roots
        .iter()
        .any(|r| under(path, r))
        .then(|| path.to_string())
}

fn token(state: &AppState) -> Result<Option<String>> {
    state.db(|c| c.secret(TOKEN_KEY))
}

pub fn client_for(state: &AppState) -> Result<PlexClient> {
    let url = state.settings().plex.url;
    let token = token(state)?
        .filter(|t| !t.is_empty())
        .ok_or_else(|| anyhow!("no Plex token set"))?;
    Ok(PlexClient::new(&url, &token))
}

// ----- test, status -----

pub async fn test(state: &Shared, url: Option<String>, token_in: Option<String>) -> PlexTestResult {
    let result = async {
        let url = url
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| state.settings().plex.url);
        let token = match token_in.filter(|t| !t.trim().is_empty()) {
            Some(t) => t,
            None => {
                let st = state.clone();
                blocking(move || token(&st))
                    .await?
                    .ok_or_else(|| anyhow!("no Plex token set"))?
            }
        };
        let client = PlexClient::new(&url, &token);
        let (name, version) = client.server().await?;
        let sections = client.sections().await?;
        let locations = locations_of(
            &sections,
            &state.settings().plex.path_map,
            &drive_roots(state),
        );
        Ok::<_, anyhow::Error>((name, version, locations))
    }
    .await;
    match result {
        Ok((server_name, version, locations)) => PlexTestResult {
            ok: true,
            server_name,
            version,
            locations,
            error: None,
        },
        Err(e) => PlexTestResult {
            ok: false,
            server_name: None,
            version: None,
            locations: vec![],
            error: Some(format!("{e:#}")),
        },
    }
}

fn drive_roots(state: &AppState) -> Vec<String> {
    state
        .settings()
        .drives
        .into_iter()
        .map(|d| d.root)
        .collect()
}

fn locations_of(sections: &[Section], maps: &[PathMap], roots: &[String]) -> Vec<PlexLocation> {
    sections
        .iter()
        .filter(|s| s.kind == "movie" || s.kind == "show")
        .flat_map(|s| {
            s.locations.iter().map(|l| PlexLocation {
                section: s.title.clone(),
                kind: s.kind.clone(),
                container: l.path.clone(),
                host: map_path(&l.path, maps, roots),
            })
        })
        .collect()
}

pub fn status(state: &AppState) -> Result<PlexStatus> {
    let settings = state.settings();
    let token_set = token(state)?.is_some_and(|t| !t.is_empty());
    let (items, parts, unmapped) = state.db(|c| {
        let (items, parts) = c.plex_counts()?;
        let unmapped = c
            .plex_parts()?
            .iter()
            .filter(|p| p.host_path.is_none())
            .count() as i64;
        Ok((items, parts, unmapped))
    })?;
    Ok(runtime(state, |r| PlexStatus {
        enabled: settings.plex.enabled,
        token_set,
        syncing: r.syncing,
        last_sync: r.last_sync.clone(),
        error: r.error.clone(),
        server_name: r.server_name.clone(),
        items,
        parts,
        unmapped_parts: unmapped,
        locations: r.locations.clone(),
    }))
}

/// Host folders of the Plex libraries (mapped locations from the last sync).
pub fn host_locations(state: &AppState) -> Vec<String> {
    runtime(state, |r| {
        r.locations.iter().filter_map(|l| l.host.clone()).collect()
    })
}

/// True if `path` is inside one of `folders`.
pub fn is_under_any(path: &str, folders: &[String]) -> bool {
    folders.iter().any(|f| under(path, f))
}

// ----- sync -----

/// Sync items and parts from Plex, then refresh the Plex problems. Does
/// nothing when Plex is off or a sync is already running.
pub async fn sync(state: Shared) -> Result<()> {
    sync_with(state, false).await
}

/// Like [`sync`], but waits for a sync already running and then syncs again
/// (for "Sync now").
pub async fn sync_now(state: Shared) -> Result<()> {
    sync_with(state, true).await
}

async fn sync_with(state: Shared, wait: bool) -> Result<()> {
    if !state.settings().plex.enabled {
        let st = state.clone();
        return blocking(move || clear_problems(&st)).await;
    }
    let _guard = if wait {
        state.plex_sync_lock.lock().await
    } else {
        match state.plex_sync_lock.try_lock() {
            Ok(g) => g,
            Err(_) => return Ok(()),
        }
    };
    runtime(&state, |r| r.syncing = true);
    let started_epoch = chrono::Utc::now().timestamp();
    let started = now();
    let result = sync_inner(&state).await;
    let error = result.as_ref().err().map(|e| format!("{e:#}"));
    let changed_error = runtime(&state, |r| {
        r.syncing = false;
        let changed = r.error != error;
        r.error = error.clone();
        if error.is_none() {
            r.last_sync = Some(started.clone());
            r.last_sync_epoch = Some(started_epoch);
        }
        changed
    });
    match &result {
        Ok(msg) => {
            state.log("plex", msg);
            let st = state.clone();
            blocking(move || refresh_problems(&st)).await?;
        }
        Err(e) if changed_error => state.log("error", &format!("Plex sync failed: {e:#}")),
        Err(e) => tracing::warn!("Plex sync failed: {e:#}"),
    }
    result.map(|_| ())
}

async fn sync_inner(state: &Shared) -> Result<String> {
    let st = state.clone();
    let client = blocking(move || client_for(&st)).await?;
    let settings = state.settings();
    let roots = drive_roots(state);
    let (name, _) = client.server().await?;
    let sections = client.sections().await?;

    let mut items = Vec::new();
    let mut parts = Vec::new();
    for s in &sections {
        let (plex_type, kind) = match s.kind.as_str() {
            "movie" => (1, "movie"),
            "show" => (4, "episode"),
            _ => continue,
        };
        for m in client
            .items(&s.key, plex_type)
            .await
            .with_context(|| format!("reading library {}", s.title))?
        {
            for part in m.media.iter().flat_map(|md| &md.parts) {
                let Some(file) = &part.file else { continue };
                parts.push(PlexPart {
                    rating_key: m.rating_key.clone(),
                    plex_path: file.clone(),
                    host_path: map_path(file, &settings.plex.path_map, &roots),
                    size_bytes: part.size,
                });
            }
            let is_episode = kind == "episode";
            items.push(PlexItem {
                rating_key: m.rating_key,
                kind: kind.to_string(),
                title: m.title,
                year: m.year,
                show_title: m.grandparent_title,
                season: if is_episode { m.parent_index } else { None },
                episode: if is_episode { m.index } else { None },
                thumb: if is_episode {
                    m.grandparent_thumb
                } else {
                    m.thumb
                },
                view_count: m.view_count,
                last_viewed_at: m.last_viewed_at,
            });
        }
    }
    let locations = locations_of(&sections, &settings.plex.path_map, &roots);
    let unmapped = parts.iter().filter(|p| p.host_path.is_none()).count();
    let (n_items, n_parts) = (items.len(), parts.len());

    let st = state.clone();
    blocking(move || {
        st.db(|c| c.replace_plex(&items, &parts))?;
        link_files(&st)
    })
    .await?;
    runtime(state, |r| {
        r.server_name = name;
        r.locations = locations;
    });
    let mut msg = format!("Plex sync: {n_items} items, {n_parts} files");
    if unmapped > 0 {
        msg.push_str(&format!(
            "; {unmapped} files have no path mapping (set it up in Settings → Plex)"
        ));
    }
    Ok(msg)
}

/// Set `files.plex_rating_key` from the parts' host paths.
fn link_files(state: &AppState) -> Result<()> {
    let (files, drives, parts) =
        state.db(|c| Ok((c.all_files()?, c.drives()?, c.plex_parts()?)))?;
    let by_host: HashMap<&str, &str> = parts
        .iter()
        .filter_map(|p| Some((p.host_path.as_deref()?, p.rating_key.as_str())))
        .collect();
    let roots: HashMap<i64, &mediaorg_core::Drive> = drives.iter().map(|d| (d.id, d)).collect();
    let mut changes = Vec::new();
    for f in &files {
        let Some(d) = roots.get(&f.drive_id) else {
            continue;
        };
        let key = by_host
            .get(d.abs_path(&f.rel_path).as_str())
            .map(|k| k.to_string());
        if key != f.plex_rating_key {
            changes.push((f.id, key));
        }
    }
    state.db(|c| c.set_plex_keys(&changes))
}

fn clear_problems(state: &AppState) -> Result<()> {
    state.db(|c| {
        c.replace_problems(
            &[ProblemKind::PlexUnmatched, ProblemKind::PlexMissing],
            &[],
            &now(),
        )
    })?;
    Ok(())
}

/// Recompute the Plex problems from the cached Plex data. Called after each
/// sync and whenever the local checks run.
pub fn refresh_problems(state: &AppState) -> Result<()> {
    if !state.settings().plex.enabled {
        return clear_problems(state);
    }
    let Some((synced_at, locations)) = runtime(state, |r| {
        r.last_sync_epoch.map(|t| (t, r.locations.clone()))
    }) else {
        return Ok(()); // not synced yet: keep what is there
    };
    let host_locations: Vec<String> = locations.into_iter().filter_map(|l| l.host).collect();
    let (files, drives, parts) =
        state.db(|c| Ok((c.all_files()?, c.drives()?, c.plex_parts()?)))?;
    let rules = state.rules();
    let drafts = plex_checks(&PlexCheckInput {
        files: &files,
        drives: &drives,
        parts: &parts,
        host_locations: &host_locations,
        newer_than: synced_at - SCAN_GRACE_SECS,
        rules: &rules,
    });
    state.db(|c| {
        c.replace_problems(
            &[ProblemKind::PlexUnmatched, ProblemKind::PlexMissing],
            &drafts,
            &now(),
        )
    })?;
    Ok(())
}

/// After the path mapping changed: re-map the cached parts and locations.
pub fn remap(state: &AppState) -> Result<()> {
    let settings = state.settings();
    let roots = drive_roots(state);
    state.db(|c| c.set_part_host_paths(|p| map_path(p, &settings.plex.path_map, &roots)))?;
    runtime(state, |r| {
        for l in &mut r.locations {
            l.host = map_path(&l.container, &settings.plex.path_map, &roots);
        }
    });
    link_files(state)?;
    refresh_problems(state)
}

// ----- path map suggestions -----

/// Last two path components ("Alien (1979)/Alien (1979).mkv").
fn tail2(path: &str) -> &str {
    let mut slashes = path.rmatch_indices('/');
    slashes.next();
    match slashes.next() {
        Some((i, _)) => &path[i + 1..],
        None => path.trim_start_matches('/'),
    }
}

/// For each Plex library folder, sample its files and find the host folder
/// where the same files (same last two path parts and size) are catalogued.
pub fn suggest(state: &AppState) -> Result<Vec<PathMapSuggestion>> {
    let settings = state.settings();
    let locations = runtime(state, |r| r.locations.clone());
    let (files, drives, parts) =
        state.db(|c| Ok((c.all_files()?, c.drives()?, c.plex_parts()?)))?;
    let roots: HashMap<i64, &mediaorg_core::Drive> = drives.iter().map(|d| (d.id, d)).collect();

    // tail -> [(size, host abs path)]
    let mut index: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    for f in &files {
        let Some(d) = roots.get(&f.drive_id) else {
            continue;
        };
        let abs = d.abs_path(&f.rel_path);
        index
            .entry(tail2(&abs).to_string())
            .or_default()
            .push((f.size_bytes, abs));
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for loc in &locations {
        let container = loc.container.trim_end_matches('/');
        if !seen.insert(container.to_string()) {
            continue;
        }
        let sample: Vec<&PlexPart> = parts
            .iter()
            .filter(|p| under(&p.plex_path, container))
            .take(SUGGEST_SAMPLE)
            .collect();
        let mut votes: BTreeMap<String, u32> = BTreeMap::new();
        let mut matched = 0;
        for p in &sample {
            let rest = &p.plex_path[container.len()..];
            let mut prefixes = HashSet::new();
            for (size, abs) in index.get(tail2(&p.plex_path)).into_iter().flatten() {
                if p.size_bytes.is_some_and(|s| s != *size) || !abs.ends_with(rest) {
                    continue;
                }
                prefixes.insert(abs[..abs.len() - rest.len()].to_string());
            }
            if !prefixes.is_empty() {
                matched += 1;
            }
            for prefix in prefixes {
                *votes.entry(prefix).or_default() += 1;
            }
        }
        let Some((host, n)) = votes.into_iter().max_by_key(|(_, n)| *n) else {
            continue;
        };
        if host == container || n * 10 < matched * 9 {
            continue;
        }
        let already_set = settings
            .plex
            .path_map
            .iter()
            .any(|m| m.container.trim_end_matches('/') == container && m.host == host);
        out.push(PathMapSuggestion {
            container: container.to_string(),
            host,
            matched: n,
            sampled: sample.len() as u32,
            already_set,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_paths() {
        let maps = vec![
            PathMap {
                container: "/data".into(),
                host: "/mnt/other".into(),
            },
            PathMap {
                container: "/data/movies/".into(),
                host: "/mnt/media1/Movies".into(),
            },
        ];
        let roots = vec!["/mnt/media2".to_string()];
        assert_eq!(
            map_path("/data/movies/Alien (1979)/a.mkv", &maps, &roots).as_deref(),
            Some("/mnt/media1/Movies/Alien (1979)/a.mkv")
        );
        assert_eq!(
            map_path("/data/tv/x.mkv", &maps, &roots).as_deref(),
            Some("/mnt/other/tv/x.mkv")
        );
        assert_eq!(map_path("/data-old/x.mkv", &maps, &roots), None);
        // Native Plex: paths already on a drive.
        assert_eq!(
            map_path("/mnt/media2/TV Shows/x.mkv", &maps, &roots).as_deref(),
            Some("/mnt/media2/TV Shows/x.mkv")
        );
        assert_eq!(map_path("/elsewhere/x.mkv", &maps, &roots), None);
    }

    #[test]
    fn tails() {
        assert_eq!(
            tail2("/data/movies/Alien (1979)/Alien (1979).mkv"),
            "Alien (1979)/Alien (1979).mkv"
        );
        assert_eq!(tail2("/x.mkv"), "x.mkv");
        assert_eq!(tail2("a/b"), "a/b");
    }

    #[test]
    fn parses_plex_json() {
        let sections: Envelope<SectionsMc> = serde_json::from_str(
            r#"{"MediaContainer":{"size":2,"Directory":[
                {"key":"1","type":"movie","title":"Movies","Location":[{"id":1,"path":"/data/movies"}]},
                {"key":2,"type":"show","title":"TV Shows","Location":[{"id":2,"path":"/data/tv"}]},
                {"key":"3","type":"artist","title":"Music"}]}}"#,
        )
        .unwrap();
        assert_eq!(sections.mc.directory.len(), 3);
        assert_eq!(sections.mc.directory[1].key, "2");
        let items: Envelope<ItemsMc> = serde_json::from_str(
            r#"{"MediaContainer":{"size":1,"totalSize":1,"Metadata":[{"ratingKey":"10","type":"episode",
                "title":"Pilot","grandparentTitle":"Lost","grandparentThumb":"/library/metadata/9/thumb/1",
                "parentIndex":1,"index":1,"viewCount":2,
                "Media":[{"Part":[{"file":"/data/tv/Lost/Season 1/Lost - S01E01.mkv","size":123}]}]}]}}"#,
        )
        .unwrap();
        let m = &items.mc.metadata[0];
        assert_eq!(
            (m.parent_index, m.index, m.view_count),
            (Some(1), Some(1), Some(2))
        );
        assert_eq!(m.media[0].parts[0].size, Some(123));
    }
}
