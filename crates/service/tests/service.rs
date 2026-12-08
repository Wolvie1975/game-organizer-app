//! End-to-end: a fake two-drive library in a temp dir, scanned in-process,
//! queried through the HTTP router.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mediaorg_api::settings::DriveSetting;
use mediaorg_api::{DriveRole, Settings};
use mediaorg_core::Catalog;
use mediaorg_service::platform::ExistsProbe;
use mediaorg_service::{AppState, Shared, api, scan};
use serde_json::Value;
use tower::ServiceExt;

const TOKEN: &str = "test-token-0123456789";

struct Fixture {
    _dir: tempfile::TempDir,
    drive1: PathBuf,
    drive2: PathBuf,
    state: Shared,
    app: Router,
}

fn put(root: &Path, rel: &str, content: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let drive1 = dir.path().join("media1");
    let drive2 = dir.path().join("media2");

    // drive1: the movie drive
    put(&drive1, "Movies/Alien (1979)/Alien (1979).mkv", b"alien");
    put(&drive1, "Movies/Alien (1979)/Alien (1979).en.srt", b"sub");
    put(&drive1, "Movies/Dune (1984)/Dune (1984).mkv", b"dune84");
    put(&drive1, "Movies/Dune (2021)/Dune (2021).mkv", b"dune21");
    put(&drive1, "Movies/Heat (1995)/Heat (1995).mkv", b"heat");
    put(&drive1, "Movies/Untitled.mkv", b"x");
    put(&drive1, "Movies/Orphan/Orphan.en.srt", b"sub");
    put(&drive1, "Movies/Alien (1979)/Sample/clip.mkv", b"ignored");
    put(&drive1, "Movies/Alien (1979)/poster.jpg", b"not media");
    put(
        &drive1,
        "TV Shows/Lost/Season 2/Lost - S02E01.mkv",
        b"lost201",
    );
    put(&drive1, "Downloads/random clip.mkv", b"x");
    // drive2: the TV drive
    put(
        &drive2,
        "TV Shows/Lost/Season 1/Lost - S01E01.mkv",
        b"lost101",
    );
    put(
        &drive2,
        "TV Shows/Lost/Season 1/Lost - S01E03.mkv",
        b"lost103",
    );
    put(&drive2, "Movies/Heat (1995)/Heat (1995).mkv", b"heat");

    let drive = |label: &str, root: &Path, role| DriveSetting {
        label: label.into(),
        root: root.to_string_lossy().into_owned(),
        uuid: None,
        role,
        removable: false,
    };
    let settings = Settings {
        drives: vec![
            drive("drive1", &drive1, DriveRole::Movies),
            drive("drive2", &drive2, DriveRole::Tv),
        ],
        ..Default::default()
    };
    let state = AppState::new_with_roles(
        Catalog::open(dir.path().join("catalog.db")).unwrap(),
        settings,
        dir.path().join("settings.toml"),
        TOKEN.into(),
        mediaorg_service::config::RolesConfig {
            media: true,
            games: false,
        },
        Arc::new(ExistsProbe),
    );
    let app = api::router(state.clone());
    Fixture {
        _dir: dir,
        drive1,
        drive2,
        state,
        app,
    }
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(b) => req
            .header("Content-Type", "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json)
}

async fn get(app: &Router, uri: &str) -> Value {
    let (status, json) = call(app, "GET", uri, Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK, "GET {uri}: {json}");
    json
}

fn kinds(problems: &Value) -> BTreeMap<String, i64> {
    problems["counts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["kind"].as_str().unwrap().to_string(),
                c["count"].as_i64().unwrap(),
            )
        })
        .collect()
}

/// (rel path, size, mtime, content hash) of every file under `root`.
fn snapshot(root: &Path) -> Vec<(String, u64, std::time::SystemTime, String)> {
    let mut out: Vec<_> = walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let meta = e.metadata().unwrap();
            let hash = blake3::hash(&std::fs::read(e.path()).unwrap())
                .to_hex()
                .to_string();
            (
                e.path().to_string_lossy().into_owned(),
                meta.len(),
                meta.modified().unwrap(),
                hash,
            )
        })
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn requires_token() {
    let f = fixture();
    assert_eq!(
        call(&f.app, "GET", "/status", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &f.app,
            "GET",
            "/status",
            Some("wrong-token-0123456789"),
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&f.app, "GET", "/status", Some(TOKEN), None).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn scan_finds_titles_and_exact_locations() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();

    let status = get(&f.app, "/status").await;
    assert_eq!(status["file_count"], 12, "{status}"); // sample clip and poster excluded
    assert_eq!(status["movie_count"], 5);
    assert_eq!(status["show_count"], 1);

    // The spec's phase 2 acceptance check: /titles?q=alien gives drive and path.
    let page = get(&f.app, "/titles?q=alien").await;
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["drive_badge"], "drive1");
    let detail = get(&f.app, "/titles/m-alien-1979").await;
    let file = &detail["files"][0];
    let abs = file["abs_path"].as_str().unwrap();
    assert!(abs.starts_with(&*f.drive1.to_string_lossy()), "{abs}");
    assert!(
        abs.ends_with("Movies/Alien (1979)/Alien (1979).mkv"),
        "{abs}"
    );
    assert_eq!(file["drive"], "drive1");
    assert_eq!(file["subtitles"].as_array().unwrap().len(), 1);

    // Remakes are separate titles; the ignored Sample folder is not catalogued.
    assert_eq!(get(&f.app, "/titles?q=dune").await["total"], 2);
    assert_eq!(get(&f.app, "/titles?q=clip").await["total"], 0);

    // The show is split across drives.
    let shows = get(&f.app, "/titles?kind=show").await;
    assert_eq!(shows["items"][0]["title_id"], "s-lost");
    assert_eq!(shows["items"][0]["drive_badge"], "split");
    let lost = get(&f.app, "/titles/s-lost").await;
    assert_eq!(lost["seasons"][0]["drives"], serde_json::json!(["drive2"]));
    assert_eq!(lost["seasons"][1]["drives"], serde_json::json!(["drive1"]));

    // Drive filter and paging.
    assert_eq!(get(&f.app, "/titles?drive=drive2").await["total"], 2);
    let p2 = get(&f.app, "/titles?per_page=2&page=2").await;
    assert_eq!(p2["items"].as_array().unwrap().len(), 2);
    assert_eq!(p2["total"], 6);

    assert_eq!(
        call(&f.app, "GET", "/titles/m-nothing-0", Some(TOKEN), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    let drives = get(&f.app, "/drives").await;
    assert_eq!(drives[0]["label"], "drive1");
    assert_eq!(drives[0]["mounted"], true);
    assert_eq!(drives[1]["show_count"], 1);
    assert!(
        drives[0]["space"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["label"] == "Movies")
    );

    assert!(
        !get(&f.app, "/activity?limit=5")
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn checks_report_every_problem_kind() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();
    let problems = get(&f.app, "/problems").await;
    let counts = kinds(&problems);
    assert_eq!(counts.get("duplicate"), Some(&1), "{problems}");
    assert_eq!(counts.get("split_show"), Some(&1));
    assert_eq!(counts.get("wrong_drive"), Some(&2)); // Heat on drive2, Lost S02 on drive1
    assert_eq!(counts.get("missing_episode"), Some(&1));
    assert_eq!(counts.get("naming"), Some(&2)); // Untitled (no year), random clip (outside)
    assert_eq!(counts.get("orphan_subtitle"), Some(&1));

    let items = problems["items"].as_array().unwrap();
    let dup = items.iter().find(|p| p["kind"] == "duplicate").unwrap();
    assert!(
        dup["detail"].as_str().unwrap().contains("(exact copy)"),
        "{dup}"
    );
    assert_eq!(dup["title"], "Heat");
    let missing = items
        .iter()
        .find(|p| p["kind"] == "missing_episode")
        .unwrap();
    assert_eq!(missing["detail"], "Lost season 1: missing E02");

    // Filter by kind.
    let only = get(&f.app, "/problems?kind=naming").await;
    assert_eq!(only["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn dismissed_problem_stays_dismissed_after_rescan() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();
    let problems = get(&f.app, "/problems?kind=orphan_subtitle").await;
    let id = problems["items"][0]["id"].as_i64().unwrap();
    let (status, _) = call(
        &f.app,
        "POST",
        &format!("/problems/{id}/dismiss"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(
            &f.app,
            "POST",
            "/problems/999999/dismiss",
            Some(TOKEN),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    scan::full_scan(f.state.clone()).await.unwrap();
    assert!(
        get(&f.app, "/problems?kind=orphan_subtitle").await["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let all = get(
        &f.app,
        "/problems?kind=orphan_subtitle&include_dismissed=true",
    )
    .await;
    assert_eq!(all["items"][0]["dismissed"], true);
    assert_eq!(all["items"][0]["id"], id);
}

#[tokio::test]
async fn unplugged_drive_keeps_its_rows() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();
    let away = f.drive2.with_extension("away");
    std::fs::rename(&f.drive2, &away).unwrap();
    // An empty mount point folder stays behind, as on a real system.
    std::fs::create_dir(&f.drive2).unwrap();

    scan::full_scan(f.state.clone()).await.unwrap();
    let drives = get(&f.app, "/drives").await;
    assert_eq!(drives[1]["mounted"], false);
    assert_eq!(drives[1]["file_count"], 3, "rows kept while unmounted");
    assert_eq!(get(&f.app, "/titles?drive=drive2").await["total"], 2);

    std::fs::remove_dir(&f.drive2).unwrap();
    std::fs::rename(&away, &f.drive2).unwrap();
    scan::full_scan(f.state.clone()).await.unwrap();
    assert_eq!(get(&f.app, "/drives").await[1]["mounted"], true);
    let activity = get(&f.app, "/activity").await;
    assert!(
        activity
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["message"].as_str().unwrap().contains("not mounted"))
    );
}

#[tokio::test]
async fn live_changes_are_applied() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();
    let state = f.state.clone();
    let apply = move |paths: Vec<PathBuf>| {
        let st = state.clone();
        async move {
            tokio::task::spawn_blocking(move || scan::apply_paths(&st, &paths).unwrap())
                .await
                .unwrap()
        }
    };

    // New file.
    put(
        &f.drive1,
        "Movies/Inception (2010)/Inception (2010).mkv",
        b"inception",
    );
    let added = f
        .drive1
        .join("Movies/Inception (2010)/Inception (2010).mkv");
    assert_eq!(apply(vec![added.clone()]).await.added, 1);
    assert_eq!(get(&f.app, "/titles?q=inception").await["total"], 1);

    // New folder with files (e.g. moved in).
    put(
        &f.drive2,
        "TV Shows/Fargo/Season 1/Fargo - S01E01.mkv",
        b"f1",
    );
    put(
        &f.drive2,
        "TV Shows/Fargo/Season 1/Fargo - S01E02.mkv",
        b"f2",
    );
    assert_eq!(apply(vec![f.drive2.join("TV Shows/Fargo")]).await.added, 2);

    // Ignored paths do nothing.
    put(&f.drive1, "Movies/Inception (2010)/Sample/s.mkv", b"s");
    assert_eq!(
        apply(vec![f.drive1.join("Movies/Inception (2010)/Sample/s.mkv")])
            .await
            .added,
        0
    );

    // Deleted file and deleted folder.
    std::fs::remove_file(&added).unwrap();
    assert_eq!(apply(vec![added]).await.removed, 1);
    assert_eq!(get(&f.app, "/titles?q=inception").await["total"], 0);
    std::fs::remove_dir_all(f.drive2.join("TV Shows/Fargo")).unwrap();
    assert_eq!(
        apply(vec![f.drive2.join("TV Shows/Fargo")]).await.removed,
        2
    );

    // A whole drive disappearing is an unmount, not a mass delete.
    let away = f.drive2.with_extension("away");
    std::fs::rename(&f.drive2, &away).unwrap();
    let gone = f.drive2.join("TV Shows/Lost/Season 1/Lost - S01E01.mkv");
    assert_eq!(apply(vec![gone]).await.removed, 0);
    let drives = get(&f.app, "/drives").await;
    assert_eq!(drives[1]["mounted"], false);
    assert_eq!(drives[1]["file_count"], 3);
}

#[tokio::test]
async fn never_modifies_the_library() {
    let f = fixture();
    let before = (snapshot(&f.drive1), snapshot(&f.drive2));
    scan::full_scan(f.state.clone()).await.unwrap(); // includes quick hashing of duplicates
    scan::full_scan(f.state.clone()).await.unwrap();
    let paths = vec![f.drive1.join("Movies"), f.drive2.join("TV Shows")];
    let st = f.state.clone();
    tokio::task::spawn_blocking(move || scan::apply_paths(&st, &paths).unwrap())
        .await
        .unwrap();
    assert_eq!((snapshot(&f.drive1), snapshot(&f.drive2)), before);
}

#[tokio::test]
async fn settings_validation_and_plex_test_without_token() {
    let f = fixture();
    let s = get(&f.app, "/settings").await;
    assert_eq!(s["drive"][0]["label"], "drive1");
    assert_eq!(s["scan"]["full_scan"], "03:00");

    let mut bad = s.clone();
    bad["scan"]["full_scan"] = "25:99".into();
    let (status, body) = call(&f.app, "PUT", "/settings", Some(TOKEN), Some(bad)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("full_scan"));

    let mut bad_glob = s.clone();
    bad_glob["library"]["ignore"] = serde_json::json!(["**/[unclosed"]);
    assert_eq!(
        call(&f.app, "PUT", "/settings", Some(TOKEN), Some(bad_glob))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    // No token saved yet: the test fails cleanly.
    let (status, body) = call(&f.app, "POST", "/plex/test", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], false);
    assert!(body["error"].as_str().unwrap().contains("token"), "{body}");
}

// ----- Plex (mocked with wiremock, container paths as in Docker) -----

/// Make every file look old, so the Plex checks don't treat it as too new
/// for Plex to have picked up.
fn age_files(root: &Path) {
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    for e in walkdir::WalkDir::new(root).into_iter().flatten() {
        if e.file_type().is_file() {
            std::fs::File::options()
                .write(true)
                .open(e.path())
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
    }
}

fn part(file: &str, size: i64) -> Value {
    serde_json::json!({ "Part": [{ "file": file, "size": size }] })
}

async fn mock_plex() -> wiremock::MockServer {
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, ResponseTemplate};
    let server = wiremock::MockServer::start().await;
    let json = |v: Value| ResponseTemplate::new(200).set_body_json(v);
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("X-Plex-Token", "plex-secret"))
        .respond_with(json(serde_json::json!({
            "MediaContainer": { "friendlyName": "plexbox", "version": "1.41.0" }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections"))
        .respond_with(json(serde_json::json!({ "MediaContainer": { "Directory": [
            { "key": "1", "type": "movie", "title": "Movies", "Location": [{ "path": "/data/movies" }] },
            { "key": 2, "type": "show", "title": "TV Shows", "Location": [{ "path": "/data/tv" }] },
            { "key": "3", "type": "artist", "title": "Music", "Location": [{ "path": "/data/music" }] }
        ]}})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/1/all"))
        .and(query_param("type", "1"))
        .respond_with(json(serde_json::json!({ "MediaContainer": { "totalSize": 3, "Metadata": [
            { "ratingKey": "101", "type": "movie", "title": "Alien", "year": 1979,
              "thumb": "/library/metadata/101/thumb/1", "viewCount": 2, "lastViewedAt": 1_700_000_000,
              "Media": [part("/data/movies/Alien (1979)/Alien (1979).mkv", 5)] },
            { "ratingKey": 102, "type": "movie", "title": "Dune", "year": 2021,
              "Media": [part("/data/movies/Dune (2021)/Dune (2021).mkv", 6)] },
            { "ratingKey": "103", "type": "movie", "title": "Gone", "year": 2000,
              "Media": [part("/data/movies/Gone (2000)/Gone (2000).mkv", 9)] }
        ]}})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/library/sections/2/all"))
        .and(query_param("type", "4"))
        .respond_with(json(serde_json::json!({ "MediaContainer": { "totalSize": 2, "Metadata": [
            { "ratingKey": "201", "type": "episode", "title": "Pilot", "grandparentTitle": "Lost",
              "grandparentThumb": "/library/metadata/200/thumb/1", "parentIndex": 1, "index": 1,
              "viewCount": 1, "Media": [part("/data/tv/Lost/Season 1/Lost - S01E01.mkv", 7)] },
            { "ratingKey": "203", "type": "episode", "title": "Tabula Rasa", "grandparentTitle": "Lost",
              "parentIndex": 1, "index": 3,
              "Media": [part("/data/tv/Lost/Season 1/Lost - S01E03.mkv", 7)] }
        ]}})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/photo/:/transcode"))
        .and(query_param("url", "/library/metadata/101/thumb/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "image/jpeg")
                .set_body_bytes(b"JPEGDATA".to_vec()),
        )
        .expect(1) // the second request is served from the cache
        .mount(&server)
        .await;
    server
}

async fn get_raw(app: &Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .uri(uri)
        .header("Authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    (
        status,
        res.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

#[tokio::test]
async fn plex_sync_suggests_mapping_and_reports_mismatches() {
    let f = fixture();
    age_files(&f.drive1);
    age_files(&f.drive2);
    let plex = mock_plex().await;
    let mut s = f.state.settings();
    s.plex.enabled = true;
    s.plex.url = plex.uri();
    f.state.set_settings(s);
    scan::full_scan(f.state.clone()).await.unwrap();

    // Token: write-only, then Test connection lists the container folders.
    let (status, _) = call(
        &f.app,
        "PUT",
        "/plex/token",
        Some(TOKEN),
        Some(serde_json::json!({ "token": "plex-secret" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        !get(&f.app, "/settings")
            .await
            .to_string()
            .contains("plex-secret")
    );
    let (_, t) = call(&f.app, "POST", "/plex/test", Some(TOKEN), None).await;
    assert_eq!(t["ok"], true, "{t}");
    assert_eq!(t["server_name"], "plexbox");
    let containers: Vec<&str> = t["locations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["container"].as_str().unwrap())
        .collect();
    assert_eq!(containers, ["/data/movies", "/data/tv"]);
    let (_, bad) = call(
        &f.app,
        "POST",
        "/plex/test",
        Some(TOKEN),
        Some(serde_json::json!({ "token": "wrong" })),
    )
    .await;
    assert_eq!(bad["ok"], false);

    // Sync with no mapping: everything is unmapped, nothing is reported.
    let (status, st) = call(&f.app, "POST", "/plex/sync", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK, "{st}");
    assert_eq!(st["error"], Value::Null, "{st}");
    assert_eq!(
        (st["items"].as_i64(), st["parts"].as_i64()),
        (Some(5), Some(5))
    );
    assert_eq!(st["unmapped_parts"], 5);
    let k = kinds(&get(&f.app, "/problems").await);
    assert!(
        !k.contains_key("plex_unmatched") && !k.contains_key("plex_missing"),
        "{k:?}"
    );

    // The suggestion finds where Docker's folders are on the host.
    let root = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_string()
    };
    let movies_host = format!("{}/Movies", root(&f.drive1));
    let tv_host = format!("{}/TV Shows", root(&f.drive2));
    let sugg = get(&f.app, "/plex/path-map/suggest").await;
    let pairs: Vec<(String, String)> = sugg
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["container"].as_str().unwrap().into(),
                x["host"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        pairs,
        [
            ("/data/movies".to_string(), movies_host.clone()),
            ("/data/tv".to_string(), tv_host.clone())
        ],
        "{sugg}"
    );
    assert_eq!(sugg[0]["matched"], 2);

    // Use them: saving the settings re-maps the cached parts at once.
    let mut settings = get(&f.app, "/settings").await;
    settings["plex"]["path_map"] = serde_json::json!([
        { "container": "/data/movies", "host": movies_host },
        { "container": "/data/tv", "host": tv_host },
    ]);
    let (status, body) = call(&f.app, "PUT", "/settings", Some(TOKEN), Some(settings)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let st = get(&f.app, "/plex/status").await;
    assert_eq!(st["unmapped_parts"], 0, "{st}");
    assert_eq!(
        st["locations"][0]["host"].as_str(),
        Some(movies_host.as_str())
    );

    let problems = get(&f.app, "/problems").await;
    let k = kinds(&problems);
    // Not in Plex: Dune (1984), Heat and Untitled under drive1/Movies. Heat on
    // drive2 and Lost S02E01 on drive1 are outside Plex's folders.
    assert_eq!(k.get("plex_unmatched"), Some(&3), "{problems}");
    assert_eq!(k.get("plex_missing"), Some(&1), "{problems}");
    let details: Vec<&str> = problems["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["kind"].as_str().unwrap().starts_with("plex_"))
        .map(|p| p["detail"].as_str().unwrap())
        .collect();
    assert!(
        details.iter().any(|d| d.contains("Gone (2000).mkv")),
        "{details:?}"
    );
    assert!(
        details.iter().any(|d| d.contains("Dune (1984).mkv")),
        "{details:?}"
    );

    // Title detail: watch info, in-Plex markers, poster.
    let alien = get(&f.app, "/titles/m-alien-1979").await;
    assert_eq!(alien["has_poster"], true);
    assert_eq!(alien["plex"]["view_count"], 2);
    assert_eq!(alien["plex"]["watched"], 1);
    assert_eq!(alien["files"][0]["in_plex"], true);
    let heat = get(&f.app, "/titles/m-heat-1995").await;
    assert_eq!(heat["has_poster"], false);
    // drive1 copy: inside Plex's movie folder, not listed. drive2 copy: outside
    // every Plex folder, so unknown rather than "not in Plex".
    let mut in_plex: Vec<(String, Option<bool>)> = heat["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["drive"].as_str().unwrap().into(), x["in_plex"].as_bool()))
        .collect();
    in_plex.sort();
    assert_eq!(
        in_plex,
        [
            ("drive1".to_string(), Some(false)),
            ("drive2".to_string(), None)
        ]
    );
    let lost = get(&f.app, "/titles/s-lost").await;
    assert_eq!(lost["plex"]["items"], 2);
    assert_eq!(lost["plex"]["watched"], 1);

    for _ in 0..2 {
        let (status, bytes) = get_raw(&f.app, "/posters/m-alien-1979").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bytes, b"JPEGDATA");
    }
    assert_eq!(
        get_raw(&f.app, "/posters/m-heat-1995").await.0,
        StatusCode::NOT_FOUND
    );
    assert!(get(&f.app, "/status").await["plex"]["server_name"] == "plexbox");

    // Turning Plex off clears its problems.
    let mut settings = get(&f.app, "/settings").await;
    settings["plex"]["enabled"] = false.into();
    call(&f.app, "PUT", "/settings", Some(TOKEN), Some(settings)).await;
    scan::full_scan(f.state.clone()).await.unwrap();
    let k = kinds(&get(&f.app, "/problems").await);
    assert!(!k.contains_key("plex_unmatched"), "{k:?}");
    assert_eq!(get(&f.app, "/status").await["plex"], Value::Null);
}

// ----- reports, backup, weekly summary -----

async fn get_with_headers(app: &Router, uri: &str) -> (StatusCode, String, String, Vec<u8>) {
    let req = Request::builder()
        .uri(uri)
        .header("Authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let h = |name| {
        res.headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    };
    let (ct, cd) = (h("content-type"), h("content-disposition"));
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, ct, cd, body)
}

#[tokio::test]
async fn reports_csv_and_html() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();

    // Duplicates: Heat is on both drives; one row per copy.
    let (status, ct, cd, body) = get_with_headers(&f.app, "/reports/duplicates").await;
    assert_eq!(status, StatusCode::OK);
    assert!(ct.starts_with("text/csv"), "{ct}");
    assert!(
        cd.contains("attachment; filename=\"mediaorg-duplicates-"),
        "{cd}"
    );
    let csv = String::from_utf8(body).unwrap();
    let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').lines().collect();
    assert_eq!(lines[0], "Problem,Title,Detail,Drive,File,Size,Bytes,Found");
    assert_eq!(lines.len(), 3, "{csv}");
    assert!(
        lines
            .iter()
            .skip(1)
            .all(|l| l.starts_with("Duplicate,Heat,"))
    );
    let drive2_heat = format!(
        "{}/Movies/Heat (1995)/Heat (1995).mkv",
        f.drive2.to_string_lossy()
    );
    assert!(csv.contains(&drive2_heat), "{csv}");

    // Full inventory: every catalogued file, including unknown ones.
    let (_, ct, _, body) = get_with_headers(&f.app, "/reports/inventory?format=html").await;
    assert!(ct.starts_with("text/html"));
    let html = String::from_utf8(body).unwrap();
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<h1>Full inventory</h1>"));
    let files = get(&f.app, "/status").await["file_count"].as_i64().unwrap();
    assert_eq!(
        html.matches("<tr>").count() as i64,
        files + 1,
        "rows + header"
    );
    assert!(html.contains("random clip.mkv"));
    let (_, _, _, body) = get_with_headers(&f.app, "/reports/inventory").await;
    let csv = String::from_utf8(body).unwrap();
    assert_eq!(csv.lines().count() as i64, files + 1);

    // Problems, filtered by kind; space by drive.
    let (_, _, _, body) =
        get_with_headers(&f.app, "/reports/problems?problem_kind=split_show").await;
    let csv = String::from_utf8(body).unwrap();
    assert!(
        csv.lines()
            .skip(1)
            .all(|l| l.starts_with("Split show,Lost,")),
        "{csv}"
    );
    let (_, _, _, body) = get_with_headers(&f.app, "/reports/space?format=html").await;
    let html = String::from_utf8(body).unwrap();
    assert!(
        html.contains("TV: Lost") && html.contains("Movies ("),
        "{html}"
    );

    assert_eq!(
        get_with_headers(&f.app, "/reports/nope").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_with_headers(&f.app, "/reports/inventory?format=pdf")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn catalog_backup_and_size() {
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();
    f.state
        .db(|c| c.set_secret("plex_token", "plex-secret"))
        .unwrap();
    assert!(
        get(&f.app, "/status").await["catalog_bytes"]
            .as_i64()
            .unwrap()
            > 0
    );
    let (status, ct, cd, body) = get_with_headers(&f.app, "/catalog/backup").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ct, "application/vnd.sqlite3");
    assert!(cd.contains("mediaorg-catalog-"));
    assert!(body.starts_with(b"SQLite format 3\0"));
    let path = f.drive1.parent().unwrap().join("restored.db");
    std::fs::write(&path, &body).unwrap();
    let copy = Catalog::open(&path).unwrap();
    assert_eq!(copy.secret("plex_token").unwrap(), None);
    assert_eq!(
        copy.file_count(None).unwrap(),
        get(&f.app, "/status").await["file_count"].as_i64().unwrap()
    );
}

#[tokio::test]
async fn weekly_summary_once_a_week() {
    use mediaorg_service::reports;
    let f = fixture();
    scan::full_scan(f.state.clone()).await.unwrap();
    let day = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();

    let first = reports::weekly_summary_if_due(&f.state, day("2026-12-07"))
        .unwrap()
        .expect("first summary is written");
    let html = std::fs::read_to_string(&first).unwrap();
    assert!(html.contains("weekly summary, 2026-12-07"));
    assert!(html.contains("Open problems") && html.contains("Duplicate"));
    // Within the week: nothing; a week later: the next one.
    assert!(
        reports::weekly_summary_if_due(&f.state, day("2026-12-13"))
            .unwrap()
            .is_none()
    );
    let next = reports::weekly_summary_if_due(&f.state, day("2026-12-14")).unwrap();
    assert!(next.unwrap().ends_with("summary-2026-12-14.html"));
}

#[tokio::test]
async fn games_only_role_disables_media_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path().join("catalog.db")).unwrap();
    let state = AppState::new_with_roles(
        catalog,
        Settings::default(),
        dir.path().join("settings.toml"),
        TOKEN.into(),
        mediaorg_service::config::RolesConfig {
            media: false,
            games: true,
        },
        Arc::new(ExistsProbe),
    );
    let app = api::router(state);

    let status = get(&app, "/status").await;
    assert_eq!(status["capabilities"], serde_json::json!(["games"]));
    assert_eq!(status["game_count"], 0);
    assert_eq!(status["rom_count"], 0);

    let req = Request::builder()
        .uri("/titles")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let err: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(err["error"], "role_disabled");

    // Shared endpoints still work on a games-only service.
    assert!(get(&app, "/drives").await.is_array());
    assert!(get(&app, "/problems").await["items"].is_array());
    assert!(get(&app, "/activity").await.is_array());
}
