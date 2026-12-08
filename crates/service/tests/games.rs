//! End-to-end tests for the games scanner, API endpoints, problems,
//! read-only guarantee, and unmounted ROM root retention.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mediaorg_api::Settings;
use mediaorg_api::settings::{DriveSetting, GamesSettings};
use mediaorg_core::Catalog;
use mediaorg_service::config::RolesConfig;
use mediaorg_service::platform::ExistsProbe;
use mediaorg_service::{AppState, Shared, api, scan};
use serde_json::Value;
use tower::ServiceExt;
use walkdir::WalkDir;

const TOKEN: &str = "test-token-0123456789";

fn put(path: &Path, content: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/fixtures/games")
}

async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, v)
}

async fn get_bytes(app: &Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, body.to_vec())
}

fn snapshot_mtimes(root: &Path) -> BTreeMap<PathBuf, (u128, u64)> {
    let mut map = BTreeMap::new();
    for e in WalkDir::new(root).into_iter().flatten() {
        if e.file_type().is_file()
            && let Ok(m) = e.metadata()
        {
            let mt = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            map.insert(e.path().to_path_buf(), (mt, m.len()));
        }
    }
    map
}

struct GamesFixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    roms: PathBuf,
    state: Shared,
    app: Router,
}

fn build_fixture() -> GamesFixture {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home/jason");
    let installs = dir.path().join("installs");
    let roms = dir.path().join("mnt/roms");
    let fx = fixture_dir();

    // Steam
    let steam_apps = home.join(".local/share/Steam/steamapps");
    put(
        &steam_apps.join("libraryfolders.vdf"),
        std::fs::read_to_string(fx.join("libraryfolders.vdf"))
            .unwrap()
            .replace("/home/jason/.local/share/Steam", &home.join(".local/share/Steam").to_string_lossy())
            .as_bytes(),
    );
    put(
        &steam_apps.join("appmanifest_1145360.acf"),
        &std::fs::read(fx.join("appmanifest_1145360.acf")).unwrap(),
    );
    put(&steam_apps.join("common/Hades/Hades.exe"), b"exe");
    put(&steam_apps.join("compatdata/1145360/pfx"), b"pfx");
    // Orphan Proton prefix
    put(&steam_apps.join("compatdata/999999/pfx"), b"orphan-prefix-bytes");
    // Steam playtime + cover
    put(
        &home.join(".local/share/Steam/userdata/123/config/localconfig.vdf"),
        &std::fs::read(fx.join("localconfig.vdf")).unwrap(),
    );
    put(
        &home.join(".local/share/Steam/appcache/librarycache/1145360_library_600x900.jpg"),
        b"\xff\xd8\xffcover",
    );

    // Heroic Epic (duplicate of Hades)
    let heroic_epic = std::fs::read_to_string(fx.join("heroic_epic_installed.json"))
        .unwrap()
        .replace("__INSTALL__", &installs.to_string_lossy());
    put(
        &home.join(".config/heroic/legendaryConfig/legendary/installed.json"),
        heroic_epic.as_bytes(),
    );
    put(&installs.join("Hades-Epic/Hades.exe"), b"epic-hades");

    // Faugus
    let faugus_json = std::fs::read_to_string(fx.join("faugus_games.json"))
        .unwrap()
        .replace("__INSTALL__", &installs.to_string_lossy());
    put(
        &home.join(".config/faugus-launcher/games.json"),
        faugus_json.as_bytes(),
    );
    put(&installs.join("AlanWake2/AlanWake2.exe"), b"aw2");
    put(&home.join("Faugus/alan-wake-2/drive_c/x"), b"1");
    put(&home.join("Faugus/leftover-game/drive_c/x"), b"unused");

    // Loose install
    put(&home.join("Games/MyIndieGame/start.sh"), b"#!/bin/sh\n");

    // ROMs
    put(&roms.join("snes/Super Metroid (USA).sfc"), b"smc-rom");
    put(&roms.join("snes/Super Metroid (Europe).sfc"), b"smc-eu");
    put(&roms.join("3ds/Zelda (USA).3ds"), b"3ds-rom");
    put(&roms.join("gc/Mario Kart (USA).rvz"), b"rvz-rom");
    // Multi-disc (Disc N) set
    put(&roms.join("ps1/Final Fantasy VII (USA) (Disc 1).chd"), b"d1");
    put(&roms.join("ps1/Final Fantasy VII (USA) (Disc 2).chd"), b"d2");
    // .cue + .bin set
    put(
        &roms.join("ps2/Shadow of the Colossus (USA).cue"),
        b"FILE \"Shadow of the Colossus (USA).bin\" BINARY\n  TRACK 01 MODE2/2352\n",
    );
    put(&roms.join("ps2/Shadow of the Colossus (USA).bin"), b"ps2bin");
    // PS3 JB folder
    put(&roms.join("ps3/Demon's Souls (USA)/PS3_GAME/PARAM.SFO"), b"sfo");
    put(&roms.join("ps3/Demon's Souls (USA)/PS3_GAME/USRDIR/EBOOT.BIN"), b"eboot");
    // Xbox 360 folder
    put(&roms.join("xbox360/Halo 3 (USA)/default.xex"), b"xex");
    // Unknown ROM folder
    put(&roms.join("mystery_console/Mystery.iso"), b"iso");

    // RetroArch playlist (one valid, one broken)
    let lpl = std::fs::read_to_string(fx.join("snes.lpl"))
        .unwrap()
        .replace("__ROM__", &roms.to_string_lossy());
    put(&home.join(".config/retroarch/playlists/SNES.lpl"), lpl.as_bytes());

    // ES-DE gamelist
    put(
        &home.join("ES-DE/gamelists/snes/gamelist.xml"),
        &std::fs::read(fx.join("gamelist.xml")).unwrap(),
    );

    let settings = Settings {
        drives: vec![
            DriveSetting {
                label: "home".into(),
                root: home.to_string_lossy().into_owned(),
                uuid: None,
                role: Default::default(),
                removable: false,
            },
            DriveSetting {
                label: "roms".into(),
                root: roms.to_string_lossy().into_owned(),
                uuid: None,
                role: Default::default(),
                removable: true,
            },
        ],
        games: GamesSettings {
            users: vec![home.to_string_lossy().into_owned()],
            rom_roots: vec![roms.to_string_lossy().into_owned()],
            loose_roots: vec!["~/Games".into()],
            ..Default::default()
        },
        ..Default::default()
    };

    let catalog = Catalog::open(dir.path().join("catalog.db")).unwrap();
    let state = AppState::new_with_roles(
        catalog,
        settings,
        dir.path().join("settings.toml"),
        TOKEN.into(),
        RolesConfig {
            media: false,
            games: true,
        },
        Arc::new(ExistsProbe),
    );
    let app = api::router(state.clone());

    GamesFixture {
        _dir: dir,
        home,
        roms,
        state,
        app,
    }
}

#[tokio::test]
async fn full_games_scan_api_problems_and_readonly() {
    let f = build_fixture();
    let before_home = snapshot_mtimes(&f.home);
    let before_roms = snapshot_mtimes(&f.roms);

    scan::full_scan(f.state.clone()).await.unwrap();

    // Read-only guarantee: no file mtime or length changed.
    assert_eq!(before_home, snapshot_mtimes(&f.home));
    assert_eq!(before_roms, snapshot_mtimes(&f.roms));

    let (st, status) = get(&f.app, "/status").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["capabilities"], serde_json::json!(["games"]));
    // PC: Hades (Steam), Hades (Epic), Alan Wake 2 (Faugus), MyIndieGame (Loose) = 4
    // ROMs: Super Metroid USA, Super Metroid EU, Zelda 3DS, Mario Kart GC, FF7 (1 set), SotC (1 set), Demon's Souls, Halo 3, Mystery = 9
    assert_eq!(status["game_count"], 13);
    assert_eq!(status["rom_count"], 9);

    // Search & detail
    let (st, list) = get(&f.app, "/games?q=hades").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["total"], 2);
    let hades_id = list["items"][0]["id"].as_i64().unwrap();
    let (st, detail) = get(&f.app, &format!("/games/{hades_id}")).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(detail["installs"].as_array().unwrap().len(), 2);

    // Cover image
    let steam_hades = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["source"] == "steam")
        .unwrap();
    assert_eq!(steam_hades["has_cover"], true);
    let cover_id = steam_hades["id"].as_i64().unwrap();
    let (st, cover_bytes) = get_bytes(&f.app, &format!("/games/covers/{cover_id}")).await;
    assert_eq!(st, StatusCode::OK);
    assert!(cover_bytes.starts_with(b"\xff\xd8\xff"));

    // Multi-disc set has 2 files in detail
    let (st, ff7) = get(&f.app, "/games?q=final+fantasy").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ff7["total"], 1);
    let ff7_id = ff7["items"][0]["id"].as_i64().unwrap();
    let (_, ff7_detail) = get(&f.app, &format!("/games/{ff7_id}")).await;
    assert_eq!(ff7_detail["installs"][0]["files"].as_array().unwrap().len(), 2);

    // RetroArch + ES-DE merge on Super Metroid (USA)
    let (_, sm) = get(&f.app, "/games?q=super+metroid").await;
    let sm_usa = sm["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["region"] == "USA")
        .unwrap();
    assert_eq!(sm_usa["runner"], "Snes9x");
    assert!(sm_usa["last_played"].as_i64().is_some());

    // Shelves & storage
    let (st, shelves) = get(&f.app, "/games/shelves").await;
    assert_eq!(st, StatusCode::OK);
    assert!(!shelves["by_source"].as_array().unwrap().is_empty());
    assert!(!shelves["by_system"].as_array().unwrap().is_empty());

    let (st, storage) = get(&f.app, "/games/storage").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(storage["disks"].as_array().unwrap().len(), 2);

    // Problems: game_duplicate (Hades), game_broken (Missing Game), orphan_prefix (Steam 999999 + Faugus leftover), rom_unknown (Mystery)
    let (st, probs) = get(&f.app, "/problems").await;
    assert_eq!(st, StatusCode::OK);
    let items = probs["items"].as_array().unwrap();
    let has_kind = |k: &str| items.iter().any(|p| p["kind"] == k);
    assert!(has_kind("game_duplicate"));
    assert!(has_kind("game_broken"));
    assert!(has_kind("orphan_prefix"));
    assert!(has_kind("rom_unknown"));

    // Inventory report
    let (st, csv) = get_bytes(&f.app, "/reports/games-inventory?format=csv&big_unplayed=true").await;
    assert_eq!(st, StatusCode::OK);
    let csv_str = String::from_utf8_lossy(&csv);
    assert!(csv_str.contains("Alan Wake 2"));
    assert!(csv_str.contains("Super Metroid"));

    // Remove ROM root (simulating unplugged external drive) and rescan: ROM rows must remain!
    std::fs::remove_dir_all(&f.roms).unwrap();
    scan::full_scan(f.state.clone()).await.unwrap();
    let (_, after_status) = get(&f.app, "/status").await;
    assert_eq!(after_status["rom_count"], 9);
}
